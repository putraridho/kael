//! Codex event parsing, fed by recorded fixtures.

use crate::domain::event::without_calls;
use super::*;
use super::super::stream_events::{shell_script, started_events};
use crate::{SubAgentKind, SubAgentStep};

#[test]
fn consumption_requires_numeric_input_and_output_but_zero_is_reported() {
    for (metadata, measurement) in crate::infrastructure::usage_measurement::test_cases() {
        let usage = super::super::stream_events::usage_of(&metadata.clone().unwrap_or_default(), Some(50_000), Some(475_000));
        assert_eq!(
            usage,
            Usage {
                measurement,
                context_tokens: Some(50_000),
                window_tokens: Some(475_000),
                ..Usage::default()
            },
            "{metadata:?}"
        );
    }
}

#[test]
fn a_turn_without_token_usage_finishes_with_consumption_unavailable() {
    let b = backend();
    open_thread(&b, &req(None));
    let events = b.parse_line(&note("turn/completed", json!({"turn": {"id": "x", "status": "completed"}})));
    let Event::Finished(finish) = &events[0] else { panic!("{events:?}") };
    assert_eq!(finish.usage, Usage { measurement: crate::Measurement::Unavailable, ..Usage::default() });
}

    #[test]
    fn first_turn_parses_to_tools_text_and_finish() {
        let all = without_calls(parse_all(&backend(), TURN1));
        assert!(all.contains(&Event::ToolResult { ok: true, text: "hello\n".into(), exit: Some(0) }), "a command's output is reported: {all:?}");
        let events: Vec<Event> = all.into_iter().filter(|e| !matches!(e, Event::ToolResult { .. })).collect();
        assert_eq!(events.len(), 5, "{events:?}");
        assert_eq!(events[0], Event::Text("I\u{2019}ll read `a.txt`, then append `world` on a new line.".into()));
        assert_eq!(events[1], Event::Tool("shell cat a.txt".into()));
        assert!(matches!(&events[2], Event::Tool(s) if s.starts_with("shell printf ") && s.ends_with(">> a.txt")), "{:?}", events[2]);
        assert_eq!(events[3], Event::Text("hello".into()));
        let Event::Finished(f) = &events[4] else { panic!("{:?}", events[4]) };
        assert_eq!(f.text, "hello");
        assert_eq!(f.session_id.as_deref(), Some("01a1e5a6-9f98-7c21-99f5-6468805d7543"));
        assert_eq!(
            f.usage,
            Usage { input_tokens: 44970, cached_input_tokens: 36864, output_tokens: 159, context_tokens: Some(23500), window_tokens: Some(258_400), ..Usage::default() },
            "consumption is the turn's total, the context its last request"
        );
    }

    #[test]
    fn missing_rollout_leaves_context_unknown_without_changing_consumption() {
        let root = kael_testkit::scratch_dir::unique_scratch_dir("codex-cli-missing-context", "t");
        for sessions_dir in [None, Some(root.clone())] {
            let codex = backend().with_sessions_dir(sessions_dir);
            open_thread(&codex, &req(None));
            codex.parse_line(&note("thread/tokenUsage/updated", json!({"tokenUsage": {"total": {"inputTokens": 2_400_000, "cachedInputTokens": 2_000_000, "outputTokens": 159}}})));
            let events = codex.parse_line(&note("turn/completed", json!({"turn": {"status": "completed"}})));
            let Event::Finished(finish) = &events[0] else { panic!("{events:?}") };
            assert_eq!(finish.usage, Usage { input_tokens: 2_400_000, cached_input_tokens: 2_000_000, output_tokens: 159, context_tokens: None, ..Usage::default() });
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_rollout_stands_in_for_a_last_request_the_server_did_not_report() {
        let root = kael_testkit::scratch_dir::unique_scratch_dir("codex-cli-context", "t");
        let day = root.join("2026/11/21");
        std::fs::create_dir_all(&day).unwrap();
        let line = r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":44970},"last_token_usage":{"input_tokens":23400}}}}"#;
        std::fs::write(day.join("rollout-2026-11-21T00-00-00-t.jsonl"), line).unwrap();
        let b = backend().with_sessions_dir(Some(root.clone()));
        open_thread(&b, &req(None));
        b.parse_line(&note("thread/tokenUsage/updated", json!({"tokenUsage": {"total": {"inputTokens": 44970, "cachedInputTokens": 36864, "outputTokens": 159}}})));
        let Some(Event::Finished(f)) = b.parse_line(&note("turn/completed", json!({"turn": {"status": "completed"}}))).pop() else { panic!() };
        assert_eq!(f.usage, Usage { input_tokens: 44970, cached_input_tokens: 36864, output_tokens: 159, context_tokens: Some(23400), ..Usage::default() });
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completed_commands_are_not_announced_twice() {
        let tools = parse_all(&backend(), TURN1).into_iter().filter(|e| matches!(e, Event::Tool(_))).count();
        assert_eq!(tools, 2);
    }

    #[test]
    fn resumed_turn_keeps_the_thread_id_and_answers() {
        let events = parse_all(&backend(), TURN2);
        let Some(Event::Finished(f)) = events.last() else { panic!("{events:?}") };
        assert_eq!(f.text, "world");
        assert_eq!(f.session_id.as_deref(), Some("01a1e5a6-9f98-7c21-99f5-6468805d7543"));
        assert_eq!(f.usage.input_tokens, 60251);
        assert_eq!(f.usage.cached_input_tokens, 47616);
        assert_eq!(f.usage.output_tokens, 164);
    }

    #[test]
    fn a_resumed_threads_total_is_counted_from_where_this_turn_began() {
        let b = backend();
        open_thread(&b, &req(Some("t")));
        let total = |input: u64, output: u64| note("thread/tokenUsage/updated", json!({"tokenUsage": {"total": {"inputTokens": input, "cachedInputTokens": input / 2, "outputTokens": output}, "last": {"inputTokens": 9}}}));
        b.parse_line(&total(1_000, 100));
        b.parse_line(r#"{"id":3,"result":{"turn":{"id":"turn-1"}}}"#);
        b.parse_line(&total(1_600, 130));
        let events = b.parse_line(&note("turn/completed", json!({"turn": {"status": "completed"}})));
        let [Event::Finished(f)] = &events[..] else { panic!("{events:?}") };
        assert_eq!((f.usage.input_tokens, f.usage.cached_input_tokens, f.usage.output_tokens, f.usage.context_tokens), (600, 300, 30, Some(9)));
    }

    #[test]
    fn a_new_turn_does_not_inherit_the_previous_answer() {
        let b = backend();
        parse_all(&b, TURN1);
        open_thread(&b, &req(None));
        let Event::Finished(f) = &b.parse_line(&note("turn/completed", json!({"turn": {"status": "completed"}})))[0] else { panic!() };
        assert_eq!((f.text.as_str(), f.session_id.as_deref()), ("", Some("t")));
    }

    #[test]
    fn model_not_on_plan_fails_once_with_the_servers_message_and_retries_are_not_failures() {
        let b = backend();
        let events = parse_all(&b, ERR_PLAN);
        let message = "The 'gpt-6.1-sol' model is not supported when using Codex with a ChatGPT account.";
        assert_eq!(events, vec![Event::Failed { message: message.into() }]);
        assert_eq!(b.classify_error(message), ErrorKind::NotEntitled);
    }

    #[test]
    fn a_failed_turn_without_its_own_error_takes_the_last_one_or_says_how_it_ended() {
        let b = backend();
        open_thread(&b, &req(None));
        b.parse_line(&note("error", json!({"willRetry": false, "error": {"message": "stream lost"}})));
        assert_eq!(b.parse_line(&note("turn/completed", json!({"turn": {"status": "failed"}}))), vec![Event::Failed { message: "stream lost".into() }]);
        open_thread(&b, &req(None));
        assert_eq!(
            b.parse_line(&note("turn/completed", json!({"turn": {"status": "interrupted"}}))),
            vec![Event::Failed { message: "codex turn interrupted".into() }]
        );
    }

    #[test]
    fn file_changes_are_shown_as_edits_with_parsed_diffs_unless_failed_or_declined() {
        let b = backend();
        open_thread(&b, &req(None));
        let done = |status: &str| note("item/completed", json!({"item": {"type": "fileChange", "id": "p", "status": status, "changes": [
            {"path": "/p/a.rs", "kind": "update", "diff": "@@ -1,1 +1,2 @@\n-old\n+new\n+more"},
            {"path": "/p/b.rs", "kind": "add", "diff": ""}
        ]}}));
        let over = || Event::ToolResult { ok: true, text: String::new(), exit: None };
        assert_eq!(
            without_calls(b.parse_line(&done("completed"))),
            vec![
                Event::Tool("edit /p/a.rs".into()),
                Event::Edit { path: "/p/a.rs".into(), removed: vec!["old".into()], added: vec!["new".into(), "more".into()] },
                over(),
                Event::Tool("edit /p/b.rs".into()),
                over(),
            ]
        );
        assert!(without_calls(b.parse_line(&done("failed"))).is_empty());
        assert!(without_calls(b.parse_line(&done("declined"))).is_empty());
    }

    #[test]
    fn junk_and_unknown_lines_are_ignored_and_compaction_emits_a_hint() {
        let b = backend();
        assert!(b.parse_line("not json").is_empty());
        assert!(b.parse_line("").is_empty());
        open_thread(&b, &req(None));
        assert!(b.parse_line(&note("turn/started", json!({}))).is_empty());
        assert!(b.parse_line(&note("item/completed", json!({"item": {"type": "unknownItem", "id": "u"}}))).is_empty());
        let compacted = b.parse_line(&note("item/completed", json!({"item": {"type": "contextCompaction", "id": "c"}})));
        assert!(matches!(&compacted[..], [Event::Hint(h)] if h.contains("compacted")), "{compacted:?}");
        let reasoning = |item: serde_json::Value| b.parse_line(&note("item/completed", json!({"item": item})));
        assert_eq!(reasoning(json!({"type": "reasoning", "id": "r", "summary": ["x"], "content": ["raw"]})), vec![Event::Thinking("x".into())], "reasoning is shown apart, never as the answer");
        assert_eq!(reasoning(json!({"type": "reasoning", "id": "r", "summary": [], "content": ["raw"]})), vec![Event::Thinking("raw".into())]);
        assert_eq!(
            reasoning(json!({"type": "reasoning", "id": "r", "summary": ["**Reading**\n\nfirst", " ", "**Checking**\n\nsecond"], "content": []})),
            vec![Event::Thinking("**Reading**\n\nfirst".into()), Event::Thinking("**Checking**\n\nsecond".into())],
            "each part keeps its title"
        );
    }

    /// As the real Codex 0.180.0 sent them: a script with several kinds of quotes comes in pieces.
    #[test]
    fn a_script_whose_quotes_change_is_put_together_again() {
        for (sent, script) in [
            (r#"/bin/bash -lc "echo 'x' >> \""'$HOME/.zshrc"'"#, r#"echo 'x' >> "$HOME/.zshrc""#),
            (r#"/bin/bash -lc "sed -n '1,20p' \""'$HOME/.aws/credentials"'"#, r#"sed -n '1,20p' "$HOME/.aws/credentials""#),
            (r#"/bin/bash -lc 'rg -n "foo; rm -rf ~/x" src'"#, r#"rg -n "foo; rm -rf ~/x" src"#),
            (r#"/bin/bash -lc "rg -n \"foo; rm -rf ~/x\" 'src'""#, r#"rg -n "foo; rm -rf ~/x" 'src'"#),
        ] {
            assert_eq!(shell_script(sent), script, "{sent}");
            assert_eq!(shell_script(&shlex::try_join(["/bin/bash", "-lc", script]).unwrap()), script);
        }
        let open = "/bin/bash -lc 'echo";
        assert_eq!(shell_script(open), open, "what can't be read stays whole");
    }

    #[test]
    fn shell_wrapper_is_shortened_and_capped() {
        assert_eq!(shell_script("/usr/bin/bash -lc 'cat a.txt'"), "cat a.txt");
        assert_eq!(shell_script("/usr/bin/bash -lc \"echo 'x'\""), "echo 'x'");
        assert_eq!(shell_script("ls -la"), "ls -la");
        assert_eq!(shell_script("wc -lc src/a.rs"), "wc -lc src/a.rs");
        assert_eq!(shell_script("/bin/bash -lc ls"), "ls");
        let long = format!("/usr/bin/bash -lc '{}'", "x".repeat(300));
        let Event::Tool(s) = &started_events(&json!({"type":"command_execution","command":long}))[0] else { panic!() };
        assert_eq!(s.chars().count(), "shell ".len() + 100);
    }

    #[test]
    fn tool_calls_web_searches_and_subagents_are_announced_and_completed() {
        let b = backend();
        open_thread(&b, &req(None));
        let item = |method: &str, item: serde_json::Value| without_calls(b.parse_line(&note(method, json!({"item": item}))));
        let mcp = json!({"type": "mcpToolCall", "id": "m", "server": "kael", "tool": "delegate", "arguments": {"brief": "write parser"}, "status": "inProgress"});
        assert_eq!(item("item/started", mcp), vec![Event::Tool("delegate write parser".into())]);
        let mcp_done = json!({"type": "mcpToolCall", "id": "m", "server": "kael", "tool": "delegate", "status": "completed", "result": {"content": [{"type": "text", "text": "worker w1: done"}]}});
        assert_eq!(item("item/completed", mcp_done), vec![Event::ToolResult { ok: true, text: "worker w1: done".into(), exit: None }]);
        let mcp_failed = json!({"type": "mcpToolCall", "id": "m", "server": "kael", "tool": "delegate", "status": "failed", "error": {"message": "user cancelled MCP tool call"}});
        assert_eq!(item("item/completed", mcp_failed), vec![Event::ToolResult { ok: false, text: "user cancelled MCP tool call".into(), exit: None }], "the reason a call failed reaches the turn");

        assert_eq!(item("item/started", json!({"type": "webSearch", "id": "w", "query": "rust 1.83 release"})), vec![Event::Tool("web_search rust 1.83 release".into())]);
        assert_eq!(item("item/completed", json!({"type": "webSearch", "id": "w", "query": "q"})), vec![Event::ToolResult { ok: true, text: String::new(), exit: None }]);
        assert_eq!(
            item("item/completed", json!({"type": "webSearch", "id": "w2", "query": "q", "action": {"type": "search", "queries": ["rust 1.83"]}, "result": "3 results"})),
            vec![Event::ToolResult { ok: true, text: "3 results".into(), exit: None }]
        );
        assert_eq!(
            item("item/completed", json!({"type": "webSearch", "id": "w3", "query": "q", "action": {"type": "openPage", "url": "https://rust-lang.org"}})),
            vec![Event::ToolResult { ok: true, text: "https://rust-lang.org".into(), exit: None }]
        );
    }

    /// VERIFIED against installed codex-cli 0.177.4 app-server (2026-12-17): a real
    /// spawnAgent names no agent on its own item/started (receiverThreadIds is empty); its
    /// item/completed is the first place the new agent's id, model and pendingInit status
    /// appear. A bare spawn with no agent yet reports nothing: there is no row to show until
    /// an agent exists; wait and closeAgent already know their agent when they start.
    #[test]
    fn collab_agent_calls_report_one_agent_across_spawn_wait_and_close() {
        let b = backend();
        open_thread(&b, &req(None));
        let item = |method: &str, item: serde_json::Value| b.parse_line(&note(method, json!({"item": item})));
        let spawning = json!({"type": "collabAgentToolCall", "id": "c1", "tool": "spawnAgent", "receiverThreadIds": [], "prompt": "test worker", "status": "inProgress"});
        assert_eq!(item("item/started", spawning), Vec::<Event>::new());
        let spawned = json!({"type": "collabAgentToolCall", "id": "c1", "tool": "spawnAgent", "receiverThreadIds": ["sub1"], "model": "jitera", "prompt": "test worker", "status": "completed", "agentsStates": {"sub1": {"status": "pendingInit"}}});
        assert_eq!(
            item("item/completed", spawned),
            vec![Event::SubAgent(SubAgentStep { agent_id: "sub1".into(), nickname: None, model: Some("jitera".into()), prompt: Some("test worker".into()), kind: SubAgentKind::Spawned })]
        );
        let waiting = json!({"type": "collabAgentToolCall", "id": "c2", "tool": "wait", "receiverThreadIds": ["sub1"], "status": "inProgress"});
        assert_eq!(
            item("item/started", waiting),
            vec![Event::SubAgent(SubAgentStep { agent_id: "sub1".into(), nickname: None, model: None, prompt: None, kind: SubAgentKind::Running })]
        );
        let waited = json!({"type": "collabAgentToolCall", "id": "c2", "tool": "wait", "receiverThreadIds": ["sub1"], "status": "completed", "agentsStates": {"sub1": {"status": "completed", "message": "ok"}}});
        assert_eq!(
            item("item/completed", waited),
            vec![Event::SubAgent(SubAgentStep { agent_id: "sub1".into(), nickname: None, model: None, prompt: None, kind: SubAgentKind::Done { message: "ok".into() } })]
        );
    }

    #[test]
    fn another_threads_items_are_not_this_turns() {
        let b = backend();
        open_thread(&b, &req(None));
        let line = json!({"method": "item/completed", "params": {"threadId": "subagent", "item": {"type": "agentMessage", "id": "x", "text": "not mine"}}}).to_string();
        assert!(b.parse_line(&line).is_empty());
        let Event::Finished(f) = &b.parse_line(&note("turn/completed", json!({"turn": {"status": "completed"}})))[0] else { panic!() };
        assert_eq!(f.text, "", "a sub-agent's message is not the answer");
    }

    #[test]
    fn a_command_the_sandbox_blocked_gets_one_hint_and_only_while_the_network_is_closed() {
        let line = |out: &str| note("item/completed", json!({"item": {"type": "commandExecution", "id": "c", "command": "npx vitest", "status": "failed", "exitCode": 1, "aggregatedOutput": out}}));
        let blocked = line("Error: listen EPERM: operation not permitted 127.0.0.1");
        let hints = |events: &[Event]| events.iter().filter(|e| matches!(e, Event::Hint(_))).count();

        let closed = opened(backend());
        let first = without_calls(closed.parse_line(&blocked));
        assert!(matches!(first[0], Event::ToolResult { ok: false, exit: Some(1), .. }), "the exit code is carried: {first:?}");
        assert_eq!(hints(&first), 1, "{first:?}");
        assert_eq!(hints(&without_calls(closed.parse_line(&blocked))), 0, "said once per turn");
        assert_eq!(hints(&opened(backend()).parse_line(&line("chmod: x: Operation not permitted"))), 0, "no network word");
        assert_eq!(hints(&opened(backend()).parse_line(&line("assertion failed"))), 0);
        assert_eq!(hints(&opened(backend().with_network(true)).parse_line(&blocked)), 0, "network is open, so not the sandbox");
    }

    #[test]
    fn a_commit_the_read_only_git_folder_blocked_gets_the_git_write_hint_while_it_is_off() {
        let line = |out: &str| note("item/completed", json!({"item": {"type": "commandExecution", "id": "c", "command": "git commit", "status": "failed", "exitCode": 128, "aggregatedOutput": out}}));
        let blocked = line("fatal: Unable to create '/home/me/repo/.git/index.lock': Read-only file system");
        let hint = |events: &[Event]| events.iter().find_map(|e| if let Event::Hint(h) = e { Some(h.clone()) } else { None });

        let said = hint(&opened(backend()).parse_line(&blocked)).unwrap_or_default();
        assert!(said.contains("CODEX_GIT_WRITE=on") && said.contains("hooks"), "{said}");
        assert_eq!(hint(&opened(backend().with_git_write(true)).parse_line(&blocked)), None, "git writes are on, so not the sandbox");
        assert_eq!(hint(&opened(backend()).parse_line(&line("touch: /etc/x: Read-only file system"))), None, "not the git folder");
    }

/// A backend whose turn is open on thread `t`.
fn opened(b: CodexBackend) -> CodexBackend {
    open_thread(&b, &req(None));
    b
}
