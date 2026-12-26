use super::git_command;
#[cfg(unix)]
use super::git_line;

#[test]
fn status_bar_git_commands_disable_repo_programs() {
    let dir = std::path::Path::new(".");
    for args in [&["rev-parse", "--abbrev-ref", "HEAD"][..], &["status", "--porcelain"][..]] {
        let command = git_command(dir, args);
        let actual: Vec<_> = command.get_args().collect();
        let hardening = kael_shared::infrastructure::git_guard::no_repo_programs(dir);
        let expected: Vec<_> = hardening.iter().map(String::as_str).chain(args.iter().copied()).map(std::ffi::OsStr::new).collect();
        assert_eq!(actual, expected);
    }
}

#[cfg(unix)]
#[test]
fn status_bar_does_not_run_repo_fsmonitor() {
    use std::os::unix::fs::PermissionsExt;

    let repo = kael_shared::infrastructure::git_guard::scratch::Repo::new("fsmonitor");
    repo.git(&["commit", "--allow-empty", "-qm", "init"]);
    let (script, marker) = (repo.path.join(".git/fsmonitor-test.sh"), repo.marker());
    std::fs::write(&script, format!("#!/bin/sh\nprintf x > {}\n", marker.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    repo.git(&["config", "core.fsmonitor", &script.to_string_lossy()]);

    assert!(git_line(&repo.path).is_some());
    assert!(!marker.exists(), "the status bar must not run the configured fsmonitor");
    assert!(repo.runs::<&str>(&[], &["status", "--porcelain"]));
    assert!(marker.exists(), "without the override the fsmonitor runs (the test is real)");
}

fn attempt(id: &str, provider: &str, part: &str, ok: bool, attempt: u32, wall_ms: u64) -> kael_orchestration::infrastructure::delegation_log::Delegation {
    let row = serde_json::json!({
        "ts_ms": 10, "provider": provider, "model": "m", "ok": ok, "error_kind": if ok { None } else { Some("quota") },
        "error": if ok { None } else { Some("agy hit its limit\nmore") }, "wall_ms": wall_ms, "kind": "delegate",
        "worker_id": id, "attempt": attempt, "part": part, "started_at": 5,
    });
    serde_json::from_value(row).unwrap()
}

#[test]
fn a_failed_attempt_becomes_a_struck_chip_with_its_reason() {
    use kael_orchestration::domain::worker_part::WorkerState;
    let chips = super::failed_chips(vec![attempt("w7-2", "gemini", "docs", false, 1, 41_000), attempt("w7-1", "codex", "tests", true, 1, 9)]);
    assert_eq!(chips.len(), 1);
    let c = &chips[0];
    assert_eq!((c.id.as_str(), c.state, c.part.title.as_str(), c.age_ms), ("w7-2", WorkerState::Failed, "docs", 41_000));
    assert_eq!(c.failure.as_deref(), Some("agy hit its limit"));
    assert!(!c.running);
}

#[test]
fn old_orphaned_failed_attempts_age_out_of_the_live_panel() {
    use crate::app::screen_state::WorkerChip;
    use kael_orchestration::domain::worker_part::{Part, TakeOver, WorkerState};
    let mut old_orphan = attempt("w7-1", "gemini", "docs", false, 1, 5_000);
    old_orphan.ts_ms = 1_000;
    let mut old_retried = attempt("w7-2", "claude", "tests", false, 1, 5_000);
    old_retried.ts_ms = 1_000;
    let mut fresh_fail = attempt("w7-3", "codex", "fix", false, 1, 5_000);
    fresh_fail.ts_ms = 95_000;
    let open = vec![WorkerChip {
        id: "w7-4".into(),
        running: true,
        state: WorkerState::Running,
        part: Part { title: "tests".into(), attempt: 2, took_over: Some(TakeOver { worker_id: "w7-2".into(), provider: "claude".into(), limit: true }), asked: Vec::new() },
        ..Default::default()
    }];
    let kept: Vec<String> = super::live_failed_chips(&open, vec![old_orphan, old_retried, fresh_fail], 100_000).into_iter().map(|c| c.id).collect();
    assert_eq!(kept, ["w7-2", "w7-3"]);
}

#[test]
fn team_done_lists_the_planner_then_each_attempt_and_nothing_without_workers() {
    let mut app = crate::app::screen_state::tests_support::app_for_view();
    app.last_turn = Some(crate::render::SummaryFacts { ok: true, provider: "claude".into(), model: "claude-opus-5-5".into(), elapsed_ms: 72_000, files_changed: Some((2, 10, 3)), ..Default::default() });
    let style = crate::render::Style::off();
    let team = crate::app::screen_state::TeamSpan { began_ms: 1_000, plan_ms: 95_000, more_rounds: false };
    assert_eq!(super::team_done(&app, team, 301_000, vec![], 90, style), None);
    let text = super::team_done(&app, team, 301_000, vec![attempt("w7-1", "codex", "tests", true, 1, 128_000), attempt("w7-2", "gemini", "docs", false, 1, 38_000), attempt("w7-3", "claude", "docs", true, 2, 52_000)], 90, style).unwrap();
    let plan = text.lines().find(|l| l.contains("plan    claude-opus-5-5")).unwrap();
    assert!(plan.ends_with("1:35") && text.contains("5m00s"), "the planner's turns, and the whole time since the first one: {text}");
    assert!(text.contains("tests   w1 codex") && text.contains("w3 claude (retry)") && text.contains("2 files +10 -3"), "{text}");
}

#[test]
fn the_worker_rows_show_only_this_conversations_workers() {
    let state = std::env::temp_dir().join(format!("jev-tui-chips-{}", std::process::id()));
    let (workers, project) = (state.join("workers"), state.join("project"));
    std::fs::create_dir_all(&workers).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    let record = |id: &str, conversation: Option<&str>| {
        let row = serde_json::json!({"worker_id": id, "path": state.join(id), "repo": project, "provider": "codex", "model": "m", "created_ms": 1, "running": false, "conversation": conversation});
        std::fs::write(workers.join(format!("{id}.json")), row.to_string()).unwrap();
    };
    record("w1-1", Some("conv-a"));
    record("w2-1", Some("conv-b"));
    record("w3-1", None);
    let ids = |conversation: Option<&str>| super::worker_chips(Some(&state), &project, conversation, Some(u64::MAX), None).0.into_iter().map(|c| c.id).collect::<Vec<_>>();
    assert_eq!(ids(Some("conv-a")), ["w1-1"], "another terminal's workers are not shown");
    assert_eq!(ids(Some("conv-b")), ["w2-1"]);
    assert!(ids(None).is_empty(), "a conversation that has not started has no workers");
    let _ = std::fs::remove_dir_all(&state);
}

#[test]
fn a_worker_is_marked_only_for_what_it_did_while_its_conversation_was_away() {
    use crate::app::screen_state::{Away, TakenUp};
    let taken = TakenUp { key: "100-1".into(), at_ms: 10_000, left_ms: Some(5_000) };
    assert_eq!(super::away(true, 4_000, Some(9_000), &taken), Some(Away::KeptRunning), "started before, still runs");
    assert_eq!(super::away(false, 4_000, Some(7_000), &taken), Some(Away::Finished), "finished after the person left");
    assert_eq!(super::away(false, 1_000, Some(3_000), &taken), None, "finished while they were still here");
    assert_eq!(super::away(false, 4_000, None, &taken), None, "no step logged: nothing to say when it ended");
    assert_eq!(super::away(true, 10_000, None, &taken), None, "started after it was taken up");
    assert_eq!(super::away(false, 4_000, Some(11_000), &taken), None, "finished after the person came back");
    let unknown = TakenUp { left_ms: None, ..taken };
    assert_eq!(super::away(false, 1_000, Some(3_000), &unknown), Some(Away::Finished), "no save to go by: before coming back is enough");
}

#[test]
fn a_running_workers_question_is_read_with_how_long_until_its_rules_answer() {
    use kael_orchestration::application::ports::Pilot;
    use kael_orchestration::domain::worker_pilot::{PilotQuestion, UNWATCHED_GRACE};
    use kael_orchestration::infrastructure::worker_pilot_file::{watching, FilePilot, WATCH_FRESH};
    let state = std::env::temp_dir().join(format!("jev-asked-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&state);
    assert_eq!(super::asked(&state, "w1-1"), None, "no question, nothing read");
    watching(&state, "w1-1");
    FilePilot::new(&state).ask("w1-1", &PilotQuestion { number: 1, tool: "Bash".into(), detail: "rm -rf target".into() });
    let q = super::asked(&state, "w1-1").expect("the question");
    assert_eq!((q.tool.as_str(), q.detail.as_str()), ("Bash", "rm -rf target"));
    let left = q.answers_in_ms.expect("watched just now");
    let most = u64::try_from((WATCH_FRESH + UNWATCHED_GRACE).as_millis()).unwrap();
    assert!(left <= most && left > most - 5_000, "{left}");
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn a_command_during_the_first_message_does_not_bring_back_that_a_chat_is_read() {
    let r = crate::repl::session::own_chats::tests::rig_reading("status-reading").await;
    let mut app = super::App::new(r.dir.clone(), Default::default(), kael_approval::domain::mode::Mode::Edit, "auto".into(), Vec::new());
    super::refresh(&mut app, &r.repl);
    assert_eq!(app.reading, Some("Claude Code"));
    app.reading = None;
    super::refresh(&mut app, &r.repl.beside());
    assert_eq!(app.reading, None);
}
