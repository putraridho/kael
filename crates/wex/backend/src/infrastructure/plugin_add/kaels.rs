//! Kael's own marketplace: Claude Code and Codex install a plugin only from one, so Kael makes
//! one of the plugins that the person adds from a repository or a folder of their own.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use kael_shared::infrastructure::settings_file;
use serde_json::{json, Map, Value};

use super::{is_a_name, shown, Repo, Source, ToAdd, PATIENCE};
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::settings;
use crate::infrastructure::plugin_list::{is_alike, is_pythons, take_out as take_away};

pub const NAME: &str = "kael";
/// Which folder of the person's each copy was made of, by the plugin's name.
const FOLDERS: &str = "folders.json";
const LIST: &str = ".claude-plugin/marketplace.json";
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

/// What is in `file`, whose text is `text`.
fn table(file: &Path, text: &str) -> Result<Map<String, Value>, String> {
    if text.trim().is_empty() { Ok(Map::new()) } else { serde_json::from_str(text).map_err(|e| format!("Kael can't read {} ({e}). Fix that file, then try again", file.display())) }
}

fn change(user: &Path, edit: impl FnOnce(&mut Vec<Value>)) -> Result<(), String> {
    let file = folder(user).join(LIST);
    settings_file::update(&file, true, |text| {
        let mut list = table(&file, text)?;
        let mut plugins = list.get("plugins").and_then(Value::as_array).cloned().unwrap_or_default();
        edit(&mut plugins);
        list.insert("name".into(), NAME.into());
        list.insert("owner".into(), json!({ "name": "Kael" }));
        list.insert("description".into(), "Plugins that you added in Kael from a repository or a folder".into());
        list.insert("plugins".into(), plugins.into());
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
            match kind {
                Some(kind) if kind.is_dir() => left.push(at),
                _ if is_pythons(&at) => take_away(&at),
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
        let at = |name: &str| folder(user).join(PLUGINS).join(name);
        let (to, new, old) = (at(name), at(&format!(".new-{name}")), at(&format!(".old-{name}")));
        clear(&new)?;
        copy(&plugin.folder, &new).map_err(|e| format!("couldn't copy it: {e}"))?;
        clear(&old)?;
        let has_one = std::fs::rename(&to, &old).is_ok();
        std::fs::rename(&new, &to).map_err(|e| {
            let _ = has_one.then(|| std::fs::rename(&old, &to));
            format!("couldn't put its copy in {}: {e}", to.display())
        })?;
        let _ = clear(&old);
    }
    remember(user, name, if let Source::Folder(folder) = &plugin.offer.source { Some(folder) } else { None })?;
    change(user, |plugins| {
        plugins.retain(|entry| entry["name"] != name.as_str());
        plugins.push(plugin.offer.entry.clone());
    })
}

fn remember(user: &Path, name: &str, made_of: Option<&PathBuf>) -> Result<(), String> {
    let file = folder(user).join(FOLDERS);
    if made_of.is_none() && !file.is_file() {
        return Ok(());
    }
    settings_file::update(&file, true, |text| {
        let mut all = table(&file, text)?;
        all.remove(name);
        all.extend(made_of.map(|folder| (name.to_string(), folder.to_string_lossy().into())));
        serde_json::to_string_pretty(&all).map(|text| text + "\n").map_err(|e| e.to_string())
    })
}

/// The folder that the copy of the plugin `name` was made of; `None` for one of a repository.
pub fn made_of(user: &Path, name: &str) -> Option<PathBuf> {
    let all = settings(&folder(user).join(FOLDERS), true).ok().flatten()?;
    all[name].as_str().map(PathBuf::from)
}

/// Where each plugin there came from, by its name: a repository or a folder of the person's.
pub fn places(user: &Path) -> BTreeMap<String, String> {
    let list = settings(&folder(user).join(LIST), true).ok().flatten().unwrap_or_default();
    let place = |entry: &Value| {
        let (name, source) = (entry["name"].as_str()?, &entry["source"]);
        let repo = || Some(Repo { url: source["url"].as_str()?.into(), at: source["ref"].as_str().map(str::to_string) });
        let place = made_of(user, name).map(|folder| folder.display().to_string()).or_else(|| Some(shown(&repo()?, source["path"].as_str())))?;
        Some((name.to_string(), place))
    };
    list["plugins"].as_array().into_iter().flatten().filter_map(place).collect()
}

/// Whether the plugin `name` there is a copy of a folder.
pub fn is_copied(user: &Path, name: &str) -> bool {
    folder(user).join(PLUGINS).join(name).is_dir()
}

/// Take the plugin called `name` out again.
pub fn take_out(user: &Path, name: &str) -> Result<(), String> {
    if !is_a_name(name) {
        return Err("that is no plugin's name".into());
    }
    change(user, |plugins| plugins.retain(|entry| entry["name"] != name))?;
    remember(user, name, None)?;
    ["", ".new-", ".old-"].iter().try_for_each(|before| clear(&folder(user).join(PLUGINS).join(format!("{before}{name}"))))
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
            () if entry.file_name() == ".git" || is_pythons(&entry.path()) => {}
            () if kind.is_dir() => {
                copy(&entry.path(), &to)?;
                let _ = std::fs::remove_dir(&to);
            }
            () if kind.is_file() => std::fs::copy(entry.path(), to).map(drop)?,
            #[cfg(unix)]
            () if kind.is_symlink() => std::os::unix::fs::symlink(std::fs::read_link(entry.path())?, to)?,
            () => {}
        }
    }
    Ok(())
}
