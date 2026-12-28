//! Catching a provider up on what the others did, and per-provider sessions.

use super::*;

#[tokio::test]
async fn catch_up_is_prepended_on_a_switch_but_not_when_staying_and_is_not_recorded() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    let b = if a == Claude { Codex } else { Claude };
    r.turn("first request", want(TaskType::Feature)).await;
    assert_eq!(r.started().last().unwrap().prompt, "first request", "staying on a fresh provider: no catch-up");

    r.script(a, QUOTA);
    r.turn("second request", want(TaskType::Feature)).await;
    let on_b = r.started().last().unwrap().clone();
    assert_eq!(on_b.provider, b);
    assert!(on_b.prompt.contains("first request") && on_b.prompt.contains("M src/a.rs"), "{}", on_b.prompt);
    assert!(asked(&on_b.prompt).ends_with("Now the user says:\nsecond request"), "{}", on_b.prompt);
    let recent = r.engine.sessions.recent_context(1, 200);
    assert!(recent.starts_with("user: second request"), "{recent}");

    r.turn("third request", want(TaskType::Feature)).await;
    assert_eq!(asked(&r.started().last().unwrap().prompt), "third request", "B is up to date: no catch-up");
}

#[tokio::test]
async fn a_failed_attempt_leaves_the_catch_up_owed_and_a_success_settles_it() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    let b = if a == Claude { Codex } else { Claude };
    r.turn("first request", new_task(TaskType::Feature)).await;
    assert_eq!(r.started().last().unwrap().provider, a);

    r.script(a, STALL);
    r.turn("second request", new_task(TaskType::Feature)).await;
    assert_eq!(r.started().last().unwrap().provider, b);

    r.turn("third request", new_task(TaskType::Feature)).await;
    let failed_try = r.started().into_iter().rfind(|s| s.provider == a).unwrap();
    assert!(failed_try.prompt.contains("second request"), "{}", failed_try.prompt);
    assert_eq!(r.engine.sessions.missed_turns(a), 2, "the stalled attempt did not count as delivery");

    r.script(a, OK);
    r.script(b, STALL);
    r.turn("fourth request", new_task(TaskType::Feature)).await;
    let on_a = r.started().last().unwrap().clone();
    assert_eq!(on_a.provider, a);
    assert!(on_a.prompt.contains("second request") && on_a.prompt.contains("third request"), "{}", on_a.prompt);
    assert!(on_a.prompt.ends_with("Now the user says:\nfourth request"), "{}", on_a.prompt);

    r.turn("fifth request", new_task(TaskType::Feature)).await;
    let again = r.started().last().unwrap().clone();
    assert_eq!((again.provider, again.prompt.as_str()), (a, "fifth request"), "delivered once, not repeated");
}

#[tokio::test]
async fn session_ids_are_resumed_per_provider() {
    let mut r = rig(&[Claude]);
    r.turn("one", want(TaskType::Feature)).await;
    r.turn("two", want(TaskType::Feature)).await;
    let s = r.started();
    assert_eq!(s[0].session, None);
    assert_eq!(s[1].session.as_deref(), Some("sess-claude"));
}

#[test]
fn a_turn_keeps_what_was_added_while_it_ran() {
    assert_eq!(with_steered("fix the bug", &[]), "fix the bug");
    assert_eq!(
        with_steered("fix the bug", &["and run clippy".to_string(), "then commit".to_string()]),
        "fix the bug\n\n(added while it ran) and run clippy\n\n(added while it ran) then commit"
    );
}

#[tokio::test]
async fn a_shrunk_catch_up_points_at_the_missed_turns_in_full() {
    let dir = std::env::temp_dir().join(format!("jev-handoff-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ready = [Claude, Codex];
    let mut r = rig_in(dir.clone(), &states_for(&ready), OK);
    let a = first_choice(TaskType::Feature, &ready);
    let b = if a == Claude { Codex } else { Claude };
    let long = format!("first request {} the end of it", "word ".repeat(12_000));
    r.turn(&long, want(TaskType::Feature)).await;
    r.script(a, QUOTA);
    r.turn("second request", want(TaskType::Feature)).await;
    let on_b = r.started().last().unwrap().clone();
    assert_eq!(on_b.provider, b);
    let path = format!(".kael/handoff/{a_name}.md", a_name = b);
    assert!(on_b.prompt.contains(&format!("is in `{path}`")), "{}", &on_b.prompt[on_b.prompt.len().saturating_sub(800)..]);
    assert!(asked(&on_b.prompt).ends_with("Now the user says:\nsecond request"));
    let full = std::fs::read_to_string(dir.join(&path)).unwrap();
    assert!(full.contains("the end of it"), "the file has the whole prompt");
    assert_eq!(std::fs::read_to_string(dir.join(".kael/handoff/.gitignore")).unwrap(), "*\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_handoff_folder_is_never_written_through() {
    let dir = std::env::temp_dir().join(format!("jev-handoff-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let victim = dir.join("victim");
    std::fs::create_dir_all(dir.join(".jev")).unwrap();
    std::fs::create_dir_all(&victim).unwrap();
    std::os::unix::fs::symlink(&victim, dir.join(".jev/handoff")).unwrap();
    let ready = [Claude, Codex];
    let mut r = rig_in(dir.clone(), &states_for(&ready), OK);
    let a = first_choice(TaskType::Feature, &ready);
    let long = format!("first request {} the end of it", "word ".repeat(12_000));
    r.turn(&long, want(TaskType::Feature)).await;
    r.script(a, QUOTA);
    r.turn("second request", want(TaskType::Feature)).await;
    let on_b = r.started().last().unwrap().clone();
    assert!(!on_b.prompt.contains(".jev/handoff/"), "no file named when none was written");
    assert_eq!(std::fs::read_dir(&victim).unwrap().count(), 0, "nothing lands where the symlink points");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_thread_that_keeps_old_folders_is_left_for_a_new_one_with_the_whole_conversation() {
    let mut r = rig(&[Codex]);
    r.turn("first request", want(TaskType::Feature)).await;
    let refuses_once = std::env::temp_dir().join(format!("kael-old-folders-{}", std::process::id()));
    std::fs::write(&refuses_once, "").unwrap();
    let script = format!("if [ -e '{0}' ]; then rm '{0}'; printf 'FAIL:{1}\\n'; else {OK}; fi", refuses_once.display(), kael_backend::KEEPS_OLD_FOLDERS);
    r.script(Codex, script.leak());
    let report = r.turn("second request", want(TaskType::Feature)).await;
    let tried = r.started();
    assert_eq!((report.status, tried.len()), (TurnStatus::Answered, 3), "{}", report.message);
    assert_eq!((tried[1].session.as_deref(), tried[2].session.as_deref()), (Some("sess-codex"), None));
    assert!(tried[2].prompt.contains("first request") && tried[2].prompt.contains("Now the user says:\nsecond request"), "{}", tried[2].prompt);
    assert!(r.ui.notes.iter().any(|note| note.contains("goes on in a new thread")), "{:?}", r.ui.notes);
    assert!(!r.engine.sessions.log().iter().any(|turn| turn.reply.contains("no yes now")));
}
