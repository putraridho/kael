//! What a Codex thread gets of a project's servers. Codex reads the project's own
//! `.codex/config.toml` once it trusts the folder, and it trusts a new one by itself, for good,
//! when a thread may write there; it then starts every server in it.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use kael_approval::domain::listing::WaitingFolder;
use kael_approval::infrastructure::claude_settings_file::{folders, whose_codex_config};
use kael_shared::infrastructure::system_host::SystemHost;
use serde_json::Value;

use super::super::codex::codex_plan::codex_home;
use super::super::plugin_hold::Holds;
use super::{files, trust_keys, Approval, Entries, Owner, ProjectFile, ProjectServer, ProjectServers, Why};

/// For the thread's `config`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ForCodex {
    /// `projects.<folder>.trust_level`, for this thread only.
    pub trust: BTreeMap<String, &'static str>,
    /// `mcp_servers`: the project's servers as they were read, those without a yes switched
    /// off, and the person's own in place of one of the same name.
    pub servers: Entries,
    /// `plugins.<id>.enabled`, for this thread only: see [`Holds`].
    pub plugins: BTreeMap<String, bool>,
    /// See [`Holds::off_in_codex`].
    pub off: Vec<String>,
    /// Whether a config that Codex reads there, the person's, the project's or this computer's, turns off all plugins.
    pub no_plugins: bool,
}

/// What a thread in `dir` gets of the project's servers. `writes`: it may write there.
pub fn for_codex(dir: &Path, writes: bool) -> ForCodex {
    let person = own_config();
    let mut folders = trust_keys(dir);
    let real = files::real(dir);
    let read_from = files::up_to(&real, &root_markers(&person));
    folders.extend(read_from.iter().map(|f| f.to_string_lossy().into_owned()));
    let no_plugins = plugins_are_off(&person, other_configs(dir).as_deref());
    let holds = Holds::of(dir, &[]);
    ForCodex { off: holds.off_in_codex, plugins: holds.codex, no_plugins, ..for_codex_of(&super::read_by(super::user_dir(dir).as_deref(), dir), &folders, &person, writes) }
}

/// The folders that Codex's configs let a thread write to besides its own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WritableRoots {
    /// The person's, from the nearest config of theirs that has any, and those of the project's
    /// that they said yes to.
    pub allowed: Vec<PathBuf>,
    /// Those the project's `.codex/config.toml` asks for besides, which Codex would use without a
    /// question.
    pub waiting: Vec<WaitingFolder>,
    /// Whether the project's config names any, so that Codex needs a list from Kael instead.
    pub named: bool,
}

/// The [`WritableRoots`] of a thread in `dir`.
///
/// VERIFIED against codex 0.180.0 (2026-12-24, `codex app-server`, `thread/start`): once the folder
/// is trusted, the project's `writable_roots` are in the answer's sandbox; those in the thread's
/// config take their place, an empty list too, but not those that a resumed thread had. A relative one starts at the `.codex` folder, `~` is
/// the home folder. A `profile` or `default_permissions` in the project's config adds none.
pub fn writable_roots(dir: &Path) -> WritableRoots {
    writable_roots_of(&files::real(dir), &own_config(), codex_home().as_deref())
}

pub(super) fn writable_roots_of(dir: &Path, person: &toml::Table, home: Option<&Path>) -> WritableRoots {
    let named = |config: &toml::Table| -> Vec<String> {
        let roots = config.get("sandbox_workspace_write").and_then(|sandbox| sandbox.get("writable_roots")).and_then(toml::Value::as_array);
        roots.into_iter().flatten().filter_map(|root| root.as_str().map(String::from)).collect()
    };
    let own_home = home.map(files::real);
    let (mut own, mut roots) = (Vec::new(), WritableRoots::default());
    for folder in files::up_to(dir, &root_markers(person)) {
        let codex = folder.join(".codex");
        if own_home.as_ref() == Some(&files::real(&codex)) {
            continue;
        }
        let config = files::text(&codex.join("config.toml")).ok().and_then(|text| text.unwrap_or_default().parse::<toml::Table>().ok());
        let Some(entries) = config.as_ref().map(named) else { continue };
        let count = entries.len();
        let named = folders::Named { project: dir, holder: folder, file: ProjectFile::Codex.name(), entries };
        let settled = folders::settle(&SystemHost, named, || whose_codex_config(&SystemHost, folder), |entry| in_codex(&codex, entry));
        roots.named |= settled.own.len() < count;
        roots.allowed.extend(settled.given);
        roots.waiting.extend(settled.waiting);
        if own.is_empty() {
            own = settled.own.iter().map(|entry| in_codex(&codex, entry)).collect();
        }
    }
    if let Some(home) = home.filter(|_| own.is_empty()) {
        own = named(person).iter().map(|entry| in_codex(home, entry)).collect();
    }
    roots.allowed.extend(own);
    roots
}

/// The folder that `entry` names in a config of the folder `codex`.
fn in_codex(codex: &Path, entry: &str) -> PathBuf {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
    match (entry.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        (None, Some(home)) if entry == "~" => home,
        _ => codex.join(entry),
    }
}

/// `folders`: those whose trust Codex may look up, the nearest first.
///
/// VERIFIED against codex 0.180.0 (2026-12-24, `codex app-server`, `thread/start`). In a new
/// folder a `workspace-write` thread wrote `trust_level = "trusted"` into the person's
/// `config.toml` and started the repository's servers. With the trust level in the thread's
/// config nothing was written; `trusted` there reads the project's settings and AGENTS.md as
/// before, a server with `enabled = false` in the thread's config does not start, and an entry
/// there goes over the project's, key by key. `untrusted` keeps the project's servers out in any
/// case, but its other settings and AGENTS.md with them. Codex asks the person's config about
/// `dir` and the repository's root only, so an answer they gave for another folder on the way
/// has to be passed on for these.
pub(super) fn for_codex_of(project: &ProjectServers, folders: &[String], person: &toml::Table, writes: bool) -> ForCodex {
    let said = |folder: &String| match person.get("projects")?.get(folder)?.get("trust_level")?.as_str()? {
        "trusted" => Some("trusted"),
        _ => Some("untrusted"),
    };
    let nearest = folders.iter().find_map(said).or(writes.then_some("trusted"));
    let trust = |folder: &String| {
        let level = if project.kept_out.contains_key(&ProjectFile::Codex) { Some("untrusted") } else { said(folder).or(nearest) };
        level.map(|level| (folder.clone(), level))
    };
    ForCodex {
        trust: folders.iter().filter_map(trust).collect(),
        servers: project.of(ProjectFile::Codex).filter_map(|s| Some((s.name.clone(), entry_for(s, person)?))).collect(),
        plugins: BTreeMap::new(),
        off: Vec::new(),
        no_plugins: false,
    }
}

/// Whether `config` turns `feature` off.
pub(in crate::infrastructure) fn is_off(config: &toml::Table, feature: &str) -> bool {
    config.get("features").and_then(|features| features.get(feature)) == Some(&toml::Value::Boolean(false))
}

/// Whether the configs that Codex reads turn off all plugins. `others`: see [`other_configs`]. The computer's
/// counts where the person's says nothing, and any of the project's and of an administrator's counts. Where Kael can't tell, it is so.
pub(super) fn plugins_are_off(person: &toml::Table, others: Option<&[toml::Table]>) -> bool {
    let says = |config: &toml::Table| config.get("features")?.get("plugins")?.as_bool();
    let Some([firm @ .., computers]) = others else { return true };
    firm.iter().any(|config| says(config) == Some(false)) || says(person).or(says(computers)) == Some(false)
}

/// The configs that Codex reads in `dir` beside the person's: the project's, the two that an administrator
/// puts beside this computer's, and that one, which is the last. `None` when Kael can't tell what one of
/// them says.
/// <https://learn.chatgpt.com/docs/config-file/config-basic#configuration-precedence>
pub(in crate::infrastructure) fn other_configs(dir: &Path) -> Option<Vec<toml::Table>> {
    let programs = std::env::var_os("ProgramData").filter(|_| cfg!(windows)).map(|data| Path::new(&data).join(r"OpenAI\Codex\config.toml"));
    other_configs_of(&files::real(dir), &own_config(), codex_home().as_deref(), &programs.unwrap_or_else(|| "/etc/codex/config.toml".into()))
}

pub(super) fn other_configs_of(dir: &Path, person: &toml::Table, home: Option<&Path>, computers: &Path) -> Option<Vec<toml::Table>> {
    let read = |text: Result<Option<String>, Why>| text.ok()?.unwrap_or_default().parse::<toml::Table>().ok();
    let beside = |name: &str| read(files::settings_text(&computers.with_file_name(name), true));
    let administrators = [beside("managed_config.toml")?, beside("requirements.toml")?];
    let computers = read(files::settings_text(computers, true))?;
    let own = home.map(files::real);
    let markers = root_markers(if person.contains_key(ROOT_MARKERS) { person } else { &computers });
    let folders = files::up_to(dir, &markers).into_iter().map(|folder| folder.join(".codex")).filter(|codex| own.as_ref() != Some(&files::real(codex)));
    let projects: Option<Vec<toml::Table>> = folders.map(|codex| read(files::text(&codex.join("config.toml")))).collect();
    projects.map(|all| [all, administrators.into(), vec![computers.clone()]].concat())
}

/// The plugins that the project's own configs switch on and off for Codex, the nearest folder's
/// word last; nothing of a file that cannot be read, since Codex then goes without all of them.
///
/// FOUND with codex 0.180.0 (2026-12-25, `thread/start`): once the folder is trusted, one that is
/// on there starts its servers although the person has the plugin off. `enabled` in the thread's
/// config goes before both.
pub(in crate::infrastructure) fn plugins_of_the_project(dir: &Path, home: Option<&Path>) -> BTreeMap<String, bool> {
    let person = home.and_then(|home| std::fs::read_to_string(home.join("config.toml")).ok()).and_then(|text| text.parse().ok()).unwrap_or_default();
    let own = home.map(files::real);
    let mut found = BTreeMap::new();
    for folder in files::up_to(&files::real(dir), &root_markers(&person)).into_iter().rev().map(|folder| folder.join(".codex")).filter(|codex| own.as_ref() != Some(&files::real(codex))) {
        let config = files::text(&folder.join("config.toml")).ok().flatten().and_then(|text| text.parse::<toml::Table>().ok()).unwrap_or_default();
        let plugins = config.get("plugins").and_then(toml::Value::as_table).into_iter().flatten();
        found.extend(plugins.map(|(id, entry)| (id.clone(), entry.get("enabled") != Some(&toml::Value::Boolean(false)))));
    }
    found
}

/// The entry for the thread's config. One without a yes goes along switched off, whether or not
/// Codex is to read the project's file: that is what keeps it from starting.
fn entry_for(server: &ProjectServer, person: &toml::Table) -> Option<Value> {
    match (server.taken_by, server.approval) {
        (Some(Owner::Kael), _) => None,
        (Some(Owner::Person), _) => own_server(person, &server.name),
        (None, Approval::Approved) => Some(server.entry.clone()),
        (None, _) => {
            let (key, target) = ["command", "url"].iter().find_map(|key| Some((*key, server.entry.get(key)?.clone()))).unwrap_or(("command", "none".into()));
            Some(serde_json::json!({ key: target, "enabled": false }))
        }
    }
}

/// The person's own server of that name in Codex's config.
pub(super) fn own_server(person: &toml::Table, name: &str) -> Option<Value> {
    serde_json::to_value(person.get("mcp_servers")?.get(name)?).ok()
}

/// The person's own `config.toml` of Codex; empty when it is missing or not valid.
pub(in crate::infrastructure) fn own_config() -> toml::Table {
    let text = codex_home().and_then(|home| std::fs::read_to_string(home.join("config.toml")).ok());
    text.and_then(|t| t.parse().ok()).unwrap_or_default()
}

const ROOT_MARKERS: &str = "project_root_markers";

/// The names that mark a project's root for Codex, `.git` unless the person set others.
pub(super) fn root_markers(person: &toml::Table) -> Vec<&str> {
    match person.get(ROOT_MARKERS).and_then(toml::Value::as_array) {
        Some(markers) => markers.iter().filter_map(toml::Value::as_str).collect(),
        None => vec![".git"],
    }
}

/// `near` over `far`, key by key, the way Codex puts the config of a nearer folder over that of
/// one further up.
pub(super) fn merge(far: &mut Value, near: Value) {
    match (far, near) {
        (Value::Object(far), Value::Object(near)) => {
            for (key, value) in near {
                merge(far.entry(key).or_insert(Value::Null), value);
            }
        }
        (far, near) => *far = near,
    }
}

type Found = Option<(Why, &'static str)>;

/// Why a project's entry cannot be held back by one of the same name in the thread's config: it
/// sets something the person's own entry (or Kael's) does not, which would stay.
pub(super) fn cannot_be_replaced(server: &ProjectServer, person: &toml::Table) -> Found {
    let own = || own_server(person, &server.name).unwrap_or_default();
    let whose = match server.taken_by? {
        Owner::Kael => "one of Kael's own servers",
        Owner::Person if sets_more(&server.entry, &own()) => "a server of yours",
        Owner::Person => return None,
    };
    let file = server.folder.join(server.file.name());
    Some((Why::new(format!("{{}} has a server {{}}, which is also the name of {whose}"), [&file.display(), &server.name]), "Rename one of them"))
}

/// Settings that change when a server is used, not what it runs or may do without a question.
const HARMLESS: [&str; 6] = ["enabled", "startup_timeout_sec", "startup_timeout_ms", "tool_timeout_sec", "enabled_tools", "disabled_tools"];

fn sets_more(project: &Value, own: &Value) -> bool {
    let differs = |(key, value): (&String, &Value)| !HARMLESS.contains(&key.as_str()) && own.get(key).is_none_or(|own| sets_below(value, own));
    project.as_object().is_some_and(|project| project.iter().any(differs))
}

fn sets_below(project: &Value, own: &Value) -> bool {
    let (Value::Object(project), Value::Object(own)) = (project, own) else { return project.is_object() };
    project.iter().any(|(key, value)| own.get(key).is_none_or(|own| sets_below(value, own)))
}

const FIX_ROLE: &str = "Move them to the top of .codex/config.toml, then /mcp approve, or /plugins for a plugin";

/// Why the `.codex` folder in `folder` brings servers or plugins besides those of its config's
/// `mcp_servers` and `plugins`, if it does: a profile, or a role with a config of its own.
pub(super) fn servers_besides(folder: &Path, config: &toml::Table) -> Found {
    let codex = folder.join(".codex");
    if config.iter().any(|(key, value)| key != "mcp_servers" && names_some(value)) {
        return Some((Why::of(&codex.join("config.toml"), "has MCP servers or plugins in a place where Kael can't hold them back"), FIX_ROLE));
    }
    let mut roles = match files::below(&codex.join("agents"), ".toml") {
        Ok(found) => found,
        Err(why) => return Some((why, "Move some elsewhere and they come back")),
    };
    let named = config.get("agents").and_then(toml::Value::as_table).into_iter().flat_map(toml::Table::values);
    for file in named.filter_map(|role| role.get("config_file")?.as_str()) {
        let path = codex.join(file);
        let plain = !file.starts_with('~') && Path::new(file).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir | Component::ParentDir));
        if !(plain && path.is_file() && files::real(&path).starts_with(files::real(folder))) {
            return Some((Why::new("a role in {} is in a file outside the project or missing ({})", [&codex.join("config.toml").display(), &file]), "Put the file into the project"));
        }
        roles.push(path);
    }
    roles.into_iter().find_map(|file| {
        let role = files::text(&file).and_then(|text| text.unwrap_or_default().parse::<toml::Table>().map_err(|_| Why::of(&file, "is not valid TOML")));
        match role {
            Err(why) => Some((why, super::FIX_FILE)),
            Ok(role) => names_some(&toml::Value::Table(role)).then(|| (Why::new("the role {} brings MCP servers or plugins of its own", [&file.display()]), FIX_ROLE)),
        }
    })
}

/// Whether there is an `mcp_servers` or a `plugins` anywhere in `value`.
fn names_some(value: &toml::Value) -> bool {
    match value {
        toml::Value::Table(table) => table.iter().any(|(key, value)| key == "mcp_servers" || key == "plugins" && value.is_table() || names_some(value)),
        toml::Value::Array(values) => values.iter().any(names_some),
        _ => false,
    }
}
