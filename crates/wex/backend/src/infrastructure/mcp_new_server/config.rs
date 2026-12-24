//! Reading the entries a README writes for a provider's settings file, in JSON or TOML.

use serde_json::{Map, Value};

use super::pasted::{for_claude, from_home, is_url, LAUNCHERS, speaks_sse, usable_name, Named};
use super::NewServer;
use crate::infrastructure::mcp_project_file::McpSpec;

/// The keys the servers stand under, in the files of Claude and most others, VS Code,
/// Codex and Zed.
const LISTS: [&str; 4] = ["mcpServers", "servers", "mcp_servers", "context_servers"];

/// Settings of other programs, or of when a server is used. Leaving out one of [`LIMITS`] or
/// [`TIMES`] is said.
const LEFT_OUT: [&str; 20] = [
    "disabled", "enabled", "autoApprove", "alwaysAllow", "trust", "description", "name", "timeout", "startup_timeout_sec", "startup_timeout_ms", "tool_timeout_sec",
    "tools", "enabled_tools", "disabled_tools", "enabledTools", "disabledTools", "includeTools", "excludeTools", "gallery", "source",
];

/// Those that turn a server or some of its tools off, or ask before one runs.
pub(super) const LIMITS: [&str; 9] = ["disabled", "enabled", "tools", "enabled_tools", "disabled_tools", "enabledTools", "disabledTools", "includeTools", "excludeTools"];

/// How long a provider waits for the server: a first start that downloads it can need more.
const TIMES: [&str; 4] = ["timeout", "startup_timeout_sec", "startup_timeout_ms", "tool_timeout_sec"];

pub(in crate::infrastructure) fn matters(key: &str, value: &Value) -> bool {
    let nothing = match value {
        Value::Bool(on) => *on == (key == "enabled"),
        Value::Array(list) => list.iter().all(|tool| tool == "*"),
        Value::Object(map) => map.is_empty(),
        _ => value.is_null(),
    };
    (LIMITS.contains(&key) || TIMES.contains(&key)) && !nothing
}

/// The servers of a JSON text: a whole settings file, its list, or one server with or without
/// its name. Comments and commas before a closing bracket are fine.
pub(super) fn json(text: &str) -> Result<Vec<Named>, String> {
    let text = strict(text);
    let text = text.trim().trim_end_matches(',');
    let whole = if text.starts_with('"') { format!("{{{text}}}") } else { text.to_string() };
    let value: Value = serde_json::from_str(&whole).map_err(|e| if e.is_eof() { "this JSON has no end: paste all of it".to_string() } else { format!("this JSON can't be read, near line {}", e.line()) })?;
    servers(value)
}

/// `text` without the comments and the last commas that JSON does not have but READMEs do.
pub(in crate::infrastructure) fn strict(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_text = false;
    while let Some(c) = chars.next() {
        match (in_text, c, chars.peek().copied()) {
            (true, '\\', Some(next)) => {
                out.extend([c, next]);
                chars.next();
            }
            (_, '"', _) => {
                in_text = !in_text;
                out.push(c);
            }
            (false, '/', Some('/')) => while chars.next_if(|c| *c != '\n').is_some() {},
            (false, '/', Some('*')) => {
                let mut last = ' ';
                chars.next();
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            (false, '}' | ']', _) => {
                let kept = out.trim_end();
                if let Some(cut) = kept.strip_suffix(',').map(str::len) {
                    out.truncate(cut);
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// The servers of a `[mcp_servers.<name>]` text.
pub(super) fn toml(text: &str) -> Result<Vec<Named>, String> {
    let mut value: toml::Table = text.parse().map_err(|_| "this can't be read as TOML; paste all of it".to_string())?;
    let list = value.remove("mcp_servers").ok_or("this TOML holds no server")?;
    servers(serde_json::json!({ "mcp_servers": serde_json::to_value(list).map_err(|e| e.to_string())? }))
}

fn servers(value: Value) -> Result<Vec<Named>, String> {
    let Value::Object(mut root) = value else { return Err("this JSON holds no server".into()) };
    if let Some(Value::Object(inner)) = root.get("mcp").filter(|inner| inner.get("command").or_else(|| inner.get("url")).is_none_or(Value::is_object)) {
        root = inner.clone();
    }
    if root.contains_key("command") || root.contains_key("url") {
        let name = root.get("name").and_then(Value::as_str).map(usable_name);
        return Ok(vec![Named { name, server: server("this server", root)? }]);
    }
    let list = LISTS.iter().find_map(|key| root.remove(*key));
    let list = match list {
        Some(Value::Object(list)) => list,
        Some(_) => return Err("this JSON holds no server".into()),
        None => root,
    };
    let found: Vec<Named> = list
        .into_iter()
        .map(|(name, entry)| match entry {
            Value::Object(entry) => Ok(Named { server: server(&name, entry)?, name: Some(usable_name(&name)) }),
            _ => Err("this JSON holds no server".to_string()),
        })
        .collect::<Result<_, String>>()?;
    if found.is_empty() { Err("this JSON holds no server".into()) } else { Ok(found) }
}

/// One entry of a provider's settings, with its texts as they stand there.
pub(in crate::infrastructure) fn as_it_is(name: &str, entry: Map<String, Value>) -> Result<NewServer, String> {
    let texts = |value: &Value| -> Vec<String> {
        match value {
            Value::Array(list) => list.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            other => other.as_str().map(str::to_string).into_iter().collect(),
        }
    };
    let words: Vec<String> = ["command", "args", "url", "serverUrl", "httpUrl"].iter().filter_map(|key| entry.get(*key)).flat_map(texts).collect();
    let values = |key: &str| entry.get(key).and_then(Value::as_object).into_iter().flatten().filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string()))).collect::<Vec<_>>();
    let (env, headers) = ([values("env"), values("environment")].concat(), [values("headers"), values("http_headers")].concat());
    let read = server(name, entry)?;
    let (command, args) = words.split_first().map(|(command, args)| (command.clone(), args.to_vec())).unwrap_or_default();
    let spec = McpSpec::Stdio { command, args, env };
    let old = match read.spec {
        McpSpec::Http { .. } => NewServer { headers, ..McpSpec::Http { url: words.first().cloned().unwrap_or_default() }.into() },
        McpSpec::Stdio { .. } => spec.into(),
    };
    Ok(read.keeping(&old))
}

/// One entry. A setting that changes what runs, and that Kael cannot save, refuses it.
pub(super) fn server(name: &str, mut entry: Map<String, Value>) -> Result<NewServer, String> {
    let mut take = |keys: &[&str]| keys.iter().find_map(|key| entry.remove(*key));
    let transport = text(name, "type", take(&["type", "transport"]))?.map(|t| t.to_ascii_lowercase().replace(['-', '_'], ""));
    let url = text(name, "url", take(&["url", "serverUrl", "httpUrl"]))?;
    let mut command = match take(&["command"]) {
        Some(Value::Array(words)) => texts(name, "command", words)?,
        one => text(name, "command", one)?.into_iter().collect(),
    };
    match take(&["args"]) {
        None => {}
        Some(Value::Array(args)) => command.extend(texts(name, "args", args)?),
        Some(_) => return Err(format!("{name}: `args` is not a list")),
    }
    let mut env = pairs(name, "env", take(&["env", "environment"]))?;
    let mut headers = pairs(name, "headers", take(&["headers", "http_headers"]))?;
    let of_the_variable = |variable: &str| format!("${{{variable}}}");
    headers.extend(pairs(name, "env_http_headers", take(&["env_http_headers"]))?.into_iter().map(|(name, variable)| (name, of_the_variable(&variable))));
    if let Some(variable) = text(name, "bearer_token_env_var", take(&["bearer_token_env_var"]))? {
        headers.push(("Authorization".into(), format!("Bearer {}", of_the_variable(&variable))));
    }
    if let Some(variables) = take(&["env_vars"]) {
        let Value::Array(variables) = variables else { return Err(format!("{name}: `env_vars` is not a list")) };
        env.extend(texts(name, "env_vars", variables)?.into_iter().map(|variable| (variable.clone(), of_the_variable(&variable))));
    }
    if let Some(key) = entry.keys().find(|key| !LEFT_OUT.contains(&key.as_str())) {
        return Err(format!("{name} sets `{key}`, which /mcp add can't save yet: take it out and paste the rest"));
    }
    let left_out: Vec<String> = entry.iter().filter(|(key, value)| matters(key, value)).map(|(key, _)| key.clone()).collect();
    if let [line] = command.as_slice() {
        let words = shlex::split(line).unwrap_or_default();
        if words.len() > 1 && LAUNCHERS.contains(&words[0].as_str()) {
            command = words;
        }
    }
    let mut command = command.into_iter().map(from_home);
    match (command.next(), url, transport.as_deref()) {
        (Some(command_name), None, None | Some("stdio" | "local")) if headers.is_empty() && !command_name.trim().is_empty() => {
            Ok(NewServer { left_out, ..McpSpec::Stdio { command: command_name, args: command.collect(), env }.into() })
        }
        (None, Some(url), None | Some("http" | "streamablehttp" | "sse" | "remote")) if env.is_empty() => {
            if url.starts_with('$') {
                return Err(format!("{name} has an address that starts with a variable: put the address itself there"));
            }
            if !is_url(&url) {
                return Err(format!("{name} has an address without https:// in front"));
            }
            let sse = transport.map_or_else(|| speaks_sse(&url), |t| t == "sse" || t == "remote" && speaks_sse(&url));
            Ok(NewServer { headers, sse, left_out, ..McpSpec::Http { url }.into() })
        }
        _ => Err(format!("{name} is neither a command nor an http address that /mcp add can save")),
    }
}

fn texts(name: &str, key: &str, list: Vec<Value>) -> Result<Vec<String>, String> {
    list.into_iter().map(|item| text(name, key, Some(item)).map(Option::unwrap_or_default)).collect()
}

/// A text, with the numbers and switches people write bare.
fn text(name: &str, key: &str, value: Option<Value>) -> Result<Option<String>, String> {
    match value {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(for_claude(&s))),
        Some(v @ (Value::Number(_) | Value::Bool(_))) => Ok(Some(v.to_string())),
        Some(_) => Err(format!("{name}: `{key}` is not a text")),
    }
}

fn pairs(name: &str, key: &str, value: Option<Value>) -> Result<Vec<(String, String)>, String> {
    match value {
        None => Ok(Vec::new()),
        Some(Value::Object(map)) => map.into_iter().map(|(k, v)| Ok((k, text(name, key, Some(v))?.unwrap_or_default()))).collect(),
        Some(_) => Err(format!("{name}: `{key}` is not a list of names and values")),
    }
}
