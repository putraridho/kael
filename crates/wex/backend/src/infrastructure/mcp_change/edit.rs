//! Changing a server where it is. Only what the person changed of how it is reached is written: its
//! command or address, or its environment values or headers. What else its entry holds, like a time
//! limit or the tools that are off, stays.
//!
//! Claude Code's own config is changed here too, because it has no command for it: taking a server
//! out and adding it again would lose it, and its key, when Kael ends in between. Claude reads the
//! file again before each change, but where it can't have the lock, whose file is Kael's too, it
//! goes on without: so Kael looks once more a moment later.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{Map, Value};

use super::{entries, files, half, leads_out, waits, Failure, Stop};
use crate::infrastructure::json_file::{self, Json};
use crate::infrastructure::mcp_list::{Held, Place, Provider};
use crate::infrastructure::mcp_new_server::{does_something, entry_of, NewServer};
use crate::infrastructure::mcp_project_file::McpSpec;
use crate::infrastructure::mcp_project_servers::{self, folder_keys, kaels_own, settings, Approval, ProjectFile};
use crate::infrastructure::{mcp_provider_cli, toml_tables};

/// What says where a server is, in the entries of any provider.
const TARGET: [&str; 7] = ["type", "transport", "command", "args", "url", "serverUrl", "httpUrl"];

/// What says which values it gets.
const VALUES: [&str; 7] = ["env", "environment", "env_vars", "headers", "http_headers", "env_http_headers", "bearer_token_env_var"];

/// What only a command or only an address can have: it goes when one becomes the other.
const OF_ONE_KIND: [&str; 10] = [
    "cwd", "headersHelper", "oauth", "oauth_resource", "oauth_client_id", "oauth_client_secret_env_var", "oauth_scopes", "scopes", "bearer_token_file", "experimental_environment",
];

/// How often Kael looks whether its change of Claude's config is still there, and how long after.
const LOOKS: usize = 2;
const A_MOMENT: Duration = Duration::from_millis(150);

/// The server `name` as `held` has it, to change.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub held: Held,
    pub place: Place,
    pub server: NewServer,
    /// What else is set and does something, which another provider doesn't get.
    pub others: Vec<String>,
    /// The tables that its entry stands in.
    pub lists: Vec<String>,
}

impl Entry {
    /// `Err`: why Kael can't change it.
    pub fn read(dir: &Path, name: &str, held: &Held, place: Place) -> Result<Self, String> {
        let (lists, whole) = whole(dir, name, held, place)?;
        let others = whole.iter().filter(|(key, value)| !TARGET.contains(&key.as_str()) && !VALUES.contains(&key.as_str()) && does_something(key, value)).map(|(key, _)| key.clone()).collect();
        let reached: Map<String, Value> = whole.into_iter().filter(|(key, _)| TARGET.contains(&key.as_str()) || VALUES.contains(&key.as_str())).collect();
        let is_filled = |key: &str| reached.get(key).and_then(Value::as_object).is_some_and(|values| values.values().any(|value| value.as_str().is_some_and(|value| value.contains("${"))));
        if held.provider == Provider::Codex && (is_filled("env") || is_filled("http_headers")) {
            return Err("has a ${…} that it doesn't fill in: change it by hand".into());
        }
        let mut server = entry_of(name, reached).map_err(|_| "is set up in a way that Kael can't read: change it by hand".to_string())?;
        server.sse &= matches!(held.provider, Provider::Claude | Provider::Grok);
        Ok(Self { held: held.clone(), place, server, others, lists })
    }

    /// Whether it is reached as `server` is.
    pub fn is(&self, server: &NewServer) -> bool {
        self.is_there(server) && self.has_the_values(server)
    }

    /// Which of its other settings go when `server` takes its place.
    pub fn loses(&self, server: &NewServer) -> Vec<String> {
        if is_a_url(&self.server) == is_a_url(server) { Vec::new() } else { self.others.iter().filter(|other| OF_ONE_KIND.contains(&other.as_str())).cloned().collect() }
    }

    fn is_there(&self, new: &NewServer) -> bool {
        self.server.target() == new.target() && self.server.sse == new.sse
    }

    fn has_the_values(&self, new: &NewServer) -> bool {
        let sorted = |server: &NewServer| {
            let mut values = server.values().to_vec();
            values.sort();
            values
        };
        sorted(&self.server) == sorted(new)
    }

    /// Why its provider can't have `server` in its place; `None` when it can.
    pub fn refused(&self, dir: &Path, name: &str, server: &NewServer) -> Option<String> {
        let file = self.held.file.as_deref()?;
        let shared = self.folder().is_some();
        if kaels_own(name) {
            return Some(format!("can't change {name}: Kael gives that name to servers of its own"));
        }
        if let Some(why) = files::by_hand(self.held.provider, file, !shared) {
            return Some(files::shown(&why, file, dir));
        }
        if shared && server.adds_a_key(&self.server) {
            return Some(super::KEY_IN_GIT.into());
        }
        self.entry(server).err()
    }

    /// The folder of the project whose shared file it is in.
    fn folder(&self) -> Option<PathBuf> {
        let project = self.held.provider.project_file();
        let file = self.held.file.as_deref().filter(|file| self.place == Place::Project && file.ends_with(project))?;
        file.ancestors().nth(Path::new(project).components().count()).map(Path::to_path_buf)
    }

    /// How its provider writes `new`.
    fn entry(&self, new: &NewServer) -> Result<Json, String> {
        let table = |table: Map<String, Value>| serde_json::from_value(Value::Object(table)).map_err(|e| e.to_string());
        match self.held.provider {
            Provider::Claude => Ok(new.to_json()),
            Provider::Codex => table(entries::of_codex(new, Some(&self.server))?),
            Provider::Antigravity => entries::of_antigravity(new, Some(&self.server)),
            Provider::Grok => table(entries::of_grok(new, Some(&self.server))?),
        }
    }

    /// Puts `server` in its place. The file it is in then.
    pub(super) fn change(&self, dir: &Path, name: &str, server: &NewServer, stop: &Stop) -> Result<PathBuf, Failure> {
        let file = self.held.file.clone().ok_or("it is not in a file of yours")?;
        if stop.load(Ordering::Relaxed) {
            return Err("you stopped it".into());
        }
        if let Some(why) = self.refused(dir, name, server) {
            return Err(why.into());
        }
        let now = || Self::read(dir, name, &self.held, self.place);
        if !now().is_ok_and(|now| now == *self) {
            return Err("it was changed in the meantime: open it again".into());
        }
        let folder = self.folder();
        if folder.as_deref().is_some_and(|folder| leads_out(&file, folder)) {
            return Err("it is behind a link that leads out of the project: change it by hand".into());
        }
        let shared = [ProjectFile::Shared, ProjectFile::Codex].into_iter().find(|shared| shared.name() == self.held.provider.project_file()).zip(folder.as_deref());
        let before = shared.map(|(_, folder)| mcp_project_servers::read(folder, &[]).servers).unwrap_or_default();
        self.write(&file, folder.is_none(), name, server)?;
        for _ in 0..if self.held.provider == Provider::Claude && folder.is_none() { LOOKS } else { 0 } {
            std::thread::sleep(A_MOMENT);
            if now().is_ok_and(|now| now == *self) {
                self.write(&file, true, name, server)?;
            }
        }
        if !now().is_ok_and(|now| now.is(server) && now.others.iter().all(|other| self.others.contains(other))) {
            return Err(half(format!("{} has it in another way than you wrote it: look it over", file.display())));
        }
        let had_a_yes = |(shared, folder): &(ProjectFile, &Path)| before.iter().any(|old| old.name == name && old.file == *shared && old.is_in(folder) && old.approval == Approval::Approved);
        if let Some((shared, folder)) = shared.filter(had_a_yes) {
            let user = mcp_project_servers::user_dir(dir).ok_or_else(|| waits("there is no folder to keep it in".into()))?;
            mcp_provider_cli::approved(&user, folder, name, shared, &before).map_err(waits)?;
        }
        Ok(file)
    }

    fn write(&self, file: &Path, own: bool, name: &str, new: &NewServer) -> Result<(), String> {
        let other_kind = is_a_url(&self.server) != is_a_url(new);
        let mut keys: Vec<&str> = Vec::new();
        for (changes, its) in [(!self.is_there(new), &TARGET[..]), (other_kind || !self.has_the_values(new), &VALUES), (other_kind, &OF_ONE_KIND)] {
            keys.extend(its.iter().filter(|_| changes));
        }
        let mut entry = self.entry(new)?;
        let entry = entry.as_object_mut().ok_or("it has no settings")?;
        if !other_kind && !is_a_url(new) {
            keys.retain(|key| !["type", "transport"].contains(key));
        }
        entry.retain(|key, _| keys.contains(&key.as_str()));
        if file.extension().is_some_and(|ext| ext == "toml") {
            let entry = entry.iter().map(|(key, value)| Ok((key.clone(), serde_json::to_value(value).map_err(|e| e.to_string())?))).collect::<Result<_, String>>()?;
            return super::change(file, own, |text| toml_tables::set(text, "mcp_servers", name, &keys, &entry));
        }
        json_file::update(file, own, |root| {
            let mut there = root;
            for key in self.lists.iter().map(String::as_str).chain([name]) {
                there = there.get_mut(key).and_then(Json::as_object_mut).ok_or_else(|| format!("`{name}` is not in {}", file.display()))?;
            }
            there.retain(|key, _| !keys.contains(&key.as_str()) || entry.contains_key(key));
            there.extend(entry.drain(..));
            Ok(())
        })
    }
}

fn is_a_url(server: &NewServer) -> bool {
    matches!(server.spec, McpSpec::Http { .. })
}

/// All that the file of `held` has for `name`, and the tables that it stands in.
fn whole(dir: &Path, name: &str, held: &Held, place: Place) -> Result<(Vec<String>, Map<String, Value>), String> {
    let file = held.file.as_deref().ok_or("is not in a file of yours")?;
    let shared = place == Place::Project && file.ends_with(held.provider.project_file());
    let config = settings(file, !shared)?.unwrap_or_default();
    let at = |lists: Vec<String>| {
        let list = lists.iter().fold(&config, |at, key| &at[key.as_str()]);
        list[name].as_object().cloned().map(|entry| (lists, entry))
    };
    let found = match held.provider {
        Provider::Codex | Provider::Grok => at(vec!["mcp_servers".into()]),
        Provider::Claude if place == Place::Project && !shared => {
            folder_keys(dir).into_iter().map(|folder| vec!["projects".into(), folder, "mcpServers".into()]).find_map(at)
        }
        _ => at(vec!["mcpServers".into()]),
    };
    found.ok_or_else(|| "is not there any more".to_string())
}
