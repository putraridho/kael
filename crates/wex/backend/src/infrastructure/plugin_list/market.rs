//! What a marketplace of Claude Code's says of a plugin besides where to get it: its entry can
//! bring hooks, servers and other parts that no file of the plugin has.
//! <https://code.claude.com/docs/en/plugins/marketplace-reference.md>

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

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

struct Market {
    list: Value,
    /// Its folder, when that is one of this computer.
    here: Option<PathBuf>,
}

/// The marketplaces that Claude Code knows, each read once.
#[derive(Default)]
pub(super) struct Markets {
    known: Vec<Value>,
    read: BTreeMap<String, Option<Market>>,
}

impl Markets {
    /// Those in `plugins`, the folder that Claude Code keeps plugins in.
    pub fn of(plugins: &Path) -> Self {
        let files = ["known_marketplaces.json", "known_marketplaces_claudeai.json"];
        Self { known: files.iter().filter_map(|file| settings(&plugins.join(file), true).ok().flatten()).collect(), read: BTreeMap::new() }
    }

    /// The folder of the marketplace `name`, or of what is here of it.
    pub fn root(&self, name: &str) -> Option<PathBuf> {
        place(self.known.iter().find_map(|known| known.get(name))?).map(|(_, root)| root)
    }

    /// Whether the marketplace `name` is a folder of this computer.
    pub fn is_here(&self, name: &str) -> bool {
        self.known.iter().find_map(|known| known.get(name)).is_some_and(is_a_folder)
    }

    /// The entry of the plugin `id`; `None` when it can't be told what it says.
    pub fn entry(&mut self, id: &str) -> Option<Entry> {
        let (name, market) = id.rsplit_once('@')?;
        let known = &self.known;
        let market = self.read.entry(market.into()).or_insert_with(|| known.iter().find_map(|known| known.get(market)).and_then(Market::of)).as_ref()?;
        let whole = market.list["plugins"].as_array()?.iter().find(|entry| entry["name"] == name)?.clone();
        let in_place = match (&market.here, whole["source"].as_str()) {
            (Some(root), Some(source)) => Some(below(root, source, market.list["metadata"]["pluginRoot"].as_str())?),
            _ => None,
        };
        Some(Entry { whole, in_place })
    }
}

/// The folder of the plugin `id` in what is here of its marketplace, for Grok: it looks by the
/// name, whatever the list says.
/// FOUND with grok 1.0.116 (2026-12-25).
pub(super) fn by_name(root: &Path, name: &str) -> Option<PathBuf> {
    ["plugins", "external_plugins"].iter().map(|kind| root.join(kind).join(name)).find(|folder| folder.is_dir())
}

impl Market {
    /// The marketplace that `known` says is there, a folder or only its list.
    fn of(known: &Value) -> Option<Self> {
        let (list, root) = place(known)?;
        let here = is_a_folder(known).then_some(root);
        Some(Self { list: settings_up_to(&list, MOST_BYTES).ok().flatten()?, here })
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
/// name in the folder that the marketplace has for its plugins.
fn below(root: &Path, source: &str, plugins: Option<&str>) -> Option<PathBuf> {
    let path = plugins.filter(|_| !source.contains('/')).map_or_else(|| PathBuf::from(source), |plugins| Path::new(plugins).join(source));
    let plain = |part| matches!(part, Component::Normal(_) | Component::CurDir);
    path.components().all(plain).then(|| root.join(path))
}
