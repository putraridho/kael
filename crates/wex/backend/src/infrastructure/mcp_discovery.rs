//! MCP server discovery and status across providers.
//!
//! Gathers MCP servers configured for Claude Code (`~/.claude.json` and local `.mcp.json`),
//! Codex (`~/.codex/config.toml`), Gemini / Antigravity (`~/.gemini/config/mcp_config.json`),
//! and Kael's internal worker delegation tool (`delegate_mcp`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::mcp_new_server::without_comments;
use super::mcp_project_servers::own_text;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpScope {
    Orchestrate,
    Project,
    Claude,
    Codex,
    Gemini,
}

impl std::fmt::Display for McpScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Orchestrate => write!(f, "orchestrate"),
            Self::Project => write!(f, "project"),
            Self::Claude => write!(f, "claude"),
            Self::Codex => write!(f, "codex"),
            Self::Gemini => write!(f, "gemini"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpTransport {
    Http,
    Sse,
    Stdio,
}

impl std::fmt::Display for McpTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http => write!(f, "http"),
            Self::Sse => write!(f, "sse"),
            Self::Stdio => write!(f, "stdio"),
        }
    }
}

/// Where a server's entry comes from, which decides who can change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpOrigin {
    /// A config file the person (or a provider's `mcp add`) wrote.
    Config,
    /// A Claude plugin: turned off with the plugin, never removed on its own.
    Plugin,
    /// A claude.ai connector: managed in claude.ai, with no local sign-in or removal.
    Connector,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRow {
    pub name: String,
    pub scope: McpScope,
    pub transport: McpTransport,
    pub target: String,
    pub origin: McpOrigin,
    /// Switched off in the provider's config (`"disabled": true`, Claude's `disabledMcpServers`).
    pub disabled: bool,
}

impl McpRow {
    /// A server written in a config file, switched on.
    pub fn new(name: impl Into<String>, scope: McpScope, transport: McpTransport, target: impl Into<String>) -> Self {
        Self { name: name.into(), scope, transport, target: target.into(), origin: McpOrigin::Config, disabled: false }
    }
}

#[derive(Debug, Clone, serde::Deserialize)]
struct McpRawEntry {
    #[serde(default, rename = "type")]
    transport_type: Option<String>,
    url: Option<String>,
    #[serde(rename = "serverUrl")]
    server_url: Option<String>,
    command: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    disabled: bool,
}

impl McpRawEntry {
    fn transport(&self) -> McpTransport {
        match self.transport_type.as_deref() {
            Some("http") => McpTransport::Http,
            Some("sse") => McpTransport::Sse,
            Some("stdio") => McpTransport::Stdio,
            _ => {
                if self.url.is_some() || self.server_url.is_some() {
                    McpTransport::Http
                } else {
                    McpTransport::Stdio
                }
            }
        }
    }

    /// This entry as a row of `scope`, from a config file.
    fn row(&self, name: String, scope: McpScope) -> McpRow {
        McpRow { disabled: self.disabled, ..McpRow::new(name, scope, self.transport(), self.target()) }
    }

    fn target(&self) -> String {
        if let Some(u) = self.url.as_deref().or(self.server_url.as_deref()) {
            u.to_string()
        } else if let Some(cmd) = self.command.as_deref() {
            if self.args.is_empty() {
                cmd.to_string()
            } else {
                format!("{cmd} {}", self.args.join(" "))
            }
        } else {
            String::new()
        }
    }
}

#[derive(Debug, Clone, serde::Deserialize)]
struct McpConfigFile {
    #[serde(default, rename = "mcpServers")]
    mcp_servers: BTreeMap<String, McpRawEntry>,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct ClaudeProjectConfig {
    #[serde(default, rename = "mcpServers")]
    mcp_servers: BTreeMap<String, McpRawEntry>,
    /// Servers (and connectors, by display name) switched off for this project.
    #[serde(default, rename = "disabledMcpServers")]
    disabled: Vec<String>,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct ClaudeConfigFile {
    #[serde(default, rename = "mcpServers")]
    mcp_servers: BTreeMap<String, McpRawEntry>,
    #[serde(default)]
    projects: BTreeMap<String, ClaudeProjectConfig>,
    /// claude.ai connectors, by the name `claude mcp list` prints.
    #[serde(default, rename = "claudeAiMcpEverConnected")]
    connectors: Vec<String>,
}

fn json(path: &Path) -> Option<Value> {
    own_text(path).and_then(|text| serde_json::from_str(&text).ok())
}

/// The servers a plugin brings: its `.mcp.json` (under `mcpServers` or at the top level) and
/// the `mcpServers` of its `.claude-plugin/plugin.json` (inline, or a path to a file).
fn plugin_servers(dir: &Path) -> BTreeMap<String, Value> {
    let entries = |mut file: Value| -> BTreeMap<String, Value> {
        let servers = file.get_mut("mcpServers").map(Value::take).unwrap_or(file);
        servers.as_object().into_iter().flatten().filter(|(_, entry)| entry.is_object()).map(|(name, entry)| (name.clone(), entry.clone())).collect()
    };
    let mut out = json(&dir.join(".mcp.json")).map(entries).unwrap_or_default();
    if let Some(manifest) = json(&dir.join(".claude-plugin/plugin.json")) {
        let declared = match &manifest["mcpServers"] {
            Value::String(path) => json(&dir.join(path.trim_start_matches("./"))).map(entries).unwrap_or_default(),
            Value::Object(_) => entries(serde_json::json!({ "mcpServers": manifest["mcpServers"].clone() })),
            _ => BTreeMap::new(),
        };
        for (name, entry) in declared {
            out.entry(name).or_insert(entry);
        }
    }
    out
}

/// Which plugins are switched on: the user's `~/.claude/settings.json`, then the settings `of`
/// the project, later files winning.
fn enabled_plugins(claude_home: &Path, of: &[PathBuf]) -> BTreeMap<String, bool> {
    let mut on = BTreeMap::new();
    for file in std::iter::once(&claude_home.join("settings.json")).chain(of) {
        let Some(settings) = json(file) else { continue };
        for (id, value) in settings["enabledPlugins"].as_object().into_iter().flatten() {
            if let Some(v) = value.as_bool() {
                on.insert(id.clone(), v);
            }
        }
    }
    on
}

/// The servers of the plugins switched on for this project, named as `claude mcp list` names
/// them (`plugin:<plugin>:<server>`), each with its entry. `claude`: the person's own folder of
/// Claude Code settings; `settings`: those of the project that count; `leaves_out`: whether a plugin
/// is not wanted, by its id.
pub(super) fn claude_plugins(project_dir: &Path, claude: &Path, settings: &[PathBuf], leaves_out: impl Fn(&str) -> bool) -> Vec<(String, Value)> {
    let installed = json(&claude.join("plugins/installed_plugins.json")).unwrap_or_default();
    let enabled = enabled_plugins(claude, settings);
    let mut servers = Vec::new();
    for (id, installs) in installed["plugins"].as_object().into_iter().flatten() {
        if enabled.get(id) != Some(&true) || leaves_out(id) {
            continue;
        }
        let here = |i: &&Value| i["projectPath"].as_str().is_none_or(|p| Path::new(p) == project_dir);
        let Some(dir) = installs.as_array().and_then(|a| a.iter().find(here)).and_then(|i| i["installPath"].as_str()) else { continue };
        let plugin = id.split('@').next().unwrap_or(id);
        servers.extend(plugin_servers(Path::new(dir)).into_iter().map(|(name, entry)| (format!("plugin:{plugin}:{name}"), entry)));
    }
    servers
}

/// Claude Code's settings files of a project, the one that wins last.
pub(super) fn settings_files(project_dir: &Path) -> [PathBuf; 2] {
    ["settings.json", "settings.local.json"].map(|file| project_dir.join(".claude").join(file))
}

/// [`claude_plugins`] as rows.
fn claude_plugin_rows(project_dir: &Path, home: &Path) -> Vec<McpRow> {
    let row = |(name, entry)| Some(McpRow { origin: McpOrigin::Plugin, ..serde_json::from_value::<McpRawEntry>(entry).ok()?.row(name, McpScope::Claude) });
    claude_plugins(project_dir, &home.join(".claude"), &settings_files(project_dir), |_| false).into_iter().filter_map(row).collect()
}

/// The servers of an `{"mcpServers": {…}}` file as rows of `scope`; nothing when it is missing
/// or not valid. Antigravity reads its file with comments and last commas.
fn config_file_rows(path: &Path, scope: McpScope) -> Vec<McpRow> {
    own_text(path)
        .map(|content| if scope == McpScope::Gemini { without_comments(&content) } else { content })
        .and_then(|content| serde_json::from_str::<McpConfigFile>(&content).ok())
        .map(|cfg| cfg.mcp_servers.into_iter().map(|(name, entry)| entry.row(name, scope)).collect())
        .unwrap_or_default()
}

/// Parses the `[mcp_servers.<name>]` tables of a Codex `config.toml` (also written inline as
/// `mcp_servers = { name = { … } }`). A file that is not valid TOML lists nothing.
pub fn parse_codex_toml(content: &str) -> Vec<McpRow> {
    let Ok(root) = content.parse::<toml::Table>() else { return Vec::new() };
    let Some(servers) = root.get("mcp_servers").and_then(toml::Value::as_table) else { return Vec::new() };
    servers
        .iter()
        .filter_map(|(name, entry)| {
            let entry = entry.as_table()?;
            let text = |key: &str| entry.get(key).and_then(toml::Value::as_str).map(str::to_string);
            let args: Vec<String> = entry
                .get("args")
                .and_then(toml::Value::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let disabled = entry.get("enabled").and_then(toml::Value::as_bool) == Some(false);
            let raw = McpRawEntry { transport_type: None, url: text("url"), server_url: None, command: text("command"), args, disabled };
            Some(raw.row(name.clone(), McpScope::Codex))
        })
        .collect()
}

/// Discovers all configured MCP servers across providers.
pub fn discover(project_dir: &Path, home: Option<&Path>, orchestrate_on: bool) -> Vec<McpRow> {
    let mut rows = Vec::new();

    if orchestrate_on {
        rows.push(McpRow::new("kael", McpScope::Orchestrate, McpTransport::Stdio, "delegate_mcp (worker delegation)"));
    }

    rows.extend(config_file_rows(&project_dir.join(".mcp.json"), McpScope::Project));
    rows.extend(config_file_rows(&project_dir.join(".agents/mcp_config.json"), McpScope::Gemini));

    let Some(home) = home else { return rows };
    let claude_json = own_text(&home.join(".claude.json")).and_then(|c| serde_json::from_str::<ClaudeConfigFile>(&c).ok());
    if let Some(cfg) = claude_json {
        let keys = super::mcp_project_servers::folder_keys(project_dir);
        let projects: Vec<&ClaudeProjectConfig> = cfg.projects.iter().filter(|(folder, _)| keys.contains(folder)).map(|(_, held)| held).collect();
        let switched_off = |name: &str| projects.iter().any(|p| p.disabled.iter().any(|d| d == name));
        let mut claude_rows: Vec<McpRow> = cfg.mcp_servers.iter().map(|(name, entry)| entry.row(name.clone(), McpScope::Claude)).collect();
        for (name, entry) in projects.iter().flat_map(|p| &p.mcp_servers) {
            if !claude_rows.iter().any(|r| r.name == *name) {
                claude_rows.push(entry.row(name.clone(), McpScope::Claude));
            }
        }
        for name in cfg.connectors {
            claude_rows.push(McpRow { origin: McpOrigin::Connector, ..McpRow::new(name, McpScope::Claude, McpTransport::Http, "claude.ai connector") });
        }
        for mut row in claude_rows {
            row.disabled |= switched_off(&row.name);
            rows.push(row);
        }
    }
    rows.extend(claude_plugin_rows(project_dir, home));

    if let Some(content) = own_text(&home.join(".codex/config.toml")) {
        rows.extend(parse_codex_toml(&content));
    }
    rows.extend(config_file_rows(&home.join(".gemini/config/mcp_config.json"), McpScope::Gemini));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_codex_toml_extracts_servers_and_skips_subtables() {
        let toml = r#"
model = "gpt-6-astra"

[mcp_servers.remote]
url = "https://example.com/mcp"

[mcp_servers.remote.tools.foo]
approval_mode = "approve"

[mcp_servers.local]
command = "npx"

[other_section]
key = "value"
"#;
        let rows = parse_codex_toml(toml);
        assert_eq!(rows.len(), 2);
        let rows: Vec<McpRow> = { let mut r = rows; r.sort_by_key(|r| r.name != "remote"); r };
        assert_eq!(rows[0].name, "remote");
        assert_eq!(rows[0].scope, McpScope::Codex);
        assert_eq!(rows[0].transport, McpTransport::Http);
        assert_eq!(rows[0].target, "https://example.com/mcp");

        assert_eq!(rows[1].name, "local");
        assert_eq!(rows[1].scope, McpScope::Codex);
        assert_eq!(rows[1].transport, McpTransport::Stdio);
        assert_eq!(rows[1].target, "npx");
    }

    #[test]
    fn codex_args_comments_quoted_names_and_inline_tables_are_read() {
        let toml = r#"
[mcp_servers."docs.site"]
command = "npx" # the runner
args = ["-y", "@acme/docs-mcp"]

[mcp_servers]
inline = { url = "https://inline.example/mcp" }
"#;
        let rows = parse_codex_toml(toml);
        let find = |n: &str| rows.iter().find(|r| r.name == n).unwrap_or_else(|| panic!("{n} in {rows:?}"));
        assert_eq!(find("docs.site").target, "npx -y @acme/docs-mcp");
        assert_eq!(find("inline").transport, McpTransport::Http);
        assert!(parse_codex_toml("not = [valid").is_empty());
    }

    #[test]
    fn claude_plugins_and_connectors_are_listed() {
        let home = std::env::temp_dir().join(format!("jev-mcp-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let write = |path: &str, text: String| {
            let path = home.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let at = |dir: &str| home.join(dir).display().to_string();
        write(".claude.json", r#"{"mcpServers":{"mine":{"url":"https://same"}},"claudeAiMcpEverConnected":["claude.ai Gmail"]}"#.into());
        write(".claude/settings.json", r#"{"enabledPlugins":{"flat@m":true,"wrapped@m":true,"off@m":false}}"#.into());
        write(".claude/plugins/installed_plugins.json", serde_json::json!({"plugins": {
            "flat@m": [{"installPath": at("flat")}],
            "wrapped@m": [{"installPath": at("wrapped")}],
            "off@m": [{"installPath": at("flat")}],
        }}).to_string());
        write("flat/.mcp.json", r#"{"a":{"url":"https://a"},"dup":{"url":"https://same"}}"#.into());
        write("wrapped/.mcp.json", r#"{"mcpServers":{"b":{"command":"run"}}}"#.into());
        let names: Vec<String> = discover(&home.join("project"), Some(&home), false).into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["mine", "claude.ai Gmail", "plugin:flat:a", "plugin:flat:dup", "plugin:wrapped:b"]);
        let wrapped = claude_plugins(&home.join("project"), &home.join(".claude"), &[], |id| id == "flat@m");
        assert_eq!(wrapped.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["plugin:wrapped:b"]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn plugin_manifests_project_switches_and_disabled_servers_are_read() {
        let home = std::env::temp_dir().join(format!("jev-mcp-sources-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let project = home.join("project");
        let write = |path: &Path, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let key = project.display().to_string();
        write(&home.join(".claude.json"), &serde_json::json!({
            "mcpServers": {"mine": {"url": "https://m"}},
            "projects": {key: {"disabledMcpServers": ["mine"], "mcpServers": {"here": {"command": "x"}}}},
            "claudeAiMcpEverConnected": ["claude.ai Gmail"],
        }).to_string());
        write(&home.join(".claude/settings.json"), r#"{"enabledPlugins":{"inline@m":false}}"#);
        write(&project.join(".claude/settings.local.json"), r#"{"enabledPlugins":{"inline@m":true}}"#);
        write(&home.join(".claude/plugins/installed_plugins.json"), &serde_json::json!({"plugins": {"inline@m": [{"installPath": home.join("inline").display().to_string()}]}}).to_string());
        write(&home.join("inline/.claude-plugin/plugin.json"), r#"{"name":"inline","mcpServers":{"api":{"command":"${CLAUDE_PLUGIN_ROOT}/srv"}}}"#);
        write(&project.join(".agents/mcp_config.json"), r#"{"mcpServers":{"ag":{"serverUrl":"https://ag","disabled":true}}}"#);
        let rows = discover(&project, Some(&home), false);
        let find = |n: &str| rows.iter().find(|r| r.name == n).unwrap_or_else(|| panic!("{n} in {rows:?}")).clone();
        assert!(find("mine").disabled, "switched off for this project");
        assert_eq!(find("claude.ai Gmail").origin, McpOrigin::Connector);
        let api = find("plugin:inline:api");
        assert_eq!((api.origin, api.scope), (McpOrigin::Plugin, McpScope::Claude), "inline plugin.json servers, turned on by the project");
        std::fs::create_dir_all(project.join(".git")).unwrap();
        std::fs::create_dir_all(project.join("sub")).unwrap();
        assert!(discover(&project.join("sub"), Some(&home), false).iter().any(|r| r.name == "here"), "Claude keeps a folder's servers under its repository");
        let ag = find("ag");
        assert_eq!((ag.scope, ag.disabled), (McpScope::Gemini, true));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn discover_with_orchestrate_adds_delegate() {
        let empty = std::env::temp_dir().join(format!("jev-mcp-empty-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        let rows = discover(&empty, None, true);
        let _ = std::fs::remove_dir_all(&empty);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "kael");
        assert_eq!(rows[0].scope, McpScope::Orchestrate);
    }
}
