//! Reading the plugins of Grok, which also has those of Claude Code: one for each name.
//!
//! FOUND with grok 1.0.116 (2026-12-25), where its own guide says the same
//! (`~/.grok/docs/user-guide/09-plugins.md` and `08-skills.md`).

use std::path::{Path, PathBuf};

use kael_shared::domain::sha256;
use serde_json::Value;

use super::super::market::Markets;
use super::super::State;
use super::{market, named, of_the_dir, switches, Found, Reading, Switches};
use crate::infrastructure::mcp_change::files::same_file;
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::mcp_project_servers::{folders_of_the_repository, real_dir, settings};

const TRUST: &str = "Grok uses it only in a folder that you trust in Grok";
const AWAY: &str = "Grok doesn't run a plugin outside your home folder by itself";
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

/// A plugin that Grok could load: `scope`, its folder and its name are its full id.
struct Candidate {
    scope: &'static str,
    found: Found,
}

impl Candidate {
    fn name(&self) -> &str {
        named(&self.found.id).0
    }

    /// Whether `list` of `config` has the full id of it: `<scope>/<hash of the folder>/<name>`.
    fn is_in(&self, config: &Value, list: &str) -> bool {
        let folder = self.found.folder.as_deref().unwrap_or(Path::new("")).display().to_string();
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
    ["plugin.json", ".grok-plugin/plugin.json", ".claude-plugin/plugin.json", "skills", "commands", "agents", "hooks/hooks.json", ".mcp.json", ".lsp.json"].iter().any(|part| folder.join(part).exists())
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

impl Reading<'_> {
    /// The person's own come first, so that a project that brings many takes no time from them. Of
    /// two that Claude Code has under one name Grok takes one, now this one and now that.
    pub(super) fn groks(&mut self) {
        let Some(home) = self.from.grok.clone() else { return };
        let claude = self.from.home.as_ref().map(|home| home.join(".claude"));
        let folders = folders_of_the_repository(&self.from.dir);
        let config = self.readable(&home.join("config.toml"), true);
        let projects = folders.iter().map(|at| at.join(".grok/config.toml")).filter(|file| !same_file(file, &home.join("config.toml"))).collect::<Vec<_>>();
        let projects: Vec<Option<Value>> = projects.iter().map(|file| self.readable(file, false)).collect();
        let imported = config.as_ref().is_some_and(|config| config["claude_compat"]["imported"] == true);
        let claudes = claude.as_deref().filter(|_| !imported).map_or(Some(Switches::new()), |claude| self.by_name(claude));
        let board = Switchboard { config, projects: projects.iter().flatten().cloned().collect(), claudes };

        let mut own = self.of_the_person(&home);
        own.extend(claude.as_deref().map(|claude| self.in_folder(&claude.join("plugins"), "user", Place::Everywhere)).unwrap_or_default());
        let mut names: Vec<String> = Vec::new();
        for one in own {
            if !names.iter().any(|name| name == one.name()) {
                names.push(one.name().into());
                let state = board.stands(&one, false, false);
                self.add(one.found, false, |_| state);
            }
        }
        let claudes: Vec<Candidate> = claude.as_deref().map(|claude| self.of_claude(claude)).unwrap_or_default().into_iter().filter(|one| !names.iter().any(|name| name == one.name())).collect();
        for one in &claudes {
            let is_one_of_two = claudes.iter().any(|other| other.name() == one.name() && other.found.id != one.found.id);
            let state = match board.stands(one, false, false) {
                State::On if is_one_of_two => State::Installed,
                state => state,
            };
            self.add(one.found.clone(), true, |_| state);
        }
        names.extend(claudes.iter().map(|one| one.name().to_string()));
        for one in self.in_paths(board.config.as_ref(), None) {
            if !names.iter().any(|name| name == one.name()) {
                names.push(one.name().into());
                let is_at_home = self.from.home.as_deref().zip(one.found.folder.as_deref()).is_some_and(|(home, folder)| real_dir(folder).starts_with(real_dir(home)));
                let state = match board.stands(&one, false, true) {
                    State::On if !is_at_home => State::Unused(AWAY.into()),
                    state => state,
                };
                self.add(one.found, false, |_| state);
            }
        }
        self.groks_of_the_project(&home, claude.as_deref(), &folders, &board, projects);
    }

    /// Those that the repository brings, the nearest first. Each takes the place of the person's
    /// of its name, whether the folder is trusted or not.
    fn groks_of_the_project(&mut self, home: &Path, claude: Option<&Path>, folders: &[PathBuf], board: &Switchboard, configs: Vec<Option<Value>>) {
        let Some(root) = folders.last() else { return };
        let trusts = self.settings(&home.join("trusted_folders.toml"), true);
        let all_trusted = self.from.grok_trusts_all || board.config.as_ref().is_some_and(|config| config["folder_trust"]["enabled"] == false);
        let is_trusted = all_trusted || self.from.home.as_deref().is_some_and(|home| same_file(home, root)) || trusts["folders"][root.display().to_string()]["trusted"] == true;
        let persons: Vec<PathBuf> = [Some(home), claude].into_iter().flatten().map(|home| home.join("plugins")).collect();
        let mut names: Vec<String> = Vec::new();
        for at in folders.iter().flat_map(|at| [".grok/plugins", ".claude/plugins"].map(|kind| at.join(kind))) {
            if persons.iter().any(|own| same_file(&at, own)) {
                continue;
            }
            for one in self.in_folder(&at, "project", Place::Project) {
                if names.iter().any(|name| name == one.name()) {
                    continue;
                }
                names.push(one.name().into());
                let is_inside = one.found.folder.as_deref().is_some_and(|folder| real_dir(folder).starts_with(root));
                let turns_on = |config: &Option<Value>| config.as_ref().is_none_or(|config| has(config, "enabled", one.name()) || one.is_in(config, "enabled"));
                let state = match board.stands(&one, is_inside && configs.iter().any(turns_on), false) {
                    State::On if !is_trusted => State::NeedsYes(TRUST.into()),
                    state => state,
                };
                self.add(one.found, false, |_| state);
            }
        }
        for listed in self.read.plugins.iter_mut().filter(|listed| names.contains(&listed.name)) {
            let is_the_projects = listed.place == Place::Project;
            for held in listed.held.iter_mut().filter(|held| held.provider == Provider::Grok && (held.through_claude || !is_the_projects) && held.state != State::Off) {
                held.state = State::Unused(BY_THE_PROJECTS.into());
            }
        }
        if is_trusted {
            for (at, config) in folders.iter().zip(&configs) {
                for one in self.in_paths(config.as_ref(), Some(at)) {
                    if !names.iter().any(|name| name == one.name()) {
                        names.push(one.name().into());
                        let state = board.stands(&one, false, true);
                        self.add(one.found, false, |_| state);
                    }
                }
            }
        }
    }

    /// What Claude Code's settings in `claude` switch, by the name of the plugin.
    fn by_name(&mut self, claude: &Path) -> Option<Switches> {
        let file = claude.join("settings.json");
        let is_known = self.from.claude.as_deref().is_some_and(|own| same_file(own, claude));
        let read = if is_known { settings(&file, true).ok().map(Option::unwrap_or_default) } else { self.readable(&file, true) };
        let mut by_name = Switches::new();
        for (id, on) in switches(&read?) {
            by_name.entry(named(&id).0.into()).and_modify(|known| *known &= on).or_insert(on);
        }
        Some(by_name)
    }

    /// Those in Grok's own folders: one that the person put there goes before an installed one.
    fn of_the_person(&mut self, home: &Path) -> Vec<Candidate> {
        let mut own = self.in_folder(&home.join("plugins"), "user", Place::Everywhere);
        let registry = self.settings(&home.join("installed-plugins/registry.json"), true);
        for repo in registry["repos"].as_object().into_iter().flat_map(|repos| repos.values()) {
            let root = repo["path"].as_str().map(PathBuf::from);
            for (name, plugin) in repo["plugins"].as_object().into_iter().flatten() {
                let nested = root.as_ref().map(|root| root.join("plugins").join(name)).filter(|folder| folder.is_dir());
                let found = Found {
                    provider: Provider::Grok,
                    place: Place::Everywhere,
                    id: name.clone(),
                    folder: nested.or_else(|| root.clone()),
                    version: plugin["version"].as_str().unwrap_or_default().into(),
                    from: repo["marketplace"]["source_display_name"].as_str().map(str::to_string),
                    manifest: None,
                    is_closed: false,
                };
                own.push(Candidate { scope: "user", found });
            }
        }
        own
    }

    /// The plugins that are folders in `at`.
    fn in_folder(&mut self, at: &Path, scope: &'static str, place: Place) -> Vec<Candidate> {
        let mut found = Vec::new();
        for folder in self.folders(at).unwrap_or_default().into_iter().filter(|folder| is_plugin(folder)) {
            let Some(manifest) = self.manifest(&folder, Provider::Grok) else { break };
            found.push(Candidate { scope, found: Found::at(Provider::Grok, place, manifest.name_in(&folder), folder, manifest) });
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
            found.push(Candidate { scope: "config", found: Found::at(Provider::Grok, place, manifest.name_in(&folder), folder, manifest) });
        }
        found
    }

    /// Those that the Claude Code of `claude` installed, for everything or for this folder, and
    /// those that it has on in a marketplace that is here. That marketplace's own folder counts,
    /// also where Claude Code has a copy.
    fn of_claude(&mut self, claude: &Path) -> Vec<Candidate> {
        let plugins = claude.join("plugins");
        let mut markets = Markets::of(&plugins);
        let list = settings(&plugins.join("installed_plugins.json"), true).ok().flatten().unwrap_or_default();
        let on = switches(&settings(&claude.join("settings.json"), true).ok().flatten().unwrap_or_default());
        let mut known: Vec<(String, Place, Option<PathBuf>, String)> = Vec::new();
        for (id, installs) in list["plugins"].as_object().into_iter().flatten() {
            for install in installs.as_array().into_iter().flatten().filter(|install| of_the_dir(install, &self.from.dir)) {
                let place = if install["projectPath"].is_string() { Place::Project } else { Place::Everywhere };
                known.push((id.clone(), place, install["installPath"].as_str().map(PathBuf::from), install["version"].as_str().unwrap_or_default().into()));
            }
        }
        let is_installed = |id: &String| known.iter().any(|(known, ..)| known == id);
        let only_on: Vec<String> = on.into_iter().filter(|(id, on)| *on && !is_installed(id)).map(|(id, _)| id).collect();
        known.extend(only_on.into_iter().map(|id| (id, Place::Everywhere, None, String::new())));
        let mut found = Vec::new();
        for (id, place, copy, version) in known {
            let in_market = markets.entry(&id).and_then(|entry| entry.in_market).filter(|folder| folder.is_dir());
            let version = if in_market.is_some() { String::new() } else { version };
            let Some(folder) = in_market.or(copy.filter(|folder| folder.is_dir())) else { continue };
            found.push(Candidate { scope: "user", found: Found { provider: Provider::Grok, place, from: market(&id), id, folder: Some(folder), version, manifest: None, is_closed: false } });
        }
        found
    }
}
