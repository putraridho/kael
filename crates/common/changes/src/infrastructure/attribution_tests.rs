//! What a turn is credited with when other processes change files meanwhile.


use crate::application::undo_turn::undo;
use crate::infrastructure::git_tree::GitWorkingTree;
use crate::domain::turn_activity::TurnActivity;
use crate::domain::undo_report::UndoError;
use crate::infrastructure::git_working_tree::{diff_text, snapshot, summarize, summarize_turn};
use crate::test_support::{repo, tools};
use kael_testkit::git_repo::git as run_git;

#[test]
fn a_branch_switched_by_someone_else_during_a_read_only_turn_is_not_the_turns() {
    let s = repo();
    let before = snapshot(s.path()).unwrap();
    run_git(s.path(), &["checkout", "-q", "-b", "other"]);
    s.write("a.txt", "merged\n");
    s.write("docs/new.md", "doc\n");
    run_git(s.path(), &["add", "-A"]);
    run_git(s.path(), &["commit", "-q", "-m", "other"]);
    let after = snapshot(s.path()).unwrap();
    let raw = summarize(s.path(), &before, &after).unwrap();
    assert_eq!(raw.files.len(), 2, "the plain diff blames the turn for both");

    let sum = summarize_turn(s.path(), &before, &after, &tools(&["Grep foo"])).unwrap();
    assert!(sum.files.is_empty(), "{:?}", sum.files);
    assert_eq!(sum.outside.files.len(), 2);
    let moved = sum.outside.moved.as_ref().expect("the move is reported");
    assert!(moved.describe().contains("→ other"), "{}", moved.describe());
    let warning = sum.outside.warning().unwrap();
    assert!(warning.contains("2 files changed outside this turn") && warning.contains("not included"), "{warning}");
    assert!(!sum.is_empty(), "the warning must survive to the end of the turn");
    assert!(matches!(undo(&GitWorkingTree, s.path(), &sum), Err(UndoError::RepoMoved(_))));
    assert_eq!(s.read("a.txt"), "merged\n", "nothing was reverted");
    assert_eq!(diff_text(s.path(), &sum, None).as_deref(), Some(""), "/diff shows none of it");
}

#[test]
fn a_moved_head_refuses_undo_even_for_files_the_turn_wrote() {
    let s = repo();
    let before = snapshot(s.path()).unwrap();
    s.write("a.txt", "mine\n");
    run_git(s.path(), &["commit", "-q", "-am", "someone commits"]);
    let after = snapshot(s.path()).unwrap();
    let abs = s.path().join("a.txt");
    let sum = summarize_turn(s.path(), &before, &after, &tools(&[&format!("Edit {}", abs.display())])).unwrap();
    assert_eq!(sum.files.len(), 1, "the edit is still shown");
    assert!(matches!(undo(&GitWorkingTree, s.path(), &sum), Err(UndoError::RepoMoved(_))));
    assert_eq!(s.read("a.txt"), "mine\n");
}

#[test]
fn a_doc_written_by_someone_else_during_a_read_only_turn_is_outside() {
    let s = repo();
    let before = snapshot(s.path()).unwrap();
    s.write("docs/notes.md", "from another session\n");
    let after = snapshot(s.path()).unwrap();
    let sum = summarize_turn(s.path(), &before, &after, &tools(&["Grep todo", "Read a.txt"])).unwrap();
    assert!(sum.files.is_empty());
    assert_eq!(sum.outside.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["docs/notes.md"]);
    assert!(sum.outside.moved.is_none() && !sum.outside.uncertain);
    assert!(sum.outside.warning().unwrap().contains("1 file changed outside this turn"));
    assert!(matches!(undo(&GitWorkingTree, s.path(), &sum), Err(UndoError::NothingToUndo)));
    assert_eq!(s.read("docs/notes.md"), "from another session\n");
}

#[test]
fn only_the_files_the_edit_tools_named_are_attributed_and_undone() {
    let s = repo();
    let before = snapshot(s.path()).unwrap();
    s.write("a.txt", "one\nTWO\nthree\n");
    s.write("theirs.txt", "not mine\n");
    std::fs::write(s.path().join("b.txt"), "someone else edits b\n").unwrap();
    let after = snapshot(s.path()).unwrap();
    let abs = s.path().join("a.txt");
    let sum = summarize_turn(s.path(), &before, &after, &tools(&[&format!("Edit {}", abs.display()), "Read b.txt"])).unwrap();
    assert_eq!(sum.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a.txt"]);
    let mut outside: Vec<&str> = sum.outside.files.iter().map(|f| f.path.as_str()).collect();
    outside.sort();
    assert_eq!(outside, ["b.txt", "theirs.txt"]);
    let diff = diff_text(s.path(), &sum, None).unwrap();
    assert!(diff.contains("a.txt") && !diff.contains("b.txt"), "{diff}");
    undo(&GitWorkingTree, s.path(), &sum).unwrap();
    assert_eq!(s.read("a.txt"), "one\ntwo\nthree\n");
    assert_eq!(s.read("b.txt"), "someone else edits b\n");
    assert_eq!(s.read("theirs.txt"), "not mine\n");
    let rel = summarize_turn(s.path(), &before, &after, &tools(&["Edit a.txt"])).unwrap();
    assert_eq!(rel.files.len(), 1);
}

#[test]
fn a_turn_that_reported_no_tools_keeps_its_changes_marked_uncertain() {
    let s = repo();
    let before = snapshot(s.path()).unwrap();
    s.write("a.txt", "edited without a tool line\n");
    let after = snapshot(s.path()).unwrap();
    let sum = summarize_turn(s.path(), &before, &after, &TurnActivity::default()).unwrap();
    assert_eq!(sum.files.len(), 1, "unreported edits are not hidden");
    assert!(sum.outside.files.is_empty() && sum.outside.uncertain);
}

#[test]
fn after_a_shell_command_every_change_is_kept_but_marked_uncertain() {
    let s = repo();
    let before = snapshot(s.path()).unwrap();
    s.write("generated.txt", "by a script\n");
    let after = snapshot(s.path()).unwrap();
    let sum = summarize_turn(s.path(), &before, &after, &tools(&["Bash ./gen.sh"])).unwrap();
    assert_eq!(sum.files.len(), 1);
    assert!(sum.outside.files.is_empty() && sum.outside.uncertain);
    assert!(sum.outside.warning().unwrap().contains("shell command ran"));
    let abs = s.path().join("generated.txt");
    let named = summarize_turn(s.path(), &before, &after, &tools(&["Bash ls", &format!("Write {}", abs.display())])).unwrap();
    assert!(!named.outside.uncertain);
}

#[test]
fn what_a_command_changed_in_a_turn_that_commits_is_listed_and_never_undone() {
    let s = repo();
    let before = snapshot(s.path()).unwrap();
    s.write("a.txt", "one\nTWO\nthree\n");
    s.write("theirs.txt", "of another conversation\n");
    run_git(s.path(), &["commit", "-q", "-am", "the turn commits"]);
    let after = snapshot(s.path()).unwrap();
    let listed = |tool: &str| {
        let mut activity = tools(&[tool]);
        activity.others = vec![s.path().join("theirs.txt").display().to_string()];
        let sum = summarize_turn(s.path(), &before, &after, &activity).unwrap();
        assert!(sum.files.is_empty(), "undo would take back the commit");
        sum.may_be_its().iter().map(|f| f.path.clone()).collect::<Vec<_>>()
    };
    assert_eq!(listed("Bash ./fix.sh && git commit -qam fix"), ["a.txt"]);
    assert_eq!(listed("Read a.txt"), Vec::<String>::new(), "someone else committed");
    // Without a commit it is what the turn changed.
    let s = repo();
    let before = snapshot(s.path()).unwrap();
    s.write("a.txt", "one\nTWO\nthree\n");
    let sum = summarize_turn(s.path(), &before, &snapshot(s.path()).unwrap(), &tools(&["Bash ./fix.sh"])).unwrap();
    assert_eq!(sum.may_be_its(), sum.files);
}

#[test]
fn undo_refuses_when_the_branch_changed_after_the_turn() {
    let s = repo();
    let before = snapshot(s.path()).unwrap();
    s.write("a.txt", "one\nTWO\nthree\n");
    let after = snapshot(s.path()).unwrap();
    let abs = s.path().join("a.txt");
    let sum = summarize_turn(s.path(), &before, &after, &tools(&[&format!("Edit {}", abs.display())])).unwrap();
    run_git(s.path(), &["checkout", "-q", "-b", "later"]);
    assert!(matches!(undo(&GitWorkingTree, s.path(), &sum), Err(UndoError::RepoMoved(_))));
    assert_eq!(s.read("a.txt"), "one\nTWO\nthree\n");
    run_git(s.path(), &["checkout", "-q", "-"]);
    undo(&GitWorkingTree, s.path(), &sum).unwrap();
}

#[test]
fn a_permission_rule_jev_saved_during_the_turn_is_not_the_turns_and_undo_keeps_it() {
    let s = repo();
    let before = snapshot(s.path()).unwrap();
    s.write("new.txt", "the model's\n");
    s.write(".claude/settings.local.json", "{\"permissions\":{\"allow\":[\"Bash(cargo test:*)\"]}}\n");
    let after = snapshot(s.path()).unwrap();
    let mut activity = tools(&["Bash cargo test"]);
    activity.own.push(".claude/settings.local.json".to_string());
    let sum = summarize_turn(s.path(), &before, &after, &activity).unwrap();
    let paths: Vec<&str> = sum.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["new.txt"]);
    assert!(!sum.added_stamps.contains_key(".claude/settings.local.json"));
    undo(&GitWorkingTree, s.path(), &sum).unwrap();
    assert!(!s.exists("new.txt"));
    assert!(s.exists(".claude/settings.local.json"), "undoing the turn must not remove the person's rule");
}

#[test]
fn files_another_conversation_claimed_during_a_shell_turn_are_outside_and_never_undone() {
    let s = repo();
    let before = snapshot(s.path()).unwrap();
    s.write("mine.txt", "by my script\n");
    s.write("a.txt", "a worker of another conversation merged this\n");
    s.write("docs/theirs.md", "their planner wrote this\n");
    let after = snapshot(s.path()).unwrap();
    let mut activity = tools(&["Bash ./gen.sh"]);
    activity.others = vec![s.path().join("a.txt").display().to_string(), s.path().join("docs/theirs.md").display().to_string()];
    let sum = summarize_turn(s.path(), &before, &after, &activity).unwrap();
    assert_eq!(sum.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["mine.txt"], "only this turn's file is listed");
    let mut outside: Vec<&str> = sum.outside.files.iter().map(|f| f.path.as_str()).collect();
    outside.sort();
    assert_eq!(outside, ["a.txt", "docs/theirs.md"]);
    let warning = sum.outside.warning().unwrap();
    assert!(warning.contains("2 files changed outside this turn (another conversation in this folder)"), "{warning}");
    let diff = diff_text(s.path(), &sum, None).unwrap();
    assert!(diff.contains("mine.txt") && !diff.contains("a.txt") && !diff.contains("theirs.md"), "{diff}");
    undo(&GitWorkingTree, s.path(), &sum).unwrap();
    assert!(!s.path().join("mine.txt").exists(), "this turn's file is undone");
    assert_eq!(s.read("a.txt"), "a worker of another conversation merged this\n", "theirs is left alone");
    assert_eq!(s.read("docs/theirs.md"), "their planner wrote this\n");
}

#[test]
fn a_file_this_turn_edited_stays_its_own_even_when_another_conversation_claimed_it_too() {
    let s = repo();
    let before = snapshot(s.path()).unwrap();
    s.write("a.txt", "both of us\n");
    let after = snapshot(s.path()).unwrap();
    let abs = s.path().join("a.txt").display().to_string();
    let mut activity = tools(&[&format!("Edit {abs}")]);
    activity.others = vec![abs];
    let sum = summarize_turn(s.path(), &before, &after, &activity).unwrap();
    assert_eq!(sum.files.len(), 1);
    assert!(sum.outside.is_empty());
}

#[cfg(unix)]
#[test]
fn a_claim_made_through_a_symlinked_folder_still_names_the_same_file() {
    let s = repo();
    let link = s.path().parent().unwrap().join(format!("{}-link", s.path().file_name().unwrap().to_string_lossy()));
    std::os::unix::fs::symlink(s.path(), &link).unwrap();
    let before = snapshot(s.path()).unwrap();
    s.write("mine.txt", "mine\n");
    s.write("src/theirs.rs", "theirs\n");
    let after = snapshot(s.path()).unwrap();
    let mut activity = tools(&["Bash ./gen.sh"]);
    activity.others = vec![link.join("src/theirs.rs").display().to_string()];
    let sum = summarize_turn(s.path(), &before, &after, &activity).unwrap();
    assert_eq!(sum.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["mine.txt"]);
    assert_eq!(sum.outside.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["src/theirs.rs"]);
    let _ = std::fs::remove_file(&link);
}
