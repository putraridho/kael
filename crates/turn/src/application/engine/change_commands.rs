//! `/diff`, `/undo` and `/rewind`: what the last turns changed.

use std::collections::{HashMap, HashSet};

use kael_changes::application::undo_turn::undo_keeping;
use kael_changes::domain::rollback::{rolled_back, Now};
use kael_changes::application::ports::WorkingTree;
use std::sync::Arc;
use kael_changes::domain::change_set::ChangeSummary;
use kael_changes::domain::undo_report::UndoError;
use kael_changes::domain::undo_report::UndoReport;
use super::rewind_commands::Undone;
use super::Engine;

impl Engine {
    /// The working tree the changes of each turn are read from. Without one nothing is
    /// tracked, so `/diff` and `/undo` have nothing to work on.
    pub fn with_working_tree(mut self, tree: Arc<dyn WorkingTree>) -> Self {
        self.working_tree = Some(tree);
        self
    }

    /// What the last turn changed, if it changed anything in a git working tree.
    pub fn last_changes(&self) -> Option<&ChangeSummary> {
        self.last_changes.as_ref()
    }

    /// The turns that changed files, oldest first.
    pub fn change_history(&self) -> &[ChangeSummary] {
        self.checkpoints.as_slice()
    }

    /// Put the working tree back to how it was before checkpoint `number` (1-based, as
    /// `/diff --turn` counts), undoing the newer checkpoints first. Stops at the first
    /// one that cannot be undone and reports how far it got.
    pub fn rewind_to(&mut self, number: usize) -> Result<Vec<UndoReport>, (Vec<UndoReport>, UndoError)> {
        if number == 0 || number > self.checkpoints.len() {
            return Err((Vec::new(), UndoError::NothingToUndo));
        }
        let mut done = Vec::new();
        while self.checkpoints.len() >= number {
            self.last_changes = self.checkpoints.last().cloned();
            match self.undo_last() {
                Ok(r) => done.push(r),
                Err(e) => return Err((done, e)),
            }
        }
        self.last_changes = self.checkpoints.last().cloned();
        Ok(done)
    }

    /// Whether the files of earlier turns were put back from outside since (an editor
    /// restoring a checkpoint). If so every provider session is forgotten, those files stop
    /// being something `/undo` offers, and they are returned. Blocking (a few git runs).
    pub fn notice_rollback(&mut self) -> Vec<String> {
        let files = self.rolled_back_files().unwrap_or_default();
        if files.is_empty() {
            return files;
        }
        self.checkpoints.forget_files(&files);
        self.last_changes = self.checkpoints.last().cloned();
        self.routing.warm = None;
        self.sessions.record_rollback(&files);
        self.save_quietly();
        files
    }

    fn rolled_back_files(&self) -> Option<Vec<String>> {
        let tree = self.working_tree.as_ref()?;
        if self.checkpoints.is_empty() {
            return None;
        }
        let root = tree.repo_root(&self.dir)?;
        let now = tree.snapshot(&self.dir)?;
        let mut differs: HashMap<String, HashSet<String>> = HashMap::new();
        for turn in self.checkpoints.as_slice() {
            for id in [&turn.before, &turn.after] {
                if !differs.contains_key(id) {
                    differs.insert(id.clone(), tree.paths_differing(&root, id, &now.tree)?.into_iter().collect());
                }
            }
        }
        let touched: Vec<&str> = self.checkpoints.as_slice().iter().flat_map(|t| &t.files).flat_map(|f| std::iter::once(&f.path).chain(&f.old_path)).map(String::as_str).collect();
        let tracked = tree.paths_in_tree(&root, &now.tree, &touched)?;
        let mut present = tracked.clone();
        present.extend(now.untracked.keys().cloned());
        Some(rolled_back(self.checkpoints.as_slice(), &Now { tracked: &tracked, present: &present, differs: &differs }))
    }

    /// The user changed the working tree on purpose (a hunk reverted in `/diff --review`):
    /// record the tree as it is now as where the newest checkpoint ended, so `/undo` and
    /// `/rewind` keep working instead of reading the change as someone else's edit.
    /// Returns false when there is no checkpoint or the tree cannot be read.
    pub fn adopt_working_tree(&mut self) -> bool {
        let Some(tree) = &self.working_tree else { return false };
        let Some(now) = tree.snapshot(&self.dir) else { return false };
        let Some(newest) = self.checkpoints.last_mut() else { return false };
        newest.after = now.tree.clone();
        newest.added_stamps = newest.added_stamps.keys().filter_map(|k| now.untracked.get(k).map(|s| (k.clone(), *s))).collect();
        if self.last_changes.is_some() {
            self.last_changes = Some(newest.clone());
        }
        self.save_quietly();
        true
    }

    /// The text diff of the last turn, whole or for one repository-relative path; plain
    /// text, for the UI to colour. `None` when there is no summary or git fails.
    pub fn last_diff(&self, path: Option<&str>) -> Option<String> {
        let c = self.last_changes.as_ref()?;
        self.working_tree.as_ref()?.diff_text(&self.dir, c, path)
    }

    /// Put back what the last turn changed, and only that, if nothing it touched was
    /// edited since (see [`undo`]) or by another conversation while it ran. One level: the summary is consumed on
    /// success. The conversation is told, so the next catch-up is truthful. Blocking
    /// (a few git runs), like any user command.
    pub fn undo_last(&mut self) -> Result<UndoReport, UndoError> {
        let summary = self.last_changes.clone().ok_or(UndoError::NothingToUndo)?;
        let tree = self.working_tree.as_ref().ok_or_else(|| UndoError::Failed("changes are not tracked".into()))?;
        let theirs = self.also_changed_elsewhere(&summary, self.checkpoints.newest_from(0));
        if !theirs.is_empty() {
            return Err(UndoError::ChangedSince(theirs));
        }
        let (report, redo) = undo_keeping(tree.as_ref(), &self.dir, &summary)?;
        self.claim_summaries([&summary]);
        self.last_changes = None;
        let checkpoint = self.checkpoints.pop();
        let reverted = self.quality.prior.as_ref().map(|prior| prior.reverted);
        if let Some(prior) = &mut self.quality.prior {
            prior.reverted = true;
        }
        let plan = checkpoint.as_ref().map(|c| self.plan_before_turn(c.turn)).map(|before| self.put_plan_back(&before)).unwrap_or_default();
        self.undone = checkpoint.zip(redo).map(|(checkpoint, redo)| Undone { checkpoint, redo, plan, reverted });
        self.sessions.record_undo();
        self.save_quietly();
        Ok(report)
    }
}
