//! What a turn can wait on the person for: an approval of a tool step, or the AI's own
//! questions. Neither is ever answered for the person.

/// How long after a card appears a click still doesn't count, so a click meant for something
/// else can't answer it.
pub const CLICK_GUARD_MS: u64 = 250;

/// Whether a click at `now_ms` on a card shown at `shown_ms` counts as an answer.
pub fn click_counts(shown_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(shown_ms) >= CLICK_GUARD_MS
}

/// A tool step waiting for the person's yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    /// Turnout's id for the wait.
    pub id: u64,
    /// The tool ("Bash", "Edit").
    pub tool: String,
    /// What it would do, in the engine's words (the command, the file).
    pub summary: String,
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
    /// A line under the card's title: the server's own message, or what was wrong with the
    /// last answer.
    pub note: Option<String>,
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
}

impl Picks {
    /// Empty picks for `questions`.
    pub fn for_questions(questions: &Questions) -> Self {
        let n = questions.questions.len();
        Self {
            labels: vec![Vec::new(); n],
            other: vec![String::new(); n],
        }
    }

    /// Picks `label` on question `q`: a single-choice question keeps only it, a multi-choice
    /// one toggles it.
    pub fn pick(&mut self, questions: &Questions, q: usize, label: &str) {
        let multi = questions.questions.get(q).is_some_and(|x| x.multi);
        let Some(picked) = self.labels.get_mut(q) else {
            return;
        };
        if multi {
            match picked.iter().position(|l| l == label) {
                Some(i) => {
                    picked.remove(i);
                }
                None => picked.push(label.to_owned()),
            }
        } else {
            *picked = vec![label.to_owned()];
        }
    }

    /// Whether every question has an answer, picked or typed.
    pub fn complete(&self) -> bool {
        self.labels
            .iter()
            .zip(&self.other)
            .all(|(l, o)| !l.is_empty() || !o.trim().is_empty())
    }

    /// The replies to send.
    pub fn replies(&self) -> Vec<Reply> {
        self.labels
            .iter()
            .zip(&self.other)
            .map(|(labels, other)| {
                let other = other.trim();
                Reply::Picked {
                    labels: labels.clone(),
                    other: (!other.is_empty()).then(|| other.to_owned()),
                }
            })
            .collect()
    }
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
}
