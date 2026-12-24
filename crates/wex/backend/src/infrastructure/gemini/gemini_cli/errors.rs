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
    let lower = message.to_ascii_lowercase();
    lower.contains("third-party quota") || lower.contains("third-party usage limit")
}

/// Antigravity ACP reports quota exhaustion as a plain `⚠` warning line with
/// `stopReason: "end_turn"`, either alone at the start of a turn or appended after
/// tool calls and streamed text. Return that banner line when the last non-empty
/// line (outside any markdown code fence) is an Antigravity quota notice, so the
/// turn fails over instead of finishing as a green answer.
pub(in crate::infrastructure) fn inline_quota_notice(text: &str) -> Option<&str> {
    let mut in_fence = false;
    let mut last_line = None;
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            last_line = None;
            continue;
        }
        if !trimmed.is_empty() {
            last_line = (!in_fence).then_some(trimmed);
        }
    }
    let line = last_line?;
    if !line.starts_with('⚠') {
        return None;
    }
    let lower = line.to_ascii_lowercase();
    let is_limit = [
        "third-party quota",
        "third-party usage limit",
        "quota reached",
        "usage limit reached",
    ]
    .iter()
    .any(|p| lower.contains(p));
    let has_antigravity_cue =
        lower.contains("switch to gemini") || lower.contains("resets in ") || lower.contains("reset after ");
    (is_limit && has_antigravity_cue).then_some(line)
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
