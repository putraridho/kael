//! Export a session to a file and import it back, into any project.

use std::path::{Path, PathBuf};

use super::*;
use crate::application::ports::SessionStore;
use crate::domain::saved_session::SavedSession;
use crate::domain::session::Sessions;
use kael_shared::application::host::Host;


/// The session as a file anyone can carry to another machine: the saved-session format
/// itself, which `import` reads back. Secrets are masked in the exported copy.
pub fn export_to(store: &dyn SessionStore, host: &dyn Host, entry: &LibraryEntry, dest: &Path) -> std::io::Result<()> {
    if dest.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} exists already", dest.display())));
    }
    let mut saved = entry.saved.clone();
    saved.sessions = saved.sessions.for_someone_else();
    let mut value: serde_json::Value = serde_json::from_str(&store.render_session(&saved))
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    redact_export(&mut value);
    host.write_private(dest, &value.to_string())
}

/// Mask strings before serializing, so escaping cannot hide secrets or break JSON.
fn redact_export(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => *text = kael_shared::domain::redact::redact(text),
        serde_json::Value::Array(values) => values.iter_mut().for_each(redact_export),
        serde_json::Value::Object(values) => values.values_mut().for_each(redact_export),
        _ => {}
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportError {
    Unreadable(String),
    NotASession(String),
    Empty,
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable(m) => write!(f, "cannot read the file: {m}"),
            Self::NotASession(m) => write!(f, "that is not a Kael session file: {m}"),
            Self::Empty => f.write_str("the session has no turns"),
        }
    }
}

/// Add an exported session to `project_dir`'s sessions (it becomes resumable there, and
/// keeps its time). Returns the new session file.
pub fn import_file(store: &dyn SessionStore, host: &dyn Host, state_dir: &Path, project_dir: &Path, source: &Path, now_ms: u64) -> Result<PathBuf, ImportError> {
    let text = std::fs::read_to_string(source).map_err(|e| ImportError::Unreadable(e.to_string()))?;
    let saved = store.parse_session(&text).map_err(ImportError::NotASession)?;
    adopt(store, host, state_dir, project_dir, saved, now_ms)
}

/// Store `saved` as a session of `project_dir`.
pub fn adopt(store: &dyn SessionStore, _host: &dyn Host, state_dir: &Path, project_dir: &Path, mut saved: SavedSession, now_ms: u64) -> Result<PathBuf, ImportError> {
    if saved.sessions.turns() == 0 {
        return Err(ImportError::Empty);
    }
    let project = store.project_key(project_dir);
    if project != saved.project {
        saved.sessions.keep_where_its_files_were(&saved.project);
    }
    saved.project = project;
    saved.sessions = strip_cli_ids(saved.sessions);
    let path = store.new_session_file(state_dir, project_dir, now_ms);
    let at = store.save_session(state_dir, &path, &saved, None).map_err(|e| ImportError::Unreadable(e.to_string()))?;
    Ok(at.key)
}

/// The same dialogue with no provider CLI session ids and nobody marked as caught up, so
/// the first turn on any provider is handed the whole conversation.
fn strip_cli_ids(old: Sessions) -> Sessions {
    let mut fresh = old.forked(old.turns());
    fresh.set_name(old.name());
    fresh.allow_unseen(false);
    fresh
}
