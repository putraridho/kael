//! One step of a worker's run, as its log keeps it for a screen to show: a tool call, what
//! the tool returned, what the worker said, a line of its reasoning, or what the person sent it.

/// The most characters one step keeps; a worker's log is for watching, not a full record.
pub const STEP_CHARS: usize = 4_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerStep {
    /// A tool call's one-line summary (`Bash cargo test`).
    Tool(String),
    /// What a tool returned; `ok` is false when it failed.
    Result { ok: bool, text: String },
    /// Text the worker wrote (its report).
    Said(String),
    /// Its reasoning before it acts.
    Thought(String),
    /// A message the person sent it from Kael.
    You(String),
    /// What happened to the run because of the person: the message reached it, it was
    /// stopped, restarted, or asked something.
    Note(String),
}

impl WorkerStep {
    /// The same step with its text cut to [`STEP_CHARS`] characters.
    #[must_use]
    pub fn capped(self) -> Self {
        let cap = |t: String| if t.chars().count() > STEP_CHARS { format!("{}…", t.chars().take(STEP_CHARS).collect::<String>()) } else { t };
        match self {
            Self::Tool(t) => Self::Tool(cap(t)),
            Self::Result { ok, text } => Self::Result { ok, text: cap(text) },
            Self::Said(t) => Self::Said(cap(t)),
            Self::Thought(t) => Self::Thought(cap(t)),
            Self::You(t) => Self::You(cap(t)),
            Self::Note(t) => Self::Note(cap(t)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_step_is_cut() {
        let long = "x".repeat(STEP_CHARS + 10);
        let WorkerStep::Said(t) = WorkerStep::Said(long).capped() else { panic!() };
        assert_eq!(t.chars().count(), STEP_CHARS + 1);
        assert_eq!(WorkerStep::Tool("Read a".into()).capped(), WorkerStep::Tool("Read a".into()));
    }
}
