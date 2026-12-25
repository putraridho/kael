//! What the window asks of the engine and what it hears back. The window never touches the
//! engine itself: it sends [`Command`]s through an [`EnginePort`] and folds the [`Update`]s it
//! receives into its [`Session`](crate::domain::session::Session).

use std::path::{Path, PathBuf};

use crate::domain::allowed::{Group, What};
use crate::domain::asks::{Approval, ApprovalAnswer, Questions, Reply};
use crate::domain::connections::Connections;
use crate::domain::limit::Limit;
use crate::domain::session::{
    Check, Conversation, Effort, Mode, Pick, SessionMark, SessionRow, Spent,
};
use crate::domain::palette::find::Hit;
use crate::domain::plan::{Plan, PlanChange};
pub use crate::domain::transcript::Canned;
use crate::domain::transcript::{Turn, TurnEvent};
use crate::domain::turns::Older;

/// How the next turn is steered, sent with every message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Steer {
    pub mode: Mode,
    pub pick: Pick,
    pub effort: Effort,
    pub orchestrate: bool,
    /// Ask the model for its reasoning, and show it; kept as jev-code's `/thinking`.
    pub reasoning: bool,
    /// How the turn's changes are checked; kept as jev-code's `/verify`.
    pub check: Check,
}

/// One of the choices in a [`Steer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteerPart {
    Mode,
    Model,
    Effort,
    Helpers,
    Reasoning,
    Check,
}

impl Steer {
    /// Takes over `choice` from `other`, and leaves the rest.
    pub fn take(&mut self, choice: SteerPart, other: &Self) {
        match choice {
            SteerPart::Mode => self.mode = other.mode,
            SteerPart::Model => self.pick.clone_from(&other.pick),
            SteerPart::Effort => self.effort = other.effort,
            SteerPart::Helpers => self.orchestrate = other.orchestrate,
            SteerPart::Reasoning => self.reasoning = other.reasoning,
            SteerPart::Check => self.check.clone_from(&other.check),
        }
    }
}

/// Something the window asks the engine to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Open a folder: a new session, or a saved one by its key. The engine starts once the
    /// chat has been on screen a moment, or something needs it.
    Open {
        folder: String,
        resume: Option<String>,
        /// How many turns its log had when the window read it.
        shown: usize,
        /// The mode it opens in.
        mode: Mode,
    },
    /// The person picked another mode for the chat. It counts at once: a running turn goes on in
    /// it, and the chat is saved in it.
    Mode(Mode),
    /// Keep a choice for the next session, here and in jev-code.
    Keep {
        steer: Steer,
        /// The one of them the person picked. The others stay as they are kept: they may have been
        /// picked since in the terminal, or in another chat.
        choice: SteerPart,
        /// How many of these the window has sent with this one, from all its chats: the last
        /// one made is the one kept, whichever chat's engine is quicker.
        keeps: u64,
    },
    /// Have an AI, by its id, take turns or not from now on, here and in jev-code.
    Switch { provider: String, on: bool },
    /// Ask each AI again whether it can take turns: the person may have signed in since.
    LookAgain,
    /// Run a turn.
    Send {
        text: String,
        attachments: Vec<String>,
        steer: Steer,
    },
    /// Run a shell command typed as `!command`, in the session's folder. What it prints goes
    /// ahead of the next message.
    Shell { command: String },
    /// Run a turn that does git work.
    Canned {
        ask: Canned,
        /// What the person said about it: only a commit has room for that.
        words: Option<String>,
        steer: Steer,
    },
    /// Summarise the session; the next message starts a fresh one from the summary.
    Compact {
        /// What the summary should keep above all.
        focus: Option<String>,
    },
    /// Stop the running turn.
    Stop,
    /// Answer the approval the turn waits on.
    Approve { id: u64, answer: ApprovalAnswer },
    /// Answer the AI's questions.
    Answer { id: u64, replies: Vec<Reply> },
    /// Undo the last turn's edits.
    Undo,
    /// Rename the session.
    Rename(String),
    /// Change the plan beside the chat as the person did by hand, also while a turn runs.
    Plan(PlanChange),
    /// The chat is on screen now, or isn't any more.
    Shown(bool),
    /// The chat, saved under `key`, was archived or deleted: stop what runs in it and let it
    /// go, without saving it again.
    Forget { key: Option<String> },
}

/// A provider jev-code can route to, and whether it's ready.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    /// Its id ("claude").
    pub id: String,
    /// Its name ("Claude").
    pub name: String,
    /// Whether a turn can run on it now.
    pub ready: bool,
    /// Why not, or its plan.
    pub detail: String,
    /// When the usage limit it hit is over, in ms since the epoch.
    pub back_ms: Option<u64>,
    /// It didn't say when that is: `back_ms` is when jev-code tries it again.
    pub guess: bool,
    /// Whether it is installed and signed in, so only something else can keep it from turns.
    pub set_up: bool,
    /// The person turned it off, here or in the terminal.
    pub off: bool,
    /// The command that signs in to it, when that is what it needs.
    pub sign_in: Option<&'static str>,
}

impl Provider {
    /// When it is back, while it is past its usage limit at `now_ms`.
    pub fn limited(&self, now_ms: u64) -> Option<u64> {
        self.back_ms.filter(|back| *back > now_ms)
    }
}

/// One rate-limit window of a plan (for example `5h` or `7d`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanWindow {
    /// Window label, such as `5h` or `7d`.
    pub window: String,
    /// Share used, 0 to 100.
    pub used: u8,
    /// When it resets, in ms since the epoch.
    pub resets_ms: Option<u64>,
}

/// How much of a plan's window is used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRow {
    /// The provider's name.
    pub provider: String,
    /// Primary window label, such as `5h` or `7d`.
    pub window: String,
    /// Share used, 0 to 100.
    pub used: u8,
    /// When it resets, in ms since the epoch.
    pub resets_ms: Option<u64>,
    /// Second window of the same plan, when reported (for example `5h` alongside `7d`).
    pub other: Option<PlanWindow>,
}

impl PlanRow {
    /// The reading as it stands at `now_ms`. A window whose reset time has passed says nothing
    /// about now (its share is from before the reset), so it is left out, and the plan's other
    /// window takes its place. `None` when no window is current. A window with no reset time
    /// is always current.
    #[must_use]
    pub fn as_of(&self, now_ms: u64) -> Option<PlanRow> {
        let current = |resets: Option<u64>| resets.is_none_or(|at| at > now_ms);
        let other = self.other.clone().filter(|o| current(o.resets_ms));
        if current(self.resets_ms) {
            return Some(PlanRow {
                other,
                ..self.clone()
            });
        }
        other.map(|o| PlanRow {
            provider: self.provider.clone(),
            window: o.window,
            used: o.used,
            resets_ms: o.resets_ms,
            other: None,
        })
    }
}

/// Something the engine tells the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// The most the chat's project allows, when it says; read again before each turn.
    Limit(Option<Limit>),
    /// The mode picked for the chat in another program that has it open; it counts here too, unless
    /// the person has picked one here since the `picks`th.
    PickedElsewhere { mode: Mode, picks: u64 },
    /// The chat's engine is ready.
    Ready {
        /// The turns saved since the window read the others from the store.
        came: Vec<Turn>,
        /// The engine's estimate of the context all its turns fill and the window of the model
        /// the last one ran on; `None` with no turns or no known window.
        context: Option<(u64, u64)>,
    },
    /// The session has another name now, given in another program.
    Titled(String),
    /// An event of the running turn.
    Turn(TurnEvent),
    /// The turn waits for an approval.
    Approval(Approval),
    /// The approval isn't needed any more (answered elsewhere, or the turn moved on).
    ApprovalGone(u64),
    /// The kept mode, model, effort and helpers: at start, and when jev-code changes them.
    /// `keeps` is the number of the window's own [`Command::Keep`] done last by then: with
    /// another one on its way, this is what it's about to replace.
    Steer { steer: Steer, keeps: u64 },
    /// The AI asks questions.
    Questions(Questions),
    /// The questions aren't needed any more.
    QuestionsGone(u64),
    /// The session was saved under this key.
    Saved(String),
    /// The providers and whether each is ready.
    Providers(Vec<Provider>),
    /// Plan use per provider.
    Plans(Vec<PlanRow>),
    /// The models jev-code knows, per provider id.
    Models(Vec<(String, String)>),
    /// The last turn's edits were undone; a line saying what changed.
    Undone(String),
    /// Whether the engine can put back the files of the newest turn (it can once, for a turn
    /// run in this window that changed files): after a turn, an undo and opening a session.
    Undoable(bool),
    /// Something went wrong outside a turn.
    Problem(String),
    /// The session was summarised: the next message starts a fresh one from the summary.
    Compacted { turns: usize },
    /// The workers the turn's planner started, as they are now.
    Workers(Vec<crate::domain::team::Worker>),
    /// The plan beside the chat, as it is now.
    Plan(Plan),
    /// Where else the session is open now, and what runs there.
    Elsewhere(crate::domain::elsewhere::Elsewhere),
    /// Turns another program saved into the session, typed there.
    Followed {
        turns: Vec<Turn>,
        place: crate::domain::elsewhere::Place,
    },
}

/// The engine, as the window sees it.
pub trait EnginePort {
    /// Sends a command; the answer comes back as [`Update`]s.
    fn send(&self, command: Command);
}

/// A saved conversation as it opens.
pub struct Opened {
    pub conversation: Conversation,
    /// Reads the turns before the ones in `conversation`; `None` when it has them all. It takes
    /// longer the longer the session is, so it isn't for the window's own thread.
    pub older: Option<Box<dyn FnOnce() -> OlderRead + Send>>,
}

/// What [`Opened::older`] reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OlderRead {
    pub turns: Older,
    pub spent: Spent,
    /// The engine's estimate of the context all the session's turns fill, and the window.
    pub context: Option<(u64, u64)>,
}

/// How far back at least a saved conversation is read as it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackTo {
    /// To the turn asked then, in ms since the epoch.
    Asked(u64),
    /// This many turns, for one whose time isn't known.
    Last(usize),
}

/// How far a copy of a chat goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ForkEnd {
    /// Up to the first turn asked then or later, in ms since the epoch; to the last with `None`.
    pub until_ms: Option<u64>,
    /// A model works on a turn of the chat now, which is no part of the copy.
    pub one_runs: bool,
}

/// The saved sessions, as the sessions list sees them.
pub trait HistoryPort {
    /// The newest sessions of every folder, pinned first.
    fn sessions(&self, limit: usize) -> Vec<SessionRow>;

    /// Pins, tags or archives the sessions saved under `keys`, all of them or none, in the
    /// store the terminal's `/sessions` uses too. One that a turn runs in elsewhere can't be
    /// archived.
    ///
    /// # Errors
    /// The reason, in words.
    fn mark(&self, keys: &[String], mark: SessionMark) -> Result<(), String>;

    /// Brings the session saved under `key` back when it is archived. Whether it was.
    ///
    /// # Errors
    /// The store's reason, in words.
    fn restore(&self, key: &str) -> Result<bool, String>;

    /// Names the session saved under `key`, which no engine of this window holds; the name
    /// counts as the person's own, so none is made up for it later.
    ///
    /// # Errors
    /// Why it couldn't be named, in words.
    fn rename(&self, key: &str, name: &str) -> Result<(), String>;

    /// Copies the session saved under `key` up to `end`, and gives back the copy's key. What holds
    /// or runs the session goes on with it.
    ///
    /// # Errors
    /// Why there is no copy, in words.
    fn fork(&self, key: &str, end: ForkEnd) -> Result<String, String>;

    /// Deletes the sessions saved under `keys`, all of them or none; how many there were. None
    /// goes while a turn runs in one of them elsewhere: that would save it again.
    ///
    /// # Errors
    /// The reason, in words.
    fn delete(&self, keys: &[String]) -> Result<usize, String>;

    /// The sessions whose title, prompts, replies or tools match every word of `query`, best
    /// match first, at most `limit`, each with where the words were said. No archived ones.
    fn search(&self, query: &str, limit: usize) -> Vec<Hit>;

    /// The archived sessions, newest first, at most `limit`.
    fn archived(&self, limit: usize) -> Vec<SessionRow>;

    /// The conversation saved under `key`, from the store alone, so it can be shown before an
    /// engine is ready; `None` when it isn't saved (any more). Of a long one only the newest
    /// turns are read, as far back as `back_to` at least, and the way to read the ones before
    /// comes with it.
    fn open(&self, key: &str, back_to: Option<BackTo>) -> Option<Opened>;

    /// Whether the session saved under `key` was deleted: `false`, too, when the store can't tell now.
    fn deleted(&self, key: &str) -> bool;

    /// Changes whenever a session is saved, started or removed, in either program, and when
    /// another program opens or leaves one or a turn there starts or ends: cheap to read, so
    /// the list can look often and reload only when it changed.
    fn stamp(&self) -> u64 {
        0
    }
}

/// What the person always allows, as Settings shows it. Each call reads files, so none is for the
/// window's own thread.
pub trait AllowedPort {
    /// What is always allowed in `folder`, then everywhere, then what each of `others` has kept.
    /// A place with nothing kept is left out.
    fn always_allowed(&self, folder: &str, others: &[String]) -> Vec<Group>;

    /// Takes `what`, kept for `folder`, back, and says which folder that was, when it was one that is
    /// there. One that is gone already is no failure.
    ///
    /// # Errors
    /// Why it is still allowed, in words.
    fn take_back(&self, folder: &str, what: &What) -> Result<Option<PathBuf>, String>;

    /// Allows `what` for `folder` again, after [`Self::take_back`] said that it `was` this folder.
    /// The path of another one by now is refused.
    ///
    /// # Errors
    /// Why it isn't, in words.
    fn allow_again(&self, folder: &str, what: &What, was: Option<&Path>) -> Result<(), String>;

    /// Lets the AI work in `dir` too when it works in `folder`. One that is there already is no
    /// failure.
    ///
    /// # Errors
    /// Why it may not, in words.
    fn add_folder(&self, folder: &str, dir: &Path) -> Result<(), String>;

    /// The most the project in `folder` allows, when it says.
    fn limit(&self, folder: &str) -> Option<Limit>;
}

/// What the AIs can use besides their own tools, as Settings shows it. Each call reads files, so
/// none is for the window's own thread; none starts a server.
pub trait ConnectionsPort {
    /// The servers and skills there are in `folder`.
    fn connections(&self, folder: &str) -> Connections;

    /// Turns the skill `name` on or off, here and in every other folder.
    ///
    /// # Errors
    /// Why it is as it was, in words.
    fn switch_skill(&self, folder: &str, name: &str, on: bool) -> Result<(), String>;
}

/// An AI that needs a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyOf {
    /// Its id ("deepseek").
    pub provider: String,
    /// The last four characters of the key it has, or nothing of one too short to show a part
    /// of; `None` when it has no key.
    pub ending: Option<String>,
    /// Whether the shell sets the key. That one counts before a key kept here.
    pub from_shell: bool,
}

/// The keys of the AIs that need one, in the file the terminal reads them from too.
pub trait KeysPort {
    /// Every AI that needs a key, with what there is to tell its key by.
    fn keys(&self) -> Vec<KeyOf>;

    /// Keeps `key`, as it was typed or pasted, for the AI with the id `provider`.
    ///
    /// # Errors
    /// Why it isn't kept, in words that never hold the key.
    fn keep(&self, provider: &str, key: &str) -> Result<(), String>;

    /// Takes out the key of the AI with the id `provider`. One that is gone already is no failure.
    ///
    /// # Errors
    /// Why there is still a key, in words.
    fn forget(&self, provider: &str) -> Result<(), String>;
}

/// What a turn may cost, kept in the file the terminal's `/failover` uses too.
pub trait SpendingPort {
    /// Whether a turn may go on with an AI that costs money once the plans run out.
    ///
    /// # Errors
    /// Why that isn't known, in words.
    fn paid(&self) -> Result<bool, String>;

    /// Keeps whether it may.
    ///
    /// # Errors
    /// Why it is as it was, in words.
    fn set_paid(&self, on: bool) -> Result<(), String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(resets_ms: Option<u64>, other: Option<PlanWindow>) -> PlanRow {
        PlanRow {
            provider: "Codex".into(),
            window: "5h".into(),
            used: 13,
            resets_ms,
            other,
        }
    }

    fn week(resets_ms: Option<u64>) -> PlanWindow {
        PlanWindow {
            window: "7d".into(),
            used: 40,
            resets_ms,
        }
    }

    #[test]
    fn a_window_that_has_reset_is_left_out() {
        assert_eq!(row(Some(1_000), None).as_of(2_000), None);
        assert_eq!(
            row(Some(3_000), None).as_of(2_000),
            Some(row(Some(3_000), None))
        );
        assert_eq!(
            row(None, None).as_of(2_000),
            Some(row(None, None)),
            "no reset time: current"
        );
    }

    #[test]
    fn the_other_window_stays_or_takes_over() {
        assert_eq!(
            row(Some(3_000), Some(week(Some(1_000)))).as_of(2_000),
            Some(row(Some(3_000), None))
        );
        let took_over = row(Some(1_000), Some(week(Some(9_000)))).as_of(2_000);
        assert_eq!(
            took_over.map(|r| (r.window, r.used, r.other)),
            Some(("7d".into(), 40, None))
        );
    }
}
