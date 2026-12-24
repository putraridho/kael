//! Merging onto a main tree the planner has edited but not staged.

use super::{ numbered_repo, replace_line, run_git, temp_dir };
use crate::application::ports::Worktrees;
use crate::infrastructure::git_worktrees::GitWorktrees;

#[test]
fn merge_works_on_top_of_the_planners_unstaged_edit_to_the_same_file() {
    let repo = numbered_repo();
    let wt = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let w = wt.create("w1").unwrap().path;
    replace_line(&w.join("big.txt"), 3, "from-worker");
    let patch = wt.diff(&w).unwrap();
    replace_line(&repo.join("big.txt"), 27, "from-planner");
    wt.apply(&patch).unwrap();
    let merged = std::fs::read_to_string(repo.join("big.txt")).unwrap();
    assert!(merged.contains("from-worker") && merged.contains("from-planner"), "{merged}");
    assert!(
        !merged.contains("line3\n") &&
            !merged.contains("line27\n") &&
            !merged.contains("<<<<<<<")
    );
    assert_eq!(
        run_git(&repo, &["diff", "--cached", "--stat"]).trim(),
        "",
        "the planner's index is not touched"
    );
}

#[test]
fn an_overlapping_unstaged_edit_fails_cleanly_and_says_why() {
    let repo = numbered_repo();
    let wt = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let w = wt.create("w1").unwrap().path;
    replace_line(&w.join("big.txt"), 3, "from-worker");
    std::fs::write(w.join("new.txt"), "hello\n").unwrap();
    let patch = wt.diff(&w).unwrap();
    replace_line(&repo.join("big.txt"), 4, "from-planner"); // inside the worker's hunk, unstaged
    let (status, before) = (
        run_git(&repo, &["status", "--porcelain"]),
        std::fs::read_to_string(repo.join("big.txt")).unwrap(),
    );
    let err = format!("{:#}", wt.apply(&patch).unwrap_err());
    assert!(err.contains("uncommitted edits") && err.contains("nothing was changed"), "{err}");
    assert!(
        !err.contains("conflict with your tree"),
        "the cause is the dirty file, not a conflict: {err}"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("big.txt")).unwrap(),
        before,
        "the file is exactly as it was"
    );
    assert!(!repo.join("new.txt").exists(), "no partial application");
    assert_eq!(run_git(&repo, &["status", "--porcelain"]), status);
}

#[test]
fn an_editing_worker_starts_from_the_uncommitted_work_and_its_diff_holds_only_its_own_changes() {
    let repo = numbered_repo();
    replace_line(&repo.join("big.txt"), 5, "uncommitted");
    std::fs::write(repo.join("draft.txt"), "not yet added\n").unwrap();
    std::fs::write(repo.join("staged.txt"), "staged\n").unwrap();
    run_git(&repo, &["add", "staged.txt"]);
    let (status, head) = (run_git(&repo, &["status", "--porcelain"]), run_git(&repo, &["rev-parse", "HEAD"]));
    let wt = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let w = wt.create("w1").unwrap().path;
    assert!(std::fs::read_to_string(w.join("big.txt")).unwrap().contains("uncommitted"), "the worker sees the unstaged edit");
    assert!(w.join("draft.txt").exists() && w.join("staged.txt").exists(), "and the new files, staged or not");
    assert_eq!(run_git(&repo, &["status", "--porcelain"]), status, "the person's index and files are untouched");
    assert_eq!(run_git(&repo, &["rev-parse", "HEAD"]), head, "and their branch");
    replace_line(&w.join("big.txt"), 20, "from-worker");
    let patch = wt.diff(&w).unwrap();
    assert!(!patch.contains("uncommitted") && !patch.contains("draft.txt"), "only the worker's change: {patch}");
    wt.apply(&patch).unwrap();
    let merged = std::fs::read_to_string(repo.join("big.txt")).unwrap();
    assert!(merged.contains("uncommitted") && merged.contains("from-worker"), "{merged}");
}

#[test]
fn a_clean_tree_still_gives_the_worker_head() {
    let repo = numbered_repo();
    let wt = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let w = wt.create("w1").unwrap().path;
    assert_eq!(run_git(&w, &["rev-parse", "HEAD"]), run_git(&repo, &["rev-parse", "HEAD"]));
}
