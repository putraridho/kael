//! Telling this conversation's file changes from another conversation's in the same folder
//! (see [`kael_shared::application::claimed_changes`]): what this one changed is written down
//! as it happens, and a turn leaves out what the others wrote down while it ran.

use std::path::{Path, PathBuf};

use kael_changes::domain::change_set::ChangeSummary;
use kael_changes::domain::turn_activity::TurnActivity;
use kael_shared::application::claimed_changes::{claim, claimed_since, FILE};

use super::Engine;

impl Engine {
    /// The shared record, in the state folder; `None` without a state folder.
    fn claims_record(&self) -> Option<PathBuf> {
        Some(self.settings.as_deref()?.join(FILE))
    }

    /// Write down that this conversation changed `paths` (absolute, or relative to the
    /// session's folder).
    pub(super) fn claim_paths(&self, paths: impl IntoIterator<Item = PathBuf>) {
        let (Some(record), Some(me)) = (self.claims_record(), self.conversation_key()) else { return };
        let files: Vec<PathBuf> = paths.into_iter().map(|p| if p.is_absolute() { p } else { self.dir.join(p) }).collect();
        claim(self.host.as_ref(), &record, &me, &files);
    }

    /// Write down the paths the edit tools of one attempt named.
    pub(super) fn claim_tools(&self, tools: &[String]) {
        self.claim_paths(TurnActivity::from_tools(tools).written.into_iter().map(PathBuf::from));
    }

    /// Write down the files of `summaries` (a turn's changes, or what an undo put back).
    pub(super) fn claim_summaries<'a>(&self, summaries: impl IntoIterator<Item = &'a ChangeSummary>) {
        let Some(root) = self.working_tree.as_ref().and_then(|t| t.repo_root(&self.dir)) else { return };
        let files = summaries.into_iter().flat_map(|s| &s.files).flat_map(|f| std::iter::once(&f.path).chain(&f.old_path));
        self.claim_paths(files.map(|rel| root.join(Path::new(rel))).collect::<Vec<_>>());
    }

    /// `activity` with the files other conversations claimed since this turn started.
    pub(super) fn with_others(&self, mut activity: TurnActivity) -> TurnActivity {
        let Some(record) = self.claims_record() else { return activity };
        let me = self.conversation_key().unwrap_or_default();
        activity.others = claimed_since(self.host.as_ref(), &record, self.turn_started_ms, &me).into_iter().map(|p| p.to_string_lossy().into_owned()).collect();
        activity
    }

    /// The files of `changes`, made by the turn that started at logged turn `turn`, that
    /// another conversation says it changed since that turn began. Both changed them, so what
    /// was there before the turn lacks the other's edits: putting it back would lose them.
    pub(super) fn also_changed_elsewhere(&self, changes: &ChangeSummary, turn: Option<usize>) -> Vec<String> {
        let (Some(record), Some(root)) = (self.claims_record(), self.working_tree.as_ref().and_then(|t| t.repo_root(&self.dir))) else {
            return Vec::new();
        };
        let asked = turn.and_then(|t| self.sessions.log().get(t)).map(|r| r.shown.asked_ms).filter(|ms| *ms > 0);
        let since = asked.map_or(self.turn_started_ms, |ms| ms.min(self.turn_started_ms));
        let me = self.conversation_key().unwrap_or_default();
        let theirs: Vec<PathBuf> = claimed_since(self.host.as_ref(), &record, since, &me).iter().map(|p| real(p)).collect();
        if theirs.is_empty() {
            return Vec::new();
        }
        changes.files.iter().flat_map(|f| std::iter::once(&f.path).chain(&f.old_path)).filter(|rel| theirs.contains(&real(&root.join(Path::new(rel))))).cloned().collect()
    }
}

/// `path` with the links in its folder followed, whether or not the file itself is still there.
fn real(path: &Path) -> PathBuf {
    match (path.parent().and_then(|p| std::fs::canonicalize(p).ok()), path.file_name()) {
        (Some(folder), Some(name)) => folder.join(name),
        _ => path.to_path_buf(),
    }
}
