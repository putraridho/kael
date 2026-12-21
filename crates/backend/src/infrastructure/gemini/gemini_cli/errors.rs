//! Gemini and Antigravity error wording.

use crate::ErrorKind;

/// How long until a quota resets, from Gemini's "Your quota will reset after
/// 3h20m5s." or Antigravity's "Resets in 40h18m44s." (the shared classifier only
/// knows the "resets <time>" wording).
pub(super) fn reset_after(message: &str) -> Option<String> {
    let lower = message.to_ascii_lowercase();
    for key in ["reset after ", "resets in "] {
        let Some(pos) = lower.find(key) else { continue };
        let at = pos + key.len();
        if let Some(word) = message[at..].split_whitespace().next().map(|w| w.trim_end_matches(['.', ','])) {
            if !word.is_empty() {
                return Some(word.to_string());
            }
        }
    }
    None
}

/// Whether `message` reports Antigravity's third-party model quota rather than the
/// whole provider's quota: first-party Gemini models can still serve.
pub(super) fn is_third_party_quota(message: &str) -> bool {
    message.to_ascii_lowercase().contains("third-party quota")
}

/// Antigravity ACP reports third-party quota exhaustion as plain warning text with
/// `stopReason: "end_turn"` and no usage or tool calls. Detect that banner so the
/// turn fails over instead of finishing as a green answer.
pub(in crate::infrastructure) fn inline_quota_notice(text: &str) -> bool {
    let trimmed = text.trim();
    if !trimmed.starts_with('⚠') {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("third-party quota") || lower.contains("quota reached")
}

/// What only these CLIs say: their capacity and auth wording, and a blank answer.
pub(super) fn classify_text(message: &str) -> Option<ErrorKind> {
    if is_third_party_quota(message) {
        return Some(ErrorKind::ModelQuota { resets_at: reset_after(message).map(String::into_boxed_str) });
    }
    let lower = message.to_lowercase();
    let has = |phrases: &[&str]| phrases.iter().any(|p| lower.contains(p));
    if has(&["resource_exhausted", "exhausted your capacity", "too many requests"]) {
        Some(ErrorKind::Quota { resets_at: None })
    } else if has(&[
        "authentication failed",
        "authentication required",
        "authentication error",
        "not authenticated",
        "auth method",
        "please sign in",
        "sign in to",
        "api key not valid",
        "api_key_invalid",
    ]) {
        Some(ErrorKind::Auth)
    } else if has(&["empty response", "empty answer"]) {
        Some(ErrorKind::Empty)
    } else if has(&["no longer supported", "client is no longer", "migrate to the antigravity"]) {
        Some(ErrorKind::Unsupported)
    } else if has(&["not trusted", "trust_workspace", "trust this folder", "trust this directory"]) {
        Some(ErrorKind::UnusableHere)
    } else {
        None
    }
}
