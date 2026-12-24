//! Scenarios: learning commands, editing, history, diffs, print mode, colour, stdin.

use super::prelude::*;
use super::startup::meters_in;
use std::collections::BTreeSet;
use std::process::{Command, Stdio};

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(help_search_tips_cheat_sheet_and_whatsnew_teach_the_tool),
    scenario!(vim_mode_edits_in_normal_mode_and_sends_on_enter),
    scenario!(reduced_motion_keeps_the_working_row_still),
    scenario!(tab_completes_a_command),
    scenario!(an_unknown_command_suggests_the_closest),
    scenario!(history_persists_across_two_runs),
    scenario!(alt_enter_and_paste_make_one_multi_line_message),
    scenario!(diff_and_undo_review_what_a_turn_changed),
    scenario!(diff_all_and_the_checkpoint_list_name_the_changed_file),
    scenario!(diff_review_asks_per_hunk_and_a_revert_still_leaves_undo_working),
    scenario!(rewind_asks_before_putting_files_back),
    scenario!(a_turn_every_model_failed_names_each_one_and_the_session_goes_on),
    scenario!(the_first_run_hint_shows_once_per_machine),
    scenario!(print_mode_prints_only_the_answer_on_stdout),
    scenario!(print_mode_exit_codes),
    scenario!(the_answer_names_who_wrote_it_in_the_speaker_column_never_in_a_provider_colour),
    scenario!(no_color_output_has_no_escape_bytes),
    scenario!(piped_stdin_still_works_line_by_line),
];

fn help_search_tips_cheat_sheet_and_whatsnew_teach_the_tool(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "learn")?;
    prompt_ready(&mut p, 15)?;
    p.send("/help diff\r")?;
    p.expect("Help matching", 10, "the search heading")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    if !p.visible().contains("/diff [") || after_last(&p.visible(), "Help matching").contains("/status") {
        fail!("/help diff should list /diff and only matches:\n{}", p.tail_of(1500));
    }
    p.send("/tips\r")?;
    p.expect("Shift-Tab cycles the mode", 10, "the tips")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/whatsnew\r")?;
    p.expect("New since", 10, "the changelog")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("?")?;
    p.expect("vim input mode", 10, "the cheat sheet after ? on an empty box")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn vim_mode_edits_in_normal_mode_and_sends_on_enter(w: &World) -> R {
    let mut p = Pty::start(w, &[&w.repo], "vim", Some(w.env(&[("JEV_VIM", Some("1"))])), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    p.send("xexplain quick")?;
    p.settle(0.3)?;
    p.send("\x1b")?;
    p.settle(0.5)?;
    if !p.visible().contains("NORMAL") {
        fail!("Esc should enter vim normal mode:\n{}", p.screen_tail());
    }
    p.send("0x")?;
    p.settle(0.3)?;
    p.send("\r")?;
    p.expect(ANSWER, 15, "an answer to the message edited in normal mode")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn reduced_motion_keeps_the_working_row_still(w: &World) -> R {
    let mut p = Pty::start(w, &[&w.repo], "still", Some(w.env(&[("JEV_REDUCED_MOTION", Some("1"))])), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    let start = p.raw.len();
    p.send("slow work please\r")?;
    p.expect("✓ claude", 20, "the end of the slow turn")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    let turn = text(&p.raw[start..]);
    let mut meters = meters_in(&turn);
    if meters.is_empty() {
        fail!("a still dot meter should show on the working row:\n{}", p.tail());
    }
    if meters.len() > 1 {
        fail!("the working meter should keep still with JEV_REDUCED_MOTION, drawn {} ways: {meters:?}", meters.len());
    }
    let still = meters.pop_first().unwrap_or_default();
    if !re(r"^●●●\x1b\[[0-9;]*m(?:\x1b\[[0-9;]*m)*○○(?:\x1b|$)").is_match(&still) {
        fail!("the still meter should be three filled dots then two empty ones: {still:?}");
    }
    quit_with_ctrl_d(&mut p)
}

fn tab_completes_a_command(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "tab")?;
    prompt_ready(&mut p, 15)?;
    p.send("/stat\t")?;
    p.settle(0.4)?;
    p.send("\r")?;
    p.expect("Orchestrate", 10, "`/stat` + Tab to run as /status")?;
    if p.visible().contains("unknown command") {
        fail!("Tab did not complete /stat to /status");
    }
    quit_with_ctrl_d(&mut p)
}

fn an_unknown_command_suggests_the_closest(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "unknown")?;
    prompt_ready(&mut p, 15)?;
    p.send("/provders\r")?;
    p.expect("unknown command /provders", 10, "the unknown-command message")?;
    p.expect("Did you mean /providers?", 5, "the suggestion")?;
    p.expect("/help", 5, "the pointer to /help")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    if p.visible().contains("✓ claude") {
        fail!("a mistyped command must not be sent to the model");
    }
    quit_with_ctrl_d(&mut p)
}

fn history_persists_across_two_runs(w: &World) -> R {
    let mut first = Pty::new(w, &[&w.repo], "history-1")?;
    prompt_ready(&mut first, 15)?;
    ask(&mut first, "remember this message quick")?;
    quit_with_ctrl_d(&mut first)?;
    drop(first);
    let history = path_in(&w.jev_state(), "history");
    if !exists(&history) {
        fail!("no history file was written");
    }
    let mode = mode_of(&history)?;
    if mode != 0o600 {
        fail!("the history file should be private (0600), is {mode:#o}");
    }
    let mut second = Pty::new(w, &[&w.repo], "history-2")?;
    prompt_ready(&mut second, 15)?;
    second.send("\x1b[A")?;
    second.expect("remember this message quick", 5, "the previous line recalled with the up arrow")?;
    second.send("\x15")?;
    quit_with_ctrl_d(&mut second)
}

fn alt_enter_and_paste_make_one_multi_line_message(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "multiline")?;
    prompt_ready(&mut p, 15)?;
    p.send("first line\x1b\rexplain quick\r")?;
    p.expect(ANSWER, 15, "an answer to the two-line message")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    if p.visible().matches("✓ claude").count() != 1 {
        fail!("Alt-Enter should add a line, not send the message");
    }
    let before = p.visible().matches(ANSWER).count();
    p.send("\x1b[200~pasted one\nexplain quick two\x1b[201~")?;
    p.settle(0.5)?;
    if p.visible().matches(ANSWER).count() != before {
        fail!("a bracketed paste with a newline must not send anything by itself");
    }
    p.send("\r")?;
    p.expect(ANSWER, 15, "an answer to the pasted message")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    if p.visible().matches("✓ claude").count() != 2 {
        fail!("the pasted two lines should be ONE message (one turn)");
    }
    quit_with_ctrl_d(&mut p)
}

fn diff_and_undo_review_what_a_turn_changed(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "undo")?;
    prompt_ready(&mut p, 15)?;
    p.send("edit a file quick\r")?;
    p.expect("new.txt", 15, "the changed file under the summary")?;
    p.expect("/diff to review, /undo to revert", 5, "the review hint")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/diff\r")?;
    p.expect("+ hi", 10, "the diff")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/undo\r")?;
    p.expect("Revert 1 file?", 10, "the confirmation card")?;
    p.settle(0.3)?;
    p.send("y")?;
    p.expect("reverted", 10, "the confirmation of the undo")?;
    if exists(&path_in(&w.repo, "new.txt")) {
        fail!("/undo should have removed the file the turn created");
    }
    quit_with_ctrl_d(&mut p)
}

fn diff_all_and_the_checkpoint_list_name_the_changed_file(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "diffall")?;
    prompt_ready(&mut p, 15)?;
    p.send("edit a file quick\r")?;
    p.expect("/diff to review, /undo to revert", 15, "the review hint")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/diff --all\r")?;
    p.expect("+ hi", 10, "the net diff of the session")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/rewind\r")?;
    p.expect("/rewind <number>", 10, "the numbered turns and how to rewind")?;
    quit_with_ctrl_d(&mut p)
}

fn diff_review_asks_per_hunk_and_a_revert_still_leaves_undo_working(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "review")?;
    prompt_ready(&mut p, 15)?;
    p.send("edit a file quick\r")?;
    p.expect("/diff to review, /undo to revert", 15, "the review hint")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/diff --review\r")?;
    p.expect("Revert this hunk?", 10, "the per-hunk question")?;
    p.settle(0.3)?;
    p.send("n")?;
    p.expect("1 kept, 0 reverted", 10, "the review summary")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    if !exists(&path_in(&w.repo, "new.txt")) {
        fail!("declining the hunk must leave the file");
    }
    p.send("/undo\r")?;
    p.expect("Revert 1 file?", 10, "the confirmation card")?;
    p.settle(0.3)?;
    p.send("y")?;
    p.expect("reverted", 10, "the confirmation of the undo")?;
    quit_with_ctrl_d(&mut p)
}

fn rewind_asks_before_putting_files_back(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "rewind")?;
    prompt_ready(&mut p, 15)?;
    p.send("edit a file quick\r")?;
    p.expect("/diff to review, /undo to revert", 15, "the review hint")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/rewind 1\r")?;
    p.expect("Would undo 1 turn", 10, "what a rewind would do")?;
    p.expect("Rewind to before turn 1?", 10, "the question")?;
    p.settle(0.3)?;
    p.send("y")?;
    p.expect("rewound", 10, "the confirmation of the rewind")?;
    if exists(&path_in(&w.repo, "new.txt")) {
        fail!("/rewind 1 should have removed the file the turn created");
    }
    quit_with_ctrl_d(&mut p)
}

fn a_turn_every_model_failed_names_each_one_and_the_session_goes_on(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "failed")?;
    prompt_ready(&mut p, 15)?;
    p.send("make it fail\r")?;
    p.expect("No model could finish this turn", 15, "the error title")?;
    p.expect("(error: segmentation fault)", 5, "each model tried, with the CLI's message")?;
    p.expect("/providers", 5, "where to see what can run")?;
    p.expect("kael doctor", 5, "a next step")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    let shown = p.visible();
    if shown.contains("Other") || shown.contains("Err(") || shown.contains("{ ") {
        fail!("no Debug output may reach the user:\n{}", p.tail());
    }
    ask(&mut p, "explain quick")?;
    quit_with_ctrl_d(&mut p)
}

fn the_first_run_hint_shows_once_per_machine(w: &World) -> R {
    let marker = path_in(&w.jev_state(), "first-run-done");
    std::fs::remove_file(&marker)?;
    let mut first = Pty::new(w, &[&w.repo], "first-run-1")?;
    prompt_ready(&mut first, 15)?;
    let shown = first.visible();
    if !shown.contains("Only one AI account is connected") || !shown.contains("/doctor") {
        fail!("the first start should show the hint and point at /doctor:\n{}", first.tail());
    }
    if !exists(&marker) {
        fail!("the marker file was not written after showing the hint");
    }
    quit_with_ctrl_d(&mut first)?;
    drop(first);
    let mut second = Pty::new(w, &[&w.repo], "first-run-2")?;
    prompt_ready(&mut second, 15)?;
    if second.visible().contains("Only one AI account is connected") {
        fail!("the hint must never be shown twice");
    }
    second.send("/doctor\r")?;
    second.expect("claude is ready", 15, "/doctor still available")?;
    quit_with_ctrl_d(&mut second)
}

fn print_mode_prints_only_the_answer_on_stdout(w: &World) -> R {
    let r = run_cli(w, &["-p", "say hi quick", &w.repo])?;
    if r.code != 0 {
        fail!("-p should exit 0, got {}; stderr:\n{}", r.code, r.stderr);
    }
    if r.stdout != format!("{ANSWER}\n") {
        fail!("stdout should be exactly the answer, got {:?}", r.stdout);
    }
    if !r.stderr.contains("→ claude") || !r.stderr.contains("✓ claude") {
        fail!("route and summary belong on stderr:\n{}", r.stderr);
    }
    let r2 = run_cli_with(w, &["-p", "-"], None, Some("read this prompt quick\n"), 30)?;
    if r2.code != 0 || r2.stdout != format!("{ANSWER}\n") {
        fail!("-p - should read the prompt from stdin: {} {:?} {:?}", r2.code, r2.stdout, r2.stderr);
    }
    Ok(())
}

/// A child process killed and reaped when dropped.
struct Reaped(std::process::Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn print_mode_exit_codes(w: &World) -> R {
    let r = run_cli(w, &["-p", "make it fail", &w.repo])?;
    if r.code != 1 || !r.stdout.is_empty() {
        fail!("a failed one-shot should exit 1 with an empty stdout, got {} {:?}", r.code, r.stdout);
    }
    if !r.stderr.contains("No model could finish this turn") || !r.stderr.contains("segmentation fault") || !r.stderr.contains("kael doctor") {
        fail!("the failure should be explained on stderr:\n{}", r.stderr);
    }
    let empty = run_cli(w, &["-p", "  "])?;
    if empty.code != 2 || !empty.stderr.contains("empty") {
        fail!("an empty prompt is a usage error (2), got {}: {:?}", empty.code, empty.stderr);
    }
    let mut child = Reaped(
        Command::new(bin()).args(["-p", "please stall forever", &w.repo]).env_clear().envs(w.env(&[])).current_dir(&w.repo).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?,
    );
    let (cli, grandchild) = (w.pid_file("cli.pid")?, w.pid_file("child.pid")?);
    sleep(0.5);
    // SAFETY: sending SIGINT to the child process we started.
    unsafe { libc::kill(child.0.id() as i32, libc::SIGINT) };
    let deadline = Instant::now() + Duration::from_secs(15);
    let code = loop {
        if let Some(status) = child.0.try_wait()? {
            use std::os::unix::process::ExitStatusExt;
            break status.code().unwrap_or_else(|| -status.signal().unwrap_or(0));
        }
        if Instant::now() > deadline {
            fail!("-p did not stop after SIGINT");
        }
        sleep(0.02);
    };
    if code != 130 {
        fail!("a one-shot stopped with Ctrl-C should exit 130, got {code}");
    }
    wait_dead(cli, "the fake CLI", 5.0)?;
    wait_dead(grandchild, "the fake CLI's child process", 5.0)
}

fn the_answer_names_who_wrote_it_in_the_speaker_column_never_in_a_provider_colour(w: &World) -> R {
    let mut p = Pty::start(w, &[&w.repo], "gutter", Some(w.env(&[("JEV_CODE_GUTTER", Some("1"))])), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    p.send("explain the code quick\r")?;
    p.expect(&format!("sonnet {ANSWER}"), 15, "the speaker in the left column beside the answer")?;
    wait_prompt(&mut p, 15, "the next prompt")?;
    if p.visible().contains('\u{258c}') {
        fail!("the answer should have no provider-coloured bar");
    }
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let r = run_cli_with(w, &["-p", "say hi quick", &w.repo], Some(w.env(&[("JEV_CODE_GUTTER", Some("1")), ("NO_COLOR", Some("1"))])), None, 30)?;
    if !r.stdout.contains(ANSWER) {
        fail!("-p with JEV_CODE_GUTTER=1 should print the answer, got {:?}", r.stdout);
    }
    expect_no_escapes("-p stdout with JEV_CODE_GUTTER=1", &r.stdout)?;
    expect_no_escapes("-p stderr with JEV_CODE_GUTTER=1", &r.stderr)?;
    let mut off = Pty::new(w, &[&w.repo], "gutter-off")?;
    prompt_ready(&mut off, 15)?;
    off.send("explain the code quick\r")?;
    off.expect(ANSWER, 15, "the answer")?;
    wait_prompt(&mut off, 15, "the next prompt")?;
    if off.visible().contains('\u{258c}') {
        fail!("the answer should have no provider-coloured bar");
    }
    quit_with_ctrl_d(&mut off)
}

fn no_color_output_has_no_escape_bytes(w: &World) -> R {
    let env = w.env(&[("NO_COLOR", Some("1"))]);
    let r = run_cli_with(w, &["-p", "say hi quick", &w.repo], Some(env.clone()), None, 30)?;
    expect_no_escapes("-p stdout", &r.stdout)?;
    expect_no_escapes("-p stderr", &r.stderr)?;
    let r = run_cli(w, &["--no-color", "-p", "say hi quick", &w.repo])?;
    expect_no_escapes("--no-color stderr", &r.stderr)?;
    let r = run_cli_with(w, &[&w.repo], Some(env.clone()), Some("explain quick\n/help\n/status\n/quit\n"), 30)?;
    expect_no_escapes("a piped session's stdout", &r.stdout)?;
    expect_no_escapes("a piped session's stderr", &r.stderr)?;
    let d = run_cli_with(w, &["doctor", &w.repo], Some(env.clone()), None, 30)?;
    expect_no_escapes("doctor", &format!("{}{}", d.stdout, d.stderr))?;
    let mut p = Pty::start(w, &[&w.repo], "no-color", Some(env), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    p.send("slow work please\r")?;
    p.expect(ANSWER, 20, "the answer")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    let raw = text(&p.raw);
    if re(r"\x1b\[[0-9;]*m").is_match(&raw) {
        fail!("NO_COLOR=1 must not produce colour sequences in a session");
    }
    let meter = re(r"([●○]{5})  \d");
    let meters: BTreeSet<String> = meter.captures_iter(&strip_known_escapes(&raw)).map(|c| c[1].to_string()).collect();
    if meters != BTreeSet::from(["●●●○○".to_string()]) {
        fail!("with NO_COLOR=1 the working meter should be drawn one way, ●●●○○: {meters:?}");
    }
    quit_with_ctrl_d(&mut p)
}

fn piped_stdin_still_works_line_by_line(w: &World) -> R {
    let r = run_cli_with(w, &[&w.repo], None, Some("explain quick\n/status\nexplain again quick\n/quit\n"), 30)?;
    if r.code != 0 {
        fail!("a piped session should exit 0, got {}; stderr:\n{}", r.code, r.stderr);
    }
    if r.stdout.matches(ANSWER).count() != 2 {
        fail!("both piped prompts should be answered:\n{}", r.stdout);
    }
    if !r.stdout.contains("Kael") || !r.stdout.contains("Routing") {
        fail!("the banner and /status belong on stdout:\n{}", r.stdout);
    }
    if r.stderr.replace("\r\n", "\n").contains('\r') {
        fail!("no status-line redraws may be written when stderr is not a terminal");
    }
    let eof = run_cli_with(w, &[&w.repo], None, Some(""), 30)?;
    if eof.code != 0 {
        fail!("end of input should end the session with 0, got {}", eof.code);
    }
    Ok(())
}
