//! One session as Turnout holds it: the conversation, the messages queued behind the running
//! turn, what the turn waits on, and the choices that steer the next turn.

use super::asks::{Approval, Questions};
use super::elsewhere::{Elsewhere, Place};
use super::limit::Limit;
use super::plan::Plan;
use super::transcript::{Turn, TurnEnd, TurnEvent};
use super::turns::{Older, Turns};

/// How much the AI may do without asking: jev-code's modes, with the same meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Asks before every change. Where Turnout starts when nothing is kept.
    #[default]
    Ask,
    /// Changes files, asks before some commands. Which ones is up to each provider's own CLI, so
    /// it isn't offered first.
    Edit,
    /// Plans only, changes nothing.
    Plan,
    /// Does everything without asking, but for files that hold keys or run by themselves (`.ssh`,
    /// `.envrc`, git hooks). Shown in amber.
    Auto,
}

impl Mode {
    /// Every mode, in the picker's order.
    pub const ALL: [Mode; 4] = [Mode::Ask, Mode::Edit, Mode::Plan, Mode::Auto];

    /// The mode's name, wherever it shows. The kept settings use the engine's own names.
    pub fn label(self) -> &'static str {
        match self {
            Mode::Ask => "Ask",
            Mode::Edit => "Edit",
            Mode::Plan => "Plan",
            Mode::Auto => "Full auto",
        }
    }

    /// Whether the AI does no more unasked in this mode than in `now`. Ask and Plan are alike:
    /// neither changes anything unasked.
    pub fn asks_as_much_as(self, now: Mode) -> bool {
        self.leave() <= now.leave().max(Mode::Ask.leave())
    }

    /// Whichever of the two asks more; this one when both ask as much.
    pub fn stricter(self, other: Mode) -> Mode {
        if self.asks_as_much_as(other) {
            self
        } else {
            other
        }
    }

    /// How much it lets the AI do without asking, the more the higher.
    pub const fn leave(self) -> u8 {
        match self {
            Mode::Plan => 0,
            Mode::Ask => 1,
            Mode::Edit => 2,
            Mode::Auto => 3,
        }
    }

    /// The modes side by side to pick from while `on` is on. Edit asks for other things with each
    /// provider, so it is there only when it is on; the commands have it always.
    pub fn offered(on: Mode) -> Vec<Mode> {
        let shows = |mode: &Mode| *mode != Mode::Edit || on == Mode::Edit;
        Self::ALL.into_iter().filter(shows).collect()
    }

    /// One line on what it means.
    pub fn meaning(self) -> &'static str {
        match self {
            Mode::Ask => "Asks before every change",
            Mode::Edit => "Edits files, asks before some commands",
            Mode::Plan => "Plans only, changes nothing",
            Mode::Auto => "Runs everything, asks only about protected files",
        }
    }
}

/// Which model the next turn may use.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Pick {
    /// jev-code routes each turn.
    #[default]
    Auto,
    /// Any model of one provider.
    Provider(String),
    /// One model.
    Model { provider: String, model: String },
}

/// How hard the model should think.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Effort {
    /// The model's own default.
    #[default]
    Default,
    Low,
    Medium,
    High,
}

impl Effort {
    /// Every effort, in the menu's order.
    pub const ALL: [Effort; 4] = [Effort::Default, Effort::Low, Effort::Medium, Effort::High];

    /// Its name.
    pub fn label(self) -> &'static str {
        match self {
            Effort::Default => "Default",
            Effort::Low => "Low",
            Effort::Medium => "Medium",
            Effort::High => "High",
        }
    }

    /// A few words on what it's for.
    pub fn meaning(self) -> &'static str {
        match self {
            Effort::Default => "Each model's own",
            Effort::Low => "Quick edits",
            Effort::Medium => "Most work",
            Effort::High => "Hard bugs, reviews",
        }
    }
}

/// A mark on a saved session, shared with the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionMark {
    /// Keep it at the top of the list, or stop.
    Pin(bool),
    /// Take it off the list, or bring it back.
    Archive(bool),
    /// Add a tag, one word, the same tags as jev-code's `/sessions tag`.
    Tag(String),
}

/// How a turn that changed files is checked, as jev-code's `/verify` sets it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Check {
    /// Never.
    Off,
    /// With the project's cheapest check (`cargo check`, `npm test`).
    #[default]
    Auto,
    /// With this command, set in jev-code.
    Command(String),
}

impl Check {
    /// How it reads in the menu.
    pub fn label(&self) -> String {
        match self {
            Check::Off => "Off".into(),
            Check::Auto => "Auto".into(),
            Check::Command(c) => c.clone(),
        }
    }
}

/// A row of the sessions list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    /// The engine's key for the session.
    pub key: String,
    /// Its title.
    pub title: String,
    /// The folder it works in.
    pub folder: String,
    /// When it was last saved, in ms since the epoch.
    pub saved_ms: u64,
    /// How many turns it has.
    pub turns: usize,
    /// Whether it's pinned.
    pub pinned: bool,
    /// Its tags.
    pub tags: Vec<String>,
    /// Another program that has it open too.
    pub also_open: Option<Place>,
    /// Another program that runs a turn of it now.
    pub runs_in: Option<Place>,
}

/// A saved session's conversation, as the store holds it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Conversation {
    pub title: String,
    pub folder: String,
    /// Its turns, or only the newest ones of a long session.
    pub turns: Turns,
    /// When its first turn was asked, in ms since the epoch; 0 when unknown.
    pub started_ms: u64,
    /// The engine's estimate of the context its turns fill and the window of the model the last
    /// one ran on; `None` with no turns, no known window, or while older turns are to come.
    pub context: Option<(u64, u64)>,
    /// How many turns the store's log had, its notes among them: an engine that opens the
    /// session tells only of the ones after.
    pub logged: usize,
    /// The plan beside it.
    pub plan: Plan,
    /// The mode it was left in, here or in the terminal; `None` for one saved before that was
    /// kept.
    pub mode: Option<Mode>,
}

/// A mode the person only passed on the way to another one stood shorter than this.
const MODE_STANDS_MS: u64 = 2_000;

/// The modes a chat stood in: the build of a plan goes back to the one before Plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modes {
    now: Option<(Mode, u64)>,
    before_plan: Option<Mode>,
}

impl Modes {
    /// Notes the mode that shows at `now_ms`.
    pub fn note(&mut self, mode: Mode, now_ms: u64) {
        match self.now {
            Some((shown, _)) if shown == mode => return,
            Some((shown, since))
                if shown != Mode::Plan && now_ms.saturating_sub(since) >= MODE_STANDS_MS =>
            {
                self.before_plan = Some(shown);
            }
            // The mode the chat starts in is one the person stood in.
            None if mode != Mode::Plan => self.before_plan = Some(mode),
            _ => {}
        }
        self.now = Some((mode, now_ms));
    }

    /// The mode a build started in `mode` runs in: never Plan, which changes nothing. When no
    /// other is known, the one that asks first.
    pub fn to_build(&self, mode: Mode) -> Mode {
        match mode {
            Mode::Plan => self.before_plan.unwrap_or_default(),
            other => other,
        }
    }
}

/// What a chat is called until its first message names it.
pub const NEW_CHAT: &str = "New chat";

/// What the session is doing, for its row and the title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Nothing running.
    Idle,
    /// A turn is running.
    Working,
    /// A turn waits on the person.
    NeedsYou,
    /// The last turn failed.
    Failed,
}

/// One message waiting in the queue behind the running turn, keeping both its text and any
/// attached files or screenshots.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QueuedMessage {
    pub text: String,
    pub attachments: Vec<String>,
}

impl QueuedMessage {
    pub fn new(text: impl Into<String>, attachments: Vec<String>) -> Self {
        Self {
            text: text.into(),
            attachments,
        }
    }
}

/// An open session.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Session {
    /// The workers the running or last turn's planner started.
    pub workers: Vec<crate::domain::team::Worker>,
    /// The plan beside the chat.
    pub plan: Plan,
    /// The modes the person stood in, for the way back from Plan.
    pub modes: Modes,
    /// The engine's key, once saved.
    pub key: Option<String>,
    /// The folder.
    pub folder: String,
    /// Its title.
    pub title: String,
    /// The turns so far; the last may be running.
    pub turns: Turns,
    /// When the session's first turn was asked, as the store has it; 0 when unknown.
    pub started_ms: u64,
    /// Messages waiting for the running turn to end, sent in order.
    pub queue: Vec<QueuedMessage>,
    /// The approval the running turn waits on.
    pub approval: Option<Approval>,
    /// The questions the running turn waits on.
    pub questions: Option<Questions>,
    /// The mode the chat is in, a running turn too. [`Session::set_mode`] changes it.
    pub mode: Mode,
    /// Whether the person picked that mode in this chat, so that a pick somewhere else can't
    /// loosen it.
    pub mode_picked: bool,
    /// How often they did, as the engine was told.
    pub picks: u64,
    /// The mode it was saved in when it was opened, here or in the terminal.
    pub left_in: Option<Mode>,
    /// The most its project allows, when it says.
    pub limit: Option<Limit>,
    /// Model pick for the next turn.
    pub pick: Pick,
    /// Effort for the next turn.
    pub effort: Effort,
    /// Whether the next turn may orchestrate helpers.
    pub orchestrate: bool,
    /// Whether the model's reasoning is shown.
    pub reasoning: bool,
    /// How a turn's changes are checked.
    pub check: Check,
    /// Context tokens used and the window, after the last turn.
    pub context: Option<(u64, u64)>,
    /// Whether `context` is the engine's estimate from the saved conversation (a session
    /// reopened before any turn ran here), not a count a provider reported.
    pub context_estimated: bool,
    /// The same session open in another program, and the turn running there.
    pub elsewhere: Elsewhere,
    /// What the session's turns spent, as far as this window knows.
    pub spent: Spent,
    /// The person stopped the running turn and it hasn't ended yet: what more it says is
    /// dropped, so no answer text shows up after Stop.
    pub stopping: bool,
    /// The chat's engine is still starting: a message sent now waits for it.
    pub starting: bool,
    /// Whether the newest turn's files can be put back: the engine keeps them once, for a
    /// turn run in this window, until they are put back.
    pub undoable: bool,
}

/// Tokens and time the session's turns spent, as `/cost` counts them for the session in
/// jev-code. Turns saved before this window opened the session, or saved by the terminal
/// while it was open, count with their time and the tokens the engine kept for them; a turn
/// saved before the engine kept tokens counts among the turns with no token counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Spent {
    pub turns: u32,
    pub input: u64,
    pub output: u64,
    /// Turns with no token counts: their provider reported none, or they weren't kept.
    pub unreported: u32,
    pub ms: u64,
}

impl Spent {
    /// What saved `turns` spent, as far as it is known: each turn, its time and the tokens
    /// its provider reported.
    pub fn of_saved<'a>(turns: impl IntoIterator<Item = &'a Turn>) -> Self {
        turns.into_iter().fold(Self::default(), |mut s, t| {
            s.turns = s.turns.saturating_add(1);
            s.ms = s.ms.saturating_add(t.took_ms.unwrap_or(0));
            match t.tokens {
                Some((input, output)) => {
                    s.input = s.input.saturating_add(input);
                    s.output = s.output.saturating_add(output);
                }
                None => s.unreported = s.unreported.saturating_add(1),
            }
            s
        })
    }

    /// Adds `more` to this.
    pub fn add(&mut self, more: Self) {
        self.turns = self.turns.saturating_add(more.turns);
        self.input = self.input.saturating_add(more.input);
        self.output = self.output.saturating_add(more.output);
        self.unreported = self.unreported.saturating_add(more.unreported);
        self.ms = self.ms.saturating_add(more.ms);
    }
}

impl Session {
    /// A new, empty session in `folder`.
    pub fn new(folder: impl Into<String>) -> Self {
        Self {
            folder: folder.into(),
            title: NEW_CHAT.into(),
            ..Self::default()
        }
    }

    /// Puts the chat in `mode`, or in the most its project allows. Whether that is `mode`.
    pub fn set_mode(&mut self, mode: Mode) -> bool {
        self.mode = self.held(mode);
        self.mode == mode
    }

    /// `mode` as far as the project allows it.
    pub fn held(&self, mode: Mode) -> Mode {
        self.limit.as_ref().map_or(mode, |l| l.held(mode))
    }

    /// The project's limit is `limit` now. What to say when that takes the chat out of its mode.
    pub fn limited(&mut self, limit: Option<Limit>) -> Option<String> {
        self.limit = limit;
        let kept = self.set_mode(self.mode);
        self.limit.as_ref().filter(|_| !kept).map(Limit::told)
    }

    /// The running turn.
    pub fn running(&self) -> Option<&Turn> {
        self.turns.last().filter(|t| t.running())
    }

    /// Whether a turn runs here.
    pub fn busy(&self) -> bool {
        self.running().is_some()
    }

    /// Whether a message has to wait: a turn runs here or in the other program.
    pub fn must_wait(&self) -> bool {
        self.busy() || self.elsewhere.turn.is_some()
    }

    /// Takes in where else the session is open now. When the turn there just ended and
    /// nothing runs here, the next queued message is returned to start.
    pub fn elsewhere_now(&mut self, now: Elsewhere, now_ms: u64) -> Option<QueuedMessage> {
        let ended = self.elsewhere.turn.is_some() && now.turn.is_none();
        self.elsewhere = now;
        if !ended || self.busy() || self.queue.is_empty() {
            return None;
        }
        let next = self.queue.remove(0);
        self.turns
            .push(Turn::new(next.text.clone(), next.attachments.clone(), now_ms));
        Some(next)
    }

    /// A session opened with the turns it already has: what they spent counts, and how full
    /// the context is is what the provider last reported, or else the engine's estimate,
    /// until a turn here reports it.
    pub fn reopened(key: Option<String>, folder: String, saved: Conversation) -> Self {
        let reported = last_context(&saved.turns);
        Self {
            key,
            title: saved.title,
            folder,
            spent: Spent::of_saved(saved.turns.iter()),
            context: reported.or(saved.context),
            context_estimated: reported.is_none() && saved.context.is_some(),
            turns: saved.turns,
            started_ms: saved.started_ms,
            plan: saved.plan,
            left_in: saved.mode,
            ..Self::new("")
        }
    }

    /// The turns before the ones the session was opened with came in; `spent` is what they
    /// spent and `estimate` how full the engine reckons all of the saved turns make the context.
    pub fn older_came(&mut self, older: Older, spent: Spent, estimate: Option<(u64, u64)>) {
        if !self.turns.fill(older) {
            return;
        }
        self.spent.add(spent);
        self.know_context(estimate);
    }

    /// Takes the engine's `estimate` when no provider said how full the context is.
    fn know_context(&mut self, estimate: Option<(u64, u64)>) {
        if self.context.is_none() && self.turns.whole() {
            let reported = last_context(&self.turns);
            self.context = reported.or(estimate);
            self.context_estimated = reported.is_none() && estimate.is_some();
        }
    }

    /// When the session began, in ms since the epoch: when its first turn was asked.
    pub fn began_ms(&self) -> Option<u64> {
        let first = || self.turns.iter().next().map(|t| t.asked_ms);
        Some(self.started_ms).filter(|ms| *ms > 0).or_else(first)
    }

    /// The chat's engine is ready; `came` are the turns saved since the window read the
    /// others, by the other program, which go ahead of a turn that was sent meanwhile.
    /// `estimate` is how full all of them make the context.
    pub fn ready(&mut self, came: Vec<Turn>, estimate: Option<(u64, u64)>) {
        self.starting = false;
        if !came.is_empty() {
            self.followed(came, Place::Terminal);
        }
        self.know_context(estimate);
    }

    /// Takes in turns the other program saved into the session, typed in `place`.
    pub fn followed(&mut self, turns: Vec<Turn>, place: Place) {
        self.spent.add(Spent::of_saved(&turns));
        self.turns.put_in(turns.into_iter().map(|mut t| {
            t.typed_in = Some(place);
            t
        }));
    }

    /// What the session is doing.
    pub fn status(&self) -> Status {
        if self.approval.is_some() || self.questions.is_some() {
            Status::NeedsYou
        } else if self.busy() {
            Status::Working
        } else if matches!(
            self.turns.last().and_then(|t| t.end.as_ref()),
            Some(TurnEnd::Failed(_) | TurnEnd::NoRoute(_))
        ) {
            Status::Failed
        } else {
            Status::Idle
        }
    }

    /// What to do with a message the person sends: start a turn now, or queue it behind the
    /// running one. Empty messages do nothing.
    pub fn submit(&mut self, text: &str, attachments: Vec<String>, now_ms: u64) -> Submitted {
        let text = text.trim();
        if text.is_empty() && attachments.is_empty() {
            return Submitted::Nothing;
        }
        if self.must_wait() {
            self.queue.push(QueuedMessage::new(text, attachments));
            return Submitted::Queued;
        }
        if self.turns.is_empty() && self.title == NEW_CHAT {
            self.title = title_from(text);
        }
        self.turns.push(Turn::new(text, attachments, now_ms));
        self.stopping = false;
        Submitted::Started(text.to_owned())
    }

    /// Takes in one event of the running turn. When it ends, the next queued message is
    /// returned to start; the answer to a running wait is dropped with the turn.
    pub fn apply(&mut self, event: TurnEvent, now_ms: u64) -> Option<QueuedMessage> {
        if let TurnEvent::Context { used, window } = event {
            self.context = Some((used, window));
            self.context_estimated = false;
            if let Some(turn) = self.turns.last_mut().filter(|t| t.running()) {
                turn.apply(event, now_ms);
            }
            return None;
        }
        if let TurnEvent::Spent(tokens) = event {
            if let Some(turn) = self.turns.last_mut().filter(|t| t.running()) {
                turn.apply(TurnEvent::Spent(tokens), now_ms);
            }
            let s = &mut self.spent;
            s.turns = s.turns.saturating_add(1);
            match tokens {
                Some((input, output)) => {
                    s.input = s.input.saturating_add(input);
                    s.output = s.output.saturating_add(output);
                }
                None => s.unreported = s.unreported.saturating_add(1),
            }
            return None;
        }
        let ended = matches!(event, TurnEvent::Ended(_));
        if self.stopping && matches!(event, TurnEvent::Text(_) | TurnEvent::Thinking(_)) {
            return None;
        }
        if ended {
            self.stopping = false;
        }
        let turn = self.turns.last_mut().filter(|t| t.running())?;
        turn.apply(event, now_ms);
        if !ended {
            return None;
        }
        self.approval = None;
        self.questions = None;
        let took = self.turns.last().and_then(|t| t.took_ms).unwrap_or(0);
        self.spent.ms = self.spent.ms.saturating_add(took);
        if self.queue.is_empty() {
            None
        } else {
            let next = self.queue.remove(0);
            self.turns
                .push(Turn::new(next.text.clone(), next.attachments.clone(), now_ms));
            Some(next)
        }
    }

    /// The person asked the running turn to stop. Until it ends, more answer text and thinking
    /// from it are dropped, and its answer is cut to the first `shown` bytes, what was on
    /// screen, rounded down to a whole character (kept whole with `None`). False when no turn runs.
    pub fn stop(&mut self, shown: Option<usize>) -> bool {
        let Some(turn) = self.turns.last_mut().filter(|t| t.running()) else {
            return false;
        };
        if let Some(mut at) = shown.filter(|&at| at < turn.answer.len()) {
            while !turn.answer.is_char_boundary(at) {
                at -= 1;
            }
            turn.answer.truncate(at);
        }
        self.stopping = true;
        true
    }

    /// How full the context is, 0 to 100.
    pub fn context_percent(&self) -> Option<u8> {
        let (used, window) = self.context?;
        if window == 0 {
            return None;
        }
        let pct = used.saturating_mul(100) / window;
        Some(u8::try_from(pct.min(100)).unwrap_or(100))
    }
}

/// How full the context was after the newest saved turn whose provider said, as a window open
/// all along would show it: turns that got no answer after it leave it as it was, but an
/// answered turn that didn't say makes it unknown.
fn last_context(turns: &Turns) -> Option<(u64, u64)> {
    for turn in turns.iter().rev() {
        if turn.context.is_some() {
            return turn.context;
        }
        if turn.end == Some(TurnEnd::Done) {
            return None;
        }
    }
    None
}

/// What [`Session::submit`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Submitted {
    /// Nothing to send.
    Nothing,
    /// A turn starts with this text.
    Started(String),
    /// It waits behind the running turn.
    Queued,
}

/// A title from a first message: its first line, cut at a word near 48 characters.
pub fn title_from(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() <= 48 {
        return line.to_owned();
    }
    let cut: String = line.chars().take(48).collect();
    match cut.rfind(' ') {
        Some(i) if i > 20 => format!("{}…", cut.get(..i).unwrap_or(&cut)),
        _ => format!("{cut}…"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_projects_limit_holds_the_mode_and_says_so_once() {
        let limit = |most| Some(Limit { most, file: ".kael/team.json".into(), broken: None });
        let mut s = Session { mode: Mode::Auto, ..Session::new("/w") };
        assert!(s.limited(limit(Mode::Ask)).is_some(), "it leaves Full auto");
        assert_eq!(s.mode, Mode::Ask);
        assert_eq!(s.limited(limit(Mode::Ask)), None, "nothing changes");
        assert!(!s.set_mode(Mode::Edit));
        assert_eq!(s.mode, Mode::Ask);
        assert!(s.set_mode(Mode::Plan));
        assert_eq!(s.limited(None), None);
        assert!(s.set_mode(Mode::Auto));
    }

    #[test]
    fn edit_is_offered_only_while_it_is_on() {
        for on in [Mode::Ask, Mode::Plan, Mode::Auto] {
            assert_eq!(Mode::offered(on), [Mode::Ask, Mode::Plan, Mode::Auto]);
        }
        assert_eq!(Mode::offered(Mode::Edit), Mode::ALL);
    }

    #[test]
    fn a_build_goes_back_to_the_mode_the_person_stood_in_before_plan() {
        let mut modes = Modes::default();
        assert_eq!(modes.to_build(Mode::Plan), Mode::Ask, "nothing known");
        assert_eq!(modes.to_build(Mode::Auto), Mode::Auto, "another mode stays");
        modes.note(Mode::Ask, 1_000);
        modes.note(Mode::Auto, 9_000);
        modes.note(Mode::Plan, 9_500);
        assert_eq!(modes.to_build(Mode::Plan), Mode::Ask, "Auto was only passed on the way");
        let mut modes = Modes::default();
        modes.note(Mode::Edit, 1_000);
        modes.note(Mode::Plan, 1_500);
        assert_eq!(modes.to_build(Mode::Plan), Mode::Edit, "the mode it started in");
    }

    fn reopened(turns: Vec<Turn>, context: Option<(u64, u64)>) -> Session {
        let saved = Conversation {
            title: "t".into(),
            turns: turns.into(),
            context,
            ..Conversation::default()
        };
        Session::reopened(Some("k".into()), "/src".into(), saved)
    }

    #[test]
    fn a_ready_engine_adds_only_what_the_window_did_not_show_yet() {
        let turn = |prompt: &str| Turn {
            end: Some(TurnEnd::Done),
            ..Turn::new(prompt, vec![], 1)
        };
        let saved = vec![turn("one"), turn("two")];
        let prompts = |s: &Session| -> Vec<String> {
            s.turns.iter().map(|t| t.prompt.clone()).collect()
        };
        let open = || Session {
            starting: true,
            ..reopened(saved.clone(), None)
        };
        let mut s = open();
        s.ready(vec![], Some((10, 100)));
        assert_eq!((prompts(&s).len(), s.starting), (2, false));
        assert_eq!((s.context, s.context_estimated), (Some((10, 100)), true));

        // The terminal saved a turn and the person sent one before the engine was ready.
        let mut s = open();
        s.submit("mine", vec![], 5);
        s.ready(vec![turn("theirs")], None);
        assert_eq!(prompts(&s), ["one", "two", "theirs", "mine"]);
        assert_eq!(s.turns[2].typed_in, Some(Place::Terminal));
        assert!(s.busy(), "the message sent still runs");
    }

    #[test]
    fn what_older_turns_spent_and_how_full_they_make_the_context_count_once_they_are_in() {
        let ended = |prompt: &str, tokens| Turn {
            end: Some(TurnEnd::Done),
            took_ms: Some(1_000),
            tokens,
            ..Turn::new(prompt, vec![], 7)
        };
        let saved = Conversation {
            turns: Turns::newest(2, vec![ended("c", Some((5, 1)))]),
            started_ms: 3,
            ..Conversation::default()
        };
        let mut s = Session::reopened(Some("k".into()), "/src".into(), saved);
        assert_eq!((s.spent.turns, s.began_ms(), s.context), (1, Some(3), None));
        s.ready(vec![], Some((40, 100)));
        assert_eq!(s.context, None, "a turn still to come may know better");
        let before = vec![ended("a", None), ended("b", Some((10, 2)))];
        let spent = Spent::of_saved(&before);
        s.older_came(Older::new(before.clone()), spent, Some((40, 100)));
        let all = Spent {
            turns: 3,
            input: 15,
            output: 3,
            unreported: 1,
            ms: 3_000,
        };
        assert_eq!((s.spent, s.context, s.context_estimated), (all, Some((40, 100)), true));
        s.older_came(Older::new(before), spent, None);
        assert_eq!((s.spent, s.turns.count()), (all, 3), "they count once");
    }

    #[test]
    fn what_turns_spend_adds_up_and_turns_without_counts_are_named() {
        let mut s = Session::new("/src");
        let _ = s.submit("first", vec![], 0);
        s.apply(TurnEvent::Spent(Some((1_000, 200))), 10);
        s.apply(TurnEvent::Ended(TurnEnd::Done), 4_000);
        let _ = s.submit("second", vec![], 5_000);
        s.apply(TurnEvent::Spent(None), 6_000);
        s.apply(TurnEvent::Ended(TurnEnd::Done), 7_000);
        assert_eq!(
            s.spent,
            Spent {
                turns: 2,
                input: 1_000,
                output: 200,
                unreported: 1,
                ms: 6_000,
            }
        );
    }

    #[test]
    fn a_reopened_session_counts_its_saved_turns_without_tokens() {
        let mut done = Turn::new("first", vec![], 1_000);
        done.took_ms = Some(4_000);
        done.end = Some(TurnEnd::Done);
        let mut unknown = Turn::new("older, saved before times were kept", vec![], 0);
        unknown.end = Some(TurnEnd::Stopped);
        let mut s = reopened(vec![unknown, done],
            Some((30_000, 200_000)),
        );
        assert_eq!(
            s.spent,
            Spent {
                turns: 2,
                input: 0,
                output: 0,
                unreported: 2,
                ms: 4_000
            }
        );
        assert!(s.context_estimated);
        assert_eq!(s.context_percent(), Some(15));

        let _ = s.submit("next", vec![], 10_000);
        s.apply(
            TurnEvent::Context {
                used: 40_000,
                window: 200_000,
            },
            11_000,
        );
        s.apply(TurnEvent::Spent(Some((900, 100))), 11_000);
        s.apply(TurnEvent::Ended(TurnEnd::Done), 12_000);
        assert!(
            !s.context_estimated,
            "a provider's count replaces the estimate"
        );
        assert_eq!(
            s.spent,
            Spent {
                turns: 3,
                input: 900,
                output: 100,
                unreported: 2,
                ms: 6_000
            }
        );

        let mut theirs = Turn::new("typed in the terminal", vec![], 13_000);
        theirs.took_ms = Some(1_000);
        s.followed(vec![theirs], Place::Terminal);
        assert_eq!(
            (s.spent.turns, s.spent.unreported, s.spent.ms),
            (4, 3, 7_000)
        );
    }

    #[test]
    fn a_reopened_session_counts_the_tokens_kept_with_its_turns_and_their_last_context() {
        let counted = |tokens, context| {
            let mut t = Turn::new("asked", vec![], 1_000);
            t.took_ms = Some(2_000);
            t.end = Some(TurnEnd::Done);
            t.tokens = tokens;
            t.context = context;
            t
        };
        let mut failed = counted(None, None);
        failed.end = Some(TurnEnd::Failed("segmentation fault".into()));
        let turns = vec![
            counted(Some((1_000, 100)), Some((20_000, 200_000))),
            counted(Some((3_000, 200)), Some((50_000, 200_000))),
            failed,
        ];
        let mut s = reopened(turns, Some((9, 200_000)));
        assert_eq!(
            s.spent,
            Spent {
                turns: 3,
                input: 4_000,
                output: 300,
                unreported: 1,
                ms: 6_000
            }
        );
        assert_eq!(
            s.context,
            Some((50_000, 200_000)),
            "the provider's count after the last answer, not the estimate"
        );
        assert!(!s.context_estimated);
        assert_eq!(s.context_percent(), Some(25));

        let _ = s.submit("one more", vec![], 10_000);
        s.apply(
            TurnEvent::Context {
                used: 60_000,
                window: 200_000,
            },
            11_000,
        );
        s.apply(TurnEvent::Spent(Some((500, 50))), 11_000);
        s.apply(TurnEvent::Ended(TurnEnd::Done), 12_000);
        assert_eq!(
            s.spent,
            Spent {
                turns: 4,
                input: 4_500,
                output: 350,
                unreported: 1,
                ms: 8_000
            },
            "every turn adds up"
        );
        let last = s.turns.last().map(|t| (t.tokens, t.context));
        assert_eq!(
            last,
            Some((Some((500, 50)), Some((60_000, 200_000)))),
            "a turn here keeps its counts too"
        );

        let unknown_after = vec![
            counted(Some((1, 1)), Some((20_000, 200_000))),
            counted(None, None),
        ];
        let s = reopened(unknown_after,
            Some((30_000, 200_000)),
        );
        assert_eq!(
            (s.context, s.context_estimated),
            (Some((30_000, 200_000)), true),
            "an answer that didn't say leaves the estimate"
        );
    }

    #[test]
    fn a_message_during_a_turn_queues_and_starts_when_it_ends() {
        let mut s = Session::new("/src");
        assert_eq!(
            s.submit("first", vec![], 0),
            Submitted::Started("first".into())
        );
        assert_eq!(
            s.submit("second", vec!["/tmp/shot.png".into()], 1),
            Submitted::Queued
        );
        assert_eq!(s.status(), Status::Working);
        let next = s.apply(TurnEvent::Ended(TurnEnd::Done), 2);
        assert_eq!(
            next,
            Some(QueuedMessage::new("second", vec!["/tmp/shot.png".into()]))
        );
        assert_eq!(s.turns.count(), 2);
        assert_eq!(s.turns[1].attachments, vec!["/tmp/shot.png"]);
        assert!(s.queue.is_empty());
        assert!(s.busy());
    }

    #[test]
    fn an_attachment_only_message_queues_and_keeps_its_files() {
        let mut s = Session::new("/src");
        let _ = s.submit("first", vec![], 0);
        assert_eq!(
            s.submit("  ", vec!["/tmp/a.png".into(), "/tmp/b.png".into()], 1),
            Submitted::Queued
        );
        let next = s.apply(TurnEvent::Ended(TurnEnd::Done), 2);
        assert_eq!(
            next,
            Some(QueuedMessage::new(
                "",
                vec!["/tmp/a.png".into(), "/tmp/b.png".into()]
            ))
        );
        assert_eq!(s.turns[1].attachments, vec!["/tmp/a.png", "/tmp/b.png"]);
    }

    #[test]
    fn no_answer_text_shows_after_stop() {
        let mut s = Session::new("/src");
        let _ = s.submit("go", vec![], 0);
        s.apply(TurnEvent::Text("Hello wor".into()), 1);
        assert!(s.stop(Some(5)));
        assert_eq!(s.turns[0].answer, "Hello");
        s.apply(TurnEvent::Text("ld, and more".into()), 2);
        s.apply(TurnEvent::Thinking("still going".into()), 3);
        assert_eq!(s.turns[0].answer, "Hello");
        assert!(s.turns[0].reasoning.is_empty());
        s.apply(TurnEvent::Ended(TurnEnd::Stopped), 4);
        assert!(!s.stopping);
        assert!(!s.stop(None));
        let _ = s.submit("again", vec![], 5);
        s.apply(TurnEvent::Text("new answer".into()), 6);
        assert_eq!(s.turns[1].answer, "new answer");
    }

    #[test]
    fn stop_cuts_the_answer_on_a_character_boundary() {
        let mut s = Session::new("/src");
        let _ = s.submit("go", vec![], 0);
        s.apply(TurnEvent::Text("añb".into()), 1);
        s.stop(Some(2));
        assert_eq!(s.turns[0].answer, "a");
        s.apply(TurnEvent::Ended(TurnEnd::Stopped), 2);
    }

    #[test]
    fn the_first_message_names_a_new_session() {
        let mut s = Session::new("/src");
        s.submit(
            "Fix the empty input error in the parser please, it crashes on blank lines",
            vec![],
            0,
        );
        assert_eq!(s.title, "Fix the empty input error in the parser please,…");
    }

    #[test]
    fn a_failed_turn_marks_the_session_failed_and_a_wait_marks_it_needs_you() {
        let mut s = Session::new("/src");
        s.submit("go", vec![], 0);
        s.questions = Some(super::super::asks::Questions {
            id: 1,
            ..Default::default()
        });
        assert_eq!(s.status(), Status::NeedsYou);
        s.apply(TurnEvent::Ended(TurnEnd::Failed("boom".into())), 1);
        assert_eq!(s.status(), Status::Failed);
        assert!(s.questions.is_none());
    }

    #[test]
    fn context_fullness_is_a_percentage() {
        let mut s = Session::new("/src");
        s.apply(
            TurnEvent::Context {
                used: 124_000,
                window: 200_000,
            },
            0,
        );
        assert_eq!(s.context_percent(), Some(62));
    }

    #[test]
    fn a_message_waits_for_a_turn_in_the_terminal_and_goes_when_it_ends() {
        use crate::domain::elsewhere::RunningThere;
        let mut s = Session::new("/src");
        let there = Elsewhere {
            open_in: Some(Place::Terminal),
            turn: Some(RunningThere {
                place: Place::Terminal,
                prompt: "speed up the lexer".into(),
                doing: "Edit src/lexer.rs".into(),
                started_ms: 1,
                by: String::new(),
            }),
        };
        assert_eq!(s.elsewhere_now(there, 2), None);
        assert_eq!(
            s.submit("then this", vec!["/tmp/shot.png".into()], 3),
            Submitted::Queued
        );
        assert!(!s.busy() && s.must_wait());
        let mut saved = Turn::new("speed up the lexer", vec![], 1);
        saved.end = Some(crate::domain::transcript::TurnEnd::Done);
        s.followed(vec![saved], Place::Terminal);
        assert_eq!(s.turns[0].typed_in, Some(Place::Terminal));
        let idle = Elsewhere {
            open_in: Some(Place::Terminal),
            turn: None,
        };
        assert_eq!(
            s.elsewhere_now(idle.clone(), 4),
            Some(QueuedMessage::new("then this", vec!["/tmp/shot.png".into()]))
        );
        assert_eq!(s.turns.count(), 2);
        assert_eq!(s.turns[1].attachments, vec!["/tmp/shot.png"]);
        assert!(s.busy() && s.queue.is_empty());
        assert_eq!(
            s.elsewhere_now(idle, 5),
            None,
            "only when the turn there ends"
        );
    }

    #[test]
    fn turns_that_come_in_during_a_turn_here_go_before_it() {
        let mut s = Session::new("/src");
        s.submit("mine", vec![], 0);
        s.followed(vec![Turn::new("theirs", vec![], 0)], Place::Terminal);
        let prompts: Vec<&str> = s.turns.iter().map(|t| t.prompt.as_str()).collect();
        assert_eq!(prompts, ["theirs", "mine"]);
        assert!(s.busy());
    }

    #[test]
    fn blank_messages_do_nothing() {
        let mut s = Session::new("/src");
        assert_eq!(s.submit("  \n ", vec![], 0), Submitted::Nothing);
        assert!(s.turns.is_empty());
    }
}
