//! What a plugin holds, read from its folder. The four providers share one layout: a manifest,
//! `skills/`, `commands/`, `agents/`, a file of servers and one of hooks.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::inside;
use crate::infrastructure::mcp_discovery::plugin_servers;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_new_server::without_keys;
use crate::infrastructure::mcp_project_servers::own_text;

/// Where a manifest can be, the one read first ahead.
const MANIFESTS: [&str; 4] = [".claude-plugin/plugin.json", ".codex-plugin/plugin.json", ".antigravity-plugin/plugin.json", "plugin.json"];
/// The most files of one kind that are looked at, and how deep.
const MOST: usize = 500;
const DEEPEST: usize = 4;

/// Something that a plugin runs on the computer, or an address it connects to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// The server's name, or the event that a hook runs at.
    pub name: String,
    /// The command or address, with what looks like a key hidden.
    pub runs: String,
    /// It names the plugin's own folder by a variable.
    pub in_its_folder: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parts {
    pub skills: Vec<String>,
    pub commands: Vec<String>,
    /// Those of `commands` that take words after their name or run a shell line first.
    pub filled_in: Vec<String>,
    pub agents: Vec<String>,
    pub servers: Vec<Command>,
    pub hooks: Vec<Command>,
    pub others: Vec<Other>,
}

/// A kind of part that not every provider knows: `language servers`, and those that take it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Other {
    pub kind: &'static str,
    pub by: &'static [Provider],
}

const OTHERS: [(&str, &str, Other); 5] = [
    (".lsp.json", "lspServers", Other { kind: "language servers", by: &[Provider::Claude, Provider::Grok] }),
    ("monitors", "monitors", Other { kind: "monitors", by: &[Provider::Claude] }),
    ("bin", "bin", Other { kind: "programs for the shell", by: &[Provider::Claude, Provider::Antigravity] }),
    (".app.json", "apps", Other { kind: "ChatGPT apps", by: &[Provider::Codex] }),
    ("rules", "rules", Other { kind: "rules", by: &[Provider::Antigravity] }),
];

/// What the manifest says of the plugin.
#[derive(Debug, Clone, Default)]
pub(super) struct Manifest {
    pub name: Option<String>,
    pub version: String,
    pub description: String,
    /// It starts off, until the person turns it on.
    pub starts_off: bool,
    whole: Value,
}

impl Manifest {
    pub fn of(folder: &Path) -> Self {
        let whole = MANIFESTS.iter().find_map(|file| json(&folder.join(file))).unwrap_or_default();
        let text = |key: &str| whole[key].as_str().unwrap_or_default().trim().to_string();
        Self {
            name: Some(text("name")).filter(|name| !name.is_empty()),
            version: text("version"),
            description: text("description"),
            starts_off: whole["defaultEnabled"] == false || whole["disabled"] == true,
            whole,
        }
    }
}

fn json(file: &Path) -> Option<Value> {
    serde_json::from_str(&own_text(file)?).ok()
}

/// The paths under `key`, which is one or a list of them.
fn paths(value: &Value) -> Vec<&str> {
    value.as_str().into_iter().chain(value.as_array().into_iter().flatten().filter_map(Value::as_str)).collect()
}

fn entries(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().take(MOST).map(|entry| entry.path()).collect();
    found.sort();
    found
}

fn stem(path: &Path) -> Option<String> {
    Some(path.file_stem()?.to_string_lossy().into_owned())
}

/// The `.md` files in `at`, or `at` itself when it is one.
fn markdown(at: &Path, deep: usize, found: &mut Vec<PathBuf>) {
    if at.is_file() {
        if at.extension().is_some_and(|ext| ext == "md") && found.len() < MOST {
            found.push(at.into());
        }
    } else if deep < DEEPEST && at.is_dir() {
        for entry in entries(at).into_iter().filter(|entry| !entry.is_symlink()) {
            markdown(&entry, deep + 1, found);
        }
    }
}

/// The files of a kind: those in its own folder and those that the manifest names.
fn files(folder: &Path, manifest: &Manifest, kind: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    markdown(&folder.join(kind), 0, &mut found);
    for path in paths(&manifest.whole[kind]).into_iter().filter_map(|path| inside(folder, path)) {
        markdown(&path, 0, &mut found);
    }
    found.sort();
    found.dedup();
    found.retain(|file| !file.file_name().is_some_and(|name| name.eq_ignore_ascii_case("README.md")));
    found
}

/// The folders with a `SKILL.md`: in `skills/`, and where the manifest says.
fn skills(folder: &Path, manifest: &Manifest) -> Vec<String> {
    let named = paths(&manifest.whole["skills"]).into_iter().filter_map(|path| inside(folder, path));
    let mut found: Vec<PathBuf> = Vec::new();
    for at in std::iter::once(folder.join("skills")).chain(named) {
        let has_one = |folder: &PathBuf| folder.join("SKILL.md").is_file();
        if has_one(&at) {
            found.push(at);
        } else {
            found.extend(entries(&at).into_iter().filter(has_one));
        }
    }
    let mut names: Vec<String> = found.iter().filter_map(|folder| Some(folder.file_name()?.to_string_lossy().into_owned())).collect();
    names.sort();
    names.dedup();
    names
}

/// Whether a command's text is filled in when it is called: Codex leaves such a one out.
/// FOUND with codex 0.180.0 (2026-12-25): `$ARGUMENTS` and a shell line in `` !`…` `` are.
fn is_filled_in(text: &str) -> bool {
    let numbered = (1..=9).any(|n| text.contains(&format!("${n}")));
    numbered || text.contains("$ARGUMENTS") || text.contains("!`")
}

fn command(name: &str, entry: &Value) -> Option<Command> {
    let args = entry["args"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let words: Vec<&str> = ["url", "serverUrl", "httpUrl", "command"].iter().find_map(|key| entry[*key].as_str()).into_iter().chain(args).collect();
    let in_its_folder = words.iter().any(|word| word.contains("PLUGIN_ROOT"));
    (!words.is_empty()).then(|| Command { name: name.into(), runs: without_keys(&words), in_its_folder })
}

/// The commands of a file of hooks: `{"hooks": {"Stop": [{"hooks": [{"command": …}]}]}}`, where
/// the outer `hooks` and the inner list can be missing.
fn hooks_in(file: &Value) -> Vec<Command> {
    let events = if file["hooks"].is_object() { &file["hooks"] } else { file };
    let mut found = Vec::new();
    for (event, groups) in events.as_object().into_iter().flatten() {
        for group in groups.as_array().into_iter().flatten() {
            let handlers = group["hooks"].as_array().map_or_else(|| vec![group], |hooks| hooks.iter().collect());
            found.extend(handlers.into_iter().filter_map(|hook| command(event, hook)));
        }
    }
    found
}

fn hooks(folder: &Path, manifest: &Manifest) -> Vec<Command> {
    let declared = &manifest.whole["hooks"];
    let mut read: Vec<PathBuf> = ["hooks/hooks.json", "hooks.json"].iter().map(|file| folder.join(file)).collect();
    read.extend(paths(declared).into_iter().filter_map(|path| inside(folder, path)));
    read.sort();
    read.dedup();
    let mut found: Vec<Command> = read.iter().filter_map(|file| json(file)).flat_map(|file| hooks_in(&file)).collect();
    if declared.is_object() {
        found.extend(hooks_in(declared));
    }
    found
}

/// What the plugin in `folder` holds.
pub(super) fn of(folder: &Path, manifest: &Manifest) -> Parts {
    let names = |files: &[PathBuf]| {
        let mut names: Vec<String> = files.iter().filter_map(|file| stem(file)).collect();
        names.sort();
        names
    };
    let commands = files(folder, manifest, "commands");
    let filled_in: Vec<PathBuf> = commands.iter().filter(|file| own_text(file).is_some_and(|text| is_filled_in(&text))).cloned().collect();
    let mut servers = plugin_servers(folder);
    for file in ["mcp_config.json", "mcp.json"] {
        let more = json(&folder.join(file)).and_then(|file| file["mcpServers"].as_object().cloned());
        for (name, entry) in more.into_iter().flatten() {
            servers.entry(name).or_insert(entry);
        }
    }
    let has = |file: &str, key: &str| folder.join(file).exists() || !manifest.whole[key].is_null();
    Parts {
        skills: skills(folder, manifest),
        filled_in: names(&filled_in),
        commands: names(&commands),
        agents: names(&files(folder, manifest, "agents")),
        servers: servers.iter().filter_map(|(name, entry)| command(name, entry)).collect(),
        hooks: hooks(folder, manifest),
        others: OTHERS.into_iter().filter(|(file, key, _)| has(file, key)).map(|(_, _, other)| other).collect(),
    }
}
