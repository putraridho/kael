//! The pieces of a conversation that its planner handed out and nobody has collected yet, as
//! Kael reads them to call the planner back.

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
    /// When this was counted, Unix ms.
    pub noted_ms: u64,
    /// The server that runs them: with it gone, so are they.
    pub server: Owner,
}

impl OpenTasks {
    /// Whether the planner should be called back: something ended and nothing still runs.
    pub fn ready(&self) -> bool {
        self.running == 0 && self.ended > 0
    }
}

/// The pieces of an earlier request that workers have, for the model that takes a message
/// meanwhile, so it neither does their work again nor waits for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWork {
    /// Each piece: what it is, and whether a worker is still at it.
    pub parts: Vec<(String, bool)>,
    /// Kael no longer collects the finished ones by itself.
    pub left: bool,
}

impl OpenWork {
    /// What the model is told: a `planner` has the tool that collects them.
    pub fn note(&self, planner: bool) -> String {
        let parts: Vec<String> = self.parts.iter().map(|(what, live)| format!("- {what} ({})", if *live { "being worked on" } else { "done, not merged yet" })).collect();
        let then = match (planner, self.left) {
            (true, _) => "`wait` collects the ones that are done. Do not hand them out again.",
            (false, false) => "Kael merges them by itself once all are done and no turn runs. Do not do them again and do not wait for them.",
            (false, true) => {
                "Kael could not collect them and has stopped trying. Do not do them again. If the user asks about them, say that the work is kept, and that \
                 sending \"swarm, collect the finished work\" merges it."
            }
        };
        format!("[workers] Workers have these pieces of an earlier request, in worktrees of their own:\n{}\n{then}", parts.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_told_what_workers_have_and_only_a_planner_to_collect_it() {
        let work = OpenWork { parts: vec![("the parser".into(), true), ("the docs".into(), false)], left: false };
        let plain = work.note(false);
        assert!(plain.contains("- the parser (being worked on)\n- the docs (done, not merged yet)") && plain.contains("do not wait"), "{plain}");
        let planner = work.note(true);
        assert!(planner.contains("`wait` collects") && !planner.contains("do not wait"), "{planner}");
        let left = OpenWork { left: true, ..work }.note(false);
        assert!(left.contains("swarm, collect the finished work") && !left.contains("by itself"), "{left}");
    }

    #[test]
    fn the_planner_is_called_back_once_everything_ended() {
        let tasks = |running, ended| OpenTasks { running, ended, planner: String::new(), noted_ms: 0, server: Owner { pid: 1, start: None } };
        assert!(tasks(0, 2).ready());
        assert!(!tasks(1, 2).ready() && !tasks(0, 0).ready());
    }
}
