//! Saving a session after every turn, and resuming one.

use super::*;
use kael_session::infrastructure::session_file;

#[tokio::test]
async fn new_session_forgets_the_conversation_but_not_the_pin_or_cooldowns() {
    let mut r = rig(&[Claude]);
    r.turn("one", want(TaskType::Feature)).await;
    r.engine.set_pin(Pin::Provider(Claude));
    r.engine.runtime.cool_down(Codex, None, NOW);
    r.engine.new_session();
    assert!(r.engine.sessions.recent_context(3, 100).is_empty());
    assert!(r.engine.routing.current.is_none());
    assert_eq!(r.engine.pin(), &Pin::Provider(Claude));
    assert!(r.engine.runtime.cooldowns.active(Codex, NOW).is_some());
    r.turn("two", want(TaskType::Feature)).await;
    assert_eq!(r.started().last().unwrap().session, None, "a fresh session resumes nothing");
}


pub(super) struct StateDir(pub(super) PathBuf);

impl StateDir {
    pub(super) fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("jev-turn-state-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        Self(p)
    }
}

impl Drop for StateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn persisting(repo: &Repo, state: &StateDir, ready: &[ProviderId]) -> Rig {
    let mut r = rig_in(repo.0.clone(), &states_for(ready), OK);
    r.engine = r.engine.with_persistence(Some(state.0.clone()));
    r
}

#[tokio::test]
async fn a_session_is_saved_after_every_turn_and_resumed_by_a_new_engine() {
    let (repo, state) = (Repo::new("persist", false), StateDir::new("persist"));
    let mut r = persisting(&repo, &state, &[Claude]);
    assert!(r.engine.save_now().is_ok(), "nothing to save yet is not an error");
    assert_eq!(r.engine.session_path(), None, "nothing saved yet, so no file yet");
    r.turn("first request", want(TaskType::Feature)).await;
    r.turn("second request", want(TaskType::Feature)).await;
    let file = r.engine.session_path().unwrap().to_path_buf();
    assert!(file.starts_with(session_file::project_sessions_dir(&state.0, &repo.0)), "{file:?}");
    assert!(session_file::session_files(&state.0, &repo.0).contains(&file), "saved in the database");

    let mut again = persisting(&repo, &state, &[Claude]);
    assert_eq!(again.engine.sessions.turns(), 0);
    let info = again.engine.resume().unwrap();
    assert_eq!((info.turns, info.providers.clone(), info.last_used_ms), (2, vec![Claude], NOW));
    assert_eq!(info.current.as_ref().map(|c| c.0), Some(Claude));
    assert_eq!(again.engine.routing.current, r.engine.routing.current);
    assert_eq!(again.engine.sessions.session_id(Claude), Some("sess-claude"));
    assert_eq!(again.engine.sessions.recent_context(2, 50), r.engine.sessions.recent_context(2, 50));
    assert_eq!(session_file::saved_session_info_in(&state.0, &repo.0, NOW).unwrap().turns, 2);

    again.turn("third request", want(TaskType::Feature)).await;
    assert_eq!(again.started()[0].session.as_deref(), Some("sess-claude"));
    assert_eq!(again.engine.sessions.turns(), 3);
}

#[tokio::test]
async fn a_conversation_keeps_one_key_for_its_workers_across_saving_and_resuming() {
    let (repo, state) = (Repo::new("conversation-key", false), StateDir::new("conversation-key"));
    let mut r = persisting(&repo, &state, &[Claude]);
    assert_eq!(r.engine.conversation_key(), None, "no conversation before its first turn");
    let key = r.engine.start_conversation();
    assert_eq!(r.engine.start_conversation(), key, "starting again keeps the key");
    r.turn("first request", want(TaskType::Feature)).await;
    let file = r.engine.session_path().unwrap().to_path_buf();
    assert_eq!(file.file_stem().and_then(|s| s.to_str()), Some(key.as_str()), "the first save takes the key's name");
    assert_eq!(r.engine.conversation_key().as_deref(), Some(key.as_str()));

    let mut again = persisting(&repo, &state, &[Claude]);
    again.engine.resume().unwrap();
    assert_eq!(again.engine.conversation_key().as_deref(), Some(key.as_str()), "a resumed conversation still lists its workers");
    again.engine.new_session();
    assert_eq!(again.engine.conversation_key(), None, "/new starts a conversation with no workers");
    again.engine.now = Arc::new(Box::new(|| NOW + 1));
    assert_ne!(again.engine.start_conversation(), key, "the next conversation has its own key");
}

#[tokio::test]
async fn a_compacted_conversation_keeps_its_workers_also_once_resumed() {
    let (repo, state) = (Repo::new("compacted-key", false), StateDir::new("compacted-key"));
    let mut r = persisting(&repo, &state, &[Claude]);
    r.turn("first request", want(TaskType::Feature)).await;
    let (key, first) = (r.engine.conversation_key().unwrap(), r.engine.session_path().unwrap().to_path_buf());
    r.engine.continue_session();
    assert_eq!(r.engine.sessions.turns(), 0, "a fresh session");
    r.engine.now = Arc::new(Box::new(|| NOW + 60_000));
    r.turn("second request", want(TaskType::Feature)).await;
    assert_ne!(r.engine.session_path().unwrap(), first, "the full conversation stays saved as it was");
    assert_eq!(r.engine.conversation_key().as_deref(), Some(key.as_str()));

    let mut again = persisting(&repo, &state, &[Claude]);
    again.engine.now = Arc::new(Box::new(|| NOW + 120_000));
    again.engine.resume().unwrap();
    assert_eq!(again.engine.conversation_key().as_deref(), Some(key.as_str()));
    again.engine.new_session();
    assert_eq!(again.engine.conversation_key(), None);
}

#[tokio::test]
async fn a_saved_turn_keeps_when_it_was_asked_and_its_route_line() {
    let (repo, state) = (Repo::new("persist-shown", false), StateDir::new("persist-shown"));
    session_of(&repo, &state, &["first request"], NOW + 60_000).await;
    let mut again = persisting(&repo, &state, &[Claude]);
    again.engine.resume().unwrap();
    let shown = &again.engine.sessions.log()[0].shown;
    assert_eq!(shown.asked_ms, NOW + 60_000);
    assert!(!shown.route.is_empty(), "the route line is kept for the reopened turn");
}

#[tokio::test]
async fn a_saved_turn_keeps_the_tokens_its_provider_reported() {
    let (repo, state) = (Repo::new("persist-tokens", false), StateDir::new("persist-tokens"));
    let mut r = persisting(&repo, &state, &[Claude]);
    *r.usage.lock().unwrap() = Usage { input_tokens: 4_000, output_tokens: 120, context_tokens: Some(4_000), window_tokens: Some(200_000), ..Usage::default() };
    r.turn("counted", want(TaskType::Feature)).await;
    *r.usage.lock().unwrap() = Usage { measurement: kael_shared::Measurement::Unavailable, ..Usage::default() };
    r.turn("not counted", want(TaskType::Feature)).await;
    let mut again = persisting(&repo, &state, &[Claude]);
    again.engine.resume().unwrap();
    let log = again.engine.sessions.log();
    let counted = kael_session::domain::turn_record::ShownTokens { input: 4_000, output: 120, context: Some(4_000), window: Some(200_000) };
    assert_eq!(log[0].shown.tokens, Some(counted), "a reopened session can count what the turn spent");
    assert_eq!(log[1].shown.tokens, None, "a turn whose provider reported nothing has no counts");
}

#[tokio::test]
async fn cancelled_turns_are_saved_too() {
    let (repo, state) = (Repo::new("persist-cancel", false), StateDir::new("persist-cancel"));
    let mut r = persisting(&repo, &state, &[Claude]);
    r.script(Claude, HANGS);
    let cancel = Cancel::new();
    r.ui.cancel_on_tool = Some(cancel.clone());
    let judged = Judged::Providers(Some(want(TaskType::Feature)));
    r.engine.run_judged_cancellable("start it", judged, &mut r.ui, &cancel).await;
    let mut again = persisting(&repo, &state, &[Claude]);
    assert_eq!(again.engine.resume().unwrap().turns, 1);
    assert!(again.engine.sessions.catch_up(Codex, "", 1000).unwrap().contains("interrupted by the user"));
}

#[tokio::test]
async fn persistence_is_off_unless_asked_for() {
    let repo = Repo::new("persist-off", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude]), OK);
    r.turn("hello", want(TaskType::Feature)).await;
    assert_eq!(r.engine.session_path(), None);
    assert!(r.engine.save_now().is_ok());
    assert_eq!(r.engine.resume().unwrap_err(), ResumeError::Disabled);
}

#[tokio::test]
async fn new_session_starts_another_file_and_leaves_the_old_one_resumable() {
    let (repo, state) = (Repo::new("persist-new", false), StateDir::new("persist-new"));
    let mut r = persisting(&repo, &state, &[Claude]);
    r.turn("hello", want(TaskType::Feature)).await;
    let old = r.engine.session_path().unwrap().to_path_buf();
    r.engine.new_session();
    assert!(session_file::session_files(&state.0, &repo.0).contains(&old), "/new no longer deletes the saved session");
    assert_eq!(r.engine.session_path(), None);
    r.turn("something else", want(TaskType::Feature)).await;
    let new = r.engine.session_path().unwrap().to_path_buf();
    assert_ne!(old, new);
    assert_eq!(r.engine.sessions.turns(), 1, "the new session starts empty");
    assert_eq!(r.engine.resume().unwrap().turns, 1);
    assert_eq!(r.engine.session_path(), Some(old.as_path()));
    assert!(r.engine.sessions.recent_context(1, 50).contains("hello"));
}

/// A session of one prompt, saved by an engine of its own (a process of its own).
async fn session_of(repo: &Repo, state: &StateDir, prompts: &[&str], at: u64) -> Rig {
    let mut r = persisting(repo, state, &[Claude]);
    r.clock.store(at, Ordering::SeqCst);
    for p in prompts {
        r.turn(p, want(TaskType::Feature)).await;
    }
    r
}

#[tokio::test]
async fn a_new_sessions_first_turn_does_not_overwrite_the_previous_one() {
    let (repo, state) = (Repo::new("persist-keep", false), StateDir::new("persist-keep"));
    let first = session_of(&repo, &state, &["one", "two", "three"], NOW).await;
    assert_eq!(session_file::saved_session_info_in(&state.0, &repo.0, NOW).unwrap().turns, 3);

    let second = session_of(&repo, &state, &["a new topic"], NOW + 1000).await;
    assert_ne!(first.engine.session_path(), second.engine.session_path());

    let mut third = persisting(&repo, &state, &[Claude]);
    third.clock.store(NOW + 2000, Ordering::SeqCst);
    assert_eq!(third.engine.resume().unwrap().turns, 1, "the most recent session comes first");
    assert_eq!(third.engine.resume().unwrap().turns, 3, "and the one before it was not destroyed");
    assert!(third.engine.sessions.recent_context(3, 50).contains("three"));
}

#[tokio::test]
async fn resuming_continues_the_resumed_file_and_a_further_resume_steps_back() {
    let (repo, state) = (Repo::new("persist-step", false), StateDir::new("persist-step"));
    session_of(&repo, &state, &["old one", "old two"], NOW).await;
    session_of(&repo, &state, &["recent"], NOW + 1000).await;
    let mut r = persisting(&repo, &state, &[Claude]);
    r.clock.store(NOW + 2000, Ordering::SeqCst);
    r.engine.resume().unwrap();
    let recent = r.engine.session_path().unwrap().to_path_buf();
    r.turn("and more", want(TaskType::Feature)).await;
    assert_eq!(r.engine.session_path(), Some(recent.as_path()), "a resumed session is continued in place, not copied");
    assert_eq!(session_file::session_files(&state.0, &repo.0).len(), 2, "no third session");
    assert_eq!(r.engine.resume().unwrap().turns, 2, "the older session is next; the running one is skipped");
    assert_ne!(r.engine.session_path(), Some(recent.as_path()));
    r.engine.resume().unwrap();
    assert_eq!(r.engine.session_path(), Some(recent.as_path()));
}

#[tokio::test]
async fn the_resume_list_is_newest_first_named_by_the_first_message_and_any_can_be_picked() {
    let (repo, state) = (Repo::new("persist-list", false), StateDir::new("persist-list"));
    session_of(&repo, &state, &["fix the parser", "and its tests"], NOW).await;
    session_of(&repo, &state, &["rename the crate"], NOW + 1000).await;
    let mut r = persisting(&repo, &state, &[Claude]);
    r.clock.store(NOW + 2000, Ordering::SeqCst);
    let list = r.engine.resumable().unwrap();
    let shown: Vec<_> = list.iter().map(|e| (e.title.as_str(), e.info.turns)).collect();
    assert_eq!(shown, vec![("rename the crate", 1), ("fix the parser", 2)]);
    let info = r.engine.resume_from(&list[1].path).unwrap();
    assert_eq!(info.turns, 2);
    assert_eq!(r.engine.session_path(), Some(list[1].path.as_path()));
    let after: Vec<_> = r.engine.resumable().unwrap().iter().map(|e| e.title.clone()).collect();
    assert_eq!(after, vec!["rename the crate".to_string()]);
}

#[tokio::test]
async fn the_resume_list_leaves_out_other_folders_and_missing_files_fail_cleanly() {
    let (repo, other, state) = (Repo::new("persist-list-a", false), Repo::new("persist-list-b", false), StateDir::new("persist-list-ab"));
    session_of(&other, &state, &["someone else's work"], NOW).await;
    let mut r = persisting(&repo, &state, &[Claude]);
    assert!(r.engine.resumable().unwrap().is_empty());
    let gone = state.0.join("sessions").join("nothing.json");
    assert_eq!(r.engine.resume_from(&gone).unwrap_err(), ResumeError::NotFound);
}

#[tokio::test]
async fn saving_never_deletes_an_older_session() {
    let (repo, state) = (Repo::new("persist-cap", false), StateDir::new("persist-cap"));
    let mut files = Vec::new();
    for i in 0..203 {
        let r = session_of(&repo, &state, &["hello"], NOW + i * 1000).await;
        files.push(r.engine.session_path().unwrap().to_path_buf());
    }
    let kept = session_file::session_files(&state.0, &repo.0);
    assert_eq!(kept.len(), files.len());
    assert!(files.iter().all(|f| kept.contains(f)));
}

/// A session as an older version wrote it to disk, for `turns` prompts.
fn old_file(repo: &Repo, path: &Path, prompts: &[&str]) {
    use kael_session::domain::saved_session::SavedSession;
    use kael_session::domain::session::Sessions;
    use kael_session::domain::turn_record::TurnRecord;
    let mut sessions = Sessions::new();
    for p in prompts {
        sessions.record(TurnRecord { prompt: (*p).into(), provider: Claude, model: "m".into(), reply: "ok".into(), tools: vec![], ok: true, shown: Default::default() });
    }
    let saved = SavedSession { project: session_file::project_key(&repo.0), saved_ms: NOW, sessions, current: None, mode: None };
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, kael_session::infrastructure::saved_session_wire::render(&saved)).unwrap();
}

#[tokio::test]
async fn a_session_saved_by_an_older_version_in_one_file_is_still_resumed() {
    let (repo, state) = (Repo::new("persist-legacy", false), StateDir::new("persist-legacy"));
    let legacy = session_file::legacy_session_file(&state.0, &repo.0);
    old_file(&repo, &legacy, &["from before"]);
    assert_eq!(session_file::saved_session_info_in(&state.0, &repo.0, NOW).unwrap().turns, 1);
    let mut r = persisting(&repo, &state, &[Claude]);
    assert_eq!(r.engine.resume().unwrap().turns, 1);
    r.turn("carry on", want(TaskType::Feature)).await;
    assert_eq!(r.engine.sessions.turns(), 2);
    assert_eq!(r.engine.session_path(), Some(legacy.as_path()), "continued in place");
    assert_eq!(session_file::session_files(&state.0, &repo.0).len(), 1);
}

#[tokio::test]
async fn two_programs_on_one_session_never_overwrite_each_other() {
    let (repo, state) = (Repo::new("persist-two", false), StateDir::new("persist-two"));
    let first = session_of(&repo, &state, &["shared start"], NOW).await;
    let key = first.engine.session_path().unwrap().to_path_buf();
    let mut terminal = persisting(&repo, &state, &[Claude]);
    let mut desktop = persisting(&repo, &state, &[Claude]);
    terminal.engine.resume_from(&key).unwrap();
    desktop.engine.resume_from(&key).unwrap();
    terminal.turn("from the terminal", want(TaskType::Feature)).await;
    desktop.turn("from the desktop", want(TaskType::Feature)).await;
    assert_eq!(terminal.engine.session_path(), Some(key.as_path()), "the first to save keeps the session");
    let fork = desktop.engine.session_path().unwrap().to_path_buf();
    assert_ne!(fork, key, "the second continues under a new key");
    let kept = session_file::load_path(&repo.0, &key).unwrap();
    assert!(kept.sessions.recent_context(3, 80).contains("from the terminal"));
    let forked = session_file::load_path(&repo.0, &fork).unwrap();
    assert!(forked.sessions.recent_context(3, 80).contains("from the desktop"));
    desktop.turn("more", want(TaskType::Feature)).await;
    assert_eq!(desktop.engine.session_path(), Some(fork.as_path()));
}

#[tokio::test]
async fn old_sessions_are_not_resumed_and_projects_do_not_see_each_other() {
    let (repo, other, state) = (Repo::new("persist-age", false), Repo::new("persist-other", false), StateDir::new("persist-age"));
    let mut r = persisting(&repo, &state, &[Claude]);
    r.turn("hello", want(TaskType::Feature)).await;

    let mut elsewhere = persisting(&other, &state, &[Claude]);
    assert_eq!(elsewhere.engine.resume().unwrap_err(), ResumeError::NotFound);

    let mut later = persisting(&repo, &state, &[Claude]);
    later.clock.store(NOW + 15 * 24 * 60 * 60 * 1000, Ordering::SeqCst);
    assert_eq!(later.engine.resume().unwrap_err(), ResumeError::NotFound);
    later.clock.store(NOW + 13 * 24 * 60 * 60 * 1000, Ordering::SeqCst);
    assert!(later.engine.resume().is_ok());
}

#[tokio::test]
async fn a_damaged_old_file_is_left_out_and_a_new_session_saves_beside_it() {
    let (repo, state) = (Repo::new("persist-bad", false), StateDir::new("persist-bad"));
    let dir = session_file::project_sessions_dir(&state.0, &repo.0);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("1-1.json"), "{ this is not json").unwrap();
    let mut r = persisting(&repo, &state, &[Claude]);
    assert_eq!(r.engine.resume().unwrap_err(), ResumeError::NotFound);
    assert_eq!(r.turn("hello", want(TaskType::Feature)).await.status, TurnStatus::Answered);
    let mut again = persisting(&repo, &state, &[Claude]);
    assert_eq!(again.engine.resume().unwrap().turns, 1, "the good session is found");
}

#[tokio::test]
async fn a_save_that_cannot_be_written_never_fails_the_turn_but_save_now_says_why() {
    let repo = Repo::new("persist-ro", false);
    let blocker = std::env::temp_dir().join(format!("jev-turn-blocker-{}", std::process::id()));
    std::fs::write(&blocker, "x").unwrap();
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude]), OK);
    r.engine = r.engine.with_persistence(Some(blocker.join("state")));
    let report = r.turn("hello", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert!(r.engine.save_now().is_err());
    std::fs::remove_file(&blocker).ok();
}

#[tokio::test]
async fn a_session_whose_folder_is_gone_carries_on_in_another_and_saves_there() {
    let (gone, here, state) = (Repo::new("persist-gone", false), Repo::new("persist-here", false), StateDir::new("persist-gone"));
    let first = session_of(&gone, &state, &["started in the worktree"], NOW).await;
    let key = first.engine.session_path().unwrap().to_path_buf();
    let mut moved = persisting(&here, &state, &[Claude]);
    assert_eq!(moved.engine.resume_from(&key).unwrap_err(), ResumeError::NotFound, "not this folder's session");
    assert_eq!(moved.engine.resume_moved(&key).unwrap().turns, 1);
    assert_eq!(moved.engine.sessions.session_id(Claude), None, "the old folder's CLI session is not resumed");
    assert_eq!(moved.engine.sessions.missed_turns(Claude), 1, "the provider is caught up from the log");
    moved.turn("carry on here", want(TaskType::Feature)).await;
    assert_eq!(moved.engine.session_path(), Some(key.as_path()), "continued in place");
    let saved = session_file::load_path(&here.0, &key).unwrap();
    assert!(saved.sessions.recent_context(3, 80).contains("started in the worktree"));
    assert!(saved.sessions.recent_context(3, 80).contains("carry on here"));
}

#[tokio::test]
async fn an_automatic_name_is_saved_with_its_source_and_read_back() {
    use kael_session::domain::session_name::NameSource;
    let (repo, state) = (Repo::new("naming-saved", false), StateDir::new("naming-saved"));
    let mut r = persisting(&repo, &state, &[Claude]);
    r.engine.name_from_first_message("please fix the parser");
    r.turn("please fix the parser", want(TaskType::Feature)).await;
    let mut again = persisting(&repo, &state, &[Claude]);
    again.engine.resume().unwrap();
    assert_eq!((again.engine.sessions.name(), again.engine.sessions.name_source()), (Some("Fix the parser"), Some(NameSource::FirstMessage)));
    assert!(again.engine.wants_session_name(), "a resumed session still gets its proper name");
}

#[tokio::test]
async fn a_conversation_keeps_the_mode_it_was_left_in_and_a_one_shot_run_on_it_leaves_that_alone() {
    use kael_approval::domain::mode::Mode;
    let (repo, state) = (Repo::new("persist-mode", false), StateDir::new("persist-mode"));
    let mut sat_at = persisting(&repo, &state, &[Claude]);
    sat_at.engine = sat_at.engine.with_mode(Mode::Auto).with_saved_mode();
    sat_at.turn("one", want(TaskType::Feature)).await;
    let first = sat_at.engine.session_path().unwrap().to_path_buf();
    let left_in = |path: &Path| session_file::load_path(&repo.0, path).unwrap().mode;
    assert_eq!(left_in(&first), Some(Mode::Auto));

    let mut one_shot = persisting(&repo, &state, &[Claude]);
    one_shot.engine.resume_from(&first).unwrap();
    assert_eq!((one_shot.engine.mode(), one_shot.engine.chat_mode()), (Mode::Edit, Some(Mode::Auto)), "told, not taken");
    one_shot.turn("two", want(TaskType::Feature)).await;
    assert_eq!(left_in(&first), Some(Mode::Auto));

    let mut other = session_of(&repo, &state, &["another"], NOW + 5000).await;
    let second = other.engine.session_path().unwrap().to_path_buf();
    assert_eq!(left_in(&second), None);
    other.engine = other.engine.with_saved_mode();
    other.engine.resume_from(&first).unwrap();
    other.engine.set_mode(Mode::Plan);
    other.engine.resume_from(&second).unwrap();
    assert_eq!(left_in(&first), Some(Mode::Plan), "a change after the last turn is kept when the person moves on");
    assert_eq!(left_in(&second), Some(Mode::Edit));
}

#[tokio::test]
async fn a_mode_picked_in_one_window_does_not_split_the_chat_another_runs_a_turn_in() {
    let (repo, state) = (Repo::new("persist-mode-two", false), StateDir::new("persist-mode-two"));
    let mut here = persisting(&repo, &state, &[Claude]);
    here.engine = here.engine.with_saved_mode();
    here.turn("one", want(TaskType::Feature)).await;
    let key = here.engine.session_path().unwrap().to_path_buf();
    let mut there = persisting(&repo, &state, &[Claude]);
    there.engine = there.engine.with_saved_mode();
    there.engine.resume_from(&key).unwrap();

    here.engine.set_mode(Mode::Plan);
    there.turn("two", want(TaskType::Feature)).await;
    assert_eq!(there.engine.session_path(), Some(key.as_path()));
    assert_eq!(session_file::load_path(&repo.0, &key).unwrap().mode, Some(Mode::Plan), "nor does it undo the pick");
    there.engine.set_mode(Mode::Auto);
    here.engine.set_mode(Mode::Plan);
    assert_eq!(session_file::load_path(&repo.0, &key).unwrap().mode, Some(Mode::Plan), "picked again, though it was in it");

    let mut look = persisting(&repo, &state, &[Claude]);
    look.engine = look.engine.with_mode(Mode::Auto).with_saved_mode();
    look.engine.resume_from(&key).unwrap();
    look.engine.leave_saved_mode();
    let other = session_of(&repo, &state, &["another"], NOW + 5000).await.engine.session_path().unwrap().to_path_buf();
    look.engine.resume_from(&other).unwrap();
    assert_eq!(session_file::load_path(&repo.0, &key).unwrap().mode, Some(Mode::Plan), "only opened in auto");
    here.engine.set_mode(Mode::Ask);
    let saved = session_file::load_path(&repo.0, &key).unwrap();
    assert_eq!((saved.sessions.turns(), saved.mode), (2, Some(Mode::Ask)), "the turn from there is kept");
}

#[tokio::test]
async fn a_mode_picked_elsewhere_for_the_open_conversation_is_told_once() {
    let (repo, state) = (Repo::new("persist-mode-told", false), StateDir::new("persist-mode-told"));
    let mut here = persisting(&repo, &state, &[Claude]);
    here.engine = here.engine.with_mode(Mode::Auto).with_saved_mode();
    assert_eq!(here.engine.mode_left_elsewhere(), None, "not saved yet");
    here.turn("one", want(TaskType::Feature)).await;
    let key = here.engine.session_path().unwrap().to_path_buf();
    assert_eq!(here.engine.mode_left_elsewhere(), None, "its own");
    let mut there = persisting(&repo, &state, &[Claude]);
    there.engine = there.engine.with_saved_mode();
    there.engine.resume_from(&key).unwrap();
    there.engine.set_mode(Mode::Ask);
    assert_eq!(here.engine.mode_left_elsewhere(), Some(Mode::Ask));
    assert_eq!(here.engine.mode_left_elsewhere(), None);
    here.engine.set_mode(Mode::Auto);
    assert_eq!((here.engine.mode_left_elsewhere(), there.engine.mode_left_elsewhere()), (None, Some(Mode::Auto)));
}

#[tokio::test]
async fn limits_set_in_a_file_while_a_conversation_is_open_count_for_its_next_message() {
    let (repo, state) = (Repo::new("persist-limits", false), StateDir::new("persist-limits"));
    let mut r = persisting(&repo, &state, &[Claude]);
    r.turn("one", want(TaskType::Feature)).await;
    std::fs::write(state.0.join("privacy.rules"), "local-only on\n").unwrap();
    let report = r.engine.run("two", &mut r.ui).await;
    assert_eq!(report.attempts, 0, "{}", report.message);
}

#[tokio::test]
async fn a_mode_taken_over_from_another_program_is_not_saved_over_a_later_pick_there() {
    let (repo, state) = (Repo::new("persist-mode-taken", false), StateDir::new("persist-mode-taken"));
    let mut here = persisting(&repo, &state, &[Claude]);
    here.engine = here.engine.with_mode(Mode::Auto).with_saved_mode();
    here.turn("one", want(TaskType::Feature)).await;
    let key = here.engine.session_path().unwrap().to_path_buf();
    let left = || kael_session::infrastructure::session_file::left_in(&key);
    here.engine.lend_mode(Mode::Plan);
    here.engine.take_over_mode(Mode::Ask);
    assert_eq!((here.engine.mode(), here.engine.persons_mode()), (Mode::Plan, Mode::Ask), "`/review` runs in its own");
    here.engine.take_back_mode();
    assert_eq!((here.engine.mode(), left()), (Mode::Ask, Some(Mode::Auto)), "the other program saved it, or will");
    here.turn("two", want(TaskType::Feature)).await;
    assert_eq!(left(), Some(Mode::Auto), "nor does the end of a turn");
    here.engine.set_mode(Mode::Plan);
    assert_eq!(left(), Some(Mode::Plan), "a pick here is saved");
}

#[tokio::test]
async fn forking_leaves_the_conversation_in_the_mode_picked_last_in_another_program() {
    let (repo, state) = (Repo::new("fork-mode-elsewhere", false), StateDir::new("fork-mode-elsewhere"));
    let mut here = persisting(&repo, &state, &[Claude]);
    here.engine = here.engine.with_mode(Mode::Auto).with_saved_mode();
    here.turn("one", want(TaskType::Feature)).await;
    let key = here.engine.session_path().unwrap().to_path_buf();
    let mut there = persisting(&repo, &state, &[Claude]);
    there.engine = there.engine.with_saved_mode();
    there.engine.resume_from(&key).unwrap();
    there.engine.set_mode(Mode::Ask);
    let picked = here.engine.mode_left_elsewhere().unwrap();
    here.engine.take_over_mode(picked);
    there.engine.set_mode(Mode::Auto);
    there.turn("two", want(TaskType::Feature)).await;
    assert_eq!(here.engine.mode_left_elsewhere(), Some(Mode::Auto), "heard, and not taken over");
    here.engine.fork(None, Some("copy")).unwrap();
    assert_eq!(session_file::left_in(&key), Some(Mode::Auto));
    assert_eq!(here.engine.persons_mode(), Mode::Ask, "the copy goes on as this one was");
}

/// Shift+Tab while a `!command` runs: a copy hears it, and the engine once that has ended.
#[tokio::test]
async fn a_mode_a_copy_saved_leaves_the_engine_open_to_what_is_picked_elsewhere_after() {
    let (repo, state) = (Repo::new("persist-mode-copy", false), StateDir::new("persist-mode-copy"));
    let mut here = persisting(&repo, &state, &[Claude]);
    here.engine = here.engine.with_mode(Mode::Ask).with_saved_mode();
    here.turn("one", want(TaskType::Feature)).await;
    let key = here.engine.session_path().unwrap().to_path_buf();
    let before = here.engine.settings();
    let mut copy = here.engine.beside();
    copy.set_mode(Mode::Auto);
    assert_eq!(kael_session::infrastructure::session_file::left_in(&key), Some(Mode::Auto));
    here.engine.take_settings(&before, copy.settings());
    assert_eq!((here.engine.mode(), here.engine.mode_left_elsewhere()), (Mode::Auto, None));
    kael_session::infrastructure::session_file::leave_in(&state.0, &key, Mode::Ask).unwrap();
    assert_eq!(here.engine.mode_left_elsewhere(), Some(Mode::Ask));
}

#[tokio::test]
async fn workers_get_more_leave_only_from_the_program_that_runs_them_or_when_it_is_alone() {
    let (repo, state) = (Repo::new("persist-mode-workers", false), StateDir::new("persist-mode-workers"));
    let mut r = persisting(&repo, &state, &[Claude]);
    let setup = Setup { bin: None, config_dir: state.0.clone(), gate: Default::default(), call_back: false, grill: Default::default(), asked: Vec::new() };
    r.engine = r.engine.with_mode(Mode::Ask).with_saved_mode().with_orch_setup(Some(setup));
    r.turn("one", want(TaskType::Feature)).await;
    let file = kael_orchestration::domain::leave::mode_file(&state.0, &r.engine.conversation_key().unwrap());
    r.engine.set_mode(Mode::Auto);
    assert!(!file.exists(), "it has no workers");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let told = || std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, "ask").unwrap();
    r.engine.set_mode(Mode::Auto);
    assert_eq!(told(), "ask", "another program's, for all it knows");
    r.engine.set_mode(Mode::Plan);
    assert_eq!(told(), "plan", "one that asks as much counts for all");
    r.engine.claim_workers();
    r.engine.set_mode(Mode::Auto);
    assert_eq!(told(), "auto");
}

#[tokio::test]
async fn a_copy_that_cannot_be_saved_leaves_the_conversation_open() {
    let (repo, state) = (Repo::new("fork-unsaved", false), StateDir::new("fork-unsaved"));
    let mut r = persisting(&repo, &state, &[Claude]);
    for prompt in ["first", "second"] {
        r.turn(prompt, want(TaskType::Feature)).await;
    }
    let key = r.engine.session_path().map(std::path::Path::to_path_buf);
    session_file::refuse_new_sessions(&state.0);
    assert!(matches!(r.engine.fork(Some(1), Some("copy")), Err(crate::application::rewind::RewindRefused::Save(_))));
    assert_eq!((r.engine.sessions.turns(), r.engine.session_path().map(std::path::Path::to_path_buf)), (2, key));
}

#[tokio::test]
async fn forking_a_conversation_that_went_on_elsewhere_lists_it_once() {
    let (repo, state) = (Repo::new("fork-elsewhere", false), StateDir::new("fork-elsewhere"));
    let mut here = persisting(&repo, &state, &[Claude]);
    here.turn("first", want(TaskType::Feature)).await;
    let key = here.engine.session_path().unwrap().to_path_buf();
    let mut there = persisting(&repo, &state, &[Claude]);
    there.engine.resume().unwrap();
    there.turn("second", want(TaskType::Feature)).await;

    here.engine.fork(None, Some("copy")).unwrap();
    let files = session_file::session_files(&state.0, &repo.0);
    assert_eq!(files.len(), 2, "the conversation and its copy");
    assert_eq!(session_file::load_path(&repo.0, &key).unwrap().sessions.turns(), 2, "with what was added there");
    assert_eq!(here.engine.sessions.turns(), 1);
}

#[tokio::test]
async fn engine_auto_compact_triggers_past_ninety_percent_after_two_turns() {
    let mut r = rig(&[Claude]);
    *r.usage.lock().unwrap() = Usage { context_tokens: Some(950_000), ..Usage::default() };
    r.turn("first turn", want(TaskType::Feature)).await;
    assert_eq!(r.engine.auto_compact_due(), None, "one turn is never compacted");
    r.turn("second turn", want(TaskType::Feature)).await;
    let pct = r.engine.auto_compact_due().expect("two turns over 90% triggers auto-compact");
    assert!(pct >= 90, "{pct}");
    let prompt = r.engine.compact_prompt(None);
    assert!(prompt.contains("first turn") && prompt.contains("second turn"));
    let summary_report = {
        let context = r.engine.summary_context(None);
        let mut ui = Recorder::default();
        context.engine.run_judged(&prompt, Judged::Providers(Some(want(TaskType::Feature))), &mut ui).await
    };
    assert_eq!(summary_report.status, TurnStatus::Answered);
    r.engine.continue_session();
    assert_eq!(r.engine.sessions.turns(), 0);
    assert_eq!(r.engine.auto_compact_due(), None);
}
