//! The judgment used when Jev is not asked (no key) or gives no answer: keyword rules over the
//! request, tuned against Jev's own labels on a held-out set. It is deliberately conservative:
//! when unsure it says Unclear, which keeps the everyday model, and it only claims light work
//! (a lookup or explanation) when nothing in the request asks for a change, a fix or security.
//! Performs no IO.

use std::collections::HashMap;
use std::sync::LazyLock;

use super::security::{security_level, Security};
use super::thresholds::CODE_EDIT_P;
use super::word_hash::WordHash;

use kael_catalog::domain::model_table::TaskType;

/// What the local rules make of one request, in the shape routing reads from Jev.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalJudgment {
    pub task: TaskType,
    /// How sure the rules are; only light work reaches the confident-switch level.
    pub task_confidence: f64,
    /// Whether the request asks for a change.
    pub edit_p: f64,
    /// Whether it continues the previous work: a short request with no task cue does.
    pub continues_p: f64,
}

/// Up to this many words with no task cue reads as a follow-up ("yes, do it").
const FOLLOW_UP_WORDS: usize = 8;
/// A simple edit is short; a longer request with the same words is a feature.
const SIMPLE_EDIT_MAX_WORDS: usize = 30;
/// A failure description at least this long is debugging, not a quick fix.
const HARD_DEBUG_MIN_WORDS: usize = 20;

/// Confidence for light work and for a request that opens with an action ("add ...", "fix
/// ..."): at the confident-switch level, so a lookup can move to the cheap model mid-session and
/// the next clear request can move back.
const CLEAR_CONFIDENCE: f64 = 0.75;
/// Confidence for everything else the rules recognise: a new task, but not confident enough
/// to leave a warm provider that can do the work.
const CUE_CONFIDENCE: f64 = 0.6;
/// No cue at all.
const NO_CUE_CONFIDENCE: f64 = 0.3;
/// How sure the rules are that a change is asked for: an opening verb is clear; a verb further
/// in stays below the edit threshold, so it never turns a weak security word into security work.
const OPENS_WITH_EDIT_P: f64 = 0.9;
const MENTIONS_EDIT_P: f64 = 0.4;
const NO_EDIT_P: f64 = 0.1;
/// A recognised new request continues the previous work with this probability.
const NEW_TASK_CONTINUES: f64 = 0.3;

/// Open questions. Yes/no questions ("is this safe?", "can we...") and "why" are left out: in
/// Jev's labels they are mostly reviews, judgment calls or debugging.
const QUESTION_STARTS: &[&str] = &[
    "what", "what's", "where", "where's", "how", "which", "who", "when", "explain", "describe", "show",
    "find", "locate", "trace", "list", "summarize", "summarise", "apa", "bagaimana", "dimana",
    "jelaskan", "tunjukkan", "cari",
];
const EXPLAIN_WORDS: &[&str] = &["explain", "describe", "jelaskan", "overview", "summarize", "summarise", "understand"];
const EXPLAIN_PHRASES: &[&str] =
    &["walk me through", "where is", "where are", "where do", "how does", "how do", "what does", "what is", "which file"];
/// Verbs that ask for a change wherever they appear.
const EDIT_WORDS: &[&str] = &[
    "add", "implement", "create", "write", "refactor", "fix", "migrate", "introduce", "extract",
    "remove", "delete", "replace", "convert", "tambah", "tambahkan", "tambahin", "menambahkan", "buat",
    "buatkan", "buatin", "bikin", "membuat", "ubah", "ubahin", "mengubah", "ganti", "perbaiki",
    "memperbaiki", "benerin", "hapus", "hapusin", "menghapus",
];
/// Verbs that are also nouns ("the build", "the last update"): a change only when they open the
/// request or follow a joining word ("... and then update it").
const NOUN_VERBS: &[&str] = &["build", "change", "update", "make", "support", "move"];
const VERB_JOINERS: &[&str] = &["and", "then", "also", "to", "please", "pls"];
/// Polite openings skipped before reading the first word ("please add", "can you fix").
const LEAD_INS: &[&[&str]] = &[&["please"], &["pls"], &["can", "you"], &["could", "you"], &["would", "you"], &["let's"], &["lets"], &["tolong"], &["coba"]];
/// Words that describe a failure. "error" and "timeout" are left out: "add error handling" and
/// "add a timeout" are features.
const DEBUG_WORDS: &[&str] = &[
    "bug", "bugs", "crash", "crashes", "crashing", "exception", "fails", "failing", "failed", "failure",
    "broken", "regression", "flaky", "panic", "panics", "hang", "hangs", "hanging", "deadlock", "race",
    "intermittent", "intermittently", "wrong", "stuck",
];
const DEBUG_PHRASES: &[&str] = &["not working", "doesn't work", "does not work", "stopped working", "tidak jalan", "gak jalan"];
const REVIEW_WORDS: &[&str] = &["review", "critique", "nitpick"];
const REVIEW_PHRASES: &[&str] = &["look over", "sanity check", "code smell"];
const SIMPLE_EDIT_WORDS: &[&str] = &["rename", "typo", "typos", "bump", "spelling", "comment", "tweak", "reword"];
const SIMPLE_EDIT_PHRASES: &[&str] = &["remove unused", "remove the unused", "one line", "one-line"];
const FRONTEND_WORDS: &[&str] = &[
    "css", "tailwind", "svelte", "react", "component", "components", "ui", "button", "modal", "layout",
    "style", "styles", "frontend", "tsx", "jsx", "page", "html",
];
/// Security words that make a request more than a lookup even when it reads like one.
const SENSITIVE_WORDS: &[&str] = &[
    "auth", "token", "tokens", "secret", "secrets", "password", "passwords", "credential",
    "credentials", "permission", "permissions", "session", "sessions", "cookie", "cookies", "jwt",
    "oauth", "csrf", "xss", "injection", "vulnerability", "vulnerabilities", "security", "encrypt",
    "encryption",
];

pub(super) fn contains_words(request: &str, words: &[&str]) -> bool {
    Text::new(request).any_phrase(words)
}

/// The trained model shipped with the executable. Only weights are embedded, never prompts.
static MODEL: LazyLock<super::classifier::Model> = LazyLock::new(|| {
    super::classifier::Model::from_bytes(include_bytes!("classifier/weights.bin")).expect("validated embedded classifier")
});

/// Judge locally with a trained classifier, retaining conservative structural signals.
pub fn judge(request: &str) -> LocalJudgment {
    with_model(request, &MODEL)
}

/// Whether `request` is security work by the words alone: a strong security word, or a weaker one
/// ("login", "session") where code is to change.
pub fn is_security_work(request: &str) -> bool {
    match security_level(request) {
        Security::Strong => true,
        Security::Weak => judge(request).edit_p >= CODE_EDIT_P,
        Security::None => false,
    }
}

/// A network-free simple edit requires both a structural edit cue and a very confident
/// trained prediction. The score is a selection threshold, not a calibrated probability.
pub fn settled_edit(request: &str) -> bool {
    rules(request).task == TaskType::SimpleEdit && MODEL.predict_with(request, super::classifier::Thresholds { confidence: 0.98, margin: 0.95 }).is_some_and(|p| p.task == TaskType::SimpleEdit)
}

/// The same policy with explicit weights, for held-out evaluation and offline training.
/// A light prediction cannot widen the rule's light routes: the held-out set still contains
/// too many top-task misses there. A confident non-light prediction can correct the rules.
pub fn with_model(request: &str, model: &super::classifier::Model) -> LocalJudgment {
    let mut local = rules(request);
    if super::cascade::plain_follow_up(request) { return local; }
    if let Some(prediction) = model.predict_with(request, super::classifier::Thresholds::default()) {
        let light = matches!(prediction.task, TaskType::SimpleEdit | TaskType::Explain | TaskType::Docs | TaskType::CurrentInfo);
        let rule_light = matches!(local.task, TaskType::SimpleEdit | TaskType::Explain | TaskType::Docs | TaskType::CurrentInfo);
        if !light || rule_light {
            local.task = prediction.task;
            local.task_confidence = CLEAR_CONFIDENCE;
            local.continues_p = NEW_TASK_CONTINUES;
        }
    }
    local
}

/// Structural rules retained for fallback, edit/continuation signals and the evaluation baseline.
pub fn rules(request: &str) -> LocalJudgment {
    let text = Text::new(request);
    let opens_with_edit = text.starts_with(EDIT | NOUN_VERB);
    let edits = opens_with_edit || text.any_word(EDIT) || text.joined_verb;
    let debug = text.any_word(DEBUG) || text.any_phrase(DEBUG_PHRASES);
    let review = text.any_word(REVIEW) || text.any_phrase(REVIEW_PHRASES);
    let simple = text.any_word(SIMPLE_EDIT) || text.any_phrase(SIMPLE_EDIT_PHRASES);
    let asks = !opens_with_edit && (text.starts_with(QUESTION_START) || text.any_word(EXPLAIN) || text.any_phrase(EXPLAIN_PHRASES));
    let sensitive = text.any_word(SENSITIVE);
    let words = text.word_count;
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
        let task = if text.any_word(FRONTEND) { TaskType::Frontend } else { TaskType::Feature };
        let confidence = if opens_with_edit { CLEAR_CONFIDENCE } else { CUE_CONFIDENCE };
        return pick(task, confidence);
    }
    if words <= FOLLOW_UP_WORDS {
        return LocalJudgment { task: TaskType::Unclear, task_confidence: 0.0, edit_p, continues_p: 1.0 };
    }
    pick(TaskType::Unclear, NO_CUE_CONFIDENCE)
}

/// Which word lists a word belongs to, one bit per list.
type Lists = u16;
const EDIT: Lists = 1;
const NOUN_VERB: Lists = 1 << 1;
const JOINER: Lists = 1 << 2;
const QUESTION_START: Lists = 1 << 3;
const EXPLAIN: Lists = 1 << 4;
const DEBUG: Lists = 1 << 5;
const REVIEW: Lists = 1 << 6;
const SIMPLE_EDIT: Lists = 1 << 7;
const FRONTEND: Lists = 1 << 8;
const SENSITIVE: Lists = 1 << 9;

/// Every word of the lists above with the lists it is in, so one lookup per word of the request
/// answers all the list questions.
static WORD_LISTS: LazyLock<HashMap<&'static str, Lists, WordHash>> = LazyLock::new(|| {
    let mut map: HashMap<&'static str, Lists, WordHash> = HashMap::default();
    for (list, bit) in [
        (EDIT_WORDS, EDIT), (NOUN_VERBS, NOUN_VERB), (VERB_JOINERS, JOINER), (QUESTION_STARTS, QUESTION_START),
        (EXPLAIN_WORDS, EXPLAIN), (DEBUG_WORDS, DEBUG), (REVIEW_WORDS, REVIEW), (SIMPLE_EDIT_WORDS, SIMPLE_EDIT),
        (FRONTEND_WORDS, FRONTEND), (SENSITIVE_WORDS, SENSITIVE),
    ] {
        for word in list {
            *map.entry(word).or_default() |= bit;
        }
    }
    map
});

fn lists_of(word: &str) -> Lists {
    WORD_LISTS.get(word).copied().unwrap_or(0)
}

/// The request lowercased: which lists its words are in, how many words it has, and one
/// space-joined string for phrases.
struct Text {
    /// The lists any word is in (after the polite opening).
    seen: Lists,
    /// The lists the first word is in.
    first: Lists,
    /// A word of `NOUN_VERBS` that opens the request or follows a joining word.
    joined_verb: bool,
    word_count: usize,
    joined: String,
}

impl Text {
    fn new(request: &str) -> Self {
        let lower = request.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
        let mut words: Vec<&str> = lower.split(|c: char| !(c.is_alphanumeric() || c == '\'')).filter(|w| !w.is_empty()).collect();
        let mut joined = String::with_capacity(lower.len() + 2);
        joined.push(' ');
        for word in &words {
            joined.push_str(word);
            joined.push(' ');
        }
        let mut skip = 0;
        while let Some(lead) = LEAD_INS.iter().find(|lead| words.len() - skip > lead.len() && words[skip..].iter().zip(lead.iter()).all(|(w, l)| w == l)) {
            skip += lead.len();
        }
        words.drain(..skip);
        let (mut seen, mut joined_verb, mut previous) = (0, false, 0);
        for (i, word) in words.iter().enumerate() {
            let lists = lists_of(word);
            joined_verb |= lists & NOUN_VERB != 0 && (i == 0 || previous & JOINER != 0);
            seen |= lists;
            previous = lists;
        }
        Self { seen, first: words.first().map_or(0, |w| lists_of(w)), joined_verb, word_count: words.len(), joined }
    }

    fn any_word(&self, lists: Lists) -> bool {
        self.seen & lists != 0
    }

    fn any_phrase(&self, list: &[&str]) -> bool {
        list.iter().any(|p| self.has_phrase(p))
    }

    /// Whether ` {phrase} ` is in the joined words, without building that string.
    fn has_phrase(&self, phrase: &str) -> bool {
        let bytes = self.joined.as_bytes();
        self.joined.match_indices(phrase).any(|(at, _)| bytes[at - 1] == b' ' && bytes.get(at + phrase.len()) == Some(&b' '))
    }

    fn starts_with(&self, lists: Lists) -> bool {
        self.first & lists != 0
    }
}

#[cfg(test)]
mod reference;
#[cfg(test)]
mod tests;
