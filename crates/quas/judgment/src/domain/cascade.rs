//! The first step of the judge cascade: a short, plain follow-up ("ok", "go on", "yes do it")
//! is settled by the local rules, so it never waits on Jev. Anything that could change the
//! route (a question, a correction, security wording, a named task) is left for Jev.

use super::local_judge::{self, contains_words};
use super::security::{security_level, Security};

/// Explicit continuations, rather than every short request with no recognized task word.
pub fn plain_follow_up(request: &str) -> bool {
    let normalized = request.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").to_lowercase();
    matches!(normalized.as_str(), "ok" | "okay" | "yes" | "yes do it" | "do it" | "go on" | "continue" | "proceed" | "go ahead" | "yes go ahead" | "ya lanjut" | "iya silakan" | "lanjut")
}

/// Words that may mean the last answer was wrong, in English and Indonesian. A message with
/// one of them is never settled locally: Jev decides whether it is a correction.
const CORRECTION_WORDS: &[&str] = &[
    "no", "not", "wrong", "still", "again", "doesn't", "didn't", "isn't", "broken", "undo",
    "revert", "instead", "actually", "but", "why", "salah", "bukan", "masih", "kok", "tidak",
    "gak", "nggak", "jangan",
];

/// Whether the local rules alone may settle `request`: it follows an earlier turn, asks no
/// question, has no security or correction wording, and the local judge reads it as a plain
/// continuation of no task of its own.
pub fn settled_locally(request: &str, has_previous_turn: bool) -> bool {
    if !has_previous_turn || request.contains('?') || security_level(request) != Security::None
        || contains_words(request, CORRECTION_WORDS)
    {
        return false;
    }
    if plain_follow_up(request) { return true; }
    request.split_whitespace().count() <= 30 && local_judge::settled_edit(request)
}

#[cfg(test)]
mod tests {
    use super::settled_locally;

    #[test]
    fn only_plain_follow_ups_settle() {
        for prompt in ["yes do it", "go on", "ok", "ya lanjut", "iya silakan"] {
            assert!(settled_locally(prompt, true), "{prompt}");
        }
        for prompt in ["no", "not that", "still", "again", "doesn’t work", "didn't", "isn't", "undo", "revert", "instead", "actually", "but", "why", "salah", "bukan", "masih", "kok", "tidak", "gak", "nggak", "jangan", "yes?", "token", "one two three four five six seven eight nine"] {
            assert!(!settled_locally(prompt, true), "{prompt}");
        }
        assert!(!settled_locally("yes do it", false));
    }
}
