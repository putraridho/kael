//! The command line: arguments, environment, trust and the session note.

use super::*;
use crate::infrastructure::claude::claude_cli::command::{setting_sources, NO_BACKGROUND_ENV};

#[test]
fn plan_mode_is_read_only_even_when_nobody_can_be_asked() {
    let headless = backend();
    let mut r = req(None);
    r.mode = kael_approval::domain::mode::Mode::Plan;
    let args: Vec<String> = headless.command(&r).as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert!(args.windows(2).any(|w| w == ["--permission-mode", "plan"]), "{args:?}");
}

/// Claude Code answers for itself in plan mode when a rule of the person's allows the call or its
/// classifier finds it harmless, so every kind of run has Kael asked about each call.
#[test]
fn in_plan_mode_every_call_that_could_change_something_is_asked_to_kael() {
    use kael_approval::domain::mode::Mode;
    for b in [backend(), backend().steering_only(), backend().in_session()] {
        let plan = TurnRequest { mode: Mode::Plan, ..req(None) };
        let a = args(&b.command(&plan));
        assert!(b.asks_host(Mode::Plan) && a.windows(2).any(|w| w == ["--permission-prompt-tool", "stdio"]), "{a:?}");
        assert!(a.windows(2).any(|w| w == ["--input-format", "stream-json"]) && b.stdin_payload(&plan).unwrap().starts_with('{'), "{a:?}");
        let settings: Value = serde_json::from_str(&a[a.iter().position(|x| x == "--settings").unwrap() + 1]).unwrap();
        assert_eq!(settings["useAutoModeDuringPlan"], false);
        let asked: Vec<&str> = settings["permissions"]["ask"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(["Bash", "Edit", "Write", "NotebookEdit", "mcp__*"].iter().all(|t| asked.contains(t)), "{asked:?}");
        let a = args(&b.command(&req(None)));
        assert!(!a.iter().any(|x| x == "--settings"), "the other modes keep the person's settings as they are: {a:?}");
    }
    assert!(!backend().asks_host(Mode::Edit) && backend().in_session().asks_host(Mode::Edit));
}

/// Accept-edits mode and the person's allow rules answer many calls inside Claude Code, where Kael
/// could not skip one.
#[test]
fn in_auto_mode_every_command_edit_and_read_is_asked_to_kael() {
    use kael_approval::domain::mode::Mode;
    use crate::infrastructure::claude::claude_cli::command::mode_settings;
    for b in [backend(), backend().steering_only(), backend().in_session()] {
        let a = args(&b.command(&TurnRequest { mode: Mode::Auto, ..req(None) }));
        assert!(b.asks_host(Mode::Auto) && a.windows(2).any(|w| w == ["--permission-prompt-tool", "stdio"]), "{a:?}");
        assert!(a.windows(2).any(|w| w == ["--permission-mode", "acceptEdits"]), "{a:?}");
        let settings = settings_in(&b, Mode::Auto).unwrap();
        assert_eq!(settings["sandbox"]["autoAllowBashIfSandboxed"], false);
        assert_eq!(settings["permissions"], json!({"ask": ["Bash", "PowerShell", "Monitor", "Edit", "Write", "NotebookEdit", "Read", "Grep"]}));
    }
    assert_eq!(mode_settings(Mode::Auto, false), None, "with no host to ask, each of these calls would be denied");
    assert_eq!([mode_settings(Mode::Ask, true), mode_settings(Mode::Edit, true)], [None, None]);
}

#[test]
fn partial_messages_are_requested_only_when_streaming() {
    let mut b = backend();
    let plain = args(&b.command(&req(None)));
    assert!(!plain.iter().any(|a| a == "--include-partial-messages"), "{plain:?}");
    b.set_streaming(true);
    let streamed = args(&b.command(&req(None)));
    assert!(streamed.iter().any(|a| a == "--include-partial-messages"), "{streamed:?}");
}

/// The `--settings` value of a run in `mode`, if it has one.
fn settings_in(b: &ClaudeBackend, mode: kael_approval::domain::mode::Mode) -> Option<Value> {
    let a = args(&b.command(&TurnRequest { mode, ..req(None) }));
    assert!(a.iter().filter(|x| *x == "--settings").count() <= 1, "Claude Code keeps only the last one: {a:?}");
    a.iter().position(|x| x == "--settings").map(|at| serde_json::from_str(&a[at + 1]).unwrap())
}

#[test]
fn claude_is_asked_for_its_thinking_only_while_the_person_reads_it() {
    use kael_approval::domain::mode::Mode;
    let mut b = backend();
    b.set_show_thinking(true);
    assert_eq!(settings_in(&b, Mode::Edit), Some(json!({"showThinkingSummaries": true})));
    let plan = settings_in(&b, Mode::Plan).unwrap();
    assert_eq!((&plan["showThinkingSummaries"], &plan["useAutoModeDuringPlan"]), (&json!(true), &json!(false)), "both in the one value: {plan}");
    b.set_show_thinking(false);
    assert_eq!(settings_in(&b, Mode::Edit), None);
    assert!(settings_in(&b, Mode::Plan).unwrap().get("showThinkingSummaries").is_none());
    let mut other = ClaudeBackend { provider: ProviderId::DeepSeek, ..backend() };
    other.set_show_thinking(true);
    assert!(settings_in(&other, Mode::Edit).unwrap().get("showThinkingSummaries").is_none(), "another API may refuse the field");
}

#[test]
fn command_matches_the_old_inline_invocation() {
    assert_eq!(
        args(&backend().command(&req(None))),
        ["-p", "--model", "sonnet-x", "--output-format", "stream-json", "--verbose", "--setting-sources", "user,local", "--permission-mode", "acceptEdits"]
    );
    let b = ClaudeBackend { allowed_tools: Some("Bash(cargo *)".into()), ..backend() };
    assert_eq!(
        args(&b.command(&req(Some("abc")))),
        ["-p", "--model", "sonnet-x", "--output-format", "stream-json", "--verbose", "--resume", "abc",
         "--setting-sources", "user,local", "--permission-mode", "acceptEdits", "--allowedTools", "Bash(cargo *)"]
    );
}

#[test]
fn a_copy_is_made_of_the_conversation_it_resumes_and_only_then() {
    let mut b = backend();
    assert!(b.copy_session(None));
    let a = args(&b.command(&req(Some("abc"))));
    let at = a.iter().position(|x| x == "--resume").unwrap();
    assert_eq!(a[at..at + 3], ["--resume", "abc", "--fork-session"]);
    assert!(!args(&b.command(&req(None))).iter().any(|x| x == "--fork-session"));
    assert!(!args(&backend().command(&req(Some("abc")))).iter().any(|x| x == "--fork-session"));
}

#[test]
fn every_run_follows_the_requested_mode() {
    use kael_approval::domain::mode::Mode;
    let session = backend().in_session();
    for (mode, flag) in [(Mode::Ask, "default"), (Mode::Edit, "acceptEdits"), (Mode::Plan, "plan"), (Mode::Auto, "acceptEdits")] {
        for b in [&session, &backend()] {
            let a = args(&b.command(&TurnRequest { mode, ..req(None) }));
            let at = a.iter().position(|x| x == "--permission-mode").unwrap();
            assert_eq!(a[at + 1], flag, "{mode}");
        }
    }
}

#[test]
fn setting_sources_respect_project_and_local_trust() {
    assert_eq!(setting_sources(false, false), "user");
    assert_eq!(setting_sources(true, false), "user,local");
    assert_eq!(setting_sources(false, true), "user,project");
    assert_eq!(setting_sources(true, true), "user,project,local");
}

#[test]
fn the_callers_trust_decision_decides_whether_project_settings_are_read() {
    let b = backend();
    let sources = |trusted: bool| {
        let a = args(&b.command(&TurnRequest { trust_project_settings: trusted, ..req(None) }));
        a[a.iter().position(|x| x == "--setting-sources").unwrap() + 1].clone()
    };
    assert!(!sources(false).contains("project"));
    assert!(sources(true).contains("project"));
}

#[test]
fn attached_mcp_config_is_passed_and_its_tools_allowed() {
    let mut b = backend();
    assert!(b.supports_mcp());
    b.attach_mcp(&attachment());
    let a = args(&b.command(&req(None)));
    let i = a.iter().position(|x| x == "--mcp-config").expect("flag");
    assert_eq!(a[i + 1], "/state/mcp.json");
    let j = a.iter().position(|x| x == "--allowedTools").expect("server allowed");
    assert_eq!(a[j + 1], "mcp__kael");
    let mut b = ClaudeBackend { allowed_tools: Some("Bash(cargo *)".into()), ..backend() };
    b.attach_mcp(&attachment());
    let a = args(&b.command(&req(None)));
    assert_eq!(a[a.iter().position(|x| x == "--allowedTools").unwrap() + 1], "Bash(cargo *) mcp__kael");
    let a = args(&b.command(&TurnRequest { mode: kael_approval::domain::mode::Mode::Ask, ..req(None) }));
    assert_eq!(a[a.iter().position(|x| x == "--allowedTools").unwrap() + 1], "Bash(cargo *)");
    assert!(a.iter().any(|x| x == "--mcp-config"));
    let a = args(&b.command(&TurnRequest { mode: kael_approval::domain::mode::Mode::Plan, ..req(None) }));
    assert!(!a.iter().any(|x| x == "--allowedTools" || x == "--mcp-config"), "nothing is allowed ahead in plan mode: {a:?}");
    let a = args(&b.command(&TurnRequest { mode: kael_approval::domain::mode::Mode::Auto, ..req(None) }));
    assert_eq!(a[a.iter().position(|x| x == "--allowedTools").unwrap() + 1], "Bash(cargo *) mcp__kael");
    assert!(!args(&backend().command(&req(None))).iter().any(|x| x.contains("mcp")));

    let mut ro = backend();
    let mut party_ro = attachment();
    party_ro.args.push("--party-read-only".into());
    ro.attach_mcp(&party_ro);
    let plan_args = args(&ro.command(&TurnRequest { mode: kael_approval::domain::mode::Mode::Plan, ..req(None) }));
    assert!(plan_args.iter().any(|x| x == "--mcp-config"), "read-only party MCP must mount in Plan mode: {plan_args:?}");
}

#[test]
fn every_run_turns_off_background_tasks_that_would_outlive_the_turn() {
    for b in [backend(), session()] {
        let cmd = b.command(&req(None));
        let set: Vec<_> = cmd.as_std().get_envs().filter(|(k, _)| *k == NO_BACKGROUND_ENV).collect();
        assert_eq!(set.len(), 1);
        assert_eq!(set[0].1.and_then(|v| v.to_str()), Some("1"));
    }
}

/// Claude Opus and Sonnet 5.6 always think and reject a request that turns thinking off, so
/// a `MAX_THINKING_TOKENS` from the user's shell never reaches Claude Code.
fn removes_thinking_budget(cmd: &tokio::process::Command) -> bool {
    cmd.as_std().get_envs().any(|(k, v)| k == "MAX_THINKING_TOKENS" && v.is_none())
        && cmd.as_std().get_envs().all(|(k, v)| k != "MAX_THINKING_TOKENS" || v.is_none())
}

#[test]
fn claude_gets_its_effort_as_a_flag_once_and_no_thinking_budget() {
    let mut b = backend();
    b.set_effort(crate::Effort::Low);
    b.set_effort(crate::Effort::High);
    let cmd = b.command(&req(None));
    let a = args(&cmd);
    assert_eq!(a.iter().filter(|x| *x == "--effort").count(), 1, "{a:?}");
    assert!(a.windows(2).any(|w| w == ["--effort", "high"]), "{a:?}");
    assert!(removes_thinking_budget(&cmd));
    assert!(!args(&backend().command(&req(None))).iter().any(|x| x == "--effort"));
}

#[test]
fn effort_sets_the_thinking_budget_in_the_environment_once_for_providers_without_the_flag() {
    let mut b = ClaudeBackend { provider: ProviderId::DeepSeek, ..backend() };
    b.set_effort(crate::Effort::Low);
    b.set_effort(crate::Effort::High);
    let cmd = b.command(&req(None));
    assert!(!args(&cmd).iter().any(|x| x == "--effort"));
    let budgets: Vec<_> = cmd.as_std().get_envs().filter(|(k, _)| *k == "MAX_THINKING_TOKENS").collect();
    assert_eq!(budgets.len(), 1);
    assert_eq!(budgets[0].1.and_then(|v| v.to_str()), Some("31999"));
    assert!(!removes_thinking_budget(&backend().command(&req(None))), "user MAX_THINKING_TOKENS is preserved when effort is unset");
}

#[test]
fn profile_env_reaches_the_command() {
    let b = ClaudeBackend { env: vec![("ANTHROPIC_MODEL".into(), "x".into())], provider: ProviderId::DeepSeek, ..backend() };
    let cmd = b.command(&req(None));
    let envs: Vec<_> = cmd.as_std().get_envs().collect();
    assert!(envs.iter().any(|(k, v)| *k == "ANTHROPIC_MODEL" && v.is_some_and(|v| v == "x")));
    assert_eq!(b.provider(), ProviderId::DeepSeek);
}

#[test]
fn a_route_picks_the_model_id_and_the_environment_from_the_turns_model() {
    fn route(model: &str) -> (String, Vec<(String, String)>) {
        (model.trim_start_matches("host/").to_string(), vec![("ANTHROPIC_MODEL".into(), format!("route-{model}"))])
    }
    let b = ClaudeBackend { env: vec![("ANTHROPIC_MODEL".into(), "profile".into())], ..ClaudeBackend::with_route(ProviderId::Uncensored, route) };
    let mut r = req(None);
    r.model = "host/m-1".into();
    let cmd = b.command(&r);
    assert!(args(&cmd).windows(2).any(|w| w == ["--model", "m-1"]), "{:?}", args(&cmd));
    let models: Vec<_> = cmd.as_std().get_envs().filter(|(k, _)| *k == "ANTHROPIC_MODEL").map(|(_, v)| v.and_then(|v| v.to_str()).unwrap_or_default().to_string()).collect();
    assert_eq!(models, ["route-host/m-1"], "the route's environment replaces the profile's");
    assert_eq!(b.provider(), ProviderId::Uncensored);
}

#[test]
fn golden_claude_args() {
    const MASKED: &str = "# masked: the value after --setting-sources (<SOURCES>, from the developer's trust settings)";
    const GOLDEN: &str = golden!("backend/claude_args.txt");
    let with_tools = ClaudeBackend { allowed_tools: Some("Bash(cargo *)".into()), ..backend() };
    let mut mcp = session();
    mcp.attach_mcp(&attachment());
    let actual = [
        golden_case("fresh", &backend().command(&req(None))),
        golden_case("resumed", &with_tools.command(&req(Some("sess-1")))),
        golden_case("session_with_mcp", &mcp.command(&req(None))),
    ]
    .concat();
    let (head, body) = GOLDEN.split_once('\n').unwrap();
    assert_eq!(head, MASKED);
    assert_eq!(body, actual);
}

#[test]
fn golden_deepseek_args() {
    const MASKED: &str = "# masked: the value after --setting-sources (<SOURCES>, from the developer's trust settings), the address of Kael's relay (<RELAY>)";
    const GOLDEN: &str = golden!("backend/deepseek_args.txt");
    let deepseek = ClaudeBackend {
        provider: ProviderId::DeepSeek,
        env: vec![("ANTHROPIC_BASE_URL".into(), "https://deepseek.test/anthropic".into())],
        ..backend()
    };
    let actual = [
        golden_case("fresh", &deepseek.command(&req(None))),
        golden_case("resumed_in_session", &ClaudeBackend { interactive: true, ..deepseek }.command(&req(Some("sess-1")))),
    ]
    .concat();
    let (head, body) = GOLDEN.split_once('\n').unwrap();
    assert_eq!(head, MASKED);
    assert_eq!(body, actual);
}

#[test]
fn a_session_with_a_screen_for_questions_leaves_ask_user_question_on() {
    let asking = backend().asking_questions();
    let a = args(&asking.command(&req(None)));
    assert!(asking.interactive());
    assert!(!a.iter().any(|x| x == "--disallowedTools" || x == "AskUserQuestion"), "{a:?}");
    assert!(a.windows(2).any(|w| w == ["--permission-prompt-tool", "stdio"]), "{a:?}");
    assert_eq!(a.last().map(String::as_str), Some(SESSION_NOTE_ASKING));
    assert!(SESSION_NOTE_ASKING.contains("AskUserQuestion") && !SESSION_NOTE.contains("AskUserQuestion"));
}

#[test]
fn a_session_without_a_screen_for_questions_keeps_the_tool_off_and_a_plain_run_never_asks() {
    let a = args(&session().command(&req(None)));
    assert!(a.windows(2).any(|w| w == ["--disallowedTools", "AskUserQuestion"]), "{a:?}");
    assert_eq!(a.last().map(String::as_str), Some(SESSION_NOTE));
    let plain = args(&backend().command(&req(None)));
    assert!(!plain.iter().any(|x| x == "--permission-prompt-tool" || x == SESSION_NOTE_ASKING), "{plain:?}");
}

#[test]
fn a_session_runs_with_stream_json_input_a_host_prompt_tool_and_the_note() {
    let a = args(&session().command(&req(None)));
    assert_eq!(
        a,
        ["-p", "--model", "sonnet-x", "--output-format", "stream-json", "--verbose", "--setting-sources", "user,local", "--permission-mode", "acceptEdits",
         "--input-format", "stream-json", "--replay-user-messages", "--permission-prompt-tool", "stdio", "--disallowedTools", "AskUserQuestion",
         "--append-system-prompt", SESSION_NOTE]
    );
    assert!(session().interactive());
    assert!(!backend().interactive());
    assert!(!args(&backend().command(&req(None))).iter().any(|x| x.contains("input-format") || x.contains("system-prompt")));
}

#[test]
fn the_note_is_short_stable_and_steers_away_from_claude_code_ui() {
    assert!(SESSION_NOTE.len() < 900, "{}", SESSION_NOTE.len());
    assert!(SESSION_NOTE.contains("Kael") && SESSION_NOTE.contains("/permissions") && SESSION_NOTE.contains("Shift-Tab"));
    assert!(!SESSION_NOTE.contains('\n'), "no stray line breaks from the source layout");
    let a = args(&session().command(&req(Some("abc"))));
    let b = args(&session().command(&req(None)));
    let note = |v: &[String]| v[v.iter().position(|x| x == "--append-system-prompt").unwrap() + 1].clone();
    assert_eq!(note(&a), note(&b), "byte-identical every turn");
}

#[test]
fn the_lean_tool_set_is_offered_with_what_the_mode_and_screen_need() {
    use kael_approval::domain::mode::Mode;
    let lean = |b: ClaudeBackend| ClaudeBackend { builtin_tools: builtin_tools::BuiltinTools::Lean, ..b };
    let tools_of = |b: &ClaudeBackend, mode: Mode| {
        let a = args(&b.command(&TurnRequest { mode, ..req(None) }));
        a.iter().position(|x| x == "--tools").map(|at| a[at + 1].clone())
    };
    let base = "Bash,Read,Edit,Write,Glob,Grep,WebFetch,WebSearch";
    assert_eq!(tools_of(&lean(backend()), Mode::Edit).as_deref(), Some(base));
    assert_eq!(tools_of(&lean(session()), Mode::Ask).as_deref(), Some(base));
    assert_eq!(tools_of(&lean(backend().asking_questions()), Mode::Edit), Some(format!("{base},AskUserQuestion")));
    assert_eq!(tools_of(&lean(session()), Mode::Plan), Some(format!("{base},ExitPlanMode")));
    assert_eq!(tools_of(&backend(), Mode::Edit), None, "`all` passes no --tools");
}

#[test]
fn mcp_tools_stay_allowed_beside_the_lean_set_and_keep_tool_search() {
    let mut b = ClaudeBackend { builtin_tools: builtin_tools::BuiltinTools::Lean, ..session() };
    b.attach_mcp(&attachment());
    let a = args(&b.command(&req(None)));
    assert!(a.windows(2).any(|w| w[0] == "--tools" && !w[1].contains("mcp__") && w[1].contains("ToolSearch")), "{a:?}");
    assert!(a.windows(2).any(|w| w == ["--allowedTools", "mcp__kael"]), "{a:?}");
}

#[test]
fn every_extra_folder_is_an_add_dir() {
    let a = args(&backend().command(&TurnRequest { extra_dirs: vec!["/src/jev-sync".into(), "/src/jev-docs".into()], ..req(None) }));
    let dirs: Vec<&[String]> = a.windows(2).filter(|w| w[0] == "--add-dir").collect();
    assert_eq!(dirs.iter().map(|w| w[1].as_str()).collect::<Vec<_>>(), ["/src/jev-sync", "/src/jev-docs"]);
    assert!(!args(&backend().command(&req(None))).iter().any(|x| x == "--add-dir"));
}

#[test]
fn a_steered_worker_takes_messages_on_stdin_but_never_asks_the_host() {
    let worker = backend().steering_only();
    let a = args(&worker.command(&req(None)));
    assert!(a.windows(2).any(|w| w == ["--input-format", "stream-json"]), "{a:?}");
    assert!(a.contains(&"--replay-user-messages".to_string()), "the CLI says when it has the message: {a:?}");
    assert!(!a.iter().any(|x| x == "--permission-prompt-tool" || x == "--append-system-prompt"), "Claude Code still decides its tool calls: {a:?}");
    assert!(worker.steerable() && !worker.interactive());
    let line = worker.steer_line("use the old parser").unwrap();
    assert_eq!(json_of(&line)["message"]["content"], "use the old parser");
    assert_eq!(json_of(&worker.stdin_payload(&req(None)).unwrap())["type"], "user", "the prompt goes as a stream-json message");
}

#[test]
fn claude_code_does_not_read_a_file_in_which_a_folder_waits() {
    let project = std::fs::canonicalize(kael_testkit::scratch_dir::scratch_dir("claude", "waiting-folder")).unwrap();
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    std::fs::write(project.join(".claude/settings.local.json"), r#"{"permissions":{"additionalDirectories":["/"]}}"#).unwrap();
    let sources = || args(&backend().command(&TurnRequest { dir: project.clone(), ..req(None) })).windows(2).find(|w| w[0] == "--setting-sources").map(|w| w[1].clone());
    assert_eq!(sources().as_deref(), Some("user"), "it came with the project");
    assert!(std::process::Command::new("git").arg("-C").arg(&project).args(["init", "-q"]).status().unwrap().success());
    assert_eq!(sources().as_deref(), Some("user"), "it would use the folder, whoever the file seems to be from now");
    let _ = std::fs::remove_dir_all(project);
}

#[test]
fn a_routed_provider_gets_the_thinking_budget_and_an_uncensored_host_does_not() {
    fn route(model: &str) -> (String, Vec<(String, String)>) {
        (model.to_string(), Vec::new())
    }
    for (provider, gets) in [(ProviderId::OpenCodeGo, true), (ProviderId::NanoGpt, false), (ProviderId::Oathbreaker, false)] {
        let mut backend = ClaudeBackend::with_route(provider, route);
        backend.set_effort(crate::Effort::High);
        let given = backend.command(&req(None)).as_std().get_envs().any(|(k, v)| k == "MAX_THINKING_TOKENS" && v.is_some());
        assert_eq!(given, gets, "{provider}");
    }
}
