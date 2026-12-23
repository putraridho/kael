//! The session's file checkpoints: what each turn that changed files did, with the logged
//! turn it belongs to, so a rewind knows which checkpoints to undo.

use std::collections::HashMap;

use kael_changes::domain::change_set::ChangeSummary;
use kael_changes::domain::snapshot::Stamp;
use kael_session::domain::work_plan::StepStates;

/// What one turn changed, and the logged turn (counted from 0) it started at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub turn: usize,
    pub changes: ChangeSummary,
    /// Where the steps of the plan it moved had stood.
    pub plan: StepStates,
}

/// Every checkpoint of the session, oldest first. Turns logged before `known_from` (a
/// reopened session) have none that are known, so they cannot be rewound.
#[derive(Debug, Clone, Default)]
pub struct Checkpoints {
    list: Vec<ChangeSummary>,
    turns: Vec<usize>,
    plans: Vec<StepStates>,
    known_from: usize,
}

impl Checkpoints {
    /// The changes, oldest first.
    pub fn as_slice(&self) -> &[ChangeSummary] {
        &self.list
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn last(&self) -> Option<&ChangeSummary> {
        self.list.last()
    }

    pub fn last_mut(&mut self) -> Option<&mut ChangeSummary> {
        self.list.last_mut()
    }

    /// The first logged turn whose files are known.
    pub fn known_from(&self) -> usize {
        self.known_from
    }

    /// Adds what the turn that started at logged turn `turn` changed.
    pub fn push(&mut self, checkpoint: Checkpoint) {
        self.turns.push(checkpoint.turn);
        self.plans.push(checkpoint.plan);
        self.list.push(checkpoint.changes);
    }

    /// Takes the newest checkpoint off.
    pub fn pop(&mut self) -> Option<Checkpoint> {
        let changes = self.list.pop()?;
        let turn = self.turns.pop().unwrap_or(self.known_from);
        let plan = self.plans.pop().unwrap_or_default();
        Some(Checkpoint { turn, changes, plan })
    }

    /// The newest checkpoint's turn, when it is at or after logged turn `turn`.
    pub fn newest_from(&self, turn: usize) -> Option<usize> {
        self.turns.last().copied().filter(|t| *t >= turn)
    }

    /// The checkpoints of the turns logged at or after `turn`, oldest first.
    pub fn from_turn(&self, turn: usize) -> impl Iterator<Item = &ChangeSummary> {
        self.list.iter().zip(&self.turns).filter(move |(_, t)| **t >= turn).map(|(c, _)| c)
    }

    /// Gives the `newest` checkpoints' added files the stamps they have `now`: their files were
    /// just written again (a redo), so they look new although they are as the turns left them.
    pub fn restamp_newest(&mut self, newest: usize, now: &HashMap<String, Stamp>) {
        let from = self.list.len().saturating_sub(newest);
        for changes in self.list.iter_mut().skip(from) {
            for (path, stamp) in &mut changes.added_stamps {
                if let Some(fresh) = now.get(path) {
                    *stamp = *fresh;
                }
            }
        }
    }

    /// Forgets every checkpoint; the turns logged before `known_from` have none known.
    pub fn start_over(&mut self, known_from: usize) {
        self.list.clear();
        self.turns.clear();
        self.plans.clear();
        self.known_from = known_from;
    }

    /// Takes `files` out of every checkpoint (they were put back from outside), and drops
    /// the checkpoints left with none.
    pub fn forget_files(&mut self, files: &[String]) {
        let mut turns = std::mem::take(&mut self.turns).into_iter();
        let mut plans = std::mem::take(&mut self.plans).into_iter();
        let list = std::mem::take(&mut self.list);
        for mut changes in list {
            let turn = turns.next().unwrap_or(self.known_from);
            let plan = plans.next().unwrap_or_default();
            changes.files.retain(|f| !files.contains(&f.path));
            if !changes.files.is_empty() {
                self.push(Checkpoint { turn, changes, plan });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_changes::domain::file_change::{ChangeStatus, FileChange};

    fn changed(paths: &[&str]) -> ChangeSummary {
        ChangeSummary {
            files: paths.iter().map(|p| FileChange { path: (*p).into(), status: ChangeStatus::Modified, added: 1, removed: 0, old_path: None }).collect(),
            ..ChangeSummary::default()
        }
    }

    #[test]
    fn each_checkpoint_keeps_the_turn_it_belongs_to() {
        let mut c = Checkpoints::default();
        c.push(Checkpoint { turn: 0, changes: changed(&["a"]), plan: Default::default() });
        c.push(Checkpoint { turn: 3, changes: changed(&["b"]), plan: Default::default() });
        assert_eq!(c.from_turn(1).count(), 1);
        assert_eq!(c.newest_from(2), Some(3));
        assert_eq!(c.newest_from(4), None);
        assert_eq!(c.pop().map(|p| p.turn), Some(3));
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn files_put_back_from_outside_leave_their_checkpoints() {
        let mut c = Checkpoints::default();
        c.push(Checkpoint { turn: 0, changes: changed(&["a"]), plan: Default::default() });
        c.push(Checkpoint { turn: 2, changes: changed(&["a", "b"]), plan: Default::default() });
        c.forget_files(&["a".to_owned()]);
        assert_eq!(c.len(), 1);
        assert_eq!(c.pop().map(|p| (p.turn, p.changes.files.len())), Some((2, 1)));
    }
}
