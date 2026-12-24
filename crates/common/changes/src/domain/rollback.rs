//! Which files someone else put back to how they were before a turn, such as an editor
//! restoring a checkpoint. A plain later edit is not a rollback.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::domain::change_set::ChangeSummary;
use crate::domain::file_change::{ChangeStatus, FileChange};

/// The working tree now, as far as the turns' files go.
pub struct Now<'a> {
    /// Which of those files are tracked, and which exist at all.
    pub tracked: &'a HashSet<String>,
    pub present: &'a HashSet<String>,
    /// For each tree a turn started or ended at, the paths that differ from it now.
    pub differs: &'a HashMap<String, HashSet<String>>,
}

impl Now<'_> {
    fn is_as_in(&self, tree: &str, path: &str) -> bool {
        self.tracked.contains(path) && self.differs.get(tree).is_some_and(|d| !d.contains(path))
    }
}

/// One turn's effect on one path.
struct Effect<'a> {
    summary: &'a ChangeSummary,
    existed: bool,
    exists: bool,
}

/// What a change did to each path it names: `(path, existed before, exists after)`. A change
/// to a file git does not track cannot be compared, so it names nothing.
fn effects(change: &FileChange) -> Vec<(&str, bool, bool)> {
    let path = change.path.as_str();
    match change.status {
        ChangeStatus::Added => vec![(path, false, true)],
        ChangeStatus::Deleted => vec![(path, true, false)],
        ChangeStatus::Modified => vec![(path, true, true)],
        ChangeStatus::Renamed => {
            let mut both = vec![(path, false, true)];
            both.extend(change.old_path.as_deref().map(|old| (old, true, false)));
            both
        }
        ChangeStatus::ModifiedUntracked => Vec::new(),
    }
}

/// The paths of `history` (oldest first) that no longer are as the latest turn left them and
/// are as they were before some turn that touched them, sorted.
pub fn rolled_back(history: &[ChangeSummary], now: &Now<'_>) -> Vec<String> {
    let mut by_path: BTreeMap<&str, Vec<Effect<'_>>> = BTreeMap::new();
    for summary in history {
        for (path, existed, exists) in summary.files.iter().flat_map(effects) {
            by_path.entry(path).or_default().push(Effect { summary, existed, exists });
        }
    }
    let reverted = |path: &str, turns: &[Effect<'_>]| {
        let Some(latest) = turns.last() else { return false };
        let present = now.present.contains(path);
        let moved = if latest.exists {
            !present || now.differs.get(&latest.summary.after).is_some_and(|d| d.contains(path))
        } else {
            present
        };
        moved && turns.iter().any(|t| if t.existed { now.is_as_in(&t.summary.before, path) } else { !present })
    };
    by_path.iter().filter(|(path, turns)| reverted(path, turns)).map(|(path, _)| path.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(before: &str, after: &str, path: &str, status: ChangeStatus) -> ChangeSummary {
        ChangeSummary {
            files: vec![FileChange { path: path.into(), status, added: 1, removed: 0, old_path: None }],
            before: before.into(),
            after: after.into(),
            added_stamps: HashMap::new(),
            repo_after: Default::default(),
            outside: Default::default(),
        }
    }

    fn set(paths: &[&str]) -> HashSet<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    fn check(history: &[ChangeSummary], present: &[&str], differs: &[(&str, &[&str])]) -> Vec<String> {
        let differs = differs.iter().map(|(tree, paths)| (tree.to_string(), set(paths))).collect();
        let present = set(present);
        rolled_back(history, &Now { tracked: &present, present: &present, differs: &differs })
    }

    #[test]
    fn a_restored_file_is_a_rollback_but_a_later_edit_is_not() {
        let history = [turn("t0", "t1", "a", ChangeStatus::Modified)];
        assert_eq!(check(&history, &["a"], &[("t0", &[]), ("t1", &["a"])]), ["a"]);
        assert!(check(&history, &["a"], &[("t0", &["a"]), ("t1", &["a"])]).is_empty(), "edited further");
        assert!(check(&history, &["a"], &[("t0", &["a"]), ("t1", &[])]).is_empty(), "left as the turn made it");
    }

    #[test]
    fn a_created_file_that_is_gone_and_two_turns_undone_at_once_count() {
        let history = [turn("t0", "t1", "n", ChangeStatus::Added)];
        assert_eq!(check(&history, &[], &[]), ["n"]);
        let history = [turn("t0", "t1", "a", ChangeStatus::Modified), turn("t1", "t2", "a", ChangeStatus::Modified)];
        assert_eq!(check(&history, &["a"], &[("t0", &[]), ("t1", &["a"]), ("t2", &["a"])]), ["a"]);
    }

    #[test]
    fn a_file_a_later_turn_deleted_is_not_a_rollback_while_it_stays_deleted() {
        let history = [turn("t0", "t1", "n", ChangeStatus::Added), turn("t1", "t2", "n", ChangeStatus::Deleted)];
        assert!(check(&history, &[], &[]).is_empty());
    }
}
