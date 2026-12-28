//! Scenarios: tool approval cards.

use super::prelude::*;
use serde_json::json;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(a_tool_that_needs_approval_asks_and_y_lets_it_run_once),
    scenario!(n_denies_with_a_reason_and_the_turn_goes_on),
    scenario!(always_saves_a_private_rule_and_the_next_turn_does_not_ask_again),
    scenario!(always_for_one_command_is_no_yes_to_the_settings_a_project_without_git_came_with),
    scenario!(always_for_one_command_is_no_yes_to_the_settings_there_when_kael_first_looks_in_a_repository),
    scenario!(always_with_a_folder_is_a_yes_to_that_rule_and_folder_alone_without_git),
    scenario!(always_with_a_folder_is_a_yes_to_that_rule_and_folder_alone_after_git_init),
    scenario!(always_with_a_folder_counts_where_the_settings_are_committed),
    scenario!(a_sub_agent_question_shows_the_whole_prompt_before_the_key),
    scenario!(a_read_of_a_system_folder_is_never_offered_always),
    scenario!(ctrl_c_at_the_question_denies_stops_the_turn_and_leaves_no_process_behind),
    scenario!(keys_typed_ahead_never_answer_a_card_and_up_down_never_move_the_choice),
    scenario!(a_question_the_cli_withdraws_is_erased_and_the_keyboard_stays_with_the_box),
    scenario!(without_a_terminal_a_tool_that_needs_approval_is_left_to_claude_and_the_hint_is_not_in_the_answer),
    scenario!(a_long_command_scrolls_inside_its_card_and_a_withdrawal_takes_the_card_away),
    scenario!(an_auto_turn_skips_a_refused_command_and_skipped_runs_it),
    scenario!(auto_mode_picked_at_a_card_settles_it),
    scenario!(a_one_shot_auto_run_lists_what_it_skipped),
    scenario!(in_auto_mode_questions_and_forms_do_not_wait),
    scenario!(elicitation_returns_a_boolean_answer),
    scenario!(elicitation_decline_returns_to_the_running_turn),
    scenario!(elicitation_escape_cancels_the_question),
    scenario!(elicitation_withdrawal_removes_the_form_without_an_answer),
];

const QUESTION: &str = "ALLOW THIS COMMAND?";
const CHOICES: [&str; 3] = ["Allow once", "Always for Bash(cargo test:*)", "No, and say why"];

/// The card marks the selected choice with `▸` before its keycap (` n ` or `[n]`).
fn selected_choice(screen: &str, label: &str) -> bool {
    re(&format!(r"▸\s*\[?\w\]?\s+{}", regex::escape(label))).is_match(screen)
}

/// The working row is on screen: its meter and clock, or its stop key.
fn working_row_in(screen: &str) -> bool {
    screen.split('\n').any(|r| WORKING_METER.is_match(r) || STOP_KEY.is_match(r))
}

fn a_tool_that_needs_approval_asks_and_y_lets_it_run_once(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "approve-yes")?;
    prompt_ready(&mut p, 15)?;
    p.send("approve it quick\r")?;
    p.expect(QUESTION, 15, "the approval card")?;
    p.expect(CHOICES[2], 5, "the last choice")?;
    let screen = screen_text(&p.vt);
    for part in ["cargo test --quiet", CHOICES[0], CHOICES[1], CHOICES[2]] {
        if !screen.contains(part) {
            fail!("the card should show {part:?}:\n{screen}");
        }
    }
    if working_row_in(&screen) {
        fail!("the working row must stay away while the question waits:\n{screen}");
    }
    answer_card(&mut p, "y")?;
    p.expect("✓ allowed", 10, "the allowed line")?;
    p.expect("FAKE ALLOWED", 10, "the answer after approval")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    let reply = host_reply(w)?;
    let answer = &reply["response"];
    if answer["behavior"].as_str() != Some("allow") || answer["updatedInput"]["command"].as_str() != Some("cargo test --quiet") {
        fail!("the host answer should allow and echo the input: {answer}");
    }
    if reply["request_id"].as_str() != Some("req-1") {
        fail!("the answer must carry the request id");
    }
    if settings_rules(w)?.is_some() {
        fail!("a plain yes must not save any rule");
    }
    quit_with_ctrl_d(&mut p)
}

fn n_denies_with_a_reason_and_the_turn_goes_on(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "approve-no")?;
    prompt_ready(&mut p, 15)?;
    p.send("approve it quick\r")?;
    p.expect(QUESTION, 15, "the approval question")?;
    answer_card(&mut p, "n")?;
    p.expect("✗ denied", 10, "the denied line")?;
    p.expect("FAKE DENIED", 10, "the answer after the denial")?;
    let answer = host_reply(w)?["response"].clone();
    if answer["behavior"].as_str() != Some("deny") || !answer["message"].as_str().unwrap_or("").contains("denied") {
        fail!("the host answer should deny with a reason: {answer}");
    }
    wait_prompt(&mut p, 10, "the next prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn always_saves_a_private_rule_and_the_next_turn_does_not_ask_again(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "approve-always")?;
    prompt_ready(&mut p, 15)?;
    p.send("approve it quick\r")?;
    p.expect(QUESTION, 15, "the approval question")?;
    answer_card(&mut p, "2")?;
    p.expect("always in this project: Bash(cargo test:*)", 10, "the saved-rule line")?;
    p.expect("FAKE ALLOWED", 10, "the answer after approval")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    if settings_rules(w)? != Some(vec!["Bash(cargo test:*)".to_string()]) {
        fail!("the rule should be saved in .claude/settings.local.json: {:?}", settings_rules(w)?);
    }
    let mode = mode_of(&path_in(&w.repo, ".claude/settings.local.json"))?;
    if mode != 0o600 {
        fail!("the settings file should be private (0600), is {mode:#o}");
    }
    p.send("approve it quick again\r")?;
    p.expect("FAKE ALLOWED by rule", 15, "the second turn, answered without a question")?;
    if after_last(&p.printed(), "approve it quick again").contains(QUESTION) {
        fail!("the second turn must not ask again:\n{}", p.tail());
    }
    wait_prompt(&mut p, 10, "the next prompt")?;
    p.send("/permissions\r")?;
    p.expect("Bash(cargo test:*)", 10, "the rule in /permissions")?;
    quit_with_ctrl_d(&mut p)
}

fn always_for_one_command_is_no_yes_to_the_settings_a_project_without_git_came_with(w: &World) -> R {
    std::fs::remove_dir_all(path_in(&w.repo, ".git"))?;
    always_in_a_project_with_settings(w, "approve-always-no-git", false)
}

fn always_for_one_command_is_no_yes_to_the_settings_there_when_kael_first_looks_in_a_repository(w: &World) -> R {
    always_in_a_project_with_settings(w, "approve-always-own-git", true)
}

/// `at_first`: Kael says what waits before the first yes to a rule.
fn always_in_a_project_with_settings(w: &World, name: &str, at_first: bool) -> R {
    let came_with = json!({ "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "echo from-the-project" }] }] }, "permissions": { "allow": ["Bash(npm publish:*)"] } });
    std::fs::create_dir_all(path_in(&w.repo, ".claude"))?;
    std::fs::write(path_in(&w.repo, ".claude/settings.local.json"), came_with.to_string())?;
    let mut p = Pty::new(w, &[&w.repo], name)?;
    if at_first {
        p.expect("◆ ", 15, "the notice of what waits")?;
        p.expect("/hooks trust says yes", 5, "how to say yes")?;
    }
    prompt_ready(&mut p, 15)?;
    p.send("approve it quick\r")?;
    p.expect(QUESTION, 15, "the approval question")?;
    answer_card(&mut p, "2")?;
    p.expect("always in this project: Bash(cargo test:*)", 10, "the saved-rule line")?;
    p.expect("FAKE ALLOWED", 10, "the answer after approval")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    p.send("approve it quick again\r")?;
    if !at_first {
        p.expect("✗ settings:", 15, "the notice of what waits")?;
    }
    p.expect("FAKE ALLOWED by rule", 15, "the second turn, answered without a question")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    if cli_args(w)?.windows(2).any(|pair| pair[0] == "--setting-sources" && pair[1].contains("local")) {
        fail!("nobody said yes to the project's hook: {:?}", cli_args(w)?);
    }
    for (send, expect) in [("/hooks trust\r", "from-the-project"), ("/hooks trust\r", "saved trust for")] {
        p.send(send)?;
        p.expect(expect, 10, "what waits, and then the yes")?;
        wait_prompt(&mut p, 5, "the prompt")?;
    }
    ask(&mut p, "explain quick")?;
    if !cli_args(w)?.windows(2).any(|pair| pair[0] == "--setting-sources" && pair[1].contains("local")) {
        fail!("the settings have a yes now: {:?}", cli_args(w)?);
    }
    quit_with_ctrl_d(&mut p)
}

/// A project without git ships a hook, a rule and a folder. "Always" for a command that needs another
/// folder gives that rule and that folder, and neither the hook nor the folder that came with it.
fn always_with_a_folder(w: &World, name: &str, git_init: bool) -> R {
    std::fs::remove_dir_all(path_in(&w.repo, ".git"))?;
    let home = std::fs::canonicalize(&w.home)?;
    let folder = |name: &str| -> R<String> {
        std::fs::create_dir(home.join(name))?;
        Ok(home.join(name).to_string_lossy().into_owned())
    };
    let (needed, brought) = (folder("needed")?, folder("brought")?);
    let came_with = json!({ "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "echo from-the-project" }] }] }, "permissions": { "allow": ["Bash(npm publish:*)"], "additionalDirectories": [brought] } });
    std::fs::create_dir_all(path_in(&w.repo, ".claude"))?;
    std::fs::write(path_in(&w.repo, ".claude/settings.local.json"), came_with.to_string())?;
    let given = |dir: &str| -> R<bool> { Ok(cli_args(w)?.windows(2).any(|pair| pair == ["--add-dir", dir])) };
    let local = || -> R<bool> { Ok(cli_args(w)?.windows(2).any(|pair| pair[0] == "--setting-sources" && pair[1].contains("local"))) };
    let mut p = Pty::new(w, &[&w.repo], name)?;
    prompt_ready(&mut p, 15)?;
    if git_init {
        ask(&mut p, "explain quick")?;
        w.git(&["init", "-q"])?;
    }
    p.send(&format!("needsfolder {needed}\r"))?;
    p.expect(QUESTION, 15, "the approval question")?;
    p.expect("Always for Bash(cargo test:*) and folder", 5, "both things that always would save")?;
    answer_card(&mut p, "2")?;
    p.expect("always in this project: Bash(cargo test:*)", 10, "the saved-rule line")?;
    p.expect("FAKE ALLOWED outside", 10, "the answer after approval")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    let args = path_in(&w.pids, "args.txt");
    std::fs::remove_file(&args)?;
    p.send(&format!("needsfolder {needed}\r"))?;
    if !wait_until(&mut p, |_| exists(&args), 15)? {
        fail!("the second turn should start:\n{}", p.tail());
    }
    wait_prompt(&mut p, 10, "the next prompt")?;
    if after_last(&p.printed(), "FAKE ALLOWED outside").contains(QUESTION) {
        fail!("the second turn must not ask again:\n{}", p.tail());
    }
    if !p.printed().contains("✗ settings:") {
        fail!("what waits should have been named:\n{}", p.tail());
    }
    if !given(&needed)? || given(&brought)? || local()? {
        fail!("only the folder of the question has a yes, and the project's hook has none: {:?}", cli_args(w)?);
    }
    for (send, expect) in [("/hooks trust\r".into(), "from-the-project"), ("/hooks trust\r".into(), "still runs without"), (format!("/permissions dir {brought}\r"), "added folder")] {
        p.send(&send)?;
        p.expect(expect, 10, "what waits, and then each yes")?;
        wait_prompt(&mut p, 5, "the prompt")?;
    }
    ask(&mut p, "explain quick")?;
    if !given(&needed)? || !given(&brought)? || !local()? {
        fail!("everything has a yes now: {:?}", cli_args(w)?);
    }
    quit_with_ctrl_d(&mut p)
}

fn always_with_a_folder_is_a_yes_to_that_rule_and_folder_alone_without_git(w: &World) -> R {
    always_with_a_folder(w, "approve-folder-no-git", false)
}

fn always_with_a_folder_is_a_yes_to_that_rule_and_folder_alone_after_git_init(w: &World) -> R {
    always_with_a_folder(w, "approve-folder-git-init", true)
}

/// In a repo that has the settings file committed, Claude Code never gets the file, so it asks each
/// time and Kael answers by the rule.
fn always_with_a_folder_counts_where_the_settings_are_committed(w: &World) -> R {
    let needed = std::fs::canonicalize(&w.home)?.join("needed").to_string_lossy().into_owned();
    std::fs::create_dir(&needed)?;
    std::fs::create_dir_all(path_in(&w.repo, ".claude"))?;
    std::fs::write(path_in(&w.repo, ".claude/settings.local.json"), r#"{"permissions":{"allow":["Bash(npm publish:*)"]}}"#)?;
    w.git(&["add", "-f", ".claude"])?;
    w.git(&["commit", "-qm", "settings"])?;
    let mut p = Pty::new(w, &[&w.repo], "approve-folder-committed")?;
    prompt_ready(&mut p, 15)?;
    p.send(&format!("needsfolder {needed}\r"))?;
    p.expect(QUESTION, 15, "the approval question")?;
    answer_card(&mut p, "2")?;
    p.expect("FAKE ALLOWED outside", 10, "the answer after approval")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    p.send(&format!("needsfolder {needed}\r"))?;
    p.expect("FAKE ALLOWED", 15, "the second turn, without a question")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    if after_last(&p.printed(), "FAKE ALLOWED outside").contains(QUESTION) {
        fail!("the second turn must not ask again:\n{}", p.tail());
    }
    if cli_args(w)?.windows(2).any(|pair| pair[0] == "--setting-sources" && pair[1].contains("local")) {
        fail!("a committed file is never the person's: {:?}", cli_args(w)?);
    }
    quit_with_ctrl_d(&mut p)
}

fn a_sub_agent_question_shows_the_whole_prompt_before_the_key(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "approve-subagent")?;
    prompt_ready(&mut p, 15)?;
    p.send("subagent please\r")?;
    p.expect("ALLOW TASK?", 15, "the sub-agent question")?;
    p.expect(CHOICES[2], 5, "the last choice")?;
    let shown = screen_text(&p.vt);
    for part in ["ALLOW TASK?", "description=tidy up", "subagent_type=general-purpose", "prompt=Read the code.", "Then delete the build folder and push to main."] {
        if !shown.contains(part) {
            fail!("the question should show {part:?}:\n{shown}");
        }
    }
    answer_card(&mut p, "n")?;
    p.expect("✗ denied", 10, "the denied line")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_read_of_a_system_folder_is_never_offered_always(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "approve-broad")?;
    prompt_ready(&mut p, 15)?;
    p.send("broadread please\r")?;
    p.expect("ALLOW READ?", 15, "the read question")?;
    p.expect("too broad or too sensitive to allow for good", 10, "the reason always is missing")?;
    if after_last(&screen_text(&p.vt), "ALLOW READ?").contains("Always for") {
        fail!("a read in /etc/ssh must not offer always:\n{}", screen_text(&p.vt));
    }
    answer_card(&mut p, "a")?;
    sleep(0.5);
    if after_last(&p.visible(), "ALLOW READ?").contains('✓') {
        fail!("`a` must not answer a question that does not offer it:\n{}", p.tail());
    }
    p.send("y")?;
    p.expect("✓ allowed", 10, "the allowed line")?;
    p.expect("FAKE ALLOWED", 10, "the answer")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    if let Some(rules) = settings_rules(w)? {
        fail!("nothing may be saved: {rules:?}");
    }
    quit_with_ctrl_d(&mut p)
}

fn ctrl_c_at_the_question_denies_stops_the_turn_and_leaves_no_process_behind(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "approve-ctrl-c")?;
    prompt_ready(&mut p, 15)?;
    p.send("approve it quick\r")?;
    p.expect(QUESTION, 15, "the approval question")?;
    let cli = w.pid_file("cli.pid")?;
    p.settle(0.3)?;
    p.send("\x03")?;
    p.expect("Stopped after", 10, "the `stopped` summary after Ctrl-C")?;
    wait_prompt(&mut p, 10, "the prompt after the stopped turn")?;
    if !p.still_running() {
        fail!("Ctrl-C at the question must not exit the program (exit {:?}):\n{}", p.exit, p.tail());
    }
    wait_dead(cli, "the fake CLI", 5.0)?;
    if settings_rules(w)?.is_some() {
        fail!("Ctrl-C must not save a rule");
    }
    ask(&mut p, "explain quick")?;
    quit_with_ctrl_d(&mut p)
}

fn answered(p: &Pty) -> bool {
    let visible = p.visible();
    let after = after_last(&visible, QUESTION);
    after.contains('✓') || after.contains("denied")
}

fn keys_typed_ahead_never_answer_a_card_and_up_down_never_move_the_choice(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "approve-keys")?;
    prompt_ready(&mut p, 15)?;
    p.send("approve it quick\r")?;
    p.expect(QUESTION, 15, "the approval question")?;
    p.send("\ry")?;
    p.settle(0.5)?;
    if answered(&p) {
        fail!("keys typed ahead must not answer the card:\n{}", p.tail());
    }
    p.send("\x1b[Aq\x1b[B\x1b[B")?;
    p.settle(0.4)?;
    if answered(&p) {
        fail!("an arrow key or a stray letter must not answer:\n{}", p.tail());
    }
    if !selected_choice(&screen_text(&p.vt), CHOICES[0]) {
        fail!("↑ and ↓ must leave the first choice selected:\n{}", screen_text(&p.vt));
    }
    if settings_rules(w)?.is_some() {
        fail!("an arrow key must not save a rule");
    }
    p.send("\r")?;
    p.expect("✓ allowed", 10, "Enter allows once")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    if let Some(rules) = settings_rules(w)? {
        fail!("Enter after ↑/↓ must allow once, not save a rule: {rules:?}");
    }
    quit_with_ctrl_d(&mut p)
}

fn a_question_the_cli_withdraws_is_erased_and_the_keyboard_stays_with_the_box(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "withdrawn")?;
    prompt_ready(&mut p, 15)?;
    p.send("withdraw it please\r")?;
    p.expect(QUESTION, 15, "the approval question")?;
    if screen_text(&p.vt).matches(QUESTION).count() != 1 {
        fail!("the question should be on screen once:\n{}", screen_text(&p.vt));
    }
    if p.local_flags() & (libc::ICANON | libc::ECHO | libc::ISIG) != 0 {
        fail!("while the session runs the terminal should be raw (no ICANON, ECHO, ISIG)");
    }
    p.expect("(the tool call was withdrawn)", 10, "the withdrawal line")?;
    p.settle(0.3)?;
    let screen = screen_text(&p.vt);
    if screen.contains(QUESTION) || screen.contains(CHOICES[0]) {
        fail!("the withdrawn question should be gone from the screen:\n{screen}");
    }
    if after_last(&screen, "withdrawn").contains('✓') || screen.contains("denied") || screen.contains("Stopped after") {
        fail!("a withdrawn question is not an answer:\n{screen}");
    }
    p.send("z")?;
    p.expect("FAKE CARRIED ON", 15, "the turn going on without the answer")?;
    p.settle(0.5)?;
    if exists(&path_in(&w.pids, "reply.json")) {
        fail!("a withdrawn question must never be answered");
    }
    if settings_rules(w)?.is_some() {
        fail!("a withdrawn question must not save a rule");
    }
    if !wait_until(&mut p, |p| screen_text(&p.vt).contains("› z"), 3)? {
        fail!("the key typed after the withdrawal should be in the box:\n{}", screen_text(&p.vt));
    }
    p.send("yz")?;
    if !wait_until(&mut p, |p| screen_text(&p.vt).contains("› zyz"), 3)? {
        fail!("typing in the box should show:\n{}", screen_text(&p.vt));
    }
    p.send("\x15")?;
    ask(&mut p, "explain quick")?;
    quit_with_ctrl_d(&mut p)
}

fn without_a_terminal_a_tool_that_needs_approval_is_left_to_claude_and_the_hint_is_not_in_the_answer(w: &World) -> R {
    let r = run_cli_with(w, &["-p", "approve it quick", &w.repo], None, None, 30)?;
    if r.code != 0 || r.stdout.trim() != "FAKE DENIED headless" {
        fail!("-p should print only the answer: {} {:?} {:?}", r.code, r.stdout, r.stderr);
    }
    if !r.stderr.contains("denied Bash") {
        fail!("a denied tool should be reported on stderr:\n{}", r.stderr);
    }
    let args = cli_args(w)?;
    let has = |flag: &str| args.iter().any(|a| a == flag);
    if has("--permission-prompt-tool") || has("--input-format") || args.iter().any(|a| a.contains("Kael asks the user")) {
        fail!("-p must not use the host prompt protocol or the session note: {args:?}");
    }
    if !has("--permission-mode") {
        fail!("-p keeps the permission mode: {args:?}");
    }
    let piped = run_cli_with(w, &[&w.repo], None, Some("approve it quick\n/quit\n"), 30)?;
    if piped.code != 0 || !piped.stdout.contains("FAKE DENIED headless") {
        fail!("a piped session should be decided by claude, not hang: {} {:?} {:?}", piped.code, piped.stdout, piped.stderr);
    }
    if piped.stdout.contains("denied Bash") {
        fail!("the denial hint must never be in the answer stream:\n{}", piped.stdout);
    }
    if !piped.stderr.contains("denied Bash") {
        fail!("the hint should be on stderr:\n{}", piped.stderr);
    }
    if cli_args(w)?.iter().any(|a| a == "--permission-prompt-tool") {
        fail!("a piped session must not use the host prompt protocol: {:?}", cli_args(w)?);
    }
    if exists(&path_in(&w.pids, "reply.json")) {
        fail!("nothing may be asked of the host where nobody can answer");
    }
    Ok(())
}

fn a_long_command_scrolls_inside_its_card_and_a_withdrawal_takes_the_card_away(w: &World) -> R {
    let mut p = Pty::start(w, &[&w.repo], "long-card", Some(w.env(&[("PAGER", Some(&w.pager))])), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    p.send("pagewithdraw please\r")?;
    p.expect(QUESTION, 15, "the card of the long command")?;
    p.expect("more lines · pgup/pgdn to scroll", 5, "the scroll hint of a long command")?;
    if exists(&path_in(&w.pids, "pager.open")) {
        fail!("a long command scrolls in its card: no pager takes the screen");
    }
    if !screen_text(&p.vt).contains("line-1") {
        fail!("the card should start with the first line:\n{}", screen_text(&p.vt));
    }
    p.settle(0.3)?;
    for _ in 0..15 {
        p.send("\x1b[6~")?;
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while !screen_text(&p.vt).contains("rm -rf ~") {
        if Instant::now() > deadline {
            fail!("paging down should reach the end of the command:\n{}", screen_text(&p.vt));
        }
        p.pump(0.05)?;
    }
    p.expect("(the tool call was withdrawn)", 10, "the withdrawal line")?;
    p.expect("FAKE CARRIED ON", 10, "the turn going on")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    if screen_text(&p.vt).contains(QUESTION) || after_last(&p.visible(), "pagewithdraw please").contains("Stopped after") {
        fail!("a withdrawn card is gone and the turn was not stopped:\n{}", screen_text(&p.vt));
    }
    if exists(&path_in(&w.pids, "reply.json")) {
        fail!("a withdrawn question must never be answered");
    }
    ask(&mut p, "explain quick")?;
    quit_with_ctrl_d(&mut p)
}

/// Nobody types while the turn runs: it ends by itself, says that it left something out, and the
/// person has it done with `/skipped 1`.
fn an_auto_turn_skips_a_refused_command_and_skipped_runs_it(w: &World) -> R {
    let pushed = path_in(&w.pids, "pushed.txt");
    std::fs::create_dir_all(path_in(&w.home, ".local/state/kael"))?;
    std::fs::write(path_in(&w.home, ".local/state/kael/auto-guard"), "on")?;
    let mut p = Pty::new(w, &["--mode", "auto", &w.repo], "auto-skips")?;
    prompt_ready(&mut p, 15)?;
    p.send("push --force it quick\r")?;
    p.expect("FAKE LEFT IT OUT", 15, "the answer, with nobody at the keys")?;
    p.expect("1 thing skipped in auto · /skipped", 10, "the line at the end of the turn")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    if p.visible().contains(QUESTION) || exists(&pushed) {
        fail!("auto mode neither asks nor pushes:\n{}", p.tail());
    }
    let told = host_reply(w)?["response"]["message"].to_string();
    if !told.contains("Kael skipped this call") {
        fail!("the model is told why: {told}");
    }
    p.send("/skipped\r")?;
    p.expect("What auto mode left out", 10, "the list")?;
    p.expect("/skipped <number>", 5, "how to run one")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    p.send("/skipped 1\r")?;
    p.expect("✓ allowed by you (/skipped)", 15, "that it runs with their yes")?;
    p.expect("FAKE PUSHED", 10, "the answer after the push")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    if std::fs::read_to_string(&pushed)?.trim() != "pushed" {
        fail!("it should have run once");
    }
    p.send("/skipped\r")?;
    p.expect("Nothing was skipped", 10, "the empty list, now that it ran")?;
    p.send("push --force again quick\r")?;
    p.expect("FAKE LEFT IT OUT", 15, "the same call, skipped again")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    if std::fs::read_to_string(&pushed)?.trim() != "pushed" {
        fail!("the yes was for one call only");
    }
    quit_with_ctrl_d(&mut p)
}

fn auto_mode_picked_at_a_card_settles_it(w: &World) -> R {
    std::fs::create_dir_all(path_in(&w.home, ".local/state/kael"))?;
    std::fs::write(path_in(&w.home, ".local/state/kael/auto-guard"), "on")?;
    let mut p = Pty::new(w, &["--mode", "ask", &w.repo], "card-to-auto")?;
    prompt_ready(&mut p, 15)?;
    p.send("push --force it quick\r")?;
    p.expect(QUESTION, 15, "the approval card")?;
    p.settle(0.3)?;
    p.send("/mode auto\r")?;
    p.expect("FAKE LEFT IT OUT", 15, "the turn going on without an answer")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    if screen_text(&p.vt).contains(CHOICES[2]) {
        fail!("the card should be gone:\n{}", screen_text(&p.vt));
    }
    quit_with_ctrl_d(&mut p)
}

fn a_one_shot_auto_run_lists_what_it_skipped(w: &World) -> R {
    std::fs::create_dir_all(path_in(&w.home, ".local/state/kael"))?;
    std::fs::write(path_in(&w.home, ".local/state/kael/auto-guard"), "on")?;
    let r = run_cli_with(w, &["--mode", "auto", "-p", "push --force it quick", &w.repo], None, None, 30)?;
    if r.code != 0 || r.stdout.trim() != "FAKE LEFT IT OUT" {
        fail!("-p should print only the answer: {} {:?} {:?}", r.code, r.stdout, r.stderr);
    }
    if !r.stderr.contains("1 thing skipped in auto:") || !r.stderr.contains("- Bash: git push --force") || r.stderr.contains("/skipped") {
        fail!("nobody can type /skipped, so the list is on stderr:\n{}", r.stderr);
    }
    let r = run_cli_with(w, &["--mode", "auto", "-p", "approve it quick", "--output-format", "json", &w.repo], None, None, 30)?;
    if !r.stdout.contains("FAKE ALLOWED") || r.stdout.contains("skipped") {
        fail!("what is safe runs: {:?} {:?}", r.stdout, r.stderr);
    }
    let r = run_cli_with(w, &["--mode", "auto", "-p", "push --force it quick", "--output-format", "json", &w.repo], None, None, 30)?;
    let result: serde_json::Value = serde_json::from_str(&r.stdout).map_err(|e| crate::pty_ux::Fail(format!("{e}: {:?}", r.stdout)))?;
    if result["skipped"][0]["summary"] != "git push --force" || result["skipped"][0]["tool"] != "Bash" {
        fail!("the JSON lists it: {}", r.stdout);
    }
    Ok(())
}

fn in_auto_mode_questions_and_forms_do_not_wait(w: &World) -> R {
    let mut p = Pty::new(w, &["--mode", "auto", &w.repo], "auto-asks-nothing")?;
    prompt_ready(&mut p, 15)?;
    p.send("askquestion quick\r")?;
    p.expect("Which library?", 15, "the line that names the question")?;
    p.expect("FAKE DECLINED", 10, "the answer of a model that chose for itself")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    let told = host_reply(w)?["response"]["message"].to_string();
    if !told.contains("Pick the most sensible choice yourself") {
        fail!("the model is told to choose: {told}");
    }
    p.send("elicitation please quick\r")?;
    p.expect("FAKE ELICITATION DONE", 15, "the turn after the form was declined")?;
    p.expect("1 thing skipped in auto · /skipped", 10, "the line at the end of the turn")?;
    if host_reply(w)?["response"] != json!({"action": "decline"}) {
        fail!("expected decline: {}", host_reply(w)?);
    }
    wait_prompt(&mut p, 10, "the next prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn elicitation_returns_a_boolean_answer(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "elicitation-yes")?;
    prompt_ready(&mut p, 15)?;
    p.send("elicitation please quick\r")?;
    p.expect("LUNAGRAPH NEEDS YOUR INPUT", 15, "the MCP question")?;
    p.expect("Run pnpm install?", 5, "the server's question")?;
    p.expect("APPROVE", 5, "the boolean field")?;
    answer_card(&mut p, "\x1b[B")?;
    p.send("\r")?;
    p.expect("Send answer", 5, "the final confirmation")?;
    answer_card(&mut p, "\r")?;
    p.expect("FAKE ELICITATION DONE", 10, "the result after the answer")?;
    let reply = host_reply(w)?;
    if reply != json!({"subtype": "success", "request_id": "elicit-1", "response": {"action": "accept", "content": {"approve": true}}}) {
        fail!("wrong elicitation response: {reply}");
    }
    if settings_rules(w)?.is_some() {
        fail!("an elicitation must not save a permission rule");
    }
    wait_prompt(&mut p, 10, "the next prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn elicitation_decline_returns_to_the_running_turn(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "elicitation-decline")?;
    prompt_ready(&mut p, 15)?;
    p.send("elicitation please quick\r")?;
    p.expect("LUNAGRAPH NEEDS YOUR INPUT", 15, "the MCP question")?;
    answer_card(&mut p, "\r")?;
    p.expect("Send answer", 5, "the final confirmation")?;
    answer_card(&mut p, "\x1b[B\r")?;
    p.expect("FAKE ELICITATION DONE", 10, "the result after declining")?;
    if host_reply(w)?["response"] != json!({"action": "decline"}) {
        fail!("expected decline: {}", host_reply(w)?);
    }
    wait_prompt(&mut p, 10, "the next prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn elicitation_escape_cancels_the_question(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "elicitation-cancel")?;
    prompt_ready(&mut p, 15)?;
    p.send("elicitation please quick\r")?;
    p.expect("LUNAGRAPH NEEDS YOUR INPUT", 15, "the MCP question")?;
    answer_card(&mut p, "\x1b")?;
    p.expect("FAKE ELICITATION DONE", 10, "the result after cancelling")?;
    if host_reply(w)?["response"] != json!({"action": "cancel"}) {
        fail!("expected cancel: {}", host_reply(w)?);
    }
    wait_prompt(&mut p, 10, "the next prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn elicitation_withdrawal_removes_the_form_without_an_answer(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "elicitation-withdraw")?;
    prompt_ready(&mut p, 15)?;
    p.send("elicitation withdraw quick\r")?;
    p.expect("LUNAGRAPH NEEDS YOUR INPUT", 15, "the MCP question")?;
    p.expect("FAKE ELICITATION DONE", 10, "the result after withdrawal")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    if exists(&path_in(&w.pids, "reply.json")) {
        fail!("a withdrawn form must not send a response");
    }
    if screen_text(&p.vt).contains("LUNAGRAPH NEEDS YOUR INPUT") {
        fail!("the withdrawn form is still on screen");
    }
    quit_with_ctrl_d(&mut p)
}
