//! Decoding provider CLI and credential output into probe facts.

use serde_json::Value;

use crate::domain::availability::claude::ClaudeLogin;
use crate::domain::availability::codex::decode_base64url;

pub(super) fn parse_claude_login(text: &str) -> Option<ClaudeLogin> {
    if let Ok(value) = serde_json::from_str::<Value>(text.trim()) {
        let logged_in = value.get("loggedIn")?.as_bool()?;
        let plan = ["planTier", "subscriptionType"]
            .iter()
            .find_map(|key| value.get(key).and_then(Value::as_str).filter(|text| !text.is_empty()))
            .map(str::to_string);
        return Some(ClaudeLogin { logged_in, plan });
    }
    let lower = text.to_lowercase();
    if lower.contains("not logged in") || lower.contains("not authenticated") {
        Some(ClaudeLogin { logged_in: false, plan: None })
    } else if lower.contains("logged in") {
        Some(ClaudeLogin { logged_in: true, plan: None })
    } else {
        None
    }
}

pub(super) fn parse_grok_models(text: &str) -> Option<Vec<String>> {
    let mut in_section = false;
    let mut models = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("available models:") {
            in_section = true;
            continue;
        }
        if !in_section {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("* ").or_else(|| trimmed.strip_prefix("- ")) else {
            if !trimmed.is_empty() {
                in_section = false;
            }
            continue;
        };
        if let Some(id) = rest.split_whitespace().next().filter(|s| !s.is_empty()) {
            if !models.iter().any(|existing| existing == id) {
                models.push(id.to_string());
            }
        }
    }
    (!models.is_empty()).then_some(models)
}

pub(super) fn parse_agy_acp_models(line: &str) -> Option<Vec<String>> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    let items = value.pointer("/result/models/availableModels")?.as_array()?;
    let mut models = Vec::new();
    for item in items {
        if let Some(id) = item.get("modelId").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
            if !models.iter().any(|existing| existing == id) {
                models.push(id.to_string());
            }
        }
    }
    (!models.is_empty()).then_some(models)
}

/// The plan of a saved Grok login: the `tier` claim of a token in `auth.json`. Only the token's
/// claims are decoded (never checked or kept), and only the plan name leaves this function.
pub(super) fn grok_plan_from_auth(auth_json: &str) -> Option<String> {
    fn tokens(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) if s.split('.').count() == 3 => out.push(s.clone()),
            Value::Array(items) => items.iter().for_each(|i| tokens(i, out)),
            Value::Object(map) => map.values().for_each(|i| tokens(i, out)),
            _ => {}
        }
    }
    let auth: Value = serde_json::from_str(auth_json).ok()?;
    let mut found = Vec::new();
    tokens(&auth, &mut found);
    found.iter().find_map(|token| {
        let claims: Value = serde_json::from_slice(&decode_base64url(token.split('.').nth(1)?)?).ok()?;
        crate::domain::availability::grok::grok_plan_of_tier(claims.get("tier")?.as_u64()?).map(str::to_string)
    })
}

pub(super) fn codex_plan_from_auth(auth_json: &str) -> Option<String> {
    let auth: Value = serde_json::from_str(auth_json).ok()?;
    let payload = auth.pointer("/tokens/id_token")?.as_str()?.split('.').nth(1)?;
    let claims: Value = serde_json::from_slice(&decode_base64url(payload)?).ok()?;
    let plan = claims.pointer("/https:~1~1api.openai.com~1auth/chatgpt_plan_type")?.as_str()?;
    (!plan.is_empty()).then(|| plan.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grok_login_says_its_plan_through_its_tokens_tier() {
        let jwt = |claims: &str| {
            let b64 = |s: &str| {
                const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
                let bytes = s.as_bytes();
                let mut out = String::new();
                for chunk in bytes.chunks(3) {
                    let n = chunk.iter().enumerate().fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
                    for i in 0..=chunk.len() {
                        out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
                    }
                }
                out
            };
            format!("{}.{}.sig", b64(r#"{"alg":"none"}"#), b64(claims))
        };
        let auth = |claims: &str| format!(r#"{{"session":{{"access_token":"{}","refresh_token":"opaque"}}}}"#, jwt(claims));
        assert_eq!(grok_plan_from_auth(&auth(r#"{"sub":"u","tier":0}"#)).as_deref(), Some("free"));
        assert_eq!(grok_plan_from_auth(&auth(r#"{"tier":7}"#)).as_deref(), Some("supergrok_plus"));
        assert_eq!(grok_plan_from_auth(&auth(r#"{"tier":99}"#)), None, "an unknown tier is not guessed");
        assert_eq!(grok_plan_from_auth(&auth(r#"{"sub":"u"}"#)), None);
        assert_eq!(grok_plan_from_auth("not json"), None);
    }

    #[test]
    fn claude_json_status_logged_in_with_plan() {
        let login = parse_claude_login(r#"{"loggedIn":true,"subscriptionType":"max","planTier":"max_5x"}"#).unwrap();
        assert_eq!(login, ClaudeLogin { logged_in: true, plan: Some("max_5x".into()) });
        let login = parse_claude_login(r#"{"loggedIn":true,"subscriptionType":"pro"}"#).unwrap();
        assert_eq!(login.plan.as_deref(), Some("pro"));
    }

    #[test]
    fn claude_json_status_logged_out() {
        let login = parse_claude_login("{\n  \"loggedIn\": false\n}\n").unwrap();
        assert!(!login.logged_in);
    }

    #[test]
    fn claude_text_status_is_understood() {
        assert!(!parse_claude_login("Not logged in").unwrap().logged_in);
        assert!(parse_claude_login("Logged in as someone").unwrap().logged_in);
        assert_eq!(parse_claude_login("something else"), None);
        assert_eq!(parse_claude_login("{\"other\":1}"), None);
    }

    fn fake_auth(claims: &str) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut payload = String::new();
        for chunk in claims.as_bytes().chunks(3) {
            let number = chunk.iter().enumerate().fold(0u32, |acc, (index, byte)| acc | (*byte as u32) << (16 - 8 * index));
            for index in 0..chunk.len() + 1 {
                payload.push(ALPHABET[((number >> (18 - 6 * index)) & 63) as usize] as char);
            }
        }
        format!(r#"{{"tokens":{{"id_token":"head.{payload}.sig"}}}}"#)
    }

    #[test]
    fn codex_plan_comes_from_the_jwt_claim() {
        let auth = fake_auth(r#"{"https://api.openai.com/auth":{"chatgpt_plan_type":"plus"}}"#);
        assert_eq!(codex_plan_from_auth(&auth).as_deref(), Some("plus"));
    }

    #[test]
    fn codex_plan_is_none_when_absent_or_malformed() {
        assert_eq!(codex_plan_from_auth(&fake_auth(r#"{"sub":"x"}"#)), None);
        assert_eq!(codex_plan_from_auth(r#"{"tokens":{"id_token":"nodots"}}"#), None);
        assert_eq!(codex_plan_from_auth(r#"{"tokens":{}}"#), None);
        assert_eq!(codex_plan_from_auth("not json"), None);
    }

    #[test]
    fn grok_models_output_lists_active_account_models() {
        let key_out = "\
You are using XAI_API_KEY.

Default model: grok-4.6

Available models:
  * grok-4.6 (default)
  - grok-4.5
";
        assert_eq!(parse_grok_models(key_out), Some(vec!["grok-4.6".into(), "grok-4.5".into()]));
        let login_out = "You are logged in with grok.com.\n\nAvailable models:\n  * grok-4.7 (default)\nFinishing session…\n";
        assert_eq!(parse_grok_models(login_out), Some(vec!["grok-4.7".into()]));
        assert_eq!(parse_grok_models("no models here"), None);
    }

    #[test]
    fn agy_acp_session_response_extracts_available_models() {
        let line = r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s","models":{"availableModels":[{"modelId":"gemini-4-neon-high","name":"Gemini 4 Neon (High)"},{"modelId":"gemini-4-hydrogen-low","name":"Gemini 4 Hydrogen (Low)"}]}}}"#;
        assert_eq!(parse_agy_acp_models(line), Some(vec!["gemini-4-neon-high".into(), "gemini-4-hydrogen-low".into()]));
        assert_eq!(parse_agy_acp_models(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#), None);
        assert_eq!(parse_agy_acp_models("not json"), None);
    }
}
