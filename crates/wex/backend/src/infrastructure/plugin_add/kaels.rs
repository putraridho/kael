//! Kael's own marketplace: Claude Code and Codex install a plugin only from one, so Kael makes
//! one of the plugins that the person adds from a repository or a folder of their own.

use std::path::{Path, PathBuf};
use std::time::Instant;

use kael_shared::infrastructure::settings_file;
use serde_json::{json, Value};

use super::{is_a_name, Source, ToAdd, PATIENCE};
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::settings;
use crate::infrastructure::plugin_list::is_alike;

pub const NAME: &str = "kael";
const LIST: &str = ".claude-plugin/marketplace.json";
const PYTHONS: &str = "__pycache__";
const PLUGINS: &str = "plugins";

pub fn folder(user: &Path) -> PathBuf {
    user.join("plugin-marketplace")
}

/// What its list says of where the plugin is. One in a folder is copied, because Claude Code and
/// Codex take nothing from outside the marketplace.
pub fn source(source: &Source, name: &str) -> Value {
    match source {
        Source::Repo { repo, folder } => {
            let mut said = json!({ "source": "url", "url": repo.url });
            if let Some(folder) = folder {
                (said["source"], said["path"]) = ("git-subdir".into(), folder.as_str().into());
            }
            if let Some(at) = &repo.at {
                said["ref"] = at.as_str().into();
            }
            said
        }
        _ => format!("./{PLUGINS}/{name}").into(),
    }
}

fn change(user: &Path, edit: impl FnOnce(&mut Vec<Value>)) -> Result<(), String> {
    settings_file::update(&folder(user).join(LIST), true, |text| {
        let mut list: Value = if text.trim().is_empty() { json!({}) } else { serde_json::from_str(text).map_err(|e| e.to_string())? };
        let mut plugins = list["plugins"].as_array().cloned().unwrap_or_default();
        edit(&mut plugins);
        list["name"] = NAME.into();
        list["owner"] = json!({ "name": "Kael" });
        list["description"] = "Plugins that you added in Kael from a repository or a folder".into();
        list["plugins"] = plugins.into();
        serde_json::to_string_pretty(&list).map(|text| text + "\n").map_err(|e| e.to_string())
    })
}

/// Whether `plugin` is in the marketplace as it is now.
pub fn has(user: &Path, plugin: &ToAdd) -> bool {
    let list = settings(&folder(user).join(LIST), true).ok().flatten().unwrap_or_default();
    let is_listed = list["plugins"].as_array().is_some_and(|plugins| plugins.contains(&plugin.offer.entry));
    is_listed && (!matches!(plugin.offer.source, Source::Folder(_)) || is_alike(&plugin.folder, &folder(user).join(PLUGINS).join(&plugin.offer.name), Provider::Codex, Instant::now() + PATIENCE))
}

/// Take what Python kept while the plugin ran out of the copy of `plugin` that is there, so that the
/// next AI gets it as it was read.
pub fn clean(user: &Path, plugin: &ToAdd) {
    let root = folder(user).join(PLUGINS).join(&plugin.offer.name);
    let mut left = vec![root.clone()];
    while let Some(at) = left.pop() {
        for entry in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            let (at, kind) = (entry.path(), entry.file_type().ok());
            let is_kept = at.ends_with(PYTHONS) && at.strip_prefix(&root).is_ok_and(|name| !plugin.folder.join(name).exists());
            match kind {
                Some(kind) if kind.is_dir() && is_kept => drop(std::fs::remove_dir_all(&at)),
                Some(kind) if kind.is_dir() => left.push(at),
                _ => {}
            }
        }
    }
}

/// Put `plugin` in the marketplace.
pub fn put(user: &Path, plugin: &ToAdd) -> Result<(), String> {
    let name = &plugin.offer.name;
    let list = settings(&folder(user).join(LIST), true).ok().flatten().unwrap_or_default();
    let names = list["plugins"].as_array().into_iter().flatten().filter_map(|entry| entry["name"].as_str());
    if let Some(other) = names.into_iter().find(|other| other != name && other.eq_ignore_ascii_case(name)) {
        return Err(format!("you added another plugin called {other} in Kael, and one folder can't hold both: delete that one first"));
    }
    if matches!(plugin.offer.source, Source::Folder(_)) {
        let to = folder(user).join(PLUGINS).join(name);
        clear(&to)?;
        copy(&plugin.folder, &to).map_err(|e| format!("couldn't copy it: {e}"))?;
    }
    change(user, |plugins| {
        plugins.retain(|entry| entry["name"] != name.as_str());
        plugins.push(plugin.offer.entry.clone());
    })
}

/// Take the plugin called `name` out again.
pub fn take_out(user: &Path, name: &str) -> Result<(), String> {
    if !is_a_name(name) {
        return Err("that is no plugin's name".into());
    }
    change(user, |plugins| plugins.retain(|entry| entry["name"] != name))?;
    clear(&folder(user).join(PLUGINS).join(name))
}

/// Take away the copy in `folder`.
fn clear(folder: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(folder) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", folder.display())),
        _ => Ok(()),
    }
}

/// Copy the files of a plugin, without its history and what Python kept of it. A link stays one, and leads
/// nowhere where it led out of the plugin.
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (kind, to) = (entry.file_type()?, to.join(entry.file_name()));
        match () {
            () if entry.file_name() == ".git" || kind.is_dir() && entry.file_name() == PYTHONS => {}
            () if kind.is_dir() => copy(&entry.path(), &to)?,
            () if kind.is_file() => std::fs::copy(entry.path(), to).map(drop)?,
            #[cfg(unix)]
            () if kind.is_symlink() => std::os::unix::fs::symlink(std::fs::read_link(entry.path())?, to)?,
            () => {}
        }
    }
    Ok(())
}
