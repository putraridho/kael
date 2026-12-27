//! Provider-neutral agent questions and lossless answers, separate from tool approvals.

use super::tool_input::ToolInput;

pub const DECLINED: &str = "the user declined to answer the questions";
pub const NOBODY_THERE: &str = "no one to answer: this session has no terminal to ask the user questions";
pub const MALFORMED: &str = "the questions were missing or malformed";
pub const CANCELLED: &str = "the user cancelled the questions";

#[derive(Debug, Clone, PartialEq)]
pub struct QuestionOption {
    /// Stable value returned to the provider; presentation can change independently.
    pub value: String,
    pub label: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub id: String,
    pub header: String,
    pub text: String,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
    pub allow_other: bool,
}

#[derive(Clone, PartialEq)]
pub struct QuestionRequest {
    pub id: String,
    pub questions: Vec<Question>,
    /// Compatibility envelope for adapters that must echo an original tool input.
    /// Domain rules never inspect it; adapters own its contents and serialization.
    pub input: ToolInput,
}

impl std::fmt::Debug for QuestionRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuestionRequest").field("id", &self.id).finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// Chosen option values. The legacy field name stays compatible with remote answers.
    Picked { labels: Vec<String>, other: Option<String> },
    Declined,
    Cancelled,
    NobodyThere,
    /// Auto mode: nobody will answer, and the model chooses for itself.
    PickYourself,
}

impl Answer {
    pub fn label(value: &str) -> Self {
        Self::Picked { labels: vec![value.to_string()], other: None }
    }

    pub fn other(text: &str) -> Self {
        Self::Picked { labels: Vec::new(), other: Some(text.to_string()) }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionAnswer {
    pub id: String,
    pub values: Vec<String>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Answered(Vec<QuestionAnswer>),
    Declined(&'static str),
    Cancelled,
    Unavailable,
    PickYourself,
}

/// The line that names the question the model answers itself, because auto mode asks nobody.
pub fn left_to_the_model(req: &QuestionRequest) -> String {
    let first = req.questions.first().map(|q| kael_shared::domain::text::one_line(&q.text)).unwrap_or_default();
    let more = match req.questions.len() { 0 | 1 => String::new(), n => format!(" (and {} more)", n - 1) };
    format!("\u{2192} auto mode: the model picks its own answer to: {first}{more}")
}

/// Validate the complete request and answers without serializing a provider's wire format.
pub fn reply(req: &QuestionRequest, answers: &[Answer]) -> Reply {
    let mut ids = std::collections::HashSet::new();
    if req.questions.is_empty() || req.questions.iter().any(|q| {
        let mut values = std::collections::HashSet::new();
        q.id.is_empty() || !ids.insert(&q.id) || (!q.allow_other && q.options.is_empty())
            || q.options.iter().any(|o| !values.insert(&o.value))
    }) {
        return Reply::Declined(MALFORMED);
    }
    if answers.iter().any(|a| matches!(a, Answer::PickYourself)) { return Reply::PickYourself; }
    if answers.iter().any(|a| matches!(a, Answer::NobodyThere)) { return Reply::Unavailable; }
    if answers.iter().any(|a| matches!(a, Answer::Cancelled)) { return Reply::Cancelled; }
    if req.questions.len() != answers.len() { return Reply::Declined(DECLINED); }
    let mut result = Vec::new();
    for (q, answer) in req.questions.iter().zip(answers) {
        let Answer::Picked { labels, other } = answer else { return Reply::Declined(DECLINED) };
        let text = other.as_ref().filter(|t| !t.trim().is_empty()).cloned();
        let mut selected = std::collections::HashSet::new();
        if (!q.multi_select && labels.len() + usize::from(text.is_some()) > 1) || (text.is_some() && !q.allow_other)
            || labels.iter().any(|v| !selected.insert(v) || !q.options.iter().any(|o| o.value == *v))
            || (labels.is_empty() && text.is_none()) {
            return Reply::Declined(DECLINED);
        }
        result.push(QuestionAnswer { id: q.id.clone(), values: labels.clone(), text });
    }
    Reply::Answered(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> QuestionRequest {
        QuestionRequest { id: "r".into(), input: ToolInput::default(), questions: vec![Question {
            id: "one".into(), header: "H".into(), text: "Which?".into(), multi_select: true, allow_other: true,
            options: vec![QuestionOption { value: "a,b".into(), label: "First".into(), description: String::new() }],
        }] }
    }

    #[test]
    fn ids_values_and_free_text_remain_lossless_with_duplicate_question_text() {
        let mut req = request();
        let mut second = req.questions[0].clone(); second.id = "two".into(); req.questions.push(second);
        let answer = Answer::Picked { labels: vec!["a,b".into()], other: Some(" exact, text ".into()) };
        assert_eq!(reply(&req, &[answer, Answer::other("free")]), Reply::Answered(vec![
            QuestionAnswer { id: "one".into(), values: vec!["a,b".into()], text: Some(" exact, text ".into()) },
            QuestionAnswer { id: "two".into(), values: vec![], text: Some("free".into()) },
        ]));
    }

    #[test]
    fn invalid_values_duplicate_ids_and_incomplete_answers_fail() {
        let mut req = request();
        assert_eq!(reply(&req, &[Answer::label("First")]), Reply::Declined(DECLINED));
        assert_eq!(reply(&req, &[]), Reply::Declined(DECLINED));
        req.questions.push(req.questions[0].clone());
        assert_eq!(reply(&req, &[]), Reply::Declined(MALFORMED));
    }

    #[test]
    fn decline_cancel_and_unavailable_are_distinct() {
        let req = request();
        assert_eq!(reply(&req, &[Answer::Declined]), Reply::Declined(DECLINED));
        assert_eq!(reply(&req, &[Answer::Cancelled]), Reply::Cancelled);
        assert_eq!(reply(&req, &[Answer::NobodyThere]), Reply::Unavailable);
        assert_eq!(reply(&req, &[Answer::PickYourself]), Reply::PickYourself);
    }
}
