//! The session library: every saved session of every project, searched, listed with its
//! marks (tags, pinned, archived), exported to a file and imported back, measured and
//! cleaned. Pure over a state folder, so each rule is a unit test on a temp folder; the
//! `/sessions` command in the REPL only maps text onto these functions.

pub mod marks;
pub mod query;
pub mod search;
pub mod transfer;
pub mod upkeep;

use std::path::{Path, PathBuf};

use kael_backend::ProviderId;
use crate::domain::saved_session::SavedSession;
use crate::application::ports::SessionStore;
use crate::domain::session_meta::Meta;

/// One day in milliseconds, the unit of the library's age filters.
pub const DAY_MS: u64 = 86_400_000;

/// One saved session found on disk, with what is said about it.
#[derive(Debug, Clone)]
pub struct LibraryEntry {
    pub path: PathBuf,
    pub saved: SavedSession,
    pub bytes: u64,
    pub meta: Meta,
}

impl LibraryEntry {
    pub fn title(&self) -> String {
        self.saved.sessions.title().unwrap_or_else(|| "(no message)".to_string())
    }

    /// Everything searchable about the session, lower-cased, one line per piece.
    fn haystack(&self) -> Vec<String> {
        let mut lines = vec![self.title().to_lowercase()];
        for turn in self.saved.sessions.log() {
            lines.extend(turn.prompt.lines().map(str::to_lowercase));
            lines.extend(turn.written().unwrap_or(&turn.reply).lines().map(str::to_lowercase));
            lines.extend(turn.tools.iter().map(|t| t.to_lowercase()));
            lines.push(format!("{} {}", turn.provider, turn.model).to_lowercase());
        }
        lines
    }

    fn mentions_file(&self, needle: &str) -> bool {
        self.saved.sessions.log().iter().any(|t| t.tools.iter().any(|tool| tool.to_lowercase().contains(needle)))
    }

    fn used(&self, provider: ProviderId) -> bool {
        self.saved.sessions.log().iter().any(|t| t.provider == provider)
    }
}

/// Every saved session, in any project, newest first, with its marks.
pub fn scan_all(store: &dyn SessionStore, state_dir: &Path) -> Vec<LibraryEntry> {
    let meta = store.load_marks(state_dir);
    let mut found: Vec<LibraryEntry> = store
        .scan_all(state_dir)
        .into_iter()
        .filter(|(_, saved, _)| saved.sessions.turns() > 0)
        .map(|(path, saved, bytes)| LibraryEntry { meta: meta.get(&path), path, saved, bytes })
        .collect();
    found.sort_by(|a, b| (b.saved.saved_ms, &b.path).cmp(&(a.saved.saved_ms, &a.path)));
    found
}


#[cfg(test)]
mod tests;
