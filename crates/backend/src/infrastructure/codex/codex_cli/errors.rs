//! Codex error wording.

use crate::{classify_common, ErrorKind};

/// Codex's limit on one model ("You've hit your usage limit for GPT-6 Sol. Switch to another
/// model now, or try again at 5:00 PM."): the other models still serve, so only this one is left
/// out. Checked before the shared rules, which would read it as a limit on all of Codex.
fn is_model_limit(lower: &str) -> bool {
    lower.contains("usage limit for") && lower.contains("switch to another model")
}

/// Codex answers a ChatGPT plan that does not include Codex in the CLI with HTTP 429
/// `usage_not_included`: "To use Codex with your ChatGPT plan, upgrade to Plus".
fn is_plan_excluded(lower: &str) -> bool {
    lower.contains("usage_not_included") || lower.contains("to use codex with your chatgpt plan")
}

pub(super) fn classify_error(message: &str) -> ErrorKind {
        let lower = message.to_lowercase();
        if is_model_limit(&lower) {
            return ErrorKind::ModelQuota { resets_at: crate::resets_tail(message).map(Into::into) };
        }
        if is_plan_excluded(&lower) {
            return ErrorKind::PlanExcluded;
        }
        if let Some(kind) = classify_common(message) {
            return kind;
        }
        if lower.contains("not supported when using codex with a chatgpt account") {
            ErrorKind::NotEntitled
        } else if crate::has_token(&lower, "401") || lower.contains("missing bearer") {
            ErrorKind::Auth
        } else if ["not inside a git", "not a git repo", "requires a git repo"].iter().any(|p| lower.contains(p)) {
            ErrorKind::UnusableHere
        } else {
            crate::classify_fallback(message)
        }
}
