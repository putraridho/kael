//! The line under the conversation that says what the AI is doing now, or how its last turn
//! ended. It sits just above the message box, so it stays in view however far up the person
//! has scrolled, and it never moves or blinks: only its words change.

use turnout_core::domain::transcript::{StepState, Turn, TurnEnd};

/// How a status reads, which picks its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    /// Still going.
    Busy,
    /// Waiting on the person.
    Needs,
    /// Finished well.
    Done,
    /// Stopped by the person.
    Stopped,
    /// Ended with a problem.
    Failed,
}

/// What the line says: its first words, what follows them, and its tone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Status {
    pub words: &'static str,
    pub detail: String,
    pub tone: Tone,
}

/// What waits on the person while the turn runs, if anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Waiting {
    Nothing,
    Approval,
    Question,
}

/// The status for the newest turn.
pub(crate) fn status(turn: &Turn, waiting: Waiting) -> Status {
    let s = |words, detail: &str, tone| Status {
        words,
        detail: detail.to_owned(),
        tone,
    };
    match &turn.end {
        None => match waiting {
            Waiting::Approval => s("Needs you", "Allow or deny the request below", Tone::Needs),
            Waiting::Question => s("Needs you", "Answer the question below", Tone::Needs),
            Waiting::Nothing => {
                let running = turn.steps.iter().rev().find(|st| st.state == StepState::Running);
                match running {
                    Some(step) => s("Working", &step.label, Tone::Busy),
                    None => s(turn.activity(), "", Tone::Busy),
                }
            }
        },
        Some(TurnEnd::Done) => s("Done", "Your turn", Tone::Done),
        Some(TurnEnd::Stopped) => s("Stopped", "You stopped this turn", Tone::Stopped),
        Some(TurnEnd::Failed(why)) => s("Failed", first_line(why), Tone::Failed),
        Some(TurnEnd::NoRoute(why)) => Status {
            words: "No model could answer",
            detail: first_line(why).to_owned(),
            tone: Tone::Failed,
        },
    }
}

/// The first line of a reason, without a leading tag like `[error]`.
fn first_line(text: &str) -> &str {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    match line.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
        Some((tag, rest)) if !tag.contains(' ') => rest.trim_start(),
        _ => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(end: Option<TurnEnd>) -> Turn {
        Turn {
            end,
            ..Turn::default()
        }
    }

    #[test]
    fn a_running_turn_says_what_it_is_doing() {
        assert_eq!(status(&turn(None), Waiting::Nothing).words, "Thinking");
        let mut writing = turn(None);
        writing.answer = "Hello".into();
        assert_eq!(status(&writing, Waiting::Nothing).words, "Writing");
        assert_eq!(status(&writing, Waiting::Nothing).tone, Tone::Busy);
    }

    #[test]
    fn a_card_waiting_on_you_comes_first() {
        let st = status(&turn(None), Waiting::Question);
        assert_eq!((st.words, st.tone), ("Needs you", Tone::Needs));
        assert_eq!(status(&turn(None), Waiting::Approval).detail, "Allow or deny the request below");
    }

    #[test]
    fn an_ended_turn_says_how_and_stays() {
        assert_eq!(status(&turn(Some(TurnEnd::Done)), Waiting::Nothing).words, "Done");
        assert_eq!(status(&turn(Some(TurnEnd::Stopped)), Waiting::Nothing).tone, Tone::Stopped);
        let failed = status(&turn(Some(TurnEnd::Failed("\nRate limited\nmore".into()))), Waiting::Nothing);
        assert_eq!((failed.words, failed.detail.as_str(), failed.tone), ("Failed", "Rate limited", Tone::Failed));
        let none = status(&turn(Some(TurnEnd::NoRoute("[error] No model could finish".into()))), Waiting::Nothing);
        assert_eq!(none.detail, "No model could finish");
    }
}
