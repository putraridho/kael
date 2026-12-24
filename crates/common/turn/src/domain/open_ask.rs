//! A question a terminal turn is waiting on, as another app (Flashboard's Agents monitor) may
//! see and answer it. The terminal asks as always; the question is also posted, and whichever
//! answer reaches the turn first settles it. Pure: the files it travels in are an adapter's.

use kael_approval::domain::always_plan::Offer;
use kael_approval::domain::mode::Mode;
use kael_approval::domain::permission_request::{Decision, PermissionRequest};
use kael_approval::domain::question::{Answer as QuestionAnswer, QuestionRequest};

/// Names one posted question: the turn's process and a number it counts up from where its
/// run started ([`AskId::first_of_run`]). Never reused, not even by a later process that is
/// given the same pid.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AskId {
    pub pid: u32,
    pub n: u64,
}

/// The numbers each millisecond of a run's start leaves room for: far more questions than a
/// run can ask before a later one starts.
const NUMBERS_PER_MS: u64 = 1000;

impl AskId {
    /// The first question of a run of process `pid` that started at `started_ms` (ms since
    /// the epoch). Numbers start from the start time, so a later process given the same pid
    /// never reuses one, and an answer left behind for an earlier run can't settle its
    /// questions.
    pub fn first_of_run(pid: u32, started_ms: u64) -> Self {
        Self { pid, n: started_ms.saturating_mul(NUMBERS_PER_MS).max(1) }
    }

    /// The stem every file for this question shares: `<pid>-<n>`.
    pub fn stem(&self) -> String {
        format!("{}-{}", self.pid, self.n)
    }
}

/// One question the model asks the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedQuestion {
    pub text: String,
    pub choices: Vec<String>,
    pub multi: bool,
}

/// What is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskKind {
    /// A tool call waits for approval in `mode`. `blocked_path` is the path outside the allowed
    /// folders that made it ask, when the CLI said; `always` is what "always" would save, when
    /// it is offered.
    Approval { tool: String, summary: String, mode: Mode, blocked_path: Option<String>, always: Option<String> },
    /// The model asks one or more questions (Claude's `AskUserQuestion`).
    Questions(Vec<AskedQuestion>),
}

/// A posted question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAsk {
    pub id: AskId,
    pub kind: AskKind,
    /// When it was asked, ms since the epoch.
    pub asked_ms: u64,
}

impl OpenAsk {
    /// The approval for `req`, asked in `mode`, offering "always" only when the engine offers it.
    pub fn approval(id: AskId, req: &PermissionRequest, offer: &Offer, mode: Mode, asked_ms: u64) -> Self {
        let always = offer.as_ref().ok().map(|a| a.label()).filter(|l| !l.is_empty());
        Self { id, kind: AskKind::Approval { tool: req.tool.clone(), summary: req.summary.clone(), mode, blocked_path: req.blocked_path.clone(), always }, asked_ms }
    }

    /// The model's questions in `req`.
    pub fn questions(id: AskId, req: &QuestionRequest, asked_ms: u64) -> Self {
        let questions = req
            .questions
            .iter()
            .map(|q| AskedQuestion { text: q.text.clone(), choices: q.options.iter().map(|o| o.label.clone()).collect(), multi: q.multi_select })
            .collect();
        Self { id, kind: AskKind::Questions(questions), asked_ms }
    }

    /// Whether "always" may be chosen.
    pub fn offers_always(&self) -> bool {
        matches!(&self.kind, AskKind::Approval { always: Some(_), .. })
    }
}

/// An answer given in the other app.
#[derive(Debug, Clone, PartialEq)]
pub enum RemoteAnswer {
    AllowOnce,
    AllowAlways,
    /// Do not run it; `note` (may be empty) is what the model is told.
    Deny { note: String },
    /// One answer per question, in order.
    Questions(Vec<QuestionAnswer>),
}

/// The reason the model hears when a denial came with no note.
pub const DENIED_ELSEWHERE: &str = "The user denied this tool call.";

impl RemoteAnswer {
    /// The decision this answer makes for an approval, or `None` when it answers something
    /// else. "Always" where none is offered is a plain yes, as in the terminal.
    pub fn decision(&self, ask: &OpenAsk) -> Option<Decision> {
        match self {
            Self::AllowOnce => Some(Decision::Allow),
            Self::AllowAlways if ask.offers_always() => Some(Decision::AllowAlways),
            Self::AllowAlways => Some(Decision::Allow),
            Self::Deny { note } => {
                let note = note.trim();
                Some(Decision::Deny { reason: if note.is_empty() { DENIED_ELSEWHERE.to_string() } else { note.to_string() } })
            }
            Self::Questions(_) => None,
        }
    }

    /// The answers this gives the model's questions, or `None` when it answers something else.
    /// Missing answers are filled as declined, extra ones dropped, so the count always fits.
    pub fn question_answers(&self, asked: usize) -> Option<Vec<QuestionAnswer>> {
        let Self::Questions(given) = self else { return None };
        let mut answers: Vec<QuestionAnswer> = given.iter().take(asked).cloned().collect();
        answers.resize(asked, QuestionAnswer::Declined);
        Some(answers)
    }
}

/// Who settled a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnsweredBy {
    Terminal,
    Flashboard,
}

/// The words the terminal adds to an answer that came from the other app.
pub const FROM_FLASHBOARD: &str = "answered in Flashboard";

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(always: Option<&str>) -> OpenAsk {
        OpenAsk { id: AskId { pid: 7, n: 2 }, kind: AskKind::Approval { tool: "Bash".into(), summary: "rm -rf x".into(), mode: Mode::Ask, blocked_path: None, always: always.map(str::to_string) }, asked_ms: 1 }
    }

    #[test]
    fn the_stem_names_process_and_number() {
        assert_eq!(AskId { pid: 7, n: 2 }.stem(), "7-2");
    }

    #[test]
    fn a_later_run_with_the_same_pid_numbers_past_an_earlier_one() {
        let earlier = AskId::first_of_run(7, 1_000);
        let later = AskId::first_of_run(7, 1_001);
        assert!(later.n >= earlier.n + NUMBERS_PER_MS, "an earlier run can ask {NUMBERS_PER_MS} questions a millisecond before the numbers meet");
        assert_eq!(AskId::first_of_run(7, 0).n, 1, "numbers start at 1 at the earliest");
    }

    #[test]
    fn always_is_a_plain_yes_where_none_is_offered() {
        assert_eq!(RemoteAnswer::AllowAlways.decision(&ask(Some("Bash(rm:*)"))), Some(Decision::AllowAlways));
        assert_eq!(RemoteAnswer::AllowAlways.decision(&ask(None)), Some(Decision::Allow));
    }

    #[test]
    fn a_denial_without_a_note_still_gives_the_model_a_reason() {
        assert_eq!(RemoteAnswer::Deny { note: "  ".into() }.decision(&ask(None)), Some(Decision::Deny { reason: DENIED_ELSEWHERE.into() }));
        assert_eq!(RemoteAnswer::Deny { note: "move it to /tmp".into() }.decision(&ask(None)), Some(Decision::Deny { reason: "move it to /tmp".into() }));
    }

    #[test]
    fn question_answers_always_fit_the_count_asked() {
        let given = RemoteAnswer::Questions(vec![QuestionAnswer::label("Yes")]);
        assert_eq!(given.question_answers(2), Some(vec![QuestionAnswer::label("Yes"), QuestionAnswer::Declined]));
        assert_eq!(given.question_answers(0), Some(vec![]));
        assert_eq!(RemoteAnswer::AllowOnce.question_answers(1), None);
        assert_eq!(given.decision(&ask(None)), None);
    }
}
