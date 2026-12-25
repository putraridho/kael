//! What a plugin holds, read from its folder. The four providers share one layout: a manifest,
//! `skills/`, `commands/`, `agents/`, a file of servers and one of hooks.

use std::path::{Component, Path, PathBuf};

use kael_approval::domain::extension_frontmatter::hooks_in_header;
use kael_approval::domain::plugin_text::shell_lines;
use kael_shared::domain::sha256;
use serde_json::{json, Value};

use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::{settings, settings_text, sorted};

/// Where a manifest can be. Each provider reads its own first, which can be `plugin.json` for
/// Antigravity.
/// FOUND with codex 0.180.0 (2026-12-25) for `.codex-plugin`.
const MANIFESTS: [(&str, Option<Provider>); 4] = [
    (".claude-plugin/plugin.json", Some(Provider::Claude)),
    (".codex-plugin/plugin.json", Some(Provider::Codex)),
    (".antigravity-plugin/plugin.json", Some(Provider::Antigravity)),
    ("plugin.json", None),
];
/// The most files and folders of one kind that are looked at, and how deep.
const MOST: usize = 1000;
/// The most files of settings that are read, and the most servers or hooks that are listed.
const MOST_FILES: usize = 20;
const MOST_LISTED: usize = 200;
const DEEPEST: usize = 4;
const LANGUAGE_SERVERS: &str = "language servers";
const MONITORS: &str = "monitors";
/// JavaScript that Claude Code runs in its own process.
const MODULES: &str = "code in Claude";
/// Commands that the AI can call by their name while the plugin is on.
const SHELL: &str = "programs for the shell";
/// Settings of Claude Code's that a plugin brings, like a command for its status line.
const SETTINGS: &str = "settings";

/// Lines of a skill or command that Claude Code runs by itself before the AI reads the text, and
/// the hooks in its header.
const SHELL_LINES: &str = "shell lines";
const HEADER_HOOKS: &str = "skill hooks";

/// What else the manifest says, in keys that Kael doesn't know. One of them could start something
/// one day, so they are shown, and a yes covers them.
const ELSE: &str = "also says";
/// Where a manifest names other plugins. Claude Code has the second one too, which its pages don't
/// name.
const NEEDS: [&str; 2] = ["dependencies", "optionalDependencies"];
/// The keys of a manifest, or of a marketplace's entry, that Kael reads or that start nothing.
/// <https://code.claude.com/docs/en/plugins/manifest-reference.md>
const KNOWN: [&str; 46] = [
    "$schema", "name", "displayName", "version", "description", "author", "homepage", "repository", "license", "keywords", "metadata", "icon", "documentationUrl", "supportUrl",
    "privacyPolicyUrl", "termsOfServiceUrl", "defaultEnabled", "disabled", "engines", "network", "userConfig", "types", "skills", "commands", "agents", "hooks", "mcpServers",
    "lspServers", "outputStyles", "workflows", "experimental", "themes", "monitors", "settings", "apps", "rules", "interface", "source", "category", "tags", "strict", "relevance",
    "policy", "id", "logo", "title",
];

/// A server or a hook as the plugin's files have it, so that all it runs can be shown: no key of
/// the person's is there.
#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    pub name: String,
    pub entry: Value,
}

/// Something else that a plugin starts by itself, or runs inside its AI: a language server, a
/// monitor, a module of Claude Code's.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    /// As in [`Other::kind`].
    pub kind: &'static str,
    pub name: String,
    pub entry: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hook {
    /// The event it runs at, and the tools it is for.
    pub event: String,
    pub matcher: String,
    pub entry: Value,
    /// The file it is in, as Codex names it, its group among those of the event, and its place in
    /// the group.
    pub at: (String, usize, usize),
    /// Codex can read the file it is in.
    pub is_plain: bool,
}

impl Hook {
    /// It runs a command, and doesn't ask a model or call a server's tool.
    pub fn is_a_command(&self) -> bool {
        self.entry["type"].as_str().map_or(self.entry["command"].is_string(), |kind| kind == "command")
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parts {
    pub skills: Vec<String>,
    pub commands: Vec<String>,
    pub agents: Vec<String>,
    /// Only a pack of Kael's own has these.
    pub recipes: Vec<String>,
    pub servers: Vec<Server>,
    pub hooks: Vec<Hook>,
    pub programs: Vec<Program>,
    pub others: Vec<Other>,
    /// Where the skills and the commands are, and what comes before their names when one calls them.
    pub texts: Vec<TextFile>,
    pub prefix: String,
    /// The files of servers and hooks that cannot be read, so there may be more of them.
    pub unread: Vec<String>,
}

impl Parts {
    /// A mark of all that the plugin runs by itself: another one once a command, an address or
    /// anything else of an entry changes. What a script does that a command starts is not in it,
    /// as with an MCP server of a project.
    pub(super) fn mark(&self) -> String {
        let servers: Vec<Value> = self.servers.iter().map(|server| json!([server.name, server.entry])).collect();
        let hooks: Vec<Value> = self.hooks.iter().map(|hook| json!([hook.event, hook.matcher, hook.entry])).collect();
        let programs: Vec<Value> = self.programs.iter().map(|program| json!([program.kind, program.name, program.entry])).collect();
        sha256::hex(sorted(&json!({ "servers": servers, "hooks": hooks, "programs": programs })).as_bytes())
    }
}

/// A kind of part that not every provider knows: `language servers`, and those that take it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Other {
    pub kind: &'static str,
    pub by: &'static [Provider],
}

/// The file or folder of a kind, and the word for it in a manifest.
const OTHERS: [(&str, &str, Other); 7] = [
    (".lsp.json", "lspServers", Other { kind: LANGUAGE_SERVERS, by: &[Provider::Claude, Provider::Grok] }),
    ("monitors", "monitors", Other { kind: MONITORS, by: &[Provider::Claude] }),
    ("themes", "themes", Other { kind: "themes", by: &[Provider::Claude] }),
    ("workflows", "workflows", Other { kind: "workflows", by: &[Provider::Claude] }),
    ("bin", "bin", Other { kind: SHELL, by: &[Provider::Claude, Provider::Antigravity] }),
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
    pub fn of(folder: &Path, provider: Provider) -> Self {
        let mut unread = None;
        let mut read = |file: &str| {
            let is_there = folder.join(file).symlink_metadata().is_ok();
            let text = within(folder, file).ok_or(()).and_then(|at| settings(&at, false).map_err(drop));
            text.unwrap_or_else(|()| {
                unread = unread.take().or(is_there.then(|| file.to_string()));
                None
            })
        };
        let (own, others): (Vec<_>, Vec<_>) = MANIFESTS.iter().partition(|(_, of)| *of == Some(provider) || of.is_none() && provider == Provider::Antigravity);
        let whole = own.iter().chain(&others).find_map(|(file, _)| read(file)).unwrap_or_default();
        Self { unread, ..Self::from(whole) }
    }

    /// The name of the plugin in `folder`: that of the folder where the manifest says none.
    pub fn name_in(&self, folder: &Path) -> String {
        self.name.clone().unwrap_or_else(|| folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default())
    }

    /// That name to the letter; `None` when the manifest can't be read or has something else there.
    pub fn exact_name(&self, folder: &Path) -> Option<String> {
        match &self.whole["name"] {
            _ if self.unread.is_some() => None,
            Value::Null => Some(folder.file_name()?.to_string_lossy().into_owned()),
            name => name.as_str().map(str::to_string),
        }
    }

    /// With `entry`, what the marketplace of Claude Code's plugin in `folder` says of it; `None`
    /// when nobody can tell. It is the whole manifest where the plugin has none, and else adds to
    /// it. Hooks of the entry go before those that the manifest has for the same event: both are
    /// listed.
    /// <https://code.claude.com/docs/en/plugins/marketplace-reference.md>
    pub fn with(self, entry: Option<&Value>, folder: &Path) -> Self {
        const UNKNOWN: &str = "what its marketplace adds to it";
        let Some(entry) = entry else { return Self { unread: self.unread.or(Some(UNKNOWN.into())), ..self } };
        if folder.join(MANIFESTS[0].0).symlink_metadata().is_err() {
            return Self { unread: self.unread, ..Self::from(entry.clone()) };
        }
        let list = |value: Value| match value {
            Value::Null => Vec::new(),
            Value::Array(list) => list,
            one => vec![one],
        };
        let mut whole = if self.whole.is_object() { self.whole } else { json!({}) };
        for key in [&["skills", "commands", "agents", "hooks"][..], &NEEDS].concat().into_iter().filter(|key| !entry[*key].is_null()) {
            whole[key] = [list(whole[key].take()), list(entry[key].clone())].concat().into();
        }
        Self { whole, ..self }
    }

    /// The plugins that it can't work without, as `name@marketplace` or only the name. Claude Code
    /// installs those by itself, also when the marketplace names them.
    /// <https://code.claude.com/docs/en/plugins/dependencies.md>
    pub fn needs(&self) -> Vec<String> {
        let one = |plugin: &Value| match (plugin.as_str(), plugin["name"].as_str(), plugin["marketplace"].as_str()) {
            (Some(id), ..) => id.to_string(),
            (_, Some(name), Some(market)) => format!("{name}@{market}"),
            (_, Some(name), _) => name.into(),
            _ => plugin.to_string(),
        };
        let in_a_map = |plugins: &Value| plugins.as_object().filter(|_| plugins["name"].is_null()).map(|plugins| plugins.keys().cloned().collect::<Vec<_>>());
        let of = |plugins: &Value| match plugins {
            Value::Null => Vec::new(),
            Value::Array(list) => list.iter().flat_map(|one_of| in_a_map(one_of).unwrap_or_else(|| vec![one(one_of)])).collect(),
            other => in_a_map(other).unwrap_or_else(|| vec![one(other)]),
        };
        NEEDS.iter().flat_map(|key| of(&self.whole[*key])).collect()
    }

    /// The settings that it asks the person for.
    pub fn asks_for(&self) -> Vec<String> {
        self.whole["userConfig"].as_object().into_iter().flatten().map(|(name, _)| name.clone()).collect()
    }

    pub fn is_there(&self) -> bool {
        self.whole.is_object() || self.unread.is_some()
    }

    pub(super) fn from(whole: Value) -> Self {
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
    value.as_str().into_iter().chain(value.as_array().into_iter().flatten().filter_map(Value::as_str)).filter(|path| !path.is_empty())
}

fn entries(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().take(MOST).map(|entry| entry.path()).collect();
    found.sort();
    found
}

/// A file of a kind that is one `.md` each, and its name: that of the file, after those of the
/// folders it is in (`docs:check`).
type Named = (String, PathBuf);

fn markdown(at: &Path, before: &str, deep: usize, left: &mut usize, found: &mut Vec<Named>) {
    if *left == 0 {
        return;
    }
    *left -= 1;
    let stem = at.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    if at.is_file() {
        if at.extension().is_some_and(|ext| ext == "md") && !stem.eq_ignore_ascii_case("readme") {
            found.push((format!("{before}{stem}"), at.into()));
        }
    } else if deep < DEEPEST {
        for entry in entries(at).into_iter().filter(|entry| !entry.is_symlink()) {
            let before = if deep == 0 { String::new() } else { format!("{before}{stem}:") };
            markdown(&entry, &before, deep + 1, left, found);
        }
    }
}

/// Where the parts of a kind are: in its own folder, and where the manifest says.
fn places(folder: &Path, manifest: &Manifest, kind: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for path in std::iter::once(kind).chain(paths(&manifest.whole[kind])).take(MOST).filter_map(|path| within(folder, path)) {
        if !found.contains(&path) {
            found.push(path);
        }
    }
    found
}

/// The files of a kind.
fn files(folder: &Path, manifest: &Manifest, kind: &str) -> Vec<Named> {
    let (mut found, mut left) = (Vec::new(), MOST);
    for path in places(folder, manifest, kind) {
        markdown(&path, "", 0, &mut left, &mut found);
    }
    found.sort();
    found.dedup();
    found
}

fn names(files: Vec<Named>) -> Vec<String> {
    files.into_iter().map(|(name, _)| name).collect()
}

/// A skill or command: where its text is.
#[derive(Debug, Clone, PartialEq)]
pub struct TextFile {
    pub is_skill: bool,
    /// Its name by where it lies: that of a skill's folder, or of a command's file.
    pub name: String,
    pub file: PathBuf,
    /// A command that the manifest has itself.
    pub inline: Option<Value>,
}

/// The commands: those that are files, and those that the manifest has by their names, with a
/// file or a text of their own.
fn commands(folder: &Path, manifest: &Manifest) -> Vec<TextFile> {
    let value = &manifest.whole["commands"];
    let maps = std::iter::once(value).chain(value.as_array().into_iter().flatten()).filter_map(Value::as_object);
    let command = |name: String, file: PathBuf, inline| TextFile { is_skill: false, name, file, inline };
    let mut found: Vec<TextFile> = files(folder, manifest, "commands").into_iter().map(|(name, file)| command(name, file, None)).collect();
    for (name, says) in maps.flatten() {
        match says["source"].as_str() {
            Some(source) => found.extend(within(folder, source).map(|file| command(name.clone(), file, None))),
            None => found.push(command(name.clone(), folder.join(format!("{}#{name}", MANIFESTS[0].0)), Some(says.clone()))),
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found.dedup_by(|a, b| a.name == b.name);
    found
}

/// The folders with a `SKILL.md`; the plugin's own when it has one there and none in `skills`.
fn skills(folder: &Path, manifest: &Manifest) -> Vec<TextFile> {
    const FILE: &str = "SKILL.md";
    let mut found: Vec<PathBuf> = Vec::new();
    let has_one = |folder: &PathBuf| folder.join(FILE).is_file();
    for at in places(folder, manifest, "skills") {
        if has_one(&at) {
            found.push(at);
        } else {
            found.extend(entries(&at).into_iter().filter(has_one));
        }
    }
    let own = folder.to_path_buf();
    if found.is_empty() && !folder.join("skills").exists() && manifest.whole["skills"].is_null() && has_one(&own) {
        found.push(own);
    }
    let name = |at: &Path| if at == folder { Some(manifest.name_in(folder)) } else { Some(at.file_name()?.to_string_lossy().into_owned()) };
    let mut skills: Vec<TextFile> = found.iter().filter_map(|at| Some(TextFile { is_skill: true, name: name(at)?, file: at.join(FILE), inline: None })).collect();
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills.dedup_by(|a, b| a.name == b.name);
    skills
}

fn names_of(texts: &[TextFile], is_skill: bool) -> Vec<String> {
    texts.iter().filter(|text| text.is_skill == is_skill).map(|text| text.name.clone()).collect()
}

/// How many commands have a text that is filled in when they are called: Codex leaves those out.
/// FOUND with codex 0.180.0 (2026-12-25): `$ARGUMENTS` and a shell line in `` !`…` `` are.
pub(super) fn filled_in(folder: &Path, manifest: &Manifest) -> usize {
    let is_filled_in = |text: String| (1..=9).any(|n| text.contains(&format!("${n}"))) || text.contains("$ARGUMENTS") || text.contains("!`");
    let texts = files(folder, manifest, "commands").into_iter().filter_map(|(_, file)| std::fs::read_to_string(file).ok());
    texts.filter(|text| is_filled_in(text.clone())).count()
}

/// The settings of a kind, each with the file it is in: those in its files, those in the files
/// that the manifest names, and those in the manifest itself, which Codex calls `<file>#hooks[0]`.
fn declared(folder: &Path, files: &[&str], manifest: &Manifest, key: &str, unread: &mut Vec<String>) -> Vec<(String, Value)> {
    let value = &manifest.whole[key];
    let mut seen = Vec::new();
    let mut found = Vec::new();
    for (path, optional) in files.iter().map(|file| (*file, true)).chain(paths(value).map(|path| (path, false))) {
        let path = path.trim_start_matches("./");
        let missing = optional && folder.join(path).symlink_metadata().is_err();
        let Some(at) = within(folder, path) else {
            unread.extend((!missing).then(|| path.to_string()));
            continue;
        };
        if seen.contains(&at) {
            continue;
        }
        if seen.len() == MOST_FILES {
            const REST: &str = "the rest of its files";
            if !unread.iter().any(|known| known == REST) {
                unread.push(REST.into());
            }
            break;
        }
        match settings(&at, false) {
            Ok(text) => found.extend(text.map(|text| (path.to_string(), text))),
            Err(_) => unread.push(path.to_string()),
        }
        seen.push(at);
    }
    let inline = std::iter::once(value).chain(value.as_array().into_iter().flatten()).filter(|value| value.is_object());
    found.extend(inline.enumerate().map(|(at, value)| (format!("plugin.json#{key}[{at}]"), value.clone())));
    found
}

/// The servers of a file, or those that a manifest has itself. The outer `mcpServers` can be
/// missing, and a server can have that name: whatever could be one is.
fn servers_in(file: &Value) -> Vec<Server> {
    const OUTER: &str = "mcpServers";
    let starts = |entry: &Value| ["command", "url", "serverUrl", "httpUrl"].iter().any(|key| entry[*key].is_string());
    let has_outer = file[OUTER].is_object();
    let within = file[OUTER].as_object().into_iter().flatten().filter(|(_, entry)| entry.is_object());
    let beside = file.as_object().into_iter().flatten().filter(|(name, entry)| if has_outer { starts(entry) } else { entry.is_object() && *name != OUTER });
    within.chain(beside).map(|(name, entry)| Server { name: name.clone(), entry: entry.clone() }).collect()
}

/// The hooks of a file: `{"hooks": {"Stop": [{"hooks": [{"command": …}]}]}}`, where the outer
/// `hooks` and the inner list can be missing.
///
/// Anything else that could hold hooks makes the file one that cannot be read.
fn hooks_in((name, file): &(String, Value), is_plain: bool, unread: &mut Vec<String>) -> Vec<Hook> {
    let events = if file["hooks"].is_null() { file } else { &file["hooks"] };
    let mut found = Vec::new();
    let known = |hook: &Value| hook.is_object();
    let is_a_group = |group: &Value| match &group["hooks"] {
        Value::Null => known(group),
        hooks => group["command"].is_null() && hooks.as_array().is_some_and(|hooks| hooks.iter().all(known)),
    };
    let is_an_event = |groups: &Value| groups.as_array().is_some_and(|groups| groups.iter().all(is_a_group));
    let besides = !file["hooks"].is_null() && file.as_object().is_some_and(|file| file.iter().any(|(key, value)| !["hooks", "modules"].contains(&key.as_str()) && (value.is_array() || value.is_object())));
    if besides || !events.as_object().is_some_and(|events| events.values().all(is_an_event)) {
        unread.push(name.clone());
    }
    for (event, groups) in events.as_object().into_iter().flatten() {
        for (group, entry) in groups.as_array().into_iter().flatten().enumerate() {
            let hooks = entry["hooks"].as_array().map_or_else(|| vec![entry], |hooks| hooks.iter().collect());
            let matcher = entry["matcher"].as_str().unwrap_or_default();
            found.extend(hooks.into_iter().enumerate().filter(|(_, hook)| hook.is_object()).map(|(place, hook)| Hook { event: event.clone(), matcher: matcher.into(), entry: hook.clone(), at: (name.clone(), group, place), is_plain }));
        }
    }
    found
}

/// Whether Codex can read a file of hooks, or those that a manifest has itself.
/// FOUND with codex 0.180.0 (2026-12-25): it takes a `description` and the outer `hooks`, and with
/// any other key none of them. In a manifest's list one such entry, or a path next to an entry,
/// takes away all.
fn are_plain(hooks: &Value) -> bool {
    hooks["hooks"].is_object() && hooks.as_object().is_some_and(|hooks| hooks.keys().all(|key| matches!(key.as_str(), "description" | "hooks")))
}

/// What the plugin starts besides servers and hooks. `hooks` are its files of those, which name
/// the modules too.
fn programs(folder: &Path, manifest: &Manifest, hooks: &[(String, Value)], unread: &mut Vec<String>) -> Vec<Program> {
    let mut found: Vec<Program> = Vec::new();
    for (_, file) in declared(folder, &[".lsp.json"], manifest, "lspServers", unread) {
        found.extend(file.as_object().into_iter().flatten().map(|(name, entry)| Program { kind: LANGUAGE_SERVERS, name: name.clone(), entry: entry.clone() }));
    }
    let newer = Manifest { whole: manifest.whole["experimental"].clone(), ..Manifest::default() };
    let mut monitors = declared(folder, &["monitors/monitors.json"], manifest, "monitors", unread);
    monitors.extend(declared(folder, &[], &newer, "monitors", unread));
    for (_, file) in monitors {
        let each = file.as_array().cloned().unwrap_or_else(|| vec![file]);
        found.extend(each.into_iter().map(|entry| Program { kind: MONITORS, name: entry["name"].as_str().unwrap_or("monitor").into(), entry }));
    }
    for (_, file) in hooks {
        let modules = &file["modules"];
        let each = modules.as_array().cloned().unwrap_or_else(|| vec![modules.clone()]);
        found.extend(each.into_iter().filter(|module| !module.is_null()).map(|entry| Program { kind: MODULES, name: "module".into(), entry }));
    }
    found.extend(entries(&folder.join("bin")).iter().filter_map(|file| file.file_name()).map(|name| {
        let name = name.to_string_lossy();
        Program { kind: SHELL, entry: json!({ "file": format!("bin/{name}") }), name: name.into_owned() }
    }));
    for (_, file) in declared(folder, &["settings.json"], manifest, SETTINGS, unread) {
        found.extend(file.as_object().into_iter().flatten().map(|(key, value)| Program { kind: SETTINGS, name: key.clone(), entry: value.clone() }));
    }
    let besides = |whole: &Value, known: &[&str]| whole.as_object().into_iter().flatten().filter(|(key, value)| !known.contains(&key.as_str()) && !value.is_null()).map(|(key, value)| (key.clone(), value.clone())).collect::<Vec<_>>();
    let unknown = [besides(&manifest.whole, &KNOWN), besides(&manifest.whole["experimental"], &["themes", "monitors", "evals"])].concat();
    found.extend(unknown.into_iter().map(|(key, value)| Program { kind: ELSE, name: key, entry: value }));
    if found.len() > MOST_LISTED {
        found.truncate(MOST_LISTED);
        unread.push("more than the first programs".into());
    }
    found
}

/// The texts that could be a skill or a command, however its AI finds those: each markdown file
/// where commands are, and each `SKILL.md`. A link there that leads out of the plugin, or nowhere,
/// is one that an AI may read all the same once the plugin is installed.
fn could_be_texts(folder: &Path, manifest: &Manifest, unread: &mut Vec<String>) -> Vec<PathBuf> {
    let Ok(root) = folder.canonicalize() else { return Vec::new() };
    let mut left: Vec<(PathBuf, bool)> = ["commands", "skills"].iter().flat_map(|kind| places(folder, manifest, kind).into_iter().map(|at| (at, *kind == "commands"))).collect();
    left.push((root.join("SKILL.md"), false));
    let (mut seen, mut found) = (std::collections::BTreeSet::new(), Vec::new());
    while let Some((at, is_of_commands)) = left.pop() {
        let shown = || at.strip_prefix(&root).unwrap_or(&at).display().to_string();
        let real = at.canonicalize().ok().filter(|real| real.starts_with(&root));
        let Some(real) = real else {
            unread.extend(at.is_symlink().then(shown));
            continue;
        };
        if !seen.insert((real.clone(), is_of_commands)) {
            continue;
        }
        if seen.len() > MOST {
            unread.push("more than the first files of its skills and commands".into());
            break;
        }
        if real.is_dir() {
            left.extend(std::fs::read_dir(&at).into_iter().flatten().flatten().map(|entry| (entry.path(), is_of_commands)).filter(|(at, _)| at.is_symlink() || at.is_dir() || could_be_text(at, is_of_commands)));
        } else if could_be_text(&at, is_of_commands) {
            found.push(at);
        }
    }
    found.sort();
    found.dedup();
    found
}

fn could_be_text(at: &Path, is_of_commands: bool) -> bool {
    let name = at.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    name == "skill.md" || is_of_commands && name.ends_with(".md")
}

/// What the texts of the plugin have run once they are called.
fn in_texts(folder: &Path, manifest: &Manifest, texts: &[TextFile], unread: &mut Vec<String>) -> Vec<Program> {
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let real = |file: &Path| file.canonicalize().ok();
    let known: Vec<(Option<PathBuf>, &TextFile)> = texts.iter().filter(|text| text.inline.is_none()).map(|text| (real(&text.file), text)).collect();
    let root = folder.canonicalize().unwrap_or_else(|_| folder.into());
    for file in could_be_texts(folder, manifest, unread) {
        let name = known.iter().find(|(known, _)| *known == real(&file)).map(|(_, text)| text.name.clone());
        files.push((name.unwrap_or_else(|| file.strip_prefix(&root).unwrap_or(&file).display().to_string()), file));
    }
    files.extend(known.iter().filter(|(file, _)| file.as_ref().is_some_and(|file| file.starts_with(&root) && !files.iter().any(|(_, known)| real(known).as_ref() == Some(file)))).map(|(_, text)| (text.name.clone(), text.file.clone())).collect::<Vec<_>>());
    let mut wholes: Vec<(String, String)> = texts.iter().filter_map(|text| Some((text.name.clone(), text.inline.as_ref()?["content"].as_str()?.to_string()))).collect();
    for (name, file) in files {
        match settings_text(&file, true) {
            Ok(whole) => wholes.push((name, whole.unwrap_or_default())),
            Err(_) => unread.push(file.strip_prefix(&root).unwrap_or(&file).display().to_string()),
        }
    }
    let mut found = Vec::new();
    for (name, whole) in wholes {
        let lines = shell_lines(&whole).into_iter().map(|line| Program { kind: SHELL_LINES, name: name.clone(), entry: json!({ "command": line }) });
        found.extend(lines.chain(hooks_in_header(&whole).map(|hooks| Program { kind: HEADER_HOOKS, name: name.clone(), entry: json!({ "command": hooks }) })));
    }
    found.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
    if found.len() > MOST_LISTED {
        found.truncate(MOST_LISTED);
        unread.push("more than the first shell lines".into());
    }
    found
}

/// What the plugin in `folder` holds.
/// FOUND with codex 0.180.0 (2026-12-25): where a manifest names or holds hooks, Codex doesn't
/// look for the others; an empty text or list names none. Like Claude Code, it reads no servers or
/// hooks from files that only Antigravity has.
/// <https://code.claude.com/docs/en/plugins/manifest-reference.md>
pub(super) fn of(folder: &Path, manifest: &Manifest, provider: Provider) -> Parts {
    let mut unread: Vec<String> = manifest.unread.iter().cloned().collect();
    let mut servers: Vec<Server> = Vec::new();
    let mut known = std::collections::BTreeSet::new();
    let only_these = matches!(provider, Provider::Claude | Provider::Codex);
    let servers_are_in = if only_these { &[".mcp.json"][..] } else { &[".mcp.json", "mcp_config.json", "mcp.json"][..] };
    for (_, file) in declared(folder, servers_are_in, manifest, "mcpServers", &mut unread) {
        for server in servers_in(&file) {
            if known.insert((server.name.clone(), server.entry.to_string())) {
                servers.push(server);
            }
        }
    }
    let named = |value: &Value| value.is_object() || value.as_str().is_some_and(|path| !path.is_empty());
    let hooks = &manifest.whole["hooks"];
    let names_some = named(hooks) || hooks.as_array().is_some_and(|hooks| hooks.iter().any(named));
    let found = match provider {
        Provider::Codex if names_some => &[][..],
        _ if only_these => &["hooks/hooks.json"][..],
        _ => &["hooks/hooks.json", "hooks.json"][..],
    };
    let texts = declared(folder, found, manifest, "hooks", &mut unread);
    let texts_of_it = [skills(folder, manifest), commands(folder, manifest)].concat();
    let programs = [programs(folder, manifest, &texts, &mut unread), in_texts(folder, manifest, &texts_of_it, &mut unread)].concat();
    let manifests_are = match hooks {
        Value::Object(_) => are_plain(hooks),
        Value::Array(list) => list.iter().all(Value::is_string) || list.iter().all(are_plain),
        _ => true,
    };
    let mut hooks: Vec<Hook> = texts.iter().flat_map(|file| hooks_in(file, manifests_are && are_plain(&file.1), &mut unread)).collect();
    if servers.len() > MOST_LISTED || hooks.len() > MOST_LISTED {
        unread.push("more than the first ones".into());
    }
    servers.truncate(MOST_LISTED);
    hooks.truncate(MOST_LISTED);
    let has = |file: &str, key: &str| folder.join(file).exists() || !manifest.whole[key].is_null();
    Parts {
        skills: names_of(&texts_of_it, true),
        commands: names_of(&texts_of_it, false),
        texts: texts_of_it,
        prefix: manifest.name_in(folder),
        agents: names(files(folder, manifest, "agents")),
        recipes: Vec::new(),
        servers,
        hooks,
        programs,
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
        skills: names_of(&skills(folder, &nothing), true),
        commands: names(files(folder, &nothing, "commands")),
        recipes: names(files(folder, &nothing, "recipes")),
        others: others.map(|kind| Other { kind, by: &Provider::ALL }).collect(),
        ..Parts::default()
    };
    (parts, Manifest::from(manifest).description)
}
