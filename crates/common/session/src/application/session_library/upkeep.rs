//! Disk use, cleaning and migration of legacy session files.

use std::path::Path;

use super::*;
use crate::application::ports::SessionStore;
use kael_shared::application::host::Host;


/// What the sessions take on disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiskUse {
    pub sessions: usize,
    pub bytes: u64,
    pub pinned: usize,
    pub archived: usize,
    /// `(project, sessions, bytes)`, biggest first.
    pub by_project: Vec<(String, usize, u64)>,
}

pub fn disk_use(entries: &[LibraryEntry]) -> DiskUse {
    let mut out = DiskUse::default();
    for e in entries {
        out.sessions += 1;
        out.bytes += e.bytes;
        out.pinned += usize::from(e.meta.pinned);
        out.archived += usize::from(e.meta.archived);
        match out.by_project.iter_mut().find(|(p, ..)| *p == e.saved.project) {
            Some((_, n, b)) => {
                *n += 1;
                *b += e.bytes;
            }
            None => out.by_project.push((e.saved.project.clone(), 1, e.bytes)),
        }
    }
    out.by_project.sort_by_key(|b| std::cmp::Reverse(b.2));
    out
}

/// `12.3 KB`.
pub fn human_bytes(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / f64::from(1 << 20)),
        b if b >= 1 << 10 => format!("{:.1} KB", b as f64 / f64::from(1 << 10)),
        b => format!("{b} B"),
    }
}

/// Delete sessions last saved more than `older_than_days` ago, and every session with no
/// turns. Pinned sessions are never deleted. Returns how many went and how many bytes they
/// were.
pub fn clean(store: &dyn SessionStore, state_dir: &Path, older_than_days: u64, now_ms: u64) -> (usize, u64) {
    let mut meta = store.load_marks(state_dir);
    let max_age_ms = older_than_days.saturating_mul(DAY_MS);
    let mut removed = (0, 0);
    for (path, saved, bytes) in store.scan_all(state_dir) {
        if meta.is_pinned(&path) {
            continue;
        }
        let old = now_ms.saturating_sub(saved.saved_ms) > max_age_ms || saved.sessions.turns() == 0;
        if old && store.delete_session(state_dir, &path) {
            meta.forget(&path);
            removed = (removed.0 + 1, removed.1 + bytes);
        }
    }
    let _ = store.save_marks(state_dir, &meta);
    removed
}


/// Sessions saved by 0.2.0 and earlier sat as one file per project, `<hash>.json`. The
/// session database takes those (and every later session file) in when it is first opened,
/// so there is nothing left to move; kept for `/sessions migrate`, it reports nothing moved.
pub fn migrate_legacy(store: &dyn SessionStore, _host: &dyn Host, state_dir: &Path) -> usize {
    let _ = store.load_marks(state_dir);
    0
}
