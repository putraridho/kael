use super::*;
use crate::PromptFiles;

#[test]
fn golden_grok_args() {
    const MASKED: &str = "# masked: nothing";
    const GOLDEN: &str = golden!("backend/grok_args.txt");
    let case = |name: &str, r: TurnRequest| format!("=== {name}\n{}\n", serde_json::to_string(&args(&backend().command(&r))).unwrap());
    let actual = [
        case("fresh_edit", req(None)),
        case("resumed_edit", req(Some("sess-1"))),
        case("fresh_ask", TurnRequest { mode: Mode::Ask, ..req(None) }),
    ]
    .concat();
    let (head, body) = GOLDEN.split_once('\n').unwrap();
    assert_eq!(head, MASKED);
    assert_eq!(body, actual);
}

#[test]
fn command_is_headless_with_scoped_permissions() {
    for mode in [Mode::Ask, Mode::Edit, Mode::Plan] {
        let mut expected = vec!["--single=hi", "--model", "grok-4.6", "--output-format", "streaming-messages-json", "--no-auto-update", "--no-alt-screen", "--permission-mode", "default"];
        if mode == Mode::Edit {
            expected.extend(["--allow", "Edit", "--allow", "Write"]);
        }
        assert_eq!(args(&backend().command(&TurnRequest { mode, ..req(None) })), expected);
        expected.extend(["--resume", "abc"]);
        assert_eq!(args(&backend().command(&TurnRequest { mode, ..req(Some("abc")) })), expected);
    }
}

#[test]
fn a_headless_copy_is_made_of_the_session_it_resumes() {
    let mut b = backend();
    assert!(b.copy_session(None));
    assert!(args(&b.command(&req(Some("abc")))).ends_with(&["--resume".to_string(), "abc".into(), "--fork-session".into()]));
    assert!(!args(&b.command(&req(None))).iter().any(|x| x == "--fork-session"));
}

#[test]
fn a_set_effort_reaches_headless_grok_and_none_passes_nothing() {
    assert!(!args(&backend().command(&req(None))).iter().any(|a| a == "--reasoning-effort"));
    for effort in crate::Effort::ALL {
        let mut b = backend();
        b.set_effort(effort);
        let a = args(&b.command(&req(None)));
        let at = a.iter().position(|x| x == "--reasoning-effort").expect("flag passed");
        assert_eq!(a[at + 1], effort.name());
    }
}

#[test]
fn command_never_bypasses_permissions() {
    let all = args(&backend().command(&req(Some("abc")))).join(" ").to_lowercase();
    for banned in ["always-approve", "yolo", "bypasspermissions"] {
        assert!(!all.contains(banned), "{banned} in {all}");
    }
}

#[test]
fn prompt_travels_in_args_not_stdin() {
    let r = TurnRequest { prompt: "--looks-like-a-flag".into(), ..req(None) };
    assert_eq!(backend().stdin_payload(&r), None);
    assert_eq!(args(&backend().command(&r))[0], "--single=--looks-like-a-flag");
}

#[test]
fn a_huge_prompt_goes_through_prompt_file_and_no_argument_is_over_the_limit() {
    let dir = std::env::temp_dir().join(format!("jev-grok-prompt-{}", std::process::id()));
    let mut b = backend();
    b.prompts = PromptFiles::in_dir(dir.clone());
    let prompt = "q".repeat(500_000);
    let all = args(&b.command(&TurnRequest { prompt: prompt.clone(), ..req(None) }));
    assert!(all.iter().all(|a| a.len() <= crate::MAX_PROMPT_ARG_BYTES), "an argument is too long");
    assert_eq!(all[0], "--prompt-file");
    let path = std::path::PathBuf::from(&all[1]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), prompt);
    assert!(!all.iter().any(|a| a.starts_with("--single")));
    b.cleanup();
    assert!(!path.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Left alone, Grok runs `cat ~/.ssh/id_rsa` without a question.
#[test]
fn over_acp_auto_mode_brings_the_hook_that_has_grok_ask_about_every_command_and_read() {
    let over_acp = |mode| args(&backend().over_acp().command(&TurnRequest { mode, ..req(None) }));
    for mode in [Mode::Ask, Mode::Edit, Mode::Plan] {
        assert_eq!(over_acp(mode), ["agent", "stdio"], "{mode}");
    }
    let auto = over_acp(Mode::Auto);
    let ["agent", "--no-leader", "--plugin-dir", plugin, "stdio"] = &auto.iter().map(String::as_str).collect::<Vec<_>>()[..] else { panic!("{auto:?}") };
    let hooks: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(std::path::Path::new(plugin).join("hooks/hooks.json")).unwrap()).unwrap();
    let hook = &hooks["hooks"]["PreToolUse"][0];
    assert_eq!(hook["matcher"], "Bash|Read|Grep|monitor");
    let said = hook["hooks"][0]["command"].as_str().unwrap().strip_prefix("echo '").and_then(|c| c.strip_suffix('\'')).unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(said).unwrap()["hookSpecificOutput"]["permissionDecision"], "ask");
}

/// Headless, the first command that Grok would ask about ends the run; in auto mode Kael answers.
#[test]
fn a_run_that_nobody_can_answer_goes_over_acp_in_auto_mode_only() {
    let b = backend();
    for (mode, first) in [(Mode::Auto, "agent"), (Mode::Edit, "--single=hi")] {
        let r = TurnRequest { mode, ..req(None) };
        assert_eq!((args(&b.command(&r))[0].as_str(), b.asks_host(mode)), (first, mode == Mode::Auto));
        assert_eq!(b.stdin_payload(&r).is_some_and(|line| line.contains("initialize")), mode == Mode::Auto);
    }
    assert!(!b.interactive() && !b.supports_mcp());
}

#[test]
fn a_copy_is_asked_for_over_acp_too() {
    let mut b = GrokBackend::new("grok").over_acp();
    assert!(b.copy_session(None));
    b.stdin_payload(&req(Some("abc")));
    b.parse_line(r#"{"id":1,"result":{"protocolVersion":1}}"#);
    assert!(b.take_responses().join("").contains("_x.ai/session/fork"));
}
