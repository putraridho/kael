use crate::domain::event::without_calls;
use super::*;

#[test]
fn a_command_still_running_when_the_turn_ends_is_reported() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"c","name":"run_command","kind":"execute","rawInput":{"CommandLine":"npm test"}})));
    acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":"in_progress"})));
    acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"d","name":"run_command","kind":"execute","rawInput":{"CommandLine":"ls"}})));
    let early = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"d","status":"completed"})));
    assert_eq!(
        early,
        vec![Event::Call("d".into()), Event::ToolResult { ok: true, text: String::new(), exit: None }],
        "d completes immediately without stalling behind c"
    );
    let end = acp.parse(&json!({"id":5,"result":{"stopReason":"end_turn"}}));
    assert!(
        matches!(&end[..], [Event::Call(id), Event::ToolResult { ok: true, text: still, .. }, Event::Hint(h), _]
            if id == "c" && still.contains("still running") && h.contains("1 command was left running")),
        "the still-running command's row is closed at end_turn: {end:?}"
    );
}

#[test]
fn a_call_announced_by_name_alone_gets_its_row_when_its_command_arrives() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    let first = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"c","name":"run_command","kind":"execute","status":"pending"})));
    assert!(first.is_empty(), "no row from the name alone: {first:?}");
    let later = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"c","rawInput":{"CommandLine":"cargo test -q"}})));
    assert_eq!(later, vec![Event::Call("c".into()), Event::Tool("Bash cargo test -q".into())]);
    let again = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":"completed"})));
    assert_eq!(again, vec![Event::Call("c".into()), Event::ToolResult { ok: true, text: String::new(), exit: None }], "one row per call, then its result");
    acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"d","name":"manage_task"})));
    let ended = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"d","status":"completed"})));
    assert_eq!(
        ended,
        vec![
            Event::Call("d".into()),
            Event::Tool("manage_task".into()),
            Event::Call("d".into()),
            Event::ToolResult { ok: true, text: String::new(), exit: None },
        ]
    );
    let file = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"e","name":"view_file","rawInput":{"AbsolutePath":"/p/a.rs"}})));
    assert_eq!(file, vec![Event::Call("e".into()), Event::Tool("view_file /p/a.rs".into())]);
}

#[test]
fn an_edit_announced_by_its_title_gets_its_file_from_locations_and_all_its_diffs() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    let first = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"e","title":"Edit","kind":"edit","status":"pending"})));
    assert!(first.is_empty(), "no row until the edit names its file: {first:?}");
    let located = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"e","locations":[{"path":"/w/src/a.rs","line":3}]})));
    assert_eq!(located, vec![Event::Call("e".into()), Event::Tool("Edit /w/src/a.rs".into())]);
    let done = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"e","status":"completed",
        "content":[
            {"type":"diff","path":"/w/src/a.rs","oldText":"keep\nold","newText":"keep\nnew\nmore"},
            {"type":"diff","path":"/w/src/b.rs","oldText":"x","newText":"y"}
        ]})));
    assert_eq!(
        done,
        vec![
            Event::Call("e".into()),
            Event::Edit { path: "/w/src/a.rs".into(), removed: vec!["old".into()], added: vec!["new".into(), "more".into()] },
            Event::Call("e".into()),
            Event::Edit { path: "/w/src/b.rs".into(), removed: vec!["x".into()], added: vec!["y".into()] },
            Event::Call("e".into()),
            Event::ToolResult { ok: true, text: String::new(), exit: None },
        ]
    );
}

#[test]
fn an_edit_whose_diff_comes_first_is_named_by_the_diff() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    let row = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"e","title":"Edit","kind":"edit",
        "content":[{"type":"diff","path":"/w/b.rs","oldText":null,"newText":"x"}]})));
    assert_eq!(row, vec![Event::Call("e".into()), Event::Tool("Edit /w/b.rs".into())]);
}

#[test]
fn parallel_tool_results_are_emitted_with_their_call_id_without_stalling() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"a","title":"Edit","kind":"edit","locations":[{"path":"/w/a.rs"}]})));
    acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"b","title":"Edit","kind":"edit","locations":[{"path":"/w/b.rs"}]})));
    let early = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"b","status":"completed",
        "content":[{"type":"diff","path":"/w/b.rs","oldText":"x","newText":"y"}]})));
    assert_eq!(
        early,
        vec![
            Event::Call("b".into()),
            Event::Edit { path: "/w/b.rs".into(), removed: vec!["x".into()], added: vec!["y".into()] },
            Event::Call("b".into()),
            Event::ToolResult { ok: true, text: String::new(), exit: None },
        ],
        "b does not stall behind a"
    );
    let slow = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"a","status":"failed",
        "content":[{"type":"content","content":{"type":"text","text":"old string not found"}}]})));
    assert_eq!(
        slow,
        vec![
            Event::Call("a".into()),
            Event::ToolResult { ok: false, text: "old string not found".into(), exit: None },
        ],
    );
}

#[test]
fn a_finished_call_reports_what_it_returned_and_its_exit_code() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"c","name":"run_command","kind":"execute","rawInput":{"CommandLine":"cargo test"}})));
    let done = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":"completed",
        "content":[{"type":"content","content":{"type":"text","text":"test a ... FAILED"}},{"type":"content","content":{"type":"text","text":"1 failed"}}],
        "rawOutput":{"exitCode":101}}))));
    assert_eq!(done, vec![Event::ToolResult { ok: true, text: "test a ... FAILED\n1 failed".into(), exit: Some(101) }]);
    acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"d","name":"grep_search","rawInput":{"Query":"fn main"}})));
    let raw = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"d","status":"completed","rawOutput":{"output":"src/main.rs:1"}}))));
    assert_eq!(raw, vec![Event::ToolResult { ok: true, text: "src/main.rs:1".into(), exit: None }], "raw output when there is no content");
}

#[test]
fn thinking_streamed_in_pieces_reaches_the_screen_as_one_block_before_what_follows() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    for piece in ["Look at ", "the tests first."] {
        let none = acp.parse(&update(json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":piece}})));
        assert!(none.is_empty(), "{none:?}");
    }
    let row = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"c","name":"run_command","rawInput":{"CommandLine":"ls"}}))));
    assert_eq!(row, vec![Event::Thinking("Look at the tests first.".into()), Event::Tool("Bash ls".into())]);
    acp.parse(&update(json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"Done."}})));
    let line = r#"{"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"All good."}}}}"#;
    assert_eq!(acp.parse_line(line), vec![Event::Thinking("Done.".into()), Event::TextDelta("All good.".into())]);
    acp.parse(&update(json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"never answered"}})));
    let end = without_calls(acp.parse(&json!({"id":5,"result":{"stopReason":"end_turn"}})));
    assert!(matches!(&end[..], [Event::Thinking(t), Event::ToolResult { .. }, Event::Text(piece), Event::Finished(f)] if t == "never answered" && piece == "All good." && f.text == "All good."), "{end:?}");
}

#[test]
fn a_diff_leaves_out_shared_lines_as_a_line_by_line_scan_would() {
    use super::super::tool_row::tool_row_diff;
    let scan = |side: &str, other: &str| -> Vec<String> {
        let other: Vec<&str> = other.lines().collect();
        side.lines().filter(|l| !other.contains(l)).map(String::from).collect()
    };
    let texts = ["", "a", "a\nb\nb\nc", "b\na\n\nb\nd\n", "x\r\ny\nx", "c\nc\na", "\n\n\nz"];
    for old in texts {
        for new in texts {
            let call = json!({"content":[{"type":"diff","path":"/p","oldText":old,"newText":new}]});
            let (_, removed, added) = tool_row_diff(&call).unwrap();
            assert_eq!((removed, added), (scan(old, new), scan(new, old)), "{old:?} -> {new:?}");
        }
    }
}

#[test]
fn an_answer_chunk_reads_the_same_from_a_line_as_from_its_value() {
    let lines = [
        r#"{"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"plain "}}}}"#,
        r#"{"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"esc\n\"q\" é"}}}}"#,
        r#"{"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":""}}}}"#,
        r#"{"method":"session/update","params":{"sessionId":"other","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"elsewhere"}}}}"#,
        r#"{"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"image","data":"x"}}}}"#,
        r#"{"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":7}}}}"#,
        r#"{"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"a","text":"dup"}}}}"#,
        r#"{"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"hmm"}}}}"#,
        r#"{"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"c","name":"run_command","rawInput":{"CommandLine":"ls"}}}}"#,
        r#"{"method":"other/thing","id":9,"params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"no"}}}}"#,
        r#"["session/update",["s",["agent_message_chunk",["text","as arrays"]]]]"#,
        r#"{"method":"session/update","params":{"sessionId":"s","update":["agent_message_chunk",{"type":"text","text":"array"}]}}"#,
        r#"not json"#,
    ];
    let (mut by_line, mut by_value) = (Acp::default(), Acp::default());
    setup(&mut by_line, Mode::Auto, None);
    setup(&mut by_value, Mode::Auto, None);
    for line in lines {
        let from_value = serde_json::from_str::<Value>(line).map(|ev| by_value.parse(&ev)).unwrap_or_default();
        assert_eq!(by_line.parse_line(line), from_value, "{line}");
        assert_eq!(by_line.drain(), by_value.drain(), "{line}");
    }
    assert_eq!(by_line.parse_line(r#"{"id":5,"result":{"stopReason":"end_turn"}}"#), by_value.parse(&json!({"id":5,"result":{"stopReason":"end_turn"}})));
}

#[test]
fn what_the_agent_says_before_a_tool_call_is_a_piece_of_its_own() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    for text in ["I'll check ", "the news first."] {
        acp.parse(&update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}})));
    }
    let row = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"c","name":"run_command","rawInput":{"CommandLine":"ls"}}))));
    assert_eq!(row, vec![Event::Text("I'll check the news first.".into()), Event::Tool("Bash ls".into())]);
    acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":"completed","rawOutput":{"output":"a"}})));
    acp.parse(&update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Here is the digest."}})));
    let end = acp.parse(&json!({"id":5,"result":{"stopReason":"end_turn"}}));
    assert!(
        matches!(&end[..], [Event::Text(piece), Event::Finished(f)] if piece == "Here is the digest." && f.text.ends_with("Here is the digest.")),
        "the last piece is its own and the answer keeps every piece: {end:?}"
    );
}

#[test]
fn a_call_to_a_connected_tool_names_its_server_and_tool() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    let row = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"m","name":"call_mcp_tool",
        "rawInput":{"ServerName":"linear","ToolName":"list_issues","Arguments":{"assignee":"me","limit":250}}}))));
    assert_eq!(row, vec![Event::Tool("call_mcp_tool linear list_issues".into())]);
    let bare = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"n","name":"call_mcp_tool","rawInput":{"Arguments":{}}}))));
    assert_eq!(bare, vec![Event::Tool("call_mcp_tool".into())], "no server named: the name alone, as before");
}

#[test]
fn a_delegate_call_carries_its_part_or_brief_and_never_renders_blank() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    let direct = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"d1","name":"mcp__kael__delegate",
        "rawInput":{"brief":"audit crates/tui for UX issues","read_only":true}}))));
    assert_eq!(direct, vec![Event::Tool("mcp__kael__delegate audit crates/tui for UX issues".into())]);
    let connected = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"d2","name":"call_mcp_tool",
        "rawInput":{"ServerName":"kael","ToolName":"delegate","Arguments":{"part":"tui audit","brief":"audit crates/tui"}}}))));
    assert_eq!(connected, vec![Event::Tool("delegate tui audit".into())]);
    let merge = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"d3","name":"mcp__kael__merge",
        "rawInput":{"worker_id":"w1-2"}}))));
    assert_eq!(merge, vec![Event::Tool("mcp__kael__merge w1-2".into())]);
    let subagent = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"d4","name":"invoke_subagent",
        "rawInput":{"Role":"TUI & UX Auditor","Prompt":"audit tui","TypeName":"research"}}))));
    assert_eq!(
        subagent,
        vec![Event::SubAgent(crate::domain::event::SubAgentStep {
            agent_id: "d4".into(),
            nickname: Some("TUI & UX Auditor".into()),
            model: None,
            prompt: Some("audit tui".into()),
            kind: crate::domain::event::SubAgentKind::Spawned,
        })]
    );
    let running = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"d4","status":"completed",
        "rawOutput":{"output":"Created the following subagent: {\"conversationId\":\"c1\"}"}}))));
    assert_eq!(
        running,
        vec![Event::SubAgent(crate::domain::event::SubAgentStep {
            agent_id: "d4".into(),
            nickname: Some("TUI & UX Auditor".into()),
            model: None,
            prompt: None,
            kind: crate::domain::event::SubAgentKind::Running,
        })]
    );

    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"m1","name":"manage_subagents","rawInput":{"Action":"list"}})));
    let reconciled = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"m1","status":"completed",
        "rawOutput":{"output":"You have 1 active subagent(s):\n[{\"conversationId\":\"c1\",\"state\":\"idle\"}]"}}))));
    assert!(
        reconciled.iter().any(|e| matches!(
            e,
            Event::SubAgent(crate::domain::event::SubAgentStep {
                agent_id,
                kind: crate::domain::event::SubAgentKind::Done { .. },
                ..
            }) if agent_id == "d4"
        )),
        "manage_subagents list with idle state must mark running subagent done: {reconciled:?}"
    );

    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"d5","name":"invoke_subagent",
        "rawInput":{"Role":"Final Auditor","Prompt":"check","TypeName":"research"}})));
    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"d5","status":"completed",
        "rawOutput":{"output":"{\"conversationId\":\"c2\"}"}})));
    let ended = acp.results_in_order(true);
    assert!(
        ended.iter().any(|e| matches!(
            e,
            Event::SubAgent(crate::domain::event::SubAgentStep {
                agent_id,
                kind: crate::domain::event::SubAgentKind::Done { .. },
                ..
            }) if agent_id == "d5"
        )),
        "turn end must settle remaining running subagents to done: {ended:?}"
    );
}

#[test]
fn sub_agent_reconciliation_handles_malformed_braces_failed_manage_and_cancelled_turns() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"s1","name":"invoke_subagent",
        "rawInput":{"Role":"Brace Tester","Prompt":"p","TypeName":"research"}})));
    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"s1","status":"completed",
        "rawOutput":{"output":"} stray brace then {\"conversationId\":\"cid-1\"} and trailing {"}})));

    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"m_fail","name":"manage_subagents",
        "rawInput":{"Action":"kill_all"}})));
    let failed_kill = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"m_fail","status":"failed",
        "rawOutput":{"output":"permission denied"}}))));
    assert!(
        !failed_kill.iter().any(|e| matches!(e, Event::SubAgent(_))),
        "failed manage_subagents kill_all must not mark subagent stopped: {failed_kill:?}"
    );

    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"m_list","name":"manage_subagents",
        "rawInput":{"action":"LIST"}})));
    let listed = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"m_list","status":"completed",
        "rawOutput":{"output":"Active [1]: [{\"conversationId\":\"cid-1\",\"state\":\"killed\"}] ]"}}))));
    assert!(
        listed.iter().any(|e| matches!(
            e,
            Event::SubAgent(crate::domain::event::SubAgentStep {
                agent_id,
                kind: crate::domain::event::SubAgentKind::Stopped { .. },
                ..
            }) if agent_id == "s1"
        )),
        "list with prose brackets and killed state must emit Stopped: {listed:?}"
    );

    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"s2","name":"invoke_subagent",
        "rawInput":{"Role":"Kill Target","Prompt":"p","TypeName":"research"}})));
    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"s2","status":"completed",
        "rawOutput":{"output":"{\"conversationId\":\"cid-2\"}"}})));
    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"m_kill","name":"manage_subagents",
        "rawInput":{"action":"kill","conversationIds":["cid-2"]}})));
    let killed = without_calls(acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"m_kill","status":"completed"}))));
    assert!(
        killed.iter().any(|e| matches!(
            e,
            Event::SubAgent(crate::domain::event::SubAgentStep {
                agent_id,
                kind: crate::domain::event::SubAgentKind::Stopped { .. },
                ..
            }) if agent_id == "s2"
        )),
        "lowercase conversationIds kill must emit Stopped: {killed:?}"
    );

    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"s3","name":"invoke_subagent",
        "rawInput":{"Role":"Pending Spawn","Prompt":"p","TypeName":"research"}})));
    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"s4","name":"invoke_subagent",
        "rawInput":{"Role":"Running On Cancel","Prompt":"p","TypeName":"research"}})));
    let _ = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":"s4","status":"completed",
        "rawOutput":{"output":"{\"conversationId\":\"cid-4\"}"}})));
    let cancelled = acp.parse(&json!({"id":5,"result":{"stopReason":"cancelled"}}));
    assert!(
        cancelled.iter().any(|e| matches!(e, Event::SubAgent(s) if s.agent_id == "s3" && matches!(s.kind, crate::domain::event::SubAgentKind::Stopped { .. }))),
        "awaiting invoke_subagent must settle to Stopped on cancelled turn: {cancelled:?}"
    );
    assert!(
        cancelled.iter().any(|e| matches!(e, Event::SubAgent(s) if s.agent_id == "s4" && matches!(s.kind, crate::domain::event::SubAgentKind::Stopped { .. }))),
        "running subagent must settle to Stopped on cancelled turn: {cancelled:?}"
    );
}
