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
use super::{Files, Held, Hook, Listed, Pack, Parts, State};
use crate::infrastructure::mcp_change::files::{own_file, same_file};
use crate::infrastructure::mcp_discovery::settings_files;
use crate::infrastructure::mcp_list::{shown_file, Place, Provider};
use crate::infrastructure::mcp_project_servers::{claude_home, folders_of_the_repository, real_dir, settings};

const GONE: &str = "its files are missing: install it again";
const TRUST: &str = "this project's settings turn it on: /hooks shows them, and /hooks trust lets them count";
/// The most plugins of one folder that are looked at.
const MOST: usize = 200;

/// What the settings hold.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    pub plugins: Vec<Listed>,
    /// The settings files that cannot be read, each in a few words.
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
    let installed = reading.claudes();
    reading.codexs();
    reading.antigravitys();
    reading.groks(installed);
    reading.kaels();
    let mut read = reading.read;
    for listed in &mut read.plugins {
        listed.held.sort_by_key(|held| held.provider);
    }
    read.plugins.sort_by(|a, b| (a.place, &a.name).cmp(&(b.place, &b.name)));
    read
}

/// A provider's plugin before what it holds is known.
#[derive(Debug, Clone)]
struct Found {
    provider: Provider,
    place: Place,
    id: String,
    folder: Option<PathBuf>,
    version: String,
    from: Option<String>,
}

impl Found {
    /// One that is only a folder.
    fn at(provider: Provider, place: Place, id: String, folder: PathBuf) -> Self {
        Self { provider, place, id, folder: Some(folder), version: String::new(), from: None }
    }
}

/// A plugin that Claude Code installed, and whether the person's own settings turn it on: the
/// project's don't count for Grok.
struct Installed {
    found: Found,
    on: bool,
}

/// What a settings file switches on and off.
type Switches = BTreeMap<String, bool>;

/// `name@marketplace` in two.
fn named(id: &str) -> (&str, Option<&str>) {
    id.rsplit_once('@').filter(|(name, _)| !name.is_empty()).map_or((id, None), |(name, market)| (name, Some(market)))
}

fn market(id: &str) -> Option<String> {
    named(id).1.map(str::to_string)
}

/// The folders in `folder`, by name; hidden ones are not plugins.
fn folders(folder: &Path) -> Vec<PathBuf> {
    let visible = |path: &PathBuf| path.is_dir() && !path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'));
    let mut found: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).filter(visible).take(MOST).collect();
    found.sort();
    found
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The numbers of a version, to put `1.10.0` after `1.9.0`.
fn numbers(version: &Path) -> Vec<u64> {
    file_name(version).split(|c: char| !c.is_ascii_digit()).filter_map(|number| number.parse().ok()).collect()
}

fn if_on(on: bool) -> State {
    if on { State::On } else { State::Off }
}

impl Reading<'_> {
    fn settings(&mut self, file: &Path, own: bool) -> Value {
        settings(file, own).unwrap_or_else(|why| {
            let shown = shown_file(file, &self.from.dir, self.from.home.as_deref());
            self.read.unread.push(why.replacen(&file.display().to_string(), &shown, 1));
            None
        }).unwrap_or_default()
    }

    fn switches(&mut self, file: &Path, own: bool) -> Switches {
        self.settings(file, own)["enabledPlugins"].as_object().into_iter().flatten().filter_map(|(id, on)| Some((id.clone(), on.as_bool()?))).collect()
    }

    /// Put `found` in its row: that of the other providers' plugin with its name, from the same
    /// marketplace where there are two. `state` is how it stands, given what it holds, unless its
    /// files are gone.
    fn add(&mut self, found: Found, through_claude: bool, state: impl FnOnce(&Parts) -> State) {
        let folder = found.folder.filter(|folder| folder.is_dir());
        let manifest = folder.as_deref().map(Manifest::of).unwrap_or_default();
        let files = folder.map(|folder| Files { parts: parts::of(&folder, &manifest), folder });
        let state = match state(files.as_ref().map_or(&Parts::default(), |files| &files.parts)) {
            State::On | State::Installed if files.is_none() => State::Broken(GONE.into()),
            state => state,
        };
        let held = Held {
            provider: found.provider,
            state,
            version: if matches!(found.version.as_str(), "" | "unknown" | "local") { manifest.version.clone() } else { found.version },
            without: files.as_ref().map(|files| without(found.provider, files, &manifest)).unwrap_or_default(),
            id: found.id,
            from: found.from,
            files,
            through_claude,
        };
        let name = named(&held.id).0.to_string();
        let same = |listed: &&mut Listed| listed.name == name && listed.place == found.place && listed.by(held.provider).is_none();
        let near = |listed: &&mut Listed| listed.held.iter().any(|other| other.from == held.from);
        let row = match self.read.plugins.iter_mut().filter(same).max_by_key(near) {
            Some(row) => row,
            None => {
                self.read.plugins.push(Listed { name, place: found.place, description: String::new(), held: Vec::new(), pack: None });
                let Some(row) = self.read.plugins.last_mut() else { return };
                row
            }
        };
        if row.description.is_empty() {
            row.description = manifest.description;
        }
        row.held.push(held);
    }

    /// Claude Code keeps what it installed in one file and what is on in its settings, where
    /// those of the project win once they count.
    fn claudes(&mut self) -> Vec<Installed> {
        let Some(home) = self.from.claude.clone() else { return Vec::new() };
        let own = self.switches(&home.join("settings.json"), true);
        let (mut on, mut asked) = (own.clone(), Switches::new());
        for (file, counts) in settings_files(&self.from.dir).into_iter().zip([self.from.shared_counts, self.from.local_counts]) {
            if same_file(&file, &home.join("settings.json")) {
                continue;
            }
            let theirs = self.switches(&file, false);
            asked.extend(theirs.clone());
            if counts {
                on.extend(theirs);
            }
        }
        let is = |switches: &Switches, id: &str| switches.get(id) == Some(&true);
        let mut installed = Vec::new();
        let list = self.settings(&home.join("plugins/installed_plugins.json"), true);
        for (id, installs) in list["plugins"].as_object().into_iter().flatten() {
            let of_the_dir = |install: &&Value| install["projectPath"].as_str().is_none_or(|path| real_dir(Path::new(path)) == real_dir(&self.from.dir));
            let Some(install) = installs.as_array().and_then(|installs| installs.iter().find(of_the_dir)) else { continue };
            let found = Found {
                provider: Provider::Claude,
                place: if install["projectPath"].is_string() { Place::Project } else { Place::Everywhere },
                id: id.clone(),
                folder: install["installPath"].as_str().map(PathBuf::from),
                version: install["version"].as_str().unwrap_or_default().into(),
                from: market(id),
            };
            let state = if !is(&on, id) && is(&asked, id) { State::NeedsYes(TRUST.into()) } else { if_on(is(&on, id)) };
            self.add(found.clone(), false, |_| state);
            installed.push(Installed { found, on: is(&own, id) });
        }
        for (id, _) in asked.iter().filter(|(id, on)| **on && installed.iter().all(|known| known.found.id != **id)) {
            let state = if is(&on, id) { State::Broken("this project turns it on, but you haven't installed it".into()) } else { State::NeedsYes(TRUST.into()) };
            self.add(Found { provider: Provider::Claude, place: Place::Project, id: id.clone(), folder: None, version: String::new(), from: market(id) }, false, |_| state);
        }
        for folder in folders(&home.join("skills")).into_iter().filter(|folder| folder.join(".claude-plugin/plugin.json").is_file()) {
            let manifest = Manifest::of(&folder);
            let id = format!("{}@skills-dir", manifest.name.unwrap_or_else(|| file_name(&folder)));
            let state = if_on(on.get(&id).copied().unwrap_or(!manifest.starts_off));
            self.add(Found::at(Provider::Claude, Place::Everywhere, id, folder), false, |_| state);
        }
        installed
    }

    /// Codex names its plugins in its config and keeps a copy of each version it installed.
    /// FOUND with codex 0.180.0 (2026-12-25): of several copies it takes the newest.
    fn codexs(&mut self) {
        let Some(home) = self.from.codex.clone() else { return };
        let config = self.settings(&home.join("config.toml"), true);
        let approved: Vec<&String> = config["hooks"]["state"].as_object().into_iter().flatten().filter(|(_, state)| state["trusted_hash"].is_string()).map(|(hook, _)| hook).collect();
        for (id, entry) in config["plugins"].as_object().into_iter().flatten() {
            let from = market(id);
            let versions = from.as_ref().map(|market| folders(&home.join("plugins/cache").join(market).join(named(id).0))).unwrap_or_default();
            let folder = versions.into_iter().max_by_key(|version| numbers(version));
            let found = Found { provider: Provider::Codex, place: Place::Everywhere, id: id.clone(), version: folder.as_deref().map(file_name).unwrap_or_default(), folder, from };
            let is_approved = |hook: &Hook| hook_key(hook).is_none_or(|key| approved.iter().any(|known| known.starts_with(&format!("{id}:")) && known.ends_with(&key)));
            self.add(found, false, |holds| match () {
                () if entry["enabled"] == false => State::Off,
                () if holds.hooks.iter().all(is_approved) => State::On,
                () => State::NeedsYes("Codex runs its hooks once you say yes to them there: open codex, then /hooks".into()),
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
                let state = if Manifest::of(&folder).starts_off { State::Off } else { State::Installed };
                self.add(Found::at(Provider::Antigravity, place, file_name(&folder), folder), false, |_| state);
            }
        }
    }

    /// Grok has plugins of its own and loads those that Claude installed, by name: its own copy
    /// goes first. Both of its lists can hold a name or `<scope>/<hash>/<name>`, and off wins.
    /// FOUND with grok 1.0.116 (2026-12-25): it follows Claude's on and off as the person's own
    /// settings have it, not as the project's do, unless `enabled` has the name.
    fn groks(&mut self, claudes: Vec<Installed>) {
        let Some(home) = self.from.grok.clone() else { return };
        let config = self.settings(&home.join("config.toml"), true);
        let listed = |config: &Value, list: &str, name: &str| config["plugins"][list].as_array().into_iter().flatten().filter_map(Value::as_str).any(|entry| entry.rsplit('/').next() == Some(name));
        let is_on = |name: &str, else_on: bool| !listed(&config, "disabled", name) && (else_on || listed(&config, "enabled", name));
        let mut own: Vec<Found> = Vec::new();
        let registry = self.settings(&home.join("installed-plugins/registry.json"), true);
        for repo in registry["repos"].as_object().into_iter().flat_map(|repos| repos.values()) {
            let root = repo["path"].as_str().map(PathBuf::from);
            for (name, plugin) in repo["plugins"].as_object().into_iter().flatten() {
                let nested = root.as_ref().map(|root| root.join("plugins").join(name)).filter(|folder| folder.is_dir());
                own.push(Found {
                    provider: Provider::Grok,
                    place: Place::Everywhere,
                    id: name.clone(),
                    folder: nested.or_else(|| root.clone()),
                    version: plugin["version"].as_str().unwrap_or_default().into(),
                    from: repo["marketplace"]["source_display_name"].as_str().map(str::to_string),
                });
            }
        }
        let name_of = |folder: &Path| Manifest::of(folder).name.unwrap_or_else(|| file_name(folder));
        own.extend(folders(&home.join("plugins")).into_iter().map(|folder| Found::at(Provider::Grok, Place::Everywhere, name_of(&folder), folder)));
        let mut names: Vec<String> = Vec::new();
        for found in own {
            if !names.contains(&found.id) {
                names.push(found.id.clone());
                let state = if_on(is_on(&found.id, false));
                self.add(found, false, |_| state);
            }
        }
        let persons: Vec<PathBuf> = std::iter::once(home).chain(self.from.claude.clone()).map(|home| home.join("plugins")).collect();
        for at in folders_of_the_repository(&self.from.dir) {
            let theirs = settings(&at.join(".grok/config.toml"), false).ok().flatten().unwrap_or_default();
            let projects = [".grok/plugins", ".claude/plugins"].map(|kind| at.join(kind));
            for folder in projects.iter().filter(|at| !persons.iter().any(|own| same_file(at, own))).flat_map(|at| folders(at)) {
                let id = name_of(&folder);
                let state = if is_on(&id, listed(&theirs, "enabled", &id)) { State::NeedsYes("Grok uses it only in a folder that you trust in Grok".into()) } else { State::Off };
                self.add(Found::at(Provider::Grok, Place::Project, id, folder), false, |_| state);
            }
        }
        for claudes in claudes.into_iter().filter(|claudes| !names.iter().any(|name| *name == named(&claudes.found.id).0)) {
            let state = if_on(is_on(named(&claudes.found.id).0, claudes.on));
            self.add(Found { provider: Provider::Grok, ..claudes.found }, true, |_| state);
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
            let (parts, description) = parts::of_pack(&folder);
            let pack = (pack.name, Pack { version: pack.version, files: Files { folder, parts }, changed });
            self.read.plugins.push(Listed { name: pack.0, place: Place::Kael, description, held: Vec::new(), pack: Some(pack.1) });
        }
    }
}

/// How Codex's config names a hook, after its plugin and file; `None` for one that Codex never
/// runs.
/// FOUND with codex 0.180.0 (2026-12-25): it knows these events, and leaves out a hook that asks
/// a model.
fn hook_key(hook: &Hook) -> Option<String> {
    const KNOWN: [(&str, &str); 11] = [
        ("PreToolUse", "pre_tool_use"),
        ("PostToolUse", "post_tool_use"),
        ("PermissionRequest", "permission_request"),
        ("PreCompact", "pre_compact"),
        ("PostCompact", "post_compact"),
        ("SessionStart", "session_start"),
        ("SessionEnd", "session_end"),
        ("UserPromptSubmit", "user_prompt_submit"),
        ("SubagentStart", "subagent_start"),
        ("SubagentStop", "subagent_stop"),
        ("Stop", "stop"),
    ];
    let (_, event) = KNOWN.iter().find(|(name, _)| !hook.asks && *name == hook.command.name)?;
    Some(format!(":{event}:{}:{}", hook.at.0, hook.at.1))
}

/// The parts that `provider` leaves out of a plugin with these files.
///
/// FOUND with codex 0.180.0 (2026-12-25): it reads no agents, makes skills of the commands that
/// are not filled in, and doesn't fill in the plugin's folder in a server's command.
fn without(provider: Provider, files: &Files, manifest: &Manifest) -> Vec<String> {
    let holds = &files.parts;
    let mut left = Vec::new();
    if provider == Provider::Codex {
        let servers = holds.servers.iter().filter(|server| server.runs.contains("PLUGIN_ROOT")).count();
        let hooks = holds.hooks.iter().filter(|hook| hook_key(hook).is_none()).count();
        let counts = [(holds.agents.len(), "agent"), (parts::filled_in(&files.folder, manifest), "command"), (servers, "MCP server"), (hooks, "hook")];
        left.extend(counts.into_iter().filter(|(count, _)| *count > 0).map(|(count, kind)| format!("{count} {kind}{}", if count == 1 { "" } else { "s" })));
    }
    left.extend(holds.others.iter().filter(|other| !other.by.contains(&provider)).map(|other| other.kind.to_string()));
    left
}
