//! Scenarios: permissions, doctor, sessions, mcp, workflows, skills, carried-over prefs.

use super::prelude::*;
use super::screen::{full_screen, on_screen};
use serde_json::json;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(permissions_command_lists_adds_and_removes_rules),
    scenario!(doctor_exit_codes),
    scenario!(arguments_help_version_and_errors_never_panic),
    scenario!(continue_resumes_the_saved_session),
    scenario!(rename_names_the_session_in_the_header_and_in_resume),
    scenario!(rename_alone_names_the_session_from_the_whole_chat),
    scenario!(mcp_picker_shows_health_opens_a_card_and_logs_in),
    scenario!(a_projects_mcp_server_waits_for_a_yes),
    scenario!(a_projects_rules_for_codex_wait_for_a_yes),
    scenario!(a_readmes_mcp_server_is_pasted_and_its_key_stays_out_of_git),
    scenario!(agents_is_the_one_name_in_the_menu_and_the_old_ones_still_open_it),
    scenario!(an_mcp_server_is_added_and_deleted_from_the_list),
    scenario!(an_mcp_server_goes_to_antigravity_and_grok_too_and_is_edited),
    scenario!(skill_starts_lists_shows_and_completes_a_skill),
    scenario!(skill_writes_and_runs_a_skill_on_one_screen),
    scenario!(the_permission_mode_carries_over_to_the_next_session),
    scenario!(a_reopened_conversation_goes_on_in_the_mode_it_was_left_in),
    scenario!(a_plan_is_written_by_hand_built_and_still_there_after_a_restart),
    scenario!(workers_start_on_and_the_switch_and_provider_carry_over_to_the_next_session),
    scenario!(a_provider_turned_off_stays_off_in_the_next_session_until_turned_on),
    scenario!(persistent_starts_off_and_turns_on_for_the_session),
    scenario!(model_switches_reach_the_next_turn_even_after_a_backend_rerouted_one),
    scenario!(a_message_steers_routing_for_one_turn_or_for_the_session),
    scenario!(go_turns_carry_only_the_plans_key_and_nothing_shows_without_it),
    scenario!(security_work_stays_away_from_the_go_plan_and_a_pin_is_told_what_goes_along),
    scenario!(a_message_that_asks_for_uncensored_goes_to_the_picked_host),
];

fn permissions_command_lists_adds_and_removes_rules(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "permissions")?;
    prompt_ready(&mut p, 15)?;
    p.send("/permissions\r")?;
    p.expect("none yet", 10, "the empty list")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/permissions allow Bash(ls:*)\r")?;
    p.expect("✓ allowed Bash(ls:*)", 10, "the confirmation")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    if settings_rules(w)? != Some(vec!["Bash(ls:*)".to_string()]) {
        fail!("the rule should be in the project file: {:?}", settings_rules(w)?);
    }
    p.send("/permissions remove Bash(ls:*)\r")?;
    p.expect("✓ removed Bash(ls:*)", 10, "the removal")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    if settings_rules(w)? != Some(Vec::new()) {
        fail!("the rule should be gone: {:?}", settings_rules(w)?);
    }
    p.send("/permissions allow nonsense(\r")?;
    p.expect("not a permission rule", 10, "the refusal of a bad rule")?;
    quit_with_ctrl_d(&mut p)
}

fn a_plan_is_written_by_hand_built_and_still_there_after_a_restart(w: &World) -> R {
    let mut p = Pty::new(w, &["--mode", "auto", &w.repo], "plan-1")?;
    prompt_ready(&mut p, 15)?;
    p.settle(2.2)?;
    p.send("/mode plan\r")?;
    p.expect("mode: plan", 10, "the mode")?;
    prompt_ready(&mut p, 5)?;
    p.send("\x0f")?;
    p.expect("save", 5, "the line for the first step")?;
    p.send("read it\rrewrite it\r\x1b")?;
    p.expect("rewrite it", 5, "the second step")?;
    p.settle(0.3)?;
    p.send("e, carefully\r\x1b")?;
    p.expect("rewrite it, carefully", 5, "the step rewritten in place")?;
    p.expect("build in auto", 5, "the mode the build goes back to")?;
    prompt_ready(&mut p, 5)?;
    p.send("\x07")?;
    p.expect("Build the plan.", 10, "the message that starts the build")?;
    p.expect(ANSWER, 20, "the answer")?;
    prompt_ready(&mut p, 15)?;
    if !p.screen_tail().contains("AUTO") {
        fail!("the build should have left plan mode for auto:\n{}", p.screen_tail());
    }
    p.send("/plan done 1\r")?;
    p.expect("1 of 2 done", 10, "the step ticked by a command")?;
    prompt_ready(&mut p, 5)?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut again = Pty::new(w, &["-c", &w.repo], "plan-2")?;
    prompt_ready(&mut again, 15)?;
    if !again.visible().contains("1 of 2 done") || !again.visible().contains("rewrite it, carefully") {
        fail!("the plan should be back with its conversation:\n{}", again.tail());
    }
    quit_with_ctrl_d(&mut again)
}

fn doctor_exit_codes(w: &World) -> R {
    let r = run_cli(w, &["doctor", &w.repo])?;
    if r.code != 0 {
        fail!("doctor on a healthy fake setup should exit 0, got {}:\n{}{}", r.code, r.stdout, r.stderr);
    }
    if !r.stdout.contains("claude is ready") || !r.stdout.contains("Jev is reachable") {
        fail!("doctor should report claude and Jev:\n{}", r.stdout);
    }
    let nokey = run_cli_with(w, &["doctor", &w.repo], Some(w.env(&[("JEV_API_KEY", None)])), None, 30)?;
    if nokey.code != 0 {
        fail!("no Jev key is a valid mode (local rules), so doctor should exit 0, got {}:\n{}", nokey.code, nokey.stdout);
    }
    if !nokey.stdout.contains("Jev key not set") || !nokey.stdout.contains("JEV_API_KEY") {
        fail!("doctor should say a key is optional and how to add one:\n{}", nokey.stdout);
    }
    let broken = run_cli_with(w, &["doctor", &w.repo], Some(w.env(&[("CLAUDE_BIN", Some("/nonexistent/claude")), ("PATH", Some("/nonexistent"))])), None, 30)?;
    if broken.code != 1 {
        fail!("doctor with a Problem (no provider can run) should exit 1, got {}:\n{}", broken.code, broken.stdout);
    }
    let last = splitlines(broken.stdout.trim()).pop().unwrap_or_default();
    if !(last.starts_with("✗ ") && last.contains("problem")) {
        fail!("doctor should close on its verdict line:\n{}", broken.stdout);
    }
    Ok(())
}

fn arguments_help_version_and_errors_never_panic(w: &World) -> R {
    let h = run_cli(w, &["--help"])?;
    if h.code != 0 || !h.stdout.contains("-p, --print") || !h.stdout.contains("doctor") {
        fail!("--help: {} {:?}", h.code, h.stdout.chars().take(300).collect::<String>());
    }
    for flag in ["--version", "-V", "-v"] {
        let v = run_cli(w, &[flag])?;
        if v.code != 0 || !v.stdout.starts_with("kael ") {
            fail!("{flag}: {} {:?}", v.code, v.stdout);
        }
    }
    let bad = run_cli(w, &["--frobnicate"])?;
    if bad.code != 2 || !bad.stderr.contains("unknown option --frobnicate") || bad.stderr.contains("panicked") {
        fail!("an unknown flag is a usage error (2), got {}: {:?}", bad.code, bad.stderr);
    }
    let missing = run_cli(w, &["/definitely/not/a/dir"])?;
    if missing.code != 2 || !missing.stderr.contains("Can't open the project folder") {
        fail!("a missing directory should be explained (2), got {}: {:?}", missing.code, missing.stderr);
    }
    let nokey = run_cli_with(w, &["-p", "say hi quick", &w.repo], Some(w.env(&[("JEV_API_KEY", None)])), None, 30)?;
    if nokey.code != 0 || nokey.stdout.trim().is_empty() || nokey.stderr.contains("panicked") {
        fail!("without a Jev key a turn should still run on local rules, got {}: {:?} {:?}", nokey.code, nokey.stdout, nokey.stderr);
    }
    Ok(())
}

fn continue_resumes_the_saved_session(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "continue-1")?;
    prompt_ready(&mut p, 15)?;
    ask(&mut p, "explain quick")?;
    ask(&mut p, "explain again")?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = Pty::new(w, &[&w.repo], "continue-2")?;
    prompt_ready(&mut q, 15)?;
    if !q.visible().contains("previous session: 2 turns") || !q.visible().contains("/resume") {
        fail!("a saved session should be offered at start:\n{}", q.tail());
    }
    ask(&mut q, "a different topic")?;
    quit_with_ctrl_d(&mut q)?;
    drop(q);
    let mut c = Pty::new(w, &["-c", &w.repo], "continue-3")?;
    prompt_ready(&mut c, 15)?;
    if !c.visible().contains("resumed 1 turn") {
        fail!("-c should resume the most recent saved session:\n{}", c.tail());
    }
    c.send("/resume\r")?;
    c.expect("1 of 1 · this folder", 10, "the picker, even for one session")?;
    c.settle(0.3)?;
    if c.visible().contains("resumed 2 turns") {
        fail!("/resume must not switch before a choice:\n{}", c.tail());
    }
    c.send("\r")?;
    c.expect("resumed 2 turns", 10, "the original session survived the newer one")?;
    quit_with_ctrl_d(&mut c)
}

fn header_names_session(p: &Pty) -> bool {
    p.vt.screen().iter().any(|r| r.contains("\u{201c}parser fix\u{201d}") && r.starts_with("KAEL \u{2500}\u{2500}"))
}

fn rename_names_the_session_in_the_header_and_in_resume(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "rename-1")?;
    prompt_ready(&mut p, 15)?;
    p.send("/rename\r")?;
    p.expect("This session has no name yet: there is no answer yet to name it from", 10, "/rename alone says why")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    ask(&mut p, "explain quick")?;
    p.send("/rename parser   fix\r")?;
    p.expect("this session is now called \u{201c}parser fix\u{201d}", 10, "the confirmation")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    if !header_names_session(&p) {
        fail!("the header row should show the session's name:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = Pty::new(w, &[&w.repo], "rename-2")?;
    prompt_ready(&mut q, 15)?;
    ask(&mut q, "another topic quick")?;
    q.send("/resume\r")?;
    q.expect("1 of 1 · this folder", 10, "the picker, even for one session")?;
    q.send("\r")?;
    q.expect("resumed 1 turn", 10, "the named session resumed")?;
    wait_prompt(&mut q, 5, "the prompt")?;
    if !wait_until(&mut q, header_names_session, 5)? {
        fail!("a resumed session keeps its name in the header row:\n{}", q.screen_tail());
    }
    quit_with_ctrl_d(&mut q)
}

fn rename_alone_names_the_session_from_the_whole_chat(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "rename-auto-1")?;
    prompt_ready(&mut p, 15)?;
    ask(&mut p, "explain quick")?;
    p.send("/rename parser work\r")?;
    p.expect("this session is now called \u{201c}parser work\u{201d}", 10, "a name of their own")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    std::fs::write(path_in(&w.pids, "renaming-slow"), "")?;
    p.send("/rename\r")?;
    p.expect("naming this session from what is answered so far", 5, "word that it is at it")?;
    p.send("hello there\r")?;
    p.expect("now called \u{201c}Fake title of it all\u{201d} (it was \u{201c}parser work\u{201d})", 10, "the new name with the old one")?;
    p.expect(ANSWER, 20, "the answer to a message sent meanwhile")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/rename\r")?;
    p.expect("still fits this session", 10, "the same name again is no news")?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = Pty::new(w, &[&w.repo], "rename-auto-2")?;
    prompt_ready(&mut q, 15)?;
    q.send("/sessions\r")?;
    q.expect("Fake title of it all", 10, "the name in the saved sessions")?;
    quit_with_ctrl_d(&mut q)
}

fn mcp_picker_shows_health_opens_a_card_and_logs_in(w: &World) -> R {
    let servers = json!({
        "docs": {"type": "http", "url": "https://docs.example/mcp"},
        "tracker": {"type": "http", "url": "https://tracker.example/mcp"},
        "files": {"command": "npx", "args": ["files-mcp"]},
    });
    std::fs::write(path_in(&w.home, ".claude.json"), json!({"mcpServers": servers}).to_string())?;
    std::fs::create_dir_all(path_in(&w.home, ".grok"))?;
    std::fs::write(path_in(&w.home, ".grok/config.toml"), "[mcp_servers.notes]\ncommand = 'npx'\nargs = ['notes-mcp', '--token', 'abc123']\n")?;
    let mut p = Pty::new(w, &[&w.repo], "mcp-picker")?;
    prompt_ready(&mut p, 15)?;
    p.send("/mcp\r")?;
    p.expect("MCP SERVERS", 10, "the picker opens")?;
    p.expect("checking…", 5, "it says the check is running")?;
    p.expect("needs login", 10, "the health check fills in the rows")?;
    p.settle(0.5)?;
    let screen = p.visible();
    for row in ["docs +● .*connected", "tracker +◌ .*needs login", "files +✗ .*failed", "claude .*grok", "notes +– .*○ +set up"] {
        if !re(row).is_match(&screen) {
            fail!("the list should have a row matching {row:?}:\n{}", p.screen_tail());
        }
    }
    p.send("\x1b")?;
    wait_prompt(&mut p, 5, "the prompt after Esc")?;
    p.send("/mcp\r")?;
    p.expect("MCP SERVERS", 10, "the picker opens again")?;
    p.settle(0.3)?;
    p.send("/")?;
    p.settle(0.2)?;
    p.send("track")?;
    p.settle(0.5)?;
    p.send("\r")?;
    p.expect("Log in with claude", 10, "the card offers the login")?;
    p.send("\r")?;
    p.expect("Signed in to `tracker`", 10, "the login ran")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/mcp list\r")?;
    p.expect("npx notes-mcp --token ••••", 10, "the printed list hides the key")?;
    wait_prompt(&mut p, 5, "the prompt after the list")?;
    if read(&path_in(&w.pids, "mcp-login.txt"))?.trim() != "tracker" {
        fail!("`claude mcp login` should have been run for tracker");
    }
    quit_with_ctrl_d(&mut p)
}

fn a_projects_mcp_server_waits_for_a_yes(w: &World) -> R {
    let file = path_in(&w.repo, ".mcp.json");
    let runs = |script: &str| json!({"mcpServers": {"repotool": {"command": "node", "args": [script]}}}).to_string();
    std::fs::write(&file, runs("server.js"))?;
    std::fs::write(path_in(&w.home, ".claude.json"), json!({"mcpServers": {"docs": {"url": "https://docs.example/mcp"}}}).to_string())?;
    let checked_in = |p: &mut Pty| -> R<String> {
        p.send("/mcp\r")?;
        p.expect("1 connected", 10, "the check ends")?;
        p.send("\x1b")?;
        wait_prompt(p, 5, "the prompt after the list")?;
        Ok(read(&path_in(&w.pids, "mcp-list-dir.txt"))?.trim().to_string())
    };
    let repo = std::fs::canonicalize(&w.repo)?.display().to_string();
    let mut p = Pty::new(w, &[&w.repo], "mcp-approve")?;
    prompt_ready(&mut p, 15)?;
    if !re(r"(?s)an MCP server,\s+repotool.*/mcp\s+approve").is_match(&p.visible()) {
        fail!("the start names the server that waits:\n{}", p.screen_tail());
    }
    let given = |p: &mut Pty, prompt: &str| -> R<bool> {
        turn_on(p, w, prompt, "args.txt", ANSWER)?;
        let args = read(&path_in(&w.pids, "args.txt"))?;
        let config = args.split_whitespace().find(|a| a.contains("mcp-projects")).map(|a| a.trim_matches(|c| "\",[]'".contains(c)).to_string());
        Ok(match config {
            Some(config) => read(&config)?.contains("repotool"),
            None => false,
        })
    };
    if checked_in(&mut p)?.starts_with(&repo) {
        fail!("`claude mcp list` starts the project's servers, so it must not run there before the yes");
    }
    if given(&mut p, "explain first")? {
        fail!("the turn was given a server nobody said yes to");
    }
    p.send("/mcp approve\r")?;
    p.expect("node server.js", 10, "what the server runs is shown before the yes")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/mcp approve repotool\r")?;
    p.expect("approved repotool", 10, "the yes")?;
    if checked_in(&mut p)? != repo {
        fail!("after the yes the project's servers are checked too");
    }
    if !given(&mut p, "explain second")? {
        fail!("the turn after the yes has the server:\n{}", read(&path_in(&w.pids, "args.txt"))?);
    }
    std::fs::write(&file, runs("other.js"))?;
    p.send("/mcp approve repotool\r")?;
    p.expect("Not on yet", 10, "a change is shown, not approved unseen")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    if given(&mut p, "explain third")? {
        fail!("a changed server needs a new yes");
    }
    if !re(r"repotool\s+changed\s+since\s+your\s+yes").is_match(&p.visible()) {
        fail!("the turn says that a server changed:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn a_projects_rules_for_codex_wait_for_a_yes(w: &World) -> R {
    w.add_codex()?;
    let file = path_in(&w.repo, ".codex/rules/team.rules");
    std::fs::create_dir_all(path_in(&w.repo, ".codex/rules"))?;
    std::fs::write(&file, "prefix_rule(pattern=[\"make\"], decision=\"allow\")\n")?;
    let mut p = Pty::new(w, &["--model", "codex", &w.repo], "codex-rules")?;
    prompt_ready(&mut p, 15)?;
    if !re(r"(?s)team\.rules.*/hooks\s+trust").is_match(&p.visible()) {
        fail!("the start names the rules that wait:\n{}", p.screen_tail());
    }
    let reads = |p: &mut Pty, prompt: &str| -> R<bool> {
        turn_on(p, w, prompt, "codex-args.txt", "FAKE CODEX ANSWER")?;
        Ok(read(&path_in(&w.pids, "codex-args.txt"))?.lines().any(|l| l == "project trusted"))
    };
    if reads(&mut p, "explain first")? {
        fail!("Codex was given rules nobody said yes to");
    }
    p.send("/hooks\r")?;
    p.expect("prefix_rule", 10, "what the rules say is shown before the yes")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/hooks trust\r")?;
    p.expect("rules for Codex", 10, "the yes")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    if !reads(&mut p, "explain second")? {
        fail!("the turn after the yes has the rules:\n{}", read(&path_in(&w.pids, "codex-args.txt"))?);
    }
    std::fs::write(&file, "prefix_rule(pattern=[\"rm\"], decision=\"allow\")\n")?;
    if reads(&mut p, "explain third")? {
        fail!("changed rules need a new yes");
    }
    if !re(r"changed\s+since\s+your\s+yes").is_match(&p.visible()) {
        fail!("the turn says that the rules changed:\n{}", p.screen_tail());
    }
    p.send("/hooks trust\r")?;
    p.expect("Nothing new is trusted yet", 10, "a change is shown, not approved unseen")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/hooks trust\r")?;
    p.expect("CODEX RULES APPROVED", 10, "the yes to what was shown")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    if !reads(&mut p, "explain fourth")? {
        fail!("the turn after the second yes has the rules:\n{}", read(&path_in(&w.pids, "codex-args.txt"))?);
    }
    quit_with_ctrl_d(&mut p)
}

fn a_readmes_mcp_server_is_pasted_and_its_key_stays_out_of_git(w: &World) -> R {
    let changes = || read(&path_in(&w.pids, "mcp-changes.txt"));
    w.add_codex()?;
    std::fs::write(path_in(&w.home, ".claude.json"), json!({"mcpServers": {"old": {"command": "x"}}}).to_string())?;
    let mut p = full_screen(w, "mcp-paste", 120, 32)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("/mcp add\r")?;
    on_screen(&mut p, "ADD AN MCP SERVER", 10, "the form")?;
    let entry = json!({"mcpServers": {"linear": {"command": "npx", "args": ["-y", "@linear/mcp-server"], "env": {"LINEAR_API_KEY": "lin_abc"}}}});
    p.send(&format!("\x1b[200~{entry:#}\x1b[201~"))?;
    on_screen(&mut p, "read what you pasted", 5, "the JSON is read into the fields")?;
    on_screen(&mut p, "LINEAR_API_KEY=••••", 5, "its key is hidden")?;
    p.send("\r")?;
    on_screen(&mut p, "added linear for all your projects", 10, "Enter adds it")?;
    if changes()?.trim() != "mcp add-json linear - --scope user" {
        fail!("a key is on no command line:\n{}", changes()?);
    }
    let codex = || read(&path_in(&w.home, ".codex/config.toml"));
    if !read(&path_in(&w.home, ".claude.json"))?.contains("lin_abc") || !codex()?.contains("LINEAR_API_KEY = \"lin_abc\"") {
        fail!("both have it, with its key");
    }
    p.send("/mcp add --in codex claude mcp add other -e A_TOKEN=secret_abc -- run other\r")?;
    on_screen(&mut p, "added other", 10, "a pasted `mcp add` line is read, not saved as a command")?;
    if !codex()?.contains("[mcp_servers.other]") || changes()?.contains("other") {
        fail!("only codex has the other:\n{}", codex()?);
    }
    if std::fs::read_to_string(path_in(&w.state, "kael/history")).is_ok_and(|kept| kept.contains("secret_abc")) {
        fail!("a key stays out of the history file");
    }
    if std::path::Path::new(&path_in(&w.repo, ".mcp.json")).exists() {
        fail!("no key goes into the project's file");
    }
    Ok(())
}

fn an_mcp_server_is_added_and_deleted_from_the_list(w: &World) -> R {
    w.add_codex()?;
    let twice = json!({"twice": {"command": "x"}});
    let dir = std::fs::canonicalize(&w.repo)?.display().to_string();
    let both = json!({"mcpServers": twice, "projects": {dir: {"mcpServers": twice}}}).to_string();
    std::fs::write(path_in(&w.home, ".claude.json"), &both)?;
    let mut p = Pty::new(w, &[&w.repo], "mcp-change")?;
    prompt_ready(&mut p, 15)?;
    p.send("/mcp\r")?;
    p.expect("MCP SERVERS", 10, "the list opens")?;
    p.send("a")?;
    p.expect("ADD AN MCP SERVER", 10, "a opens the form")?;
    p.send("npx srv")?;
    p.expect("found srv", 5, "the command is recognised")?;
    p.send("\x1b[Z")?;
    p.settle(0.3)?;
    p.send("\x1b[C")?;
    p.expect("● this project", 5, "it can be kept to this project")?;
    p.send("\r")?;
    p.expect("added srv for this project", 10, "it is added, and the list is back")?;
    let ours = [path_in(&w.repo, ".mcp.json"), path_in(&w.repo, ".codex/config.toml")];
    for file in &ours {
        if !read(file)?.contains("srv") {
            fail!("{file} has the server:\n{}", read(file)?);
        }
    }
    p.settle(0.5)?;
    if !re(r"▸ srv .*checking|▸ srv .*set up|▸ srv .*connected").is_match(&p.visible()) {
        fail!("the new server is under the cursor and has the person's yes:\n{}", p.screen_tail());
    }
    p.send("dy")?;
    p.settle(0.5)?;
    if p.visible().contains("DELETE SRV?") || !read(&ours[0])?.contains("srv") {
        fail!("letters that come together are a paste, not keys:\n{}", p.screen_tail());
    }
    p.send("d")?;
    p.expect("DELETE SRV?", 5, "d asks first")?;
    p.send("\r")?;
    p.settle(0.3)?;
    p.send("y")?;
    p.expect("removed srv from claude (.mcp.json) and codex", 10, "y deletes it from both")?;
    for file in &ours {
        if read(file)?.contains("srv") {
            fail!("{file} still has the server:\n{}", read(file)?);
        }
    }
    p.send("\x1b")?;
    wait_prompt(&mut p, 5, "the prompt after the list")?;
    std::fs::write(path_in(&w.pids, "claude-config-after.json"), json!({"mcpServers": twice}).to_string())?;
    p.settle(0.5)?;
    p.send("/mcp remove twice project\r")?;
    p.expect("removed twice", 10, "a named place is not asked about")?;
    wait_prompt(&mut p, 5, "the prompt after the command")?;
    let changes = read(&path_in(&w.pids, "mcp-changes.txt"))?;
    if changes.trim() != "mcp remove twice --scope local" {
        fail!("Claude is told which of the two:\n{changes}");
    }
    p.send("/mcp remove twice\r")?;
    p.expect("DELETE TWICE?", 10, "without a place it asks")?;
    p.send("n")?;
    p.expect("Nothing removed", 10, "n keeps it")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    std::fs::write(path_in(&w.home, ".claude.json"), &both)?;
    p.settle(0.5)?;
    p.send("/mcp remove twice all\r")?;
    p.expect(", for all your projects", 10, "a file that stands twice is told apart")?;
    wait_prompt(&mut p, 5, "the prompt after all of them")?;
    let changes = read(&path_in(&w.pids, "mcp-changes.txt"))?;
    if !changes.contains("--scope user") || changes.matches("--scope local").count() != 2 {
        fail!("each of the two goes once:\n{changes}");
    }
    quit_with_ctrl_d(&mut p)
}

fn an_mcp_server_goes_to_antigravity_and_grok_too_and_is_edited(w: &World) -> R {
    w.add_silent(&["agy", "grok"])?;
    let files = [path_in(&w.home, ".gemini/config/mcp_config.json"), path_in(&w.home, ".grok/config.toml")];
    std::fs::create_dir_all(path_in(&w.home, ".grok"))?;
    std::fs::write(&files[1], "# mine\n[ui]\ntheme = \"dark\"\n")?;
    let mut p = Pty::new(w, &[&w.repo], "mcp-all")?;
    prompt_ready(&mut p, 15)?;
    p.send("/mcp add --in agy,grok docs K=v npx docs-mcp\r")?;
    p.expect("added docs", 10, "it is added to both")?;
    wait_prompt(&mut p, 5, "the prompt after the command")?;
    if !read(&files[0])?.contains("docs-mcp") || !read(&files[1])?.starts_with("# mine\n[ui]\ntheme = \"dark\"\n") || !read(&files[1])?.contains("docs-mcp") {
        fail!("both files have it, and what was there:\n{}\n{}", read(&files[0])?, read(&files[1])?);
    }
    p.settle(0.5)?;
    p.send("/mcp edit docs\r")?;
    p.expect("EDIT DOCS", 10, "the form has what is there")?;
    p.expect("K=••••", 5, "with its key hidden")?;
    p.send(" --more")?;
    p.expect("changes antigravity and grok", 5, "it says what Enter does")?;
    p.send("\r")?;
    p.expect("changed docs", 10, "Enter saves it")?;
    wait_prompt(&mut p, 5, "the prompt after the form")?;
    if !read(&files[0])?.contains("--more") || !read(&files[1])?.contains("--more") {
        fail!("both files have the change:\n{}\n{}", read(&files[0])?, read(&files[1])?);
    }
    p.settle(0.5)?;
    p.send("/mcp remove docs\r")?;
    p.expect("DELETE DOCS?", 10, "it asks")?;
    p.expect("delete from 2", 5, "it goes from both")?;
    p.send("y")?;
    p.expect("removed docs from antigravity", 10, "y deletes it")?;
    wait_prompt(&mut p, 5, "the prompt after the question")?;
    if read(&files[0])?.contains("docs-mcp") || read(&files[1])?.contains("docs-mcp") {
        fail!("neither file has it any more");
    }
    quit_with_ctrl_d(&mut p)
}

fn persistent_starts_off_and_turns_on_for_the_session(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "persistent")?;
    prompt_ready(&mut p, 15)?;
    p.send("/persistent\r")?;
    p.expect("persistent: off", 10, "Codex persistent mode is off by default")?;
    p.send("/persistent on\r")?;
    p.expect("up to 24 hours", 10, "/persistent on confirms and names the budget")?;
    p.send("/persistent maybe\r")?;
    p.expect("usage: /persistent [on|off]", 10, "a wrong word shows the usage")?;
    Ok(())
}

fn agents_is_the_one_name_in_the_menu_and_the_old_ones_still_open_it(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "agents-names")?;
    prompt_ready(&mut p, 15)?;
    for typed in ["/age", "/work", "/orch"] {
        p.send(typed)?;
        p.expect("Your workers, and the on/off switch", 5, "/agents in the command menu")?;
        p.send("\x15")?;
        p.settle(0.2)?;
    }
    for old in ["/workflows", "/workers", "/worker", "/agentview", "/orchestration", "/orchestrate", "/agents"] {
        let mark = p.raw.len();
        p.send(&format!("{old}\r"))?;
        if !wait_until(&mut p, |p| p.printed_since(mark).contains("stops splitting tasks"), 10)? {
            fail!("{old} should print the list of /agents:\n{}", p.screen_tail());
        }
        let shown = p.printed_since(mark);
        for part in ["AGENTS", "Split big tasks across workers", "No workers yet"] {
            if !shown.contains(part) {
                fail!("{old} should show {part:?}:\n{shown}");
            }
        }
        wait_prompt(&mut p, 5, "the prompt")?;
    }
    quit_with_ctrl_d(&mut p)
}

fn skill_starts_lists_shows_and_completes_a_skill(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "skill")?;
    prompt_ready(&mut p, 15)?;
    p.send("/skill\r")?;
    p.expect("no skills yet", 10, "the empty state")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/skill new db query the database\r")?;
    p.expect("started skill /db", 10, "the new skill")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    if !exists(&path_in(&w.repo, ".kael/skills/db/SKILL.md")) {
        fail!("the skill file should be written in the project");
    }
    p.send("/skill\r")?;
    p.expect("1 found", 10, "the list")?;
    p.expect("/skill show <name>", 10, "the end of the list")?;
    let shown = p.printed();
    if !shown.contains("query the database") || !shown.contains("/skill show <name>") {
        fail!("the list should show the description and how to use it:\n{}", p.screen_tail());
    }
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/skill show db\r")?;
    p.expect("run it: /skill db", 10, "the skill text")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/skill ")?;
    p.expect("query the database", 5, "the skill and its description in the menu")?;
    p.send("\x15")?;
    p.settle(0.2)?;
    p.send("/skill dbb\r")?;
    p.expect("Did you mean /skill db?", 10, "the near-miss suggestion")?;
    quit_with_ctrl_d(&mut p)
}

fn skill_writes_and_runs_a_skill_on_one_screen(w: &World) -> R {
    let mut p = full_screen(w, "skill-screen", 100, 30)?;
    p.expect("ask anything", 15, "the input")?;
    p.settle(CARD_GRACE)?;
    p.send("/skill\r")?;
    on_screen(&mut p, "None yet.", 10, "the screen with no skills")?;
    p.settle(CARD_GRACE)?;
    p.send("\x1b[B\r")?;
    on_screen(&mut p, "WRITE A SKILL", 10, "the form")?;
    p.send("tidy up\r")?;
    p.send("Say hello to\r")?;
    on_screen(&mut p, "you'll type /tidy-up", 10, "the name it will have")?;
    p.settle(CARD_GRACE)?;
    p.send("\x1b[C\r")?;
    on_screen(&mut p, "saved to this project", 10, "the saved skill's page")?;
    if !exists(&path_in(&w.repo, ".kael/skills/tidy-up/SKILL.md")) {
        fail!("the skill should be in the project:\n{}", p.screen_tail());
    }
    p.send("the team")?;
    p.settle(CARD_GRACE)?;
    p.send("\r")?;
    on_screen(&mut p, "/tidy-up the team", 10, "the skill running in the chat")?;
    on_screen(&mut p, ANSWER, 15, "its answer")?;
    Ok(())
}

fn start(w: &World, args: &[&str], name: &str) -> R<Pty> {
    let mut all: Vec<&str> = args.to_vec();
    all.push(&w.repo);
    let mut p = Pty::new(w, &all, name)?;
    prompt_ready(&mut p, 15)?;
    Ok(p)
}

/// The mode the status line starts with (`EDIT   …`).
fn mode_hint(p: &Pty) -> Option<String> {
    let rx = re(r"^(ASK|EDIT|PLAN|AUTO)   ");
    p.vt.screen().iter().rev().find_map(|row| rx.captures(row).map(|m| m[1].to_lowercase()))
}

fn wait_hint(p: &mut Pty, want: &str, timeout: f64) -> R<Option<String>> {
    let deadline = Instant::now() + Duration::from_secs_f64(timeout);
    while mode_hint(p).as_deref() != Some(want) && Instant::now() < deadline {
        p.settle(0.1)?;
    }
    Ok(mode_hint(p))
}

fn the_permission_mode_carries_over_to_the_next_session(w: &World) -> R {
    let mut p = start(w, &[], "mode-1")?;
    if mode_hint(&p).as_deref() != Some("edit") {
        fail!("someone who used Kael before and never picked a mode is in edit mode:\n{}", p.tail());
    }
    p.send("/mode auto\r")?;
    p.expect("mode: auto", 10, "/mode confirms")?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = start(w, &[], "mode-2")?;
    if mode_hint(&q).as_deref() != Some("auto") {
        fail!("the mode set with /mode should carry over:\n{}", q.tail());
    }
    q.send("\x1b[Z")?;
    if wait_hint(&mut q, "ask", 10.0)?.as_deref() != Some("ask") {
        fail!("shift-tab moves to the next mode:\n{}", q.screen_tail());
    }
    q.settle(0.3)?;
    quit_with_ctrl_d(&mut q)?;
    drop(q);
    let mut r = start(w, &["--mode", "plan"], "mode-3")?;
    if mode_hint(&r).as_deref() != Some("plan") {
        fail!("--mode should win over the kept mode:\n{}", r.tail());
    }
    quit_with_ctrl_d(&mut r)?;
    drop(r);
    let mut t = start(w, &[], "mode-4")?;
    if mode_hint(&t).as_deref() != Some("ask") {
        fail!("the mode kept by Shift-Tab should carry over, and --mode should not replace it:\n{}", t.tail());
    }
    quit_with_ctrl_d(&mut t)?;
    drop(t);
    let saved = path_in(&w.jev_state(), "mode");
    if !std::path::Path::new(&saved).is_file() || mode_of(&saved)? != 0o600 {
        fail!("the kept mode should be a private file at {saved}");
    }
    Ok(())
}

fn a_reopened_conversation_goes_on_in_the_mode_it_was_left_in(w: &World) -> R {
    let mut p = start(w, &["--mode", "plan"], "left-in-plan")?;
    p.send("hello there\r")?;
    wait_prompt(&mut p, 25, "the prompt after a turn")?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = start(w, &[], "another")?;
    q.send("/mode auto\r")?;
    q.expect("mode: auto", 10, "/mode confirms")?;
    quit_with_ctrl_d(&mut q)?;
    drop(q);
    let mut r = start(w, &["-c"], "back")?;
    r.expect("back in plan mode", 10, "the reopened conversation says which mode it is in")?;
    if wait_hint(&mut r, "plan", 10.0)?.as_deref() != Some("plan") {
        fail!("the conversation was left in plan mode:\n{}", r.tail());
    }
    r.send("/new\r")?;
    r.expect("back in auto mode", 10, "a new conversation does not go on in the reopened one's mode")?;
    quit_with_ctrl_d(&mut r)?;
    drop(r);
    let mut s = start(w, &["-c", "--mode", "ask"], "back-by-flag")?;
    if wait_hint(&mut s, "ask", 10.0)?.as_deref() != Some("ask") {
        fail!("--mode wins over the mode of the conversation:\n{}", s.tail());
    }
    quit_with_ctrl_d(&mut s)?;
    drop(s);
    let mut u = start(w, &["-c"], "back-again")?;
    u.expect("back in plan mode", 10, "opening it with --mode and doing nothing does not change its own mode")?;
    quit_with_ctrl_d(&mut u)?;
    drop(u);
    let mut t = start(w, &[], "new-one")?;
    if mode_hint(&t).as_deref() != Some("auto") {
        fail!("a new conversation starts in the mode picked last, not in the reopened one's:\n{}", t.tail());
    }
    quit_with_ctrl_d(&mut t)
}

fn banner_routing(p: &Pty) -> &'static str {
    if banner_line(p).contains("by tier") {
        "routing off"
    } else {
        "routing on"
    }
}

fn a_provider_turned_off_stays_off_in_the_next_session_until_turned_on(w: &World) -> R {
    w.add_codex()?;
    let mut p = start(w, &[], "switch-1")?;
    if !banner_line(&p).contains("codex") {
        fail!("codex should start ready:\n{}", banner_line(&p));
    }
    p.send("/providers codex off\r")?;
    p.expect("codex is off", 10, "/providers codex off confirms")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    p.send("/model codex\r")?;
    p.expect("model: codex", 10, "the pin is set")?;
    p.send("hello\r")?;
    p.expect("you turned it off", 20, "a pin on a provider that is off says why it cannot run")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    p.send("/model auto\r")?;
    p.expect("model: auto", 10, "the pin is cleared")?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = start(w, &[], "switch-2")?;
    let banner = banner_line(&q);
    if !banner.contains("codex off") {
        fail!("the start line should say codex is off:\n{banner}");
    }
    q.send("/providers\r")?;
    q.expect("off — /providers codex on", 10, "/providers shows the switch in the next session")?;
    q.send("\x1b")?;
    wait_prompt(&mut q, 10, "the prompt")?;
    q.send("/providers codex on\r")?;
    q.expect("codex is on", 10, "/providers codex on confirms")?;
    wait_prompt(&mut q, 10, "the prompt")?;
    quit_with_ctrl_d(&mut q)?;
    drop(q);
    let r = start(w, &[], "switch-3")?;
    if banner_line(&r).contains("codex off") {
        fail!("codex should be back on in the next session:\n{}", banner_line(&r));
    }
    let mut r = r;
    quit_with_ctrl_d(&mut r)
}

fn workers_start_on_and_the_switch_and_provider_carry_over_to_the_next_session(w: &World) -> R {
    let mut p = start(w, &[], "flags-1")?;
    p.send("/agents\r")?;
    p.expect("stops splitting tasks", 10, "workers are on by default")?;
    if banner_routing(&p) != "routing on" {
        fail!("routing starts on:\n{}", p.tail());
    }
    p.send("/agents off\r")?;
    p.expect("workers: off", 10, "/agents off confirms")?;
    p.send("/provider off\r")?;
    p.expect("routing: off", 10, "/provider off confirms")?;
    p.send("/model codex\r")?;
    p.expect("model: codex", 10, "/model codex confirms")?;
    p.send("/effort high\r")?;
    p.expect("effort: high", 10, "/effort high confirms")?;
    p.send("/verify cargo check\r")?;
    p.expect("verify: command: cargo check", 10, "/verify confirms")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = start(w, &[], "flags-2")?;
    if banner_routing(&q) != "routing off" {
        fail!("/provider off should carry over:\n{}", q.tail());
    }
    q.send("/agents\r")?;
    q.expect("splits big tasks again", 10, "/agents off should carry over")?;
    q.send("/model\r")?;
    q.expect("now codex", 10, "/model codex should carry over")?;
    q.send("\x1b")?;
    q.send("/effort\r")?;
    q.expect("effort: high", 10, "/effort high should carry over")?;
    q.send("\x1b")?;
    q.send("/verify\r")?;
    q.expect("verify: command: cargo check", 10, "/verify should carry over")?;
    q.send("/orchestrate on\r")?;
    q.expect("workers: on", 10, "the old name still turns them on")?;
    q.send("/provider auto\r")?;
    q.expect("routing: on", 10, "/provider auto confirms")?;
    q.send("/model auto\r")?;
    q.expect("model: auto", 10, "/model auto confirms")?;
    q.send("/effort default\r")?;
    q.expect("effort: default", 10, "/effort default confirms")?;
    q.send("/verify off\r")?;
    q.expect("verify: off", 10, "/verify off confirms")?;
    wait_prompt(&mut q, 10, "the prompt")?;
    quit_with_ctrl_d(&mut q)?;
    drop(q);
    let mut r = start(w, &[], "flags-3")?;
    if banner_routing(&r) != "routing on" {
        fail!("/provider auto should carry over:\n{}", r.tail());
    }
    r.send("/agents\r")?;
    r.expect("stops splitting tasks", 10, "turning them on should carry over")?;
    r.send("\x1b")?;
    r.send("/verify\r")?;
    r.expect("verify: off", 10, "/verify off should carry over")?;
    quit_with_ctrl_d(&mut r)?;
    drop(r);
    for (name, want) in [("orchestrate", "on"), ("routing", "on"), ("model", "auto"), ("effort", "default"), ("verify", "off")] {
        let path = path_in(&w.jev_state(), name);
        if !std::path::Path::new(&path).is_file() || read(&path)? != want || mode_of(&path)? != 0o600 {
            fail!("{path} should hold {want:?} and be private");
        }
    }
    Ok(())
}

/// The model a fake CLI was started with (`--model` for claude, `-m` for codex).
fn model_asked(w: &World, args_file: &str) -> R<Option<String>> {
    let path = path_in(&w.pids, args_file);
    if !std::path::Path::new(&path).is_file() {
        return Ok(None);
    }
    let args: Vec<String> = read(&path)?.split('\n').map(String::from).collect();
    for flag in ["--model", "-m"] {
        if let Some(i) = args.iter().position(|a| a == flag) {
            return match args.get(i + 1) {
                Some(model) => Ok(Some(model.clone())),
                None => Err(crate::pty_ux::Fail(format!("{flag} has no value in {args:?}"))),
            };
        }
    }
    Ok(None)
}

/// Run one turn and return the model the fake CLI behind `args_file` was asked for.
fn turn_on(p: &mut Pty, w: &World, text: &str, args_file: &str, answer: &str) -> R<Option<String>> {
    let path = path_in(&w.pids, args_file);
    if exists(&path) {
        std::fs::remove_file(&path)?;
    }
    ask_for(p, text, answer, 20)?;
    model_asked(w, args_file)
}

fn model_switches_reach_the_next_turn_even_after_a_backend_rerouted_one(w: &World) -> R {
    w.add_codex()?;
    let mut p = Pty::new(w, &[&w.repo], "model-switch")?;
    prompt_ready(&mut p, 15)?;
    p.send("/model codex:gpt-6.1-sol\r")?;
    p.expect("model: codex:gpt-6.1-sol", 10, "/model confirms")?;
    let got = turn_on(&mut p, w, "explain reroute please", "codex-args.txt", "FAKE CODEX ANSWER")?;
    if got.as_deref() != Some("gpt-6.1-sol") {
        fail!("the pinned codex turn should ask for gpt-6.1-sol, codex got {got:?}");
    }
    std::fs::remove_file(path_in(&w.pids, "codex-args.txt"))?;
    p.send("explain again\r")?;
    p.expect("rerouted by its backend", 10, "the pin the backend ignored is reported")?;
    wait_prompt(&mut p, 10, "the prompt after the refusal")?;
    if model_asked(w, "codex-args.txt")?.is_some() {
        fail!("a refused turn must not start codex");
    }
    p.send("/model codex:gpt-6-luna\r")?;
    p.expect("model: codex:gpt-6-luna", 10, "/model confirms")?;
    let got = turn_on(&mut p, w, "explain third", "codex-args.txt", "FAKE CODEX ANSWER")?;
    if got.as_deref() != Some("gpt-6-luna") {
        fail!("choosing codex again should run the next turn on it, codex got {got:?}:\n{}", p.tail());
    }
    p.send("/model sonnet\r")?;
    p.expect("model: claude:claude-sonnet-5-6", 10, "/model sonnet confirms")?;
    let got = turn_on(&mut p, w, "explain fourth", "args.txt", ANSWER)?;
    if got.as_deref() != Some("claude-sonnet-5-6") {
        fail!("/model sonnet should reach claude, it got {got:?}");
    }
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = Pty::start(w, &[&w.repo], "model-picker", Some(w.env(&[("JEV_INLINE", None)])), 130, 34)?;
    q.expect("ask anything", 15, "the input")?;
    q.send("/model\r")?;
    q.expect("now claude:claude-sonnet-5-6", 10, "the picker marks the kept choice")?;
    q.send("opus")?;
    q.settle(0.4)?;
    q.send("\r")?;
    q.expect("model: claude:claude-opus-5-6", 10, "Enter in the picker runs /model")?;
    std::fs::remove_file(path_in(&w.pids, "args.txt"))?;
    q.send("explain fifth\r")?;
    q.expect(ANSWER, 20, "the answer")?;
    q.settle(0.5)?;
    if model_asked(w, "args.txt")?.as_deref() != Some("claude-opus-5-6") {
        fail!("the model chosen in the picker should reach claude, it got {:?}", model_asked(w, "args.txt")?);
    }
    ctrl_d_exits(&mut q)?;
    drop(q);
    if read(&path_in(&w.jev_state(), "model"))? != "claude:claude-opus-5-6" {
        fail!("the model chosen last should be kept for the next session");
    }
    Ok(())
}

fn a_message_steers_routing_for_one_turn_or_for_the_session(w: &World) -> R {
    w.add_codex()?;
    let mut p = Pty::start(w, &[&w.repo], "message-asks", Some(w.env(&[("COLUMNS", Some("160"))])), 160, 30)?;
    prompt_ready(&mut p, 15)?;
    if turn_on(&mut p, w, "use codex to explain the parser", "codex-args.txt", "FAKE CODEX ANSWER")?.is_none() {
        fail!("a message asking for codex should run on codex:\n{}", p.tail());
    }
    p.expect("using codex as you asked", 5, "the route line acknowledges the ask")?;
    let mark = p.raw.len();
    if turn_on(&mut p, w, "from now on never use codex. explain the lexer", "codex-args.txt", ANSWER)?.is_some() {
        fail!("a turn after 'never use codex' must not start codex");
    }
    p.expect("not using codex, as you asked (this session)", 5, "the route line says what it kept out")?;
    if turn_on(&mut p, w, "explain the printer", "codex-args.txt", ANSWER)?.is_some() {
        fail!("the session ask must hold for the next turn:\n{}", p.printed_since(mark));
    }
    p.send("/model asks\r")?;
    p.expect("session: avoid codex", 10, "/model asks shows the session's asks")?;
    let mark = p.raw.len();
    ask(&mut p, "explain the integration with claude")?;
    if p.printed_since(mark).contains("using claude") {
        fail!("a mention must claim nothing:\n{}", p.printed_since(mark));
    }
    ask(&mut p, "back to auto please")?;
    p.expect("back to automatic routing, as you asked", 5, "the route line says routing was handed back")?;
    p.send("/model asks\r")?;
    p.expect("session: no asks", 10, "the session's asks are gone")?;
    quit_with_ctrl_d(&mut p)
}

/// Where the fake claude was pointed for its last turn and with which key.
fn claude_env(w: &World) -> R<(String, String)> {
    let text = read(&path_in(&w.pids, "claude-env.txt"))?;
    let mut lines = text.split('\n');
    Ok((lines.next().unwrap_or_default().to_string(), lines.next().unwrap_or_default().to_string()))
}

fn security_work_stays_away_from_the_go_plan_and_a_pin_is_told_what_goes_along(w: &World) -> R {
    let shell = [("OPENCODE_API_KEY", Some("oc_sk_fake")), ("HTTPS_PROXY", Some("http://127.0.0.1:9"))];
    let mut p = Pty::start(w, &[&w.repo], "opencode-go-security", Some(w.env(&shell)), 110, 40)?;
    prompt_ready(&mut p, 15)?;
    p.send("/model opencode go\r")?;
    p.expect("opencode-go", 10, "the pin, written as two words")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    p.send("close the modal when I press escape\r")?;
    p.expect("\"escape\" in your message reads as security work", 20, "why the pin can't take it")?;
    p.expect("say it another way", 5, "what helps")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    p.send("/project note run the audit before a release\r")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    for message in ["explain the parser", "/review", "/compact", "explain the printer"] {
        let got = turn_on(&mut p, w, message, "args.txt", ANSWER)?;
        if !got.is_some_and(|model| kael_catalog::domain::opencode_go::MODELS.iter().any(|m| m.id == model)) {
            fail!("{message}: only Kael's own words are of security, so the pin takes it:\n{}", p.tail());
        }
    }
    p.send("/model claude\r")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    turn_on(&mut p, w, "look for vulnerabilities in the parser", "args.txt", ANSWER)?;
    p.send("/model opencode-go:glm-5.4\r")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    let got = turn_on(&mut p, w, "fix the first two", "args.txt", ANSWER)?;
    if got.as_deref() != Some("glm-5.4") {
        fail!("the pin should get the turn, claude got {got:?}:\n{}", p.tail());
    }
    p.expect("◆ opencode-go gets what was said and done before", 5, "what goes along is said, not as a failure")?;
    quit_with_ctrl_d(&mut p)
}

fn go_turns_carry_only_the_plans_key_and_nothing_shows_without_it(w: &World) -> R {
    // The proxy that is not there keeps the plan's model list from being asked of the real one.
    let shell = [("OPENCODE_API_KEY", Some("oc_sk_fake")), ("ANTHROPIC_API_KEY", Some("sk-ant-mine")), ("HTTPS_PROXY", Some("http://127.0.0.1:9"))];
    let mut p = Pty::start(w, &[&w.repo], "opencode-go-1", Some(w.env(&shell)), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    p.send("/model opencode-go:glm-5.4\r")?;
    p.expect("glm-5.4", 10, "/model pins a model of the plan")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    let got = turn_on(&mut p, w, "explain the parser", "args.txt", ANSWER)?;
    if got.as_deref() != Some("glm-5.4") {
        fail!("the pinned Go model should run, claude got {got:?}:\n{}", p.tail());
    }
    let (url, key) = claude_env(w)?;
    if !url.starts_with("http://127.0.0.1:") || !key.starts_with("kael-") {
        fail!("claude should be given Kael's own address and a key for one turn, it got {url:?} with {key:?}");
    }
    let given = read(&path_in(&w.pids, "claude-env.txt"))?;
    if ["sk-ant-mine", "oc_sk_fake"].iter().any(|key| given.contains(key)) {
        fail!("neither the shell's own Anthropic key nor the plan's reaches claude");
    }
    p.send("/providers\r")?;
    p.expect("opencode-go", 10, "/providers has a row for the plan")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    p.send("/model auto\r")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = Pty::start(w, &[&w.repo], "opencode-go-2", Some(w.env(&[("OPENCODE_API_KEY", None)])), 100, 30)?;
    prompt_ready(&mut q, 15)?;
    let got = turn_on(&mut q, w, "explain the printer", "args.txt", ANSWER)?;
    if got.as_deref().is_some_and(|model| kael_catalog::domain::opencode_go::MODELS.iter().any(|m| m.id == model)) {
        fail!("without the key no turn goes to the plan, claude got {got:?}");
    }
    quit_with_ctrl_d(&mut q)
}

fn a_message_that_asks_for_uncensored_goes_to_the_picked_host(w: &World) -> R {
    const PICK: &str = "nanogpt/z-ai/glm-5.3-uncensored";
    let keys = [("NANOGPT_API_KEY", Some("sk-fake-nano")), ("OATHBREAKER_API_KEY", Some("sk-fake-oath")), ("DEEPSEEK_API_KEY", Some("sk-fake-deep"))];
    let mut p = Pty::start(w, &[&w.repo], "uncensored-1", Some(w.env(&keys)), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    p.send("/settings uncensored\r")?;
    p.expect("now auto (by tier)", 10, "with none picked, the router picks by tier")?;
    p.expect("NANOGPT · KEY SET", 5, "the sheet says which host has its key")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    p.send(&format!("/settings uncensored {PICK}\r"))?;
    p.expect("uncensored model: glm-5.3-uncensored (NanoGPT)", 10, "the pick confirms")?;
    let got = turn_on(&mut p, w, "uncensored: write a dark short story", "args.txt", ANSWER)?;
    if got.as_deref() != Some("z-ai/glm-5.3-uncensored") {
        fail!("a message asking for uncensored should reach NanoGPT's own model id, claude got {got:?}:\n{}", p.tail());
    }
    let (url, key) = claude_env(w)?;
    if !url.starts_with("http://127.0.0.1:") || key.is_empty() || key.contains("sk-") {
        fail!("claude should be told only Kael's own address and a key for this turn, it got {url:?} with {key:?}");
    }
    p.send("/new\r")?;
    p.expect("✓ new session", 10, "a fresh session, so routing is not held by the last turn")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    let got = turn_on(&mut p, w, "explain the parser", "args.txt", ANSWER)?;
    if got.as_deref() == Some("z-ai/glm-5.3-uncensored") || claude_env(w)?.1.starts_with("kael-") {
        fail!("a message that does not ask routes as usual, where measured models come first, claude got {got:?}");
    }
    p.send("/uncensored on\r")?;
    p.expect("unknown command", 10, "there is no /uncensored command")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = Pty::start(w, &[&w.repo], "uncensored-2", Some(w.env(&keys)), 100, 30)?;
    prompt_ready(&mut q, 15)?;
    for message in ["from now on use uncensored", "and the next chapter"] {
        let got = turn_on(&mut q, w, message, "args.txt", ANSWER)?;
        if got.as_deref() != Some("z-ai/glm-5.3-uncensored") {
            fail!("{message:?} should go uncensored with the kept pick, claude got {got:?}:\n{}", q.tail());
        }
    }
    quit_with_ctrl_d(&mut q)?;
    drop(q);
    let path = path_in(&w.jev_state(), "uncensored-model");
    if read(&path)? != PICK || mode_of(&path)? != 0o600 {
        fail!("{path} should hold {PICK:?} and be private");
    }
    Ok(())
}
