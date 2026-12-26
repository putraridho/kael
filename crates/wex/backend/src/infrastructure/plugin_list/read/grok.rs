//! Reading the plugins of Grok, which also has those of Claude Code: one for each name.
//!
//! FOUND with grok 1.0.116 (2026-12-25), where its own guide says the same
//! (`~/.grok/docs/user-guide/09-plugins.md` and `08-skills.md`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kael_shared::domain::sha256;
use serde_json::Value;

use super::super::market::{by_name, Markets};
use super::super::copies::take_out_new_pythons;
use super::super::parts::Manifest;
use super::super::{is_alike, is_copy_in_use, Files, For, Held, State, Why};
use super::super::asked::Switches;
use super::{market, named, Found, Reading, Stands};
use crate::infrastructure::mcp_change::files::same_file;
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::mcp_project_servers::{folders_of_the_repository, real_dir, settings};

const TRUST: &str = "Grok uses it only in a folder that you trust in Grok";
const AWAY: &str = "Grok doesn't run a plugin outside your home folder by itself";
const NAME: &str = "Grok takes no plugin with this name, only one with small letters, digits and - in it";
const FIXED: &str = "something in it changed since your yes, but your organization sets which plugins are off in Grok, so Kael can't hold it back there";
const BY_THE_PROJECTS: &str = "this project has a plugin of the same name, and Grok takes that one here";

/// What Grok's settings say of all plugins.
struct Switchboard {
    /// The person's own; `None` when it can't be read.
    config: Option<Value>,
    /// Those of the project's folders: only what they turn off counts everywhere.
    projects: Vec<Value>,
    /// What Claude Code's settings of the person switch, by name: off under one marketplace is
    /// off. None of it counts once Grok has imported them, and `None` when it can't be read.
    claudes: Option<Switches>,
}

/// What is known of Grok once the person's own plugins are read.
pub(super) struct Groks {
    home: PathBuf,
    claude: Option<PathBuf>,
    folders: Vec<PathBuf>,
    board: Switchboard,
    /// The config of each of the project's folders that is not the person's.
    configs: Vec<Option<Value>>,
}

/// Whether Grok takes a plugin called `name`.
pub(in crate::infrastructure) fn is_a_name(name: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    name.len() <= 64 && name.starts_with(is_plain) && name.ends_with(is_plain) && name.chars().all(|c| is_plain(c) || c == '-')
}

/// A plugin that Grok could load: `scope`, its folder and its name are its full id.
struct Candidate {
    scope: &'static str,
    /// It is what is here of a marketplace of Claude Code's, and Claude Code's settings name it, on or
    /// off: that goes before one that Grok installed.
    /// FOUND with grok 1.0.116 (2026-12-26, `grok inspect --json`).
    goes_first: bool,
    /// What Claude Code calls it, where it is Claude Code's: what is in a marketplace has the name of its
    /// manifest in Grok.
    in_claude: Option<String>,
    /// Claude Code's settings don't have it on, and Grok can load it all the same.
    is_off_in_claude: bool,
    /// It is in a marketplace of Claude Code's, whose settings don't name it: Grok takes it last.
    is_unnamed: bool,
    found: Found,
}

impl Candidate {
    fn name(&self) -> &str {
        named(&self.found.id).0
    }

    /// Whether Grok lists it at all: one that it doesn't leaves its name to another.
    fn counts(&self) -> bool {
        is_a_name(self.name()) && self.found.manifest.as_ref().is_none_or(|manifest| manifest.refused_by(Provider::Grok).is_none())
    }

    /// Its id in Claude Code, where that names it otherwise.
    fn is_called_otherwise(&self) -> Option<&str> {
        self.in_claude.as_deref().filter(|id| named(id).0 != self.name())
    }

    /// Whether it has a name that is in none of `names`, where it then is.
    fn is_the_first(&self, names: &mut Vec<String>) -> bool {
        let is_first = !names.iter().any(|name| name == self.name());
        if is_first && self.counts() {
            names.push(self.name().into());
        }
        is_first
    }

    /// Whether `list` of `config` has the full id of it: `<scope>/<hash of the folder>/<name>`.
    fn is_in(&self, config: &Value, list: &str) -> bool {
        let folder = real_dir(self.found.folder.as_deref().unwrap_or(Path::new(""))).display().to_string();
        has(config, list, &format!("{}/{}/{}", self.scope, &sha256::hex(folder.as_bytes())[..8], self.name()))
    }
}

/// Whether `list` of the plugins in `config` has `name`.
fn has(config: &Value, list: &str, name: &str) -> bool {
    config["plugins"][list].as_array().is_some_and(|names| names.iter().any(|known| known == name))
}

impl Switchboard {
    /// How `one` stands: off wins, a name goes before what Claude Code has, and that before a full
    /// id. `starts_on` when nothing says anything.
    fn stands(&self, one: &Candidate, on_by_project: bool, starts_on: bool) -> State {
        let name = one.name();
        let known = self.config.iter().chain(&self.projects);
        if known.clone().any(|config| has(config, "disabled", name) || one.is_in(config, "disabled")) {
            return State::Off;
        }
        let Some(config) = &self.config else { return State::Installed };
        let is_on = self.is_on(one, config, on_by_project, starts_on);
        if is_on == State::On && !is_a_name(name) { State::Broken(NAME.into()) } else { is_on }
    }

    fn is_on(&self, one: &Candidate, config: &Value, on_by_project: bool, starts_on: bool) -> State {
        let name = one.name();
        let by_claude = self.claudes.as_ref().map(|claudes| claudes.get(name).copied());
        match by_claude {
            _ if has(config, "enabled", name) => State::On,
            Some(Some(false)) => State::Off,
            Some(Some(true)) => State::On,
            _ if on_by_project || starts_on || one.is_in(config, "enabled") => State::On,
            None => State::Installed,
            Some(None) => State::Off,
        }
    }
}

/// Whether Grok takes `folder` for a plugin.
fn is_plugin(folder: &Path) -> bool {
    ["plugin.json", ".grok-plugin/plugin.json", ".claude-plugin/plugin.json", ".cursor-plugin/plugin.json", "skills", "commands", "agents", "hooks/hooks.json", ".mcp.json", ".lsp.json"].iter().any(|part| folder.join(part).exists())
}

/// A path of `[plugins] paths`, with the home folder and the variables in it.
fn expanded(path: &str, home: Option<&Path>) -> Option<PathBuf> {
    let set = |name: &str| if name == "HOME" { home.map(|home| home.display().to_string()) } else { std::env::var(name).ok() };
    let words = path.split('/').enumerate().map(|(at, word)| match word.strip_prefix('$') {
        _ if at == 0 && word == "~" => set("HOME"),
        Some(name) => set(name.trim_start_matches('{').trim_end_matches('}')),
        None => Some(word.to_string()),
    });
    Some(PathBuf::from(words.collect::<Option<Vec<_>>>()?.join("/")))
}

impl Stands {
    /// With the truth of it where an organization keeps Kael from holding it back.
    fn unless(self, is_fixed: bool) -> Self {
        if is_fixed && self.waits.is_some() { Self { state: State::NeedsYes(FIXED.into()), ..self } } else { self }
    }
}

impl Reading<'_> {
    /// The person's own, and those that Claude Code has. One that they added in Kael waits again once
    /// it changes: Grok can update it by itself. Of two that Claude Code has under one name
    /// Grok takes one, now this one and now that. One that isn't as the person said yes to it for
    /// Claude Code waits for a yes of its own.
    pub(super) fn groks(&mut self) -> Option<Groks> {
        let home = self.from.grok.clone()?;
        let claude = self.from.home.as_ref().map(|home| home.join(".claude"));
        let folders = folders_of_the_repository(&self.from.dir);
        let config = self.settings_of_grok(&home);
        let projects = folders.iter().map(|at| at.join(".grok/config.toml")).filter(|file| !same_file(file, &home.join("config.toml"))).collect::<Vec<_>>();
        let projects: Vec<Option<Value>> = projects.iter().map(|file| self.readable(file, false)).collect();
        let imported = config.as_ref().is_some_and(|config| config["claude_compat"]["imported"] == true);
        let claudes = claude.as_deref().filter(|_| !imported).map_or(Some(Switches::new()), |claude| self.claudes_by_name(claude));
        let board = Switchboard { config, projects: projects.iter().flatten().cloned().collect(), claudes };

        let is_fixed = board.config.as_ref().is_some_and(|config| config["plugins"]["is_fixed"] == true);
        let put_there = [Some(&home), claude.as_ref()].into_iter().flatten().flat_map(|home| self.in_folder(&home.join("plugins"), "user", Place::Everywhere)).collect::<Vec<_>>();
        let mut names: Vec<String> = Vec::new();
        self.add_own(put_there, &mut names, &board, is_fixed);
        let mut installed = self.installed_by_grok(&home);
        installed.retain(|own| !names.iter().any(|name| name == own.name()));
        let mut claudes = claude.as_deref().map(|claude| self.of_claude(claude, &installed)).unwrap_or_default();
        claudes.retain(|one| !names.iter().any(|name| name == one.name()));
        let its_own = |one: &Candidate| installed.iter().find(|own| own.counts() && own.name() == one.name());
        claudes.retain(|one| its_own(one).is_none() || one.goes_first && one.counts());
        let beside: Vec<Option<(String, PathBuf)>> = claudes.iter().map(|one| its_own(one).and_then(|own| Some((own.found.id.clone(), own.found.folder.clone()?)))).collect();
        installed.retain(|own| !claudes.iter().any(|one| one.name() == own.name()));
        self.add_own(installed, &mut names, &board, is_fixed);
        for (one, beside) in claudes.iter().zip(&beside) {
            let is_one_of_two = claudes.iter().any(|other| other.name() == one.name() && other.in_claude != one.in_claude);
            let state = match board.stands(one, false, false) {
                State::On if is_one_of_two => State::Installed,
                state => state,
            };
            if state == State::Off && one.is_unnamed {
                continue;
            }
            let is_another = state != State::Off && (self.is_not_the_one_of_the_yes(one) || beside.as_ref().is_some_and(|own| self.is_not_what_grok_installed(one, own)) || (is_one_of_two && one.is_off_in_claude || one.is_called_otherwise().is_some()) && self.takes_the_name_of_another(one));
            let is_unclear = self.is_unclear_in_claude(one);
            let (from, end) = (self.from, self.end_of_all);
            self.add(one.found.clone(), true, |mut files| {
                let stands = match from.stands(Provider::Grok, &one.found.id, None, files.as_deref_mut(), state.clone(), end) {
                    stands if !is_another || stands.given.is_some() || stands.waits.is_some() => stands,
                    _ => from.waits_again(Provider::Grok, &one.found.id, files, is_unclear, end),
                };
                let stands = match (one.in_claude.as_deref().filter(|id| one.is_called_otherwise().is_some() || is_one_of_two && !id.is_empty()), stands) {
                    (Some(id), Stands { state: State::NeedsYes(_), waits, given }) => Stands { state: State::NeedsYes(format!("Grok calls Claude Code's {id} by this name, and you haven't said yes to that one as it is now")), waits, given },
                    (_, stands) => stands,
                };
                stands.unless(is_fixed)
            });
        }
        names.extend(claudes.iter().filter(|one| one.counts()).map(|one| one.name().to_string()));
        for one in self.in_paths(board.config.as_ref(), None) {
            if one.is_the_first(&mut names) {
                let is_at_home = self.from.home.as_deref().zip(one.found.folder.as_deref()).is_some_and(|(home, folder)| real_dir(folder).starts_with(real_dir(home)));
                let state = match board.stands(&one, false, true) {
                    State::On if !is_at_home => State::Unused(AWAY.into()),
                    state => state,
                };
                self.add(one.found, false, |_| state.into());
            }
        }
        Some(Groks { home, claude, folders, board, configs: projects })
    }

    /// Those of the person's own that are the first of their name. One that they added in Kael waits again
    /// once it changes.
    fn add_own(&mut self, own: Vec<Candidate>, names: &mut Vec<String>, board: &Switchboard, is_fixed: bool) {
        for one in own {
            if one.is_the_first(names) {
                let state = board.stands(&one, false, false);
                let (from, end, id) = (self.from, self.end_of_all, one.found.id.clone());
                self.add(one.found, false, |files| match state {
                    State::Off => from.off(Provider::Grok, &id, files, end),
                    state => from.stands(Provider::Grok, &id, None, files, state, end).unless(is_fixed),
                });
            }
        }
    }

    /// Whether the person said yes to the plugin of that name that Grok installed, `own`, and not to this
    /// one of Claude Code's, which Grok takes in its place and which is another.
    fn is_not_what_grok_installed(&self, one: &Candidate, (id, own): &(String, PathBuf)) -> bool {
        let has_a_yes = |provider, id: &str| self.from.yeses.was_given(For::Everywhere, provider, id);
        has_a_yes(Provider::Grok, id) && !one.in_claude.as_ref().is_some_and(|id| has_a_yes(Provider::Claude, id)) && !one.found.folder.as_ref().is_some_and(|folder| is_copy_in_use(folder, own, Provider::Grok, self.end_of_all))
    }

    /// Whether the person said yes to another plugin of Claude Code's that has the name that Grok gives this
    /// one, and to this one never.
    fn takes_the_name_of_another(&self, one: &Candidate) -> bool {
        let Some(own) = &one.in_claude else { return false };
        !self.from.yeses.was_given(For::Everywhere, Provider::Claude, own) && self.from.yeses.ids(Provider::Claude).iter().any(|id| named(id).0 == one.name())
    }

    /// Whether Kael can't read all of what Claude Code has of it, which says nothing of a change.
    fn is_unclear_in_claude(&self, one: &Candidate) -> bool {
        let claudes = self.read.plugins.iter().filter_map(|listed| listed.by(Provider::Claude)).find(|held| one.in_claude.as_ref() == Some(&held.id));
        claudes.and_then(|held| held.waits.as_ref()).is_some_and(|waits| waits.why == Why::Unclear)
    }

    /// Whether the person said yes to this plugin of Claude Code's in Kael, but not to what is in
    /// this folder: the marketplace can be newer than Claude Code's own copy.
    fn is_not_the_one_of_the_yes(&self, one: &Candidate) -> bool {
        let Some(id) = one.in_claude.as_ref().filter(|id| self.from.yeses.was_given(For::Everywhere, Provider::Claude, id)) else { return false };
        let Some(folder) = &one.found.folder else { return false };
        let claudes = self.read.plugins.iter().filter_map(|listed| listed.by(Provider::Claude)).find(|held| held.id == *id);
        let is_that = |files: &Files| is_copy_in_use(folder, &files.folder, Provider::Claude, self.end_of_all);
        let has_its_yes = |held: &&Held| held.given.is_some() || held.state == State::Off && self.from.stands(Provider::Claude, &held.id, None, held.files.clone().as_mut(), State::On, self.end_of_all).given.is_some();
        !claudes.filter(has_its_yes).and_then(|held| held.files.as_ref()).is_some_and(|files| {
            is_that(files) || self.from.is_an_ais_copy(folder) && is_alike(folder, &files.folder, Provider::Claude, self.end_of_all) && {
                take_out_new_pythons(folder, &files.folder);
                is_that(files)
            }
        })
    }

    /// The person's config with what an organization sets around it: `managed_config.toml` where
    /// the config says nothing, `requirements.toml` in its place, for each word by itself. The
    /// person's own copy of the latter can't turn trust off. `None` when one can't be read.
    fn settings_of_grok(&mut self, home: &Path) -> Option<Value> {
        let system = self.from.grok_system.clone();
        let mut read = |folder: Option<&Path>, file: &str| folder.map_or(Some(Value::Null), |folder| self.readable(&folder.join(file), true));
        let own = read(Some(home), "config.toml");
        let below = [read(system.as_deref(), "managed_config.toml")?, read(Some(home), "managed_config.toml")?];
        let above = [read(Some(home), "requirements.toml")?, read(system.as_deref(), "requirements.toml")?];
        let own = own?;
        let is_signed = home.join("managed_config.sig.json").exists();
        let last = |layers: &[&Value], table: &str, word: &str| layers.iter().rev().map(|layer| &layer[table][word]).find(|value| !value.is_null()).cloned();
        let all = [&below[0], &below[1], &own, &above[0], &above[1]];
        Some(serde_json::json!({
            "plugins": {"enabled": last(&all, "plugins", "enabled"), "disabled": last(&all, "plugins", "disabled"), "paths": last(&all, "plugins", "paths"), "is_fixed": !above[1]["plugins"]["disabled"].is_null() || is_signed && !above[0]["plugins"]["disabled"].is_null()},
            "folder_trust": {"enabled": last(&[&below[0], &below[1], &own, &above[1]], "folder_trust", "enabled")},
            "claude_compat": own["claude_compat"],
        }))
    }

    /// Those that the repository brings, the nearest first. Each takes the place of the person's
    /// of its name, whether the folder is trusted or not.
    pub(super) fn groks_of_the_project(&mut self, known: &Groks) {
        let Groks { home, claude, folders, board, configs } = known;
        let Some(root) = folders.last() else { return };
        let trusts = self.settings(&home.join("trusted_folders.toml"), true);
        let all_trusted = self.from.grok_trusts_all || board.config.as_ref().is_some_and(|config| config["folder_trust"]["enabled"] == false);
        let is_trusted = all_trusted || self.from.home.as_deref().is_some_and(|home| same_file(home, root)) || trusts["folders"][root.display().to_string()]["trusted"] == true;
        let persons: Vec<PathBuf> = [Some(home), claude.as_ref()].into_iter().flatten().map(|home| home.join("plugins")).collect();
        let (mut names, mut theirs): (Vec<String>, Vec<Candidate>) = Default::default();
        for at in folders.iter().flat_map(|at| [".grok/plugins", ".claude/plugins"].map(|kind| at.join(kind))) {
            if persons.iter().any(|own| same_file(&at, own)) {
                continue;
            }
            theirs.extend(self.in_folder(&at, "project", Place::Project));
        }
        if is_trusted {
            theirs.extend(self.in_markets_of_the_project(root));
        }
        for one in theirs {
            if one.is_the_first(&mut names) {
                let is_inside = one.found.from.is_none() && one.found.folder.as_deref().is_some_and(|folder| real_dir(folder).starts_with(root));
                let turns_on = |config: &Option<Value>| config.as_ref().is_none_or(|config| has(config, "enabled", one.name()) || one.is_in(config, "enabled"));
                let state = match board.stands(&one, is_inside && configs.iter().any(turns_on), false) {
                    State::On | State::Installed if !is_trusted => State::NeedsYes(TRUST.into()),
                    state => state,
                };
                self.add(one.found, false, |_| state.into());
            }
        }
        for listed in self.read.plugins.iter_mut().filter(|listed| names.contains(&listed.name)) {
            let is_the_projects = listed.place == Place::Project;
            for held in listed.held.iter_mut().filter(|held| held.provider == Provider::Grok && (held.through_claude || !is_the_projects) && held.state != State::Off) {
                held.state = State::Unused(BY_THE_PROJECTS.into());
            }
        }
        if is_trusted {
            for (at, config) in folders.iter().zip(configs) {
                for one in self.in_paths(config.as_ref(), Some(at)) {
                    if one.is_the_first(&mut names) {
                        let state = board.stands(&one, false, true);
                        self.add(one.found, false, |_| state.into());
                    }
                }
            }
        }
    }

    /// What Claude Code's settings in `claude` switch, by the name of the plugin. Grok goes by a
    /// plain yes or no.
    fn claudes_by_name(&mut self, claude: &Path) -> Option<Switches> {
        let file = claude.join("settings.json");
        let is_known = self.from.claude.as_deref().is_some_and(|own| same_file(own, claude));
        let read = if is_known { settings(&file, true).ok().map(Option::unwrap_or_default) } else { self.readable(&file, true) };
        let mut by_name = Switches::new();
        for (id, on) in read?["enabledPlugins"].as_object().into_iter().flatten().filter_map(|(id, on)| Some((id, on.as_bool()?))) {
            by_name.entry(named(id).0.into()).and_modify(|known| *known &= on).or_insert(on);
        }
        Some(by_name)
    }

    /// Those that Grok installed itself.
    fn installed_by_grok(&mut self, home: &Path) -> Vec<Candidate> {
        let mut own = Vec::new();
        let registry = self.settings(&home.join("installed-plugins/registry.json"), true);
        for repo in registry["repos"].as_object().into_iter().flat_map(|repos| repos.values()) {
            let root = repo["path"].as_str().map(PathBuf::from);
            for (name, plugin) in repo["plugins"].as_object().into_iter().flatten() {
                let below = plugin["subdir"].as_str().map_or_else(|| format!("plugins/{name}"), str::to_string);
                let nested = root.as_ref().map(|root| root.join(below)).filter(|folder| folder.is_dir());
                let folder = nested.or_else(|| root.clone());
                let manifest = folder.as_deref().filter(|folder| folder.is_dir()).and_then(|folder| self.manifest(folder, Provider::Grok));
                let found = Found {
                    provider: Provider::Grok,
                    place: Place::Everywhere,
                    id: manifest.as_ref().zip(folder.as_deref()).filter(|(manifest, _)| manifest.name.is_some()).map_or(name.clone(), |(manifest, folder)| manifest.name_in_grok(folder)),
                    folder,
                    version: plugin["version"].as_str().unwrap_or_default().into(),
                    from: repo["marketplace"]["source_display_name"].as_str().map(str::to_string),
                    manifest,
                    is_closed: false,
                    is_from_here: false,
                };
                own.push(Candidate { scope: "user", goes_first: false, in_claude: None, is_off_in_claude: false, is_unnamed: false, found });
            }
        }
        own
    }

    /// The plugins that are folders in `at`.
    fn in_folder(&mut self, at: &Path, scope: &'static str, place: Place) -> Vec<Candidate> {
        let mut found = Vec::new();
        for folder in self.folders(at).unwrap_or_default().into_iter().filter(|folder| is_plugin(folder)) {
            let Some(manifest) = self.manifest(&folder, Provider::Grok) else { break };
            found.push(Candidate { scope, goes_first: false, in_claude: None, is_off_in_claude: false, is_unnamed: false, found: Found::at(Provider::Grok, place, manifest.name_in_grok(&folder), folder, manifest) });
        }
        found
    }

    /// The plugins that `config` names by their folders: in one of the project's, `at` its folder.
    fn in_paths(&mut self, config: Option<&Value>, at: Option<&Path>) -> Vec<Candidate> {
        let paths = config.and_then(|config| config["plugins"]["paths"].as_array()).into_iter().flatten().filter_map(Value::as_str);
        let folders = paths.filter_map(|path| expanded(path, self.from.home.as_deref())).map(|path| at.map_or(path.clone(), |at| at.join(&path)));
        let mut found = Vec::new();
        for folder in folders.filter(|folder| is_plugin(folder)).collect::<Vec<_>>() {
            let Some(manifest) = self.manifest(&folder, Provider::Grok) else { break };
            let place = if at.is_some() { Place::Project } else { Place::Everywhere };
            found.push(Candidate { scope: "config", goes_first: false, in_claude: None, is_off_in_claude: false, is_unnamed: false, found: Found::at(Provider::Grok, place, manifest.name_in_grok(&folder), folder, manifest) });
        }
        found
    }

    /// Those that the Claude Code of `claude` installed, for everything or for this folder, and
    /// those that it has on. What is here of the marketplace counts before Claude Code's own copy,
    /// and of two installs the first. One that only the settings name, as off, is there when Grok
    /// `installed` one of its name itself, or has another of its name from there. What is in a marketplace has the name of its manifest: where that
    /// is another one than the marketplace's, Grok has Claude Code's own copy too, under the latter.
    /// FOUND with grok 1.0.116 (2026-12-26, `grok inspect --json`).
    fn of_claude(&mut self, claude: &Path, installed: &[Candidate]) -> Vec<Candidate> {
        let plugins = claude.join("plugins");
        let markets = Markets::of(&plugins);
        let read = |file: &Path| settings(file, true).ok().flatten().unwrap_or_default();
        let list = read(&plugins.join("installed_plugins.json"));
        let on = read(&claude.join("settings.json"));
        let dir = real_dir(&self.from.dir);
        let counts = |install: &&Value| install["projectPath"].as_str().is_none_or(|path| dir.starts_with(real_dir(Path::new(path))));
        let mut known: Vec<(&String, Place, &Value)> = Vec::new();
        for (id, installs) in list["plugins"].as_object().into_iter().flatten() {
            if let Some(install) = installs.as_array().and_then(|installs| installs.iter().find(counts)) {
                known.push((id, if install["projectPath"].is_string() { Place::Project } else { Place::Everywhere }, install));
            }
        }
        for (id, _) in on["enabledPlugins"].as_object().into_iter().flatten().filter(|(_, on)| **on == true) {
            if known.iter().all(|(known, ..)| *known != id) {
                known.push((id, Place::Everywhere, &Value::Null));
            }
        }
        let locals = read(&claude.join("settings.local.json"));
        let said = [&on, &locals].into_iter().filter_map(|says| says["enabledPlugins"].as_object()).flatten().filter(|(_, on)| on.is_boolean()).map(|(id, _)| id).collect::<Vec<_>>();
        let mut there: BTreeMap<&String, (PathBuf, Option<Manifest>)> = BTreeMap::new();
        for id in known.iter().map(|(id, ..)| *id).chain(said.iter().copied()) {
            if let Some(folder) = market(id).and_then(|market| by_name(&markets.root(&market)?, named(id).0)).filter(|folder| is_plugin(folder)) {
                there.entry(id).or_insert_with(|| (folder.clone(), self.manifest(&folder, Provider::Grok)));
            }
        }
        let name_there = |id: &String| {
            let manifest = there.get(id)?.1.as_ref().filter(|manifest| manifest.refused_by(Provider::Grok).is_none())?;
            manifest.name.clone().filter(|name| name != named(id).0)
        };
        for id in &said {
            let has_its_name = |other: &String| named(other).0 == named(id).0 || name_there(other).is_some_and(|name| name == named(id).0);
            if known.iter().all(|(known, ..)| known != id) && there.contains_key(id) && (name_there(id).is_some() || installed.iter().any(|own| own.name() == named(id).0) || known.iter().any(|(other, ..)| has_its_name(other))) {
                known.push((id, Place::Everywhere, &Value::Null));
            }
        }
        let mut found = Vec::new();
        for (in_claude, place, install) in known {
            let copy = || Some((install["installPath"].as_str().map(PathBuf::from).filter(|folder| folder.is_dir())?, None));
            let as_named = |id: String, (folder, manifest): (PathBuf, Option<Manifest>), version: &str, named_there: Option<bool>| {
                Candidate { scope: "user", goes_first: named_there == Some(true), in_claude: Some(in_claude.clone()), is_off_in_claude: ![&on, &locals].iter().any(|says| says["enabledPlugins"][in_claude.as_str()] == true), is_unnamed: named_there == Some(false) && place == Place::Everywhere, found: Found { provider: Provider::Grok, place, from: market(&id), id, folder: Some(folder), version: version.into(), manifest, is_closed: false, is_from_here: false } }
            };
            let in_market = there.get(in_claude).cloned();
            let its_name = name_there(in_claude);
            let is_renamed = its_name.is_some();
            let its_id = its_name.zip(market(in_claude)).map_or_else(|| in_claude.clone(), |(name, market)| format!("{name}@{market}"));
            found.extend(in_market.clone().map(|there| as_named(its_id, there, "", Some(said.contains(&in_claude)))));
            if in_market.is_none() || is_renamed {
                found.extend(copy().map(|copy| as_named(in_claude.clone(), copy, install["version"].as_str().unwrap_or_default(), None)));
            }
        }
        found
    }

    /// Those that Claude Code's settings at the root of the project turn on, from a marketplace
    /// that they name and that is a folder in it: Grok finds them once the folder is trusted. Only
    /// the person can turn them on there.
    fn in_markets_of_the_project(&mut self, root: &Path) -> Vec<Candidate> {
        let says = settings(&root.join(".claude/settings.json"), false).ok().flatten().unwrap_or_default();
        let mut found = Vec::new();
        for (id, _) in says["enabledPlugins"].as_object().into_iter().flatten().filter(|(_, on)| **on == true) {
            let (name, market) = named(id);
            let path = market.and_then(|market| says["extraKnownMarketplaces"][market]["source"]["path"].as_str());
            let Some(folder) = path.map(|path| root.join(path).join("plugins").join(name)).filter(|folder| folder.is_dir()) else { continue };
            let Some(manifest) = self.manifest(&folder, Provider::Grok) else { break };
            let own = manifest.name.as_ref().filter(|_| manifest.refused_by(Provider::Grok).is_none()).zip(market);
            let id = own.map_or_else(|| id.clone(), |(name, market)| format!("{name}@{market}"));
            found.push(Candidate { scope: "project", goes_first: false, in_claude: None, is_off_in_claude: false, is_unnamed: false, found: Found { id, from: market.map(str::to_string), ..Found::at(Provider::Grok, Place::Project, String::new(), folder, manifest) } });
        }
        found
    }
}
