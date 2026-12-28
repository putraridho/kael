//! Reading the settings files of all four providers into one list.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{shown_file, Brought, Held, Listed, Place, Provider};
use crate::infrastructure::mcp_change::files::{own_file, same_file};
use crate::infrastructure::mcp_new_server;
use crate::infrastructure::mcp_project_servers::{self, Approval, Owner, ProjectFile, ProjectServer, ProjectServers, Why};
use crate::infrastructure::mcp_server::McpHealth;
use crate::infrastructure::plugin_hold;
use crate::infrastructure::plugin_list::{self, State};
use kael_shared::domain::wording::as_typed;

const BY_THE_PROJECTS: &str = "this project has one of the same name, which runs in its place";
const BY_YOURS: &str = "you have one of the same name, which runs in its place";
const YOURS_IS_OFF: &str = "you have one of the same name, which is off, so neither runs";
const BY_KAELS: &str = "Kael has one of the same name, which runs in its place";
const PROJECTS_WAITS: &str = "this project has one of the same name, which waits for your yes, so neither runs";
const PROJECTS_IS_OFF: &str = "this project has one of the same name, which is off, so neither runs";
const BY_ANOTHER_PLUGINS: &str = "another plugin has one of the same name, which runs in its place";
pub(super) const OF_ONE_THAT_IS_OFF: &str = "its plugin is off for now, as /plugins says";
const NOT_THERE: &str = "its plugin isn't used there, as /plugins says";
const IN_ITS_FOLDER: &str = "it starts from the plugin's own folder, which Codex doesn't fill in";
const NEVER_RUNS: &str = "Claude never starts it: its plugin gives it no command and no kind, or arguments that are no text";
const NOT_TRUSTED: &str = "Grok uses it only in a folder that you trust in Grok";
const LEFT_OUT: &str = "Claude runs here without the servers of your plugins and claude.ai";

/// What the settings hold.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    pub servers: Vec<Listed>,
    /// The files that cannot be read, each in a few words: `~/.grok/config.toml is not valid
    /// TOML`. Those of [`ProjectServers::kept_out`] are not among them.
    pub unread: Vec<Why>,
    /// Why servers of plugins can be missing, each a sentence without its end.
    pub untold: Vec<String>,
}

/// Where the servers are written.
#[derive(Default)]
pub(super) struct Sources {
    /// Claude Code's own config.
    pub claude: PathBuf,
    pub codex: Option<PathBuf>,
    pub grok: Option<PathBuf>,
    pub plugins: Vec<OfPlugin>,
    pub untold: Vec<String>,
}

/// A server that a plugin brings to a provider.
#[derive(Debug, Clone)]
pub(super) struct OfPlugin {
    /// As Claude Code lists it: `plugin:<plugin>:<server>`.
    pub name: String,
    pub brought: Brought,
    pub provider: Provider,
    /// The plugin's own name in the provider's settings.
    pub id: String,
    pub entry: Value,
    pub is_on: bool,
    /// Why the provider goes without it.
    pub hidden: Option<&'static str>,
}

impl OfPlugin {
    /// Claude Code and Grok start it whatever its own entry says of a switch, and Codex goes only by
    /// `enabled`. FOUND with claude 2.1.358, codex 0.180.0 and grok 1.0.116 (2026-12-26).
    fn held(&self, on: McpHealth) -> Held {
        let mut entry = self.entry.clone();
        if let Some(entry) = entry.as_object_mut().filter(|_| self.provider != Provider::Antigravity) {
            entry.remove("disabled");
            if self.provider != Provider::Codex {
                entry.remove("enabled");
            }
        }
        held(self.provider, None, &entry, on)
    }
}

/// Every server for the project in `dir`: the person's, those of `project`, and those that
/// something else brings. `orchestrate`: whether Kael gives its own to the providers.
pub fn read(dir: &Path, home: Option<&Path>, project: &ProjectServers, orchestrate: bool) -> Read {
    let listed = plugin_hold::read_as_used(&plugin_hold::sources(dir));
    read_from(&Sources { plugins: of_all(&listed), untold: untold(&listed), ..Sources::of_the_person() }, project, dir, home, orchestrate)
}

/// [`read`] without the servers of plugins: to know which may count takes a look into git.
pub fn read_without_plugins(dir: &Path, home: Option<&Path>, project: &ProjectServers) -> Read {
    read_from(&Sources::of_the_person(), project, dir, home, false)
}

impl Sources {
    fn of_the_person() -> Self {
        Self { claude: own_file(Provider::Claude).unwrap_or_default(), codex: own_file(Provider::Codex), grok: own_file(Provider::Grok), plugins: Vec::new(), untold: Vec::new() }
    }
}

/// Whether a plugin that is there brings a server with a name that `is_wanted`. A yes counts for
/// nothing here, so this doesn't look at all files.
pub fn a_plugin_brings(dir: &Path, is_wanted: impl Fn(&str) -> bool) -> bool {
    one_brings(plugin_hold::sources(dir), is_wanted)
}

pub(super) fn one_brings(sources: plugin_list::Sources, is_wanted: impl Fn(&str) -> bool) -> bool {
    let sources = plugin_list::Sources { yeses: plugin_list::Yeses::default(), only_servers: true, ..sources };
    let held = plugin_list::read(&sources).plugins.into_iter().flat_map(|plugin| plugin.held);
    held.filter_map(|held| held.files).any(|files| files.parts.servers.iter().any(|server| is_wanted(&server.name)))
}

/// Those of every plugin that `/plugins` lists and that is on somewhere.
pub(super) fn of_all(listed: &plugin_list::Read) -> Vec<OfPlugin> {
    listed.plugins.iter().flat_map(of_one).collect()
}

/// What Kael couldn't read of the plugins, so that an AI can have servers of theirs that aren't here.
pub(super) fn untold(listed: &plugin_list::Read) -> Vec<String> {
    let is_on = |held: &&plugin_list::Held| !matches!(held.state, State::Off | State::Broken(_));
    let hides_some = |plugin: &&plugin_list::Listed| plugin.held.iter().filter(is_on).filter_map(|held| held.files.as_ref()).any(|files| files.parts.hides_servers);
    let names: BTreeSet<&str> = listed.plugins.iter().filter(hides_some).map(|plugin| plugin.name.as_str()).collect();
    let of_the_list = listed.unread.iter().map(|why| format!("{why}, so servers of plugins can be missing here"));
    of_the_list.chain(names.into_iter().map(|name| format!("Kael can't read all of the plugin {name}, so servers of it can be missing here: /plugins {}", as_typed(name)))).collect()
}

fn of_one(plugin: &plugin_list::Listed) -> Vec<OfPlugin> {
    if plugin.held.iter().all(|held| held.state == State::Off) {
        return Vec::new();
    }
    let called = |held: &plugin_list::Held| held.files.as_ref().map(|files| files.parts.prefix.clone()).filter(|name| !name.is_empty());
    let claudes = plugin.by(Provider::Claude).and_then(called).unwrap_or_else(|| plugin.name.clone());
    let of = |held: &plugin_list::Held| {
        let hidden = match held.state {
            _ if held.is_held_back() => Some(OF_ONE_THAT_IS_OFF),
            State::Unused(_) | State::Broken(_) => Some(NOT_THERE),
            State::NeedsYes(_) if held.provider == Provider::Grok && held.waits.is_none() => Some(NOT_TRUSTED),
            _ => None,
        };
        let servers = held.files.as_ref().map(|files| files.parts.servers.clone()).unwrap_or_default();
        let (provider, is_on) = (held.provider, held.state != State::Off);
        let claudes = &claudes;
        let is_unused = matches!(held.state, State::Unused(_));
        let of_its_folder = move |entry: &Value| (provider == Provider::Codex && plugin_list::is_in_its_folder(entry)).then_some(IN_ITS_FOLDER);
        servers.into_iter().map(move |server| OfPlugin {
            name: format!("plugin:{claudes}:{}", server.name),
            brought: Brought { plugin: plugin.name.clone(), server: server.name },
            hidden: hidden.filter(|_| !is_unused || of_its_folder(&server.entry).is_none()).or_else(|| of_its_folder(&server.entry)).or((server.never_runs && is_on).then_some(NEVER_RUNS)),
            provider,
            id: held.id.clone(),
            entry: server.entry,
            is_on,
        }).collect::<Vec<_>>()
    };
    plugin.held.iter().flat_map(of).collect()
}

pub(super) fn read_from(sources: &Sources, project: &ProjectServers, dir: &Path, home: Option<&Path>, orchestrate: bool) -> Read {
    let mut unread: Vec<Why> = Vec::new();
    let mut settings = |file: &Path, own: bool| {
        let shown = |why: Why| why.with(|_| shown_file(file, dir, home));
        mcp_project_servers::settings(file, own).map_err(|why| unread.push(shown(why))).ok().flatten().unwrap_or_default()
    };
    let mut list = Vec::new();
    claudes(&mut list, dir, sources, &settings(&sources.claude, true), project);
    let codex = sources.codex.as_ref().map(|file| (file, settings(file, true)));
    let mut off = Off { codexs: codex.as_ref().map(|(_, config)| config["plugins"].clone()).unwrap_or_default(), groks: Value::Null };
    codexs(&mut list, codex, project);
    for (provider, place, file) in others(dir, home, sources.grok.as_deref()) {
        let grok = provider == Provider::Grok;
        let mut config = settings(&file, place == Place::Everywhere);
        for (name, entry) in config[if grok { "mcp_servers" } else { "mcpServers" }].as_object().into_iter().flatten() {
            add(&mut list, name, place, held(provider, Some(file.clone()), entry, McpHealth::Unknown));
        }
        if place == Place::Everywhere && grok {
            off.groks = config.get_mut("disabled_mcp_servers").map(Value::take).unwrap_or_default();
        }
    }
    settle_groks(&mut list, &off);
    of_plugins(&mut list, &sources.plugins, &off);
    if orchestrate {
        list.push(Listed { name: "kael".into(), place: Place::Kael, held: Vec::new(), brought: None });
    }
    list.sort_by_key(|listed| listed.place);
    Read { servers: list, unread, untold: sources.untold.clone() }
}

/// What the person has off by its name. FOUND with codex 0.180.0 and grok 1.0.116 (2026-12-26).
struct Off {
    /// Codex's table of plugins: `[plugins."kit@shop".mcp_servers.maps] enabled = false`.
    codexs: Value,
    /// Grok's list of names, for its own servers and for those of plugins.
    groks: Value,
}

impl Off {
    fn has(&self, provider: Provider, id: &str, name: &str) -> bool {
        match provider {
            Provider::Codex => is_off(&self.codexs[id]["mcp_servers"][name]),
            Provider::Grok => self.groks.as_array().is_some_and(|off| off.iter().any(|off| *off == name)),
            _ => false,
        }
    }
}

/// Grok keeps the names of those it has off in one list, and a project's server takes the place
/// of the person's.
fn settle_groks(list: &mut [Listed], off: &Off) {
    let groks = |listed: &&Listed| listed.place == Place::Project && listed.by(Provider::Grok).is_some();
    let of_the_project: Vec<String> = list.iter().filter(groks).map(|listed| listed.name.clone()).collect();
    for listed in list {
        let hidden = listed.place == Place::Everywhere && of_the_project.contains(&listed.name);
        for held in listed.held.iter_mut().filter(|held| held.provider == Provider::Grok) {
            held.hidden = hidden.then_some(BY_THE_PROJECTS);
            if off.has(Provider::Grok, "", &listed.name) {
                held.health = McpHealth::Disabled;
            }
        }
    }
}

/// The servers of plugins in the providers that call them only by their own name: there one of the
/// person's or the project's takes its place, also when it is off, and of two plugins' the first,
/// in Codex by its whole id (`kit-b@shop` before `kit@shop`).
/// FOUND with codex 0.180.0 and grok 1.0.116 (2026-12-26).
fn of_plugins(list: &mut Vec<Listed>, plugins: &[OfPlugin], off: &Off) {
    let theirs = |list: &[Listed], provider: Provider, name: &str| {
        let same = list.iter().filter(|listed| listed.name == name && listed.place.is_a_file()).filter_map(|listed| Some((listed.place, listed.by(provider)?)));
        let (place, held) = same.min_by_key(|(place, held)| (held.hidden.is_some(), *place != Place::Project))?;
        Some(match (place, &held.health) {
            (Place::Project, McpHealth::NeedsApproval) => PROJECTS_WAITS,
            (Place::Project, McpHealth::Disabled) => PROJECTS_IS_OFF,
            (Place::Project, _) => BY_THE_PROJECTS,
            (_, McpHealth::Disabled) => YOURS_IS_OFF,
            _ => BY_YOURS,
        })
    };
    let mut taken: Vec<(Provider, &str, (&Brought, &str))> = Vec::new();
    let mut all: Vec<(usize, &OfPlugin)> = plugins.iter().enumerate().filter(|(_, one)| one.provider != Provider::Claude).collect();
    all.sort_by_key(|(_, one)| if one.provider == Provider::Codex { one.id.as_str() } else { "" });
    let mut found: Vec<(usize, &OfPlugin, Held)> = Vec::new();
    for (at, one) in all {
        let name = one.brought.server.as_str();
        let asked = if one.provider == Provider::Codex { McpHealth::Checking } else { McpHealth::Unknown };
        let on = if one.is_on && !off.has(one.provider, &one.id, name) { asked } else { McpHealth::Disabled };
        let mut held = Held { hidden: one.hidden, ..one.held(on) };
        if one.provider != Provider::Antigravity {
            let is_anothers = taken.iter().any(|(provider, its, id)| *provider == one.provider && *its == name && *id != (&one.brought, one.id.as_str()));
            let kaels = one.provider == Provider::Codex && mcp_project_servers::kaels_own(name);
            held.hidden = held.hidden.or(kaels.then_some(BY_KAELS)).or_else(|| theirs(list, one.provider, name)).or(is_anothers.then_some(BY_ANOTHER_PLUGINS));
            if runs(&held) {
                taken.push((one.provider, name, (&one.brought, &one.id)));
            }
        }
        found.push((at, one, held));
    }
    found.sort_by_key(|(at, ..)| *at);
    for (_, one, held) in found {
        add_brought(list, one, held);
    }
}

/// Whether the provider would run it, whatever a check says of it.
fn runs(held: &Held) -> bool {
    held.hidden.is_none() && held.health != McpHealth::Disabled
}

fn add_brought(list: &mut Vec<Listed>, one: &OfPlugin, held: Held) {
    put(list, &one.name, Place::Plugin, Some(&one.brought), held);
}

fn add(list: &mut Vec<Listed>, name: &str, place: Place, held: Held) {
    put(list, name, place, None, held);
}

/// Two marketplaces can each have a plugin of one name: there the one that runs counts.
fn put(list: &mut Vec<Listed>, name: &str, place: Place, brought: Option<&Brought>, held: Held) {
    let Some(listed) = list.iter_mut().find(|listed| listed.name == name && listed.place == place && listed.brought.as_ref() == brought) else {
        return list.push(Listed { name: name.into(), place, held: vec![held], brought: brought.cloned() });
    };
    match listed.held.iter_mut().find(|other| other.provider == held.provider) {
        Some(other) if place == Place::Plugin && !runs(other) && runs(&held) => *other = held,
        Some(_) => {}
        None => listed.held.push(held),
    }
}

/// An entry of any provider's settings. `on` is how a server that is not switched off stands.
fn held(provider: Provider, file: Option<PathBuf>, entry: &Value, on: McpHealth) -> Held {
    let url = ["url", "serverUrl", "httpUrl"].iter().find_map(|key| entry[*key].as_str());
    let args: Vec<String> = entry["args"].as_array().into_iter().flatten().map(|arg| arg.as_str().map_or_else(|| arg.to_string(), str::to_string)).collect();
    let words: Vec<&str> = url.or(entry["command"].as_str()).into_iter().chain(args.iter().map(String::as_str)).collect();
    let values = ["env", "headers", "http_headers"].iter().filter_map(|key| entry[*key].as_object()).flat_map(|values| values.keys().cloned()).collect();
    Held { provider, file, values, target: mcp_new_server::without_keys(&words), remote: url.is_some(), health: if is_off(entry) { McpHealth::Disabled } else { on }, hidden: None }
}

fn claudes(list: &mut Vec<Listed>, dir: &Path, sources: &Sources, config: &Value, project: &ProjectServers) {
    let file = &sources.claude;
    let keys = mcp_project_servers::folder_keys(dir);
    let here: Vec<&Value> = keys.iter().filter_map(|folder| config["projects"].get(folder)).collect();
    let off = |name: &str| here.iter().any(|held| held["disabledMcpServers"].as_array().is_some_and(|off| off.iter().any(|o| o == name)));
    let on = |name: &str| if off(name) { McpHealth::Disabled } else { McpHealth::Checking };
    let own = |held: &Value| held["mcpServers"].as_object().cloned().unwrap_or_default();
    for (name, entry) in here.iter().flat_map(|held| own(held)) {
        add(list, &name, Place::Project, held(Provider::Claude, Some(file.clone()), &entry, on(&name)));
    }
    for server in project.of(ProjectFile::Shared) {
        let yours_is_off = off(&server.name) || own(config).get(&server.name).is_some_and(is_off);
        add(list, &server.name, Place::Project, of_the_project(Provider::Claude, server, yours_is_off));
    }
    for (name, entry) in own(config) {
        let mut yours = held(Provider::Claude, Some(file.clone()), &entry, on(&name));
        yours.hidden = here.iter().any(|held| own(held).contains_key(&name)).then_some(BY_THE_PROJECTS);
        add(list, &name, Place::Everywhere, yours);
    }
    let left_out = project.kept_out.get(&ProjectFile::Shared).filter(|out| out.plugins_too()).map(|_| LEFT_OUT);
    let connectors = config["claudeAiMcpEverConnected"].as_array().into_iter().flatten().filter_map(Value::as_str);
    for name in connectors {
        let connector = Held { provider: Provider::Claude, file: None, values: Vec::new(), target: "claude.ai connector".into(), remote: true, health: on(name), hidden: left_out };
        add(list, name, Place::ClaudeAi, connector);
    }
    for one in sources.plugins.iter().filter(|one| one.provider == Provider::Claude) {
        let on = if one.is_on { on(&one.name) } else { McpHealth::Disabled };
        add_brought(list, one, Held { hidden: left_out.or(one.hidden), ..one.held(on) });
    }
}

/// Whether a server's `entry` itself switches it off.
pub fn is_off(entry: &Value) -> bool {
    entry["disabled"] == true || entry["enabled"] == false
}

fn codexs(list: &mut Vec<Listed>, codex: Option<(&PathBuf, Value)>, project: &ProjectServers) {
    let own = codex.as_ref().and_then(|(file, config)| Some((*file, config["mcp_servers"].as_object()?)));
    for (name, entry) in own.iter().flat_map(|(_, servers)| *servers) {
        add(list, name, Place::Everywhere, held(Provider::Codex, own.map(|(file, _)| file.clone()), entry, McpHealth::Checking));
    }
    for server in project.of(ProjectFile::Codex) {
        let yours_is_off = own.and_then(|(_, own)| own.get(&server.name)).is_some_and(is_off);
        add(list, &server.name, Place::Project, of_the_project(Provider::Codex, server, yours_is_off));
    }
}

/// A server that came with the project waits for a yes, unless another of its name runs in its
/// place.
fn of_the_project(provider: Provider, server: &ProjectServer, yours_is_off: bool) -> Held {
    let on = if server.approval == Approval::Approved { McpHealth::Checking } else { McpHealth::NeedsApproval };
    let mut held = held(provider, Some(server.folder.join(server.file.name())), &server.entry, on);
    held.hidden = server.taken_by.map(|owner| match owner {
        Owner::Kael => BY_KAELS,
        Owner::Person if yours_is_off => YOURS_IS_OFF,
        Owner::Person => BY_YOURS,
    });
    held
}

/// The files of the providers that have no list command that Kael may run without starting
/// their servers. Grok reads the project's in every folder up to the repository's root, a nearer
/// one first, but takes no home folder for a repository, nor its own file for a project's.
fn others(dir: &Path, home: Option<&Path>, grok: Option<&Path>) -> Vec<(Provider, Place, PathBuf)> {
    let real = mcp_project_servers::real_dir;
    let theirs = home.map(real);
    let mut files = Vec::new();
    if theirs != Some(real(dir)) {
        files.push((Provider::Antigravity, Place::Project, dir.join(Provider::Antigravity.project_file())));
    }
    let mut folders = mcp_project_servers::folders_of_the_repository(dir);
    if folders.last() == theirs.as_ref() {
        folders.truncate(1);
    }
    let groks = folders.into_iter().map(|folder| folder.join(Provider::Grok.project_file()));
    files.extend(groks.filter(|file| !grok.is_some_and(|own| same_file(own, file))).map(|file| (Provider::Grok, Place::Project, file)));
    files.extend(home.map(|home| (Provider::Antigravity, Place::Everywhere, home.join(".gemini/config/mcp_config.json"))));
    files.extend(grok.map(|grok| (Provider::Grok, Place::Everywhere, grok.to_path_buf())));
    files
}
