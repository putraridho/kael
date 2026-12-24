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

/// Write the marks back to the session database.
pub fn save(state_dir: &Path, marks: &MetaStore) -> std::io::Result<()> {
    let mut db = super::session_db::open(state_dir)?;
    super::session_db::save_marks(&mut db, marks)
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
    fn marks_survive_a_reload_and_blank_ones_are_forgotten() {
        let dir = temp("roundtrip");
        let session = Path::new("/s/abc/100-1.json");
        let mut store = load(&dir);
        store.update(session, |m| {
            m.pinned = true;
            m.tags = vec!["b".into(), "a".into(), "b".into()];
        });
        save(&dir, &store).unwrap();
        let again = load(&dir);
        assert_eq!(again.get(session), Meta { tags: vec!["a".into(), "b".into()], pinned: true, archived: false });
        let mut again = again;
        again.update(session, |m| *m = Meta::default());
        save(&dir, &again).unwrap();
        assert!(load(&dir).entries().is_empty());
    }

    #[test]
    fn a_damaged_old_file_means_no_marks_not_an_error() {
        let dir = temp("damaged");
        std::fs::write(dir.join(FILE), "{ nope").unwrap();
        assert!(!load_file(&dir).is_pinned(Path::new("x/1-1.json")));
        assert!(!load(&dir).is_pinned(Path::new("x/1-1.json")));
    }
}
