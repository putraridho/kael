//! What a turn can wait on the person for: an approval of a tool step, or the AI's own
//! questions. Neither is ever answered for the person.

use super::form::{Field, LEAVE_EMPTY};

/// How long after a card appears a click still doesn't count, so a click meant for something
/// else can't answer it.
pub const CLICK_GUARD_MS: u64 = 250;

/// Whether a click at `now_ms` on a card shown at `shown_ms` counts as an answer.
pub fn click_counts(shown_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(shown_ms) >= CLICK_GUARD_MS
}

/// Kael's own tool that puts a worker's changes in the person's files.
pub const MERGES_WORK: &str = "mcp__kael__merge";

/// How many lines of a request a card holds: more would make the window slow, and nobody reads
/// them there. The card says how many it leaves out.
pub const MOST_LINES: usize = 1000;

/// All of what a yes allows, line by line: a file with everything that is written in it, the
/// changes of an edit or of a worker, a whole command.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Request {
    /// What isn't part of it but goes with it, like the folder a command runs in.
    pub notes: Vec<String>,
    pub lines: Vec<String>,
    /// How many lines more there are than the card holds.
    pub left_out: usize,
}

impl Request {
    /// The request that `lines` are. A merge's are `cut` already, and say so.
    pub fn whole(notes: Vec<String>, mut lines: Vec<String>, cut: bool) -> Self {
        let left_out = if cut { 0 } else { lines.len().saturating_sub(MOST_LINES) };
        lines.truncate(lines.len() - left_out);
        Self { notes, lines, left_out }
    }
}

/// A tool step waiting for the person's yes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Approval {
    /// Turnout's id for the wait.
    pub id: u64,
    /// The tool ("Bash", "Edit").
    pub tool: String,
    /// What it would do, in the engine's words (the command, the file).
    pub summary: String,
    /// All of it. Empty for a turn in another program, which says only the summary.
    pub asked: Request,
    /// What "Always allow" would save, when jev-code allows it for this step.
    pub always: Option<String>,
    /// Why "Always allow" isn't offered, when it isn't.
    pub no_always: Option<String>,
    /// When the card appeared, in ms since the epoch.
    pub shown_ms: u64,
}

/// The person's answer to an approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalAnswer {
    /// Allow this once.
    Once,
    /// Allow it and save the rule jev-code offered.
    Always,
    /// Don't, with an optional reason for the model.
    No(String),
}

/// One choice of a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The words on the button.
    pub label: String,
    /// What picking it means.
    pub description: String,
}

/// One question the AI asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// A short title.
    pub header: String,
    /// The question.
    pub text: String,
    /// The choices.
    pub choices: Vec<Choice>,
    /// Whether more than one may be ticked.
    pub multi: bool,
    /// The rules of the form field this question stands for; `None` for the AI's own
    /// questions.
    pub field: Option<Field>,
    /// Whether an answer of one's own may be typed. A closed list (a form's choices, or an AI
    /// question that takes none) offers no "Something else" row.
    pub other: bool,
}

impl Question {
    /// Whether the answer is mostly typed: there is nothing to pick, or the form field takes
    /// text or a number (its choices are only its default or "Leave empty").
    pub fn typed(&self) -> bool {
        self.choices.is_empty() || self.field.as_ref().is_some_and(Field::typed)
    }

    /// How to answer it, in a few words for next to the question ("Pick one", "Type it below,
    /// 2 to 12 characters"). A limit the question already says isn't said again.
    pub fn hint(&self) -> String {
        let typed = self.typed();
        let rule = self
            .field
            .as_ref()
            .map(Field::rule)
            .filter(|r| !self.text.to_lowercase().contains(&r.to_lowercase()))
            .unwrap_or_default();
        let how = if typed {
            "Type it below"
        } else if self.multi {
            "Pick any"
        } else {
            "Pick one"
        };
        match (rule.is_empty(), typed) {
            (true, _) => how.to_owned(),
            (false, true) => format!("{how}, {rule}"),
            // A list's rule says how many to pick on its own ("Pick 1 to 2").
            (false, false) => rule,
        }
    }
}

impl Approval {
    /// What it would do on one line, for the card's title: the first line of the summary, with
    /// "…" when more follows (the card's body shows it all).
    pub fn headline(&self) -> String {
        let mut lines = self.summary.lines().map(str::trim).filter(|l| !l.is_empty());
        let first = lines.next().unwrap_or_default();
        if lines.next().is_some() {
            format!("{first} …")
        } else {
            first.to_owned()
        }
    }
}

/// The AI's questions, or an MCP server's form, waiting for the person.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Questions {
    /// Turnout's id for the wait.
    pub id: u64,
    /// The questions, asked together and shown one at a time.
    pub questions: Vec<Question>,
    /// When the card appeared.
    pub shown_ms: u64,
    /// Who asks when it is not the AI: the MCP server that sent a form.
    pub from: Option<String>,
    /// A line under the card's title: the server's own message.
    pub note: Option<String>,
    /// The answers given last time, when the card is shown again because one didn't fit.
    pub retry: Option<Retry>,
}

impl Questions {
    /// Whether question `q` is a form field the form can't be sent without.
    pub fn needed(&self, q: usize) -> bool {
        self.questions
            .get(q)
            .and_then(|x| x.field.as_ref())
            .is_some_and(|f| f.required)
    }
}

/// A card shown again because an answer didn't fit: what was answered, so nothing has to be
/// given twice, and which answer was wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retry {
    /// One reply per question.
    pub replies: Vec<Reply>,
    /// The question whose answer didn't fit.
    pub question: usize,
    /// What was wrong with it, in plain words.
    pub problem: String,
}

/// The person's answer to one question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// The labels picked and, when typed, the Other text.
    Picked {
        labels: Vec<String>,
        other: Option<String>,
    },
    /// Skipped.
    Skipped,
}

/// The person's picks on a question card before they send it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Picks {
    /// Picked labels per question.
    pub labels: Vec<Vec<String>>,
    /// The Other text per question.
    pub other: Vec<String>,
    /// The questions skipped.
    pub skipped: Vec<bool>,
    /// What is wrong with each answer, shown next to its question.
    pub errors: Vec<Option<String>>,
}

impl Picks {
    /// Picks for `questions`: empty, or the last answers when the card is shown again.
    pub fn for_questions(questions: &Questions) -> Self {
        let n = questions.questions.len();
        let mut picks = Self {
            labels: vec![Vec::new(); n],
            other: vec![String::new(); n],
            skipped: vec![false; n],
            errors: vec![None; n],
        };
        if let Some(retry) = &questions.retry {
            for (q, reply) in retry.replies.iter().enumerate().take(n) {
                match reply {
                    Reply::Picked { labels, other } => {
                        picks.labels[q].clone_from(labels);
                        picks.other[q] = other.clone().unwrap_or_default();
                    }
                    Reply::Skipped => picks.skipped[q] = true,
                }
            }
            if let Some(error) = picks.errors.get_mut(retry.question) {
                *error = Some(retry.problem.clone());
            }
        }
        picks
    }

    /// Picks `label` on question `q`: a single-choice question keeps only it (and drops a typed
    /// answer, so the two never both count), a multi-choice one toggles it, and [`LEAVE_EMPTY`]
    /// stands alone. A new pick clears the question's error and its skip.
    pub fn pick(&mut self, questions: &Questions, q: usize, label: &str) {
        let multi = questions.questions.get(q).is_some_and(|x| x.multi);
        let Some(picked) = self.labels.get_mut(q) else {
            return;
        };
        if multi && label != LEAVE_EMPTY {
            picked.retain(|l| l != LEAVE_EMPTY);
            match picked.iter().position(|l| l == label) {
                Some(i) => {
                    picked.remove(i);
                }
                None => picked.push(label.to_owned()),
            }
        } else {
            *picked = vec![label.to_owned()];
            if let Some(other) = self.other.get_mut(q) {
                other.clear();
            }
        }
        self.changed(q);
    }

    /// Sets the typed answer of question `q`. On a single-choice question it replaces the
    /// picked choice.
    pub fn type_other(&mut self, questions: &Questions, q: usize, text: &str) {
        let multi = questions.questions.get(q).is_some_and(|x| x.multi);
        let text = text.trim();
        if !text.is_empty() && !multi {
            if let Some(l) = self.labels.get_mut(q) {
                l.clear();
            }
        }
        if let Some(other) = self.other.get_mut(q) {
            if other != text {
                *other = text.to_owned();
                self.changed(q);
            }
        }
    }

    /// Skips question `q`: the others keep their answers.
    pub fn skip(&mut self, q: usize) {
        if let Some(s) = self.skipped.get_mut(q) {
            *s = true;
        }
        if let Some(e) = self.errors.get_mut(q) {
            *e = None;
        }
    }

    /// Whether question `q` has an answer, picked or typed.
    pub fn answered(&self, q: usize) -> bool {
        self.labels.get(q).is_some_and(|l| !l.is_empty())
            || self.other.get(q).is_some_and(|o| !o.trim().is_empty())
    }

    /// What is wrong with question `q`'s answer, when something is.
    pub fn error(&self, q: usize) -> Option<&str> {
        self.errors.get(q).and_then(Option::as_deref)
    }

    /// Checks question `q`'s answer against its form field, keeping what is wrong for the card
    /// to show. A skipped question passes; a question that isn't a form field passes once it is
    /// answered.
    pub fn check(&mut self, questions: &Questions, q: usize) -> bool {
        if self.skipped.get(q).copied().unwrap_or(false) {
            return true;
        }
        let problem = match questions.questions.get(q).and_then(|x| x.field.as_ref()) {
            Some(field) => field.read(&self.reply(q)).err(),
            None => None,
        };
        let ok = problem.is_none() && (self.answered(q) || has_field(questions, q));
        if let Some(e) = self.errors.get_mut(q) {
            *e = problem;
        }
        ok
    }

    /// The first question whose answer is missing or doesn't fit, checking each one (so the
    /// card can show what is wrong); `None` when the card can be sent.
    pub fn first_open(&mut self, questions: &Questions) -> Option<usize> {
        (0..self.labels.len())
            .find(|&q| !(self.check(questions, q) && (self.answered(q) || self.skipped[q])))
    }

    /// Whether every question is answered or skipped.
    pub fn complete(&self) -> bool {
        (0..self.labels.len()).all(|q| self.answered(q) || self.skipped[q])
    }

    /// Whether every question was skipped.
    pub fn all_skipped(&self) -> bool {
        self.skipped.iter().all(|s| *s)
    }

    /// The reply to question `q`.
    pub fn reply(&self, q: usize) -> Reply {
        if self.skipped.get(q).copied().unwrap_or(false) {
            return Reply::Skipped;
        }
        let other = self.other.get(q).map_or("", |o| o.trim());
        Reply::Picked {
            labels: self.labels.get(q).cloned().unwrap_or_default(),
            other: (!other.is_empty()).then(|| other.to_owned()),
        }
    }

    /// The replies to send.
    pub fn replies(&self) -> Vec<Reply> {
        (0..self.labels.len()).map(|q| self.reply(q)).collect()
    }

    /// A changed answer is no longer skipped, and its old error no longer applies.
    fn changed(&mut self, q: usize) {
        if let Some(s) = self.skipped.get_mut(q) {
            *s = false;
        }
        if let Some(e) = self.errors.get_mut(q) {
            *e = None;
        }
    }
}

/// Whether question `q` stands for a form field (an empty answer may then be allowed).
fn has_field(questions: &Questions, q: usize) -> bool {
    questions.questions.get(q).is_some_and(|x| x.field.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> Questions {
        let q = |multi| Question {
            header: "H".into(),
            text: "T".into(),
            choices: vec![
                Choice {
                    label: "A".into(),
                    description: String::new(),
                },
                Choice {
                    label: "B".into(),
                    description: String::new(),
                },
            ],
            multi,
            field: None,
            other: true,
        };
        Questions {
            id: 1,
            questions: vec![q(false), q(true)],
            ..Questions::default()
        }
    }

    #[test]
    fn a_click_in_the_first_quarter_second_does_not_count() {
        assert!(!click_counts(1_000, 1_249));
        assert!(click_counts(1_000, 1_250));
    }

    #[test]
    fn single_choice_replaces_and_multi_choice_toggles() {
        let qs = two();
        let mut picks = Picks::for_questions(&qs);
        picks.pick(&qs, 0, "A");
        picks.pick(&qs, 0, "B");
        picks.pick(&qs, 1, "A");
        picks.pick(&qs, 1, "B");
        picks.pick(&qs, 1, "A");
        assert_eq!(
            picks.labels,
            vec![vec!["B".to_owned()], vec!["B".to_owned()]]
        );
    }

    #[test]
    fn a_click_drops_typed_text_and_typing_drops_the_click_on_a_single_choice() {
        let qs = two();
        let mut picks = Picks::for_questions(&qs);
        picks.type_other(&qs, 0, "mars");
        picks.pick(&qs, 0, "B");
        assert_eq!(
            picks.reply(0),
            Reply::Picked {
                labels: vec!["B".into()],
                other: None
            },
            "the click is the answer, not the old typed text"
        );
        picks.type_other(&qs, 0, "venus");
        assert_eq!(
            picks.reply(0),
            Reply::Picked {
                labels: vec![],
                other: Some("venus".into())
            }
        );
        picks.type_other(&qs, 1, "both");
        picks.pick(&qs, 1, "A");
        assert_eq!(picks.other[1], "both", "a multi-choice question keeps both");
    }

    #[test]
    fn the_hint_says_how_to_answer_once() {
        use super::super::form::Kind;
        let mut qs = form_card();
        qs.questions[0].text = "Service name: 2 to 4 characters".into();
        assert_eq!(qs.questions[0].hint(), "Type it below", "the question says the limit");
        qs.questions[0].text = "Service name".into();
        assert_eq!(qs.questions[0].hint(), "Type it below, 2 to 4 characters");
        // An optional note: a text field with only "Leave empty" to click.
        qs.questions[0].choices.truncate(1);
        assert_eq!(qs.questions[0].hint(), "Type it below, 2 to 4 characters");
        assert_eq!(qs.questions[1].hint(), "Pick any");
        if let Some(f) = qs.questions[1].field.as_mut() {
            f.kind = Kind::YesNo;
        }
        qs.questions[1].multi = false;
        assert_eq!(qs.questions[1].hint(), "Pick one");
    }

    #[test]
    fn a_request_too_long_for_a_card_says_how_much_it_leaves_out() {
        let lines = |n: usize| vec!["x".to_owned(); n];
        let whole = Request::whole(Vec::new(), lines(MOST_LINES), false);
        assert_eq!((whole.lines.len(), whole.left_out), (MOST_LINES, 0));
        let cut = Request::whole(Vec::new(), lines(MOST_LINES + 3), false);
        assert_eq!((cut.lines.len(), cut.left_out), (MOST_LINES, 3));
    }

    #[test]
    fn the_approval_title_is_one_line() {
        let mut a = Approval {
            id: 1,
            tool: "Task".into(),
            summary: "description=tidy up\nprompt=Read the code.\n  Then push.".into(),
            ..Approval::default()
        };
        assert_eq!(a.headline(), "description=tidy up …");
        a.summary = "cargo test".into();
        assert_eq!(a.headline(), "cargo test");
    }

    #[test]
    fn typed_other_text_answers_a_question() {
        let qs = two();
        let mut picks = Picks::for_questions(&qs);
        picks.pick(&qs, 0, "A");
        assert!(!picks.complete());
        if let Some(other) = picks.other.get_mut(1) {
            *other = " something else ".into();
        }
        assert!(picks.complete());
        assert_eq!(
            picks.replies().get(1),
            Some(&Reply::Picked {
                labels: vec![],
                other: Some("something else".into())
            })
        );
    }

    #[test]
    fn skipping_one_question_keeps_the_others() {
        let qs = two();
        let mut picks = Picks::for_questions(&qs);
        picks.pick(&qs, 0, "A");
        picks.skip(1);
        assert!(picks.complete());
        assert!(!picks.all_skipped());
        assert_eq!(
            picks.replies(),
            vec![
                Reply::Picked {
                    labels: vec!["A".into()],
                    other: None
                },
                Reply::Skipped
            ]
        );
        picks.pick(&qs, 1, "B");
        assert_eq!(
            picks.reply(1),
            Reply::Picked {
                labels: vec!["B".into()],
                other: None
            },
            "a pick undoes the skip"
        );
    }

    fn form_card() -> Questions {
        use super::super::form::{Kind, Pickable};
        let mut qs = two();
        let field = |kind, required| Field {
            kind,
            required,
            min_len: Some(2),
            max_len: Some(4),
            min: None,
            max: None,
        };
        qs.questions[0].field = Some(field(Kind::Text, true));
        qs.questions[1].field = Some(field(
            Kind::Many {
                choices: ["A", "B"]
                    .iter()
                    .map(|l| Pickable {
                        value: l.to_lowercase(),
                        label: (*l).into(),
                    })
                    .collect(),
                min: None,
                max: None,
            },
            false,
        ));
        qs
    }

    #[test]
    fn each_form_field_is_checked_as_it_is_answered_and_the_error_stays_with_it() {
        let qs = form_card();
        assert!(
            qs.needed(0) && !qs.needed(1),
            "only the needed field declines the form when skipped"
        );
        let mut picks = Picks::for_questions(&qs);
        picks.type_other(&qs, 0, "x");
        assert!(!picks.check(&qs, 0));
        assert_eq!(
            picks.error(0),
            Some("Use 2 to 4 characters. This has 1 character.")
        );
        assert_eq!(picks.error(1), None);
        picks.type_other(&qs, 0, "web");
        assert_eq!(picks.error(0), None, "a new answer clears the old error");
        assert!(picks.check(&qs, 0));
        picks.pick(&qs, 1, "A");
        picks.pick(&qs, 1, LEAVE_EMPTY);
        assert_eq!(picks.labels[1], vec![LEAVE_EMPTY.to_owned()], "Leave empty stands alone");
        picks.pick(&qs, 1, "B");
        assert_eq!(picks.labels[1], vec!["B".to_owned()]);
        assert!(picks.check(&qs, 1));
        assert_eq!(picks.first_open(&qs), None);
        picks.type_other(&qs, 0, "toolong");
        assert_eq!(picks.first_open(&qs), Some(0), "the card goes back to the wrong answer");
    }

    #[test]
    fn a_card_shown_again_keeps_every_answer_and_marks_the_wrong_one() {
        let mut qs = form_card();
        qs.retry = Some(Retry {
            replies: vec![
                Reply::Picked {
                    labels: vec![],
                    other: Some("web".into()),
                },
                Reply::Skipped,
            ],
            question: 0,
            problem: "Taken already.".into(),
        });
        let picks = Picks::for_questions(&qs);
        assert_eq!(picks.other[0], "web");
        assert!(picks.skipped[1]);
        assert_eq!(picks.error(0), Some("Taken already."));
    }
}
