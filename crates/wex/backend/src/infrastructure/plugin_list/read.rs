//! Reading the plugins of all four providers, and Kael's own packs, into one list.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kael_approval::application::extension_hooks::trust::project_settings_trusted;
use kael_approval::application::extension_market::listing::{self, State as PackState};
use kael_approval::application::extensions::Places;
use kael_approval::infrastructure::claude_settings_file::local_settings_trusted;
use kael_shared::infrastructure::project_folders::in_main_repository;
use kael_shared::infrastructure::system_host::SystemHost;
use serde_json::Value;

use super::parts::{self, Manifest};
use super::yes::{Answer, For, Yeses};
use super::{CodexHook, Files, Held, Hook, Listed, Pack, Parts, State, Waits, Why};
use crate::infrastructure::mcp_change::files::{own_file, same_file};
use crate::infrastructure::mcp_discovery::settings_files;
use crate::infrastructure::mcp_list::{shown_file, Place, Provider};
use crate::infrastructure::mcp_project_servers::{claude_home, folders_of_the_repository, plugins_of_the_project, real_dir, settings};

const GONE: &str = "its files are missing: install it again";
const NOT_HERE: &str = "this project turns it on, but you haven't installed it";
/// The most plugins of one folder that are looked at.
const MOST: usize = 200;
/// How long the files of plugins are read: the screen waits for them, and a repository can bring
/// as many as it likes.
const PATIENCE: Duration = Duration::from_secs(1);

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
    /// The plugins that they said yes to.
    pub yeses: Yeses,
}

impl Sources {
    pub fn of_the_person(dir: &Path, home: Option<&Path>) -> Self {
        let folder = |provider| own_file(provider)?.parent().map(Path::to_path_buf);
        let [shared, local] = settings_files(dir);
        let user = Places::from_env(dir).user;
        Self {
            yeses: Yeses::of(user.as_deref(), dir),
            dir: dir.into(),
            home: home.map(Path::to_path_buf),
            claude: claude_home(),
            codex: folder(Provider::Codex),
            grok: folder(Provider::Grok),
            kael: user,
            shared_counts: shared.exists() && project_settings_trusted(dir),
            local_counts: local.exists() && local_settings_trusted(&SystemHost, dir),
        }
    }

    /// The plugins that the project turns on for Claude Code while the person doesn't have them
    /// on: a yes to the project's settings is none to these.
    pub(in crate::infrastructure) fn claudes_of_the_project(&self) -> Vec<String> {
        let own = self.claude.as_ref().map(|home| home.join("settings.json"));
        let read = |file: &Path, own| switches(&settings(file, own).ok().flatten().unwrap_or_default());
        let mut asked = Switched::of(self, own.as_deref().map(|file| read(file, true)).unwrap_or_default(), |file| read(file, false)).asked;
        let own = self.own_in_skills();
        asked.extend(self.skills_of_the_project().iter().flat_map(|skills| in_skills(skills)).map(|(id, _)| id).filter(|id| !own.contains(id)));
        asked
    }

    /// The project's folder of Claude Code's skills, unless that is the person's own. A plugin
    /// among them is loaded, and one of the person's own of that name goes before it.
    /// <https://code.claude.com/docs/en/plugins/loading.md>
    fn skills_of_the_project(&self) -> Option<PathBuf> {
        let skills = self.dir.join(".claude/skills");
        let own = self.claude.as_ref().map(|home| home.join("skills"));
        Some(skills).filter(|skills| !own.is_some_and(|own| same_file(&own, skills)))
    }

    fn own_in_skills(&self) -> Vec<String> {
        self.claude.iter().flat_map(|home| in_skills(&home.join("skills"))).map(|(id, _)| id).collect()
    }

    /// Those that the folders `added` to a turn turn on while the person doesn't have them on.
    pub(in crate::infrastructure) fn claudes_of(&self, added: &[PathBuf]) -> Vec<String> {
        if added.is_empty() {
            return Vec::new();
        }
        let read = |file: &Path, own| switches(&settings(file, own).ok().flatten().unwrap_or_default());
        let own = self.claude.as_ref().map(|home| read(&home.join("settings.json"), true)).unwrap_or_default();
        let on = added.iter().flat_map(|folder| settings_files(folder)).flat_map(|file| read(&file, false));
        on.filter(|(id, on)| *on && own.get(id) != Some(&true)).map(|(id, _)| id).collect()
    }

    /// Those of Codex, see [`Sources::claudes_of_the_project`].
    pub(in crate::infrastructure) fn codexs_of_the_project(&self) -> Vec<String> {
        let own = self.codex.as_ref().and_then(|home| settings(&home.join("config.toml"), true).ok().flatten()).unwrap_or_default();
        self.codexs_besides(&own)
    }

    fn codexs_besides(&self, own: &Value) -> Vec<String> {
        let is_on = |id: &String| own["plugins"].get(id).is_some_and(|entry| entry["enabled"] != false);
        plugins_of_the_project(&self.dir, self.codex.as_deref()).into_iter().filter(|(id, on)| *on && !is_on(id)).map(|(id, _)| id).collect()
    }

    /// How a yes stands that this copy needs, if it needs one: one that a project turns on
    /// always does, and another once there was a yes to something else.
    fn needs(&self, provider: Provider, id: &str, for_project: bool, files: Option<&Files>) -> Option<Why> {
        let given_for = if for_project { For::ThisProject } else { For::Everywhere };
        match self.yeses.answer(given_for, provider, id, files) {
            Answer::Yes => None,
            Answer::Changed => Some(Why::Changed),
            Answer::Never => for_project.then_some(Why::Project),
        }
    }

    /// `on` once the person has said the yes that it takes, if it takes one.
    fn stands(&self, provider: Provider, id: &str, of_project: Option<Of>, files: Option<&Files>, on: State) -> Stands {
        let why = self.needs(provider, id, of_project.is_some(), files);
        let Some(why) = why else { return (on, None) };
        let given_for = if of_project.is_some() { For::ThisProject } else { For::Everywhere };
        let yes = self.yeses.to(given_for, provider, id, files);
        let state = match () {
            () if files.is_none() => State::Broken(if of_project.is_some() { NOT_HERE } else { GONE }.into()),
            () if of_project == Some(Of::TurnedOff) => State::Off,
            () => State::NeedsYes(reason(why, yes.is_some())),
        };
        (state, Some(Waits { why, yes, hooks: Vec::new() }))
    }
}

/// A plugin that lies among the skills of Claude Code, and its id.
fn is_plugin(folder: &Path) -> bool {
    folder.join(".claude-plugin/plugin.json").is_file()
}

fn id_in_skills(manifest: &Manifest, folder: &Path) -> String {
    format!("{}@skills-dir", manifest.name_in(folder))
}

/// The plugins in a folder of Claude Code's skills, with their ids.
pub(in crate::infrastructure) fn in_skills(skills: &Path) -> Vec<(String, PathBuf)> {
    let folders = std::fs::read_dir(skills).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|folder| is_plugin(folder));
    folders.map(|folder| (id_in_skills(&Manifest::of(&folder, Provider::Claude), &folder), folder)).collect()
}

/// Of a plugin that the project turns on: whether the person turned it off themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    NotTheirs,
    TurnedOff,
}

type Stands = (State, Option<Waits>);

fn reason(why: Why, can_say_yes: bool) -> String {
    let why = match why {
        Why::Project => "this project turns it on, so it stays off until you say yes",
        Why::Changed => "what it runs changed since your yes, so it is off again",
        Why::Hooks => "Codex runs its hooks once you say yes",
        Why::Unheld => "Antigravity runs it in this project without asking, and Kael can't hold it back",
    };
    if can_say_yes { why.into() } else { format!("{why}. Kael can't read all that it runs, so it can't ask you") }
}

/// The plugins that Claude Code's settings files switch.
struct Switched {
    /// Those of the person, with the project's local ones that are theirs, and those of the
    /// shared ones that they let count.
    on: Switches,
    /// Those that a file of the project turns on while the person doesn't have them on.
    asked: Vec<String>,
}

impl Switched {
    /// The shared file counts in every folder of the repository, the nearest last, and for a
    /// worktree in the repository that it belongs to: which of them Claude Code reads is up to it.
    fn of(from: &Sources, own: Switches, mut read: impl FnMut(&Path) -> Switches) -> Self {
        let persons = from.claude.as_ref().map(|home| home.join("settings.json"));
        let mut read = |file: &Path| if persons.as_ref().is_some_and(|own| same_file(file, own)) { Switches::new() } else { read(file) };
        let main = in_main_repository(&real_dir(&from.dir));
        let mut shared = Switches::new();
        for folder in main.into_iter().chain(folders_of_the_repository(&from.dir).into_iter().rev()) {
            let [file, _] = settings_files(&folder);
            shared.extend(read(&file));
        }
        let [_, local] = settings_files(&from.dir);
        let local = read(&local);
        let (theirs, local) = if from.local_counts { (local, Switches::new()) } else { (Switches::new(), local) };
        let mut mine = own;
        mine.extend(theirs.clone());
        let mut asked: Vec<String> = shared.iter().chain(&local).filter(|(id, on)| **on && mine.get(*id) != Some(&true) && !theirs.contains_key(*id)).map(|(id, _)| id.clone()).collect();
        asked.sort();
        asked.dedup();
        if from.shared_counts {
            mine.extend(shared.into_iter().filter(|(id, on)| !on && !theirs.contains_key(id)));
        }
        Self { on: mine, asked }
    }
}

/// The list while it is put together.
struct Reading<'a> {
    from: &'a Sources,
    read: Read,
    started: Instant,
}

/// Every plugin of the person and of the project.
pub fn read(from: &Sources) -> Read {
    let mut reading = Reading { from, read: Read::default(), started: Instant::now() };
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
    /// Its manifest where that had to be read to name it.
    manifest: Option<Manifest>,
}

impl Found {
    /// One that is only a folder.
    fn at(provider: Provider, place: Place, id: String, folder: PathBuf, manifest: Manifest) -> Self {
        Self { provider, place, id, folder: Some(folder), version: String::new(), from: None, manifest: Some(manifest) }
    }
}

/// A plugin that Claude Code installed, and how it stands in the person's own settings: the
/// project's don't count for Grok.
struct Installed {
    found: Found,
    on: State,
}

/// What a settings file switches on and off.
type Switches = BTreeMap<String, bool>;

/// Those of Claude Code: a plugin with the versions it may have is on too.
fn switches(settings: &Value) -> Switches {
    settings["enabledPlugins"].as_object().into_iter().flatten().filter(|(_, on)| !on.is_null()).map(|(id, on)| (id.clone(), *on != false)).collect()
}

/// `name@marketplace` in two.
fn named(id: &str) -> (&str, Option<&str>) {
    id.rsplit_once('@').filter(|(name, _)| !name.is_empty()).map_or((id, None), |(name, market)| (name, Some(market)))
}

fn market(id: &str) -> Option<String> {
    named(id).1.map(str::to_string)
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
    fn note_file(&mut self, file: &Path, what: &str) {
        let shown = shown_file(file, &self.from.dir, self.from.home.as_deref());
        self.read.unread.push(what.replacen(&file.display().to_string(), &shown, 1));
    }

    /// The folders in `folder`, by name, while there is time; hidden ones are not plugins.
    fn folders(&mut self, folder: &Path) -> Vec<PathBuf> {
        if !self.has_time() {
            return Vec::new();
        }
        let visible = |path: &PathBuf| path.is_dir() && !file_name(path).starts_with('.');
        let mut found: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).filter(visible).collect();
        found.sort();
        if found.len() > MOST {
            self.note_file(folder, &format!("{} holds more than {MOST} plugins", folder.display()));
            found.truncate(MOST);
        }
        found
    }

    /// What a settings file holds; `None` when it cannot be read, which is noted.
    fn readable(&mut self, file: &Path, own: bool) -> Option<Value> {
        let read = settings(file, own).map_err(|why| self.note_file(file, &why));
        read.ok().map(Option::unwrap_or_default)
    }

    fn settings(&mut self, file: &Path, own: bool) -> Value {
        self.readable(file, own).unwrap_or_default()
    }

    /// Whether there is time to read more; the first time there is none is noted.
    fn has_time(&mut self) -> bool {
        const LATE: &str = "reading all plugins takes too long";
        let has = self.started.elapsed() < PATIENCE;
        if !has && !self.read.unread.iter().any(|why| why == LATE) {
            self.read.unread.push(LATE.into());
        }
        has
    }

    /// The manifest in `folder`, while there is time.
    fn manifest(&mut self, folder: &Path, provider: Provider) -> Option<Manifest> {
        self.has_time().then(|| Manifest::of(folder, provider))
    }

    /// Put `found` in its row: that of the other providers' plugin with its name, from the same
    /// marketplace where there are two. `state` is how it stands, given what it holds, unless its
    /// files are gone.
    fn add(&mut self, found: Found, through_claude: bool, stands: impl FnOnce(Option<&Files>) -> Stands) {
        let folder = found.folder.filter(|folder| folder.is_dir());
        let manifest = found.manifest.or_else(|| self.manifest(folder.as_deref()?, found.provider)).unwrap_or_default();
        let files = folder.map(|folder| {
            let parts = if self.has_time() {
                parts::of(&folder, &manifest, found.provider)
            } else {
                Parts { unread: vec!["its files in the time there is".into()], ..Parts::default() }
            };
            Files { parts, folder }
        });
        let (state, waits) = match stands(files.as_ref()) {
            (State::On | State::Installed, _) if files.is_none() => (State::Broken(GONE.into()), None),
            stands => stands,
        };
        let held = Held {
            provider: found.provider,
            state,
            waits,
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
        let readable = self.readable(&home.join("settings.json"), true);
        let own = switches(readable.as_ref().unwrap_or(&Value::Null));
        let from = self.from;
        let Switched { on, asked } = Switched::of(from, own.clone(), |file| switches(&self.settings(file, false)));
        let is = |switches: &Switches, id: &str| switches.get(id) == Some(&true);
        let stands = |switches: &Switches, id: &str| if readable.is_none() && !switches.contains_key(id) { State::Installed } else { if_on(is(switches, id)) };
        let of_project = |id: &str| asked.iter().any(|asked| asked == id).then(|| if own.get(id) == Some(&false) { Of::TurnedOff } else { Of::NotTheirs });
        let mut installed = Vec::new();
        let list = self.settings(&home.join("plugins/installed_plugins.json"), true);
        for (id, installs) in list["plugins"].as_object().into_iter().flatten() {
            let of_the_dir = |install: &&Value| install["projectPath"].as_str().is_none_or(|path| real_dir(Path::new(path)) == real_dir(&from.dir));
            for install in installs.as_array().into_iter().flatten().filter(of_the_dir) {
                let found = Found {
                    provider: Provider::Claude,
                    place: if install["projectPath"].is_string() { Place::Project } else { Place::Everywhere },
                    id: id.clone(),
                    folder: install["installPath"].as_str().map(PathBuf::from),
                    version: install["version"].as_str().unwrap_or_default().into(),
                    from: market(id),
                    manifest: None,
                };
                self.add(found.clone(), false, |files| match (stands(&on, id), of_project(id)) {
                    (State::Off, None) => (State::Off, None),
                    (_, Some(of)) => from.stands(Provider::Claude, id, Some(of), files, State::On),
                    (on, None) => from.stands(Provider::Claude, id, None, files, on),
                });
                installed.push(Installed { found, on: stands(&own, id) });
            }
        }
        for id in asked.iter().filter(|id| installed.iter().all(|known| known.found.id != **id)) {
            self.add(Found { provider: Provider::Claude, place: Place::Project, id: id.clone(), folder: None, version: String::new(), from: market(id), manifest: None }, false, |_| (State::Broken(NOT_HERE.into()), None));
        }
        for folder in self.folders(&home.join("skills")).into_iter().filter(|folder| is_plugin(folder)) {
            let Some(manifest) = self.manifest(&folder, Provider::Claude) else { break };
            let id = id_in_skills(&manifest, &folder);
            let state = if readable.is_none() && !on.contains_key(&id) { State::Installed } else { if_on(on.get(&id).copied().unwrap_or(!manifest.starts_off)) };
            self.add(Found::at(Provider::Claude, Place::Everywhere, id.clone(), folder, manifest), false, |files| if state == State::Off { (state, None) } else { from.stands(Provider::Claude, &id, None, files, state) });
        }
        let mine = from.own_in_skills();
        for folder in from.skills_of_the_project().map(|skills| self.folders(&skills)).unwrap_or_default().into_iter().filter(|folder| is_plugin(folder)) {
            let Some(manifest) = self.manifest(&folder, Provider::Claude) else { break };
            let id = id_in_skills(&manifest, &folder);
            if mine.contains(&id) {
                continue;
            }
            let of = if own.get(&id) == Some(&false) || manifest.starts_off { Of::TurnedOff } else { Of::NotTheirs };
            self.add(Found::at(Provider::Claude, Place::Project, id.clone(), folder, manifest), false, |files| from.stands(Provider::Claude, &id, Some(of), files, State::On));
        }
        installed
    }

    /// Codex names its plugins in its config and keeps a copy of each version it installed.
    /// FOUND with codex 0.180.0 (2026-12-25): of several copies it takes the newest.
    fn codexs(&mut self) {
        let Some(home) = self.from.codex.clone() else { return };
        let config = self.settings(&home.join("config.toml"), true);
        let approved: Vec<&String> = config["hooks"]["state"].as_object().into_iter().flatten().filter(|(_, state)| state["trusted_hash"].is_string()).map(|(hook, _)| hook).collect();
        let from = self.from;
        let own: Switches = config["plugins"].as_object().into_iter().flatten().map(|(id, entry)| (id.clone(), entry["enabled"] != false)).collect();
        let asked = from.codexs_besides(&config);
        for id in own.keys().chain(asked.iter().filter(|id| !own.contains_key(*id))) {
            let of_project = asked.contains(id).then(|| if own.contains_key(id) { Of::TurnedOff } else { Of::NotTheirs });
            let market = market(id);
            let versions = market.as_ref().map(|market| self.folders(&home.join("plugins/cache").join(market).join(named(id).0))).unwrap_or_default();
            let folder = versions.into_iter().max_by_key(|version| numbers(version));
            let place = if own.contains_key(id) { Place::Everywhere } else { Place::Project };
            let found = Found { provider: Provider::Codex, place, id: id.clone(), version: folder.as_deref().map(file_name).unwrap_or_default(), folder, from: market, manifest: None };
            let waiting = |holds: &Parts| -> Vec<CodexHook> {
                let named = holds.hooks.iter().filter_map(|hook| Some(CodexHook { key: format!("{id}{}", hook_key(hook)?), command: hook.entry["command"].as_str()?.into() }));
                named.filter(|hook| !approved.contains(&&hook.key)).collect()
            };
            self.add(found, false, |files| {
                if of_project.is_none() && own.get(id) != Some(&true) {
                    return (State::Off, None);
                }
                let hooks = files.map(|files| waiting(&files.parts)).unwrap_or_default();
                let on = if files.is_some_and(|files| files.parts.unread.is_empty()) { State::On } else { State::Installed };
                match from.stands(Provider::Codex, id, of_project, files, on) {
                    (state, Some(waits)) => (state, Some(Waits { hooks, ..waits })),
                    (State::On | State::Installed, None) if !hooks.is_empty() => {
                        let given_for = if of_project.is_some() { For::ThisProject } else { For::Everywhere };
                        let yes = from.yeses.to(given_for, Provider::Codex, id, files);
                        (State::NeedsYes(reason(Why::Hooks, yes.is_some())), Some(Waits { why: Why::Hooks, yes, hooks }))
                    }
                    stands => stands,
                }
            });
        }
    }

    /// Antigravity's docs name the folders and the `disabled` of a manifest, but not where the
    /// person's own on and off is kept.
    fn antigravitys(&mut self) {
        let theirs = self.from.home.as_ref().map(|home| (home.join(".gemini/config/plugins"), Place::Everywhere));
        let projects = (self.from.dir.join(".agents/plugins"), Place::Project);
        for (at, place) in theirs.into_iter().chain([projects]) {
            for folder in self.folders(&at).into_iter().filter(|folder| ["plugin.json", ".antigravity-plugin/plugin.json"].iter().any(|file| folder.join(file).is_file())) {
                let Some(manifest) = self.manifest(&folder, Provider::Antigravity) else { break };
                let (id, starts_off, from) = (file_name(&folder), manifest.starts_off, self.from);
                self.add(Found::at(Provider::Antigravity, place, id.clone(), folder, manifest), false, |files| {
                    if starts_off {
                        return (State::Off, None);
                    }
                    let is_unseen = place == Place::Project && from.needs(Provider::Antigravity, &id, true, files).is_some();
                    let waits = is_unseen.then(|| Waits { why: Why::Unheld, yes: from.yeses.to(For::ThisProject, Provider::Antigravity, &id, files), hooks: Vec::new() });
                    (State::Installed, waits)
                });
            }
        }
    }

    /// Grok has plugins of its own and loads those that Claude installed, by name: its own copy
    /// goes first. Both of its lists can hold a name or `<scope>/<hash>/<name>`, and off wins.
    /// FOUND with grok 1.0.116 (2026-12-25): it follows Claude's on and off as the person's own
    /// settings have it, not as the project's do, unless `enabled` has the name.
    fn groks(&mut self, claudes: Vec<Installed>) {
        let Some(home) = self.from.grok.clone() else { return };
        let config = self.readable(&home.join("config.toml"), true);
        let unknown = config.is_none();
        let config = config.unwrap_or_default();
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
                    manifest: None,
                });
            }
        }
        for folder in self.folders(&home.join("plugins")) {
            let Some(manifest) = self.manifest(&folder, Provider::Grok) else { break };
            own.push(Found::at(Provider::Grok, Place::Everywhere, manifest.name_in(&folder), folder, manifest));
        }
        let mut names: Vec<String> = Vec::new();
        for found in own {
            if !names.contains(&found.id) {
                names.push(found.id.clone());
                let state = if unknown { State::Installed } else { if_on(is_on(&found.id, false)) };
                self.add(found, false, |_| (state, None));
            }
        }
        let persons: Vec<PathBuf> = std::iter::once(home).chain(self.from.claude.clone()).map(|home| home.join("plugins")).collect();
        for at in folders_of_the_repository(&self.from.dir) {
            let theirs = self.readable(&at.join(".grok/config.toml"), false);
            let turns_on = |id: &str| theirs.as_ref().is_none_or(|theirs| listed(theirs, "enabled", id));
            let projects = [".grok/plugins", ".claude/plugins"].map(|kind| at.join(kind));
            for folder in projects.iter().filter(|at| !persons.iter().any(|own| same_file(at, own))).flat_map(|at| self.folders(at)).collect::<Vec<_>>() {
                let Some(manifest) = self.manifest(&folder, Provider::Grok) else { break };
                let id = manifest.name_in(&folder);
                let state = if is_on(&id, turns_on(&id)) { State::NeedsYes("Grok uses it only in a folder that you trust in Grok".into()) } else { State::Off };
                self.add(Found::at(Provider::Grok, Place::Project, id, folder, manifest), false, |_| (state, None));
            }
        }
        for claudes in claudes.into_iter().filter(|claudes| !names.iter().any(|name| *name == named(&claudes.found.id).0)) {
            let name = named(&claudes.found.id).0;
            let state = if unknown || claudes.on == State::Installed && is_on(name, true) { State::Installed } else { if_on(is_on(name, claudes.on == State::On)) };
            let (id, from) = (claudes.found.id.clone(), self.from);
            self.add(Found { provider: Provider::Grok, ..claudes.found }, true, |files| if state == State::Off { (state, None) } else { from.stands(Provider::Claude, &id, None, files, state) });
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

/// How Codex's config names a hook, after its plugin; `None` for one that Codex never
/// runs.
/// FOUND with codex 0.180.0 (2026-12-25): it knows these events, and leaves out a hook that asks
/// a model. The file is as the manifest names it, without `./`.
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
    let (_, event) = KNOWN.iter().find(|(name, _)| hook.is_a_command() && *name == hook.event)?;
    Some(format!(":{}:{event}:{}:{}", hook.at.0, hook.at.1, hook.at.2))
}

/// The parts that `provider` leaves out of a plugin with these files.
///
/// FOUND with codex 0.180.0 (2026-12-25): it reads no agents, makes skills of the commands that
/// are not filled in, and doesn't fill in the plugin's folder in a server's command.
fn without(provider: Provider, files: &Files, manifest: &Manifest) -> Vec<String> {
    let holds = &files.parts;
    let mut left = Vec::new();
    if provider == Provider::Codex {
        let servers = holds.servers.iter().filter(|server| [&server.entry["command"], &server.entry["args"]].iter().any(|words| words.to_string().contains("PLUGIN_ROOT}"))).count();
        let hooks = holds.hooks.iter().filter(|hook| hook_key(hook).is_none()).count();
        let counts = [(holds.agents.len(), "agent"), (parts::filled_in(&files.folder, manifest), "command"), (servers, "MCP server"), (hooks, "hook")];
        left.extend(counts.into_iter().filter(|(count, _)| *count > 0).map(|(count, kind)| format!("{count} {kind}{}", if count == 1 { "" } else { "s" })));
    }
    left.extend(holds.others.iter().filter(|other| !other.by.contains(&provider)).map(|other| other.kind.to_string()));
    left
}
