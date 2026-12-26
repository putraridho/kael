//! The `gemini` / `agy` command lines and the constructors.

use super::*;

    #[test]
    fn gemini_command_pipes_the_prompt_and_respects_mode() {
        let b = gemini();
        for (mode, approval) in [(Mode::Ask, "default"), (Mode::Plan, "default"), (Mode::Edit, "auto_edit"), (Mode::Auto, "auto_edit")] {
            let request = TurnRequest { mode, ..req(None) };
            assert_eq!(args(&b.command(&request)), ["-m", "m-1", "--output-format", "stream-json", "--approval-mode", approval]);
            let resumed = TurnRequest { mode, ..req(Some("sid")) };
            assert_eq!(args(&b.command(&resumed)), ["-m", "m-1", "--output-format", "stream-json", "--approval-mode", approval, "--resume", "sid"]);
        }
        assert_eq!(b.stdin_payload(&req(None)).as_deref(), Some("do the thing"));
    }

    #[test]
    fn extra_folders_are_one_include_directories() {
        let request = TurnRequest { extra_dirs: vec!["/src/a".into(), "/src/b".into()], ..req(None) };
        let a = args(&gemini().command(&request));
        assert!(a.windows(2).any(|w| w == ["--include-directories", "/src/a,/src/b"]), "{a:?}");
        assert!(gemini().reaches_extra_dirs());
    }

    #[test]
    fn agy_command_uses_acp_passes_extra_dirs_and_keeps_stdin_open_for_approvals() {
        let b = agy();
        assert_eq!(args(&b.command(&req(None))), ["acp"]);
        let with_dirs = TurnRequest { extra_dirs: vec!["/src/a".into(), "/src/b".into()], ..req(None) };
        assert_eq!(args(&b.command(&with_dirs)), ["acp", "--add-dir", "/src/a", "--add-dir", "/src/b"]);
        assert!(b.interactive());
        let init: Value = serde_json::from_str(&b.stdin_payload(&req(None)).unwrap()).unwrap();
        assert_eq!(init["method"], "initialize");
    }

    #[test]
    fn capabilities_are_populated_before_handshake() {
        let g = gemini().capabilities();
        assert!(g.streaming.is_supported());
        assert!(g.session_create.is_supported());
        assert!(g.session_resume.is_supported());
        assert!(g.models.is_supported());
        assert!(g.usage.is_supported());
        assert!(!g.effort.is_supported());

        let a = agy().capabilities();
        assert!(a.streaming.is_supported());
        assert!(a.session_create.is_supported());
        assert!(a.session_resume.is_supported());
        assert!(a.models.is_supported());
        assert!(a.usage.is_supported());
        assert!(a.effort.is_supported());
    }

    #[test]
    fn only_antigravity_can_have_the_delegate_tool_attached() {
        assert!(agy().supports_mcp(), "an Antigravity planner mounts the delegate tool over ACP");
        assert!(!gemini().supports_mcp(), "Gemini CLI's headless mode has no way to be given it");
    }

    #[test]
    fn only_antigravity_can_copy_a_conversation() {
        assert!(agy().copy_session(None));
        assert!(!gemini().copy_session(None), "it would go on with the original");
    }

    #[test]
    fn a_copy_is_asked_of_antigravity_and_the_original_never_loaded() {
        let mut b = agy();
        b.copy_session(None);
        b.stdin_payload(&req(Some("orig")));
        b.parse_line(r#"{"id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"fork":{}}}}}"#);
        let sent = b.take_responses().join("");
        assert!(sent.contains("session/fork") && !sent.contains("session/load"), "{sent}");
    }

    #[test]
    fn a_huge_prompt_never_becomes_an_oversized_argument() {
        let prompt = "q".repeat(500_000);
        let request = TurnRequest { prompt: prompt.clone(), ..req(Some("cid")) };
        let b = agy();
        assert_eq!(args(&b.command(&request)), ["acp"]);
        assert!(b.stdin_payload(&request).unwrap().len() < 500);
        let g = gemini();
        assert!(args(&g.command(&request)).iter().all(|a| a.len() < 100));
        assert_eq!(g.stdin_payload(&request).as_deref(), Some(prompt.as_str()));
    }

    #[test]
    fn no_approve_everything_flag_is_ever_passed() {
        let forbidden = ["--yolo", "-y", "yolo", "--dangerously-skip-permissions", "always-proceed"];
        for b in [gemini(), agy()] {
            for session in [None, Some("s")] {
                let all = args(&b.command(&req(session)));
                assert!(all.iter().all(|a| !forbidden.contains(&a.as_str())), "{:?}: {all:?}", b.flavor);
            }
        }
    }

    /// A gemini and an agy turn: fresh, then resumed.
    fn golden_cases(backend: &GeminiBackend) -> String {
        [("fresh", req(None)), ("resumed", req(Some("sess-1")))]
            .map(|(name, r)| format!("=== {name}\n{}\n", serde_json::to_string(&args(&backend.command(&r))).unwrap()))
            .concat()
    }

    #[test]
    fn golden_gemini_args() {
        const MASKED: &str = "# masked: nothing";
        const GOLDEN: &str = golden!("backend/gemini_args.txt");
        let actual = golden_cases(&gemini());
        let (head, body) = GOLDEN.split_once('\n').unwrap();
        assert_eq!(head, MASKED);
        assert_eq!(body, actual);
    }

    #[test]
    fn golden_agy_args() {
        const MASKED: &str = "# masked: nothing";
        const GOLDEN: &str = golden!("backend/agy_args.txt");
        let actual = golden_cases(&agy());
        let (head, body) = GOLDEN.split_once('\n').unwrap();
        assert_eq!(head, MASKED);
        assert_eq!(body, actual);
    }

    #[test]
    fn command_runs_in_the_request_dir_with_the_configured_binary() {
        let b = GeminiBackend::new(Flavor::GeminiCli, "/opt/gemini");
        let cmd = b.command(&req(None));
        assert_eq!(cmd.as_std().get_program(), "/opt/gemini");
        assert_eq!(cmd.as_std().get_current_dir(), Some(std::path::Path::new("/tmp")));
    }

    #[test]
    fn extra_env_reaches_the_child_so_a_key_kept_in_the_env_file_works() {
        let b = GeminiBackend::new(Flavor::GeminiCli, "gemini").with_env(vec![("GEMINI_API_KEY".into(), "k".into())]);
        let cmd = b.command(&req(None));
        assert!(cmd.as_std().get_envs().any(|(k, v)| k == "GEMINI_API_KEY" && v == Some(std::ffi::OsStr::new("k"))));
    }

    #[test]
    fn both_flavors_are_the_gemini_provider() {
        assert_eq!(gemini().provider(), ProviderId::Gemini);
        assert_eq!(agy().provider(), ProviderId::Gemini);
        assert_eq!(GeminiBackend::gemini_cli().flavor, Flavor::GeminiCli);
        assert_eq!(GeminiBackend::antigravity().flavor, Flavor::Antigravity);
    }

    #[test]
    fn binary_falls_back_to_the_default_name() {
        assert_eq!(bin_from_env("JEV_TEST_UNSET_BIN_VAR", "gemini"), "gemini");
    }
