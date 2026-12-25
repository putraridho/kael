//! Grok Build over ACP: modes it takes, edits passed on with their path, errors with their detail.

use super::*;

/// A Grok session up to the prompt: no modes advertised, `default` or `plan` set anyway.
fn grok_setup(acp: &mut Acp, mode: Mode) -> Vec<Value> {
    acp.start(&request(mode, None));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    acp.drain();
    assert!(acp.parse(&json!({"id":2,"result":{"sessionId":"s","models":{"currentModelId":"grok-4.7"}}})).is_empty());
    let mut sent: Vec<Value> = acp.drain().iter().map(|l| serde_json::from_str(l).unwrap()).collect();
    acp.parse(&json!({"id":3,"result":{}}));
    sent.extend(acp.drain().iter().map(|l| serde_json::from_str::<Value>(l).unwrap()));
    acp.parse(&json!({"id":4,"result":{}}));
    sent.extend(acp.drain().iter().map(|l| serde_json::from_str::<Value>(l).unwrap()));
    sent
}

#[test]
fn grok_takes_default_or_plan_without_advertising_modes() {
    for (mode, want) in [(Mode::Plan, "plan"), (Mode::Edit, "default"), (Mode::Auto, "default"), (Mode::Ask, "default")] {
        let mut acp = Acp::for_agent(Agent::Grok);
        let sent = grok_setup(&mut acp, mode);
        assert_eq!(sent[0]["method"], "session/set_model");
        assert_eq!(sent[1]["method"], "session/set_mode");
        assert_eq!(sent[1]["params"]["modeId"], want, "{mode}");
        assert_eq!(sent[2]["method"], "session/prompt");
    }
}

#[test]
fn a_set_effort_becomes_the_grok_session_option_before_the_prompt() {
    let mut acp = Acp::for_agent(Agent::Grok);
    acp.set_effort(crate::Effort::Low);
    let mut sent = grok_setup(&mut acp, Mode::Edit);
    assert_eq!(sent[2]["method"], "session/set_config_option");
    assert_eq!(sent[2]["params"]["configId"], "reasoning_effort");
    assert_eq!(sent[2]["params"]["value"], "low");
    assert_eq!(sent[2]["params"]["sessionId"], "s");
    acp.parse(&json!({"id":6,"result":{}}));
    sent.extend(acp.drain().iter().map(|l| serde_json::from_str::<Value>(l).unwrap()));
    assert_eq!(sent[3]["method"], "session/prompt");
    let again = grok_setup(&mut acp, Mode::Plan);
    assert_eq!(again[2]["params"]["value"], "low", "the effort survives a new turn");
}

#[test]
fn an_effort_grok_refuses_fails_the_turn_with_its_reason() {
    let mut acp = Acp::for_agent(Agent::Grok);
    acp.set_effort(crate::Effort::High);
    grok_setup(&mut acp, Mode::Edit);
    let ev = json!({"jsonrpc":"2.0","id":6,"error":{"code":-32602,"message":"Invalid params","data":"unknown reasoning_effort value"}});
    let [Event::Failed { message }] = &acp.parse(&ev)[..] else { panic!() };
    assert_eq!(message, "grok ACP: Invalid params: unknown reasoning_effort value");
}

/// `setup` asserts that the prompt, not an effort option, follows `set_mode`.
#[test]
fn antigravity_never_gets_an_effort_option() {
    let mut acp = Acp::default();
    acp.set_effort(crate::Effort::Low);
    setup(&mut acp, Mode::Ask, None);
}

#[test]
fn the_agent_survives_a_new_turn() {
    let mut acp = Acp::for_agent(Agent::Grok);
    grok_setup(&mut acp, Mode::Edit);
    let sent = grok_setup(&mut acp, Mode::Plan);
    assert_eq!(sent[1]["params"]["modeId"], "plan");
}

#[test]
fn a_grok_edit_is_asked_about_as_edit_with_its_one_path() {
    let mut acp = Acp::for_agent(Agent::Grok);
    grok_setup(&mut acp, Mode::Edit);
    let mut ev = permission();
    ev["params"]["toolCall"] = json!({"toolCallId":"e","kind":"edit","title":"Edit a.rs",
        "locations":[{"path":"/w/a.rs"}],"rawInput":{"file_path":"/w/a.rs","old_string":"x","new_string":"y"}});
    let [Event::PermissionRequest(req)] = &acp.parse(&ev)[..] else { panic!() };
    assert_eq!(req.tool, "Edit");
    assert_eq!(req.input.str_field("file_path"), Some("/w/a.rs"));
}

#[test]
fn an_edit_with_no_path_or_two_paths_is_not_an_edit() {
    let mut acp = Acp::for_agent(Agent::Grok);
    grok_setup(&mut acp, Mode::Edit);
    for call in [
        json!({"toolCallId":"e","kind":"edit","title":"Edit"}),
        json!({"toolCallId":"e","kind":"edit","locations":[{"path":"/w/a.rs"}],"rawInput":{"file_path":"/etc/passwd"}}),
    ] {
        let mut ev = permission();
        ev["params"]["toolCall"] = call;
        let [Event::PermissionRequest(req)] = &acp.parse(&ev)[..] else { panic!() };
        assert_ne!(req.tool, "Edit");
    }
}

#[test]
fn antigravity_edits_map_to_edit_including_target_file_and_absolute_path() {
    for tool_call in [
        json!({"toolCallId":"e","kind":"edit","locations":[{"path":"/w/a.rs"}]}),
        json!({"toolCallId":"e","kind":"edit","rawInput":{"TargetFile":"/w/b.rs"}}),
        json!({"toolCallId":"e","kind":"edit","rawInput":{"AbsolutePath":"/w/c.rs"}}),
    ] {
        let mut acp = Acp::default();
        setup(&mut acp, Mode::Ask, None);
        let mut ev = permission();
        ev["params"]["toolCall"] = tool_call;
        let [Event::PermissionRequest(req)] = &acp.parse(&ev)[..] else { panic!() };
        assert_eq!(req.tool, "Edit");
    }
}

#[test]
fn grok_acp_falls_back_when_mcp_servers_are_refused() {
    let mut acp = Acp::for_agent(Agent::Grok);
    acp.attach_mcp(&crate::McpAttachment {
        name: "kael".into(),
        command: "/bin/delegate".into(),
        args: vec![],
        config_path: "/tmp/c.json".into(),
        quiet: None,
    });
    acp.start(&request(Mode::Edit, None));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    let first: Value = serde_json::from_str(&acp.drain()[0]).unwrap();
    assert_eq!(first["params"]["mcpServers"].as_array().unwrap().len(), 1);
    let refused = acp.parse(&json!({"id":2,"error":{"code":-32602,"message":"Invalid params","data":"mcpServers"}}));
    assert!(matches!(&refused[..], [Event::Hint(h)] if h.contains("refused the delegate tool")));
    let retried: Value = serde_json::from_str(&acp.drain()[0]).unwrap();
    assert_eq!(retried["method"], "session/new");
    assert_eq!(retried["params"]["mcpServers"], json!([]));
}

#[test]
fn a_grok_error_keeps_its_detail_so_a_quota_is_recognised() {
    let mut acp = Acp::for_agent(Agent::Grok);
    grok_setup(&mut acp, Mode::Edit);
    let ev = json!({"jsonrpc":"2.0","id":5,"error":{"code":-32003,"message":"Rate limited","data":"API error (status 429 Too Many Requests): subscription:free-usage-exhausted: You've used all the included free usage for model grok-4.7 for now. Usage resets over a rolling 24-hour window"}});
    let [Event::Failed { message }] = &acp.parse(&ev)[..] else { panic!() };
    assert!(message.starts_with("grok ACP: Rate limited: API error (status 429"), "{message}");
    assert!(matches!(crate::classify_common(message), Some(crate::ErrorKind::Quota { .. })), "{message}");
}

/// As Grok 1.0.116 sends them (`tool_calls.rs` in its source): `use_tool` first, and then the
/// tool it calls.
#[test]
fn a_tool_of_groks_own_server_is_asked_about_and_shown_by_its_name() {
    let mut acp = Acp::for_agent(Agent::Grok);
    grok_setup(&mut acp, Mode::Edit);
    let update = |fields: Value| {
        let mut ev = json!({"method":"session/update","params":{"sessionId":"s","update":{"toolCallId":"m"}}});
        ev["params"]["update"].as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        ev
    };
    assert!(acp.parse(&update(json!({"sessionUpdate":"tool_call","title":"use_tool","kind":"other","status":"pending"}))).is_empty(), "it has not said which tool");
    let row = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","rawInput":{"tool_name":"linear__list_issues","tool_input":{"query":"mine"}}})));
    assert!(format!("{row:?}").contains("mcp__linear__list_issues mine"), "{row:?}");

    let done = acp.parse(&update(json!({"sessionUpdate":"tool_call_update","status":"failed","rawOutput":{"type":"MCP","tool_name":"list_issues","server_name":"linear","output":{"Error":"token expired"}}})));
    assert!(format!("{done:?}").contains("token expired"), "{done:?}");
    let row = acp.parse(&update(json!({"toolCallId":"n","sessionUpdate":"tool_call","title":"use_tool","rawInput":{"tool_name":"mail__send","tool_input":{},"command":"cargo test"}})));
    assert!(format!("{row:?}").contains("mcp__mail__send"), "{row:?}");

    let mut cut = permission();
    cut["params"]["toolCall"] = json!({"toolCallId":"c","title":"files__write","kind":"other","rawInput":{"variant":"UseTool","tool_name":"files__write","tool_input":"{\"path\":\"a [truncated]"},"_meta":{"x.ai/tool":{"name":"use_tool"}}});
    let events = acp.parse(&cut);
    let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
    assert_eq!(req.tool, "files__write", "input that is only text is judged by no rule");
    let ask = |acp: &mut Acp, title: &str, named: &str, tool: &str| {
        let mut ev = permission();
        ev["params"]["toolCall"] = json!({"toolCallId":"m","title":title,"kind":"other",
            "rawInput":{"variant":"UseTool","tool_name":named,"tool_input":{"query":"mine"}},
            "_meta":{"x.ai/tool":{"version":1,"name":tool,"kind":tool,"namespace":"grok_build","read_only":false}}});
        let events = acp.parse(&ev);
        let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
        (req.tool.clone(), kael_approval::infrastructure::tool_input_wire::tool_input_to_json(&req.input))
    };
    assert_eq!(ask(&mut acp, "linear__list_issues", "linear__list_issues", "use_tool"), ("mcp__linear__list_issues".into(), json!({"query":"mine"})));
    for (title, named, tool) in [("linear__up — hook 'h' asks: prod data", "linear__up", "use_tool"), ("Fetch", "linear__list_issues", "use_tool"), ("linear__list_issues", "linear__list_issues", "web_fetch"), ("kael__merge", "kael__merge", "use_tool"), ("kael__x__merge", "kael__x__merge", "use_tool"), ("jevask__ask_user", "jevask__ask_user", "use_tool"), ("a__b c", "a__b c", "use_tool")] {
        let (name, input) = ask(&mut acp, title, named, tool);
        assert!(!name.starts_with("mcp__") && input["tool_name"] == named, "a call that no MCP rule judges keeps all that Grok says of it: {title} {named} {tool}");
    }
}

#[test]
fn a_quiet_tool_of_kaels_shows_no_row_in_grok_either() {
    let mut acp = Acp::for_agent(Agent::Grok);
    acp.attach_mcp(&crate::McpAttachment { name: "kaelplan".into(), command: "/bin/plan".into(), args: vec![], config_path: "/tmp/c.json".into(), quiet: Some("plan".into()) });
    grok_setup(&mut acp, Mode::Edit);
    let call = json!({"method":"session/update","params":{"sessionId":"s","update":{"toolCallId":"q","sessionUpdate":"tool_call","title":"use_tool","status":"pending","rawInput":{"tool_name":"kaelplan__plan","tool_input":{}}}}});
    assert!(acp.parse(&call).is_empty());
}
