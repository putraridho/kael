//! Scenarios: banner, suggestions, update, turns, ctrl keys, help views.

use super::prelude::*;
use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(the_banner_is_one_line_naming_the_ready_providers),
    scenario!(an_answer_that_offers_a_next_step_suggests_it_and_right_takes_it),
    scenario!(update_shows_the_new_commits_asks_then_pulls_and_reinstalls),
    scenario!(a_typed_prompt_runs_a_turn_with_tools_answer_and_summary),
    scenario!(status_line_shows_during_a_slow_turn_and_is_erased_after),
    scenario!(ctrl_c_stops_the_turn_not_the_program_and_leaves_no_process_behind),
    scenario!(ctrl_c_at_the_prompt_warns_and_a_second_one_exits),
    scenario!(ctrl_c_twice_far_apart_does_not_exit),
    scenario!(ctrl_d_exits_cleanly_and_saves_the_session),
    scenario!(help_lists_every_command_and_the_keys),
    scenario!(agents_prints_the_recorded_workers_of_this_conversation),
];

fn the_banner_is_one_line_naming_the_ready_providers(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "banner")?;
    prompt_ready(&mut p, 15)?;
    let rows: Vec<String> = p.vt.screen().into_iter().filter(|r| !r.trim().is_empty()).collect();
    let line = banner_line(&p);
    if !re(r"^Kael \d+\.\d+\.\d+\S* · ").is_match(&line) {
        fail!("the banner should start with the name and version:\n{}", p.screen_tail());
    }
    if !line.contains("claude ready") {
        fail!("the banner should name the ready provider in words:\n{}", p.screen_tail());
    }
    if !rows.get(1).is_some_and(|r| r.starts_with("KAEL ── ")) || !rows.get(2).is_some_and(|r| r.starts_with("› ")) {
        fail!("the header row and the input row should follow the one banner line:\n{}", p.screen_tail());
    }
    if p.visible().contains("checking your AI accounts") || p.visible().contains("K A E L") {
        fail!("the boot screen must be erased once the providers answered, not left above the banner:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn an_answer_that_offers_a_next_step_suggests_it_and_right_takes_it(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "suggest")?;
    prompt_ready(&mut p, 15)?;
    ask_for(&mut p, "please offernext", "Want me to commit this and tag v9.9.9?", 20)?;
    let rows = p.vt.screen();
    let box_shown = rows.iter().any(|r| r.starts_with("› commit this and tag v9.9.9"));
    if !box_shown || !rows.iter().any(|r| r.contains("→ to accept")) {
        fail!("the empty box should show the offered step and how to take it:\n{}", p.screen_tail());
    }
    p.send("\x1b[C")?;
    p.settle(0.3)?;
    p.send("\r")?;
    p.expect("you    commit this and tag v9.9.9", 15, "the suggestion, sent as typed")?;
    p.expect(ANSWER, 15, "its answer")?;
    wait_prompt(&mut p, 15, "the next prompt")?;
    if p.vt.screen().iter().any(|r| r.contains("→ to accept")) {
        fail!("an answer without an offer leaves no suggestion:\n{}", p.screen_tail());
    }
    p.send("please off")?;
    p.settle(0.3)?;
    if !p.vt.screen().iter().any(|r| r.starts_with("› please offernext")) {
        fail!("the typed text should be followed by the rest of the earlier message:\n{}", p.screen_tail());
    }
    p.send("\x1b[C")?;
    p.settle(0.2)?;
    p.send("\x15")?;
    p.send("please offernextpause\r")?;
    p.expect("you    please offernextpause", 15, "the sent message")?;
    p.settle(0.3)?;
    p.send("/keys\r")?;
    p.expect("search earlier messages for what is typed", 5, "the key sheet, at once while the turn works")?;
    p.send("hello\r")?;
    p.expect("Want me to commit this and tag v9.9.9?", 15, "the answer with its offer")?;
    p.expect("you    hello", 15, "the queued message, run after the turn")?;
    p.expect(ANSWER, 15, "its answer")?;
    wait_prompt(&mut p, 15, "the prompt after the queued message")?;
    p.settle(0.5)?;
    if p.vt.screen().iter().any(|r| r.contains("→ to accept")) {
        fail!("a queued message that ran should clear the offer:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn git(cwd: &str, args: &[&str]) -> R {
    let out = Command::new("git").args(["-c", "user.email=t@t", "-c", "user.name=t"]).args(args).current_dir(cwd).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
    if !out.success() {
        fail!("git {args:?} failed in {cwd}");
    }
    Ok(())
}

fn update_shows_the_new_commits_asks_then_pulls_and_reinstalls(w: &World) -> R {
    let up = path_in(&w.tmp, "src-upstream");
    let clone = path_in(&w.tmp, "src-clone");
    std::fs::create_dir_all(path_in(&up, "scripts"))?;
    std::fs::write(path_in(&up, "Cargo.toml"), "[package]\nversion = \"0.0.1\"\n")?;
    std::fs::write(path_in(&up, "scripts/install.sh"), "#!/bin/sh\necho FAKE INSTALL RAN\n: > installed\n")?;
    std::fs::set_permissions(path_in(&up, "scripts/install.sh"), std::fs::Permissions::from_mode(0o755))?;
    git(&up, &["init", "-q", "-b", "main"])?;
    git(&up, &["add", "-A"])?;
    git(&up, &["commit", "-qm", "first"])?;
    git(&w.tmp, &["clone", "-q", &up, &clone])?;
    std::fs::write(path_in(&up, "Cargo.toml"), "[package]\nversion = \"9.9.9\"\n")?;
    git(&up, &["commit", "-qam", "release 9.9.9"])?;

    let mut p = Pty::start(w, &[&w.repo], "update", Some(w.env(&[("JEV_SOURCE_DIR", Some(&clone))])), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    p.send("/update\r")?;
    p.expect("→ 9.9.9: 1 new commit on origin/main", 15, "the version change and the commit count")?;
    p.expect("release 9.9.9", 5, "the incoming commit")?;
    p.expect("Pull it and reinstall Kael now?", 10, "the confirmation card")?;
    p.settle(0.3)?;
    p.send("y")?;
    p.expect("FAKE INSTALL RAN", 15, "the install script's output")?;
    p.expect("Kael 9.9.9 is installed", 15, "the result")?;
    if !exists(&path_in(&clone, "installed")) {
        fail!("the install script should have run in the checkout");
    }
    wait_prompt(&mut p, 10, "the prompt")?;
    p.send("/update\r")?;
    p.expect("the checkout is newer than the installed program", 15, "the reinstall offer")?;
    p.expect("Reinstall Kael from the checkout now?", 10, "its confirmation card")?;
    p.settle(0.3)?;
    p.send("n")?;
    p.expect("Left as it is.", 10, "the refusal")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    let mut manifest = std::fs::OpenOptions::new().append(true).open(path_in(&clone, "Cargo.toml"))?;
    std::io::Write::write_all(&mut manifest, b"# local edit\n")?;
    drop(manifest);
    p.send("/update\r")?;
    p.expect("uncommitted changes to tracked files", 15, "the refusal with local changes")?;
    quit_with_ctrl_d(&mut p)
}

fn a_typed_prompt_runs_a_turn_with_tools_answer_and_summary(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "turn")?;
    prompt_ready(&mut p, 15)?;
    p.send("explain the code quick\r")?;
    p.expect("you    explain the code quick", 15, "the sent message, kept in the scrollback")?;
    p.expect("→ read   1 file", 15, "the run of tool calls as one row")?;
    p.expect(ANSWER, 15, "the answer")?;
    p.expect("✓ claude", 15, "the turn summary")?;
    let summary = wait_prompt(&mut p, 15, "the next prompt")?;
    let line = summary.split('\n').rfind(|l| l.contains("✓ claude")).unwrap_or("").to_string();
    if !summary.contains("→ route  claude · claude-sonnet-5-6") {
        fail!("the route row should lead the turn with the provider and model:\n{}", p.screen_tail());
    }
    for part in ["in 15", "out 3"] {
        if line.contains(part) {
            fail!("token counts belong to /cost, not every turn: {line:?}");
        }
    }
    if !re(r"Worked for \d+(ms|s)\b").is_match(&line) {
        fail!("summary line should have the elapsed time: {line:?}");
    }
    quit_with_ctrl_d(&mut p)
}

/// The five-dot working meters drawn in `turn` (each dot told apart by colour sequences or glyph).
pub(super) fn meters_in(turn: &str) -> BTreeSet<String> {
    re("[●○](?:\x1b\\[[0-9;]*m|[●○])*")
        .find_iter(turn)
        .map(|m| m.as_str().to_string())
        .filter(|m| m.matches(['●', '○']).count() == 5)
        .collect()
}

fn status_line_shows_during_a_slow_turn_and_is_erased_after(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "status")?;
    prompt_ready(&mut p, 15)?;
    let start = p.raw.len();
    p.send("slow work please\r")?;
    let meter = re("[●○]{5}");
    let deadline = Instant::now() + Duration::from_secs(15);
    while !meter.is_match(&strip_known_escapes(&text(&p.raw[start..]))) {
        if Instant::now() > deadline {
            fail!("no working row appeared during a slow turn:\n{}", p.tail());
        }
        p.pump(0.1)?;
    }
    p.expect("✓ claude", 20, "the end of the slow turn")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    let turn = text(&p.raw[start..]);
    let frames = meter.find_iter(&strip_known_escapes(&turn)).count();
    if frames < 5 {
        fail!("the working row should be redrawn about every 100 ms (saw {frames} frames in a 3 s turn)");
    }
    let drawn = meters_in(&turn);
    if drawn.len() < 2 {
        fail!("the working meter should move during a slow turn, it was drawn {} way(s): {drawn:?}", drawn.len());
    }
    let stop = re("esc\\]?(?:\x1b\\[[0-9;]*m| )+stop");
    let Some(last_stop) = stop.find_iter(&turn).last() else {
        fail!("the working row should show its stop key");
    };
    if !turn[last_stop.end()..].contains("\x1b[J") {
        fail!("the working row was not erased (no \\x1b[J after the last working-row frame)");
    }
    if rfind_i(&turn, "\x1b[?25h") < find_i(&turn, "\x1b[?25l") {
        fail!("the cursor was hidden for the working row and never shown again");
    }
    if !strip_known_escapes(&turn).contains("running cargo test") {
        fail!("the tool call should show on the working row");
    }
    quit_with_ctrl_d(&mut p)
}

fn ctrl_c_stops_the_turn_not_the_program_and_leaves_no_process_behind(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "ctrl-c-turn")?;
    prompt_ready(&mut p, 15)?;
    p.send("please stall forever\r")?;
    p.expect("running sleep 300", 15, "the working row of the stalled turn")?;
    let (cli, child) = (w.pid_file("cli.pid")?, w.pid_file("child.pid")?);
    if !(alive(cli) && alive(child)) {
        fail!("the fake CLI and its child should be running before Ctrl-C");
    }
    p.send("\x03")?;
    p.expect("Stopped after", 10, "the `stopped` summary after Ctrl-C")?;
    wait_prompt(&mut p, 10, "the prompt after the stopped turn")?;
    if !p.still_running() {
        fail!("Ctrl-C during a turn must not exit the program (exit {:?}):\n{}", p.exit, p.tail());
    }
    wait_dead(cli, "the fake CLI", 5.0)?;
    wait_dead(child, "the fake CLI's child process", 5.0)?;
    ask(&mut p, "explain quick")?;
    quit_with_ctrl_d(&mut p)
}

fn ctrl_c_at_the_prompt_warns_and_a_second_one_exits(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "ctrl-c-idle")?;
    prompt_ready(&mut p, 15)?;
    p.send("half typed")?;
    p.settle(0.3)?;
    p.send("\x03")?;
    p.settle(0.4)?;
    if !at_empty_prompt(&p) {
        fail!("Ctrl-C on typed text should clear the box:\n{}", p.screen_tail());
    }
    p.send("\x03")?;
    p.expect("Press Ctrl-C again to exit", 5, "the exit hint")?;
    if !p.still_running() {
        fail!("Ctrl-C at the prompt must not exit at once");
    }
    p.send("\x03")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("the second Ctrl-C should exit cleanly (0), got {code}");
    }
    Ok(())
}

fn ctrl_c_twice_far_apart_does_not_exit(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "ctrl-c-slow")?;
    prompt_ready(&mut p, 15)?;
    p.send("\x03")?;
    p.expect("Press Ctrl-C again to exit", 5, "the exit hint")?;
    p.settle(3.4)?;
    p.send("\x03")?;
    p.expect("Press Ctrl-C again to exit", 5, "the hint again, because the window had passed")?;
    if !p.still_running() {
        fail!("two Ctrl-Cs more than 2 s apart must not exit");
    }
    quit_with_ctrl_d(&mut p)
}

fn ctrl_d_exits_cleanly_and_saves_the_session(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "ctrl-d")?;
    prompt_ready(&mut p, 15)?;
    ask(&mut p, "explain quick")?;
    quit_with_ctrl_d(&mut p)?;
    let db = path_in(&w.jev_state(), "sessions.db");
    let saved = if std::path::Path::new(&db).is_file() { sqlite_row_count(&db, "sessions")? } else { 0 };
    if saved == 0 {
        fail!("the session should have been saved in <state>/sessions.db");
    }
    Ok(())
}

fn help_lists_every_command_and_the_keys(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "help")?;
    prompt_ready(&mut p, 15)?;
    p.send("/help\r")?;
    p.expect("COMMANDS & SHORTCUTS", 10, "the title of /help")?;
    p.expect("KEYS", 10, "the keys section of /help")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    let shown = p.visible();
    for name in ["/model", "/provider", "/agents", "/new", "/resume", "/diff", "/undo", "/quit", "/help", "/status", "/providers", "/doctor"] {
        if !shown.contains(name) {
            fail!("/help should list {name}:\n{}", p.tail_of(2500));
        }
    }
    for key in ["Ctrl-C", "Ctrl-D", "Alt-Enter", "Tab"] {
        if !shown.contains(key) {
            fail!("/help should list the key {key}");
        }
    }
    quit_with_ctrl_d(&mut p)
}

fn agents_prints_the_recorded_workers_of_this_conversation(w: &World) -> R {
    let workers = path_in(&w.jev_state(), "workers");
    std::fs::create_dir_all(&workers)?;
    let conversation = w.seed_conversation()?;
    let record = serde_json::json!({"worker_id": "w1", "path": w.repo, "repo": w.repo, "provider": "codex", "model": "gpt-x", "created_ms": 1000, "running": true, "conversation": conversation});
    std::fs::write(path_in(&workers, "w1.json"), record.to_string())?;
    let other = serde_json::json!({"worker_id": "w2", "path": w.repo, "repo": w.repo, "provider": "grok", "model": "grok-y", "created_ms": 1000, "running": true, "conversation": "another-terminal"});
    std::fs::write(path_in(&workers, "w2.json"), other.to_string())?;
    let mut p = Pty::new(w, &["-c", &w.repo], "agents")?;
    prompt_ready(&mut p, 15)?;
    p.send("/agents\r")?;
    p.expect("gpt-x", 10, "the recorded worker in /agents")?;
    p.expect("stops splitting tasks", 5, "the end of the list")?;
    if !p.visible().contains("FINISHED") && !p.visible().contains("WORKING") {
        fail!("/agents should name the worker's state in words:\n{}", p.tail());
    }
    if p.visible().contains("grok-y") {
        fail!("/agents should not list another conversation's worker:\n{}", p.tail());
    }
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/agents w1\r")?;
    p.expect("No steps logged", 10, "the worker's own steps")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}
