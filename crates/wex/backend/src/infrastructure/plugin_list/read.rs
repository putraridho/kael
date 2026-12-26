//! Reading the plugins of all four providers, and Kael's own packs, into one list.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kael_approval::application::extension_hooks::trust::project_settings_trusted;
use kael_approval::application::extension_market::listing::{self, State as PackState};
use kael_approval::application::extensions::Places;
use kael_approval::infrastructure::claude_settings_file::local_settings_trusted;
use kael_shared::infrastructure::project_folders::in_main_repository;
use kael_shared::infrastructure::system_host::SystemHost;
use serde_json::Value;

use super::market::{as_installed, Entry, Markets, Told};
use super::parts::{self, Manifest};
use super::{Files, Held, Hook, Listed, Pack, Parts, State};
use crate::infrastructure::mcp_change::files::{own_file, same_file};
use crate::infrastructure::mcp_discovery::settings_files;
use crate::infrastructure::mcp_list::{shown_file, Place, Provider};
use crate::infrastructure::mcp_project_servers::{claude_home, folders_of_the_repository, plugins_of_the_project, real_dir, settings};

mod grok;

const GONE: &str = "its files are missing: install it again";
const NOT_HERE: &str = "this project turns it on, but you haven't installed it";
const TRUST: &str = "this project's settings turn it on: /hooks shows them, and /hooks trust lets them count";
const IN_SKILLS: &str = "this project brings it: Claude Code loads it in a folder that you trust there, and Kael's own turns go without it";
const NO_MARKET: &str = "Claude Code doesn't know the marketplace that it came from, so it loads nothing of it";
const NO_LIST: &str = "Claude Code can't read the marketplace that it came from, so it loads nothing of it";
const OUTSIDE: &str = "its marketplace names a folder outside of itself, so Claude Code loads nothing of it";
const TWICE: &str = "it is installed twice, and Claude Code takes the other copy";
const NOT_LISTED: &str = "its marketplace no longer has it, so Claude Code loads nothing of it";
const NO_MARKETS: &str = "your organization allows no plugin marketplace in Claude Code";
const SOME_MARKETS: &str = "Your organization limits which plugin marketplaces Claude Code takes. Kael doesn't check that, so a plugin that is installed may be off there";
const TAKEN: &str = "Claude Code has another plugin on with the same name, and takes that one";
/// The most plugins of one folder that are looked at.
const MOST: usize = 200;
/// How long the files of plugins are read: the screen waits for them, and a repository can bring
/// as many as it likes.
const PATIENCE: Duration = Duration::from_secs(1);

/// <https://code.claude.com/docs/en/settings.md>
const MANAGED: &str = if cfg!(target_os = "macos") {
    "/Library/Application Support/ClaudeCode/managed-settings.json"
} else if cfg!(windows) {
    r"C:\Program Files\ClaudeCode\managed-settings.json"
} else {
    "/etc/claude-code/managed-settings.json"
};

/// What the settings hold.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    pub plugins: Vec<Listed>,
    /// The settings files that cannot be read, each in a few words.
    pub unread: Vec<String>,
    /// What is not in the list, each in a sentence.
    pub left_out: Vec<String>,
}

/// Where the plugins are looked for.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    pub dir: PathBuf,
    pub home: Option<PathBuf>,
    /// The folders of the providers' own settings.
    pub claude: Option<PathBuf>,
    /// What an organization sets for Claude Code: nothing else goes before it.
    pub claude_managed: Option<PathBuf>,
    /// Where Claude Code keeps plugins, when that is not `plugins` in its own folder.
    pub claude_plugins: Option<PathBuf>,
    pub codex: Option<PathBuf>,
    pub grok: Option<PathBuf>,
    /// The folder with what an organization sets for Grok on this computer.
    pub grok_system: Option<PathBuf>,
    /// Grok asks for no trust in a folder.
    pub grok_trusts_all: bool,
    /// Kael's.
    pub kael: Option<PathBuf>,
    /// Whether the person said yes to the project's shared Claude settings, and whether the local
    /// ones are theirs.
    pub shared_counts: bool,
    pub local_counts: bool,
}

impl Sources {
    pub fn of_the_person(dir: &Path, home: Option<&Path>) -> Self {
        Self::with(dir, home, |name| std::env::var(name).ok())
    }

    pub(super) fn with(dir: &Path, home: Option<&Path>, variable: impl Fn(&str) -> Option<String>) -> Self {
        let folder = |provider| own_file(provider)?.parent().map(Path::to_path_buf);
        let [shared, local] = settings_files(dir);
        Self {
            dir: dir.into(),
            home: home.map(Path::to_path_buf),
            claude: claude_home(),
            claude_managed: Some(PathBuf::from(MANAGED)),
            claude_plugins: variable("CLAUDE_CODE_PLUGIN_CACHE_DIR").filter(|dir| !dir.is_empty()).map(PathBuf::from),
            grok_trusts_all: variable("GROK_FOLDER_TRUST").is_some_and(|trust| matches!(trust.as_str(), "0" | "false")),
            grok_system: Some("/etc/grok".into()),
            codex: folder(Provider::Codex),
            grok: folder(Provider::Grok),
            kael: Places::from_env(dir).user,
            shared_counts: shared.exists() && project_settings_trusted(dir),
            local_counts: local.exists() && local_settings_trusted(&SystemHost, dir),
        }
    }
}

impl Sources {
    /// The files of [`Self::claude_managed`], those of its folder after the main one.
    /// <https://code.claude.com/docs/en/settings.md>
    fn managed_by_claude(&self) -> Vec<PathBuf> {
        let Some(main) = &self.claude_managed else { return Vec::new() };
        let folder = main.with_extension("d");
        let mut more: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|file| file.extension().is_some_and(|ext| ext == "json") && !file_name(file).starts_with('.')).collect();
        more.sort();
        std::iter::once(main.clone()).chain(more).collect()
    }

    fn plugins_of_claude(&self) -> Option<PathBuf> {
        self.claude_plugins.clone().or_else(|| Some(self.claude.as_ref()?.join("plugins")))
    }
}

/// The list while it is put together.
struct Reading<'a> {
    from: &'a Sources,
    read: Read,
    end: Instant,
    markets: Markets,
    /// The marketplaces that settings of Claude Code's name: it gets one that it doesn't know yet.
    named_markets: Vec<String>,
    /// The plugins that each one of Claude Code's needs, and whether of some version.
    needs: Vec<(String, Vec<(String, bool)>)>,
}

/// Every plugin of the person and of the project.
pub fn read(from: &Sources) -> Read {
    read_until(from, Instant::now() + PATIENCE)
}

pub(super) fn read_until(from: &Sources, end: Instant) -> Read {
    let markets = from.plugins_of_claude().map(|plugins| Markets::of(&plugins)).unwrap_or_default();
    let mut reading = Reading { from, read: Read::default(), end, markets, named_markets: Vec::new(), needs: Vec::new() };
    reading.claudes();
    reading.codexs();
    reading.kaels();
    reading.antigravitys();
    reading.groks();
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
    /// Nobody can look into its folder.
    is_closed: bool,
    is_from_here: bool,
}

impl Found {
    /// One that is only a folder.
    fn at(provider: Provider, place: Place, id: String, folder: PathBuf, manifest: Manifest) -> Self {
        Self { provider, place, id, folder: Some(folder), version: String::new(), from: None, manifest: Some(manifest), is_closed: false, is_from_here: false }
    }
}

/// Which marketplaces an organization's settings let Claude Code take plugins from.
/// <https://code.claude.com/docs/en/settings.md>
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Allowed {
    All,
    Some,
    None,
}

impl Allowed {
    fn of(settings: &Value) -> Self {
        let blocks = settings["blockedMarketplaces"].as_array().is_some_and(|list| !list.is_empty());
        match settings["strictKnownMarketplaces"].as_array() {
            Some(list) if list.is_empty() => Self::None,
            Some(_) => Self::Some,
            None if blocks => Self::Some,
            None => Self::All,
        }
    }
}

/// What Claude Code makes of a plugin, by its marketplace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Loads,
    /// Nobody can tell from its files.
    Unsure,
    /// It loads nothing of it, for this reason.
    LoadsNothing(&'static str),
}

/// What a settings file switches on and off.
type Switches = BTreeMap<String, bool>;

/// Those of Claude Code. Only `true` turns a plugin on: one with the versions it may have is off.
/// FOUND with claude 2.1.358 (2026-12-25).
fn switches(settings: &Value) -> Switches {
    settings["enabledPlugins"].as_object().into_iter().flatten().filter(|(_, on)| !on.is_null()).map(|(id, on)| (id.clone(), *on == true)).collect()
}

/// How the plugin `id` stands because of those that it needs; `None` when they are all on. `has` are
/// the ids of those that are on and of those that are installed, and `names` their names.
fn by_its_needs(id: &str, needs: &[(String, bool)], has: &[BTreeSet<String>; 2], names: &[BTreeSet<String>; 2]) -> Option<State> {
    const MOST_NAMED: usize = 5;
    let market = market(id).unwrap_or_default();
    let is = |needed: &str, at: usize| has[at].contains(needed) || has[at].contains(&format!("{needed}@{market}")) || market == "skills-dir" && names[at].contains(needed);
    let missing: Vec<&str> = needs.iter().map(|(needed, _)| needed.as_str()).filter(|needed| !is(needed, 0) && !is(needed, 1)).collect();
    if !missing.is_empty() {
        let more = if missing.len() > MOST_NAMED { format!(" and {} more", missing.len() - MOST_NAMED) } else { String::new() };
        return Some(State::Broken(format!("Claude Code loads it only once you have on what it needs: {}{more}", missing[..missing.len().min(MOST_NAMED)].join(", "))));
    }
    (!needs.iter().all(|(needed, has_a_version)| !has_a_version && is(needed, 0))).then_some(State::Installed)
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

/// Those of the `installs` of a plugin that count in `dir`: the ones for every project, and the
/// nearest of those for one. That is an install for the folder, for one above it in its
/// repository, or, in a worktree, for the main one: a yes holds in all of these. They stay in their
/// order, since Claude Code takes the first.
/// FOUND with claude 2.1.358 (2026-12-25).
fn counting<'a>(installs: &'a Value, dir: &Path) -> Vec<&'a Value> {
    let above = folders_of_the_repository(dir);
    let main: Vec<PathBuf> = above.iter().filter_map(|folder| in_main_repository(folder)).collect();
    let folders: Vec<PathBuf> = above.into_iter().chain(main).collect();
    let far = |install: &Value| {
        let project = real_dir(Path::new(install["projectPath"].as_str()?));
        folders.iter().position(|folder| *folder == project)
    };
    let (projects, everywhere): (Vec<_>, Vec<_>) = installs.as_array().into_iter().flatten().partition(|install| install["projectPath"].is_string());
    let nearest = projects.into_iter().filter_map(|install| Some((far(install)?, install))).min_by_key(|(far, _)| *far).map(|(_, install)| install);
    installs.as_array().into_iter().flatten().filter(|install| everywhere.contains(install) || nearest == Some(*install)).collect()
}

/// The numbers of a version, whether it is no early one, what makes it an early one, and the build.
type Version<'a> = ([u64; 3], bool, Vec<(bool, u64, &'a str)>, &'a str);

/// `1.2.0-beta.3+7`, by the rules of <https://semver.org>.
fn semver(text: &str) -> Option<Version<'_>> {
    let number = |text: &str| (text == "0" || !text.starts_with('0')).then(|| text.parse::<u64>().ok()).flatten();
    let (text, build) = text.split_once('+').unwrap_or((text, ""));
    let (numbers, early) = text.split_once('-').map_or((text, None), |(numbers, early)| (numbers, Some(early)));
    let numbers: Vec<u64> = numbers.split('.').map(number).collect::<Option<_>>()?;
    let word = |part| number(part).map_or((true, 0, part), |number| (false, number, ""));
    Some((numbers.try_into().ok()?, early.is_none(), early.into_iter().flat_map(|early| early.split('.')).map(word).collect(), build))
}

/// Which of two copies Codex takes, the greater one: `local`, then the higher version, and what is
/// no version by its letters.
/// FOUND with codex 0.180.0 (2026-12-25).
fn by_codex(a: &str, b: &str) -> std::cmp::Ordering {
    const LOCAL: &str = "local";
    match (semver(a), semver(b)) {
        _ if a == LOCAL || b == LOCAL => (a == LOCAL).cmp(&(b == LOCAL)),
        (Some(a), Some(b)) => a.cmp(&b),
        _ => a.cmp(b),
    }
}

fn if_on(on: bool) -> State {
    if on { State::On } else { State::Off }
}

impl Reading<'_> {
    fn note_file(&mut self, file: &Path, what: &str) {
        let shown = shown_file(file, &self.from.dir, self.from.home.as_deref());
        self.read.unread.push(what.replacen(&file.display().to_string(), &shown, 1));
    }

    /// The folders in `folder`, by name, with hidden ones: Codex and Grok take a plugin there too.
    /// FOUND with codex 0.180.0 and grok 1.0.116 (2026-12-25). `None` when there is no time
    /// to look, or it can't be read, which is noted.
    fn folders(&mut self, folder: &Path) -> Option<Vec<PathBuf>> {
        if !self.has_time() {
            return None;
        }
        let entries = match std::fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(why) if parts::is_missing(&why) => return Some(Vec::new()),
            Err(_) => {
                self.note_file(folder, &format!("{} can't be read", folder.display()));
                return None;
            }
        };
        let mut found: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect();
        found.sort();
        if found.len() > MOST {
            self.note_file(folder, &format!("{} holds more than {MOST} plugins", folder.display()));
            found.truncate(MOST);
        }
        Some(found)
    }

    /// What a settings file holds; `None` when it cannot be read, which is noted.
    fn readable(&mut self, file: &Path, own: bool) -> Option<Value> {
        let read = settings(file, own).map_err(|why| self.note_file(file, &why));
        read.ok().map(Option::unwrap_or_default)
    }

    fn settings(&mut self, file: &Path, own: bool) -> Value {
        self.readable(file, own).unwrap_or_default()
    }

    fn name_markets(&mut self, settings: &Value) {
        self.named_markets.extend(settings["extraKnownMarketplaces"].as_object().into_iter().flatten().map(|(name, _)| name.clone()));
    }

    /// Whether there is time to read more; the first time there is none is noted.
    fn has_time(&mut self) -> bool {
        const LATE: &str = "reading all plugins takes too long";
        let has = Instant::now() < self.end;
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
    fn add(&mut self, found: Found, through_claude: bool, state: impl FnOnce(&Parts) -> State) {
        let folder = found.folder.filter(|folder| found.is_closed || folder.is_dir());
        let known = found.manifest.or_else(|| self.manifest(folder.as_deref().filter(|_| !found.is_closed)?, found.provider));
        let refused = known.as_ref().filter(|_| folder.is_some()).and_then(|manifest| manifest.refused_by(found.provider));
        let is_read = known.is_some() && self.has_time();
        let manifest = known.unwrap_or_default();
        let files = folder.map(|folder| {
            let parts = if is_read {
                parts::of(&folder, &manifest, found.provider)
            } else {
                Parts { unread: vec!["its files".into()], ..Parts::default() }
            };
            Files { parts, folder }
        });
        let state = match state(files.as_ref().map_or(&Parts::default(), |files| &files.parts)) {
            State::On | State::Installed if files.is_none() => State::Broken(GONE.into()),
            State::On if manifest.is_unsure => State::Installed,
            State::On | State::Installed | State::NeedsYes(_) if refused.is_some() => State::Broken(refused.unwrap_or_default().into()),
            state => state,
        };
        let held = Held {
            provider: found.provider,
            state,
            version: if matches!(found.version.as_str(), "" | "unknown" | "local") { manifest.version.clone() } else { found.version },
            without: files.as_ref().map(|files| without(found.provider, files, &manifest, self.end)).unwrap_or_default(),
            id: found.id,
            from: found.from,
            files,
            through_claude,
            is_from_here: found.is_from_here,
        };
        if held.provider == Provider::Claude && !manifest.needs().is_empty() {
            self.needs.push((held.id.clone(), manifest.needs()));
        }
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

    /// `found`, installed as `install` says, with what its marketplace says of it, in the folder
    /// that Claude Code loads it from.
    fn with_its_entry(&mut self, mut found: Found, install: &Value) -> (Found, Fate) {
        let told = self.markets.entry(&found.id);
        found.is_from_here = found.from.as_deref().is_some_and(|market| self.markets.is_here(market));
        let is_named = found.from.as_ref().is_some_and(|market| self.named_markets.contains(market));
        let (entry, fate) = match told {
            Told::Entry(entry) => (Some(entry), Fate::Loads),
            Told::NoMarket if !is_named => (None, Fate::LoadsNothing(NO_MARKET)),
            Told::NoList => (None, Fate::LoadsNothing(NO_LIST)),
            Told::Outside => (None, Fate::LoadsNothing(OUTSIDE)),
            Told::NotListed => (None, Fate::LoadsNothing(NOT_LISTED)),
            Told::NoMarket | Told::Unknown => (None, Fate::Unsure),
        };
        let entry = entry.map(|Entry { whole, in_place }| match in_place {
            Some(folder) => {
                (found.folder, found.version) = (Some(folder), String::new());
                whole
            }
            None => as_installed(whole, install, found.folder.as_deref()),
        });
        if let Some(folder) = found.folder.as_deref().filter(|folder| folder.is_dir()) {
            found.manifest = self.manifest(folder, found.provider).map(|manifest| if matches!(fate, Fate::LoadsNothing(_)) { manifest } else { manifest.with(entry.as_ref()) });
        }
        (found, fate)
    }

    /// Claude Code keeps what it installed in one file and what is on in its settings, where
    /// those of the project win once they count. What is on in a marketplace that is a folder of
    /// this computer needs no install.
    fn claudes(&mut self) {
        let (Some(home), Some(plugins)) = (self.from.claude.clone(), self.from.plugins_of_claude()) else { return };
        let readable = self.readable(&home.join("settings.json"), true);
        let own = switches(readable.as_ref().unwrap_or(&Value::Null));
        self.name_markets(readable.as_ref().unwrap_or(&Value::Null));
        let (mut on, mut asked) = (own, Switches::new());
        for (file, counts) in settings_files(&self.from.dir).into_iter().zip([self.from.shared_counts, self.from.local_counts]) {
            if same_file(&file, &home.join("settings.json")) {
                continue;
            }
            let text = self.settings(&file, false);
            let theirs = switches(&text);
            asked.extend(theirs.clone());
            if counts {
                on.extend(theirs);
                self.name_markets(&text);
            }
        }
        let mut allowed = Allowed::All;
        for file in self.from.managed_by_claude() {
            let text = self.settings(&file, true);
            let managed = switches(&text);
            asked.retain(|id, _| !managed.contains_key(id));
            on.extend(managed);
            allowed = allowed.max(Allowed::of(&text));
            self.name_markets(&text);
        }
        if allowed == Allowed::Some {
            self.read.left_out.push(SOME_MARKETS.into());
        }
        let is = |switches: &Switches, id: &str| switches.get(id) == Some(&true);
        let stands = |id: &str, else_on: bool| match on.get(id) {
            Some(true) => State::On,
            _ if is(&asked, id) => State::NeedsYes(TRUST.into()),
            Some(false) => State::Off,
            None if readable.is_none() => State::Installed,
            None => if_on(else_on),
        };
        let from_a_market = |state: State, fate: Fate| match (state, allowed, fate) {
            (State::On, Allowed::None, _) => State::Broken(NO_MARKETS.into()),
            (State::On, _, Fate::LoadsNothing(why)) => State::Broken(why.into()),
            (State::On, Allowed::Some, _) | (State::On, _, Fate::Unsure) => State::Installed,
            (state, ..) => state,
        };
        let list = self.settings(&plugins.join("installed_plugins.json"), true);
        let mut known: Vec<String> = Vec::new();
        for (id, installs) in list["plugins"].as_object().into_iter().flatten() {
            let mut seen: Vec<(bool, &Value)> = Vec::new();
            for install in counting(installs, &self.from.dir) {
                let which = (install["projectPath"].is_string(), &install["installPath"]);
                if seen.contains(&which) {
                    continue;
                }
                seen.push(which);
                let (found, fate) = self.with_its_entry(Found {
                    provider: Provider::Claude,
                    place: if install["projectPath"].is_string() { Place::Project } else { Place::Everywhere },
                    id: id.clone(),
                    folder: install["installPath"].as_str().map(PathBuf::from),
                    version: install["version"].as_str().unwrap_or_default().into(),
                    from: market(id),
                    manifest: None,
                    is_closed: false,
                    is_from_here: false,
                }, install);
                let is_second = seen.len() > 1;
                self.add(found, false, |_| match from_a_market(stands(id, false), fate) {
                    State::On if is_second => State::Unused(TWICE.into()),
                    state => state,
                });
                known.push(id.clone());
            }
        }
        let wanted: Vec<String> = asked.iter().chain(&on).filter(|(_, on)| **on).map(|(id, _)| id.clone()).collect();
        for id in wanted {
            let has_a_market = market(&id).is_some_and(|market| !["skills-dir", "inline", "synced"].contains(&market.as_str()));
            if known.contains(&id) || !has_a_market {
                continue;
            }
            let is_the_projects = is(&asked, &id);
            let place = if is_the_projects { Place::Project } else { Place::Everywhere };
            let (found, fate) = self.with_its_entry(Found { provider: Provider::Claude, place, id: id.clone(), folder: None, version: String::new(), from: market(&id), manifest: None, is_closed: false, is_from_here: false }, &Value::Null);
            let state = match from_a_market(stands(&id, false), if is_the_projects { Fate::Loads } else { fate }) {
                State::On if found.folder.is_none() && is_the_projects => State::Broken(NOT_HERE.into()),
                State::On if found.folder.is_none() => State::Broken("it is on, but its files aren't here: Claude Code gets them when it starts, or install it again".into()),
                state => state,
            };
            self.add(found, false, |_| state);
            known.push(id);
        }
        self.claudes_in_skills(&home, stands);
        self.leave_out_the_needy();
        let synced = plugins_of_claude_ai(&home);
        if synced > 0 {
            self.read.left_out.push(format!("{synced} of your plugins from claude.ai {} not in this list. See {} in Claude Code: /plugin", if synced == 1 { "is" } else { "are" }, if synced == 1 { "it" } else { "them" }));
        }
    }

    /// Claude Code loads a plugin only with the ones on that it needs, and those need others in turn.
    /// One among the skills has no marketplace: a bare name is that of a plugin of any. Whether a
    /// version is the wanted one, Kael doesn't check.
    /// FOUND with claude 2.1.358 (2026-12-25).
    /// <https://code.claude.com/docs/en/plugins/dependencies.md>
    fn leave_out_the_needy(&mut self) {
        let needs = std::mem::take(&mut self.needs);
        loop {
            let claudes = || self.read.plugins.iter().filter_map(|listed| listed.by(Provider::Claude));
            let ids = |wanted: State| claudes().filter(|held| held.state == wanted).map(|held| held.id.clone()).collect::<BTreeSet<String>>();
            let has = [ids(State::On), ids(State::Installed)];
            let names = has.each_ref().map(|ids| ids.iter().map(|id| named(id).0.to_string()).collect::<BTreeSet<String>>());
            let mut changed = false;
            for (id, needs) in needs.iter().filter(|(id, _)| has.iter().any(|ids| ids.contains(id))) {
                let is_late = !self.has_time();
                let state = if is_late { Some(State::Installed) } else { by_its_needs(id, needs, &has, &names) };
                let its = self.read.plugins.iter_mut().flat_map(|listed| &mut listed.held).filter(|held| held.provider == Provider::Claude && held.id == *id);
                let its = its.filter(|held| state.as_ref().is_some_and(|state| held.state != *state) && matches!(held.state, State::On | State::Installed));
                for (held, state) in its.zip(std::iter::repeat(state.clone().unwrap_or(State::Installed))) {
                    (held.state, changed) = (state, !is_late);
                }
            }
            if !changed {
                return;
            }
        }
    }

    /// The plugins among Claude Code's skills: the person's, and those of the project, which it
    /// takes only from the very folder it runs in. An installed one of a name goes before those,
    /// and the person's before the project's. It takes no hidden folder there.
    /// FOUND with claude 2.1.358 (2026-12-25).
    /// <https://code.claude.com/docs/en/plugins/loading.md>
    fn claudes_in_skills(&mut self, home: &Path, stands: impl Fn(&str, bool) -> State) {
        let is_on = |held: &Held| held.provider == Provider::Claude && held.state == State::On;
        let mut taken: Vec<String> = self.read.plugins.iter().filter(|listed| listed.held.iter().any(is_on)).map(|listed| listed.name.clone()).collect();
        let theirs = (home.join("skills"), Place::Everywhere);
        let projects = (self.from.dir.join(".claude/skills"), Place::Project);
        for (at, place) in [theirs.clone(), projects] {
            if place == Place::Project && same_file(&at, &theirs.0) {
                continue;
            }
            for folder in self.folders(&at).unwrap_or_default().into_iter().filter(|folder| !file_name(folder).starts_with('.') && folder.join(".claude-plugin/plugin.json").is_file()) {
                let Some(manifest) = self.manifest(&folder, Provider::Claude) else { break };
                let name = manifest.name_in(&folder);
                let id = format!("{name}@skills-dir");
                let is_taken = !manifest.is_unsure && taken.contains(&name);
                let state = match stands(&id, !manifest.starts_off) {
                    State::On if !is_taken && manifest.refused_by(Provider::Claude).is_none() => {
                        taken.extend((!manifest.is_unsure).then_some(name));
                        if place == Place::Project { State::Unused(IN_SKILLS.into()) } else { State::On }
                    }
                    State::On if is_taken => State::Unused(TAKEN.into()),
                    state => state,
                };
                self.add(Found::at(Provider::Claude, place, id, folder, manifest), false, |_| state);
            }
        }
    }

    /// Codex names its plugins in its config and keeps a copy of each version it installed.
    /// The project's config counts too: Kael lets Codex read it in a folder that the person hasn't
    /// turned down.
    /// FOUND with codex 0.180.0 (2026-12-25): it asks nothing about a hook that is switched off.
    fn codexs(&mut self) {
        let Some(home) = self.from.codex.clone() else { return };
        let config = self.settings(&home.join("config.toml"), true);
        let is_settled = |state: &Value| state["trusted_hash"].is_string() || state["enabled"] == false;
        let settled: Vec<&String> = config["hooks"]["state"].as_object().into_iter().flatten().filter(|(_, state)| is_settled(state)).map(|(hook, _)| hook).collect();
        let no_hooks = ["hooks", "codex_hooks"].iter().any(|feature| config["features"][*feature] == false);
        let mut on: Switches = config["plugins"].as_object().into_iter().flatten().map(|(id, entry)| (id.clone(), entry["enabled"] != false)).collect();
        let own: Vec<String> = on.keys().cloned().collect();
        let said = |folder: &PathBuf| config["projects"][folder.display().to_string()]["trust_level"].as_str().map(|says| says == "trusted");
        if folders_of_the_repository(&self.from.dir).iter().find_map(said).unwrap_or(true) {
            on.extend(plugins_of_the_project(&self.from.dir, Some(&home)).into_iter().filter(|(id, on)| *on || own.contains(id)));
        }
        for (id, is_on) in &on {
            let from = market(id);
            let copies = from.as_ref().map(|market| home.join("plugins/cache").join(market).join(named(id).0));
            let versions = copies.as_ref().map_or(Some(Vec::new()), |copies| self.folders(copies));
            let is_closed = versions.is_none();
            let newest = versions.unwrap_or_default().into_iter().max_by(|a, b| by_codex(&file_name(a), &file_name(b)));
            let version = newest.as_deref().map(file_name).unwrap_or_default();
            let folder = newest.or(copies.filter(|_| is_closed));
            let place = if folder.is_some() || own.contains(id) { Place::Everywhere } else { Place::Project };
            let is_from_here = from.as_ref().is_some_and(|market| config["marketplaces"][market.as_str()]["source_type"] == "local");
            let found = Found { provider: Provider::Codex, place, id: id.clone(), version, folder, from, manifest: None, is_closed, is_from_here };
            let is_settled = |hook: &Hook| no_hooks || hook_key(hook).is_none_or(|key| settled.iter().any(|known| known.strip_prefix(id.as_str()) == Some(&key)));
            self.add(found, false, |holds| match () {
                () if !is_on => State::Off,
                () if config["features"]["plugins"] == false => State::Unused("your Codex settings turn off all plugins".into()),
                () if place == Place::Project => State::Broken(NOT_HERE.into()),
                () if holds.hooks.iter().all(is_settled) => if holds.unread.is_empty() { State::On } else { State::Installed },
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
            for folder in self.folders(&at).unwrap_or_default().into_iter().filter(|folder| ["plugin.json", ".antigravity-plugin/plugin.json"].iter().any(|file| folder.join(file).is_file())) {
                let Some(manifest) = self.manifest(&folder, Provider::Antigravity) else { break };
                let state = if manifest.starts_off { State::Off } else { State::Installed };
                self.add(Found::at(Provider::Antigravity, place, file_name(&folder), folder, manifest), false, |_| state);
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

/// How many plugins Claude Code has from the person's account at claude.ai.
/// <https://code.claude.com/docs/en/plugins/loading.md>
fn plugins_of_claude_ai(home: &Path) -> usize {
    let folders = std::fs::read_dir(home.join("plugins/synced")).into_iter().flatten().flatten();
    folders.filter(|entry| entry.path().is_dir() && !entry.file_name().to_string_lossy().starts_with('.')).take(MOST).count()
}

/// Whether no one can tell which tools `matcher` is for. One that would take long to read counts
/// as a pattern: a plugin can bring as many as it likes.
fn is_no_pattern(matcher: &str) -> bool {
    const MOST_BYTES: usize = 1 << 16;
    let is_plain = |c: char| c.is_alphanumeric() || "_-| ".contains(c);
    if matcher == "*" || matcher.chars().all(is_plain) || matcher.len() > 1000 {
        return false;
    }
    let read = regex::RegexBuilder::new(matcher).size_limit(MOST_BYTES).build();
    matches!(read, Err(why) if !matches!(why, regex::Error::CompiledTooBig(_)))
}

/// How Codex's config names a hook, after its plugin; `None` for one that Codex never
/// runs.
/// FOUND with codex 0.180.0 (2026-12-25): it knows these events, and leaves out a hook that asks
/// a model, runs nothing, or is for tools that no one can tell. The file is as the manifest names it, without `./`.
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
    let runs = hook.is_plain && hook.is_a_command() && hook.entry["command"].as_str().is_some_and(|command| !command.trim().is_empty());
    let has_a_matcher = !["Stop", "UserPromptSubmit"].contains(&hook.event.as_str());
    let (_, event) = KNOWN.iter().find(|(name, _)| runs && *name == hook.event && !(has_a_matcher && is_no_pattern(&hook.matcher)))?;
    Some(format!(":{}:{event}:{}:{}", hook.at.0, hook.at.1, hook.at.2))
}

/// The parts that `provider` leaves out of a plugin with these files.
///
/// FOUND with codex 0.180.0 (2026-12-25): it reads no agents, makes skills of the commands that
/// are not filled in, and doesn't fill in the plugin's folder in a server's command.
fn without(provider: Provider, files: &Files, manifest: &Manifest, end: Instant) -> Vec<String> {
    let holds = &files.parts;
    let mut left = Vec::new();
    if provider == Provider::Codex {
        let servers = holds.servers.iter().filter(|server| [&server.entry["command"], &server.entry["args"]].iter().any(|words| words.to_string().contains("PLUGIN_ROOT}"))).count();
        let hooks = holds.hooks.iter().filter(|hook| hook_key(hook).is_none()).count();
        let (commands, is_all) = parts::filled_in(&files.folder, manifest, end);
        let counts = [(holds.agents.len(), "agent"), (commands, "command"), (servers, "MCP server"), (hooks, "hook")];
        left.extend(counts.into_iter().filter(|(count, _)| *count > 0).map(|(count, kind)| format!("{count} {kind}{}", if count == 1 { "" } else { "s" })));
        left.extend((!is_all).then(|| "maybe more commands".to_string()));
    }
    left.extend(holds.others.iter().filter(|other| !other.by.contains(&provider)).map(|other| other.kind.to_string()));
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_with_needs_is_not_called_on_when_there_is_no_time_to_look_at_them() {
        let listed = |name: &str| {
            let held = Held { provider: Provider::Claude, state: State::On, id: format!("{name}@skills-dir"), version: String::new(), from: None, files: None, without: Vec::new(), through_claude: false, is_from_here: false };
            Listed { name: name.into(), place: Place::Everywhere, description: String::new(), held: vec![held], pack: None }
        };
        let states = |end: Instant| {
            let from = Sources::default();
            let read = Read { plugins: vec![listed("base"), listed("top")], ..Read::default() };
            let mut reading = Reading { from: &from, read, end, markets: Markets::default(), named_markets: Vec::new(), needs: vec![("top@skills-dir".into(), vec![("base".into(), false)])] };
            reading.leave_out_the_needy();
            (reading.read.plugins.iter().map(|listed| listed.held[0].state.clone()).collect::<Vec<_>>(), reading.read.unread.len())
        };
        assert_eq!(states(Instant::now() + PATIENCE), (vec![State::On, State::On], 0));
        assert_eq!(states(Instant::now()), (vec![State::On, State::Installed], 1));
    }
}
