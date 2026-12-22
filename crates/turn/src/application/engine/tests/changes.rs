//! What a turn changed in the working tree, and `/diff`, `/undo`, redo, rewind and fork of it.

use super::*;
use crate::application::rewind::RewindRefused;

/// A fake turn that edits a.txt, adds new.txt, deletes b.txt and writes an ignored file.
const EDITS: &str = "echo three >> a.txt; echo fresh > new.txt; rm b.txt; echo noise > debug.log; printf 'FIN:edited\\n'";

fn tracked(repo: &Repo, ready: &[ProviderId]) -> Rig {
    let mut r = rig_in(repo.0.clone(), &states_for(ready), OK);
    r.engine = r.engine.with_track_changes(true);
    r
}

#[tokio::test]
async fn a_turn_reports_what_it_changed_and_the_engine_can_diff_and_undo_it() {
    let repo = Repo::new("undo", true);
    let mut r = tracked(&repo, &[Claude]);
    r.script(Claude, EDITS);
    let report = r.turn("edit things", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);

    let sum = report.changes.clone().expect("a git repo");
    let mut paths: Vec<_> = sum.files.iter().map(|f| (f.path.as_str(), f.status)).collect();
    paths.sort_by_key(|p| p.0);
    use kael_changes::domain::file_change::ChangeStatus::{Added, Deleted, Modified};
    assert_eq!(paths, [("a.txt", Modified), ("b.txt", Deleted), ("new.txt", Added)], "ignored files are not changes");
    assert_eq!(r.engine.last_changes(), Some(&sum));
    let diff = r.engine.last_diff(None).unwrap();
    assert!(diff.contains("+three") && diff.contains("+++ b/new.txt"), "{diff}");
    assert!(!r.engine.last_diff(Some("new.txt")).unwrap().contains("a.txt"));

    let undone = r.engine.undo_last().unwrap();
    assert_eq!(undone.restored, ["a.txt"]);
    assert_eq!(undone.recreated, ["b.txt"]);
    assert_eq!(undone.removed, ["new.txt"]);
    assert_eq!(repo.read("a.txt"), "one\ntwo\n");
    assert_eq!(repo.read("b.txt"), "bee\n");
    assert!(!repo.0.join("new.txt").exists());
    assert_eq!(repo.read("debug.log"), "noise\n", "ignored files are left alone");

    assert_eq!(r.engine.undo_last(), Err(UndoError::NothingToUndo));
    assert!(r.engine.last_changes().is_none() && r.engine.last_diff(None).is_none());
    let note = r.engine.sessions.catch_up(Claude, "", 10_000).expect("even the model that ran the turn is told");
    assert!(note.contains("the user undid the changes of the previous turn"), "{note}");
}

#[tokio::test]
async fn undo_refuses_after_a_later_edit_and_keeps_the_summary_for_a_retry() {
    let repo = Repo::new("later", true);
    let mut r = tracked(&repo, &[Claude]);
    r.script(Claude, EDITS);
    r.turn("edit things", want(TaskType::Feature)).await;
    std::fs::write(repo.0.join("a.txt"), "one\ntwo\nthree\nmine\n").unwrap();
    assert_eq!(r.engine.undo_last(), Err(UndoError::ChangedSince(vec!["a.txt".into()])));
    assert_eq!(repo.read("a.txt"), "one\ntwo\nthree\nmine\n");
    assert!(!repo.0.join("b.txt").exists(), "nothing was undone");
    assert_eq!(r.engine.sessions.turns(), 1, "a refused undo is not recorded");
    assert!(r.engine.last_changes().is_some());
}

#[tokio::test]
async fn a_turn_that_changes_nothing_has_no_summary_and_leaves_nothing_to_undo() {
    let repo = Repo::new("nothing", true);
    let mut r = tracked(&repo, &[Claude]);
    r.script(Claude, EDITS);
    r.turn("edit things", want(TaskType::Feature)).await;
    assert!(r.engine.last_changes().is_some());
    r.script(Claude, OK);
    let report = r.turn("just explain", want(TaskType::Feature)).await;
    assert!(report.changes.is_none());
    assert!(r.engine.last_changes().is_none(), "undo refers to the previous turn, which changed nothing");
    assert_eq!(r.engine.undo_last(), Err(UndoError::NothingToUndo));
}

#[tokio::test]
async fn a_turn_that_never_started_a_model_keeps_the_earlier_undo() {
    let repo = Repo::new("noroute", true);
    let mut r = tracked(&repo, &[Claude]);
    r.script(Claude, EDITS);
    r.turn("edit things", want(TaskType::Feature)).await;
    r.engine.runtime.cool_down(Claude, None, NOW);
    let report = r.turn("more", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute);
    assert!(r.engine.last_changes().is_some());
}

#[tokio::test]
async fn outside_a_git_repository_the_turn_works_and_just_has_no_changes() {
    let repo = Repo::new("nogit", false);
    let mut r = tracked(&repo, &[Claude]);
    r.script(Claude, EDITS);
    let report = r.turn("edit things", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert_eq!(report.text, "edited");
    assert!(report.changes.is_none() && r.engine.last_changes().is_none());
    assert_eq!(r.engine.last_diff(None), None);
    assert_eq!(r.engine.undo_last(), Err(UndoError::NothingToUndo));
    assert_eq!(repo.read("a.txt"), "one\ntwo\nthree\n");
}

#[tokio::test]
async fn change_tracking_can_be_switched_off() {
    let repo = Repo::new("off", true);
    let mut r = tracked(&repo, &[Claude]);
    r.engine = r.engine.with_track_changes(false);
    r.script(Claude, EDITS);
    assert!(r.turn("edit things", want(TaskType::Feature)).await.changes.is_none());
}

#[tokio::test]
async fn a_cancelled_turn_still_reports_the_files_it_got_to_and_they_can_be_undone() {
    let repo = Repo::new("cancel-edits", true);
    let mut r = tracked(&repo, &[Claude]);
    r.script(Claude, "echo partial > half.txt; echo 'TOOL:Write half.txt'; sleep 30");
    let cancel = Cancel::new();
    r.ui.cancel_on_tool = Some(cancel.clone());
    let judged = Judged::Providers(Some(want(TaskType::Feature)));
    let report = r.engine.run_judged_cancellable("start it", judged, &mut r.ui, &cancel).await;
    assert_eq!(report.status, TurnStatus::Cancelled);
    let files = report.changes.expect("a half-done turn is the one you most want to undo").files;
    assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["half.txt"]);
    r.engine.undo_last().unwrap();
    assert!(!repo.0.join("half.txt").exists());
}

#[tokio::test]
async fn an_undo_can_be_taken_back_and_its_note_goes() {
    let repo = Repo::new("redo", true);
    let mut r = tracked(&repo, &[Claude]);
    r.script(Claude, EDITS);
    r.turn("edit things", want(TaskType::Feature)).await;
    assert!(!r.engine.can_redo());
    r.engine.undo_last().unwrap();
    assert!(r.engine.can_redo());
    assert_eq!(r.engine.sessions.turns(), 2, "the undo left its note");

    r.engine.redo_last().unwrap();
    assert_eq!(repo.read("a.txt"), "one\ntwo\nthree\n");
    assert_eq!(repo.read("new.txt"), "fresh\n");
    assert!(!repo.0.join("b.txt").exists());
    assert_eq!(r.engine.sessions.turns(), 1, "the note went with the undo");
    assert!(!r.engine.can_redo());
    r.engine.undo_last().unwrap();
    assert!(!repo.0.join("new.txt").exists(), "the turn can be undone again after a redo");
}

#[tokio::test]
async fn a_rewind_takes_turns_and_their_files_back_and_a_restore_returns_them() {
    let repo = Repo::new("rewind", true);
    let mut r = tracked(&repo, &[Claude]);
    r.script(Claude, "echo three >> a.txt; printf 'FIN:one\\n'");
    r.turn("first", want(TaskType::Feature)).await;
    r.script(Claude, "echo fresh > new.txt; printf 'FIN:two\\n'");
    r.turn("second", want(TaskType::Feature)).await;

    let preview = r.engine.rewind_preview(0).unwrap();
    assert_eq!((preview.turns, preview.files.clone()), (2, vec!["a.txt".to_owned(), "new.txt".to_owned()]));
    assert_eq!(r.engine.rewind_preview(3), Err(RewindRefused::NoSuchTurn));

    let done = r.engine.rewind(1).unwrap();
    assert_eq!((done.turns, done.restorable), (1, true));
    assert!(!repo.0.join("new.txt").exists());
    assert_eq!(repo.read("a.txt"), "one\ntwo\nthree\n", "the first turn's edit stays");
    assert_eq!(r.engine.sessions.turns(), 1);
    assert_eq!(r.engine.sessions.missed_turns(Claude), 1, "every provider starts again from what is left");

    r.engine.restore_rewound().unwrap();
    assert_eq!(repo.read("new.txt"), "fresh\n");
    assert_eq!(r.engine.sessions.turns(), 2);
    assert!(!r.engine.can_restore());

    r.engine.rewind(0).unwrap();
    assert_eq!(repo.read("a.txt"), "one\ntwo\n");
    assert_eq!(r.engine.sessions.turns(), 0);
    std::fs::write(repo.0.join("a.txt"), "mine\n").unwrap();
    assert!(matches!(r.engine.restore_rewound(), Err(RewindRefused::Files(_))), "an edit since is never overwritten");
    assert_eq!(repo.read("a.txt"), "mine\n");
    assert!(r.engine.can_restore(), "it can be tried again");
}

#[tokio::test]
async fn a_rewind_refuses_as_a_whole_when_one_file_was_edited_since() {
    let repo = Repo::new("rewind-refused", true);
    let mut r = tracked(&repo, &[Claude]);
    r.script(Claude, "echo three >> a.txt; printf 'FIN:one\\n'");
    r.turn("first", want(TaskType::Feature)).await;
    r.script(Claude, "echo fresh > new.txt; printf 'FIN:two\\n'");
    r.turn("second", want(TaskType::Feature)).await;
    std::fs::write(repo.0.join("a.txt"), "mine\n").unwrap();

    assert!(matches!(r.engine.rewind(0), Err(RewindRefused::Files(_))));
    assert_eq!(repo.read("new.txt"), "fresh\n", "the newer turn's file was put back");
    assert_eq!(r.engine.sessions.turns(), 2);
    r.engine.undo_last().unwrap();
    assert!(!repo.0.join("new.txt").exists(), "its checkpoint is still there");
}

#[tokio::test]
async fn a_fork_starts_a_new_conversation_and_leaves_the_files() {
    let repo = Repo::new("fork", true);
    let mut r = tracked(&repo, &[Claude]);
    r.script(Claude, "echo three >> a.txt; printf 'FIN:one\\n'");
    r.turn("first", want(TaskType::Feature)).await;
    r.turn("second", want(TaskType::Feature)).await;
    let files = repo.read("a.txt");
    r.engine.fork(Some(1), Some("work (fork)")).unwrap();
    assert_eq!((r.engine.sessions.turns(), r.engine.sessions.name()), (1, Some("work (fork)")));
    assert_eq!(r.engine.sessions.missed_turns(Claude), 1);
    assert_eq!(repo.read("a.txt"), files);
    assert_eq!(r.engine.rewind_preview(0), Err(RewindRefused::Unknown), "the fork knows no checkpoints from before");
}

#[tokio::test]
async fn the_turns_a_rewind_took_can_go_on_in_a_fork() {
    let repo = Repo::new("fork-rewound", true);
    let mut r = tracked(&repo, &[Claude]);
    r.script(Claude, "echo three >> a.txt; printf 'FIN:one\\n'");
    r.turn("first", want(TaskType::Feature)).await;
    r.turn("second", want(TaskType::Feature)).await;
    assert_eq!(r.engine.fork_rewound(None), Err(RewindRefused::Nothing));
    r.engine.rewind(1).unwrap();
    let files = repo.read("a.txt");
    r.engine.fork_rewound(Some("work (fork)")).unwrap();
    assert_eq!((r.engine.sessions.turns(), r.engine.sessions.name()), (2, Some("work (fork)")));
    assert_eq!(repo.read("a.txt"), files, "the files stay rewound");
    assert!(!r.engine.can_restore());
}

/// A fake turn that edits a.txt while another conversation in the same folder writes
/// theirs.txt and writes that down in the shared record (kept inside `.git` here).
const ALONGSIDE: &str = "echo three >> a.txt; echo theirs > theirs.txt; \
    printf '{\"ts_ms\":99999999999999,\"conversation\":\"other\",\"files\":[\"%s/theirs.txt\"]}\\n' \"$PWD\" >> .git/jev-state/claimed-changes.jsonl; \
    printf 'FIN:edited\\n'";

#[tokio::test]
async fn files_another_conversation_changed_during_the_turn_are_not_this_turns_and_this_turns_are_written_down() {
    let repo = Repo::new("alongside", true);
    let mut r = tracked(&repo, &[Claude]);
    let state = repo.0.join(".git/jev-state");
    std::fs::create_dir_all(&state).unwrap();
    r.engine.set_state_dir(Some(state.clone()));
    r.script(Claude, ALONGSIDE);
    let report = r.turn("edit things", want(TaskType::Feature)).await;
    let sum = report.changes.clone().expect("a git repo");
    assert_eq!(sum.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a.txt"], "theirs.txt is the other conversation's");
    assert_eq!(sum.outside.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["theirs.txt"]);
    assert!(sum.outside.warning().unwrap().contains("another conversation in this folder"));
    assert!(!r.engine.last_diff(None).unwrap().contains("theirs"));
    r.engine.undo_last().unwrap();
    assert_eq!(repo.read("a.txt"), "one\ntwo\n");
    assert_eq!(repo.read("theirs.txt"), "theirs\n", "an undo never touches another conversation's file");

    let record = std::fs::read_to_string(state.join("claimed-changes.jsonl")).unwrap();
    let mine = r.engine.conversation_key().unwrap();
    let own: Vec<&str> = record.lines().filter(|l| l.contains(&format!("\"conversation\":\"{mine}\""))).collect();
    assert_eq!(own.len(), 2, "the turn's change and the undo are both written down: {record}");
    assert!(own.iter().all(|l| l.contains("a.txt") && !l.contains("theirs")), "{record}");
}

#[tokio::test]
async fn a_file_two_conversations_changed_at_once_is_not_put_back_over_the_others_edits() {
    let repo = Repo::new("both", true);
    let mut r = tracked(&repo, &[Claude]);
    let state = repo.0.join(".git/jev-state");
    std::fs::create_dir_all(&state).unwrap();
    r.engine.set_state_dir(Some(state.clone()));
    let claim = |file: &str| {
        let line = format!("{{\"ts_ms\":99999999999999,\"conversation\":\"other\",\"files\":[\"{}/{file}\"]}}\n", repo.0.display());
        let path = state.join("claimed-changes.jsonl");
        let mut record = std::fs::read_to_string(&path).unwrap_or_default();
        record.push_str(&line);
        std::fs::write(path, record).unwrap();
    };
    // Its edit tool named a.txt, and the other conversation wrote a line in it meanwhile.
    r.script(Claude, "echo 'TOOL:Edit a.txt'; echo mine >> a.txt; echo theirs >> a.txt; printf 'FIN:edited\\n'");
    r.turn("edit things", want(TaskType::Feature)).await;
    assert_eq!(r.engine.last_changes().unwrap().files.len(), 1);
    claim("a.txt");
    assert_eq!(r.engine.undo_last(), Err(UndoError::ChangedSince(vec!["a.txt".into()])));
    assert_eq!(repo.read("a.txt"), "one\ntwo\nmine\ntheirs\n", "nothing was lost");
    assert!(matches!(r.engine.rewind(0), Err(RewindRefused::Files(UndoError::ChangedSince(_)))));
    assert_eq!(repo.read("a.txt"), "one\ntwo\nmine\ntheirs\n");

    // A file the other one's shell command wrote is known to be theirs only once its turn ends.
    std::fs::write(state.join("claimed-changes.jsonl"), "").unwrap();
    r.script(Claude, "echo 'TOOL:Bash make'; echo made > theirs.txt; printf 'FIN:ran\\n'");
    r.turn("run it", want(TaskType::Feature)).await;
    claim("theirs.txt");
    assert_eq!(r.engine.undo_last(), Err(UndoError::ChangedSince(vec!["theirs.txt".into()])));
    assert_eq!(repo.read("theirs.txt"), "made\n");
}
