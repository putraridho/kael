//! Tags, pin and archive marks on a session.

use std::path::{Path, PathBuf};

use crate::application::ports::SessionStore;


/// A change to one session's marks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    Pin(bool),
    Archive(bool),
    Tag(String),
    Untag(String),
}

/// Apply `mark` to the session file and save the marks.
pub fn mark(store: &dyn SessionStore, state_dir: &Path, session: &Path, mark: &Mark) -> std::io::Result<()> {
    mark_all(store, state_dir, &[session.to_path_buf()], mark)
}

/// Apply `mark` to every one of `sessions`, or to none when it fails.
pub fn mark_all(store: &dyn SessionStore, state_dir: &Path, sessions: &[PathBuf], mark: &Mark) -> std::io::Result<()> {
    store.change_marks(state_dir, sessions, &|m| match mark {
        Mark::Pin(on) => m.pinned = *on,
        Mark::Archive(on) => m.archived = *on,
        Mark::Tag(t) => m.tags.push(t.clone()),
        Mark::Untag(t) => m.tags.retain(|x| x != t),
    })
}
