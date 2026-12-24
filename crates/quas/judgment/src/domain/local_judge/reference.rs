use super::*;

/// The original word-by-word implementation, kept to prove the fast one decides identically.
pub fn judge(request: &str) -> LocalJudgment {
    let text = Text::new(request);
    let opens_with_edit = text.starts_with_any(EDIT_WORDS) || text.starts_with_any(NOUN_VERBS);
    let edits = opens_with_edit || text.any_word(EDIT_WORDS) || text.joined_verb(NOUN_VERBS);
    let debug = text.any_word(DEBUG_WORDS) || text.any_phrase(DEBUG_PHRASES);
    let review = text.any_word(REVIEW_WORDS) || text.any_phrase(REVIEW_PHRASES);
    let simple = text.any_word(SIMPLE_EDIT_WORDS) || text.any_phrase(SIMPLE_EDIT_PHRASES);
    let asks = !opens_with_edit && (text.starts_with_any(QUESTION_STARTS) || text.any_word(EXPLAIN_WORDS) || text.any_phrase(EXPLAIN_PHRASES));
    let sensitive = text.any_word(SENSITIVE_WORDS);
    let words = text.words.len();
    let edit_p = if opens_with_edit || (simple && words <= SIMPLE_EDIT_MAX_WORDS) {
        OPENS_WITH_EDIT_P
    } else if edits {
        MENTIONS_EDIT_P
    } else {
        NO_EDIT_P
    };
    let pick = |task: TaskType, task_confidence: f64| LocalJudgment { task, task_confidence, edit_p, continues_p: NEW_TASK_CONTINUES };
    if review {
        return pick(TaskType::Review, CUE_CONFIDENCE);
    }
    if debug && words >= HARD_DEBUG_MIN_WORDS && !opens_with_edit {
        return pick(TaskType::HardDebug, CUE_CONFIDENCE);
    }
    if asks && !edits && !simple && !debug && !sensitive {
        return pick(TaskType::Explain, CLEAR_CONFIDENCE);
    }
    if simple && words <= SIMPLE_EDIT_MAX_WORDS && !debug && !sensitive {
        return pick(TaskType::SimpleEdit, CUE_CONFIDENCE);
    }
    if edits || debug {
        let task = if text.any_word(FRONTEND_WORDS) { TaskType::Frontend } else { TaskType::Feature };
        let confidence = if opens_with_edit { CLEAR_CONFIDENCE } else { CUE_CONFIDENCE };
        return pick(task, confidence);
    }
    if words <= FOLLOW_UP_WORDS {
        return LocalJudgment { task: TaskType::Unclear, task_confidence: 0.0, edit_p, continues_p: 1.0 };
    }
    pick(TaskType::Unclear, NO_CUE_CONFIDENCE)
}

/// The request lowercased, as words and as one space-joined string for phrases.
struct Text {
    words: Vec<String>,
    joined: String,
}

impl Text {
    fn new(request: &str) -> Self {
        let lower = request.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
        let mut words: Vec<String> = lower
            .split(|c: char| !(c.is_alphanumeric() || c == '\''))
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect();
        let joined = format!(" {} ", words.join(" "));
        while let Some(lead) = LEAD_INS.iter().find(|lead| words.len() > lead.len() && words.iter().zip(lead.iter()).all(|(w, l)| w == l)) {
            words.drain(..lead.len());
        }
        Self { words, joined }
    }

    fn any_word(&self, list: &[&str]) -> bool {
        self.words.iter().any(|w| list.contains(&w.as_str()))
    }

    fn any_phrase(&self, list: &[&str]) -> bool {
        list.iter().any(|p| self.joined.contains(&format!(" {p} ")))
    }

    /// Whether a word of `list` opens the request or follows a joining word.
    fn joined_verb(&self, list: &[&str]) -> bool {
        self.words.iter().enumerate().any(|(i, w)| list.contains(&w.as_str()) && (i == 0 || VERB_JOINERS.contains(&self.words[i - 1].as_str())))
    }

    fn starts_with_any(&self, list: &[&str]) -> bool {
        self.words.first().is_some_and(|w| list.contains(&w.as_str()))
    }
}

