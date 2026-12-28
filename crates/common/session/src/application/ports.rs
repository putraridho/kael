//! The door the use cases have to where sessions are kept: the saved sessions of every
//! project and their marks.
//!
//! Owns the ports ([`SessionStore`], [`PlanStore`]). Use cases receive it through their constructor or as a
//! parameter; the composition roots pass the real adapter,
//! [`crate::infrastructure::session_file::DbSessions`], and tests pass their own.

use std::path::{Path, PathBuf};

use crate::domain::own_chat::{ChatNow, OwnChat};
use crate::domain::saved_session::{ResumeError, SavedSession, SessionEntry};
use crate::domain::session::Sessions;
use crate::domain::session_meta::{Meta, MetaStore};
use crate::domain::work_plan::WorkPlan;

/// Where a save went: the key the session is stored under (a fresh one when someone else
/// had saved it since it was read) and its revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedAt {
    pub key: PathBuf,
    pub rev: u64,
}

/// Where saved sessions live and how they are read, listed, saved and marked.
pub trait SessionStore: Send + Sync {
    /// Render a session in the saved-session file format (exports).
    fn render_session(&self, saved: &SavedSession) -> String;
    /// Parse a saved-session file.
    fn parse_session(&self, text: &str) -> Result<SavedSession, String>;
    /// The project folder as sessions are keyed by it.
    fn project_key(&self, dir: &Path) -> String;
    /// A fresh session key for the project.
    fn new_session_file(&self, state_dir: &Path, project_dir: &Path, now_ms: u64) -> PathBuf;
    /// Save `saved` under `key`; `base` is the revision it was read at (`None` when new).
    /// A session saved by someone else since goes under a fresh key: never overwritten.
    fn save_session(&self, state_dir: &Path, key: &Path, saved: &SavedSession, base: Option<u64>) -> std::io::Result<SavedAt>;
    /// Keep `mode` as the one the session under `key` was left in, and nothing else: whoever has
    /// it open saves over it as before. False when there is no such session.
    fn leave_in(&self, state_dir: &Path, key: &Path, mode: kael_backend::Mode) -> std::io::Result<bool>;
    /// The mode the session under `key` was left in, by whichever program.
    fn left_in(&self, key: &Path) -> Option<kael_backend::Mode>;
    /// Have `rename` name the session under `key`, and change nothing else of it: whoever has it
    /// open saves over it as before. False when there is no such session.
    fn name_in(&self, state_dir: &Path, key: &Path, rename: &mut dyn FnMut(&mut Sessions)) -> std::io::Result<bool>;
    /// The revision of the session stored under `key`.
    fn revision(&self, key: &Path) -> Option<u64>;
    /// The most recent session of the project other than `current`.
    fn load_latest(&self, state_dir: &Path, project_dir: &Path, now_ms: u64, current: Option<&Path>) -> Result<(PathBuf, SavedSession), ResumeError>;
    /// Every usable saved session of the project other than `current`, newest first.
    fn list_sessions(&self, state_dir: &Path, project_dir: &Path, now_ms: u64, current: Option<&Path>) -> Vec<SessionEntry>;
    /// The title of the first of [`Self::list_sessions`] and when it was last saved, without
    /// reading the sessions.
    fn first_listed(&self, state_dir: &Path, project_dir: &Path, current: Option<&Path>) -> Option<(String, u64)>;
    /// Load one session of the project.
    fn load_path(&self, project_dir: &Path, path: &Path) -> Result<SavedSession, ResumeError>;
    /// Load the session under `path` whichever project it was saved in: one whose folder is
    /// gone (its worktree was removed) and that carries on in another.
    fn load_moved(&self, path: &Path) -> Result<SavedSession, ResumeError>;
    /// What `chat`, one a provider's own app keeps of the project, holds now; `None` when it can't be read.
    fn own_chat_now(&self, _chat: &OwnChat, _project_dir: &Path) -> Option<ChatNow> {
        None
    }
    /// Remember that the conversation a provider's CLI calls `id` is Kael's, before any session that
    /// goes on in it is saved: it is never offered as one started in the provider's app.
    fn note_thread(&self, _state_dir: &Path, _id: &str) -> std::io::Result<()> {
        Ok(())
    }
    /// Every saved session of every project, newest first: `(key, session, size)`.
    fn scan_all(&self, state_dir: &Path) -> Vec<(PathBuf, SavedSession, u64)>;
    /// Delete the session under `key`; true when there was one.
    fn delete_session(&self, state_dir: &Path, key: &Path) -> bool;
    /// The marks kept in `state_dir`.
    fn load_marks(&self, state_dir: &Path) -> MetaStore;
    /// Change the marks of `sessions` as they are now, all or none: what another program
    /// marks meanwhile, on these or on others, is kept.
    fn change_marks(&self, state_dir: &Path, sessions: &[PathBuf], change: &dyn Fn(&mut Meta)) -> std::io::Result<()>;
}

/// Where the plans of conversations are kept, each under its conversation's key. A store that does
/// not remember how turns found the plan leaves the last three out.
pub trait PlanStore: Send + Sync {
    /// The plan of `conversation`; `None` when it never had one.
    fn load(&self, conversation: &str) -> std::io::Result<Option<WorkPlan>>;
    /// Change the plan with `edit`, which sees every change made before it and which no other
    /// program's change cuts through. Returns the plan as it is then.
    fn change(&self, conversation: &str, edit: &mut dyn FnMut(&mut WorkPlan)) -> std::io::Result<WorkPlan>;
    /// A turn asked at `asked_ms` begins: remember the plan as it is now.
    fn note_turn(&self, _conversation: &str, _asked_ms: u64) -> std::io::Result<()> {
        Ok(())
    }
    /// The plan as the turn asked at `asked_ms` found it; `None` when there was none, or when that
    /// turn is older than what is remembered.
    fn at_turn(&self, _conversation: &str, _asked_ms: u64) -> std::io::Result<Option<WorkPlan>> {
        Ok(None)
    }
    /// `copy` goes on from `conversation`, whose turns it has up to the one asked at `last_ms`: it
    /// remembers the same of those.
    fn copy_turns(&self, _conversation: &str, _copy: &str, _last_ms: u64) -> std::io::Result<()> {
        Ok(())
    }
}
