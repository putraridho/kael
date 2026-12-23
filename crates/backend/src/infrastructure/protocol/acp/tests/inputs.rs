use super::*;

fn png(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("shot.png");
    std::fs::write(&path, b"\x89PNG\r\n\x1a\nrest").unwrap();
    path
}

/// The `session/prompt` sent after an `initialize` answer with these capabilities.
fn prompt_after(caps: Value, req: &TurnRequest, mcp: bool) -> Value {
    let mut acp = Acp::default();
    if mcp {
        acp.attach_mcp(&crate::McpAttachment { name: "kael".into(), command: "/bin/delegate".into(), args: vec!["--x".into()], config_path: "/tmp/c.json".into(), quiet: None });
    }
    acp.start(req);
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1,"agentCapabilities":caps}}));
    let opened: Value = serde_json::from_str(&acp.drain()[0]).unwrap();
    if mcp {
        assert_eq!(opened["params"]["mcpServers"], json!([{"name":"kael","command":"/bin/delegate","args":["--x"],"env":[]}]), "the standard ACP stdio entry");
    }
    acp.parse(&json!({"id":2,"result":{"sessionId":"s","modes":{"availableModes":[{"id":"accept-edits"}]}}}));
    acp.drain();
    acp.parse(&json!({"id":3,"result":{}}));
    acp.drain();
    acp.parse(&json!({"id":4,"result":{}}));
    serde_json::from_str(&acp.drain()[0]).unwrap()
}

#[test]
fn images_go_as_image_blocks_only_to_an_agent_that_takes_them() {
    let dir = kael_testkit::temp_folder::Dir::new();
    let mut req = request(Mode::Auto, None);
    req.images = vec![png(dir.path())];
    let sent = prompt_after(json!({"promptCapabilities":{"image":true}}), &req, false);
    let blocks = sent["params"]["prompt"].as_array().unwrap();
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    assert_eq!(blocks[0]["type"], "image");
    assert_eq!(blocks[0]["mimeType"], "image/png");
    assert_eq!(blocks[0]["data"], kael_shared::domain::base64::encode(b"\x89PNG\r\n\x1a\nrest"));
    assert_eq!(blocks[1], json!({"type":"text","text":prompt_text(Agent::Antigravity, "explain")}), "no path to open when the image is in the prompt");
    let sent = prompt_after(json!({}), &req, false);
    let blocks = sent["params"]["prompt"].as_array().unwrap();
    assert_eq!(blocks.len(), 1);
    assert!(blocks[0]["text"].as_str().unwrap().contains("shot.png"), "an agent without the capability gets the path: {blocks:?}");
}

#[test]
fn an_image_that_cannot_be_sent_is_named_in_the_prompt() {
    let dir = kael_testkit::temp_folder::Dir::new();
    let not_image = dir.path().join("notes.png");
    std::fs::write(&not_image, b"plain text").unwrap();
    let mut req = request(Mode::Auto, None);
    req.images = vec![not_image];
    let sent = prompt_after(json!({"promptCapabilities":{"image":true}}), &req, false);
    let blocks = sent["params"]["prompt"].as_array().unwrap();
    assert_eq!(blocks.len(), 1);
    assert!(blocks[0]["text"].as_str().unwrap().contains("not a PNG, JPEG, GIF or WebP"), "{blocks:?}");
}

#[test]
fn an_agent_that_refuses_the_delegate_tool_opens_its_session_without_it_and_the_planner_is_told() {
    let mut acp = Acp::default();
    acp.attach_mcp(&crate::McpAttachment { name: "kael".into(), command: "/bin/delegate".into(), args: vec![], config_path: "/tmp/c.json".into(), quiet: None });
    acp.start(&request(Mode::Auto, None));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    let first: Value = serde_json::from_str(&acp.drain()[0]).unwrap();
    assert_eq!(first["params"]["mcpServers"].as_array().unwrap().len(), 1);
    let refused = acp.parse(&json!({"id":2,"error":{"code":-32602,"message":"Invalid params","data":"mcpServers"}}));
    assert!(matches!(&refused[..], [Event::Hint(h)] if h.contains("refused the delegate tool") && h.contains("without workers")), "{refused:?}");
    let again: Value = serde_json::from_str(&acp.drain()[0]).unwrap();
    assert_eq!((again["method"].as_str(), again["params"]["mcpServers"].clone()), (Some("session/new"), json!([])));
    acp.parse(&json!({"id":2,"result":{"sessionId":"s","modes":{"availableModes":[{"id":"accept-edits"}]}}}));
    acp.drain();
    acp.parse(&json!({"id":3,"result":{}}));
    acp.drain();
    acp.parse(&json!({"id":4,"result":{}}));
    let prompt: Value = serde_json::from_str(&acp.drain()[0]).unwrap();
    let text = prompt["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(text.contains("do every part of the task yourself") && text.contains(&absolute_paths_note("/tmp".as_ref())), "{text}");
    let failed = {
        let mut acp = Acp::default();
        acp.attach_mcp(&crate::McpAttachment { name: "kael".into(), command: "/bin/delegate".into(), args: vec![], config_path: "/tmp/c.json".into(), quiet: None });
        acp.start(&request(Mode::Auto, None));
        acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
        acp.parse(&json!({"id":2,"error":{"message":"Invalid params"}}));
        acp.drain();
        acp.parse(&json!({"id":2,"error":{"message":"still refused"}}))
    };
    assert!(matches!(&failed[..], [Event::Failed { message }] if message.contains("still refused")), "a second refusal fails the turn: {failed:?}");
}

#[test]
fn a_session_without_mcp_never_retries_a_refused_session() {
    let mut acp = Acp::default();
    acp.start(&request(Mode::Auto, None));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    acp.drain();
    let failed = acp.parse(&json!({"id":2,"error":{"message":"Invalid params"}}));
    assert!(matches!(&failed[..], [Event::Failed { .. }]), "{failed:?}");
    assert!(acp.drain().is_empty());
}

#[test]
fn a_call_to_the_delegate_tool_is_judged_as_the_same_mcp_tool_whatever_the_agent_calls_it() {
    let mut acp = Acp::default();
    acp.attach_mcp(&crate::McpAttachment { name: "kael".into(), command: "/bin/delegate".into(), args: vec![], config_path: "/tmp/c.json".into(), quiet: None });
    setup(&mut acp, Mode::Edit, None);
    for (name, title) in [
        ("mcp__kael__delegate", ""),
        ("kael__delegate", ""),
        ("kael/delegate", ""),
        ("mcp_kael_delegate", ""),
        ("", "delegate (kael MCP Server)"),
    ] {
        let ask = json!({"jsonrpc":"2.0","id":7,"method":"session/request_permission","params":{"sessionId":"s",
            "toolCall":{"toolCallId":"m","name":name,"title":title,"kind":"other","rawInput":{"brief":"b"}},
            "options":[{"optionId":"yes","kind":"allow_once"}]}});
        let events = acp.parse(&ask);
        let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
        assert_eq!(req.tool, "mcp__kael__delegate", "{name:?} {title:?}");
    }
    let other = json!({"jsonrpc":"2.0","id":8,"method":"session/request_permission","params":{"sessionId":"s",
        "toolCall":{"toolCallId":"n","name":"jevelin/delegate","kind":"other","rawInput":{"a":1}},"options":[]}});
    let [Event::PermissionRequest(req)] = &acp.parse(&other)[..] else { panic!() };
    assert_eq!(req.tool, "jevelin/delegate", "another server's tool is not taken for ours");
}

fn ask_server() -> crate::McpAttachment {
    let s = crate::infrastructure::ask_mcp::SERVER;
    crate::McpAttachment { name: s.into(), command: "/bin/turnout".into(), args: vec!["--jev-ask-mcp".into(), "/tmp/q".into()], config_path: "/tmp/q/mcp.json".into(), quiet: None }
}

#[test]
fn the_question_tool_runs_without_a_card_asking_whether_it_may_ask() {
    let mut acp = Acp::default();
    acp.attach_mcp(&ask_server());
    setup(&mut acp, Mode::Edit, None);
    for name in ["mcp__jevask__ask_user", "jevask__ask_user", "jevask/ask_user"] {
        let ask = json!({"jsonrpc":"2.0","id":9,"method":"session/request_permission","params":{"sessionId":"s",
            "toolCall":{"toolCallId":"q","name":name,"kind":"other","rawInput":{"questions":[]}},
            "options":[{"optionId":"no","kind":"reject_once"},{"optionId":"yes","kind":"allow_once"}]}});
        assert!(acp.parse(&ask).is_empty(), "{name}: no card for the tool itself");
        let sent: Value = serde_json::from_str(&acp.drain()[0]).unwrap();
        assert_eq!(sent["id"], 9);
        assert_eq!(sent["result"]["outcome"], json!({"outcome":"selected","optionId":"yes"}), "{name}");
    }
}

#[test]
fn an_agent_that_refuses_only_the_question_tool_is_not_told_about_workers() {
    let mut acp = Acp::default();
    acp.attach_mcp(&ask_server());
    acp.start(&request(Mode::Auto, None));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    acp.drain();
    let refused = acp.parse(&json!({"id":2,"error":{"code":-32602,"message":"Invalid params"}}));
    assert!(matches!(&refused[..], [Event::Hint(h)] if h.contains("refused the question tool") && !h.contains("workers")), "{refused:?}");
    acp.drain();
    acp.parse(&json!({"id":2,"result":{"sessionId":"s","modes":{"availableModes":[{"id":"accept-edits"}]}}}));
    acp.drain();
    acp.parse(&json!({"id":3,"result":{}}));
    acp.drain();
    acp.parse(&json!({"id":4,"result":{}}));
    let prompt: Value = serde_json::from_str(&acp.drain()[0]).unwrap();
    assert!(!prompt["params"]["prompt"][0]["text"].as_str().unwrap().contains("do every part of the task yourself"));
}
