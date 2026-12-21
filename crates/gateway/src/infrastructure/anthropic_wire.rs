//! The request body as Anthropic receives it: the model swapped in place.

use std::borrow::Cow;

use axum::body::Bytes;
use serde_json::Value;

use crate::domain::model_choice::{ALIAS, OLD_ALIAS};

/// `"model":"<alias>"` for each of the gateway's model names.
fn needles() -> [String; 2] {
    [ALIAS, OLD_ALIAS].map(|alias| format!("\"model\":\"{alias}\""))
}

/// Replace the model value, leaving every other byte of the body as sent.
pub fn set_model(body: &Bytes, model: &str) -> Bytes {
    let text = match std::str::from_utf8(body) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => String::from_utf8_lossy(body),
    };
    if let Some((i, needle)) = needles().into_iter().filter_map(|n| text.find(&n).map(|i| (i, n))).min_by_key(|(i, _)| *i) {
        let replacement = format!("\"model\":\"{model}\"");
        let mut out = String::with_capacity(text.len() - needle.len() + replacement.len());
        out.push_str(&text[..i]);
        out.push_str(&replacement);
        out.push_str(&text[i + needle.len()..]);
        return Bytes::from(out);
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(mut v) => {
            v["model"] = Value::String(model.into());
            serde_json::to_vec(&v).map(Bytes::from).unwrap_or_else(|_| body.clone())
        }
        Err(_) => body.clone(),
    }
}

/// How far into the body [`set_model_in_json`] looks for the model: Claude Code sends it first.
const MODEL_WINDOW: usize = 4096;

/// [`set_model`] for a body that is known to be valid UTF-8 (it parsed as JSON), so it need
/// not be validated again, a pass over every byte of a multi-megabyte body. Same output.
pub fn set_model_in_json(body: &Bytes, model: &str) -> Bytes {
    let head = &body[..body.len().min(MODEL_WINDOW)];
    let found = needles().into_iter().filter_map(|n| head.windows(n.len()).position(|w| w == n.as_bytes()).map(|i| (i, n))).min_by_key(|(i, _)| *i);
    match found {
        Some((i, needle)) => {
            let replacement = format!("\"model\":\"{model}\"");
            let mut out = Vec::with_capacity(body.len() - needle.len() + replacement.len());
            out.extend_from_slice(&body[..i]);
            out.extend_from_slice(replacement.as_bytes());
            out.extend_from_slice(&body[i + needle.len()..]);
            Bytes::from(out)
        }
        None => set_model(body, model),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_model_in_json_matches_set_model() {
        let late = format!("{{\"x\":\"{}\",\"model\":\"jev-code\",\"y\":1}}", "é".repeat(MODEL_WINDOW));
        let split = format!("{{\"x\":\"{}\"model\":\"jev-co", "a".repeat(MODEL_WINDOW - 20));
        for body in [
            "{\"model\":\"kael\",\"stream\":true}".to_string(),
            "{\"model\":\"kael\",\"x\":{\"model\":\"jev-code\"}}".to_string(),
            "{\"model\":\"jev-code\",\"x\":{\"model\":\"kael\"}}".to_string(),
            "{\"model\":\"jev-code\",\"stream\":true}".to_string(),
            "{\"model\":\"jev-code\"}".to_string(),
            "{\"stream\":true,\"model\":\"jev-code\",\"x\":\"hé ✓ \\\"model\\\":\\\"jev-code\\\"\"}".to_string(),
            "{\"model\": \"jev-code\",\"stream\":true}".to_string(),
            "{\"model\":\"other\"}".to_string(),
            late,
            split,
            "{\"a\":1}".to_string(),
            String::new(),
        ] {
            let body = Bytes::from(body);
            for model in ["m", "claude-haiku-4-5", "a-much-longer-model-name-than-the-alias"] {
                assert_eq!(set_model_in_json(&body, model), set_model(&body, model), "{}", String::from_utf8_lossy(&body[..body.len().min(80)]));
            }
        }
    }

    #[test]
    fn only_the_model_value_changes() {
        let body = Bytes::from_static(br#"{"model":"jev-code","messages":[{"role":"user","content":"h\u00e9 \"model\":\"jev-code\""}]}"#);
        let out = set_model(&body, "claude-sonnet-4-5");
        assert_eq!(&out[..], &br#"{"model":"claude-sonnet-4-5","messages":[{"role":"user","content":"h\u00e9 \"model\":\"jev-code\""}]}"#[..]);
        assert_eq!(&set_model(&body, "m")[..], &br#"{"model":"m","messages":[{"role":"user","content":"h\u00e9 \"model\":\"jev-code\""}]}"#[..]);
        let spaced = Bytes::from_static(br#"{"stream":true, "model": "jev-code"}"#);
        assert_eq!(&set_model(&spaced, "m")[..], &br#"{"model":"m","stream":true}"#[..]);
        let accented = Bytes::from("{\"model\":\"jev-code\",\"x\":\"hé ✓\"}");
        assert_eq!(&set_model(&accented, "claude-haiku")[..], "{\"model\":\"claude-haiku\",\"x\":\"hé ✓\"}".as_bytes());
        let invalid = Bytes::from_static(b"{\"model\":\"jev-code\",\"x\":\"\xff\"}");
        assert_eq!(&set_model(&invalid, "m")[..], "{\"model\":\"m\",\"x\":\"\u{fffd}\"}".as_bytes());
    }

    #[test]
    fn the_kael_model_is_swapped_and_the_first_model_wins() {
        let body = Bytes::from_static(br#"{"model":"kael","x":{"model":"jev-code"}}"#);
        assert_eq!(&set_model(&body, "m")[..], &br#"{"model":"m","x":{"model":"jev-code"}}"#[..]);
        let older = Bytes::from_static(br#"{"model":"jev-code","x":{"model":"kael"}}"#);
        assert_eq!(&set_model_in_json(&older, "m")[..], &br#"{"model":"m","x":{"model":"kael"}}"#[..]);
    }
}
