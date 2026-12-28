//! Turns: what one prints, stopping with Ctrl-C, `-p`, `--every`, the bell and the pager.

use super::*;
use crate::repl::session_cmds::COMPACT_NOTE;
use kael_session::domain::turn_status::TurnStatus;
use super::super::turn::bell_after;
use super::super::pager::page;
use super::super::turn_race::{press_outside_pager, run_turn};

#[tokio::test]
async fn help_status_and_unknown_commands_print_to_stdout() {
    let mut r = rig("info", ANSWER);
    assert_eq!(run(&mut r, "/help").await, Flow::Continue);
    assert!(r.out.text().contains("/model") && r.out.text().contains("Ctrl-C"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/status").await;
    let s = r.out.text();
    assert!(s.contains("Routing") && s.contains("on") && s.contains("claude"), "{s}");
    r.out.clear();
    run(&mut r, "/provders").await;
    let u = r.out.text();
    assert!(u.contains("unknown command /provders") && u.contains("Did you mean /providers?") && u.contains("/help"), "{u}");
    assert_eq!(run(&mut r, "/xyzzy").await, Flow::Continue);
    assert!(!r.out.text().contains("Did you mean /xyzzy"));
    assert_eq!(run(&mut r, "/quit").await, Flow::Quit);
    assert_eq!(r.err.text(), "", "no model was asked and nothing went to stderr");
}

#[tokio::test]
async fn a_turn_prints_route_tools_answer_summary_and_the_review_hint() {
    let mut r = rig("turn", ANSWER);
    let TurnEnd::Done(report, elapsed) = judged_turn(&mut r, "change a").await else { panic!() };
    r.repl.finish(&report, elapsed);
    let (o, e) = (r.out.text(), r.err.text());
    assert!(o.contains("working") && o.contains("the answer"), "{o}");
    assert!(e.contains("→ claude") && e.contains("→ edit   a.txt"), "{e}");
    assert!(e.contains("✓ claude") && e.contains("1 file") && e.contains("/diff to review, /undo to revert"), "{e}");
    assert!(!e.contains("Answered") && !e.contains("TurnReport"), "no Debug output: {e}");
}

#[tokio::test]
async fn a_turn_whose_every_model_failed_names_each_one_and_why() {
    let mut r = rig("all-failed", "printf 'FAIL:connection refused\\n'");
    let TurnEnd::Done(report, elapsed) = judged_turn(&mut r, "change a").await else { panic!() };
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    r.repl.finish(&report, elapsed);
    let e = r.err.text();
    assert!(e.contains("couldn't connect"), "{e}");
    assert!(e.contains("✗ No model could finish this turn\n  Tried claude ") && e.contains(" (network)\n"), "{e}");
    assert!(e.contains("`/providers`"), "{e}");
    assert_eq!(r.out.text(), "");
}

#[tokio::test]
async fn a_failed_turn_ends_in_an_error_block_with_steps_and_a_summary() {
    let mut r = rig("fail", "printf 'FAIL:segmentation fault\\n'");
    r.repl.engine.guards.failover.max_attempts = Some(1);
    let TurnEnd::Done(report, elapsed) = judged_turn(&mut r, "change a").await else { panic!() };
    assert_eq!(report.status, TurnStatus::Failed);
    r.repl.finish(&report, elapsed);
    let e = r.err.text();
    assert!(e.contains("✗ The turn failed") && e.contains("segmentation fault") && e.contains("`kael doctor`"), "{e}");
    assert!(e.contains("✗ claude"), "the summary marks the failure: {e}");
    assert_eq!(r.out.text(), "");
}

#[tokio::test]
async fn ctrl_c_stops_the_turn_and_the_session_carries_on() {
    let mut r = rig("ctrlc", "printf 'TOOL:Edit a.txt\\n'; sleep 30; printf 'FIN:late\\n'");
    let mut int = Presses { pending: vec![Duration::from_millis(300)] };
    let TurnEnd::Done(report, _) = run_turn(&mut r.repl.engine, &r.repl.console, "do it", &mut int).await else { panic!("aborted") };
    assert_eq!(report.status, TurnStatus::Cancelled);
    r.repl.finish(&report, Duration::from_secs(3));
    let e = r.err.text();
    assert!(e.contains("■ stopped · 3s"), "{e}");
    assert!(!e.contains("cancelled") && !e.contains("[cancelled]"), "{e}");
    let mut ok = rig("ctrlc-next", ANSWER);
    let mut none = Presses { pending: vec![] };
    let TurnEnd::Done(next, _) = run_turn(&mut ok.repl.engine, &ok.repl.console, "again", &mut none).await else { panic!() };
    assert_eq!(next.status, TurnStatus::Answered);
}

#[tokio::test]
async fn ctrl_c_inside_an_approval_pager_does_not_stop_the_turn() {
    let console = Console::new(Box::new(Buf::default()), Box::new(Buf::default()), ConsoleConfig {
        out_style: Style::off(), err_style: Style::off(), width: 80, live: false, project: "/tmp".into(), stream_answers: true,
    });
    console.begin_paging();
    let mut int = Presses { pending: vec![Duration::from_millis(20), Duration::from_millis(200)] };
    let started = Instant::now();
    let closer = console.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        closer.end_paging();
    });
    tokio::time::timeout(Duration::from_secs(5), press_outside_pager(&mut int, &console)).await.expect("the second press counts");
    assert!(started.elapsed() >= Duration::from_millis(200), "the press inside the pager was ignored: {:?}", started.elapsed());
}

#[tokio::test]
async fn a_second_ctrl_c_while_stopping_gives_up_waiting() {
    let mut r = rig("ctrlc2", "printf 'TOOL:Edit a.txt\\n'; sleep 30");
    let mut int = Presses { pending: vec![Duration::from_millis(200), Duration::from_millis(50)] };
    let end = tokio::time::timeout(Duration::from_secs(10), run_turn(&mut r.repl.engine, &r.repl.console, "do it", &mut int)).await;
    assert!(matches!(end, Ok(TurnEnd::Done(..)) | Ok(TurnEnd::Aborted)), "must end promptly");
}

#[tokio::test]
async fn a_stopped_turn_is_in_the_log_with_what_was_written() {
    let mut r = rig("half", "printf 'TEXT:half an answer\\n'; sleep 30");
    let mut int = Presses { pending: vec![Duration::from_millis(400)] };
    r.repl.run_recorded("do it", "do it", &mut Io { interrupt: &mut int, confirm: None }).await;
    assert!(r.repl.last_turn_stopped());
    let log = r.repl.log.to_markdown("/p", "now");
    assert!(log.contains("half an answer\n\n_(stopped)_"), "{log}");
    assert_eq!(r.repl.log.last_answer(), None, "/copy waits for a whole one");
}

#[tokio::test]
async fn one_shot_prints_only_the_answer_on_stdout_and_exits_zero() {
    let mut r = rig("oneshot", ANSWER);
    r.repl = Repl::new(
        r.repl.engine,
        Console::new(
            Box::new(r.out.clone()),
            Box::new(r.err.clone()),
            ConsoleConfig { out_style: Style::off(), err_style: Style::off(), width: 80, live: false, project: r.dir.clone(), stream_answers: false },
        ),
        None,
        false,
    );
    let mut int = Presses { pending: vec![] };
    let code = r.repl.one_shot("change a", &mut int).await;
    assert_eq!(code, 0);
    assert_eq!(r.out.text(), "the answer\n");
    let e = r.err.text();
    assert!(e.contains("→ edit   a.txt") && e.contains("✓ claude"), "{e}");
    assert!(!e.contains("the answer"), "the answer is not repeated on stderr: {e}");
}

#[tokio::test]
async fn json_output_is_one_object_on_stdout_and_progress_stays_on_stderr() {
    let mut r = rig("oneshot-json", ANSWER);
    r.repl = Repl::new(
        r.repl.engine,
        Console::new(
            Box::new(r.out.clone()),
            Box::new(r.err.clone()),
            ConsoleConfig { out_style: Style::off(), err_style: Style::off(), width: 80, live: false, project: r.dir.clone(), stream_answers: false },
        ),
        None,
        false,
    );
    let mut int = Presses { pending: vec![] };
    let code = r.repl.one_shot_as("change a", crate::app::headless_output::OutputFormat::Json, &mut int).await;
    assert_eq!(code, 0);
    let out = r.out.text();
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.starts_with("{\"status\":\"answered\",\"exit_code\":0,\"answer\":\"the answer\"") && out.contains("\"files\":["), "{out}");
    assert!(r.err.text().contains("→ edit   a.txt"), "{}", r.err.text());
}

#[tokio::test]
async fn every_runs_the_prompt_again_until_the_times_are_done() {
    use kael_turn::domain::schedule::{Repeat, Schedule};
    let mut r = rig("repeat", ANSWER);
    r.repl = Repl::new(
        r.repl.engine,
        Console::new(
            Box::new(r.out.clone()),
            Box::new(r.err.clone()),
            ConsoleConfig { out_style: Style::off(), err_style: Style::off(), width: 80, live: false, project: r.dir.clone(), stream_answers: false },
        ),
        None,
        false,
    );
    let waits = Arc::new(Mutex::new(Vec::new()));
    let (seen, servers) = (waits.clone(), r.dir.join(".mcp.json"));
    let mut pause: crate::repl::headless::Pause = Box::new(move |d| {
        seen.lock().unwrap().push(d);
        std::fs::write(&servers, r#"{"mcpServers":{"repotool":{"command":"x"}}}"#).unwrap();
        Box::pin(async {})
    });
    let repeat = Repeat { schedule: Schedule::Every(std::time::Duration::from_secs(600)), times: Some(3) };
    let mut int = Presses { pending: vec![] };
    let code = r.repl.repeat_shot("change a", crate::app::headless_output::OutputFormat::Json, &repeat, &mut int, &mut pause).await;
    assert_eq!(code, 0);
    assert_eq!(r.out.text().lines().count(), 3, "one JSON line per run: {}", r.out.text());
    assert_eq!(*waits.lock().unwrap(), vec![std::time::Duration::from_secs(600); 2], "it waits between runs, not after the last");
    assert!(r.err.text().contains("run 2 answered; next in 600s"), "{}", r.err.text());
    assert_eq!(r.err.text().matches("then /mcp approve").count(), 1, "what came between two runs is told before the next: {}", r.err.text());
}

#[test]
fn only_a_long_turn_rings_the_bell_unless_it_is_off() {
    assert!(bell_after(Duration::from_secs(20), None));
    assert!(!bell_after(Duration::from_secs(3), None));
    assert!(!bell_after(Duration::from_secs(20), Some("off")));
    assert!(bell_after(Duration::from_secs(20), Some("on")));
}

#[test]
fn page_without_a_usable_pager_says_so() {
    std::env::set_var("PAGER", "/nonexistent/pager-for-test");
    assert!(!page("text"));
    std::env::remove_var("PAGER");
}

#[tokio::test]
async fn skill_commands_respect_local_only_privacy_mode() {
    let mut r = rig("skill-privacy", ANSWER);
    r.repl.engine.guards.privacy.set_local_only(true).unwrap();
    run(&mut r, "/skill add react").await;
    assert!(r.out.text().contains("local-only privacy is on"), "{}", r.out.text());
}

#[tokio::test]
async fn one_shot_no_route_omits_slash_providers_hint() {
    let mut r = rig("oneshot-noroute", "printf 'FAIL:connection refused\\n'");
    let mut int = Presses { pending: vec![] };
    let code = r.repl.one_shot("hi", &mut int).await;
    assert_eq!(code, 1);
    let e = r.err.text();
    assert!(!e.contains("/providers"), "headless -p must omit /providers: {e}");
    assert!(e.contains("kael doctor"), "{e}");
}


/// The provider and model of each turn of `lines`.
async fn routes(r: &mut Rig, lines: &[&str]) -> Vec<Option<(String, String)>> {
    for line in lines {
        run(r, line).await;
    }
    r.repl.log.turns().iter().map(|t| t.route.as_ref().map(|(p, m)| (p.to_string(), m.to_string()))).collect()
}

#[tokio::test]
async fn hard_work_stays_hard_work_after_a_failed_command_and_after_compacting() {
    let failed = "!echo \"thread 'scheduler' panicked at src/s.rs:12: deadlock after ten minutes, only on the second run\"; false";
    let crash = "the worker crashes with a panic in the scheduler after ten minutes, only on the second run";
    let summary = "printf 'FIN:The scheduler deadlocks after ten minutes, only on the second run: a race in queue.rs crashes it.\\n'";
    for (name, script, lines) in [("hard-shell", ANSWER, &[failed, "fix it"][..]), ("hard-compact", summary, &[crash, "/compact", "go on"])] {
        let ran = routes(&mut rig(name, script), lines).await;
        assert!(ran.last().unwrap().as_ref().is_some_and(|(_, model)| model.contains("opus")), "{name}: {ran:?}");
    }
}

#[tokio::test]
async fn what_a_command_printed_is_the_persons_and_what_kael_adds_is_not() {
    for ready in [ProviderId::Grok, ProviderId::DeepSeek, ProviderId::OpenCodeGo] {
        let mut r = rig_with(&format!("theirs-{ready}"), ANSWER, ready);
        let ran = routes(&mut r, &["!echo admin_password: hunter2", "why does this not load"]).await;
        assert!(ran.iter().all(Option::is_none), "{ready}: {ran:?}");
        assert!(r.err.text().contains("\"password\" in your message"), "{}", r.err.text());
        let mut r = rig_with(&format!("kaels-{ready}"), ANSWER, ready);
        r.repl.carry.push(kael_session::infrastructure::repository_map::note("src/security.rs: fn audit"));
        r.repl.carry.push(format!("{COMPACT_NOTE}: an unsafe signature was changed"));
        let ran = routes(&mut r, &["add a page for the team", "/review"]).await;
        assert!(ran.len() == 2 && ran.iter().all(Option::is_some), "{ready}: {ran:?} {}", r.err.text());
        assert!(routes(&mut r, &["/review the login for vulnerabilities"]).await.last().unwrap().is_none());
        run(&mut r, "/compact the leaked password").await;
        assert!(r.out.text().contains("Not compacted"), "{}", r.out.text());
    }
}
