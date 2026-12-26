//! Adding an MCP server to the project's `.mcp.json` (the file Claude Code reads for the
//! project and the discovery lists as `project`): `{"mcpServers": {"<name>": {...}}}`. A URL
//! is an HTTP server; anything else is a command run locally, with its arguments and
//! environment. What else the file holds is kept.

use super::json_file::{self, Json};
use std::path::{Path, PathBuf};

/// How a new server is reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpSpec {
    Http { url: String },
    Stdio { command: String, args: Vec<String>, env: Vec<(String, String)> },
}

impl McpSpec {
    /// What was typed for a server: a URL (`https://…`) or a command line
    /// (`npx -y @linear/mcp-server`), split into words the way a shell would, so quoted
    /// arguments with spaces stay whole. `None` when empty or the quotes do not close.
    pub fn parse(target: &str, env: Vec<(String, String)>) -> Option<Self> {
        let target = target.trim();
        if target.starts_with("http://") || target.starts_with("https://") {
            return Some(Self::Http { url: target.to_string() });
        }
        let mut words = shlex::split(target)?.into_iter();
        let command = words.next()?;
        Some(Self::Stdio { command, args: words.collect(), env })
    }

    /// A short name for the server from what it runs: `@linear/mcp-server` → `linear`,
    /// `https://mcp.lunagraph.app/x` → `lunagraph`.
    pub fn suggested_name(&self) -> String {
        super::mcp_new_server::suggested_name(self)
    }

    /// Where it runs, in a few words: `runs locally (npx)` or `over http`.
    pub fn about(&self) -> String {
        match self {
            Self::Http { .. } => "over http".to_string(),
            Self::Stdio { command, .. } => format!("runs locally ({})", command.rsplit('/').next().unwrap_or(command)),
        }
    }

    /// The entry `.mcp.json` holds for this server, keys in the order Claude's docs write them.
    pub(super) fn to_json(&self) -> Json {
        match self {
            Self::Http { url } => Json::from_iter([("type", Json::from("http")), ("url", Json::from(url.as_str()))]),
            Self::Stdio { command, args, env } => {
                let mut entry = vec![
                    ("command", Json::from(command.as_str())),
                    ("args", Json::Array(args.iter().map(|a| Json::from(a.as_str())).collect())),
                ];
                if !env.is_empty() {
                    entry.push(("env", env.iter().map(|(k, v)| (k.as_str(), Json::from(v.as_str()))).collect()));
                }
                Json::from_iter(entry)
            }
        }
    }
}

/// `KEY=value` pairs separated by spaces, a value with spaces in quotes; a word without `=` is
/// an error.
pub fn parse_env(text: &str) -> Result<Vec<(String, String)>, String> {
    quoted_words(text)?
        .iter()
        .map(|w| match w.split_once('=') {
            Some((k, v)) if !k.is_empty() => Ok((k.to_string(), v.to_string())),
            _ => Err("write each one as KEY=value, and a value with a space in quotes".into()),
        })
        .collect()
}

/// `text` split at its spaces, but for those in quotes. A `\` is only itself, as in a path.
pub fn quoted_words(text: &str) -> Result<Vec<String>, String> {
    let (mut words, mut word, mut quote) = (Vec::new(), None::<String>, None);
    for c in text.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    if quote.is_some() { Err("a quote is not closed".into()) } else { Ok(words) }
}

/// `pairs` written so that [`parse_env`] reads them back.
pub fn write_env(pairs: &[(String, String)]) -> String {
    pairs.iter().map(|(key, value)| format!("{key}={}", if value.is_empty() { String::new() } else { quoted(value) })).collect::<Vec<_>>().join(" ")
}

/// `word` in quotes when [`quoted_words`] would split it.
pub fn quoted(word: &str) -> String {
    if !word.is_empty() && !word.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
        return word.to_string();
    }
    word.split('"').map(|part| format!("\"{part}\"")).collect::<Vec<_>>().join("'\"'")
}

/// Whether `name` can name a server: letters, digits, `-` and `_`.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The project's MCP file.
pub fn path(project_dir: &Path) -> PathBuf {
    project_dir.join(".mcp.json")
}

/// The servers named in the project's `.mcp.json` (none when it is missing or not valid).
pub fn names(project_dir: &Path) -> Vec<String> {
    kael_shared::application::file_of_anybody::read_to_string(&path(project_dir))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("mcpServers").and_then(|s| s.as_object()).map(|s| s.keys().cloned().collect()))
        .unwrap_or_default()
}

/// Add `name` to the project's `.mcp.json`, creating it if needed. Refuses a name already in
/// the file and a file that is not a JSON object; on failure nothing changes.
pub fn add(project_dir: &Path, name: &str, spec: &McpSpec) -> Result<PathBuf, String> {
    add_entry(project_dir, name, spec.to_json())
}

/// [`add`] with the entry as the file will hold it.
pub(super) fn add_entry(project_dir: &Path, name: &str, entry: Json) -> Result<PathBuf, String> {
    if !valid_name(name) {
        return Err(format!("`{name}` is not a usable name (letters, digits, - and _)"));
    }
    let file = path(project_dir);
    put(&file, false, name, entry)?;
    Ok(file)
}

/// Adds `name` to the `mcpServers` of a JSON file, which only its owner reads when it is their
/// `own`. Refuses a name already in it; on failure nothing changes.
pub(super) fn put(file: &Path, own: bool, name: &str, entry: Json) -> Result<(), String> {
    json_file::update(file, own, |root| {
        let servers = root.entry("mcpServers".to_string()).or_insert_with(Json::object);
        let servers = servers.as_object_mut().ok_or_else(|| format!("mcpServers in {} is not an object", file.display()))?;
        if servers.contains_key(name) {
            return Err(format!("`{name}` is already in {}", file.display()));
        }
        servers.insert(name.to_string(), entry);
        Ok(())
    })
}

/// Take `name` out of the project's `.mcp.json`, keeping what else the file holds. Refuses a
/// name that is not in the file; on failure nothing changes.
pub fn remove(project_dir: &Path, name: &str) -> Result<PathBuf, String> {
    let file = path(project_dir);
    take(&file, false, name)?;
    Ok(file)
}

/// Takes `name` out of the `mcpServers` of a JSON file, see [`put`].
pub(super) fn take(file: &Path, own: bool, name: &str) -> Result<(), String> {
    let missing = || format!("`{name}` is not in {}", file.display());
    if !file.exists() {
        return Err(missing());
    }
    json_file::update(file, own, |root| {
        let servers = root.get_mut("mcpServers").and_then(Json::as_object_mut);
        servers.and_then(|servers| servers.shift_remove(name)).map(|_| ()).ok_or_else(missing)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_is_http_and_anything_else_a_command_with_a_name_from_it() {
        let linear = McpSpec::parse("npx -y @linear/mcp-server", vec![]).unwrap();
        assert_eq!(linear, McpSpec::Stdio { command: "npx".into(), args: vec!["-y".into(), "@linear/mcp-server".into()], env: vec![] });
        assert_eq!(linear.suggested_name(), "linear");
        assert_eq!(linear.about(), "runs locally (npx)");
        assert_eq!(McpSpec::parse("uvx mcp-server-git", vec![]).unwrap().suggested_name(), "git");
        assert_eq!(McpSpec::parse("npx -y srv /home/me/notes", vec![]).unwrap().suggested_name(), "srv");
        assert_eq!(McpSpec::parse("node /srv/notes", vec![]).unwrap().suggested_name(), "notes");
        let luna = McpSpec::parse(" https://mcp.lunagraph.app/sse ", vec![]).unwrap();
        assert_eq!(luna, McpSpec::Http { url: "https://mcp.lunagraph.app/sse".into() });
        assert_eq!(luna.suggested_name(), "lunagraph");
        assert_eq!(McpSpec::parse("  ", vec![]), None);
        assert_eq!(parse_env("A=1 B=x=y"), Ok(vec![("A".into(), "1".into()), ("B".into(), "x=y".into())]));
        assert!(parse_env("nope").is_err());
        let quoted = McpSpec::parse(r#"node "/Users/me/My Tools/server.js" --header "A: b""#, vec![]).unwrap();
        assert_eq!(quoted, McpSpec::Stdio { command: "node".into(), args: vec!["/Users/me/My Tools/server.js".into(), "--header".into(), "A: b".into()], env: vec![] });
        assert_eq!(McpSpec::parse(r#"node "unclosed"#, vec![]), None);
    }

    #[test]
    fn add_writes_the_project_file_keeps_the_rest_and_refuses_a_taken_name() {
        let dir = std::env::temp_dir().join(format!("jev-mcp-add-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(path(&dir), r#"{"other": 1, "mcpServers": {"old": {"command": "x"}}}"#).unwrap();
        let spec = McpSpec::parse("npx -y @linear/mcp-server", vec![("LINEAR_KEY".into(), "k".into())]).unwrap();
        add(&dir, "linear", &spec).expect("added");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path(&dir)).unwrap()).unwrap();
        assert_eq!(v["other"], 1);
        assert_eq!(v["mcpServers"]["old"]["command"], "x");
        assert_eq!(v["mcpServers"]["linear"]["args"][1], "@linear/mcp-server");
        assert_eq!(v["mcpServers"]["linear"]["env"]["LINEAR_KEY"], "k");
        let rows = crate::infrastructure::mcp_discovery::discover(&dir, None, false);
        assert!(rows.iter().any(|r| r.name == "linear"), "the discovery lists it: {rows:?}");
        assert!(add(&dir, "linear", &spec).unwrap_err().contains("already"));
        assert!(add(&dir, "bad name", &spec).is_err());
        remove(&dir, "linear").expect("removed");
        let text = std::fs::read_to_string(path(&dir)).unwrap();
        assert!(text.find("\"other\"") < text.find("\"mcpServers\""), "the file keeps its key order: {text}");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path(&dir)).unwrap()).unwrap();
        assert_eq!(v["other"], 1);
        assert_eq!(v["mcpServers"]["old"]["command"], "x");
        assert!(v["mcpServers"].get("linear").is_none());
        assert!(remove(&dir, "linear").unwrap_err().contains("not in"));
        std::fs::write(path(&dir), "[1]").unwrap();
        assert!(add(&dir, "x", &spec).is_err());
        assert_eq!(std::fs::read_to_string(path(&dir)).unwrap(), "[1]", "nothing changes on failure");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
