//! What a plugin holds, read from its folder. The four providers share one layout: a manifest,
//! `skills/`, `commands/`, `agents/`, a file of servers and one of hooks.

use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::settings;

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
    /// The command or address in full: the person reads it before they say yes, and it comes from
    /// the plugin's files, where no key of theirs is.
    pub runs: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hook {
    pub command: Command,
    /// It asks a model instead of running a command.
    pub asks: bool,
    /// Its group among those of the event, and its place in the group.
    pub at: (usize, usize),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parts {
    pub skills: Vec<String>,
    pub commands: Vec<String>,
    pub agents: Vec<String>,
    /// Only a pack of Kael's own has these.
    pub recipes: Vec<String>,
    pub servers: Vec<Command>,
    pub hooks: Vec<Hook>,
    pub others: Vec<Other>,
    /// The files of servers and hooks that cannot be read, so there may be more of them.
    pub unread: Vec<String>,
}

/// A kind of part that not every provider knows: `language servers`, and those that take it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Other {
    pub kind: &'static str,
    pub by: &'static [Provider],
}

/// The file or folder of a kind, and the word for it in a manifest.
const OTHERS: [(&str, &str, Other); 6] = [
    (".lsp.json", "lspServers", Other { kind: "language servers", by: &[Provider::Claude, Provider::Grok] }),
    ("monitors", "monitors", Other { kind: "monitors", by: &[Provider::Claude] }),
    ("themes", "themes", Other { kind: "themes", by: &[Provider::Claude] }),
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
    /// The manifest that is there and cannot be read.
    unread: Option<String>,
}

impl Manifest {
    pub fn of(folder: &Path) -> Self {
        let mut unread = None;
        let mut read = |file: &str| settings(&within(folder, file)?, false).unwrap_or_else(|_| {
            unread = Some(file.to_string());
            None
        });
        let whole = MANIFESTS.iter().find_map(|file| read(file)).unwrap_or_default();
        Self { unread, ..Self::from(whole) }
    }

    fn from(whole: Value) -> Self {
        let text = |key: &str| whole[key].as_str().unwrap_or_default().trim().to_string();
        Self {
            name: Some(text("name")).filter(|name| !name.is_empty()),
            version: text("version"),
            description: text("description"),
            starts_off: whole["defaultEnabled"] == false || whole["disabled"] == true,
            whole,
            unread: None,
        }
    }
}

/// The file or folder that `path` names in a plugin; `None` when it is missing, or leads out of
/// the plugin by its words or by a link.
fn within(folder: &Path, path: &str) -> Option<PathBuf> {
    let plain = |part| matches!(part, Component::Normal(_) | Component::CurDir);
    let at = folder.join(path).canonicalize().ok()?;
    (Path::new(path).components().all(plain) && at.starts_with(folder.canonicalize().ok()?)).then_some(at)
}

/// The paths under `key`, which is one or a list of them.
fn paths(value: &Value) -> impl Iterator<Item = &str> {
    value.as_str().into_iter().chain(value.as_array().into_iter().flatten().filter_map(Value::as_str))
}

fn entries(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().take(MOST).map(|entry| entry.path()).collect();
    found.sort();
    found
}

/// A file of a kind that is one `.md` each, and its name: that of the file, after those of the
/// folders it is in (`docs:check`).
type Named = (String, PathBuf);

fn markdown(at: &Path, before: &str, deep: usize, found: &mut Vec<Named>) {
    let stem = at.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    if at.is_file() {
        if at.extension().is_some_and(|ext| ext == "md") && !stem.eq_ignore_ascii_case("readme") && found.len() < MOST {
            found.push((format!("{before}{stem}"), at.into()));
        }
    } else if deep < DEEPEST {
        for entry in entries(at).into_iter().filter(|entry| !entry.is_symlink()) {
            let before = if deep == 0 { String::new() } else { format!("{before}{stem}:") };
            markdown(&entry, &before, deep + 1, found);
        }
    }
}

/// The files of a kind: those in its own folder and those that the manifest names.
fn files(folder: &Path, manifest: &Manifest, kind: &str) -> Vec<Named> {
    let mut found = Vec::new();
    for path in std::iter::once(kind).chain(paths(&manifest.whole[kind])).filter_map(|path| within(folder, path)) {
        markdown(&path, "", 0, &mut found);
    }
    found.sort();
    found.dedup();
    found
}

fn names(files: Vec<Named>) -> Vec<String> {
    files.into_iter().map(|(name, _)| name).collect()
}

/// The folders with a `SKILL.md`: in `skills/`, and where the manifest says.
fn skills(folder: &Path, manifest: &Manifest) -> Vec<String> {
    let mut found: Vec<PathBuf> = Vec::new();
    for at in std::iter::once("skills").chain(paths(&manifest.whole["skills"])).filter_map(|path| within(folder, path)) {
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

/// How many commands have a text that is filled in when they are called: Codex leaves those out.
/// FOUND with codex 0.180.0 (2026-12-25): `$ARGUMENTS` and a shell line in `` !`…` `` are.
pub(super) fn filled_in(folder: &Path, manifest: &Manifest) -> usize {
    let is_filled_in = |text: String| (1..=9).any(|n| text.contains(&format!("${n}"))) || text.contains("$ARGUMENTS") || text.contains("!`");
    let texts = files(folder, manifest, "commands").into_iter().filter_map(|(_, file)| std::fs::read_to_string(file).ok());
    texts.filter(|text| is_filled_in(text.clone())).count()
}

/// The settings of a kind: those in its files, those in the files that the manifest names, and
/// those in the manifest itself.
fn declared(folder: &Path, files: &[&str], value: &Value, unread: &mut Vec<String>) -> Vec<Value> {
    let mut seen = Vec::new();
    let mut found = Vec::new();
    for (path, optional) in files.iter().map(|file| (*file, true)).chain(paths(value).map(|path| (path, false))) {
        let missing = optional && folder.join(path).symlink_metadata().is_err();
        let Some(at) = within(folder, path) else {
            unread.extend((!missing).then(|| path.to_string()));
            continue;
        };
        if seen.contains(&at) {
            continue;
        }
        match settings(&at, false) {
            Ok(text) => found.extend(text),
            Err(_) => unread.push(path.to_string()),
        }
        seen.push(at);
    }
    let inline = std::iter::once(value).chain(value.as_array().into_iter().flatten());
    found.extend(inline.filter(|value| value.is_object()).cloned());
    found
}

/// The command of a server or a hook, or the address it connects to.
fn runs(entry: &Value) -> Option<String> {
    let args = entry["args"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let words: Vec<&str> = ["url", "serverUrl", "httpUrl", "command"].iter().find_map(|key| entry[*key].as_str()).into_iter().chain(args).collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// The servers of a file, where the outer `mcpServers` can be missing.
fn servers_in(file: &Value) -> Vec<Command> {
    let servers = if file["mcpServers"].is_object() { &file["mcpServers"] } else { file };
    servers.as_object().into_iter().flatten().filter_map(|(name, entry)| Some(Command { name: name.clone(), runs: runs(entry)? })).collect()
}

/// The hooks of a file: `{"hooks": {"Stop": [{"hooks": [{"command": …}]}]}}`, where the outer
/// `hooks` and the inner list can be missing.
fn hooks_in(file: &Value) -> Vec<Hook> {
    let events = if file["hooks"].is_object() { &file["hooks"] } else { file };
    let mut found = Vec::new();
    for (event, groups) in events.as_object().into_iter().flatten() {
        for (group, entry) in groups.as_array().into_iter().flatten().enumerate() {
            let handlers = entry["hooks"].as_array().map_or_else(|| vec![entry], |hooks| hooks.iter().collect());
            for (place, hook) in handlers.into_iter().enumerate() {
                let asks = hook["prompt"].is_string();
                let Some(runs) = hook["prompt"].as_str().map(|prompt| format!("asks a model: {prompt}")).or_else(|| runs(hook)) else { continue };
                found.push(Hook { command: Command { name: event.clone(), runs }, asks, at: (group, place) });
            }
        }
    }
    found
}

/// What the plugin in `folder` holds.
pub(super) fn of(folder: &Path, manifest: &Manifest) -> Parts {
    let mut unread: Vec<String> = manifest.unread.iter().cloned().collect();
    let mut servers: Vec<Command> = Vec::new();
    for file in declared(folder, &[".mcp.json", "mcp_config.json", "mcp.json"], &manifest.whole["mcpServers"], &mut unread) {
        for server in servers_in(&file) {
            if servers.iter().all(|known| known.name != server.name) {
                servers.push(server);
            }
        }
    }
    let hooks = declared(folder, &["hooks/hooks.json", "hooks.json"], &manifest.whole["hooks"], &mut unread).iter().flat_map(hooks_in).collect();
    let has = |file: &str, key: &str| folder.join(file).exists() || !manifest.whole[key].is_null();
    Parts {
        skills: skills(folder, manifest),
        commands: names(files(folder, manifest, "commands")),
        agents: names(files(folder, manifest, "agents")),
        recipes: Vec::new(),
        servers,
        hooks,
        others: OTHERS.into_iter().filter(|(file, key, _)| has(file, key)).map(|(_, _, other)| other).collect(),
        unread,
    }
}

/// What a pack of Kael's own holds, and what it is for.
pub(super) fn of_pack(folder: &Path) -> (Parts, String) {
    use kael_approval::application::extension_market::{MANIFEST, OLD_MANIFEST};
    let manifest = [MANIFEST, OLD_MANIFEST].iter().find_map(|file| settings(&within(folder, file)?, false).ok().flatten()).unwrap_or_default();
    let nothing = Manifest::default();
    let others = ["themes", "mods"].into_iter().filter(|kind| folder.join(kind).is_dir());
    let parts = Parts {
        skills: skills(folder, &nothing),
        commands: names(files(folder, &nothing, "commands")),
        recipes: names(files(folder, &nothing, "recipes")),
        others: others.map(|kind| Other { kind, by: &Provider::ALL }).collect(),
        ..Parts::default()
    };
    (parts, Manifest::from(manifest).description)
}
