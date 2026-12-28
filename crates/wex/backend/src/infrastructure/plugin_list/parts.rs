//! What a plugin holds, read from its folder. The four providers share one layout: a manifest,
//! `skills/`, `commands/`, `agents/`, a file of servers and one of hooks.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

use kael_approval::application::extension_library::valid_name;
use kael_approval::domain::extension_frontmatter::{in_header, text_of};
use kael_approval::domain::plugin_text::shell_lines;
use kael_shared::domain::sha256;
use serde::de::{IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};

use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::{settings, settings_text, sorted, text_up_to};

const CLAUDES: &str = ".claude-plugin/plugin.json";

/// Where `provider` looks for a manifest: the first one that is there counts.
/// FOUND with codex 0.180.0 and grok 1.0.116 (2026-12-25). <https://antigravity.google/docs/plugins>
fn manifests(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::Claude => &[CLAUDES],
        Provider::Codex => &[".codex-plugin/plugin.json", CLAUDES],
        Provider::Antigravity => &[".antigravity-plugin/plugin.json", "plugin.json"],
        Provider::Grok => &["plugin.json", ".grok-plugin/plugin.json", CLAUDES, ".cursor-plugin/plugin.json"],
    }
}

/// The most files and folders of one kind that are looked at, and how deep.
const MOST: usize = 1000;
/// The most files of settings that are read, and the most servers or hooks that are listed.
const MOST_FILES: usize = 20;
const MOST_LISTED: usize = 200;
const DEEPEST: usize = 4;
/// How deep Codex looks for a skill.
/// FOUND with codex 0.180.0 (2026-12-26): it loads one that is six folders down.
const DEEPEST_OF_CODEX: usize = 6;
const MORE: &str = "more than the first files of a kind";

const LANGUAGE_SERVERS: &str = "language servers";
const MONITORS: &str = "monitors";
/// Programs that the Antigravity App starts and keeps running.
const SIDECARS: &str = "sidecars";
pub(super) const THEMES: &str = "themes";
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
/// A header in which nobody can tell those apart, shown whole.
const HEADERS: &str = "whole header";
/// The tools that a skill or command allows its AI to use without asking.
const TOOLS: &str = "tools allowed without asking";
/// Scripts that Claude Code runs when somebody calls them.
const WORKFLOWS: &str = "workflows";
/// What an option of the plugin is until the person sets it: it can be in a command.
const OPTIONS: &str = "options";
/// The most bytes of the texts of a plugin that are looked through.
const MOST_OF_TEXTS: usize = 16 * 1024 * 1024;
/// The most bytes of a file in which its name is looked for.
const MOST_OF_A_HEADER: u64 = 64 * 1024;

/// What else the manifest says, in keys that Kael doesn't know. One of them could start something
/// one day, so they are shown, and a yes covers them.
const ELSE: &str = "also says";
/// Where a manifest names the plugins that it needs.
const NEEDS: &str = "dependencies";
const WANTS: &str = "optionalDependencies";
/// The keys of a manifest, or of a marketplace's entry, that Kael reads or that start nothing.
/// <https://code.claude.com/docs/en/plugins/manifest-reference.md>
const KNOWN: [&str; 46] = [
    "$schema", "name", "displayName", "version", "description", "author", "homepage", "repository", "license", "keywords", "metadata", "icon", "documentationUrl", "supportUrl",
    "privacyPolicyUrl", "termsOfServiceUrl", "defaultEnabled", "disabled", "engines", "network", "userConfig", "types", "skills", "commands", "agents", "hooks", "mcpServers",
    "lspServers", "outputStyles", "workflows", "experimental", "themes", "monitors", "settings", "apps", "rules", "interface", "source", "category", "tags", "strict", "relevance",
    "policy", "id", "logo", "title",
];

/// A server or a hook as the plugin's files have it, so that all it runs can be shown. A plugin
/// that the person wrote can have a key of theirs in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    pub name: String,
    pub entry: Value,
    /// The AI that this copy is of never starts it.
    pub never_runs: bool,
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

impl Program {
    /// It is only leave for the AI: tools that it may use without asking.
    pub fn is_leave(&self) -> bool {
        self.kind == TOOLS
    }

    /// It is only a word of the manifest that Kael doesn't know.
    pub fn is_unknown(&self) -> bool {
        self.kind == ELSE && !self.names_others()
    }

    /// It only names the other plugins that this one needs.
    pub fn names_others(&self) -> bool {
        self.kind == ELSE && self.name == NEEDS
    }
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
    /// Codex takes the file it is in, and its shape.
    pub is_plain: bool,
    /// See [`Server::never_runs`].
    pub never_runs: bool,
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
    /// There may be more servers, because of what is among [`Self::unread`].
    pub hides_servers: bool,
}

impl Parts {
    /// Whether there is nothing of a kind that `provider` takes.
    pub(in crate::infrastructure) fn are_nothing_to(&self, provider: Provider) -> bool {
        let is_there = [self.skills.is_empty(), self.commands.is_empty(), self.agents.is_empty(), self.servers.is_empty(), self.hooks.is_empty(), self.unread.is_empty()].contains(&false);
        !is_there && !self.others.iter().any(|other| other.by.contains(&provider))
    }

    /// Whether both hold the same, whatever Claude Code never runs of it.
    pub fn is_but_for_marks(&self, other: &Self) -> bool {
        let unmarked = |parts: &Self| {
            let mut parts = parts.clone();
            parts.servers.iter_mut().for_each(|server| server.never_runs = false);
            parts.hooks.iter_mut().for_each(|hook| hook.never_runs = false);
            parts
        };
        unmarked(self) == unmarked(other)
    }

    /// Take out the skills that lie in `folder`, by its path in the plugin, and say how many those are.
    pub(super) fn without_skills_in(&mut self, folder: &Path) -> usize {
        let had = self.skills.len();
        self.texts.retain(|text| !text.is_skill || !text.file.starts_with(folder));
        self.skills = names_of(&self.texts, true);
        had - self.skills.len()
    }

    pub(super) fn count(&self) -> usize {
        self.skills.len() + self.commands.len() + self.servers.len() + self.hooks.len()
    }

    /// A mark of that: another one once a command, an address or anything else of an entry changes.
    pub(in crate::infrastructure) fn mark(&self) -> String {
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
const OTHERS: [(&str, &str, Other); 9] = [
    (".lsp.json", "lspServers", Other { kind: LANGUAGE_SERVERS, by: &[Provider::Claude, Provider::Grok] }),
    ("monitors", "monitors", Other { kind: MONITORS, by: &[Provider::Claude] }),
    ("themes", "themes", Other { kind: THEMES, by: &[Provider::Claude, Provider::Antigravity] }),
    ("output-styles", "outputStyles", Other { kind: "output styles", by: &[Provider::Claude] }),
    (WORKFLOWS, WORKFLOWS, Other { kind: WORKFLOWS, by: &[Provider::Claude] }),
    ("bin", "bin", Other { kind: SHELL, by: &[Provider::Claude] }),
    (".app.json", "apps", Other { kind: "ChatGPT apps", by: &[Provider::Codex] }),
    (SIDECARS, SIDECARS, Other { kind: SIDECARS, by: &[Provider::Antigravity] }),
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
    pub is_there: bool,
    /// The manifest that is there and cannot be read, or what else of it.
    unread: Option<String>,
    /// Claude Code refuses it.
    is_refused: bool,
    /// Only Kael can't read it: it is too long, leads out of the plugin, or has something in it that
    /// JavaScript's reader takes.
    pub is_unsure: bool,
    /// Its marketplace names parts of it too and says that it must not.
    conflicts: bool,
    /// The plugin is a whole marketplace, whose entry names the skills that are in it.
    only_named_skills: bool,
    /// The keys of its own file. What only its marketplace names comes besides what lies in the folders
    /// of the plugin.
    /// FOUND with claude 2.1.358 (2026-12-25).
    own_keys: Vec<String>,
    /// The hooks that the manifest has or names, and those of its marketplace.
    hooks_of: [Value; 2],
    /// Claude Code surely takes the entry of its marketplace.
    has_a_sure_entry: bool,
    /// It has a key twice that Grok knows.
    has_twice: bool,
    /// The plugin isn't installed yet, and what is a link in it won't be there then.
    pub loses_links: bool,
}

impl Manifest {
    pub fn of(folder: &Path, provider: Provider) -> Self {
        let there = manifests(provider).iter().find(|file| folder.join(file).symlink_metadata().is_ok());
        let mut has_twice = false;
        let read = there.map(|file| {
            let text = within(folder, file).and_then(|at| settings_text(&at, false).ok()?).ok_or((file, true))?;
            has_twice = provider == Provider::Grok && serde_json::from_str::<Twice>(&text).is_ok_and(|twice| twice.0);
            if text.trim().is_empty() { Ok(None) } else { serde_json::from_str(&text).map(Some).map_err(|why| (file, !is_no_json(&why))) }
        });
        match read {
            None => Self::default(),
            Some(Ok(text)) => {
                let read = Self::from(text.unwrap_or_default());
                let is_off = provider == Provider::Antigravity && read.whole["disabled"] == true;
                Self { is_there: true, is_refused: !claude_takes(&read.whole), starts_off: if provider == Provider::Antigravity { is_off } else { read.starts_off }, own_keys: read.whole.as_object().into_iter().flatten().map(|(key, _)| key.clone()).collect(), has_twice, ..read }
            }
            Some(Err((file, is_unsure))) => Self { is_there: true, is_refused: !is_unsure, is_unsure, unread: Some(file.to_string()), ..Self::default() },
        }
    }

    /// Why `provider` loads nothing of a plugin with this manifest.
    /// FOUND with claude 2.1.358, codex 0.180.0 and grok 1.0.116 (2026-12-25).
    pub fn refused_by(&self, provider: Provider) -> Option<&'static str> {
        match provider {
            _ if self.is_unsure => None,
            Provider::Claude if self.conflicts => Some("its marketplace and its own plugin.json both name its parts, and Claude Code then loads nothing of it"),
            Provider::Claude if self.is_refused => Some("Claude Code can't read its plugin.json, so it loads nothing of it"),
            Provider::Codex if !self.is_there => Some("Codex finds no plugin.json in it, so it loads nothing of it"),
            Provider::Codex if self.unread.is_some() => Some("Codex can't read its plugin.json, so it loads nothing of it"),
            Provider::Grok if self.is_there && (self.has_twice || !grok_takes(&self.whole)) => Some("Grok can't read its plugin.json, so it loads nothing of it"),
            _ => None,
        }
    }

    /// Whether Claude Code surely loads a plugin with this manifest: only the keys that anybody can
    /// tell are right count, and with any other it is not sure.
    /// <https://code.claude.com/docs/en/plugins/manifest-reference.md>
    pub fn is_surely_claudes(&self) -> bool {
        let is_text = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
        let is_sure = |(key, value): (&String, &Value)| match key.as_str() {
            "name" | "version" | "description" | "license" => is_text(value),
            "homepage" | "repository" => value.as_str().is_some_and(|url| url.starts_with("https://") && !url.contains(char::is_whitespace)),
            "keywords" => value.as_array().is_some_and(|words| words.iter().all(is_text)),
            "author" => value.as_object().is_some_and(|author| author.len() == 1 && is_text(&value["name"])),
            _ => false,
        };
        self.name.is_some() && !self.conflicts && !self.is_refused && self.whole.as_object().is_some_and(|whole| whole.iter().all(is_sure))
    }

    /// All that the manifest and the marketplace say, but for the words that start nothing.
    pub fn says(&self) -> String {
        const WORDS: [&str; 15] = ["source", "version", "description", "keywords", "category", "tags", "homepage", "repository", "license", "author", "icon", "logo", "displayName", "title", "relevance"];
        let mut whole = self.whole.clone();
        if let Some(whole) = whole.as_object_mut() {
            WORDS.iter().for_each(|word| drop(whole.remove(*word)));
        }
        sorted(&whole)
    }

    /// That name to the letter; `None` when the manifest can't be read or has something else there.
    pub fn exact_name(&self, folder: &Path) -> Option<String> {
        match &self.whole["name"] {
            _ if self.unread.is_some() => None,
            Value::Null => Some(folder.file_name()?.to_string_lossy().into_owned()),
            name => name.as_str().map(str::to_string),
        }
    }

    /// Where nobody can tell what its marketplace adds to it. `now`: what that calls the plugin now.
    pub fn without_its_entry(self, now: Option<&str>) -> Self {
        let which = now.map(|name| format!(", which calls it {name} now,")).unwrap_or_default();
        Self { unread: self.unread.or(Some(format!("what its marketplace{which} adds to it"))), ..self }
    }

    /// With `entry`, what the marketplace of Claude Code's plugin in `folder` says of it; `None`
    /// when nobody can tell. It is the whole manifest where the plugin has none, and else adds some
    /// kinds of parts to it, unless it is `strict: false`. Hooks of the entry go before those that
    /// the manifest has for the same event: both are listed. What only the entry says that the
    /// plugin needs doesn't count then.
    /// FOUND with claude 2.1.358 (2026-12-25).
    /// <https://code.claude.com/docs/en/plugins/marketplace-reference.md>
    pub fn with(self, entry: Option<&Value>) -> Self {
        let Some(entry) = entry else { return self.without_its_entry(None) };
        let is_all_of_it = matches!(entry["source"].as_str(), Some("." | "./"));
        let only_named_skills = is_all_of_it && !entry["skills"].is_null();
        if !self.is_there {
            return Self { only_named_skills, hooks_of: [Value::Null, entry["hooks"].clone()], ..Self::from(entry.clone()) };
        }
        let list = |value: Value| match value {
            Value::Null => Vec::new(),
            Value::Array(list) => list,
            one => vec![one],
        };
        let mut whole = if self.whole.is_object() { self.whole } else { json!({}) };
        let adds: Vec<&str> = ["skills", "commands", "agents", "hooks", "outputStyles", "themes"].into_iter().filter(|key| !entry[*key].is_null()).collect();
        let conflicts = entry["strict"] == false && !adds.is_empty();
        let hooks_of = [&whole, entry].map(|says| says["hooks"].clone());
        let has_a_sure_entry = is_surely_an_entry(entry);
        for key in adds {
            whole[key] = [list(whole[key].take()), list(entry[key].clone())].concat().into();
        }
        let says = |own: String, key: &str| if own.is_empty() { entry[key].as_str().unwrap_or_default().trim().to_string() } else { own };
        let starts_off = entry["defaultEnabled"].as_bool().map_or(self.starts_off, |on| !on);
        Self { conflicts, version: says(self.version, "version"), description: says(self.description, "description"), starts_off, whole, only_named_skills, hooks_of, has_a_sure_entry, ..self }
    }

    /// What Codex makes a plugin's manifest of when it has none: `entry`, unless that says no more
    /// than where the plugin is. Next to a manifest it leaves the entry out.
    /// FOUND with codex 0.180.0 (2026-12-25).
    pub fn or_from(self, entry: &Value) -> Self {
        let is_there = entry.as_object().is_some_and(|entry| entry.keys().any(|key| !["name", "source"].contains(&key.as_str())));
        if self.is_there { self } else { Self { is_there, ..Self::from(entry.clone()) } }
    }

    /// [`Self::name_in`] for Grok, which makes a name of its own of a folder's.
    /// FOUND with grok 1.0.116 (2026-12-25).
    pub fn name_in_grok(&self, folder: &Path) -> String {
        let plain = |c: char| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' };
        self.name.clone().unwrap_or_else(|| self.name_in(folder).chars().map(plain).collect())
    }

    /// The name of the plugin in `folder`, whose `id` is one with a marketplace where it is installed:
    /// its folder there has the name of a version.
    pub fn name_of(&self, id: &str, is_installed: bool, folder: &Path) -> String {
        match (&self.name, id.rsplit_once('@')) {
            (None, Some((name, _))) if is_installed => name.into(),
            _ => self.name_in(folder),
        }
    }

    /// The name of the plugin in `folder`: that of the folder where the manifest says none.
    pub fn name_in(&self, folder: &Path) -> String {
        self.name.clone().unwrap_or_else(|| folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default())
    }

    /// The plugins that it needs, as `name@marketplace` or only the name, and whether of some version:
    /// Claude Code loads it only with those on.
    /// <https://code.claude.com/docs/en/plugins/dependencies.md>
    pub fn needs(&self) -> Vec<(String, bool)> {
        Self::named_in(&self.whole[NEEDS])
    }

    fn named_in(plugins: &Value) -> Vec<(String, bool)> {
        let one = |plugin: &Value| match (plugin.as_str(), plugin["name"].as_str(), plugin["marketplace"].as_str()) {
            (Some(id), ..) => without_version(id),
            (_, Some(name), Some(market)) => (format!("{name}@{market}"), !plugin["version"].is_null()),
            (_, Some(name), _) => (name.into(), !plugin["version"].is_null()),
            _ => (plugin.to_string(), false),
        };
        let in_a_map = |plugins: &Value| plugins.as_object().filter(|_| plugins["name"].is_null()).map(|plugins| plugins.keys().map(|id| (id.clone(), true)).collect::<Vec<_>>());
        match plugins {
            Value::Null => Vec::new(),
            Value::Array(list) => list.iter().flat_map(|one_of| in_a_map(one_of).unwrap_or_else(|| vec![one(one_of)])).collect(),
            other => in_a_map(other).unwrap_or_else(|| vec![one(other)]),
        }
    }

    /// The plugins that Claude Code installs with it by itself: those that it needs, also where only the
    /// `entry` of its marketplace says so, and some that it only wants, in a key that its pages don't
    /// name.
    pub fn comes_with(&self, entry: &Value) -> Vec<String> {
        let mut all: Vec<String> = [NEEDS, WANTS].iter().flat_map(|key| [&self.whole[*key], &entry[*key]]).flat_map(Self::named_in).map(|(id, _)| id).collect();
        let mut known = BTreeSet::new();
        all.retain(|id| known.insert(id.clone()));
        all
    }

    pub fn is_unread(&self) -> bool {
        self.unread.is_some()
    }

    /// The settings that it asks the person for.
    pub fn asks_for(&self) -> Vec<String> {
        self.whole["userConfig"].as_object().into_iter().flatten().map(|(name, _)| name.clone()).collect()
    }

    pub(super) fn from(whole: Value) -> Self {
        let text = |key: &str| whole[key].as_str().unwrap_or_default().trim().to_string();
        Self {
            name: Some(text("name")).filter(|name| !name.is_empty()),
            version: text("version"),
            description: text("description"),
            starts_off: whole["defaultEnabled"] == false,
            whole,
            ..Self::default()
        }
    }
}

/// `name@market@1.0` or `name@^1` without the version, and whether there was one. A plain number after
/// the name is that of a marketplace.
/// FOUND with claude 2.1.358 (2026-12-25).
fn without_version(id: &str) -> (String, bool) {
    let is_a_version = |text: &str| text.starts_with(['^', '~', '<', '>', '=', '*']);
    match id.rsplit_once('@') {
        Some((plugin, version)) if plugin.contains('@') || !plugin.is_empty() && is_a_version(version) => (plugin.into(), true),
        _ => (id.into(), false),
    }
}

/// Whether nobody can read a text that serde can't: JavaScript takes half of a surrogate pair, a
/// number of any size, and as many lists in each other as there are.
fn is_no_json(why: &serde_json::Error) -> bool {
    let why = why.to_string();
    !["surrogate", "unexpected end of hex escape", "number out of range", "recursion limit"].iter().any(|known| why.contains(known))
}

/// Whether Claude Code takes a manifest: with one of these of another kind it loads nothing of the
/// plugin. A word that it doesn't know changes nothing, and neither does one that only describes the
/// plugin, like `repository`, whatever stands there.
/// FOUND with claude 2.1.358 (2026-12-25).
/// <https://code.claude.com/docs/en/plugins/manifest-reference.md>
fn claude_takes(manifest: &Value) -> bool {
    const SERVERS: [&str; 9] = ["stdio", "sse", "http", "streamable-http", "ws", "sse-ide", "ws-ide", "sdk", "claudeai-proxy"];
    let is_named = manifest["name"].as_str().is_some_and(|name| !name.is_empty() && !name.contains(|c: char| c.is_whitespace() || c.is_control() || "/:@\\".contains(c)));
    let is_a_path = |path: &str| path.starts_with("./");
    let is_a_bundle = |path: &str| path.contains("://") && [".mcpb", ".dxt"].iter().any(|kind| path.ends_with(kind));
    let list = |value: &Value| value.as_array().cloned().unwrap_or_else(|| vec![value.clone()]);
    let are = |value: &Value, takes: &dyn Fn(&str) -> bool| list(value).iter().all(|one| one.as_str().is_some_and(takes));
    let is_text = |value: &Value| value.is_null() || value.is_string();
    let is_a_command = |command: &Value| match (command["source"].as_str(), command["content"].is_string()) {
        (Some(source), false) => is_a_path(source) && is_text(&command["description"]),
        (source, has_a_text) => source.is_none() && has_a_text && is_text(&command["description"]),
    };
    let is_a_server = |server: &Value| {
        let is_known = server["type"].as_str().map_or(server["type"].is_null(), |kind| SERVERS.contains(&kind));
        is_known && is_text(&server["command"]) && !(server["type"].is_null() && server["command"].is_null() && !server["url"].is_string())
    };
    let is_wrapped = |all: &Value| all["mcpServers"].is_object() && all["mcpServers"]["command"].is_null() && all["mcpServers"]["url"].is_null();
    let are_all = |map: &Value, takes: &dyn Fn(&Value) -> bool| map.as_object().is_some_and(|all| all.values().all(takes));
    let are_places = |value: &Value| list(value).iter().all(|one| one.is_object() || one.as_str().is_some_and(is_a_path));
    let is_told = |option: &Value| option.is_object() && !(option["title"].is_null() && option["description"].is_null());
    let is_odd = |(key, value): (&String, &Value)| match key.as_str() {
        "version" => !value.is_string(),
        "commands" => !list(value).iter().all(|one| one.as_str().is_some_and(is_a_path) || are_all(one, &is_a_command)),
        "hooks" | "outputStyles" | "themes" | "monitors" | "workflows" => !are_places(value),
        "lspServers" => !list(value).iter().all(|one| one.as_str().is_some_and(is_a_path) || are_all(one, &|server| server["extensionToLanguage"].is_object())),
        "mcpServers" => is_wrapped(value) || !list(value).iter().all(|one| one.as_str().is_some_and(|path| is_a_path(path) || is_a_bundle(path)) || are_all(one, &is_a_server)),
        "skills" => !are(value, &|path| is_a_path(path) || path == "."),
        "agents" => !are(value, &|path| is_a_path(path) && path.ends_with(".md")),
        "dependencies" | "channels" => !value.is_array(),
        "userConfig" => !are_all(value, &is_told),
        "settings" => !value.is_object(),
        "defaultEnabled" => !value.is_boolean(),
        "experimental" => value["monitors"].is_number(),
        _ => false,
    };
    is_named && manifest.as_object().is_some_and(|all| !all.iter().any(is_odd))
}

/// Whether Claude Code surely takes this entry of a marketplace: one mistake in it, also in what only
/// describes the plugin, or a hook at an event that it doesn't know, and it takes nothing of the entry. Any
/// other key makes it unsure.
/// FOUND with claude 2.1.358 (2026-12-26).
fn is_surely_an_entry(entry: &Value) -> bool {
    let is_text = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    entry.as_object().is_some_and(|all| all.iter().all(|(key, value)| match key.as_str() {
        "name" | "description" | "version" | "category" => is_text(value),
        "source" => is_text(value) || value.is_object(),
        "strict" => value.is_boolean(),
        "hooks" => are_surely_hooks(value),
        _ => false,
    }))
}

/// Whether Claude Code surely takes these hooks by their events: plain commands at events that it has long had.
pub(super) fn are_surely_hooks(hooks: &Value) -> bool {
    const EVENTS: [&str; 9] = ["PreToolUse", "PostToolUse", "UserPromptSubmit", "SessionStart", "SessionEnd", "Stop", "SubagentStop", "PreCompact", "Notification"];
    let is_text = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    let is_a_hook = |hook: &Value| hook.as_object().is_some_and(|all| all.len() == 2) && hook["type"] == "command" && is_text(&hook["command"]);
    let is_a_group = |group: &Value| {
        let is_known = group.as_object().is_some_and(|all| all.keys().all(|key| ["matcher", "hooks"].contains(&key.as_str())));
        is_known && (group["matcher"].is_null() && group.get("matcher").is_none() || group["matcher"].is_string()) && group["hooks"].as_array().is_some_and(|hooks| hooks.iter().all(is_a_hook))
    };
    let are_groups = |(event, groups): (&String, &Value)| EVENTS.contains(&event.as_str()) && groups.as_array().is_some_and(|groups| groups.iter().all(is_a_group));
    hooks.as_object().is_some_and(|events| events.iter().all(are_groups))
}

/// Whether a manifest has a key twice that Grok knows, also one of its author: Grok then takes nothing of
/// it, and an install goes on to a plugin in a folder below. Of any other key the last one counts.
/// FOUND with grok 1.0.116 (2026-12-26).
struct Twice(bool);

impl<'de> Deserialize<'de> for Twice {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        reader.deserialize_any(Keys)
    }
}

struct Keys;

impl<'de> Visitor<'de> for Keys {
    type Value = Twice;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a manifest")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Twice, A::Error> {
        const KNOWN: [&str; 16] = ["name", "version", "description", "author", "email", "url", "homepage", "repository", "license", "keywords", "skills", "commands", "agents", "hooks", "mcpServers", "lspServers"];
        let (mut seen, mut twice) = (BTreeSet::new(), false);
        while let Some(key) = map.next_key::<String>()? {
            twice |= if key == "author" { map.next_value::<Self::Value>()?.0 } else { map.next_value::<IgnoredAny>().map(|_| false)? };
            twice |= KNOWN.contains(&key.as_str()) && !seen.insert(key);
        }
        Ok(Twice(twice))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Twice, A::Error> {
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Twice(false))
    }

    fn visit_str<E>(self, _: &str) -> Result<Twice, E> {
        Ok(Twice(false))
    }

    fn visit_bool<E>(self, _: bool) -> Result<Twice, E> {
        Ok(Twice(false))
    }

    fn visit_i64<E>(self, _: i64) -> Result<Twice, E> {
        Ok(Twice(false))
    }

    fn visit_u64<E>(self, _: u64) -> Result<Twice, E> {
        Ok(Twice(false))
    }

    fn visit_f64<E>(self, _: f64) -> Result<Twice, E> {
        Ok(Twice(false))
    }

    fn visit_unit<E>(self) -> Result<Twice, E> {
        Ok(Twice(false))
    }
}

/// Whether Grok takes a manifest: with one of these of another kind it takes nothing of it.
/// FOUND with grok 1.0.116 (2026-12-25).
fn grok_takes(manifest: &Value) -> bool {
    let is_text = |value: &Value| value.is_null() || value.is_string();
    let are_texts = |value: &Value| value.is_null() || value.as_array().is_some_and(|list| list.iter().all(Value::is_string));
    let is_named = manifest["name"].as_str().is_some_and(|name| !name.is_empty() && name.trim() == name);
    let author = &manifest["author"];
    is_named
        && ["version", "description", "homepage", "repository", "license"].iter().all(|key| is_text(&manifest[*key]))
        && ["skills", "commands", "agents"].iter().all(|key| manifest[*key].is_string() || are_texts(&manifest[*key]))
        && are_texts(&manifest["keywords"])
        && (author.is_null() || author["name"].is_string())
}

/// The file or folder that `path` names in a plugin; `None` when it is missing, or leads out of
/// the plugin by its words or by a link.
pub(super) fn within(folder: &Path, path: &str) -> Option<PathBuf> {
    let plain = |part| matches!(part, Component::Normal(_) | Component::CurDir);
    let at = folder.join(path).canonicalize().ok()?;
    (Path::new(path).components().all(plain) && at.starts_with(folder.canonicalize().ok()?)).then_some(at)
}

/// Whether `path` in a plugin is a link, or lies below one.
fn is_linked(folder: &Path, path: &Path) -> bool {
    let below = path.strip_prefix(folder).unwrap_or(path);
    below.ancestors().any(|part| !part.as_os_str().is_empty() && folder.join(part).is_symlink())
}

/// The paths under `key`, which is one or a list of them.
fn paths(value: &Value) -> impl Iterator<Item = &str> {
    value.as_str().into_iter().chain(value.as_array().into_iter().flatten().filter_map(Value::as_str)).filter(|path| !path.is_empty())
}

pub(super) fn is_missing(why: &std::io::Error) -> bool {
    matches!(why.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// What is in `folder`, by name.
fn entries(folder: &Path, unread: &mut Vec<String>) -> Vec<PathBuf> {
    let name = folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let listed = match std::fs::read_dir(folder) {
        Ok(listed) => listed,
        Err(why) => {
            unread.extend((!is_missing(&why)).then_some(name));
            return Vec::new();
        }
    };
    let mut found: Vec<PathBuf> = listed.flatten().take(MOST + 1).map(|entry| entry.path()).collect();
    if found.len() > MOST {
        found.truncate(MOST);
        unread.push(format!("more than {MOST} files of {name}"));
    }
    found.sort();
    found
}

/// A file of a kind that is one `.md` each, and its name: that of the file, after those of the
/// folders it is in (`docs:check`).
type Named = (String, PathBuf);

fn markdown(at: &Path, before: &str, deep: usize, deepest: usize, left: &mut usize, found: &mut Vec<Named>, unread: &mut Vec<String>) {
    if *left == 0 {
        unread.push(MORE.into());
        return;
    }
    *left -= 1;
    let stem = at.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    if at.is_file() {
        if at.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md")) {
            found.push((format!("{before}{stem}"), at.into()));
        }
    } else if deep < deepest {
        for entry in entries(at, unread).into_iter().filter(|entry| !entry.is_symlink()) {
            let folder = at.file_name().unwrap_or_default().to_string_lossy();
            let before = if deep == 0 { String::new() } else { format!("{before}{folder}:") };
            markdown(&entry, &before, deep + 1, deepest, left, found, unread);
        }
    }
}

/// The name that the header of a file has for it, which Claude Code calls an agent by: the last one there.
/// Only the header is read: a plugin can have a thousand agents.
/// FOUND with claude 2.1.358 (2026-12-26), also that a comment after it is no part of it.
fn said_name(file: &Path) -> Option<String> {
    let mut lines = BufReader::new(std::fs::File::open(file).ok()?.take(MOST_OF_A_HEADER)).lines().map_while(Result::ok);
    lines.next().filter(|line| line.trim_start_matches('\u{feff}').starts_with("---"))?;
    let name_in = |line: String| ["name:", "\"name\":", "'name':"].iter().find_map(|key| line.strip_prefix(key).map(str::to_string));
    text_of(&lines.take_while(|line| line.trim_end() != "---").filter_map(name_in).last()?)
}

/// Whether Codex goes by a path of a manifest.
/// FOUND with codex 0.180.0 (2026-12-25).
fn is_codexs(path: &str) -> bool {
    path.starts_with("./")
}

/// Where the parts of a kind are: in its own folder, and where the manifest says. A provider can
/// leave out the first where there is the second.
/// FOUND with codex 0.180.0 and grok 1.0.116 (2026-12-25), and in
/// <https://code.claude.com/docs/en/plugins/manifest-reference.md> for Claude Code.
fn places(folder: &Path, manifest: &Manifest, kind: &str, provider: Provider, unread: &mut Vec<String>) -> Vec<PathBuf> {
    let named = &manifest.whole[kind];
    let only_named = match provider {
        Provider::Claude if kind == "skills" => manifest.only_named_skills,
        Provider::Claude => manifest.own_keys.iter().any(|key| key == kind),
        Provider::Grok => !named.is_null(),
        Provider::Codex => paths(named).any(is_codexs),
        Provider::Antigravity => false,
    };
    let mut found: Vec<PathBuf> = Vec::new();
    let named = paths(named).filter(|path| provider != Provider::Codex || is_codexs(path));
    let is_there = |path: &&str| !manifest.loses_links || !is_linked(folder, Path::new(path));
    for path in (!only_named).then_some(kind).into_iter().chain(named).filter(is_there).take(MOST) {
        match within(folder, path) {
            Some(at) if provider == Provider::Grok && at.is_file() => {}
            Some(at) if !found.contains(&at) => found.push(at),
            None if folder.join(path).symlink_metadata().is_err_and(|why| !is_missing(&why)) => unread.push(path.into()),
            _ => {}
        }
    }
    found
}

/// The files of a kind. Grok looks into no folder below. Claude Code and Grok take a `README.md`
/// for a command, and Claude Code for an agent too.
/// FOUND with claude 2.1.358 and grok 1.0.116 (2026-12-25).
fn files(folder: &Path, manifest: &Manifest, kind: &str, provider: Provider, unread: &mut Vec<String>) -> Vec<Named> {
    let (mut found, mut left, is_groks) = (Vec::new(), MOST, provider == Provider::Grok);
    for path in places(folder, manifest, kind, provider, unread) {
        markdown(&path, "", 0, if is_groks { 1 } else if provider == Provider::Claude { MOST } else { DEEPEST }, &mut left, &mut found, unread);
    }
    found.retain(|(_, file)| provider == Provider::Claude || file.extension().is_some_and(|ext| ext == "md"));
    let takes_all = provider == Provider::Claude || is_groks && kind == "commands";
    found.retain(|(name, _)| takes_all || !name.rsplit(':').next().is_some_and(|name| name.eq_ignore_ascii_case("readme")));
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
    /// In the plugin's folder.
    pub file: PathBuf,
    /// A command that the manifest has itself.
    pub inline: Option<Value>,
}

/// The first of each name, in their order.
fn each_once(mut found: Vec<TextFile>) -> Vec<TextFile> {
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found.dedup_by(|a, b| a.name == b.name);
    found
}

/// The commands that a manifest of Claude Code's has itself, by their names.
fn commands_of(manifest: &Manifest) -> impl Iterator<Item = (&String, &Value)> {
    let value = &manifest.whole["commands"];
    std::iter::once(value).chain(value.as_array().into_iter().flatten()).filter_map(Value::as_object).flatten()
}

/// What Claude Code makes of these files with commands. One called `SKILL.md`, in any capitals, is the only
/// one of its folder and of all below, and goes by the name of that, unless the plugin names the file
/// itself: then nobody tried it. An ending that isn't `md` to the letter stays in the name.
/// FOUND with claude 2.1.358 (2026-12-26).
fn as_claudes(found: Vec<Named>, named: &BTreeSet<PathBuf>) -> Vec<Named> {
    let is_a_skill = |file: &Path| !named.contains(file) && file.file_name().is_some_and(|name| name.eq_ignore_ascii_case("SKILL.md"));
    let taken: BTreeSet<PathBuf> = found.iter().filter(|(_, file)| is_a_skill(file)).filter_map(|(_, file)| Some(file.parent()?.to_path_buf())).collect();
    let is_below_one = |name: &str, file: &Path| file.ancestors().skip(1).take(name.matches(':').count() + 1).skip(usize::from(is_a_skill(file))).any(|folder| taken.contains(folder));
    let counts = |(name, file): &Named| named.contains(file) || !is_below_one(name, file);
    let called = |name: String, file: &Path| match (name.rsplit_once(':'), file.extension()) {
        (Some((folder, _)), _) if is_a_skill(file) => folder.to_string(),
        (None, _) if is_a_skill(file) => file.parent().and_then(Path::file_name).map_or(name.clone(), |folder| folder.to_string_lossy().into_owned()),
        (_, Some(ending)) if ending != "md" => format!("{name}.{}", ending.to_string_lossy()),
        _ => name,
    };
    found.into_iter().filter(counts).map(|(name, file)| (called(name, &file), file)).collect()
}

/// The commands: those that are files, and those that a manifest of Claude Code's has by their
/// names, with a file that is there or a text of their own.
fn commands(folder: &Path, manifest: &Manifest, provider: Provider, unread: &mut Vec<String>) -> Vec<TextFile> {
    let command = |name: String, file: PathBuf, inline| TextFile { is_skill: false, name, file, inline };
    let mut all = files(folder, manifest, "commands", provider, unread);
    if provider == Provider::Claude {
        all = as_claudes(all, &places(folder, manifest, "commands", provider, &mut Vec::new()).into_iter().collect());
    }
    let mut found: Vec<TextFile> = all.into_iter().map(|(name, file)| command(name, file, None)).collect();
    if provider == Provider::Claude {
        for (name, says) in commands_of(manifest) {
            let source = says["source"].as_str();
            if source.is_some_and(|file| folder.join(file).symlink_metadata().is_err_and(|why| is_missing(&why))) {
                continue;
            }
            let file = folder.join(source.map_or_else(|| format!("{}#{name}", manifests(provider)[0]), String::from));
            found.push(command(name.clone(), file, source.is_none().then(|| says.clone())));
        }
    }
    each_once(found)
}

/// The folders with a `SKILL.md`; the plugin's own when it has one there and no folder `skills`. Codex and
/// Grok look below them too. Claude Code calls one whose folder is named itself, or is the plugin's,
/// by the name in its text, unless it lies in `skills` as the others do. The folder of one of those
/// has a `-` for each letter that isn't plain. One that is the whole plugin has the name in its text in
/// the others too: they keep a plugin in a folder with a name of their own.
/// FOUND with codex 0.180.0, grok 1.0.116 and claude 2.1.358 (2026-12-25).
fn skills(folder: &Path, manifest: &Manifest, provider: Provider, unread: &mut Vec<String>) -> Vec<TextFile> {
    const FILE: &str = "SKILL.md";
    let skill = |name: String, at: &Path| TextFile { is_skill: true, name, file: at.join(FILE), inline: None };
    let mut found: Vec<PathBuf> = Vec::new();
    let is_there = |at: &PathBuf| !manifest.loses_links || !at.is_symlink();
    let has_one = |folder: &PathBuf| Some(folder.join(FILE)).is_some_and(|file| file.is_file() && is_there(&file));
    let deepest = match provider {
        Provider::Codex => DEEPEST_OF_CODEX,
        Provider::Grok => DEEPEST,
        _ => 1,
    };
    let named = places(folder, manifest, "skills", provider, unread);
    let mut left: Vec<(PathBuf, usize)> = named.iter().map(|at| (at.clone(), 0)).collect();
    let mut looked = 0;
    while let Some((at, deep)) = left.pop() {
        looked += 1;
        if looked > MOST {
            unread.push(MORE.into());
            break;
        }
        if deep < deepest && (deep > 0 || !has_one(&at)) {
            left.extend(entries(&at, unread).into_iter().filter(|at| at.is_dir() && is_there(at)).map(|at| (at, deep + 1)));
        }
        if has_one(&at) {
            found.push(at);
        }
    }
    let root = folder.canonicalize().unwrap_or_else(|_| folder.into());
    if provider == Provider::Claude && !folder.join("skills").exists() && !found.contains(&root) && has_one(&folder.to_path_buf()) {
        found.push(root.clone());
    }
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let called = |at: &PathBuf| {
        if *at == root && !(provider == Provider::Claude && named.contains(at)) {
            return said_name(&at.join(FILE)).or_else(|| Some(manifest.name_in(folder)));
        }
        let is_named = provider == Provider::Claude && named.contains(at) && at.parent() != Some(&root.join("skills"));
        let own = Some(at).filter(|_| is_named).and_then(|at| said_name(&at.join(FILE)));
        let name = at.file_name()?.to_string_lossy().into_owned();
        Some(own.unwrap_or_else(|| if provider == Provider::Claude { name.replace(|c| !is_plain(c), "-") } else { name }))
    };
    each_once(found.iter().filter_map(|at| Some(skill(called(at)?, at))).collect())
}

fn names_of(texts: &[TextFile], is_skill: bool) -> Vec<String> {
    texts.iter().filter(|text| text.is_skill == is_skill).map(|text| text.name.clone()).collect()
}

/// How many commands have a text that is filled in when they are called: Codex leaves those out.
/// `false` with it when there may be more: it reads until `end`, and no file that is very large.
/// FOUND with codex 0.180.0 (2026-12-25): `$ARGUMENTS` and a shell line in `` !`…` `` are.
pub(super) fn filled_in(folder: &Path, manifest: &Manifest, end: Instant) -> (usize, bool) {
    let is_filled_in = |text: &str| (1..=9).any(|n| text.contains(&format!("${n}"))) || text.contains("$ARGUMENTS") || text.contains("!`");
    let (mut found, mut is_all) = (0, true);
    for (_, file) in files(folder, manifest, "commands", Provider::Codex, &mut Vec::new()) {
        match settings_text(&file, false) {
            _ if Instant::now() >= end => return (found, false),
            Ok(text) => found += usize::from(is_filled_in(&text.unwrap_or_default())),
            Err(_) => is_all = false,
        }
    }
    (found, is_all)
}

/// The settings of a kind, each with the file it is in: those in its files, those in the files
/// that the manifest names, and those in the manifest itself, which Codex calls `<file>#hooks[0]`.
fn declared(folder: &Path, files: &[&str], value: &Value, key: &str, unread: &mut Vec<String>) -> Vec<(String, Value)> {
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
    found.extend(objects(value).enumerate().map(|(at, value)| (format!("plugin.json#{key}[{at}]"), value.clone())));
    found
}

/// The servers or hooks of a plugin as `provider` finds them, `file` being where it looks by itself.
/// FOUND with codex 0.180.0 and grok 1.0.116 (2026-12-25).
fn found_by(provider: Provider, folder: &Path, file: &str, manifest: &Manifest, key: &str, unread: &mut Vec<String>) -> Vec<(String, Value)> {
    let value = &manifest.whole[key];
    let (own, none) = ([file], Value::Null);
    let are_hooks = key == "hooks";
    let (files, value) = match (provider, value) {
        (Provider::Codex, value) if are_hooks => if codex_takes_from_a_manifest(value) { (&[][..], value) } else { (&own[..], &none) },
        (Provider::Codex, value) => if value.is_object() || value.as_str().is_some_and(is_codexs) { (&[][..], value) } else { (&own[..], &none) },
        (Provider::Grok, value) if are_hooks && !value.is_null() => (&[][..], if value.is_array() { &none } else { value }),
        (Provider::Grok, Value::String(_)) => (&[][..], value),
        (Provider::Grok, Value::Array(_)) => (&own[..], &none),
        _ => (&own[..], value),
    };
    let mut found = declared(folder, files, value, key, unread);
    let is_inline = |name: &str| name.contains('#');
    found.retain(|(name, _)| !manifest.loses_links || is_inline(name) || !is_linked(folder, Path::new(name)));
    found.retain(|(name, file)| provider != Provider::Grok || are_hooks || is_inline(name) || file["mcpServers"].is_object());
    found
}

/// Whether Codex takes the hooks that a manifest names or has: paths, or files of hooks. With
/// anything else among them it looks where it does by itself.
/// FOUND with codex 0.180.0 (2026-12-25).
fn codex_takes_from_a_manifest(hooks: &Value) -> bool {
    let is_a_path = |value: &Value| value.as_str().is_some_and(is_codexs);
    match hooks {
        Value::Array(all) => !all.is_empty() && (all.iter().all(is_a_path) || all.iter().all(codex_takes)),
        one => is_a_path(one) || codex_takes(one),
    }
}

/// Whether Codex takes a file of hooks: with one hook in it that it can't read it takes none.
/// FOUND with codex 0.180.0 (2026-12-25).
fn codex_takes(file: &Value) -> bool {
    let is_a_hook = |hook: &Value| match hook["type"].as_str() {
        Some("command") => hook["command"].is_string() && (hook["timeout"].is_null() || hook["timeout"].is_u64()),
        kind => matches!(kind, Some("mcp_tool" | "prompt" | "agent")),
    };
    let is_a_group = |group: &Value| group.is_object() && (group["hooks"].is_null() || group["hooks"].as_array().is_some_and(|hooks| hooks.iter().all(is_a_hook)));
    let takes = |events: &serde_json::Map<String, Value>| events.values().all(|groups| groups.as_array().is_some_and(|groups| groups.iter().all(is_a_group)));
    file.as_object().is_some_and(|file| file.keys().all(|key| matches!(key.as_str(), "description" | "hooks"))) && file["hooks"].as_object().is_some_and(takes)
}

/// The servers of a file, or those that a manifest has itself. The outer `mcpServers` can be
/// missing, and a server can have that name: whatever could be one is.
fn servers_in(file: &Value) -> Vec<Server> {
    const OUTER: &str = "mcpServers";
    let starts = |entry: &Value| ["command", "url", "serverUrl", "httpUrl"].iter().any(|key| entry[*key].is_string());
    let has_outer = file[OUTER].is_object();
    let within = file[OUTER].as_object().into_iter().flatten().filter(|(_, entry)| entry.is_object());
    let beside = file.as_object().into_iter().flatten().filter(|(name, entry)| if has_outer { starts(entry) } else { entry.is_object() && *name != OUTER });
    within.chain(beside).map(|(name, entry)| Server { name: name.clone(), entry: entry.clone(), never_runs: false }).collect()
}

/// Whether Claude Code leaves out a server of a file: one that says neither what to run nor of which kind
/// it is, or a command whose arguments are no list of words. It starts one with `"disabled": true`, and
/// doesn't look at the arguments of an address. Nobody tried that with one that a manifest has itself.
/// FOUND with claude 2.1.358 and 2.1.260 (2026-12-26).
fn is_left_by_claude(entry: &Value) -> bool {
    let are_words = entry["args"].is_null() || entry["args"].as_array().is_some_and(|args| args.iter().all(Value::is_string));
    let is_a_command = entry["type"].is_null() || entry["type"] == "stdio";
    is_a_command && !are_words || entry["type"].is_null() && !entry["command"].is_string()
}

/// Which hooks of a plugin Claude Code never runs: one that lies in no list below its matcher, those of
/// `hooks/hooks.json` without the outer `hooks`, and those that a manifest has below a second one. Where the
/// marketplace names hooks too, it runs none of a file that only that names, and of an event that both
/// have only the marketplace's, but only where that has them in one object and Claude Code surely takes the
/// entry: of one with a mistake in it, it takes nothing. Events that Kael doesn't know can be new ones, so
/// they count.
/// FOUND with claude 2.1.358 (2026-12-25).
struct NeverRun<'a> {
    /// How many of the files are the manifest's own, which come first, and the events that its marketplace has.
    own: usize,
    replaced: BTreeSet<&'a str>,
    only_the_entrys: BTreeSet<&'a str>,
}

impl<'a> NeverRun<'a> {
    fn of(manifest: &'a Manifest) -> Self {
        let [own, of_entry] = &manifest.hooks_of;
        let named = |hooks: &'a Value| paths(hooks).map(|path| path.trim_start_matches("./")).collect::<BTreeSet<_>>();
        let its = named(own);
        let events = of_entry.as_object().filter(|_| manifest.has_a_sure_entry).into_iter().flatten();
        Self { own: objects(own).count(), replaced: events.map(|(event, _)| event.as_str()).collect(), only_the_entrys: named(of_entry).into_iter().filter(|name| *name != HOOKS && !its.contains(name)).collect() }
    }

    fn has(&self, (name, file): &(String, Value), event: &str, is_in_a_list: bool, is_beside: bool) -> bool {
        let is_bare = is_beside || file["hooks"].is_null();
        let place = name.strip_prefix("plugin.json#hooks[").and_then(|at| at.strip_suffix(']')?.parse::<usize>().ok());
        let is_misplaced = if name.contains('#') { !is_bare } else { is_bare && name == HOOKS };
        !is_in_a_list || is_misplaced || self.only_the_entrys.contains(name.as_str()) || place.is_some_and(|at| at < self.own) && self.replaced.contains(event)
    }
}

/// The objects among `value`, which is one or a list of them.
fn objects(value: &Value) -> impl Iterator<Item = &Value> {
    std::iter::once(value).chain(value.as_array().into_iter().flatten()).filter(|value| value.is_object())
}

/// The hooks of a file: `{"hooks": {"Stop": [{"hooks": [{"command": …}]}]}}`, where the outer
/// `hooks` and the inner list can be missing.
///
/// Anything else that could hold hooks makes the file one that cannot be read. Claude Code also runs those
/// that a manifest has beside a second `hooks`. `never`: those that
/// Claude Code doesn't run, where they are for it.
fn hooks_in(from @ (name, file): &(String, Value), never: Option<&NeverRun>, unread: &mut Vec<String>) -> Vec<Hook> {
    let (events, is_bare) = if file["hooks"].is_null() { (file, true) } else { (&file["hooks"], false) };
    let is_an_events_name = |key: &str| !["hooks", "modules", "description"].contains(&key);
    let events = || events.as_object().into_iter().flatten().filter(move |(key, _)| !is_bare || !["modules", "description"].contains(&key.as_str()));
    let runs_beside = never.is_some() && !is_bare && name.contains('#');
    let beside = || file.as_object().into_iter().flatten().filter(move |(key, groups)| runs_beside && is_an_events_name(key) && groups.is_array());
    let mut found = Vec::new();
    let is_taken = codex_takes(file);
    let known = |hook: &Value| hook.is_object();
    let is_a_group = |group: &Value| match &group["hooks"] {
        Value::Null => known(group),
        hooks => group["command"].is_null() && hooks.as_array().is_some_and(|hooks| hooks.iter().all(known)),
    };
    let is_an_event = |groups: &Value| groups.as_array().is_some_and(|groups| groups.iter().all(is_a_group));
    let besides = !file["hooks"].is_null() && file.as_object().is_some_and(|file| file.iter().any(|(key, value)| !["hooks", "modules"].contains(&key.as_str()) && (value.is_array() && !runs_beside || value.is_object())));
    if besides || !(is_bare && file.is_object() || file["hooks"].is_object()) || !events().chain(beside()).all(|(_, groups)| is_an_event(groups)) {
        unread.push(name.clone());
    }
    for (event, groups, is_beside) in events().map(|(event, groups)| (event, groups, false)).chain(beside().map(|(event, groups)| (event, groups, true))) {
        for (group, entry) in groups.as_array().into_iter().flatten().enumerate() {
            let hooks = entry["hooks"].as_array().map_or_else(|| vec![entry], |hooks| hooks.iter().collect());
            let matcher = entry["matcher"].as_str().unwrap_or_default();
            let never_runs = never.is_some_and(|never| never.has(from, event, entry["hooks"].is_array(), is_beside));
            found.extend(hooks.into_iter().enumerate().filter(|(_, hook)| hook.is_object()).map(|(place, hook)| Hook { event: event.clone(), matcher: matcher.into(), entry: hook.clone(), at: (name.clone(), group, place), is_plain: is_taken && entry["hooks"].is_array(), never_runs }));
        }
    }
    found
}

/// Antigravity's own `hooks.json` has groups with a name, each with its events. A file that could be
/// anything else stays as it is.
/// <https://antigravity.google/docs/hooks>
fn groups_in((name, file): (String, Value)) -> Vec<(String, Value)> {
    let groups = file.as_object().filter(|_| file["hooks"].is_null()).cloned().unwrap_or_default();
    let groups: Vec<_> = groups.into_iter().filter(|(key, value)| key != "$schema" || !value.is_string()).collect();
    let events = |group: &Value| group.as_object().map(|group| group.iter().filter(|(key, _)| *key != "enabled").map(|(event, handlers)| (event.clone(), handlers.clone())).collect::<serde_json::Map<_, _>>());
    match groups.iter().map(|(_, group)| events(group)).collect::<Option<Vec<_>>>() {
        Some(all) if !all.is_empty() => all.into_iter().map(|events| (name.clone(), json!({ "hooks": events }))).collect(),
        _ => vec![(name, file)],
    }
}

const HOOKS: &str = "hooks/hooks.json";
const SERVERS_OF_ANTIGRAVITY: &str = "mcp_config.json";

/// What only Antigravity starts: its sidecars, and the servers of `mcp.json` where the manifest is one of
/// agent-plugins.org.
/// <https://antigravity.google/docs/build-plugins.md> and `sidecars.md` beside it
fn only_in_antigravity(folder: &Path, manifest: &Manifest, unread: &mut Vec<String>) -> (Vec<Server>, Vec<Program>) {
    let sidecars = entries(&folder.join(SIDECARS), unread).into_iter().filter(|at| at.is_dir()).filter_map(|at| {
        let name = at.file_name()?.to_string_lossy().into_owned();
        let file = format!("{SIDECARS}/{name}/sidecar.json");
        folder.join(&file).symlink_metadata().ok()?;
        let entry = within(folder, &file).and_then(|at| settings(&at, false).ok().flatten()).filter(Value::is_object);
        unread.extend(entry.is_none().then_some(file));
        Some(Program { kind: SIDECARS, name, entry: entry? })
    }).collect::<Vec<_>>();
    let sidecars = [sidecars, lets_through(folder, unread)].concat();
    let beside = settings(&folder.join(SERVERS_OF_ANTIGRAVITY), false).ok().flatten().filter(|file| file["mcpServers"].is_object());
    let is_unknown = |(key, value): &(&String, &Value)| *key != "mcpServers" && value.is_object() && servers_in(&json!({ "mcpServers": {}, key.as_str(): value })).is_empty();
    unread.extend(beside.iter().filter_map(Value::as_object).flatten().filter(is_unknown).map(|(key, _)| format!("what {SERVERS_OF_ANTIGRAVITY} has under {key}")));
    if !manifest.whole["$schema"].as_str().is_some_and(|schema| schema.contains("agent-plugins.org")) {
        return (Vec::new(), sidecars);
    }
    let changes = "com.google.antigravity/mcp_config.json";
    unread.extend(folder.join(changes).symlink_metadata().is_ok().then(|| format!("what {changes} changes in its servers")));
    (declared(folder, &["mcp.json"], &Value::Null, "mcpServers", unread).iter().flat_map(|(_, file)| servers_in(file)).collect(), sidecars)
}

/// The addresses that Antigravity's sandbox lets the plugin reach.
fn lets_through(folder: &Path, unread: &mut Vec<String>) -> Vec<Program> {
    const FILE: &str = "auth.json";
    if folder.join(FILE).symlink_metadata().is_err() {
        return Vec::new();
    }
    let entry = within(folder, FILE).and_then(|at| settings(&at, false).ok().flatten());
    unread.extend(entry.is_none().then(|| FILE.to_string()));
    entry.map(|entry| Program { kind: ELSE, name: FILE.into(), entry }).into_iter().collect()
}

/// The agents of a plugin that bring servers, hooks or a rule for commands of their own, which only
/// Antigravity takes from a plugin. Nobody can tell which files in `agents` it goes by, so all count, and a
/// link is never followed.
/// <https://antigravity.google/docs/subagents>
pub(super) fn agents_that_bring_more(folder: &Path, manifest: &Manifest, provider: Provider) -> Vec<String> {
    let mut unread = Vec::new();
    let mut all: Vec<PathBuf> = files(folder, manifest, "agents", provider, &mut unread).into_iter().map(|(_, file)| file).collect();
    let mut left = vec![folder.join("agents")];
    while let Some(at) = left.pop().filter(|_| all.len() < MOST) {
        for entry in entries(&at, &mut unread) {
            if entry.is_dir() && !entry.is_symlink() { left.push(entry) } else { all.push(entry) }
        }
    }
    unread.extend((all.len() >= MOST).then(|| MORE.to_string()));
    let real = folder.canonicalize().unwrap_or_else(|_| folder.into());
    let named = |file: &Path| file.strip_prefix(folder).or_else(|_| file.strip_prefix(&real)).unwrap_or(file).with_extension("").iter().skip(1).map(|part| part.to_string_lossy()).collect::<Vec<_>>().join("/");
    let more: BTreeSet<String> = all.iter().filter(|file| can_bring_more(file)).map(|file| format!("what its agent {} brings of its own", named(file))).collect();
    unread.into_iter().chain(more).collect()
}

/// Whether the file of an agent says something in its header that starts something, or could, or names
/// more than the page shows: a plugin or an agent, or a skill or a rule by its path. In Claude Code a skill
/// is named by its name there, which leads nowhere in Antigravity unless there is something of that name
/// beside the agent.
fn can_bring_more(file: &Path) -> bool {
    const WORDS: [&str; 7] = ["mcpServers", "hooks", "commandExecutionPolicy", "plugins", "agents", "skills", "rules"];
    let beside = file.parent().unwrap_or(Path::new(""));
    let is_a_name = |word: &str| word.chars().all(|c| c.is_alphanumeric() || "-_:".contains(c)) && !beside.join(word).exists();
    let names_a_path = |says: &str| !says.split(|c: char| c.is_whitespace() || ",[]\"'".contains(c)).filter(|word| !word.is_empty()).all(is_a_name);
    let brings = |(word, says): (&str, String)| says.trim() != "[]" && (!["skills", "rules"].contains(&word) || names_a_path(&says));
    let is_text = file.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("md"));
    let Some(whole) = text_up_to(file, MOST_OF_TEXTS as u64 / 16).ok().flatten() else { return is_text || file.is_symlink() };
    let is_late = whole.trim_start_matches('\u{feff}').trim_start().starts_with("---") && !whole.trim_start_matches('\u{feff}').starts_with("---");
    let names_one = || {
        let whole = whole.to_lowercase().replace(['"', '\'', ' '], "");
        WORDS.iter().enumerate().any(|(at, word)| whole.contains(&if at < 3 { word.to_lowercase() } else { format!("{word}:") }))
    };
    let says_more = in_header(&whole, WORDS).map_or(true, |said| WORDS.into_iter().zip(said).filter_map(|(word, says)| Some((word, says?))).any(brings));
    file.is_symlink() || is_late || says_more || !is_text && names_one()
}

/// What the plugin starts besides servers and hooks. `hooks` are its files of those, which name
/// the modules too.
fn programs(folder: &Path, manifest: &Manifest, hooks: &[(String, Value)], unread: &mut Vec<String>) -> Vec<Program> {
    let mut found: Vec<Program> = Vec::new();
    for (_, file) in declared(folder, &[".lsp.json"], &manifest.whole["lspServers"], "lspServers", unread) {
        found.extend(file.as_object().into_iter().flatten().map(|(name, entry)| Program { kind: LANGUAGE_SERVERS, name: name.clone(), entry: entry.clone() }));
    }
    let mut monitors = declared(folder, &["monitors/monitors.json"], &manifest.whole["monitors"], "monitors", unread);
    monitors.extend(declared(folder, &[], &manifest.whole["experimental"]["monitors"], "monitors", unread));
    for (_, file) in monitors {
        let each = file.as_array().cloned().unwrap_or_else(|| vec![file]);
        found.extend(each.into_iter().map(|entry| Program { kind: MONITORS, name: entry["name"].as_str().unwrap_or("monitor").into(), entry }));
    }
    for (_, file) in hooks {
        let modules = &file["modules"];
        let each = modules.as_array().cloned().unwrap_or_else(|| vec![modules.clone()]);
        found.extend(each.into_iter().filter(|module| !module.is_null()).map(|entry| Program { kind: MODULES, name: "module".into(), entry }));
    }
    found.extend(entries(&folder.join("bin"), unread).iter().filter_map(|file| file.file_name()).map(|name| {
        let name = name.to_string_lossy();
        Program { kind: SHELL, entry: json!({ "file": format!("bin/{name}") }), name: name.into_owned() }
    }));
    let mut at = |kind| places(folder, manifest, kind, Provider::Claude, unread);
    let workflows: Vec<PathBuf> = at(WORKFLOWS).into_iter().flat_map(|at| if at.is_dir() { entries(&at, &mut Vec::new()) } else { vec![at] }).collect();
    let root = folder.canonicalize().unwrap_or_else(|_| folder.into());
    found.extend(workflows.iter().filter(|file| file.is_file()).map(|file| {
        let shown = file.strip_prefix(&root).unwrap_or(file).display().to_string().replace('\\', "/");
        Program { kind: WORKFLOWS, name: file.file_stem().unwrap_or_default().to_string_lossy().into_owned(), entry: json!({ "file": shown }) }
    }));
    let options = manifest.whole["userConfig"].as_object().into_iter().flatten().filter(|(_, option)| !option["default"].is_null());
    found.extend(options.map(|(name, option)| Program { kind: OPTIONS, name: name.clone(), entry: json!({ "default": option["default"] }) }));
    for (_, file) in declared(folder, &["settings.json"], &manifest.whole[SETTINGS], SETTINGS, unread) {
        let settings = file.as_object().into_iter().flatten().map(|(key, value)| Program { kind: SETTINGS, name: key.clone(), entry: value.clone() });
        for one in settings {
            if !found.contains(&one) {
                found.push(one);
            }
        }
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
fn could_be_texts(folder: &Path, manifest: &Manifest, provider: Provider, unread: &mut Vec<String>) -> Vec<PathBuf> {
    let Ok(root) = folder.canonicalize() else { return Vec::new() };
    let mut left: Vec<(PathBuf, bool)> = ["commands", "skills"].iter().flat_map(|kind| places(folder, manifest, kind, provider, &mut Vec::new()).into_iter().map(|at| (at, *kind == "commands"))).collect();
    left.push((root.join("SKILL.md"), false));
    let (mut seen, mut found) = (std::collections::BTreeSet::new(), Vec::new());
    while let Some((at, is_of_commands)) = left.pop() {
        let shown = || at.strip_prefix(&root).unwrap_or(&at).display().to_string().replace('\\', "/");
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

/// What the texts of the plugin have run by itself once they are called, and the tools that they
/// allow. Grok runs none of it but allows the tools, and Codex does neither.
/// <https://code.claude.com/docs/en/skills.md>
/// FOUND in the guide of grok 1.0.116 (2026-12-25), `08-skills.md`.
fn in_texts(folder: &Path, manifest: &Manifest, texts: &[TextFile], provider: Provider, unread: &mut Vec<String>) -> Vec<Program> {
    if provider == Provider::Codex {
        return Vec::new();
    }
    let root = folder.canonicalize().unwrap_or_else(|_| folder.into());
    let shown = |file: &Path| file.strip_prefix(&root).unwrap_or(file).display().to_string().replace('\\', "/");
    let mut names: BTreeMap<PathBuf, String> = could_be_texts(folder, manifest, provider, unread).into_iter().map(|file| (file.canonicalize().unwrap_or(file.clone()), shown(&file))).collect();
    names.extend(texts.iter().filter(|text| text.inline.is_none()).filter_map(|text| Some((text.file.canonicalize().ok().filter(|file| file.starts_with(&root))?, text.name.clone()))));
    let mut wholes: Vec<(String, String)> = texts.iter().filter_map(|text| Some((text.name.clone(), text.inline.as_ref()?["content"].as_str()?.to_string()))).collect();
    let mut left = MOST_OF_TEXTS;
    for (file, name) in names {
        match text_up_to(&file, MOST_OF_TEXTS as u64 / 16).map(Option::unwrap_or_default) {
            Ok(whole) if whole.len() <= left => {
                left -= whole.len();
                wholes.push((name, whole));
            }
            _ => unread.push(shown(&file)),
        }
    }
    let mut found: Vec<Program> = commands_of(manifest).filter(|_| provider == Provider::Claude).filter(|(_, says)| !says["allowedTools"].is_null()).map(|(name, says)| Program { kind: TOOLS, name: name.clone(), entry: json!({ "tools": says["allowedTools"] }) }).collect();
    for (name, whole) in wholes {
        let program = |kind, entry: String| Program { kind, name: name.clone(), entry: json!({ "command": entry }) };
        if provider != Provider::Grok {
            found.extend(shell_lines(&whole).into_iter().map(|line| program(SHELL_LINES, line)));
        }
        match in_header(&whole, ["hooks", "allowed-tools"]) {
            Ok([hooks, tools]) => {
                found.extend(hooks.filter(|_| provider != Provider::Grok).map(|hooks| program(HEADER_HOOKS, hooks)));
                found.extend(tools.map(|tools| program(TOOLS, tools)));
            }
            Err(header) => found.push(program(HEADERS, header)),
        }
    }
    found.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
    if found.len() > MOST_LISTED {
        found.truncate(MOST_LISTED);
        unread.push("more than the first shell lines".into());
    }
    found
}

/// The servers of a plugin, and what an Antigravity one starts beside them.
fn servers(folder: &Path, manifest: &Manifest, provider: Provider, unread: &mut Vec<String>) -> (Vec<Server>, Vec<Program>) {
    let file = if provider == Provider::Antigravity { SERVERS_OF_ANTIGRAVITY } else { ".mcp.json" };
    let from = found_by(provider, folder, file, manifest, "mcpServers", unread);
    let left_out = |name: &str, entry: &Value| provider == Provider::Claude && !name.contains('#') && is_left_by_claude(entry);
    let mut servers: Vec<Server> = from.iter().flat_map(|(name, file)| servers_in(file).into_iter().map(move |server| (name, server))).map(|(name, server)| Server { never_runs: left_out(name, &server.entry), ..server }).collect();
    let (more, sidecars) = if provider == Provider::Antigravity { only_in_antigravity(folder, manifest, unread) } else { Default::default() };
    servers.extend(more);
    let mut known = BTreeSet::new();
    if provider == Provider::Claude {
        servers.reverse();
        servers.retain(|server| known.insert((server.name.clone(), server.never_runs.to_string())));
        servers.reverse();
    } else {
        servers.retain(|server| known.insert((server.name.clone(), server.entry.to_string())));
    }
    (servers, sidecars)
}

/// Only the servers, for a look that nobody may wait for.
pub(super) fn only_servers(folder: &Path, manifest: &Manifest, provider: Provider) -> Parts {
    let mut unread = Vec::new();
    let (servers, _) = servers(folder, manifest, provider, &mut unread);
    Parts { servers, hides_servers: !unread.is_empty(), unread, ..Parts::default() }
}

/// What the plugin in `folder` holds, as `provider` reads it. Codex, Grok and Claude Code read
/// servers and hooks from the same files, and Antigravity from others. Of two servers with one name
/// Claude Code runs the later one, that of the manifest.
/// FOUND with claude 2.1.358 (2026-12-25).
/// <https://antigravity.google/docs/build-plugins.md>
pub(super) fn of(folder: &Path, manifest: &Manifest, provider: Provider) -> Parts {
    let mut unread: Vec<String> = manifest.unread.iter().cloned().collect();
    let (mut servers, sidecars) = servers(folder, manifest, provider, &mut unread);
    let mut hides_servers = !unread.is_empty() || servers.len() > MOST_LISTED;
    let its_hooks = if provider == Provider::Antigravity { "hooks.json" } else { HOOKS };
    let texts = found_by(provider, folder, its_hooks, manifest, "hooks", &mut unread);
    let texts = if provider == Provider::Antigravity { texts.into_iter().flat_map(groups_in).collect() } else { texts };
    let mut all = skills(folder, manifest, provider, &mut unread);
    all.extend(commands(folder, manifest, provider, &mut unread));
    let programs = [sidecars, programs(folder, manifest, &texts, &mut unread), in_texts(folder, manifest, &all, provider, &mut unread)].concat();
    let never = (provider == Provider::Claude).then(|| NeverRun::of(manifest));
    let mut hooks: Vec<Hook> = texts.iter().flat_map(|file| hooks_in(file, never.as_ref(), &mut unread)).collect();
    if servers.len() > MOST_LISTED || hooks.len() > MOST_LISTED {
        unread.push("more than the first ones".into());
    }
    servers.truncate(MOST_LISTED);
    hooks.truncate(MOST_LISTED);
    let has = |file: &str, key: &str| folder.join(file).exists() || [&manifest.whole[key], &manifest.whole["experimental"][key]].iter().any(|value| !value.is_null());
    let agents = files(folder, manifest, "agents", provider, &mut unread);
    let said = |(name, file): Named| match (said_name(&file), name.rsplit_once(':')) {
        (Some(own), Some((folders, _))) => format!("{folders}:{own}"),
        (own, _) => own.unwrap_or(name),
    };
    let agents = if provider == Provider::Claude { agents.into_iter().map(said).collect() } else { names(agents) };
    if provider == Provider::Antigravity {
        let more = agents_that_bring_more(folder, manifest, provider);
        hides_servers |= !more.is_empty();
        unread.extend(more);
    }
    unread.dedup();
    let real = folder.canonicalize().unwrap_or_else(|_| folder.into());
    for text in &mut all {
        let rel = text.file.strip_prefix(folder).or_else(|_| text.file.strip_prefix(&real)).unwrap_or(&text.file);
        text.file = PathBuf::from(rel.to_string_lossy().replace('\\', "/"));
    }
    Parts {
        skills: names_of(&all, true),
        commands: names_of(&all, false),
        texts: all,
        prefix: manifest.name_in(folder),
        agents,
        recipes: Vec::new(),
        servers,
        hooks,
        programs,
        others: OTHERS.into_iter().filter(|(file, key, _)| has(file, key)).map(|(_, _, other)| other).collect(),
        unread,
        hides_servers,
    }
}

/// Whether Kael runs this command or recipe of a pack: it takes none in a folder of its own, with
/// a name that nobody can type or with nothing to run.
fn can_be_run((name, file): &Named) -> bool {
    use kael_approval::domain::extension_frontmatter::parse;
    let text = settings_text(file, false).ok().flatten().unwrap_or_default();
    valid_name(name) && parse(&text).is_ok_and(|doc| !doc.body.is_empty())
}

/// What a pack of Kael's own holds, and what it is for.
pub(super) fn of_pack(folder: &Path) -> (Parts, String) {
    use kael_approval::application::extension_market::{MANIFEST, OLD_MANIFEST};
    let manifest = [MANIFEST, OLD_MANIFEST].iter().find_map(|file| settings(&within(folder, file)?, false).ok().flatten()).unwrap_or_default();
    let nothing = Manifest::default();
    let others = ["themes", "mods"].into_iter().filter(|kind| folder.join(kind).is_dir());
    let mut unread = Vec::new();
    let mut all = |kind| names(files(folder, &nothing, kind, Provider::Claude, &mut unread).into_iter().filter(can_be_run).collect());
    let parts = Parts {
        commands: all("commands"),
        recipes: all("recipes"),
        skills: names_of(&skills(folder, &nothing, Provider::Claude, &mut unread), true),
        unread,
        others: others.map(|kind| Other { kind, by: &Provider::ALL }).collect(),
        ..Parts::default()
    };
    (parts, Manifest::from(manifest).description)
}
