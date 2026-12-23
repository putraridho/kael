//! Where the marks of the sessions live: the session database (once in
//! `<state>/session-meta.json`, which the database takes in on first use). The marks
//! themselves are [`crate::domain::session_meta`].

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::domain::session_meta::{Meta, MetaStore};

const FILE: &str = "session-meta.json";

#[derive(Serialize, Deserialize)]
struct MetaWire {
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    archived: bool,
}

impl From<MetaWire> for Meta {
    fn from(value: MetaWire) -> Self {
        Self { tags: value.tags, pinned: value.pinned, archived: value.archived }
    }
}

impl From<&Meta> for MetaWire {
    fn from(value: &Meta) -> Self {
        Self { tags: value.tags.clone(), pinned: value.pinned, archived: value.archived }
    }
}

/// The marks of the old store's file (`<state>/session-meta.json`), read once when the
/// session database takes it in; none when the file is missing or unreadable.
pub fn load_file(state_dir: &Path) -> MetaStore {
    let entries: BTreeMap<String, MetaWire> = std::fs::read_to_string(state_dir.join(FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    MetaStore::from_entries(entries.into_iter().map(|(key, value)| (key, value.into())).collect())
}

/// The marks kept in `state_dir`'s session database; none when it can't be read.
pub fn load(state_dir: &Path) -> MetaStore {
    super::session_db::open(state_dir).and_then(|db| super::session_db::marks(&db)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jev-meta-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_damaged_old_file_means_no_marks_not_an_error() {
        let dir = temp("damaged");
        std::fs::write(dir.join(FILE), "{ nope").unwrap();
        assert!(!load_file(&dir).is_pinned(Path::new("x/1-1.json")));
        assert!(!load(&dir).is_pinned(Path::new("x/1-1.json")));
    }
}
