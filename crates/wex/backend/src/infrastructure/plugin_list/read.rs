//! Reading the plugins of all four providers, and Kael's own packs, into one list.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kael_approval::application::extension_hooks::trust::project_settings_trusted;
use kael_approval::application::extension_market::listing::{self, State as PackState};
use kael_approval::application::extensions::Places;
use kael_approval::infrastructure::claude_settings_file::local_settings_trusted;
use kael_shared::infrastructure::system_host::SystemHost;
use serde_json::Value;

use super::parts::{self, Manifest};
use super::{Held, Listed, Pack, Parts, State};
use crate::infrastructure::mcp_change::files::{own_file, same_file};
use crate::infrastructure::mcp_discovery::{enabled_plugins, settings_files};
use crate::infrastructure::mcp_list::{shown_file, Place, Provider};
use crate::infrastructure::mcp_project_servers::{claude_home, folders_of_the_repository, real_dir, settings};

const GONE: &str = "its files are missing: install it again";
const TRUST: &str = "it came with this project: /hooks shows its settings, and /hooks trust lets it work";

/// What the settings hold.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    pub plugins: Vec<Listed>,
    /// The files that cannot be read, each in a few words.
    pub unread: Vec<String>,
}

/// Where the plugins are looked for.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    pub dir: PathBuf,
    pub home: Option<PathBuf>,
    /// The folders of the providers' own settings.
    pub claude: Option<PathBuf>,
    pub codex: Option<PathBuf>,
    pub grok: Option<PathBuf>,
    /// Kael's.
    pub kael: Option<PathBuf>,
    /// Whether the person said yes to the project's shared Claude settings, and whether the local
    /// ones are theirs.
    pub shared_counts: bool,
    pub local_counts: bool,
}

impl Sources {
    pub fn of_the_person(dir: &Path, home: Option<&Path>) -> Self {
        let folder = |provider| own_file(provider)?.parent().map(Path::to_path_buf);
        let [shared, local] = settings_files(dir);
        Self {
            dir: dir.into(),
            home: home.map(Path::to_path_buf),
            claude: claude_home(),
            codex: folder(Provider::Codex),
            grok: folder(Provider::Grok),
            kael: Places::from_env(dir).user,
            shared_counts: shared.exists() && project_settings_trusted(dir),
            local_counts: local.exists() && local_settings_trusted(&SystemHost, dir),
        }
    }
}

/// The list while it is put together.
struct Reading<'a> {
    from: &'a Sources,
    read: Read,
}

/// Every plugin of the person and of the project.
pub fn read(from: &Sources) -> Read {
    let mut reading = Reading { from, read: Read::default() };
    reading.claudes();
    reading.codexs();
    reading.antigravitys();
    reading.groks();
    reading.kaels();
    let mut read = reading.read;
    for listed in &mut read.plugins {
        listed.held.sort_by_key(|held| held.provider);
    }
    read.plugins.sort_by(|a, b| (a.place, &a.name).cmp(&(b.place, &b.name)));
    read
}

/// A provider's plugin before what it holds is known.
struct Found {
    provider: Provider,
    place: Place,
    id: String,
    folder: Option<PathBuf>,
    version: String,
    from: Option<String>,
}

/// `name@marketplace` in two.
fn named(id: &str) -> (&str, Option<&str>) {
    id.rsplit_once('@').filter(|(name, _)| !name.is_empty()).map_or((id, None), |(name, market)| (name, Some(market)))
}

/// The folders in `folder`, by name; hidden ones are not plugins.
fn folders(folder: &Path) -> Vec<PathBuf> {
    let visible = |path: &PathBuf| path.is_dir() && !path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'));
    let mut found: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).filter(visible).collect();
    found.sort();
    found
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

impl Reading<'_> {
    fn settings(&mut self, file: &Path, own: bool) -> Value {
        settings(file, own).unwrap_or_else(|why| {
            let shown = shown_file(file, &self.from.dir, self.from.home.as_deref());
            self.read.unread.push(why.replacen(&file.display().to_string(), &shown, 1));
            None
        }).unwrap_or_default()
    }

    /// Put `found` in its row. `state` is how it stands, given what it holds and its manifest,
    /// unless its files are gone.
    fn add(&mut self, found: Found, through_claude: bool, state: impl FnOnce(&Parts, &Manifest) -> State) {
        let there = found.folder.as_deref().filter(|folder| folder.is_dir());
        let manifest = there.map(Manifest::of).unwrap_or_default();
        let holds = there.map(|folder| parts::of(folder, &manifest)).unwrap_or_default();
        let stands = state(&holds, &manifest);
        let state = if there.is_none() && matches!(stands, State::On | State::Installed) { State::Broken(GONE.into()) } else { stands };
        let name = named(&found.id).0.to_string();
        let held = Held {
            provider: found.provider,
            without: without(found.provider, &holds),
            state,
            version: if found.version.is_empty() || found.version == "unknown" || found.version == "local" { manifest.version.clone() } else { found.version },
            id: found.id,
            from: found.from,
            folder: found.folder,
            through_claude,
        };
        match self.read.plugins.iter_mut().find(|listed| listed.name == name && listed.place == found.place) {
            Some(listed) => {
                if listed.by(held.provider).is_none() {
                    listed.held.push(held);
                }
                if listed.parts == Parts::default() {
                    listed.parts = holds;
                }
                if listed.description.is_empty() {
                    listed.description = manifest.description;
                }
            }
            None => self.read.plugins.push(Listed { name, place: found.place, description: manifest.description, parts: holds, held: vec![held], pack: None }),
        }
    }

    /// Claude Code keeps what it installed in one file and what is on in its settings, where
    /// those of the project win once they count.
    fn claudes(&mut self) {
        let Some(home) = self.from.claude.clone() else { return };
        let installed = self.settings(&home.join("plugins/installed_plugins.json"), true);
        let [shared, local] = settings_files(&self.from.dir);
        let counted: Vec<PathBuf> = [(shared.clone(), self.from.shared_counts), (local, self.from.local_counts)].into_iter().filter(|(_, counts)| *counts).map(|(file, _)| file).collect();
        let on = enabled_plugins(&home, &counted);
        let mut here: Vec<String> = Vec::new();
        for (id, installs) in installed["plugins"].as_object().into_iter().flatten() {
            let of_the_dir = |install: &&Value| install["projectPath"].as_str().is_none_or(|path| real_dir(Path::new(path)) == real_dir(&self.from.dir));
            let Some(install) = installs.as_array().and_then(|installs| installs.iter().find(of_the_dir)) else { continue };
            here.push(id.clone());
            let place = if install["projectPath"].is_string() { Place::Project } else { Place::Everywhere };
            let found = Found {
                provider: Provider::Claude,
                place,
                id: id.clone(),
                folder: install["installPath"].as_str().map(PathBuf::from),
                version: install["version"].as_str().unwrap_or_default().into(),
                from: named(id).1.map(str::to_string),
            };
            let said = on.get(id) == Some(&true);
            self.add(found, false, |_, _| if said { State::On } else { State::Off });
        }
        for folder in folders(&home.join("skills")).into_iter().filter(|folder| folder.join(".claude-plugin/plugin.json").is_file()) {
            let id = format!("{}@skills-dir", Manifest::of(&folder).name.unwrap_or_else(|| file_name(&folder)));
            let said = on.get(&id).copied();
            let found = Found { provider: Provider::Claude, place: Place::Everywhere, id, folder: Some(folder), version: String::new(), from: None };
            self.add(found, false, |_, manifest| if said.unwrap_or(!manifest.starts_off) { State::On } else { State::Off });
        }
        let theirs = if same_file(&shared, &home.join("settings.json")) { BTreeMap::new() } else { enabled_plugins(&self.from.dir.join(".claude"), &[]) };
        for (id, _) in theirs.into_iter().filter(|(id, on)| *on && !here.contains(id)) {
            let state = if self.from.shared_counts { State::Broken("this project turns it on, but you haven't installed it".into()) } else { State::NeedsYes(TRUST.into()) };
            let from = named(&id).1.map(str::to_string);
            self.add(Found { provider: Provider::Claude, place: Place::Project, id, folder: None, version: String::new(), from }, false, |_, _| state);
        }
    }

    /// Codex names its plugins in its config and keeps a copy of each version it installed.
    fn codexs(&mut self) {
        let Some(home) = self.from.codex.clone() else { return };
        let config = self.settings(&home.join("config.toml"), true);
        let said_yes = config["hooks"]["state"].as_object().cloned().unwrap_or_default();
        for (id, entry) in config["plugins"].as_object().into_iter().flatten() {
            let (name, market) = named(id);
            let versions = market.map(|market| folders(&home.join("plugins/cache").join(market).join(name))).unwrap_or_default();
            let folder = versions.last().cloned();
            let found = Found { provider: Provider::Codex, place: Place::Everywhere, id: id.clone(), version: folder.as_deref().map(file_name).unwrap_or_default(), folder, from: market.map(str::to_string) };
            let off = entry["enabled"] == false;
            let approved = said_yes.iter().filter(|(hook, state)| hook.starts_with(&format!("{id}:")) && state["trusted_hash"].is_string()).count();
            self.add(found, false, |holds, _| match holds.hooks.len() {
                _ if off => State::Off,
                hooks if hooks > approved => State::NeedsYes("Codex runs its hooks once you say yes to them there: open codex, then /hooks".into()),
                _ => State::On,
            });
        }
    }

    /// Antigravity's docs name the folders and the `disabled` of a manifest, but not where the
    /// person's own on and off is kept.
    fn antigravitys(&mut self) {
        let theirs = self.from.home.as_ref().map(|home| (home.join(".gemini/config/plugins"), Place::Everywhere));
        let projects = (self.from.dir.join(".agents/plugins"), Place::Project);
        for (at, place) in theirs.into_iter().chain([projects]) {
            for folder in folders(&at).into_iter().filter(|folder| ["plugin.json", ".antigravity-plugin/plugin.json"].iter().any(|file| folder.join(file).is_file())) {
                let found = Found { provider: Provider::Antigravity, place, id: file_name(&folder), folder: Some(folder), version: String::new(), from: None };
                self.add(found, false, |_, manifest| if manifest.starts_off { State::NeedsYes("it needs settings first: open agy, then /plugin".into()) } else { State::Installed });
            }
        }
    }

    /// Grok has plugins of its own and loads those of Claude, by name: its own copy goes first.
    /// Both of its lists can hold a name or `<scope>/<hash>/<name>`, and off wins.
    /// FOUND with grok 1.0.116 (2026-12-25): it follows Claude's on and off, unless `enabled` has
    /// the name.
    fn groks(&mut self) {
        let Some(home) = self.from.grok.clone() else { return };
        let config = self.settings(&home.join("config.toml"), true);
        let named_in = |list: &str| -> Vec<String> { config["plugins"][list].as_array().into_iter().flatten().filter_map(Value::as_str).map(|name| name.rsplit('/').next().unwrap_or(name).to_string()).collect() };
        let (on, off) = (named_in("enabled"), named_in("disabled"));
        let stands = |name: &str, else_on: bool| if off.iter().any(|n| n == name) || !(else_on || on.iter().any(|n| n == name)) { State::Off } else { State::On };
        let registry = self.settings(&home.join("installed-plugins/registry.json"), true);
        for repo in registry["repos"].as_object().into_iter().flat_map(|repos| repos.values()) {
            let plugins: BTreeMap<String, String> = repo["plugins"].as_object().into_iter().flatten().map(|(name, plugin)| (name.clone(), plugin["version"].as_str().unwrap_or_default().to_string())).collect();
            let root = repo["path"].as_str().map(PathBuf::from);
            for (name, version) in plugins {
                let nested = root.as_ref().map(|root| root.join("plugins").join(&name)).filter(|folder| folder.is_dir());
                let folder = nested.or_else(|| root.clone());
                let from = repo["marketplace"]["source_display_name"].as_str().map(str::to_string);
                let state = stands(&name, false);
                self.add(Found { provider: Provider::Grok, place: Place::Everywhere, id: name, folder, version, from }, false, |_, _| state);
            }
        }
        for folder in folders(&home.join("plugins")) {
            let id = Manifest::of(&folder).name.unwrap_or_else(|| file_name(&folder));
            let state = stands(&id, false);
            self.add(Found { provider: Provider::Grok, place: Place::Everywhere, id, folder: Some(folder), version: String::new(), from: None }, false, |_, _| state);
        }
        for at in folders_of_the_repository(&self.from.dir) {
            let theirs = settings(&at.join(".grok/config.toml"), false).ok().flatten().unwrap_or_default();
            let asked = |name: &str| theirs["plugins"]["enabled"].as_array().is_some_and(|on| on.iter().any(|n| *n == *name));
            for folder in [".grok/plugins", ".claude/plugins"].iter().flat_map(|kind| folders(&at.join(kind))) {
                let id = Manifest::of(&folder).name.unwrap_or_else(|| file_name(&folder));
                let state = match stands(&id, asked(&id)) {
                    State::On => State::NeedsYes("Grok uses it only in a folder that you trust in Grok".into()),
                    off => off,
                };
                self.add(Found { provider: Provider::Grok, place: Place::Project, id, folder: Some(folder), version: String::new(), from: None }, false, |_, _| state);
            }
        }
        let claudes: Vec<(Place, Held)> = self.read.plugins.iter().filter_map(|listed| Some((listed.place, listed.by(Provider::Claude)?.clone()))).collect();
        for (place, claudes) in claudes.into_iter().filter(|(_, held)| held.folder.is_some()) {
            let name = named(&claudes.id).0.to_string();
            let state = stands(&name, claudes.state == State::On);
            self.add(Found { provider: Provider::Grok, place, id: name, folder: claudes.folder, version: claudes.version, from: claudes.from }, true, |_, _| state);
        }
    }

    /// Kael's own packs: folders that Kael itself reads, so they work with every provider.
    fn kaels(&mut self) {
        let Some(user) = self.from.kael.clone() else { return };
        for pack in listing::list(&user) {
            let folder = user.join("extensions").join(&pack.name);
            let changed = match pack.state {
                PackState::Verified => Vec::new(),
                PackState::Changed(files) => files,
            };
            let holds = parts::of(&folder, &Manifest::default());
            self.read.plugins.push(Listed { name: pack.name, place: Place::Kael, description: String::new(), parts: holds, held: Vec::new(), pack: Some(Pack { version: pack.version, folder, changed }) });
        }
    }
}

/// The parts that `provider` leaves out of a plugin with these.
///
/// FOUND with codex 0.180.0 (2026-12-25): it reads no agents, makes skills of the commands that
/// are not filled in, and doesn't fill in the plugin's folder in a server's command.
fn without(provider: Provider, holds: &Parts) -> Vec<String> {
    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut left = Vec::new();
    if provider == Provider::Codex {
        if !holds.agents.is_empty() {
            left.push(count(holds.agents.len(), "agent", "agents"));
        }
        if !holds.filled_in.is_empty() {
            left.push(count(holds.filled_in.len(), "command", "commands"));
        }
        let lost = holds.servers.iter().filter(|server| server.in_its_folder).count();
        if lost > 0 {
            left.push(count(lost, "MCP server", "MCP servers"));
        }
    }
    left.extend(holds.others.iter().filter(|other| !other.by.contains(&provider)).map(|other| other.kind.to_string()));
    left
}
