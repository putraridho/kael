//! What a model wanted in auto mode and did not get, and the message that has it go on when it
//! stopped there: a run left alone goes on with the rest.
//!
//! A CLI that passes the reason of a refusal on needs that message rarely. One that does not
//! (ACP knows only "rejected") mostly ends its turn, often with no answer at all.

use kael_approval::domain::auto_skip::{self, by_auto};
use kael_approval::domain::permission_request::{Decision, PermissionRequest};
use kael_shared::domain::text::one_line;

/// How many times in a row a model is told to go on without a call of its own that worked in
/// between: one that only ever stops is not helped by a fourth.
pub const IN_A_ROW: u32 = 3;

/// How many times it is told in one turn, whatever it did in between. A night's work meets many
/// skips, so this only ends a run that would go on for ever.
pub const IN_A_TURN: u32 = 200;

/// How much of a command or a question the message repeats: the model knows what it asked for.
const REPEATED_CHARS: usize = 300;

/// The line for the person when a model that stopped is told to go on.
pub const WENT_ON: &str = "it stopped at something auto mode left out, so Kael told it to go on with the rest";

/// Something auto mode did not give the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeftOut {
    /// A call that was skipped, in one line, and why.
    Call { summary: String, why: String },
    /// A question or a form, which nobody was there to answer.
    Question(String),
}

impl LeftOut {
    /// `req` if auto mode refused it; `None` for a yes, and for a no of the person or their rules.
    pub fn of(req: &PermissionRequest, decision: &Decision) -> Option<Self> {
        let Decision::Deny { reason } = decision else { return None };
        by_auto(reason).then(|| Self::Call { summary: short(&req.summary), why: auto_skip::why_alone(reason).to_string() })
    }

    pub fn question(text: &str) -> Self {
        Self::Question(short(text))
    }

    fn line(&self) -> String {
        match self {
            Self::Call { summary, why } => format!("- Not run: `{summary}`. Why: {why}"),
            Self::Question(text) => {
                format!("- Not answered: \u{201c}{text}\u{201d} If that was your question, pick the most sensible choice yourself. If a tool wanted it, do without that tool.")
            }
        }
    }
}

fn short(text: &str) -> String {
    let line = one_line(text);
    match line.char_indices().nth(REPEATED_CHARS) {
        Some((end, _)) => format!("{}\u{2026}", &line[..end]),
        None => line,
    }
}

/// Said to a model that stopped after `left_out`, in the same conversation.
pub fn go_on(left_out: &[LeftOut]) -> String {
    let lines: Vec<String> = left_out.iter().map(LeftOut::line).collect();
    format!(
        "(This message is from Kael, not from the person.) You stopped, but the task isn't over. Auto mode is on and nobody is there, so this was left out:\n{}\n\n\
Don't try it again, and take another way only where a line above names one. Go on with everything else in the task, and leave out only the steps that need it. \
When nothing else is left, give your final answer: what you did, what you picked yourself, and what was left out and why.",
        lines.join("\n")
    )
}

/// Said to a model beside a refusal its CLI gives no reason for, while its turn goes on.
pub fn told_beside(left_out: &LeftOut) -> String {
    format!(
        "(This message is from Kael, not from the person.) Auto mode is on and nobody is there, so this was left out:\n{}\n\n\
Don't try it again, take another way only if the line above names one, and don't stop here: do the rest of the task, and say at the end what was left out.",
        left_out.line()
    )
}

/// Why a turn ended with no answer after `left_out`, for the person.
pub fn stopped_after(left_out: &[LeftOut]) -> String {
    let last = left_out.last().map(|last| match last {
        LeftOut::Call { summary, .. } => format!("auto mode skipped `{summary}`"),
        LeftOut::Question(text) => format!("nobody was there to answer \u{201c}{text}\u{201d}"),
    });
    format!("stopped without an answer after {}: send a message to go on, or /skipped to see what was skipped and allow it", last.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_approval::domain::auto_skip::{Refusal, Why};

    fn request(summary: &str) -> PermissionRequest {
        PermissionRequest { id: "1".into(), tool: "Bash".into(), summary: summary.into(), input: Default::default(), blocked_path: None }
    }

    #[test]
    fn only_a_refusal_of_auto_modes_is_left_out() {
        let req = request("git push -f");
        let refused = Decision::Deny { reason: Refusal::new(Why::CannotUndo, "force-pushes").told() };
        assert_eq!(LeftOut::of(&req, &refused), Some(LeftOut::Call { summary: "git push -f".into(), why: "it force-pushes.".into() }));
        assert_eq!(LeftOut::of(&req, &Decision::Allow), None);
        assert_eq!(LeftOut::of(&req, &Decision::Deny { reason: "the user said no".into() }), None);
    }

    #[test]
    fn the_message_names_each_thing_once_and_says_to_go_on() {
        let said = go_on(&[LeftOut::Call { summary: "git push -f".into(), why: "it force-pushes.".into() }, LeftOut::question("Which\nport?")]);
        assert!(said.contains("- Not run: `git push -f`. Why: it force-pushes.\n- Not answered: \u{201c}Which port?\u{201d}"), "{said}");
        assert!(said.contains("Go on with everything else") && said.contains("not from the person"), "{said}");
        assert_eq!(said.matches("nobody is there").count(), 1, "{said}");
    }

    #[test]
    fn a_long_command_is_cut() {
        let LeftOut::Question(text) = LeftOut::question(&"\u{e9}".repeat(2_000)) else { panic!() };
        assert_eq!(text.chars().count(), REPEATED_CHARS + 1);
    }
}
