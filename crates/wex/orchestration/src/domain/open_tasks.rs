//! The pieces of a conversation that its planner handed out and nobody has collected yet, as
//! Kael reads them to call the planner back.

use super::grilling::GrillMode;
use super::worker::Owner;

/// The open pieces of one conversation, as its delegate server last counted them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenTasks {
    /// Still being worked on (or tested).
    pub running: usize,
    /// Ended, and waiting for the planner to collect them.
    pub ended: usize,
    /// The planner that started them, `provider:model`.
    pub planner: String,
    /// What the messages they are for asked not to use, in routing's words: the turn that
    /// collects them keeps to that.
    pub asked: Vec<String>,
    /// Whether they are grilled, as the strictest of them is: what the turn that collects them
    /// hands out again is too.
    pub grill: GrillMode,
    /// When this was counted, Unix ms.
    pub noted_ms: u64,
    /// The server that runs them: with it gone, so are they.
    pub server: Owner,
    /// An earlier turn that collected them was cut short (Kael was closed, a limit was hit), so
    /// some of their work may be merged.
    pub cut_off: bool,
}

impl OpenTasks {
    /// Whether the planner should be called back: something ended and nothing still runs.
    pub fn ready(&self) -> bool {
        self.running == 0 && self.ended > 0
    }
}

/// The message that has a planner collect finished work Kael left.
pub const COLLECT_BY_HAND: &str = "swarm, collect the finished work";

/// What a planner that is called back is asked.
pub const COLLECT_PROMPT: &str = "[workers] Every task you handed to workers has ended. Call `wait` to collect the results: work whose tests passed \
is merged into the working tree then. Review what needs your review, then finish what is left of the request those tasks were for, with more \
workers if it needs them. The user may have sent other messages since you started them, and files may have changed. End with a short report of what \
was done.";

/// What it is told besides when the turn that did this before was cut short.
pub const CUT_OFF: &str = " An earlier turn that did this was cut short, so some of their work may be merged already: look at the working tree \
before you merge or change anything.";

/// Who collects the finished pieces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collects {
    /// Kael, by itself, in the terminal that takes the message.
    Here,
    /// Kael, once the conversation is open in its full terminal: this message came by `-p`, a
    /// pipe or the plain editor.
    InTheTerminal,
    /// Nobody any more: Kael tried often enough.
    Nobody,
}

/// The pieces that workers have, for the model that takes a message
/// meanwhile, so it neither does their work again nor waits for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWork {
    /// Each piece: what it is, and whether a worker is still at it.
    pub parts: Vec<(String, bool)>,
    pub collects: Collects,
}

impl OpenWork {
    /// What the model is told: a `planner` has the tool that collects them.
    pub fn note(&self, planner: bool) -> String {
        let parts: Vec<String> = self.parts.iter().map(|(what, live)| format!("- {what} ({})", if *live { "being worked on" } else { "done, not merged yet" })).collect();
        let later = format!("sending \"{COLLECT_BY_HAND}\" merges it.");
        let then = match (planner, self.collects) {
            (true, _) => "`wait` collects the ones that are done. Do not hand them out again.".to_string(),
            (false, Collects::Here) => "Kael merges them by itself once all are done and no turn runs. Do not do them again and do not wait for them.".to_string(),
            (false, Collects::InTheTerminal) => format!(
                "Kael merges them once this conversation is open in its terminal again. Do not do them again and do not wait for them. If the user asks about them, say so, or that {later}"
            ),
            (false, Collects::Nobody) => format!("Kael could not collect them and has stopped trying. Do not do them again. If the user asks about them, say that the work is kept, and that {later}"),
        };
        format!("[workers] Workers already have these pieces, in worktrees of their own:\n{}\n{then}", parts.join("\n"))
    }
}

/// How long auto mode waits before it tries again to collect finished work, after the first try
/// and after the next. In the other modes the person's next message is what it waits for.
pub const TRY_AGAIN: [(std::time::Duration, &str); 2] = [(std::time::Duration::from_secs(60), "in a minute"), (std::time::Duration::from_secs(300), "in five minutes")];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_told_what_workers_have_and_only_a_planner_to_collect_it() {
        let work = OpenWork { parts: vec![("the parser".into(), true), ("the docs".into(), false)], collects: Collects::Here };
        let plain = work.note(false);
        assert!(plain.contains("- the parser (being worked on)\n- the docs (done, not merged yet)") && plain.contains("do not wait"), "{plain}");
        let planner = work.note(true);
        assert!(planner.contains("`wait` collects") && !planner.contains("do not wait"), "{planner}");
        let left = OpenWork { collects: Collects::Nobody, ..work.clone() }.note(false);
        assert!(left.contains("swarm, collect the finished work") && !left.contains("by itself"), "{left}");
        let elsewhere = OpenWork { collects: Collects::InTheTerminal, ..work }.note(false);
        assert!(elsewhere.contains("open in its terminal again") && !elsewhere.contains("by itself"), "{elsewhere}");
    }

    #[test]
    fn the_planner_is_called_back_once_everything_ended() {
        let tasks = |running, ended| OpenTasks { running, ended, planner: String::new(), noted_ms: 0, server: Owner { pid: 1, start: None }, asked: Vec::new(), grill: GrillMode::Off, cut_off: false };
        assert!(tasks(0, 2).ready());
        assert!(!tasks(1, 2).ready() && !tasks(0, 0).ready());
        assert!(COLLECT_PROMPT.starts_with("[workers]"));
        assert!(!CUT_OFF.is_empty());
    }
}
