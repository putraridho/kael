//! The `codex` command lines, sandbox, MCP overrides and images.

use super::*;
use crate::infrastructure::codex::codex_cli::command::GO_ALONG;

    /// The `config` object a turn's thread opens with, or `Null` when it sends none.
    fn config(b: &CodexBackend, request: &TurnRequest) -> serde_json::Value {
        b.thread_config(request).unwrap_or_default()
    }

    /// Run a test where nobody has said yes to a plugin, whatever this machine's own Kael has.
    fn without_a_yes(test: &str) {
        let kael = kael_testkit::temp_folder::Dir::new();
        let test = format!("infrastructure::codex::codex_cli::tests::command::{test}");
        let ran = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &test, "--ignored", "--nocapture"]).env("KAEL_CONFIG_DIR", kael.path()).output().unwrap();
        let said = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&ran.stderr));
    }

    #[test]
    fn effort_goes_in_the_thread_config_on_new_and_resumed_turns_and_only_when_set() {
        let mut set = backend();
        set.set_effort(crate::Effort::High);
        for session in [None, Some("thread")] {
            assert_eq!(config(&set, &req(session))["model_reasoning_effort"], "high");
            assert_eq!(config(&backend(), &req(session)).get("model_reasoning_effort"), None, "not set, not sent");
        }
    }

    #[test]
    fn persistent_mode_takes_the_place_of_the_effort_level_and_lets_the_turn_stay_quiet() {
        let mut b = backend();
        b.set_effort(crate::Effort::High);
        assert!(!b.persistent(), "off unless asked for");
        b.set_persistent(true);
        assert!(b.persistent());
        for session in [None, Some("thread")] {
            assert_eq!(config(&b, &req(session))["model_reasoning_effort"], "persistent", "Codex takes one or the other");
        }
        b.set_persistent(false);
        assert_eq!(config(&b, &req(None))["model_reasoning_effort"], "high", "off again, the level comes back");
        assert_eq!(config(&backend().with_persistent(true), &req(None))["model_reasoning_effort"], "persistent", "with no level set too");
    }

    #[test]
    fn every_turn_runs_the_app_server_in_the_project_with_goals_off_and_no_deprecated_overrides() {
        without_a_yes("runs_the_app_server");
    }

    #[test]
    #[ignore = "run by every_turn_runs_the_app_server_in_the_project_with_goals_off_and_no_deprecated_overrides"]
    fn runs_the_app_server() {
        let mut b = backend().with_network(true);
        b.set_effort(crate::Effort::High);
        b.attach_mcp(&McpAttachment { name: "kael".into(), command: "/bin/delegate_mcp".into(), args: vec![], config_path: "/x.json".into(), quiet: None });
        for session in [None, Some("thread-1")] {
            let cmd = b.command(&TurnRequest { extra_dirs: vec!["/opt/data".into()], ..req(session) });
            assert_eq!(args(&cmd), ["app-server", "--disable", "goals"], "a resumed turn runs the same server, and nothing goes as a -c override");
            assert_eq!(cmd.as_std().get_current_dir(), Some(std::path::Path::new("/tmp/proj")));
            assert_eq!(cmd.as_std().get_program(), "codex");
        }
    }

    #[test]
    fn only_plan_mode_runs_read_only_and_never_asks_and_ask_and_auto_mode_ask_about_everything() {
        use kael_approval::domain::mode::Mode;
        let b = backend();
        let sandbox = |mode| b.sandbox_for(&TurnRequest { mode, ..req(None) }).to_string();
        assert_eq!(sandbox(Mode::Ask), "workspace-write", "what the person allows can run");
        assert_eq!(sandbox(Mode::Plan), "read-only");
        assert_eq!(sandbox(Mode::Edit), "workspace-write");
        assert_eq!(sandbox(Mode::Auto), "workspace-write");
        assert_eq!(super::super::command::approval_policy(Mode::Plan), "never");
        for mode in [Mode::Ask, Mode::Auto] {
            assert_eq!(super::super::command::approval_policy(mode), "untrusted", "{mode}: Kael sees each command");
        }
        assert_eq!(super::super::command::approval_policy(Mode::Edit), "on-request");
    }

    #[test]
    fn attached_mcp_server_goes_in_the_thread_config() {
        use kael_approval::domain::mode::Mode;
        let mut b = CodexBackend::new("codex", "workspace-write");
        assert!(b.supports_mcp());
        assert_eq!(config(&b, &req(None))["mcp_servers"], serde_json::Value::Null);
        b.attach_mcp(&McpAttachment {
            name: "kael".into(),
            command: "/bin/delegate_mcp".into(),
            args: vec!["--dir".into(), "/my repo".into()],
            config_path: "/x.json".into(),
            quiet: None,
        });
        let state = std::env::var("XDG_STATE_HOME").ok();
        for session in [None, Some("t1")] {
            let server = &config(&b, &req(session))["mcp_servers"]["kael"];
            assert_eq!(server["env"]["XDG_STATE_HOME"].as_str(), state.as_deref(), "codex keeps this from its servers");
            assert_eq!(server["command"], "/bin/delegate_mcp", "{server}");
            assert_eq!(server["args"], serde_json::json!(["--dir", "/my repo"]), "a quoted argument stays one argument");
            assert_eq!(server["tool_timeout_sec"], 3600, "a delegate call outlives codex's 60 s default");
        }
        for mode in [Mode::Ask, Mode::Edit, Mode::Plan, Mode::Auto] {
            for session in [None, Some("t1")] {
                let server = &config(&b, &TurnRequest { mode, ..req(session) })["mcp_servers"]["kael"];
                let approved = server["default_tools_approval_mode"] == "approve";
                assert_eq!(approved, matches!(mode, Mode::Edit | Mode::Auto), "{mode}: headless codex refuses MCP tools unless pre-approved, but ask mode asks: {server}");
            }
        }
        let mut ro = CodexBackend::new("codex", "workspace-write");
        ro.attach_mcp(&McpAttachment {
            name: "kael".into(),
            command: "/bin/delegate_mcp".into(),
            args: vec!["--dir".into(), "/my repo".into(), "--party-read-only".into()],
            config_path: "/x.json".into(),
            quiet: None,
        });
        let plan_server = &config(&ro, &TurnRequest { mode: Mode::Plan, ..req(None) })["mcp_servers"]["kael"];
        assert_eq!(plan_server["default_tools_approval_mode"], "approve", "read-only party MCP must be approved in Plan mode: {plan_server}");
    }

    #[test]
    fn golden_codex_args() {
        without_a_yes("codex_args");
    }

    #[test]
    #[ignore = "run by golden_codex_args"]
    fn codex_args() {
        const MASKED: &str = "# masked: the jev version, and where this machine keeps its state";
        const GOLDEN: &str = golden!("backend/codex_args.txt");
        let case = |name: &str, b: &CodexBackend, r: &TurnRequest| {
            let mut sent = open_thread(b, r).concat();
            b.parse_line(r#"{"id":3,"result":{"turn":{"id":"turn-1"}}}"#);
            sent.push_str(&b.take_responses().concat());
            format!("=== {name}\n{}\n{sent}", serde_json::to_string(&args(&b.command(r))).unwrap())
        };
        let mut with_mcp = backend();
        with_mcp.attach_mcp(&McpAttachment {
            name: "kael".into(),
            command: "/bin/delegate_mcp".into(),
            args: vec!["--dir".into(), "/repo".into()],
            config_path: "/state/mcp.json".into(),
            quiet: None,
        });
        let mut images = req(None);
        images.images = vec!["/tmp/proj/shot.png".into(), "/tmp/shot 10,30.png".into()];
        let plan = TurnRequest { mode: kael_approval::domain::mode::Mode::Plan, ..req(Some("thread-1")) };
        let actual = [
            case("fresh", &backend(), &req(None)),
            case("fresh_with_images", &backend(), &images),
            case("resumed", &backend(), &req(Some("thread-1"))),
            case("resumed_plan", &backend(), &plan),
            case("resumed_with_mcp", &with_mcp, &req(Some("thread-1"))),
        ]
        .concat();
        let version = format!("\"{}\"", env!("CARGO_PKG_VERSION"));
        let along: serde_json::Map<String, serde_json::Value> = GO_ALONG.iter().filter_map(|&name| Some((name.to_string(), std::env::var(name).ok()?.into()))).collect();
        let state = if along.is_empty() { String::new() } else { format!("\"env\":{},", serde_json::json!(along)) };
        let mut masks = vec![(version.as_str(), "\"<version>\"")];
        masks.extend((!state.is_empty()).then_some((state.as_str(), "")));
        let actual = kael_testkit::golden::mask(&actual, &masks);
        let (head, body) = GOLDEN.split_once('\n').unwrap();
        assert_eq!(head, MASKED);
        assert_eq!(body, actual);
    }

    #[test]
    fn command_never_asks_for_less_sandbox_whatever_the_env_says() {
        for junk in ["danger-full-access", "", "READ-ONLY", "workspace-write --dangerously-bypass-approvals-and-sandbox", "bogus"] {
            let b = CodexBackend::new("codex", junk);
            assert_eq!(b.sandbox_arg(), "workspace-write", "{junk:?}");
            for session in [None, Some("t")] {
                let all = args(&b.command(&req(session))).join(" ");
                assert!(!all.contains("danger"), "{all}");
                assert!(!all.contains("bypass"), "{all}");
            }
        }
        assert_eq!(CodexBackend::new("codex", "read-only").sandbox_arg(), "read-only");
    }

    #[test]
    fn provider_is_codex() {
        assert_eq!(backend().provider(), ProviderId::Codex);
    }

    #[test]
    fn network_is_opened_only_when_asked_and_only_in_workspace_write() {
        use kael_approval::domain::mode::Mode;
        let has = |b: &CodexBackend, request: &TurnRequest| config(b, request)["sandbox_workspace_write"]["network_access"] == true;
        let on = backend().with_network(true);
        for session in [None, Some("thread")] {
            assert!(!has(&backend(), &req(session)), "off by default");
            assert!(has(&on, &req(session)), "new and resumed turns");
            assert!(!has(&on, &TurnRequest { mode: Mode::Plan, ..req(session) }), "plan mode is read-only and stays closed");
        }
        assert!(!has(&CodexBackend::new("codex", "read-only").with_network(true), &req(None)), "a read-only sandbox stays closed");
    }

    /// A throwaway repository with one commit and a worktree, removed on drop.
    struct Repo {
        root: std::path::PathBuf,
    }

    impl Repo {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("jev-codex-git-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("main")).unwrap_or_default();
            let repo = Self { root };
            repo.git(&["init", "-q"]);
            repo.git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"]);
            repo.git(&["worktree", "add", "-q", &repo.root.join("wt").to_string_lossy()]);
            repo
        }

        fn git(&self, args: &[&str]) {
            let ok = std::process::Command::new("git").arg("-C").arg(self.root.join("main")).args(args).status().is_ok_and(|s| s.success());
            assert!(ok, "git {args:?}");
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn added_folders_are_writable_roots_on_new_and_resumed_turns_but_not_in_read_only() {
        let roots_of = |b: &CodexBackend, request: &TurnRequest| config(b, request)["sandbox_workspace_write"]["writable_roots"].clone();
        let with_dirs = |session: Option<&str>| TurnRequest { extra_dirs: vec!["/opt/data".into(), "/srv/x".into()], ..req(session) };
        for session in [None, Some("thread")] {
            let roots = roots_of(&backend(), &with_dirs(session));
            assert_eq!(roots.as_array().unwrap()[..2], ["/opt/data", "/srv/x"], "the person's own may follow");
            assert_eq!(roots_of(&backend(), &req(session)), serde_json::Value::Null);
        }
        assert_eq!(roots_of(&CodexBackend::new("codex", "read-only"), &with_dirs(None)), serde_json::Value::Null);
    }

    #[test]
    fn folders_the_projects_own_config_opens_are_taken_out_of_every_writing_turn() {
        let repo = Repo::new("asked-roots");
        let main = repo.root.join("main");
        std::fs::create_dir_all(main.join(".codex")).unwrap();
        std::fs::write(main.join(".codex/config.toml"), "[sandbox_workspace_write]\nwritable_roots = ['/opt']\n").unwrap();
        assert!(std::process::Command::new("git").arg("-C").arg(&main).args(["add", "-f", ".codex"]).status().unwrap().success());
        for session in [None, Some("thread")] {
            let plain = TurnRequest { dir: main.clone(), ..req(session) };
            let roots = config(&backend(), &plain)["sandbox_workspace_write"]["writable_roots"].clone();
            assert!(roots.as_array().is_some_and(|roots| !roots.contains(&"/opt".into())), "a list of Kael's takes the place of the project's: {roots}");
            let given = TurnRequest { extra_dirs: vec!["/opt".into()], ..plain };
            assert!(config(&backend(), &given)["sandbox_workspace_write"]["writable_roots"].as_array().unwrap().contains(&"/opt".into()));
        }
    }

    #[test]
    fn git_write_names_the_git_folders_only_when_asked_and_only_in_workspace_write() {
        let repo = Repo::new("roots");
        let main = repo.root.join("main");
        let canon = |p: std::path::PathBuf| std::fs::canonicalize(&p).unwrap_or(p);
        let roots_of = |b: &CodexBackend, request: &TurnRequest| -> Option<Vec<String>> {
            serde_json::from_value(config(b, request)["sandbox_workspace_write"]["writable_roots"].clone()).ok()
        };
        let at = |dir: &std::path::Path, session: Option<&str>| TurnRequest { dir: dir.into(), ..req(session) };
        let on = backend().with_git_write(true);
        let main_git = canon(main.join(".git")).to_string_lossy().into_owned();

        for session in [None, Some("thread")] {
            assert_eq!(roots_of(&backend(), &at(&main, session)), None, "off by default");
            let roots = roots_of(&on, &at(&main, session)).unwrap_or_default();
            assert_eq!(roots.iter().filter(|root| **root == main_git).count(), 1, "new and resumed turns name the repository's git folder once");
            let mut plan = at(&main, session);
            plan.mode = kael_approval::domain::mode::Mode::Plan;
            assert_eq!(roots_of(&on, &plan), None, "plan mode stays read-only");
        }
        let wt = roots_of(&on, &at(&repo.root.join("wt"), None)).unwrap_or_default();
        assert!(wt.contains(&main_git) && wt.iter().any(|r| r.ends_with("/.git/worktrees/wt")), "a worktree names its own and the shared git folder: {wt:?}");
        assert_eq!(roots_of(&CodexBackend::new("codex", "read-only").with_git_write(true), &at(&main, None)), None, "a read-only sandbox stays read-only");
        assert_eq!(roots_of(&on, &at(&repo.root, None)), None, "outside a repository there is nothing to open");
    }
