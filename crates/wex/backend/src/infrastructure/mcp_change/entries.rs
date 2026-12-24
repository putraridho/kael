//! What a provider's settings file holds for a server, for those whose file Kael changes itself.
//! Refuses what the provider could not start or sign in to.

use serde_json::{json, Map, Value};

use crate::infrastructure::json_file::Json;
use crate::infrastructure::mcp_new_server::{text_without_keys, NewServer};
use crate::infrastructure::mcp_project_file::McpSpec;

const NO_SSE: &str = "can't use a server of the older SSE kind";

/// What `server` holds that a provider may fill variables in, each with what to call it.
fn texts(server: &NewServer) -> Vec<(String, &str)> {
    let words: Vec<&String> = match &server.spec {
        McpSpec::Http { url } => vec![url],
        McpSpec::Stdio { command, args, .. } => std::iter::once(command).chain(args).collect(),
    };
    let values = server.values().iter().map(|(name, value)| (name.clone(), value.as_str()));
    values.chain(words.into_iter().map(|word| (text_without_keys(word), word.as_str()))).collect()
}

/// The entry Grok reads for `server`. It fills `${NAME}` in, wherever it stands, and also `$NAME`
/// and `$$`, which the others leave as they are.
pub(super) fn of_grok(server: &NewServer) -> Result<Map<String, Value>, String> {
    let is_filled = |text: &str| text.contains("$$") || text.split('$').skip(1).any(|after| after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'));
    if let Some((name, _)) = texts(server).iter().find(|(_, text)| is_filled(text)) {
        return Err(format!("would change the $ in {name}, which it reads as a variable: write ${{NAME}} if it is one"));
    }
    let values: Map<String, Value> = server.values().iter().map(|(name, value)| (name.clone(), value.as_str().into())).collect();
    let mut entry = Map::new();
    let of_values = match &server.spec {
        McpSpec::Http { url } => {
            entry.insert("url".into(), json!(url));
            if server.sse {
                entry.insert("type".into(), json!("sse"));
            }
            "headers"
        }
        McpSpec::Stdio { command, args, .. } => {
            entry.insert("command".into(), json!(command));
            if !args.is_empty() {
                entry.insert("args".into(), json!(args));
            }
            "env"
        }
    };
    if !values.is_empty() {
        entry.insert(of_values.into(), values.into());
    }
    Ok(entry)
}

/// The entry Antigravity reads for `server`. Its docs name no way to fill a `${NAME}` in.
pub(super) fn of_antigravity(server: &NewServer) -> Result<Json, String> {
    if let Some((name, _)) = texts(server).iter().find(|(_, text)| text.contains("${")) {
        return Err(not_filled(name));
    }
    if server.sse && matches!(server.spec, McpSpec::Http { .. }) {
        return Err(NO_SSE.into());
    }
    let McpSpec::Http { url } = &server.spec else { return Ok(server.to_json()) };
    let mut entry = vec![("serverUrl", Json::from(url.as_str()))];
    if !server.headers.is_empty() {
        entry.push(("headers", server.headers.iter().map(|(name, value)| (name.as_str(), Json::from(value.as_str()))).collect()));
    }
    Ok(Json::from_iter(entry))
}

fn not_filled(what: &str) -> String {
    format!("can't fill in the ${{…}} in {what}: put the value itself there")
}

/// The entry Codex reads for `server`. It fills no `${NAME}` in, but takes a variable by its name
/// for a whole environment value or header, and for a bearer token.
pub(super) fn of_codex(server: &NewServer) -> Result<Map<String, Value>, String> {
    let mut entry = Map::new();
    let mut set = |key: &str, value: Value| {
        if !(value.as_object().is_some_and(Map::is_empty) || value.as_array().is_some_and(Vec::is_empty)) {
            entry.insert(key.into(), value);
        }
    };
    let (mut plain, mut named) = (Map::new(), Map::new());
    let mut bearer = None;
    for (name, value) in server.values() {
        let bearers = value.strip_prefix("Bearer ").and_then(variable).filter(|_| name.eq_ignore_ascii_case("authorization"));
        match (variable(value), bearers) {
            (_, Some(token)) => bearer = Some(token),
            (Some(variable), _) => {
                named.insert(name.clone(), variable.into());
            }
            _ => {
                plain.insert(name.clone(), value.as_str().into());
            }
        }
    }
    let mut words = Vec::new();
    match &server.spec {
        McpSpec::Http { .. } if server.sse => return Err(NO_SSE.into()),
        McpSpec::Http { url } => {
            words.push(url.clone());
            set("url", json!(url));
            set("bearer_token_env_var", bearer.map_or(json!([]), Value::from));
            set("http_headers", plain.clone().into());
            set("env_http_headers", named.into());
        }
        McpSpec::Stdio { command, args, .. } => {
            if let Some((name, _)) = named.iter().find(|(name, variable)| variable.as_str() != Some(name)) {
                return Err(format!("can't fill in {name} from a variable of another name"));
            }
            words.extend(std::iter::once(command).chain(args).cloned());
            set("command", json!(command));
            set("args", json!(args));
            set("env", plain.clone().into());
            set("env_vars", named.keys().cloned().collect::<Vec<_>>().into());
        }
    }
    if let Some((name, _)) = plain.iter().find(|(_, value)| value.as_str().is_some_and(|value| value.contains("${"))) {
        return Err(not_filled(name));
    }
    match words.iter().find(|word| word.contains("${")) {
        Some(word) => Err(not_filled(&text_without_keys(word))),
        None => Ok(entry),
    }
}

/// The variable that is all of `value`: `${NAME}`.
pub(super) fn variable(value: &str) -> Option<&str> {
    let name = value.strip_prefix("${")?.strip_suffix('}')?;
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::mcp_new_server::named_in;

    fn server(text: &str) -> NewServer {
        named_in(text).unwrap().remove(0).1
    }

    #[test]
    fn grok_and_antigravity_get_an_entry_they_can_read() {
        let of = |text: &str| (Value::from(of_grok(&server(text)).unwrap()), of_antigravity(&server(text)).map(|entry| serde_json::to_value(entry).unwrap()));
        let local = json!({"command": "npx", "args": ["srv"], "env": {"K": "v"}});
        assert_eq!(of("x K=v npx srv"), (local.clone(), Ok(local)));
        let remote = r#"{"x": {"url": "https://x.example/mcp", "headers": {"A": "b"}}}"#;
        assert_eq!(of(remote), (json!({"url": "https://x.example/mcp", "headers": {"A": "b"}}), Ok(json!({"serverUrl": "https://x.example/mcp", "headers": {"A": "b"}}))));
        let (grok, antigravity) = of("x https://x.example/sse");
        assert_eq!((grok, antigravity), (json!({"url": "https://x.example/sse", "type": "sse"}), Err(NO_SSE.into())));
        let (grok, antigravity) = of(r#"{"x": {"command": "npx", "env": {"K": "${K}"}}}"#);
        assert_eq!(grok, json!({"command": "npx", "env": {"K": "${K}"}}));
        assert!(antigravity.unwrap_err().contains("${…} in K"));
        assert!(of("x npx srv '${DIR}/a'").1.unwrap_err().contains("${DIR}/a"));
        for text in ["x 'K=pa$$w' npx srv", "x K=a$HOME npx srv", "x npx srv '$_x'", "x K=a$$$ npx srv"] {
            assert!(of_grok(&server(text)).unwrap_err().contains("would change the $"), "{text}");
        }
        for text in ["x K=pa$ npx srv", "x K=5$-$9 npx srv", "x K=${A:-b}$ npx srv"] {
            assert!(of_grok(&server(text)).is_ok(), "{text}");
        }
    }

    #[test]
    fn codex_gets_an_entry_it_can_read() {
        let server = |text: &str| server(&format!("x {text}"));
        let entry = |text: &str| of_codex(&server(text)).map(Value::from);
        assert_eq!(entry("npx -y srv"), Ok(json!({"command": "npx", "args": ["-y", "srv"]})));
        assert_eq!(entry(r#"{"command": "npx", "env": {"A": "1", "KEY": "${KEY}"}}"#), Ok(json!({"command": "npx", "env": {"A": "1"}, "env_vars": ["KEY"]})));
        let headers = r#"{"url": "https://x.example/mcp", "headers": {"Authorization": "Bearer ${TOKEN}", "X-Team": "a", "X-Key": "${KEY}"}}"#;
        assert_eq!(entry(headers), Ok(json!({"url": "https://x.example/mcp", "bearer_token_env_var": "TOKEN", "http_headers": {"X-Team": "a"}, "env_http_headers": {"X-Key": "KEY"}})));
        for (text, why) in [
            ("https://x.example/sse", "SSE"),
            (r#"{"command": "npx", "env": {"A": "${B}"}}"#, "another name"),
            (r#"{"command": "npx", "env": {"A": "pre${B}"}}"#, "${…} in A"),
            (r#"{"command": "npx", "args": ["${DIR}/x"]}"#, "${…} in ${DIR}/x"),
            (r#"{"url": "https://x.example/${TEAM}"}"#, "fill in"),
        ] {
            assert!(entry(text).as_ref().is_err_and(|e| e.contains(why)), "{text}: {:?}", entry(text));
        }
    }
}
