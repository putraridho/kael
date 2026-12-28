use super::*;

#[test]
fn consumption_requires_numeric_input_and_output_but_zero_is_reported() {
    for (metadata, measurement) in crate::infrastructure::usage_measurement::test_cases() {
        let mut line = serde_json::json!({"type":"result","result":"done"});
        if let Some(metadata) = metadata {
            line["usage"] = metadata;
        }
        let events = backend().parse_line(&line.to_string());
        let Event::Finished(finish) = &events[0] else { panic!("{events:?}") };
        assert_eq!(finish.usage, Usage { measurement, ..Usage::default() }, "{line}");
    }
}

#[test]
fn normal_turn_parses_to_thinking_tool_result_text_finish() {
    let events = parse_all(TURN1);
    assert_eq!(events.len(), 7, "{events:?}");
    assert_eq!(events[0], Event::Thinking("I should read the file first.".into()));
    assert_eq!(events[1], Event::Call("call_1".into()));
    assert_eq!(events[2], Event::Tool("read_file /tmp/spike/a.txt".into()));
    assert_eq!(events[3], Event::Call("call_1".into()));
    assert_eq!(events[4], Event::ToolResult { ok: true, text: "hello".into(), exit: None });
    assert_eq!(events[5], Event::Text("The file says hello.".into()));
    let Event::Finished(f) = &events[6] else { panic!("{:?}", events[6]) };
    assert_eq!(f.text, "The file says hello.");
    assert_eq!(f.session_id.as_deref(), Some("0199c0de-7a3e-7c21-9b8f-3d5e6f7a8b9c"));
    assert_eq!(
        f.usage,
        Usage { input_tokens: 2632, cached_input_tokens: 1500, output_tokens: 54, context_tokens: None,
        cache_written_tokens: Some(200), ..Usage::default() }
    );
}

#[test]
fn acp_grok_supports_mcp_and_reports_static_capabilities_before_handshake() {
    let headless = backend();
    assert!(!headless.supports_mcp());
    let caps = headless.capabilities();
    assert!(caps.effort.is_supported());
    assert!(caps.session_create.is_supported());
    assert!(caps.session_resume.is_supported());
    assert!(caps.models.is_supported());
    assert!(caps.usage.is_supported());
    assert!(!caps.streaming.is_supported());

    let mut acp = backend().over_acp();
    assert!(acp.supports_mcp());
    acp.attach_mcp(&crate::McpAttachment {
        name: "kael".into(),
        command: "/bin/delegate".into(),
        args: vec![],
        config_path: "/tmp/c.json".into(),
        quiet: None,
    });
    let acp_caps = acp.capabilities();
    assert!(acp_caps.effort.is_supported());
    assert!(acp_caps.streaming.is_supported());
    assert!(acp_caps.mcp.is_supported());
    assert!(!acp_caps.extra_dirs.is_supported(), "extra_dirs stays unsupported until advertised");
}

#[test]
fn grok_reaches_extra_dirs_only_when_acp_advertises_additional_directories() {
    assert!(!backend().reaches_extra_dirs());

    let acp = backend().over_acp();
    assert!(!acp.reaches_extra_dirs());
    assert!(!acp.capabilities().extra_dirs.is_supported());

    let init_without_dirs = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#;
    let _ = acp.stdin_payload(&req(None));
    assert!(acp.parse_line(init_without_dirs).is_empty());
    assert!(!acp.reaches_extra_dirs());
    assert!(!acp.capabilities().extra_dirs.is_supported());

    let init_with_dirs = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"additionalDirectories":{}}}}}"#;
    let _ = acp.stdin_payload(&req(None));
    assert!(acp.parse_line(init_with_dirs).is_empty());
    assert!(acp.reaches_extra_dirs());
    assert!(acp.capabilities().extra_dirs.is_supported());
}


#[test]
fn empty_answer_still_finishes_so_the_runner_can_call_it_empty() {
    let events = parse_all(EMPTY);
    let [Event::Finished(f)] = &events[..] else { panic!("{events:?}") };
    assert!(f.text.is_empty());
    assert_eq!(f.usage.output_tokens, 0);
}

#[test]
fn failure_message_falls_back_to_text_then_subtype() {
    let msg = |v: &str| match &backend().parse_line(v)[..] {
        [Event::Failed { message }] => message.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(msg(r#"{"type":"result","is_error":true,"result":"boom"}"#), "boom");
    assert_eq!(msg(r#"{"type":"result","is_error":true,"subtype":"error_max_turns"}"#), "grok failed: error_max_turns");
    assert_eq!(msg(r#"{"type":"result","is_error":true}"#), "grok reported an error");
}

#[test]
fn junk_and_housekeeping_lines_are_ignored() {
    assert!(backend().parse_line("not json").is_empty());
    assert!(backend().parse_line("").is_empty());
    assert!(backend().parse_line(r#"{"type":"system","subtype":"init"}"#).is_empty());
    assert!(backend().parse_line(r#"{"type":"user","message":{"content":[]}}"#).is_empty());
}

#[test]
fn a_headless_copy_is_named_by_the_first_line() {
    let init = |id: &str| format!(r#"{{"type":"system","subtype":"init","session_id":"{id}"}}"#);
    let mut b = backend();
    b.copy_session(None);
    assert_eq!(b.parse_line(&init("copy")), vec![Event::Copied("copy".into())]);
    assert!(b.parse_line(&init("")).is_empty() && backend().parse_line(&init("s")).is_empty());
    let gone = r#"{"type":"result","is_error":true,"errors":["No session found with ID: 1-2. Sessions saved elsewhere: run `grok login`"]}"#;
    assert_eq!(b.parse_line(gone), vec![Event::Failed { message: crate::LOST_THREAD.into() }]);
}
