//! What a marketplace of Claude Code's says of a plugin besides where to get it: its entry can
//! bring hooks, servers and other parts that no file of the plugin has.
//! <https://code.claude.com/docs/en/plugins/marketplace-reference.md>

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

use super::parts::Manifest;
use super::{Files, Unpacked};
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::{settings, settings_up_to};

const LIST: &str = ".claude-plugin/marketplace.json";
/// The largest list that is read. The official one has a twentieth of this.
const MOST_BYTES: u64 = 4 * 1024 * 1024;

/// What is known of a plugin from its marketplace.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Entry {
    pub whole: Value,
    /// The folder it is loaded from, in place of an installed copy: one in a marketplace that is
    /// a folder of this computer. It works without being installed.
    /// <https://code.claude.com/docs/en/plugins/loading.md>
    pub in_place: Option<PathBuf>,
}

/// What can be told of a plugin's entry.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Told {
    Entry(Entry),
    /// Claude Code doesn't know the marketplace, or finds no such plugin in it, and then loads nothing.
    /// FOUND with claude 2.1.358 (2026-12-25).
    NoMarket,
    NotListed,
    /// It can't read the marketplace.
    /// FOUND with claude 2.1.358 (2026-12-25), as for the next one.
    NoList,
    /// The marketplace names a folder that is not in it.
    Outside,
    /// Nobody can tell what it says.
    Unknown,
}

struct Market {
    list: Value,
    /// Its folder, when that is one of this computer.
    here: Option<PathBuf>,
}

/// The marketplaces that Claude Code knows, each read once.
#[derive(Default)]
pub(super) struct Markets {
    known: Vec<Value>,
    /// The file that names the person's marketplaces can't be read, or the one for those of claude.ai.
    are_unread: [bool; 2],
    read: BTreeMap<String, Result<Market, Told>>,
}

impl Markets {
    /// Those in `plugins`, the folder that Claude Code keeps plugins in.
    pub fn of(plugins: &Path) -> Self {
        let files = ["known_marketplaces.json", "known_marketplaces_claudeai.json"];
        let read = files.map(|file| settings(&plugins.join(file), true));
        Self { are_unread: read.each_ref().map(Result::is_err), known: read.into_iter().filter_map(|text| text.ok().flatten()).collect(), read: BTreeMap::new() }
    }

    /// The folder of the marketplace `name`, or of what is here of it.
    pub fn root(&self, name: &str) -> Option<PathBuf> {
        place(self.known.iter().find_map(|known| known.get(name))?).map(|(_, root)| root)
    }

    /// Whether the marketplace `name` is a folder of this computer.
    pub fn is_here(&self, name: &str) -> bool {
        self.known.iter().find_map(|known| known.get(name)).is_some_and(is_a_folder)
    }

    /// What the marketplace of the plugin `id` calls it now, one name after the other; empty where it is still
    /// called so. `None` when there are more names than anybody would give one.
    pub fn renamed(&mut self, id: &str) -> Option<Vec<String>> {
        const MOST: usize = 20;
        let (Told::Unknown, Some((name, market))) = (self.entry(id), id.rsplit_once('@')) else { return Some(Vec::new()) };
        let Some(Ok(Market { list, .. })) = self.read.get(market) else { return Some(Vec::new()) };
        let mut names = vec![name.to_string()];
        while let Some(next) = list["renames"][names[names.len() - 1].as_str()].as_str().filter(|next| !names.iter().any(|name| name == next)) {
            if names.len() > MOST {
                return None;
            }
            names.push(next.into());
        }
        Some(names.iter().skip(1).map(|name| format!("{name}@{market}")).collect())
    }

    /// The entry of the plugin `id`.
    pub fn entry(&mut self, id: &str) -> Told {
        let Some((name, market)) = id.rsplit_once('@') else { return Told::Unknown };
        let Some(known) = self.known.iter().find_map(|known| known.get(market)) else {
            return match self.are_unread {
                [true, _] => Told::NoList,
                [_, true] => Told::Unknown,
                _ => Told::NoMarket,
            };
        };
        let market = match self.read.entry(market.into()).or_insert_with(|| Market::of(known)) {
            Ok(market) => market,
            Err(why) => return why.clone(),
        };
        let Some(whole) = market.list["plugins"].as_array().into_iter().flatten().find(|entry| entry["name"] == name).cloned() else {
            return if market.list["renames"].get(name).is_some() { Told::Unknown } else { Told::NotListed };
        };
        let in_place = match (&market.here, whole["source"].as_str()) {
            (Some(root), Some(source)) => match below(root, source, market.list["metadata"]["pluginRoot"].as_str()) {
                Some(folder) => Some(folder),
                None => return Told::Outside,
            },
            _ => None,
        };
        Told::Entry(Entry { whole, in_place })
    }
}

/// What a marketplace says of a plugin that starts nothing and names no part of it.
const ABOUT: [&str; 14] = ["name", "source", "version", "description", "displayName", "author", "homepage", "repository", "license", "keywords", "category", "tags", "defaultEnabled", "relevance"];

/// What Claude Code itself writes among them: where the plugin came from.
/// FOUND with claude 2.1.358 (2026-12-26).
const ITS_OWN: &str = "sourceIsExternal";

/// The plugin `id` in `folder` with what Claude Code's marketplace says of it now, to compare with the
/// one that was read. What Claude Code keeps of that in an install has more in it than the
/// marketplace, and less.
pub(in crate::infrastructure) fn with_what_it_says_now(plugins: &Path, id: &str, folder: &Path) -> Option<Files> {
    let Told::Entry(Entry { whole, .. }) = Markets::of(plugins).entry(id) else { return None };
    Some(Unpacked::read(folder, &whole, Provider::Claude).files)
}

/// The plugins that Claude Code installs with `id` in `folder`, as its manifest and its marketplace name
/// them now; `None` when Kael can't read one of these, since Claude Code can read more.
pub(in crate::infrastructure) fn comes_with_now(plugins: &Path, id: &str, folder: &Path) -> Option<Vec<String>> {
    let Told::Entry(entry) = Markets::of(plugins).entry(id) else { return None };
    let manifest = Manifest::of(folder, Provider::Claude);
    (!manifest.is_unread()).then(|| manifest.comes_with(&entry.whole))
}

/// `entry` as it counts for an installed copy: the parts are those that it had then, which the
/// `install` keeps, until the plugin itself is updated. Only a server that the marketplace has taken
/// out since is gone, and so is an event of hooks, unless the plugin in `folder` has a manifest.
/// When the plugin has a file of servers or of hooks, the old servers stay all the same, and so do the
/// old hooks when none of them is left.
/// FOUND with claude 2.1.358 (2026-12-25).
pub(super) fn as_installed(entry: Value, install: &Value, folder: Option<&Path>) -> Value {
    let (Some(then), Value::Object(mut now)) = (install["entryDeclarations"].as_object(), entry.clone()) else { return plain(entry) };
    let has = |file: &str| folder.is_some_and(|folder| folder.join(file).exists());
    let today = entry;
    now.retain(|key, _| ABOUT.contains(&key.as_str()));
    for (key, value) in then.iter().filter(|(key, _)| *key != ITS_OWN) {
        let key = if key == "relativeSource" { "source" } else { key };
        let has_a_file = match key {
            "mcpServers" if has(".mcp.json") || has("hooks/hooks.json") => None,
            "mcpServers" => Some(false),
            "hooks" if !has(".claude-plugin/plugin.json") => Some(has("hooks/hooks.json")),
            _ => None,
        };
        now.insert(key.into(), has_a_file.map_or_else(|| value.clone(), |has_a_file| still_there(value, &today[key], has_a_file)));
    }
    plain(now.into())
}

/// `entry` without the words that say what holds without them too. An older Claude Code keeps nothing of
/// the entry in an install, and a newer one writes it down later with such words in it: that is no change.
/// FOUND with claude 2.1.260 and 2.1.358 (2026-12-26).
fn plain(mut entry: Value) -> Value {
    if let Some(entry) = entry.as_object_mut() {
        entry.retain(|key, value| !(key == "strict" && *value == true));
        for (kind, word, holds) in [("lspServers", "transport", Value::from("stdio")), ("lspServers", "args", json!([])), ("mcpServers", "args", json!([])), ("monitors", "when", "always".into())] {
            let each: Vec<&mut Value> = match entry.get_mut(kind) {
                Some(Value::Object(all)) => all.values_mut().collect(),
                Some(Value::Array(all)) => all.iter_mut().collect(),
                _ => continue,
            };
            for one in each.into_iter().filter_map(Value::as_object_mut).filter(|one| one.get(word) == Some(&holds)).collect::<Vec<_>>() {
                one.remove(word);
            }
        }
    }
    entry
}

/// Those of the map `then` that the one of `today` names too.
fn still_there(then: &Value, today: &Value, has_a_file: bool) -> Value {
    let (Some(all), true) = (then.as_object(), today.is_null() || today.is_object()) else { return then.clone() };
    let left: serde_json::Map<_, _> = all.iter().filter(|(name, _)| today.get(name).is_some()).map(|(name, one)| (name.clone(), one.clone())).collect();
    if left.is_empty() && has_a_file { then.clone() } else { left.into() }
}

/// The folder of the plugin `id` in what is here of its marketplace, for Grok: it looks by the
/// name, whatever the list says.
/// FOUND with grok 1.0.116 (2026-12-25).
pub(super) fn by_name(root: &Path, name: &str) -> Option<PathBuf> {
    ["plugins", "external_plugins"].iter().map(|kind| root.join(kind).join(name)).find(|folder| folder.is_dir())
}

impl Market {
    /// The marketplace that `known` says is there, a folder or only its list.
    fn of(known: &Value) -> Result<Self, Told> {
        let (list, root) = place(known).ok_or(Told::NoList)?;
        if list.metadata().is_ok_and(|about| about.len() > MOST_BYTES) {
            return Err(Told::Unknown);
        }
        let text = settings_up_to(&list, MOST_BYTES).ok().flatten().unwrap_or_default();
        let is_whole = text["name"].as_str().is_some_and(|name| !name.is_empty() && !name.contains(char::is_whitespace)) && text["owner"]["name"].is_string() && text["plugins"].is_array();
        let here = is_a_folder(known).then_some(root);
        if is_whole { Ok(Self { list: text, here }) } else { Err(Told::NoList) }
    }
}

fn is_a_folder(known: &Value) -> bool {
    matches!(known["source"]["source"].as_str(), Some("directory" | "file"))
}

/// The list of the marketplace that `known` says is there, and its folder.
pub(in crate::infrastructure) fn place(known: &Value) -> Option<(PathBuf, PathBuf)> {
    let at = PathBuf::from(known["installLocation"].as_str()?);
    if at.is_file() {
        let folder = at.parent()?;
        let root = folder.parent().filter(|_| folder.ends_with(".claude-plugin")).unwrap_or(folder).to_path_buf();
        return Some((at, root));
    }
    let list = known["source"]["path"].as_str().filter(|path| path.ends_with(".json")).unwrap_or(LIST);
    Some((at.join(list), at))
}

/// The folder that a plugin's `source` names in the marketplace at `root`: a path from there, or a
/// name in the folder that the marketplace has for its plugins. `None` when it leads out of there,
/// also by a link.
fn below(root: &Path, source: &str, plugins: Option<&str>) -> Option<PathBuf> {
    let path = plugins.filter(|_| !source.contains('/')).map_or_else(|| PathBuf::from(source), |plugins| Path::new(plugins).join(source));
    let plain = |part| matches!(part, Component::Normal(_) | Component::CurDir);
    let named = path.components().filter(|part| *part != Component::CurDir);
    let at = path.components().all(plain).then(|| root.join(named.collect::<PathBuf>()))?;
    let leads_out = at.canonicalize().is_ok_and(|at| !root.canonicalize().is_ok_and(|root| at.starts_with(root)));
    (!leads_out).then_some(at)
}
