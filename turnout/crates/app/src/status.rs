//! The line under the conversation that says what the AI is doing now, or how its last turn
//! ended. It sits just above the message box, so it stays in view however far up the person
//! has scrolled. It never blinks: its words roll over to the next ones, at most twice a second,
//! and its mark and the light on its words move slowly (see `crate::mark`).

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

/// What the running turn waits for, if anything: the person, or the chat's engine, which has
/// taken a while to start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Waiting {
    Nothing,
    Engine,
    Approval,
    Question,
}

/// How long the model thinks without a word before the line says it still is.
const LONG_THINK_MS: u64 = 30_000;

/// The status for the newest turn at `now_ms`.
pub(crate) fn status(turn: &Turn, waiting: Waiting, now_ms: u64) -> Status {
    let s = |words, detail: &str, tone| Status {
        words,
        detail: detail.to_owned(),
        tone,
    };
    match &turn.end {
        None => match waiting {
            Waiting::Approval => s("Needs you", "Allow or deny the request below", Tone::Needs),
            Waiting::Question => s("Needs you", "Answer the question below", Tone::Needs),
            Waiting::Engine => s(
                "Getting ready",
                "Checking which AIs can answer. Your message goes next.",
                Tone::Busy,
            ),
            Waiting::Nothing => {
                let running = turn.steps.iter().rev().find(|st| st.state == StepState::Running);
                match running {
                    Some(step) => s("Working", &step.label, Tone::Busy),
                    None if turn.activity() == "Thinking"
                        && now_ms.saturating_sub(turn.heard_ms) >= LONG_THINK_MS =>
                    {
                        s("Still thinking", "", Tone::Busy)
                    }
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
        assert_eq!(status(&turn(None), Waiting::Nothing, 0).words, "Thinking");
        let mut writing = turn(None);
        writing.answer = "Hello".into();
        assert_eq!(status(&writing, Waiting::Nothing, 0).words, "Writing");
        assert_eq!(status(&writing, Waiting::Nothing, 0).tone, Tone::Busy);
    }

    #[test]
    fn a_long_think_says_it_is_still_going() {
        let turn = Turn::new("hi", vec![], 1_000);
        assert_eq!(status(&turn, Waiting::Nothing, 30_999).words, "Thinking");
        assert_eq!(status(&turn, Waiting::Nothing, 31_000).words, "Still thinking");
    }

    #[test]
    fn a_card_waiting_on_you_comes_first() {
        let st = status(&turn(None), Waiting::Question, 0);
        assert_eq!((st.words, st.tone), ("Needs you", Tone::Needs));
        assert_eq!(status(&turn(None), Waiting::Approval, 0).detail, "Allow or deny the request below");
    }

    #[test]
    fn a_message_waiting_for_the_engine_says_what_for() {
        let st = status(&turn(None), Waiting::Engine, 0);
        assert_eq!((st.words, st.tone), ("Getting ready", Tone::Busy));
        assert_eq!(status(&turn(Some(TurnEnd::Done)), Waiting::Engine, 0).words, "Done");
    }

    #[test]
    fn an_ended_turn_says_how_and_stays() {
        assert_eq!(status(&turn(Some(TurnEnd::Done)), Waiting::Nothing, 0).words, "Done");
        assert_eq!(status(&turn(Some(TurnEnd::Stopped)), Waiting::Nothing, 0).tone, Tone::Stopped);
        let failed = status(&turn(Some(TurnEnd::Failed("\nRate limited\nmore".into()))), Waiting::Nothing, 0);
        assert_eq!((failed.words, failed.detail.as_str(), failed.tone), ("Failed", "Rate limited", Tone::Failed));
        let none = status(&turn(Some(TurnEnd::NoRoute("[error] No model could finish".into()))), Waiting::Nothing, 0);
        assert_eq!(none.detail, "No model could finish");
    }
}
