//! A chat this window holds loaded, as the sessions list sees it: the one on screen and those
//! still running, waiting or not yet looked at behind it.

use super::asks::MERGES_WORK;
use super::session::{Session, Status};
use super::team::WorkerState;
use super::transcript::{StepState, TurnEnd};

/// Which chat of this window: stable from the moment it opens, before it is ever saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct ChatId(pub u64);

/// One loaded chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveChat {
    pub id: ChatId,
    /// The engine's key, once saved.
    pub key: Option<String>,
    pub title: String,
    pub folder: String,
    pub status: Status,
    /// What it is doing or waits for, in a few words ("Step 4", "Wants to run a command").
    pub line: String,
    /// It is the one on screen.
    pub on_screen: bool,
    /// Its last turn ended while another chat was on screen, and it hasn't been looked at.
    pub unseen: bool,
    /// When its running turn was asked, or its last one ended, in ms since the epoch.
    pub since_ms: u64,
}

impl LiveChat {
    /// `session` as the list shows it at `now_ms`.
    pub fn of(
        id: ChatId,
        session: &Session,
        on_screen: bool,
        unseen: bool,
        now_ms: u64,
    ) -> Self {
        let since_ms = session.turns.last().map_or(0, |turn| {
            turn.asked_ms.saturating_add(turn.took_ms.unwrap_or(0))
        });
        Self {
            id,
            key: session.key.clone(),
            title: session.title.clone(),
            folder: session.folder.clone(),
            status: session.status(),
            line: line(session, unseen, now_ms),
            on_screen,
            unseen,
            since_ms,
        }
    }
}

impl Session {
    /// Whether the person would miss the chat if it left the list while another is on screen:
    /// something runs, waits on them or is queued in it, its last turn ended `unseen`, or it
    /// holds turns that are saved nowhere yet.
    pub fn wanted_behind(&self, unseen: bool) -> bool {
        let unsaved = self.key.is_none() && !self.turns.is_empty();
        let waits = !self.queue.is_empty();
        self.busy() || self.status() == Status::NeedsYou || waits || unseen || unsaved
    }

    /// Nothing was ever asked in it and nothing waits to be: only its message box may hold
    /// something.
    pub fn untouched(&self) -> bool {
        self.key.is_none() && self.turns.is_empty() && self.queue.is_empty()
    }
}

/// How long a message waits for the engine before the chat says that it does.
const SLOW_START_MS: u64 = 1_500;

/// Whether a message has waited at `now_ms` for the chat's engine long enough to say so.
pub fn slow_start(session: &Session, now_ms: u64) -> bool {
    session.starting
        && session
            .running()
            .is_some_and(|turn| now_ms.saturating_sub(turn.asked_ms) >= SLOW_START_MS)
}

/// What a turn that has no model yet waits for: the engine to be ready, or the choice.
pub fn before_a_model(session: &Session, now_ms: u64) -> &'static str {
    if slow_start(session, now_ms) {
        "Getting ready"
    } else {
        "Choosing a model"
    }
}

fn line(session: &Session, unseen: bool, now_ms: u64) -> String {
    match session.status() {
        Status::NeedsYou => needs_line(session).into(),
        Status::Working => working_line(session, now_ms),
        Status::Failed => match session.turns.last().and_then(|t| t.end.as_ref()) {
            Some(TurnEnd::NoRoute(_)) => "No model could finish".into(),
            _ => "Stopped with an error".into(),
        },
        Status::Idle if unseen => "Finished".into(),
        Status::Idle if stopped(session) => "Stopped".into(),
        Status::Idle => match session.turns.count() {
            0 => "No turns yet".into(),
            1 => "1 turn".into(),
            n => format!("{n} turns"),
        },
    }
}

/// Whether the person stopped its last turn.
fn stopped(session: &Session) -> bool {
    let end = session.turns.last().and_then(|t| t.end.as_ref());
    end == Some(&TurnEnd::Stopped)
}

/// What the chat waits on the person for.
fn needs_line(session: &Session) -> &'static str {
    if session.questions.is_some() {
        return "Has a question for you";
    }
    match session.approval.as_ref().map(|a| a.tool.as_str()) {
        Some("Bash" | "Shell" | "run_command" | "exec") => "Wants to run a command",
        Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "apply_patch") => {
            "Wants to change a file"
        }
        Some(MERGES_WORK) => "Wants to merge a worker's changes",
        Some(_) => "Wants your OK",
        None => "Needs you",
    }
}

/// What the running turn is doing.
fn working_line(session: &Session, now_ms: u64) -> String {
    let at_work = |state| matches!(state, WorkerState::Running | WorkerState::Starting);
    if session.workers.iter().any(|w| at_work(w.state)) {
        let failed = |w: &&super::team::Worker| w.state != WorkerState::Failed;
        let n = session.workers.iter().filter(failed).count();
        return format!("Team of {n} working");
    }
    match session.running() {
        Some(turn) if turn.steps.last().is_some_and(|s| s.state == StepState::Running) => {
            format!("Step {}", turn.steps.len())
        }
        Some(turn) if turn.route.is_none() || slow_start(session, now_ms) => {
            before_a_model(session, now_ms).into()
        }
        Some(turn) => turn.activity().into(),
        None => "Working".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asks::{Approval, Questions};
    use crate::domain::transcript::{Route, TurnEvent};

    fn asked(starting: bool) -> Session {
        let mut s = Session::new("/work/kael");
        s.starting = starting;
        s.submit("Fix the parser", vec![], 1_000);
        s
    }

    fn shown(s: &Session, unseen: bool, now: u64) -> LiveChat {
        LiveChat::of(ChatId(1), s, false, unseen, now)
    }

    #[test]
    fn a_running_chat_says_what_it_is_on() {
        let mut s = asked(false);
        assert_eq!(shown(&s, false, 9_000).line, "Choosing a model");
        s.apply(TurnEvent::Routed(Route::default()), 1_100);
        s.apply(TurnEvent::StepStarted("Read a.rs".into()), 1_200);
        let live = shown(&s, false, 9_000);
        assert_eq!((live.line.as_str(), live.status), ("Step 1", Status::Working));
        assert_eq!(live.since_ms, 1_000, "since it was asked");
        s.approval = Some(Approval {
            tool: "Bash".into(),
            ..Approval::default()
        });
        assert_eq!(shown(&s, false, 9_000).line, "Wants to run a command");
        s.approval = None;
        s.questions = Some(Questions::default());
        assert_eq!(shown(&s, false, 9_000).line, "Has a question for you");
    }

    #[test]
    fn a_message_that_waits_long_for_the_engine_says_so() {
        let mut s = asked(true);
        assert_eq!(shown(&s, false, 2_000).line, "Choosing a model");
        assert_eq!(shown(&s, false, 2_500).line, "Getting ready");
        s.ready(vec![], None);
        assert_eq!(shown(&s, false, 9_000).line, "Choosing a model");
    }

    #[test]
    fn a_chat_leaves_the_list_only_when_nothing_in_it_would_be_missed() {
        let mut s = Session::new("/work/kael");
        assert!(s.untouched() && !s.wanted_behind(false));
        s.submit("Fix the parser", vec![], 1_000);
        assert!(!s.untouched() && s.wanted_behind(false), "it runs");
        s.apply(TurnEvent::Ended(TurnEnd::Done), 4_000);
        assert!(s.wanted_behind(false), "it was never saved");
        s.key = Some("k".into());
        assert!(!s.wanted_behind(false));
        assert!(s.wanted_behind(true), "it ended while another was on screen");
        let live = shown(&s, true, 9_000);
        assert_eq!((live.line.as_str(), live.since_ms), ("Finished", 4_000));
        s.queue.push(crate::domain::session::QueuedMessage::new("next", vec![]));
        assert!(s.wanted_behind(false), "a message waits in it");
    }

    #[test]
    fn a_failed_turn_says_how() {
        let mut s = asked(false);
        s.apply(TurnEvent::Ended(TurnEnd::NoRoute("none".into())), 2_000);
        assert_eq!(shown(&s, true, 3_000).line, "No model could finish");
    }

    #[test]
    fn a_turn_the_person_stopped_is_not_called_finished() {
        let mut s = asked(false);
        s.apply(TurnEvent::Ended(TurnEnd::Stopped), 2_000);
        assert_eq!(shown(&s, false, 3_000).line, "Stopped");
    }
}
