//! Reading the plugins of all four providers, and Kael's own packs, into one list.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kael_approval::application::extension_market::listing::{self, State as PackState};
use serde_json::Value;

use super::asked::Sources;
use super::left_out::{hook_key, without};
use super::market::{Entry, Markets};
use super::parts::{self, Manifest};
use super::yes::{Answer, For};
use super::{CodexHook, Files, Held, Hook, Listed, Pack, Parts, State, Waits, Why, Yes};
use crate::infrastructure::mcp_change::files::same_file;
use crate::infrastructure::mcp_list::{shown_file, Place, Provider};
use crate::infrastructure::mcp_project_servers::{folders_of_the_repository, settings};

mod claude;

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

/// Of a plugin that the project turns on: why it doesn't wait for the person, if it doesn't.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    NotTheirs,
    /// They turned it off themselves.
    TurnedOff,
    /// Its manifest has it start off.
    StartsOff,
}

/// How a copy stands: see [`Held`].
struct Stands {
    state: State,
    waits: Option<Waits>,
    given: Option<Yes>,
}

impl From<State> for Stands {
    fn from(state: State) -> Self {
        Self { state, waits: None, given: None }
    }
}

fn reason(why: Why, can_say_yes: bool) -> String {
    match why {
        Why::Project => "this project turns it on, so it stays off until you say yes",
        Why::Changed => "what it runs changed since your yes, so it is off again",
        Why::Unclear => "Kael can't read all that it runs, so it stays off",
        Why::Hooks if can_say_yes => "Codex runs its hooks once you say yes",
        Why::Hooks => "Codex runs its hooks once you say yes there: open codex, then /hooks. Kael can't read all that it runs",
        Why::Unheld => "Antigravity runs it in this project without asking, and Kael can't hold it back",
    }
    .into()
}

impl Sources {
    /// How a copy stands that is `on` once the person has said the yes that it takes, if it takes
    /// one: one that a project turns on always does, and another once there was a yes to
    /// something else.
    fn stands(&self, provider: Provider, id: &str, of_project: Option<Of>, files: Option<&Files>, on: State) -> Stands {
        let Some(files) = files else { return State::Broken(if of_project.is_some() { NOT_HERE } else { GONE }.into()).into() };
        let given_for = if of_project.is_some() { For::ThisProject } else { For::Everywhere };
        let can_be_read = files.parts.unread.is_empty();
        let is_off = of_project == Some(Of::TurnedOff);
        let why = match self.yeses.answer(given_for, provider, id, Some(files), is_off) {
            Answer::Yes(yes) => return Stands { state: on, waits: None, given: Some(yes) },
            Answer::Never if of_project.is_none() => return on.into(),
            _ if !can_be_read => Why::Unclear,
            Answer::Changed => Why::Changed,
            Answer::Never => Why::Project,
        };
        let yes = self.yeses.to(given_for, provider, id, Some(files), is_off);
        let state = if matches!(of_project, Some(Of::TurnedOff | Of::StartsOff)) { State::Off } else { State::NeedsYes(reason(why, yes.is_some())) };
        Stands { state, waits: Some(Waits { why, yes, hooks: Vec::new() }), given: None }
    }
}

/// The list while it is put together.
struct Reading<'a> {
    from: &'a Sources,
    read: Read,
    started: Instant,
    markets: Markets,
}

/// Every plugin of the person and of the project. Those that the project brings come last, so that
/// they take no time from the person's own.
pub fn read(from: &Sources) -> Read {
    let mut reading = Reading { from, read: Read::default(), started: Instant::now(), markets: from.claude.as_deref().map(Markets::of).unwrap_or_default() };
    let claudes = from.claudes(&[]);
    let installed = reading.claudes(&claudes);
    reading.codexs();
    let groks = reading.groks(installed);
    reading.kaels();
    reading.antigravitys();
    reading.claudes_of_the_project(&claudes);
    if let Some(lists) = groks {
        reading.groks_of_the_project(&lists);
    }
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
        let has_a_folder = found.folder.is_some();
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
        let Stands { state, waits, given } = stands(files.as_ref());
        let state = match state {
            State::On | State::Installed if files.is_none() => State::Broken(GONE.into()),
            State::Broken(_) if files.is_none() && has_a_folder => State::Broken(GONE.into()),
            state => state,
        };
        let held = Held {
            provider: found.provider,
            state,
            waits,
            given,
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

    /// Codex names its plugins in its config and keeps a copy of each version it installed.
    /// FOUND with codex 0.180.0 (2026-12-25): of several copies it takes the newest.
    fn codexs(&mut self) {
        let Some(home) = self.from.codex.clone() else { return };
        let config = self.settings(&home.join("config.toml"), true);
        let approved: Vec<&String> = config["hooks"]["state"].as_object().into_iter().flatten().filter(|(_, state)| state["trusted_hash"].is_string()).map(|(hook, _)| hook).collect();
        let (from, codexs) = (self.from, self.from.codexs());
        for id in codexs.own.keys().chain(codexs.asked.iter().filter(|id| !codexs.own.contains_key(*id))) {
            let of_project = codexs.asked.contains(id).then(|| if codexs.own.contains_key(id) { Of::TurnedOff } else { Of::NotTheirs });
            let market = market(id);
            let versions = market.as_ref().map(|market| self.folders(&home.join("plugins/cache").join(market).join(named(id).0))).unwrap_or_default();
            let folder = versions.into_iter().max_by_key(|version| numbers(version));
            let place = if codexs.own.contains_key(id) || folder.is_some() { Place::Everywhere } else { Place::Project };
            let found = Found { provider: Provider::Codex, place, id: id.clone(), version: folder.as_deref().map(file_name).unwrap_or_default(), folder, from: market, manifest: None };
            self.add(found, false, |files| {
                if of_project.is_none() && codexs.own.get(id) != Some(&true) || codexs.off_here.contains(id) {
                    return State::Off.into();
                }
                let named = |hook: &Hook| Some(CodexHook { key: format!("{id}{}", hook_key(hook)?), command: hook.entry["command"].as_str()?.into() });
                let hooks: Vec<CodexHook> = files.iter().flat_map(|files| &files.parts.hooks).filter_map(named).collect();
                let on = if files.is_some_and(|files| files.parts.unread.is_empty()) { State::On } else { State::Installed };
                let stands = from.stands(Provider::Codex, id, of_project, files, on);
                match stands {
                    Stands { waits: Some(waits), .. } => Stands { waits: Some(Waits { hooks, ..waits }), ..stands },
                    Stands { state: State::On | State::Installed, .. } if hooks.iter().any(|hook| !approved.contains(&&hook.key)) => {
                        let given_for = if of_project.is_some() { For::ThisProject } else { For::Everywhere };
                        let yes = from.yeses.to(given_for, Provider::Codex, id, files, of_project == Some(Of::TurnedOff));
                        Stands { state: State::NeedsYes(reason(Why::Hooks, yes.is_some())), waits: Some(Waits { why: Why::Hooks, yes, hooks }), given: stands.given }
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
                self.add(Found::at(Provider::Antigravity, place, id.clone(), folder, manifest), false, |files| match place {
                    _ if starts_off => State::Off.into(),
                    Place::Project => {
                        let stands = from.stands(Provider::Antigravity, &id, Some(Of::NotTheirs), files, State::Installed);
                        Stands { state: State::Installed, waits: stands.waits.map(|waits| Waits { why: Why::Unheld, ..waits }), given: stands.given }
                    }
                    _ => State::Installed.into(),
                });
            }
        }
    }

    /// Grok has plugins of its own and loads those that Claude installed, by name: its own copy
    /// goes first. Both of its lists can hold a name or `<scope>/<hash>/<name>`, and off wins.
    /// FOUND with grok 1.0.116 (2026-12-25): it follows Claude's on and off as the person's own
    /// settings have it, not as the project's do, unless `enabled` has the name. One that waits for
    /// a yes in Claude Code does here too.
    fn groks(&mut self, claudes: Vec<Installed>) -> Option<GrokLists> {
        let home = self.from.grok.clone()?;
        let config = self.readable(&home.join("config.toml"), true);
        let unknown = config.is_none();
        let config = config.unwrap_or_default();
        let lists = GrokLists(config);
        let is_on = |name: &str, else_on: bool| lists.is_on(name, else_on);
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
                self.add(found, false, |_| state.into());
            }
        }
        for claudes in claudes.into_iter().filter(|claudes| !names.iter().any(|name| *name == named(&claudes.found.id).0)) {
            let name = named(&claudes.found.id).0;
            let state = if unknown || claudes.on == State::Installed && is_on(name, true) { State::Installed } else { if_on(is_on(name, claudes.on == State::On)) };
            let claudes_own = self.read.plugins.iter().filter(|listed| listed.place == Place::Everywhere).filter_map(|listed| listed.by(Provider::Claude)).find(|held| held.id == claudes.found.id);
            let stands = claudes_own.filter(|held| state != State::Off && held.is_held_back()).map(|held| Stands { state: held.state.clone(), waits: held.waits.clone(), given: None });
            self.add(Found { provider: Provider::Grok, ..claudes.found }, true, |_| stands.unwrap_or_else(|| state.into()));
        }
        Some(lists)
    }

    /// Grok reads these only in a folder that the person trusts in Grok.
    fn groks_of_the_project(&mut self, lists: &GrokLists) {
        let persons: Vec<PathBuf> = [&self.from.grok, &self.from.claude].into_iter().flatten().map(|home| home.join("plugins")).collect();
        for at in folders_of_the_repository(&self.from.dir) {
            let theirs = self.readable(&at.join(".grok/config.toml"), false);
            let turns_on = |id: &str| theirs.as_ref().is_none_or(|theirs| has(theirs, "enabled", id));
            let projects = [".grok/plugins", ".claude/plugins"].map(|kind| at.join(kind));
            for folder in projects.iter().filter(|at| !persons.iter().any(|own| same_file(at, own))).flat_map(|at| self.folders(at)).collect::<Vec<_>>() {
                let Some(manifest) = self.manifest(&folder, Provider::Grok) else { break };
                let id = manifest.name_in(&folder);
                let state = if lists.is_on(&id, turns_on(&id)) { State::NeedsYes("Grok uses it once you trust this folder in Grok itself".into()) } else { State::Off };
                self.add(Found::at(Provider::Grok, Place::Project, id, folder, manifest), false, |_| state.into());
            }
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

/// The two lists of plugins in Grok's own config.
struct GrokLists(Value);

fn has(config: &Value, list: &str, name: &str) -> bool {
    config["plugins"][list].as_array().into_iter().flatten().filter_map(Value::as_str).any(|entry| entry.rsplit('/').next() == Some(name))
}

impl GrokLists {
    fn is_on(&self, name: &str, else_on: bool) -> bool {
        !has(&self.0, "disabled", name) && (else_on || has(&self.0, "enabled", name))
    }
}
