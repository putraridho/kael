//! Changing a server where it is. Only how it is reached changes: its command or address, and its
//! environment values or headers. What else its entry holds, like a time limit or the tools that
//! are off, stays.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::{claude, entries, files, half, leads_out, reads_a_pipe, refused, remove, run, waits, without_values, Failure, Stop};
use crate::infrastructure::json_file::{self, Json};
use crate::infrastructure::mcp_list::{Held, Place, Provider};
use crate::infrastructure::mcp_new_server::{entry_of, NewServer};
use crate::infrastructure::mcp_project_servers::{self, folder_keys, settings, Approval, ProjectFile};
use crate::infrastructure::{mcp_provider_cli, toml_tables};

/// What says how a server is reached, in the entries of any provider.
const REACHED_BY: [&str; 14] = [
    "type", "transport", "command", "args", "env", "environment", "env_vars", "url", "serverUrl", "httpUrl", "headers", "http_headers", "env_http_headers", "bearer_token_env_var",
];

/// The server `name` as `held` has it, to change.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub held: Held,
    pub place: Place,
    pub server: NewServer,
}

impl Entry {
    /// `Err`: why Kael can't read it.
    pub fn read(dir: &Path, name: &str, held: &Held, place: Place) -> Result<Self, String> {
        let whole = whole(dir, name, held, place)?;
        let reached = whole.into_iter().filter(|(key, _)| REACHED_BY.contains(&key.as_str())).collect();
        let mut server = entry_of(name, reached).map_err(|_| "is set up in a way that Kael can't read: change it by hand".to_string())?;
        server.sse &= matches!(held.provider, Provider::Claude | Provider::Grok);
        Ok(Self { held: held.clone(), place, server })
    }

    /// Whether it is reached as `server` is.
    pub fn is(&self, server: &NewServer) -> bool {
        let sorted = |server: &NewServer| {
            let mut values = server.values().to_vec();
            values.sort();
            values
        };
        self.server.target() == server.target() && self.server.sse == server.sse && sorted(&self.server) == sorted(server)
    }

    /// Why its provider can't have `server` in its place; `None` when it can.
    pub fn refused(&self, dir: &Path, name: &str, server: &NewServer) -> Option<String> {
        let file = self.held.file.as_deref()?;
        let shared = self.folder().is_some();
        if let Some(why) = files::by_hand(self.held.provider, file, !shared) {
            return Some(files::shown(&why, file, dir));
        }
        if shared && server.adds_a_key(&self.server) {
            return Some("its file for one project is shared in git, so a key can't go there: write a variable's name, like ${NAME}".into());
        }
        match self.held.provider {
            Provider::Claude => None,
            Provider::Codex => entries::of_codex(server).err(),
            Provider::Antigravity => entries::of_antigravity(server).err(),
            Provider::Grok => entries::of_grok(server).err(),
        }
        .or_else(|| refused(dir, name, None, Provider::Claude, self.place))
    }

    /// The folder of the project whose shared file it is in.
    fn folder(&self) -> Option<PathBuf> {
        let project = self.held.provider.project_file();
        let file = self.held.file.as_deref().filter(|file| self.place == Place::Project && file.ends_with(project))?;
        file.ancestors().nth(Path::new(project).components().count()).map(Path::to_path_buf)
    }

    /// Puts `server` in its place. The file it is in then.
    pub(super) fn change(&self, dir: &Path, name: &str, server: &NewServer, stop: &Stop) -> Result<PathBuf, Failure> {
        let file = self.held.file.clone().ok_or("it is not in a file of yours")?;
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("you stopped it".into());
        }
        if let Some(why) = self.refused(dir, name, server) {
            return Err(why.into());
        }
        if !Self::read(dir, name, &self.held, self.place).is_ok_and(|now| now.is(&self.server)) {
            return Err("it was changed in the meantime: open it again".into());
        }
        let folder = self.folder();
        if folder.as_deref().is_some_and(|folder| leads_out(&file, folder)) {
            return Err("it is behind a link that leads out of the project: change it by hand".into());
        }
        let shared = [ProjectFile::Shared, ProjectFile::Codex].into_iter().find(|shared| shared.name() == self.held.provider.project_file()).zip(folder.as_deref());
        let before = shared.map(|(_, folder)| mcp_project_servers::read(folder, &[]).servers).unwrap_or_default();
        match self.held.provider {
            Provider::Claude if folder.is_none() => self.with_claude(dir, name, server, stop)?,
            Provider::Claude => in_json(&file, false, name, server.to_json())?,
            Provider::Antigravity => in_json(&file, folder.is_none(), name, entries::of_antigravity(server)?)?,
            provider => {
                let entry = if provider == Provider::Codex { entries::of_codex(server)? } else { entries::of_grok(server)? };
                super::change(&file, folder.is_none(), |text| toml_tables::set(text, "mcp_servers", name, &REACHED_BY, &entry))?;
            }
        }
        if !Self::read(dir, name, &self.held, self.place).is_ok_and(|now| now.is(server)) {
            return Err(half(format!("{} has it in another way than you wrote it: look it over", file.display())));
        }
        let had_a_yes = |(shared, folder): &(ProjectFile, &Path)| before.iter().any(|old| old.name == name && old.file == *shared && old.is_in(folder) && old.approval == Approval::Approved);
        if let Some((shared, folder)) = shared.filter(had_a_yes) {
            let user = mcp_project_servers::user_dir(dir).ok_or_else(|| waits("there is no folder to keep it in".into()))?;
            mcp_provider_cli::approved(&user, folder, name, shared, &before).map_err(waits)?;
        }
        Ok(file)
    }

    /// Claude Code has no command that changes a server, so it is taken out and added again; when
    /// that fails, what was there is put back.
    fn with_claude(&self, dir: &Path, name: &str, server: &NewServer, stop: &Stop) -> Result<(), Failure> {
        let old = whole(dir, name, &self.held, self.place)?;
        let mut new: Map<String, Value> = old.iter().filter(|(key, _)| !REACHED_BY.contains(&key.as_str())).map(|(key, value)| (key.clone(), value.clone())).collect();
        if let Value::Object(entry) = serde_json::to_value(server.to_json()).map_err(|e| e.to_string())? {
            new.extend(entry);
        }
        let piped = reads_a_pipe(dir, name, stop)?;
        let scope = if self.place == Place::Project { "local" } else { "user" };
        let is_there = || whole(dir, name, &self.held, self.place).is_ok();
        let add = |entry: &Map<String, Value>| {
            let mut command = claude(dir, name)?;
            let text = serde_json::to_string(entry).map_err(|e| e.to_string())?;
            command.args(["mcp", "add-json", name, if piped { "-" } else { &text }, "--scope", scope]);
            let done = run(command, piped.then(|| text.clone()), &Stop::default());
            if is_there() { Ok(()) } else { Err(done.err().unwrap_or_else(|| "claude says it is saved, but it is not there".into())) }
        };
        remove(dir, name, &self.held, self.place, stop)?;
        let Err(why) = add(&new) else { return Ok(()) };
        let why = without_values(why, server);
        let file = self.held.file.as_deref().ok_or("it is not in a file of yours")?;
        match add(&old).or_else(|_| self.put_back(dir, file, name, &old)) {
            Ok(()) => Err(format!("{why}. It is as it was before").into()),
            Err(_) => Err(half(format!("{why}. It is no longer in {}: add it again", file.display()))),
        }
    }

    /// Writes what was there into Claude's own file, when its command does not.
    fn put_back(&self, dir: &Path, file: &Path, name: &str, old: &Map<String, Value>) -> Result<(), String> {
        let old: Json = serde_json::from_value(Value::Object(old.clone())).map_err(|e| e.to_string())?;
        let folder = (self.place == Place::Project).then(|| dir.to_string_lossy().into_owned());
        json_file::update(file, true, |root| {
            let mut at = root;
            for key in folder.iter().flat_map(|folder| ["projects", folder.as_str()]).chain(["mcpServers"]) {
                at = at.entry(key.to_string()).or_insert_with(Json::object).as_object_mut().ok_or_else(|| format!("{key} is not an object"))?;
            }
            at.insert(name.into(), old);
            Ok(())
        })
    }
}

/// All that the file of `held` has for `name`.
fn whole(dir: &Path, name: &str, held: &Held, place: Place) -> Result<Map<String, Value>, String> {
    let file = held.file.as_deref().ok_or("is not in a file of yours")?;
    let shared = place == Place::Project && file.ends_with(held.provider.project_file());
    let config = settings(file, !shared)?.unwrap_or_default();
    let list = match held.provider {
        Provider::Codex | Provider::Grok => &config["mcp_servers"],
        Provider::Claude if place == Place::Project && !shared => {
            let projects = config["projects"].as_object();
            let has_it = |folder: &String| projects.and_then(|projects| projects.get(folder)).map(|project| &project["mcpServers"]).filter(|servers| servers[name].is_object());
            folder_keys(dir).iter().find_map(has_it).unwrap_or(&Value::Null)
        }
        _ => &config["mcpServers"],
    };
    list[name].as_object().cloned().ok_or_else(|| "is not there any more".to_string())
}

/// Puts what `entry` says in the place of how `name` was reached. The rest stays where it is.
fn in_json(file: &Path, own: bool, name: &str, mut entry: Json) -> Result<(), String> {
    json_file::update(file, own, |root| {
        let there = root.get_mut("mcpServers").and_then(Json::as_object_mut).and_then(|servers| servers.get_mut(name)).and_then(Json::as_object_mut);
        let there = there.ok_or_else(|| format!("`{name}` is not in {}", file.display()))?;
        let entry = entry.as_object_mut().ok_or("it has no settings")?;
        there.retain(|key, _| !REACHED_BY.contains(&key.as_str()) || entry.contains_key(key));
        there.extend(entry.drain(..));
        Ok(())
    })
}
