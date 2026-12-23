//! The plan of a conversation: the steps of the work at hand, which the agent and the person
//! both change. Kael keeps it, not a provider's CLI, so it stays when the conversation moves to
//! another model. What the person did by hand wins: an agent's change that would take it back is
//! refused unless it says that the person asked.

mod agent;
mod person;
mod rewrite;
#[cfg(test)]
mod tests;

pub use agent::{AgentChange, NewStep, Outcome, SetStep};
pub use person::PersonChange;
pub use rewrite::{PlanRow, Shown};

/// The most steps a plan holds.
pub const MOST_STEPS: usize = 100;
/// The most characters of a step, and of a plan's title.
pub const STEP_CHARS: usize = 240;
/// The most characters of the reason beside a step.
pub const NOTE_CHARS: usize = 160;

/// Where a step stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StepState {
    #[default]
    Todo,
    Doing,
    Done,
    Failed,
    Skipped,
}

impl StepState {
    pub const ALL: [StepState; 5] = [Self::Todo, Self::Doing, Self::Done, Self::Failed, Self::Skipped];

    /// The word the agent's tool and the saved plan use.
    pub fn word(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Doing => "doing",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.word() == word)
    }

    /// Nothing is left to do on it.
    pub fn settled(self) -> bool {
        matches!(self, Self::Done | Self::Skipped)
    }
}

/// The worker that has a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepWorker {
    /// Its id (`w7-2`).
    pub id: String,
    /// It ended, and its work waits to be merged.
    pub ended: bool,
}

/// A step's id as agents read and write it: `s4`. Not a bare number: the person counts the
/// steps by their place in the list, and "drop step 2" must not name another one.
pub fn id_word(id: u32) -> String {
    format!("s{id}")
}

/// The id `word` names (`s4`), or `None`.
pub fn id_of(word: &str) -> Option<u32> {
    word.trim().strip_prefix(['s', 'S'])?.parse().ok()
}

/// One step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanStep {
    /// Never given to another step of the same plan.
    pub id: u32,
    pub text: String,
    pub state: StepState,
    /// Why it failed or was skipped.
    pub note: Option<String>,
    /// The worker that has it, or did it.
    pub worker: Option<StepWorker>,
    /// The person wrote or changed its text.
    pub text_by_person: bool,
    /// The person set its state.
    pub state_by_person: bool,
}

impl PlanStep {
    /// The worker whose work is not merged yet.
    pub fn held_by(&self) -> Option<&StepWorker> {
        self.worker.as_ref().filter(|_| self.state == StepState::Doing)
    }
}

/// A step the person took out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    pub id: u32,
    pub text: String,
}

/// The plan of one conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkPlan {
    pub title: String,
    pub steps: Vec<PlanStep>,
    /// Tells this plan from the ones the conversation had before.
    pub number: u32,
    pub(crate) next_id: u32,
    pub(crate) dropped: Vec<Dropped>,
    /// What the person changed that no agent was told yet, in words for it.
    pub(crate) untold: Vec<String>,
    /// What of it an agent was told in a turn that is not over: told again if that one fails.
    pub(crate) telling: Vec<String>,
}

/// What differs between two moments of a plan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanDiff {
    /// It is another plan than before.
    pub started: bool,
    pub added: Vec<u32>,
    pub edited: Vec<u32>,
    /// The texts of the steps that are gone.
    pub removed: Vec<String>,
}

impl PlanDiff {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// The state a step had, with the reason beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoodAt {
    pub id: u32,
    pub state: StepState,
    pub note: Option<String>,
}

/// The states some steps of one plan had at another moment, to go back to when a turn is undone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepStates {
    /// The [`WorkPlan::number`] of the plan.
    pub plan: u32,
    pub states: Vec<StoodAt>,
}

impl WorkPlan {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn step(&self, id: u32) -> Option<&PlanStep> {
        self.steps.iter().find(|s| s.id == id)
    }

    pub(crate) fn step_mut(&mut self, id: u32) -> Option<&mut PlanStep> {
        self.steps.iter_mut().find(|s| s.id == id)
    }

    /// Whether a step has these words.
    pub fn says(&self, text: &str) -> bool {
        self.steps.iter().any(|s| plain(&s.text) == plain(text))
    }

    fn at(&self, id: u32) -> Option<usize> {
        self.steps.iter().position(|s| s.id == id)
    }

    pub fn count(&self, state: StepState) -> usize {
        self.steps.iter().filter(|s| s.state == state).count()
    }

    /// Every step is done or skipped.
    pub fn finished(&self) -> bool {
        !self.is_empty() && self.steps.iter().all(|s| s.state.settled())
    }

    /// The step to show first: the one being done, else the next to do.
    pub fn current(&self) -> Option<&PlanStep> {
        let first = |state| self.steps.iter().find(|s| s.state == state);
        first(StepState::Doing).or_else(|| first(StepState::Failed)).or_else(|| first(StepState::Todo))
    }

    /// `2 of 5 done, 1 failed, 1 skipped`.
    pub fn tally(&self) -> String {
        let mut out = format!("{} of {} done", self.count(StepState::Done), self.steps.len());
        for state in [StepState::Failed, StepState::Skipped] {
            let n = self.count(state);
            if n > 0 {
                out.push_str(&format!(", {n} {}", state.word()));
            }
        }
        out
    }

    /// What changed since `before`, but for the states of its steps and what the person did.
    pub fn changes_since(&self, before: Option<&WorkPlan>) -> PlanDiff {
        let same = before.filter(|b| b.number == self.number);
        let Some(before) = same else {
            return PlanDiff { started: !self.is_empty(), added: Vec::new(), ..PlanDiff::default() };
        };
        PlanDiff {
            started: false,
            added: self.steps.iter().filter(|s| !s.text_by_person && before.step(s.id).is_none()).map(|s| s.id).collect(),
            edited: self.steps.iter().filter(|s| !s.text_by_person && before.step(s.id).is_some_and(|b| b.text != s.text)).map(|s| s.id).collect(),
            removed: before.steps.iter().filter(|s| self.step(s.id).is_none() && !self.dropped.iter().any(|d| d.id == s.id)).map(|s| s.text.clone()).collect(),
        }
    }

    /// The steps whose state is another one than in `before`, with the state they had there.
    pub fn states_moved_since(&self, before: Option<&WorkPlan>) -> StepStates {
        let before = before.filter(|b| b.number == self.number);
        let had = |id| {
            let step = before.and_then(|b| b.step(id));
            StoodAt { id, state: step.map_or(StepState::Todo, |s| s.state), note: step.and_then(|s| s.note.clone()) }
        };
        let states = self.steps.iter().filter(|s| !s.state_by_person).map(|s| (s, had(s.id))).filter(|(s, had)| s.state != had.state);
        StepStates { plan: self.number, states: states.map(|(_, had)| had).collect() }
    }

    /// The work of a turn was undone, or put back: its steps go to `states`. Returns the states
    /// they had. A step the person has set since stays, and so does one whose worker is still at
    /// it. One that was being done is to do: nobody is at it any more.
    pub fn put_back(&mut self, states: &StepStates) -> StepStates {
        let mut had = StepStates { plan: self.number, states: Vec::new() };
        if states.plan != self.number {
            return had;
        }
        for to in &states.states {
            let free = |s: &&mut PlanStep| !s.state_by_person && s.state != to.state && s.held_by().is_none_or(|w| w.ended);
            if let Some(step) = self.step_mut(to.id).filter(free) {
                had.states.push(StoodAt { id: to.id, state: step.state, note: step.note.take() });
                step.state = if to.state == StepState::Doing { StepState::Todo } else { to.state };
                step.note.clone_from(&to.note);
                step.worker = None;
            }
        }
        had
    }

    /// A worker has step `id` now, unless the person said by hand that nothing is left to do
    /// on it.
    pub fn give_to_worker(&mut self, id: u32, worker: &str) {
        if let Some(step) = self.step_mut(id).filter(|s| !(s.state_by_person && s.state.settled())) {
            step.worker = Some(StepWorker { id: worker.to_string(), ended: false });
            step.state = StepState::Doing;
            step.note = None;
            step.state_by_person = false;
        }
    }

    /// What became of `worker`'s work: `state` is where that leaves its step, unless the person
    /// said by hand meanwhile that nothing is left to do on it.
    pub fn worker_ended(&mut self, worker: &str, state: StepState, note: Option<&str>) {
        for step in self.steps.iter_mut().filter(|s| s.worker.as_ref().is_some_and(|w| w.id == worker)) {
            if step.state_by_person && step.state.settled() {
                step.worker = None;
                continue;
            }
            let keeps = matches!(state, StepState::Doing | StepState::Done);
            step.worker = keeps.then(|| StepWorker { id: worker.to_string(), ended: true });
            step.state = state;
            step.state_by_person = false;
            step.note = note.and_then(|n| clean(n, NOTE_CHARS));
        }
    }

    /// The turn is over without an answer: nobody is at a step any more but the workers.
    pub fn nobody_at_it(&mut self) {
        for step in self.steps.iter_mut().filter(|s| s.state == StepState::Doing && s.held_by().is_none()) {
            step.state = StepState::Todo;
            step.note = None;
        }
    }

    /// The plan as another conversation goes on with it: this one's workers are not there.
    pub fn for_another_conversation(mut self) -> WorkPlan {
        for step in &mut self.steps {
            if step.state != StepState::Done {
                step.worker = None;
            }
        }
        self.nobody_at_it();
        self
    }

    /// The plan makes room for the next one, whose steps get other ids: who still speaks of an
    /// old one then changes nothing.
    fn next(&mut self) -> WorkPlan {
        self.next_id = self.last_id();
        WorkPlan { number: self.number + 1, next_id: self.next_id, untold: std::mem::take(&mut self.untold), telling: std::mem::take(&mut self.telling), ..WorkPlan::default() }
    }

    /// Nothing of the plan stays.
    pub fn end(&mut self) {
        *self = self.next();
    }

    pub fn entitle(&mut self, title: &str) {
        self.title = clean(title, STEP_CHARS).unwrap_or_default();
    }

    /// What the person changed since an agent last heard of the plan. It counts as told once
    /// [`WorkPlan::heard`] says that the turn went well.
    pub fn tell(&mut self) -> Vec<String> {
        let news = std::mem::take(&mut self.untold);
        self.telling.extend(news.iter().cloned());
        news
    }

    /// Another agent, or another try, hears of the plan: the turn that was told last may have
    /// failed, so what it was told is said again.
    pub fn tell_again(&mut self) -> Vec<String> {
        let told = std::mem::take(&mut self.telling);
        self.untold.splice(..0, told);
        self.tell()
    }

    /// What the person changed that an agent is still to hear of, or to hear of again.
    pub fn news(&self) -> impl Iterator<Item = &str> {
        self.telling.iter().chain(&self.untold).map(String::as_str)
    }

    /// The turn that was told of the person's changes went well.
    pub fn heard(&mut self) {
        self.telling.clear();
    }

    fn last_id(&self) -> u32 {
        self.next_id.max(self.steps.iter().map(|s| s.id).max().unwrap_or(0))
    }

    fn give_id(&mut self) -> u32 {
        self.next_id = self.last_id() + 1;
        self.next_id
    }
}

/// Whether `c` takes no room or reorders the text around it, so a step could read as another.
fn hides(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{3164}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e0fff}')
}

/// `text` on one line without control or hidden characters, cut to `most`; `None` when nothing is left.
pub(crate) fn clean(text: &str, most: usize) -> Option<String> {
    let line = text.split_whitespace().map(|w| w.chars().filter(|c| !c.is_control() && !hides(*c)).collect::<String>()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    if line.chars().count() <= most {
        return (!line.is_empty()).then_some(line);
    }
    let mut cut: String = line.chars().take(most.saturating_sub(1)).collect();
    cut.push('…');
    Some(cut)
}

/// `text` as two wordings of one step are compared: lowercase, without the marks of a sentence
/// or of Markdown around its words.
pub(crate) fn plain(text: &str) -> String {
    let words = text.split_whitespace().map(|w| w.trim_matches(|c| ".,;:!?\"'`*_()[]".contains(c)));
    words.filter(|w| !w.is_empty()).map(str::to_lowercase).collect::<Vec<_>>().join(" ")
}
