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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_planner_is_called_back_once_everything_ended() {
        let tasks = |running, ended| OpenTasks { running, ended, planner: String::new(), noted_ms: 0, server: Owner { pid: 1, start: None } };
        assert!(tasks(0, 2).ready());
        assert!(!tasks(1, 2).ready() && !tasks(0, 0).ready());
    }
}
