//! Stream parsing: recorded turns, deltas, tool results, thinking, errors.

use crate::domain::event::without_calls;
use super::*;
use crate::infrastructure::claude::claude_cli::tool_summary::tool_summary;
use crate::Usage;

#[test]
fn consumption_requires_numeric_input_and_output_but_zero_is_reported() {
    for provider in [ProviderId::Claude, ProviderId::DeepSeek] {
        for (metadata, measurement) in crate::infrastructure::usage_measurement::test_cases() {
            let cli = ClaudeBackend { provider, ..backend() };
            let mut line = json!({"type":"result","result":"ok"});
            if let Some(metadata) = metadata {
                line["usage"] = metadata;
            }
            let events = cli.parse_line(&line.to_string());
            let Event::Finished(finish) = &events[0] else { panic!("{events:?}") };
            assert_eq!(finish.usage, Usage { measurement, ..Usage::default() }, "{provider:?}: {line}");
        }
    }
}

#[test]
fn recorded_turn_parses_to_tool_plan_text_finish() {
    let all = without_calls(parse_all(&backend()));
    assert!(all.contains(&Event::ToolResult { ok: true, text: "1\thello\n2\t\n3\tworld\n4\t".into(), exit: None }), "{all:?}");
    let events: Vec<Event> = all.into_iter().filter(|e| !matches!(e, Event::ToolResult { .. })).collect();
    assert_eq!(events.len(), 4, "{events:?}");
    assert!(matches!(&events[0], Event::Tool(s) if s.starts_with("Read ") && s.ends_with("/spike/a.txt")));
    assert!(matches!(&events[1], Event::Plan(p)
        if p.window == "seven_day" && (p.utilization - 0.29).abs() < 1e-9 && p.resets_at == Some(1795114800)));
    let Event::Plan(p) = &events[1] else { panic!("{:?}", events[1]) };
    let other = p.other.as_ref().unwrap();
    assert_eq!(other.window, "five_hour");
    assert!((other.utilization - 0.05).abs() < 1e-9);
    assert_eq!(other.resets_at, Some(1794870000));
    assert_eq!(events[2], Event::Text("hello".into()));
    let Event::Finished(f) = &events[3] else { panic!("{:?}", events[3]) };
    assert_eq!(f.text, "hello");
    assert_eq!(f.session_id.as_deref(), Some("03ede922-7bce-402e-b690-5271724d91f6"));
    assert_eq!(
        f.usage,
        Usage { input_tokens: 49728, cached_input_tokens: 35536, output_tokens: 85, context_tokens: Some(24914),
        cache_written_tokens: Some(14188),
        cache_written_1h_tokens: Some(14188),
        window_tokens: Some(1_000_000),
        measurement: Default::default() }
    );
}

#[test]
fn subagent_text_is_never_answer_text() {
    let line = json!({"type":"assistant","parent_tool_use_id":"agent-1","message":{"content":[
        {"type":"text","text":"subagent report"}, {"type":"tool_use","name":"Read","input":{"file_path":"a"}}
    ]}});
    assert_eq!(backend().parse_line(&line.to_string()), vec![Event::Tool("Read a".into())]);
    let result = json!({"type":"user","parent_tool_use_id":null,"message":{"content":[{"type":"tool_result","content":"subagent report"}]}});
    let events = backend().parse_line(&result.to_string());
    assert!(!events.iter().any(|e| matches!(e, Event::Text(_))), "a sub-agent's report is a tool result, not the answer: {events:?}");
}

#[test]
fn partial_text_is_the_live_preview_and_never_a_subagent_or_thinking() {
    let line = json!({"type":"stream_event","parent_tool_use_id":null,
        "event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hel"}}});
    assert_eq!(backend().parse_line(&line.to_string()), vec![Event::TextDelta("Hel".into())]);
    for event in [
        json!({"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"hmm"}}),
        json!({"type":"content_block_delta","delta":{"type":"input_json_delta","partial_json":"{}"}}),
        json!({"type":"message_start"}),
    ] {
        let line = json!({"type":"stream_event","parent_tool_use_id":null,"event":event});
        assert_eq!(backend().parse_line(&line.to_string()), vec![], "not answer text: {line}");
    }
    let nested = json!({"type":"stream_event","parent_tool_use_id":"agent-1",
        "event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"sub"}}});
    assert_eq!(backend().parse_line(&nested.to_string()), vec![], "a subagent's text never joins the answer");
}

#[test]
fn context_without_valid_iterations_is_unknown_without_changing_consumption() {
    for provider in [ProviderId::Claude, ProviderId::DeepSeek] {
        let cli = ClaudeBackend { provider, ..backend() };
        for iterations in [None, Some(json!([])), Some(Value::Null), Some(json!([{}])), Some(json!([null])), Some(json!([{"input_tokens":"unknown"}])), Some(json!([{"input_tokens":100000},{}]))] {
            let mut line = json!({"type":"result","result":"ok","usage":{"input_tokens":400000,"cache_read_input_tokens":2000000,"cache_creation_input_tokens":3,"output_tokens":4}});
            if let Some(iterations) = iterations {
                line["usage"]["iterations"] = iterations;
            }
            let events = cli.parse_line(&line.to_string());
            let Event::Finished(finish) = &events[0] else { panic!("{events:?}") };
            assert_eq!(finish.usage, Usage { input_tokens: 2_400_003, cached_input_tokens: 2_000_000, output_tokens: 4, context_tokens: None,
                    cache_written_tokens: Some(3), ..Usage::default() }, "{provider:?}: {line}");
        }
    }
}

#[test]
fn context_uses_only_the_final_valid_request_for_claude_and_deepseek() {
    for provider in [ProviderId::Claude, ProviderId::DeepSeek] {
        let cli = ClaudeBackend { provider, ..backend() };
        for input in [0, 2] {
            let line = json!({"type":"result","result":"ok","usage":{
                "input_tokens":400000,"cache_read_input_tokens":2000000,"cache_creation_input_tokens":3,"output_tokens":4,
                "iterations":[{"input_tokens":100000},{"input_tokens":input,"cache_read_input_tokens":24812,"cache_creation_input_tokens":100}]
            }});
            let events = cli.parse_line(&line.to_string());
            let Event::Finished(finish) = &events[0] else { panic!("{events:?}") };
            assert_eq!(finish.usage, Usage { input_tokens: 2_400_003, cached_input_tokens: 2_000_000, output_tokens: 4, context_tokens: Some(input + 24_912),
                cache_written_tokens: Some(3), ..Usage::default() });
        }
    }
}

#[test]
fn error_result_is_failed() {
    let line = json!({"type":"result","is_error":true,"result":"boom"}).to_string();
    assert_eq!(backend().parse_line(&line), vec![Event::Failed { message: "boom".into() }]);
}

#[test]
fn permission_denied_gives_a_hint_that_is_not_answer_text() {
    let line = json!({"type":"system","subtype":"permission_denied","tool_name":"Bash"}).to_string();
    let evs = backend().parse_line(&line);
    assert!(matches!(&evs[..], [Event::Hint(t)] if t.contains("denied Bash") && t.contains("CODE_ALLOWED_TOOLS")));
}

#[test]
fn limit_notice_text_is_not_shown() {
    let line = json!({"type":"assistant","message":{"content":[{"type":"text","text":"You've hit your session limit"}]}});
    assert!(backend().parse_line(&line.to_string()).is_empty());
}

#[test]
fn junk_and_init_lines_are_ignored() {
    assert!(backend().parse_line("not json").is_empty());
    assert!(backend().parse_line("").is_empty());
    assert!(backend().parse_line(r#"{"type":"system","subtype":"init"}"#).is_empty());
    assert!(backend().parse_line(r#"{"type":"rate_limit_event","rate_limit_info":{}}"#).is_empty());
}

#[test]
fn tool_results_and_edits_of_the_main_conversation_are_reported() {
    let b = backend();
    let ok = json!({"type":"user","parent_tool_use_id":null,"message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"line one\nline two"}]}});
    assert_eq!(without_calls(b.parse_line(&ok.to_string())), vec![Event::ToolResult { ok: true, text: "line one\nline two".into(), exit: None }]);
    let failed = json!({"type":"user","message":{"content":[{"type":"tool_result","is_error":true,"content":[{"type":"text","text":"no such file"}]}]}});
    assert_eq!(without_calls(b.parse_line(&failed.to_string())), vec![Event::ToolResult { ok: false, text: "no such file".into(), exit: None }]);
    let exited = json!({"type":"user","message":{"content":[{"type":"tool_result","is_error":true,"content":"Exit code 101\ntest watch ... FAILED"}]}});
    assert_eq!(without_calls(b.parse_line(&exited.to_string())), vec![Event::ToolResult { ok: false, text: "Exit code 101\ntest watch ... FAILED".into(), exit: Some(101) }], "a failing command's exit code");
    let wrapped = json!({"type":"user","message":{"content":[{"type":"tool_result","is_error":true,"content":"<tool_use_error>Error: No such tool available: Grep</tool_use_error>"}]}});
    assert_eq!(user_events(&wrapped), vec![Event::ToolResult { ok: false, text: "Error: No such tool available: Grep".into(), exit: None }]);
    let nested = json!({"type":"user","parent_tool_use_id":"agent","message":{"content":[{"type":"tool_result","content":"x"}]}});
    assert!(without_calls(b.parse_line(&nested.to_string())).is_empty(), "a sub-agent's results stay inside it");
    let edit = json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"src/a.rs","old_string":"let a = 1;","new_string":"let a = 2;\nlet b = 3;"}}]}});
    assert_eq!(
        without_calls(b.parse_line(&edit.to_string())),
        vec![Event::Tool("Edit src/a.rs".into()), Event::Edit { path: "src/a.rs".into(), removed: vec!["let a = 1;".into()], added: vec!["let a = 2;".into(), "let b = 3;".into()] }]
    );
    let write = json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"Write","input":{"file_path":"n.txt","content":"hi\n"}}]}});
    assert!(matches!(&without_calls(b.parse_line(&write.to_string()))[1], Event::Edit { removed, added, .. } if removed.is_empty() && added == &vec!["hi".to_string()]));
}

#[test]
fn thinking_is_reported_apart_from_the_answer() {
    let line = json!({"type":"assistant","message":{"content":[{"type":"thinking","thinking":"The empty case returns early."},{"type":"text","text":"Fixed."}]}});
    assert_eq!(backend().parse_line(&line.to_string()), vec![Event::Thinking("The empty case returns early.".into()), Event::Text("Fixed.".into())]);
}

#[test]
fn tool_summary_picks_the_telling_field() {
    assert_eq!(tool_summary("Bash", &json!({"command":"cargo test"})), "Bash cargo test");
    assert_eq!(tool_summary("Task", &json!({})), "Task");
    let long = "x".repeat(300);
    assert_eq!(tool_summary("Read", &json!({"file_path": long})).chars().count(), 105);
}

#[test]
fn a_plan_update_reads_as_items_done_of_all_and_the_one_in_progress() {
    let todos = json!({"todos": [
        {"content": "Add tests", "activeForm": "Adding tests", "status": "completed"},
        {"content": "Run the tests", "activeForm": "Running the tests", "status": "in_progress"},
        {"content": "Update the docs", "status": "pending"}
    ]});
    assert_eq!(tool_summary("TodoWrite", &todos), "TodoWrite 1/3 Running the tests");
    let plan = json!({"plan": [{"step": "Read", "status": "completed"}, {"step": "Fix", "status": "completed"}]});
    assert_eq!(tool_summary("update_plan", &plan), "update_plan 2/2");
}

#[test]
fn classifies_common_errors() {
    assert!(matches!(backend().classify_error("You've hit your limit"), ErrorKind::Quota { .. }));
    assert_eq!(backend().classify_error("weird"), ErrorKind::Other);
}

#[test]
fn the_window_is_taken_from_a_turn_that_ran_one_model_and_from_no_other() {
    let usage = |model_usage: Value| {
        let line =
            json!({"type":"result","result":"ok","usage":{"input_tokens":10,"output_tokens":1},"modelUsage":model_usage});
        let events = backend().parse_line(&line.to_string());
        let Event::Finished(finish) = &events[0] else { panic!("{events:?}") };
        finish.usage.window_tokens
    };
    assert_eq!(usage(json!({"claude-opus":{"contextWindow":1_000_000}})), Some(1_000_000));
    assert_eq!(
        usage(json!({"a":{"contextWindow":200_000},"b":{"contextWindow":1_000_000}})),
        None,
        "a subagent on another model: one number cannot say which"
    );
    assert_eq!(usage(json!({"a":{}})), None);
    assert_eq!(usage(json!({})), None);
    assert_eq!(usage(Value::Null), None);
}

#[test]
fn claude_compacting_its_conversation_is_said_with_how_much_it_held() {
    let cli = backend();
    let auto = json!({"type":"system","subtype":"compact_boundary","session_id":"s","compact_metadata":{"trigger":"auto","pre_tokens":366_512}});
    assert_eq!(cli.parse_line(&auto.to_string()), vec![Event::Hint("Claude auto-compacted this conversation at 367K tokens; later turns send its summary instead".into())]);
    let manual = json!({"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"manual"}});
    assert_eq!(cli.parse_line(&manual.to_string()), vec![Event::Hint("Claude compacted this conversation; later turns send its summary instead".into())]);
}

#[test]
fn a_stream_event_reads_the_same_from_a_line_as_from_its_value() {
    let delta = |delta: &str| format!(r#"{{"type":"stream_event","event":{{"type":"content_block_delta","index":0,"delta":{delta}}},"session_id":"s","parent_tool_use_id":null}}"#);
    let mut lines: Vec<String> = [
        r#"{"type":"text_delta","text":"plain "}"#,
        r#"{"type":"text_delta","text":"esc\n\"q\" é"}"#,
        r#"{"type":"text_delta","text":""}"#,
        r#"{"type":"text_delta","text":null}"#,
        r#"{"type":"text_delta","text":7}"#,
        r#"{"type":"text_delta"}"#,
        r#"{"type":"text_delta","text":"a","text":"dup"}"#,
        r#"{"type":"text_delta","text":"escaped type"}"#,
        r#"{"type":"input_json_delta","partial_json":"{\"a\""}"#,
        r#"{"type":"thinking_delta","thinking":"hmm"}"#,
        r#"{"text":"no type"}"#,
        r#"null"#,
        r#"["text_delta","array"]"#,
    ].iter().map(|d| delta(d)).collect();
    lines.extend([
        r#"{"type":"stream_event","parent_tool_use_id":"agent-1","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"subagent"}}}"#,
        r#"{"type":"stream_event","parent_tool_use_id":7,"event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"odd parent"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"no parent field"}}}"#,
        r#"{"type":"stream_event","event":{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
        r#"{"type":"stream_event","event":null}"#,
        r#"{"type":"stream_event"}"#,
        r#"{"type":"stream_event","event":["content_block_delta",{"type":"text_delta","text":"array"}]}"#,
        r#"["stream_event",null,{"type":"content_block_delta","delta":{"type":"text_delta","text":"array"}}]"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"escaped"}}}"#,
        r#"{"type":"stream_event","type":"assistant","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"dup type"}}}"#,
        r#"not json"#,
    ].map(String::from));
    let b = backend();
    for line in &lines {
        let from_value = serde_json::from_str::<Value>(line).ok().filter(|ev| ev["type"] == "stream_event").map(|ev| super::stream_events::stream_delta(&ev)).unwrap_or_default();
        assert_eq!(b.parse_line(line), from_value, "{line}");
    }
}

#[test]
fn calls_and_their_results_carry_their_id_but_a_sub_agents_do_not() {
    let b = backend();
    let calls = |parent: Option<&str>| b.parse_line(&json!({"type":"assistant","parent_tool_use_id":parent,"message":{"content":[
        {"type":"tool_use","id":"t1","name":"Write","input":{"file_path":"a.rs","content":"x"}}]}}).to_string());
    let id = Event::Call("t1".into());
    assert!(matches!(&calls(None)[..], [a, Event::Tool(_), b, Event::Edit { .. }] if *a == id && *b == id), "{:?}", calls(None));
    assert!(matches!(&calls(Some("agent"))[..], [Event::Tool(_)]), "its result never comes");
    let result = json!({"type":"user","parent_tool_use_id":null,"message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}});
    assert!(matches!(&b.parse_line(&result.to_string())[..], [a, Event::ToolResult { .. }] if *a == id));
}

#[test]
fn the_copy_is_named_as_soon_as_there_is_one() {
    let init = r#"{"type":"system","subtype":"init","session_id":"copy"}"#;
    let mut b = backend();
    b.copy_session(None);
    assert_eq!(b.parse_line(init), vec![Event::Copied("copy".into())]);
    assert!(backend().parse_line(init).is_empty(), "nothing was copied");
}

#[test]
fn a_conversation_claude_code_has_no_longer_is_lost() {
    let refused = |error: &str| backend().parse_line(&json!({"type":"result","is_error":true,"errors":[error]}).to_string());
    assert_eq!(refused("No conversation found with session ID: 1-2"), vec![Event::Failed { message: crate::LOST_THREAD.into() }]);
    assert_eq!(refused("out of luck"), vec![Event::Failed { message: "out of luck".into() }]);
}
