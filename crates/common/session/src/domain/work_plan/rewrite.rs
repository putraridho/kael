//! Taking over a whole list: what a CLI's own to-do tool reports, or an agent without Kael's
//! tool writes in its answer.

use super::{clean, plain, PlanStep, StepState, WorkPlan, MOST_STEPS, NOTE_CHARS, STEP_CHARS};

/// One row of such a list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanRow {
    /// The step it is, when the row says.
    pub id: Option<u32>,
    pub text: String,
    /// The text with the id in front, as it stood there: `s3 bucket` names no step when there
    /// is no step 3.
    pub whole: String,
    pub state: StepState,
    pub note: Option<String>,
}

/// What an agent knows of a plan it writes whole.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    /// The steps it was shown by id.
    ids: Vec<u32>,
    /// The words it read or wrote for a step. The person may have changed them since.
    words: Vec<(u32, String)>,
}

impl Shown {
    pub fn of(plan: &WorkPlan) -> Self {
        Self { ids: plan.steps.iter().map(|s| s.id).collect(), words: plan.steps.iter().map(|s| (s.id, plain(&s.text))).collect() }
    }

    /// `words`, as [`plain`] has them, are what the agent calls step `id`.
    fn calls(&self, id: u32, words: &str) -> bool {
        self.words.iter().any(|(known, said)| *known == id && said == words)
    }

    fn wrote(&mut self, id: u32, text: &str) {
        let words = plain(text);
        if !self.calls(id, &words) {
            self.words.push((id, words));
        }
    }
}

impl WorkPlan {
    /// Make the plan say what `rows` say. A row is the step it numbers, else the one with the
    /// same words, else a new one; a step no row names is gone. What the person did by hand, a
    /// worker's step and what failed or was done stay whatever the rows say. Rows that share no
    /// step with the plan are another plan, which keeps only what the person did by hand, what a
    /// worker has and what failed.
    pub fn rewrite(&mut self, rows: &[PlanRow]) {
        self.rewrite_as_shown(rows, &mut Shown { ids: (1..=self.last_id()).collect(), words: Vec::new() });
    }

    /// The same by an agent that knows `shown` of the plan: an id can only mean a step it was
    /// shown, and a step the person reworded or took out is still the one it knew.
    pub fn rewrite_as_shown(&mut self, rows: &[PlanRow], shown: &mut Shown) {
        let rows = self.rows_of_now(rows, &shown.ids);
        if rows.is_empty() {
            return;
        }
        let kept = |s: &PlanStep| s.text_by_person || s.state_by_person || s.held_by().is_some();
        let matched = self.steps_of(&rows, shown);
        if matched.iter().all(Option::is_none) {
            let stay = |s: &PlanStep| kept(s) || s.state == StepState::Failed;
            let (steps, dropped) = (self.steps.iter().filter(|s| stay(s)).cloned().collect(), std::mem::take(&mut self.dropped));
            *self = WorkPlan { steps, dropped, ..self.next() };
        }
        self.number = self.number.max(1);
        let mut steps: Vec<PlanStep> = Vec::new();
        for (row, id) in rows.iter().zip(&matched) {
            match id.and_then(|id| self.step(id).cloned()) {
                Some(step) => {
                    let just_set = self.just_set(step.id);
                    shown.wrote(step.id, &row.text);
                    steps.push(told_by(step, row, just_set));
                }
                None if self.dropped.iter().any(|d| plain(&d.text) == plain(&row.text) || shown.calls(d.id, &plain(&row.text))) => {}
                None => {
                    let id = self.give_id();
                    shown.wrote(id, &row.text);
                    steps.push(PlanStep { id, text: row.text.clone(), state: row.state, note: note_of(row), ..PlanStep::default() });
                }
            }
        }
        let stays = |s: &PlanStep| kept(s) || matches!(s.state, StepState::Failed | StepState::Done);
        for (at, step) in self.steps.iter().enumerate() {
            if stays(step) && !matched.contains(&Some(step.id)) {
                let before = self.steps[..at].iter().rev().find_map(|b| steps.iter().position(|s| s.id == b.id));
                steps.insert(before.map_or(0, |b| b + 1), step.clone());
            }
        }
        if self.just_ordered() {
            self.in_order_by_hand(&mut steps);
        }
        while steps.len() > MOST_STEPS {
            let last = steps.iter().rposition(|s| !stays(s)).unwrap_or(steps.len() - 1);
            steps.remove(last);
        }
        self.steps = steps;
    }

    /// The person moved steps since the agent read the plan: those there were keep the order
    /// they have now, in the places `steps` has for them.
    fn in_order_by_hand(&self, steps: &mut [PlanStep]) {
        let place = |id: u32| self.steps.iter().position(|s| s.id == id);
        let slots: Vec<usize> = (0..steps.len()).filter(|n| place(steps[*n].id).is_some()).collect();
        let mut old: Vec<PlanStep> = slots.iter().map(|n| steps[*n].clone()).collect();
        old.sort_by_key(|s| place(s.id));
        for (slot, step) in slots.into_iter().zip(old) {
            steps[slot] = step;
        }
    }

    /// `rows` with ids of steps there are. An id the agent was not shown is a word of the text.
    /// A row of a step that is gone says nothing: the person took it out meanwhile.
    fn rows_of_now(&self, rows: &[PlanRow], shown: &[u32]) -> Vec<PlanRow> {
        let meant = |r: &PlanRow| r.id.filter(|id| shown.contains(id));
        let gone = |r: &PlanRow| meant(r).is_some_and(|id| self.step(id).is_none()) && !self.says(&r.text);
        let named = |r: &PlanRow| meant(r).and_then(|id| self.step(id));
        let better = |r: &PlanRow, step: &PlanStep| rows.iter().any(|o| o.id == r.id && o.text != r.text && plain(&o.text) == plain(&step.text));
        let now = |r: &PlanRow| match named(r) {
            Some(step) if r.text.is_empty() => Some(PlanRow { text: step.text.clone(), ..r.clone() }),
            Some(step) if !better(r, step) => Some(PlanRow { text: clean(&r.text, STEP_CHARS)?, ..r.clone() }),
            _ => Some(PlanRow { id: None, text: clean(if r.whole.is_empty() { &r.text } else { &r.whole }, STEP_CHARS)?, ..r.clone() }),
        };
        rows.iter().filter(|r| !gone(r)).filter_map(now).take(MOST_STEPS).collect()
    }

    /// The step each row is, each step once.
    fn steps_of(&self, rows: &[PlanRow], shown: &Shown) -> Vec<Option<u32>> {
        let mut free: Vec<&PlanStep> = self.steps.iter().collect();
        let mut take = |is: &dyn Fn(&PlanStep) -> bool| free.iter().position(|s| is(s)).map(|at| free.remove(at).id);
        let mut found: Vec<Option<u32>> = rows.iter().map(|r| r.id.and_then(|id| take(&|s| s.id == id))).collect();
        for (row, id) in rows.iter().zip(&mut found).filter(|(_, id)| id.is_none()) {
            let same = plain(&row.text);
            *id = take(&|s| plain(&s.text) == same);
        }
        for (row, id) in rows.iter().zip(&mut found).filter(|(_, id)| id.is_none()) {
            let same = plain(&row.text);
            *id = take(&|s| s.text_by_person && shown.calls(s.id, &same));
        }
        found
    }
}

fn note_of(row: &PlanRow) -> Option<String> {
    row.note.as_deref().and_then(|n| clean(n, NOTE_CHARS))
}

/// `step` as `row` has it, but for what the agent may not change. A list that knows only to do,
/// doing and done says nothing against a step that failed or was skipped. What the person set
/// back to do is the agent's to do again, unless they did it (`just_set`) after it read the plan.
fn told_by(step: PlanStep, row: &PlanRow, just_set: bool) -> PlanStep {
    let held = step.held_by().is_some();
    let text = if step.text_by_person || step.state == StepState::Done { step.text } else { row.text.clone() };
    let tells_less = row.state == StepState::Todo && matches!(step.state, StepState::Failed | StepState::Skipped);
    let by_hand = step.state_by_person && (step.state != StepState::Todo || just_set || row.state == StepState::Todo);
    if held || by_hand || tells_less {
        return PlanStep { text, ..step };
    }
    let note = note_of(row).or_else(|| step.note.filter(|_| step.state == row.state));
    PlanStep { text, state: row.state, state_by_person: false, note, worker: step.worker.filter(|_| row.state == StepState::Done), ..step }
}
