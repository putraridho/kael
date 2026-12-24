//! DeepSeek Harness over ACP: model and effort as config options, `session/resume`, and its
//! `tool:bash` / `tool:edit` tools recognised by name.

use super::*;

fn deepseek_request() -> TurnRequest {
    TurnRequest {
        dir: "/tmp".into(),
        model: "deepseek-v4-pro".into(),
        prompt: "explain".into(),
        images: vec![],
        session_id: None,
        mode: Mode::Ask,
        trust_project_settings: false,
        extra_dirs: vec![],
    }
}

fn drain(acp: &mut Acp) -> Vec<Value> {
    acp.drain().iter().map(|l| serde_json::from_str(l).unwrap()).collect()
}

/// Walk a fresh dsh session to the model `session/set_config_option`.
fn fresh_session(acp: &mut Acp) -> Vec<Value> {
    acp.start(&deepseek_request());
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    let mut sent = drain(acp);
    assert_eq!(sent[0]["method"], "session/new");
    assert_eq!(sent[0]["params"]["cwd"], "/tmp");
    acp.parse(&json!({"id":2,"result":{"sessionId":"s"}}));
    sent.extend(drain(acp));
    sent
}

#[test]
fn dsh_sets_the_model_then_the_effort_then_prompts() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    acp.set_effort(crate::Effort::High);
    let sent = fresh_session(&mut acp);
    assert_eq!(sent[1]["method"], "session/set_config_option");
    assert_eq!(sent[1]["params"]["configId"], "model");
    assert_eq!(sent[1]["params"]["value"], "[\"deepseek-official\",\"deepseek-v4-pro\"]");
    assert_eq!(sent[1]["params"]["sessionId"], "s");
    acp.parse(&json!({"id":3,"result":{}}));
    let sent = drain(&mut acp);
    assert_eq!(sent[0]["params"]["configId"], "reasoning_effort");
    assert_eq!(sent[0]["params"]["value"], "max");
    acp.parse(&json!({"id":4,"result":{}}));
    let sent = drain(&mut acp);
    assert_eq!(sent[0]["method"], "session/prompt");
    assert_eq!(sent[0]["params"]["prompt"][0]["text"], "explain");
}

#[test]
fn dsh_inspects_advertised_route_prefix_from_config_options_with_fallback() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    acp.start(&deepseek_request());
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    acp.drain();
    acp.parse(&json!({"id":2,"result":{"sessionId":"s","configOptions":[{
        "id":"model","category":"model","type":"select",
        "currentValue":"[\"custom-route\",\"other-model\"]",
        "options":[
            {"value":"[\"custom-route\",\"other-model\"]","name":"Other"},
            {"value":"[\"partner-route\",\"deepseek-v4-pro\"]","name":"Pro"}
        ]
    }]}}));
    let sent = drain(&mut acp);
    assert_eq!(sent[0]["params"]["value"], "[\"partner-route\",\"deepseek-v4-pro\"]");

    let mut acp = Acp::for_agent(Agent::DeepSeek);
    acp.start(&deepseek_request());
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    acp.drain();
    acp.parse(&json!({"id":2,"result":{"sessionId":"s","configOptions":[{
        "id":"model","category":"model","type":"select",
        "currentValue":"[\"env-route\",\"other-model\"]",
        "options":[]
    }]}}));
    let sent = drain(&mut acp);
    assert_eq!(sent[0]["params"]["value"], "[\"env-route\",\"deepseek-v4-pro\"]");
}

#[test]
fn the_three_effort_levels_map_onto_low_high_max() {
    for (effort, want) in [(crate::Effort::Low, "low"), (crate::Effort::Medium, "high"), (crate::Effort::High, "max")] {
        let mut acp = Acp::for_agent(Agent::DeepSeek);
        acp.set_effort(effort);
        fresh_session(&mut acp);
        acp.parse(&json!({"id":3,"result":{}}));
        let sent = drain(&mut acp);
        assert_eq!(sent[0]["params"]["value"], want, "{effort:?}");
    }
}

#[test]
fn no_effort_prompts_right_after_the_model() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    fresh_session(&mut acp);
    acp.parse(&json!({"id":3,"result":{}}));
    let sent = drain(&mut acp);
    assert_eq!(sent[0]["method"], "session/prompt");
}

#[test]
fn a_resumed_session_uses_session_resume_and_keeps_its_id() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    acp.start(&TurnRequest { session_id: Some("old-session".into()), ..deepseek_request() });
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    let sent = drain(&mut acp);
    assert_eq!(sent[0]["method"], "session/resume");
    assert_eq!(sent[0]["params"]["sessionId"], "old-session");
    assert_eq!(sent[0]["params"]["cwd"], "/tmp");
    acp.parse(&json!({"id":2,"result":{"configOptions":[]}}));
    let sent = drain(&mut acp);
    assert_eq!(sent[0]["method"], "session/set_config_option");
    assert_eq!(sent[0]["params"]["sessionId"], "old-session");
}

#[test]
fn a_dsh_bash_tool_is_asked_about_as_bash() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    fresh_session(&mut acp);
    let mut ev = permission();
    ev["params"]["toolCall"] = json!({"toolCallId":"c","kind":"other","title":"tool:bash",
        "rawInput":{"command":"git status --short","description":"check"}});
    let [Event::PermissionRequest(req)] = &acp.parse(&ev)[..] else { panic!() };
    assert_eq!(req.tool, "Bash");
    assert_eq!(req.input.str_field("command"), Some("git status --short"));
}

#[test]
fn a_dsh_edit_tool_is_asked_about_as_edit_with_its_path() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    fresh_session(&mut acp);
    let mut ev = permission();
    ev["params"]["toolCall"] = json!({"toolCallId":"e","kind":"other","title":"tool:edit",
        "rawInput":{"file_path":"/w/a.rs","old_string":"x","new_string":"y"}});
    let [Event::PermissionRequest(req)] = &acp.parse(&ev)[..] else { panic!() };
    assert_eq!(req.tool, "Edit");
    assert_eq!(req.input.str_field("file_path"), Some("/w/a.rs"));
}

#[test]
fn a_dsh_prompt_answer_and_consumption_finish_the_turn() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    fresh_session(&mut acp);
    acp.parse(&json!({"id":3,"result":{}}));
    acp.parse(&update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"done"}})));
    let events = acp.parse(&json!({"id":5,"result":{"stopReason":"end_turn","usage":{"inputTokens":10,"outputTokens":2}}}));
    let Some(Event::Finished(finish)) = events.last() else { panic!("{events:?}") };
    assert_eq!(finish.text, "done");
    assert_eq!(finish.session_id.as_deref(), Some("s"));
    assert_eq!(finish.usage.output_tokens, 2);
}

#[test]
fn a_non_end_turn_stop_is_a_failure() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    fresh_session(&mut acp);
    acp.parse(&json!({"id":3,"result":{}}));
    let [Event::Failed { message }] = &acp.parse(&json!({"id":5,"result":{"stopReason":"max_tokens"}}))[..] else {
        panic!("the prompt (id 5) should fail on a max_tokens stop")
    };
    assert!(message.contains("max_tokens"), "{message}");
}

fn delegate() -> crate::McpAttachment {
    crate::McpAttachment {
        name: "kael".into(),
        command: "/usr/local/bin/delegate".into(),
        args: vec!["--dir".into(), "/repo".into()],
        config_path: "/tmp/x.json".into(),
        quiet: None,
    }
}

#[test]
fn an_attached_mcp_server_rides_in_session_new() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    acp.attach_mcp(&delegate());
    acp.start(&deepseek_request());
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    let sent = drain(&mut acp);
    assert_eq!(sent[0]["method"], "session/new");
    let servers = &sent[0]["params"]["mcpServers"];
    assert_eq!(servers[0]["name"], "kael");
    assert_eq!(servers[0]["command"], "/usr/local/bin/delegate");
    assert_eq!(servers[0]["args"][0], "--dir");
}

#[test]
fn mcp_servers_also_ride_in_session_resume() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    acp.attach_mcp(&delegate());
    acp.start(&TurnRequest { session_id: Some("old".into()), ..deepseek_request() });
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    let sent = drain(&mut acp);
    assert_eq!(sent[0]["method"], "session/resume");
    assert_eq!(sent[0]["params"]["mcpServers"][0]["name"], "kael");
}

#[test]
/// dsh rejects a stale session id: ACP falls back to `session/new` with the same folder and
/// MCP servers, and the turn ends with the fresh id.
fn unresumable_session_falls_back_to_session_new() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    acp.attach_mcp(&delegate());
    acp.start(&TurnRequest { session_id: Some("stale-claude-uuid".into()), ..deepseek_request() });
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    let sent = drain(&mut acp);
    assert_eq!(sent[0]["method"], "session/resume");

    let events = acp.parse(&json!({
        "id": 2,
        "error": {"code": -32602, "message": "Invalid params", "data": "session is not resumable: stale-claude-uuid"}
    }));
    assert!(events.is_empty(), "fallback should not emit Failed: {events:?}");
    let sent = drain(&mut acp);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["method"], "session/new");
    assert_eq!(sent[0]["params"]["cwd"], "/tmp");
    assert_eq!(sent[0]["params"]["mcpServers"][0]["name"], "kael");

    acp.parse(&json!({"id":2,"result":{"sessionId":"fresh-dsh-session"}}));
    let sent = drain(&mut acp);
    assert_eq!(sent[0]["method"], "session/set_config_option");
    assert_eq!(sent[0]["params"]["sessionId"], "fresh-dsh-session");
    acp.parse(&json!({"id":3,"result":{}}));
    let _ = drain(&mut acp);
    acp.parse(&json!({
        "method": "session/update",
        "params": {
            "sessionId": "fresh-dsh-session",
            "update": {"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"recovered"}}
        }
    }));
    let events = acp.parse(&json!({"id":5,"result":{"stopReason":"end_turn"}}));
    let Some(Event::Finished(finish)) = events.last() else { panic!("{events:?}") };
    assert_eq!(finish.text, "recovered");
    assert_eq!(finish.session_id.as_deref(), Some("fresh-dsh-session"));
}

#[test]
/// The first error on request 2 triggers `session/new`; a second error fails the turn.
fn fallback_session_new_error_fails_instead_of_looping() {
    let mut acp = Acp::for_agent(Agent::DeepSeek);
    acp.start(&TurnRequest { session_id: Some("stale".into()), ..deepseek_request() });
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    let _ = drain(&mut acp);

    assert!(acp.parse(&json!({"id":2,"error":{"code":-32602,"message":"Invalid params","data":"session is not resumable: stale"}})).is_empty());
    assert_eq!(drain(&mut acp)[0]["method"], "session/new");

    let [Event::Failed { message }] = &acp.parse(&json!({"id":2,"error":{"code":-32000,"message":"boom"}}))[..] else {
        panic!("expected Event::Failed on second id 2 error");
    };
    assert!(message.contains("boom"), "{message}");
    assert!(drain(&mut acp).is_empty());
}
