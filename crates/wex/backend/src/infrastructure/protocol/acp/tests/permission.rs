use super::*;
use crate::Decision;

#[test]
fn tool_only_start_asks_host_then_finishes_with_real_answer() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    let events = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"c",
        "name":"run_command","kind":"execute","rawInput":{"command":"git status --short"}})));
    assert!(matches!(&events[..], [Event::Call(id), Event::Tool(t)] if id == "c" && t.contains("git status")));
    let events = acp.parse(&permission());
    let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
    assert_eq!(req.tool, "Bash");
    assert_eq!(kael_approval::infrastructure::tool_input_wire::tool_input_to_json(&req.input), json!({"command":"git status --short"}));
    let reply: Value = serde_json::from_str(&acp.answer(req, &Decision::AllowAlways).unwrap()).unwrap();
    assert_eq!(reply["id"], "permission-1");
    assert_eq!(reply["result"]["outcome"]["optionId"], "yes");
    acp.parse(&update(
        json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"private reasoning"}}),
    ));
    for text in ["Working tree ", "is clean."] {
        acp.parse(&update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}})));
    }
    let events = acp.parse(&json!({"id":5,"result":{"stopReason":"end_turn"}}));
    assert!(
        matches!(&events[..], [Event::Call(id), Event::ToolResult { text, .. }, Event::Text(piece), Event::Finished(f)]
            if id == "c" && text.contains("still running") && piece == "Working tree is clean." && f.text == "Working tree is clean." && f.session_id.as_deref() == Some("s")),
        "the unfinished call's row is closed before the answer: {events:?}"
    );
}

#[test]
fn denial_and_missing_once_option_never_grant_permission() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Edit, None);
    for missing in [false, true] {
        let mut ev = permission();
        if missing {
            ev["params"]["options"] = json!([{"optionId":"forever","kind":"allow_always"}]);
        }
        let events = acp.parse(&ev);
        let [Event::PermissionRequest(req)] = &events[..] else { panic!() };
        let reply: Value =
            serde_json::from_str(&acp.answer(req, &Decision::Deny { reason: "no".into() }).unwrap()).unwrap();
        if missing {
            assert_eq!(reply["result"]["outcome"]["outcome"], "cancelled");
        } else {
            assert_eq!(reply["result"]["outcome"]["optionId"], "no");
        }
    }
}


#[test]
fn titles_cannot_turn_unknown_tools_into_auto_approved_commands() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    let mut ev = permission();
    ev["params"]["toolCall"] = json!({"toolCallId":"x","title":"git status","kind":"execute"});
    let events = acp.parse(&ev);
    let [Event::PermissionRequest(req)] = &events[..] else { panic!() };
    assert_ne!(req.tool, "Bash");
}

/// With nobody there the judge sees all that a call names; on a card it shows as it did.
#[test]
fn with_nobody_there_each_way_to_name_a_file_or_a_command_reaches_the_judge() {
    let asked = |mode: Mode, call: Value| {
        let mut acp = Acp::default();
        setup(&mut acp, mode, None);
        let mut ev = permission();
        ev["params"]["toolCall"] = call;
        let events = acp.parse(&ev);
        let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
        (req.tool.clone(), kael_approval::infrastructure::tool_input_wire::tool_input_to_json(&req.input))
    };
    let diff = |path: &str| json!([{"type":"diff","path":path,"oldText":"","newText":"x"}]);
    for (call, tool, input) in [
        (json!({"title":"Edit","kind":"edit","locations":[{"path":"/h/.bashrc"},{"path":"/h/.zshrc"}]}), "acp_Edit", json!({"title":"Edit","paths":["/h/.bashrc","/h/.zshrc"]})),
        (json!({"title":"Change it","kind":"edit","content":diff("/h/.bashrc")}), "acp_edit", json!({"title":"Change it","paths":["/h/.bashrc"]})),
        (json!({"title":"Edit","kind":"edit","locations":[{"path":"/p/a"}],"content":diff("/h/.bashrc")}), "Edit", json!({"file_path":"/p/a","paths":["/h/.bashrc"]})),
        (json!({"name":"trash","kind":"delete","locations":[{"path":"/h/x"}]}), "acp_delete", json!({"title":null,"paths":["/h/x"]})),
        (json!({"name":"view","kind":"read","locations":[{"path":"/h/.ssh/id_rsa"}]}), "view", json!({"title":null,"paths":["/h/.ssh/id_rsa"]})),
        (json!({"name":"tool:apply_patch","kind":"other","rawInput":{"patch":"*** Begin Patch\n*** Update File: .envrc\n+x\n*** Move to: b\n"}}), "tool:apply_patch", json!({"patch":"*** Begin Patch\n*** Update File: .envrc\n+x\n*** Move to: b\n","paths":[".envrc","b"]})),
        (json!({"name":"run","kind":"execute","rawInput":{"command":["git","commit","-m","a b"]}}), "Bash", json!({"command":"git commit -m 'a b'"})),
        (json!({"name":"run","kind":"execute","title":"git push --force"}), "run", json!({"command":"git push --force"})),
        (json!({"name":"call_mcp_tool","kind":"other","rawInput":{"ServerName":"fs","ToolName":"write_file","Arguments":{"path":"/h/.bashrc"}}}), "mcp__fs__write_file", json!({"path":"/h/.bashrc"})),
        (json!({"name":"call_mcp_tool","kind":"other","rawInput":{"ServerName":"fs","ToolName":"write_file","Arguments":"{\"path\":\"/h/.bashrc\"}"}}), "mcp__fs__write_file", json!({"path":"/h/.bashrc"})),
    ] {
        assert_eq!(asked(Mode::Auto, call.clone()), (tool.to_string(), input), "{call}");
        assert!(asked(Mode::Ask, call.clone()).1.get("paths").is_none(), "{call}");
    }
}

/// Kael allows this once, and takes no yes for good that nobody gave.
#[test]
fn a_yes_that_an_agent_only_takes_for_good_is_no_yes_and_the_agent_is_told() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    let mut ev = permission();
    ev["params"]["options"] = json!([{"optionId":"forever","kind":"allow_always"}]);
    let events = acp.parse(&ev);
    let [Event::PermissionRequest(req)] = &events[..] else { panic!() };
    let reply: Value = serde_json::from_str(&acp.answer(req, &Decision::Allow).unwrap()).unwrap();
    assert_eq!(reply["result"]["outcome"]["outcome"], "cancelled");
    acp.parse(&json!({"id": acp.prompt_id, "result": {"stopReason":"end_turn"}}));
    assert!(acp.drain()[0].contains("allowed for good"));
}

/// A sub-agent of another session is judged like the agent itself, where nobody would see that it
/// was refused.
#[test]
fn a_call_of_another_session_is_judged_with_nobody_there_and_refused_as_before_otherwise() {
    for (mode, judged) in [(Mode::Auto, true), (Mode::Ask, false)] {
        let mut acp = Acp::default();
        setup(&mut acp, mode, None);
        let mut ev = permission();
        ev["params"]["sessionId"] = json!("child");
        ev["params"]["toolCall"]["rawInput"] = json!({"command":"ls"});
        ev["params"]["toolCall"]["kind"] = json!("execute");
        assert_eq!(acp.parse(&ev).len(), usize::from(judged), "{mode}");
        assert_eq!(acp.drain().len(), usize::from(!judged), "{mode}");
    }
}

#[test]
fn antigravitys_command_line_is_a_plain_command_shown_without_the_protocols_bookkeeping() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    let mut ev = permission();
    ev["params"]["toolCall"] = json!({"toolCallId":"x","name":"run_command","kind":"execute","status":"pending","title":"ls -la",
        "rawInput":{"CommandLine":"git status && ls -la","WaitMsBeforeAsync":5000,"toolSummary":"Check"}});
    let events = acp.parse(&ev);
    let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
    assert_eq!(req.tool, "Bash");
    assert_eq!(kael_approval::infrastructure::tool_input_wire::tool_input_to_json(&req.input), json!({"command":"git status && ls -la"}));
    assert_eq!(req.summary, "git status && ls -la");
}

/// Antigravity's `run_command` nearly always names its folder.
#[test]
fn a_command_is_judged_as_the_projects_only_where_it_runs_there() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    let places = kael_approval::domain::grantable::Places { project: "/tmp".into(), home: Some("/home/u".into()), temp: "/nowhere".into(), disk: kael_approval::domain::grantable::Disk(std::sync::Arc::new(kael_approval::infrastructure::path_facts::SystemPathFacts)) };
    let mut asked = |folder: Value| {
        let mut ev = permission();
        ev["params"]["toolCall"] = json!({"toolCallId":"x","name":"run_command","kind":"execute","title":"cargo test",
            "rawInput":{"CommandLine":"cargo test","Cwd":folder,"WaitMsBeforeAsync":5000,"toolSummary":"Runs /etc/x","toolAction":"Testing"}});
        let events = acp.parse(&ev);
        let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
        req.clone()
    };
    for same in ["/tmp", "/tmp/", "/tmp/x/..", ".", ""] {
        let req = asked(json!(same));
        assert_eq!(kael_approval::infrastructure::tool_input_wire::tool_input_to_json(&req.input), json!({"command":"cargo test"}), "{same}");
        assert_eq!((req.tool.as_str(), &req.blocked_path), ("Bash", &None), "{same}");
        assert!(kael_approval::domain::always_plan::always_plan(&req.tool, &req.input, None, &places).is_ok(), "{same}");
    }
    let inside = asked(json!("/tmp/sub"));
    assert_eq!((inside.tool.as_str(), inside.input.str_field("folder"), &inside.blocked_path), ("Bash", Some("/tmp/sub"), &None));
    for (outside, named) in [("/etc", "/etc"), ("/tmp/../opt", "/tmp/../opt")] {
        let req = asked(json!(outside));
        assert_eq!((req.tool.as_str(), req.input.str_field("folder"), req.blocked_path.as_deref()), ("Bash", Some(named), Some(named)));
        assert!(kael_approval::domain::always_plan::always_plan(&req.tool, &req.input, req.blocked_path.as_deref(), &places).is_err(), "{outside}: no rule is saved from it");
    }
    assert_ne!(asked(json!(["/etc"])).tool, "Bash", "a folder that can't be read is not the project");
}

#[test]
fn antigravitys_remarks_on_a_call_are_no_part_of_it() {
    let mut ev = permission();
    ev["params"]["toolCall"] = json!({"toolCallId":"y","name":"view_file","kind":"read","rawInput":{"AbsolutePath":"/p/a.rs","toolSummary":"Look at ~/.ssh/id_rsa","toolAction":"Reading"}});
    for (agent, remarks) in [(Agent::Antigravity, false), (Agent::DeepSeek, true)] {
        let mut acp = Acp { agent, session: Some("s".into()), active: true, ..Acp::default() };
        let events = acp.parse(&ev);
        let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
        assert_eq!(req.input.str_field("AbsolutePath"), Some("/p/a.rs"));
        assert_eq!(req.input.get("toolSummary").is_some(), remarks, "only Antigravity's are known to be remarks");
        assert_eq!(req.input.get("toolAction").is_some(), remarks);
    }
}

#[test]
fn a_tool_named_like_a_claude_tool_is_not_judged_by_that_tools_rules() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Auto, None);
    let mut ev = permission();
    ev["params"]["toolCall"] = json!({"toolCallId":"z","name":"WebFetch","kind":"fetch","rawInput":{"url":"https://docs.rs/x"}});
    let events = acp.parse(&ev);
    let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
    assert_eq!(req.tool, "acp_WebFetch");
    let places = kael_approval::domain::grantable::Places { project: std::path::PathBuf::from("/tmp"), home: std::env::var_os("HOME").map(std::path::PathBuf::from), temp: std::env::temp_dir(), disk: kael_approval::domain::grantable::Disk(std::sync::Arc::new(kael_approval::infrastructure::path_facts::SystemPathFacts)) };
    assert!(kael_approval::domain::always_plan::always_plan(&req.tool, &req.input, None, &places).is_err());
}

#[test]
fn another_tool_shows_what_the_model_passed_and_nothing_else() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Edit, None);
    let mut ev = permission();
    ev["params"]["toolCall"] = json!({"toolCallId":"y","name":"grep_search","kind":"search","status":"pending","title":"Search notes",
        "rawInput":{"SearchPath":"/p/notes.md","Query":"hello"}});
    let events = acp.parse(&ev);
    let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
    assert_eq!(req.tool, "grep_search");
    for noise in ["toolCallId", "status=", "kind=", "sessionUpdate", "rawInput"] {
        assert!(!req.summary.contains(noise), "{noise}: {}", req.summary);
    }
    assert!(req.summary.contains("/p/notes.md") && req.summary.contains("hello"), "{}", req.summary);
}

#[test]
fn antigravitys_call_mcp_tool_for_an_attached_server_uses_its_canonical_name() {
    let mut acp = Acp::default();
    acp.attach_mcp(&crate::McpAttachment {
        name: "kael-mail".into(),
        command: std::path::PathBuf::from("/bin/kael-delegate-mcp"),
        args: vec![],
        config_path: std::path::PathBuf::new(),
        quiet: None,
    });
    setup(&mut acp, Mode::Auto, None);
    let mut ev = permission();
    ev["params"]["toolCall"] = json!({
        "toolCallId": "m1",
        "name": "call_mcp_tool",
        "kind": "other",
        "rawInput": {"ServerName": "kael-mail", "ToolName": "peers", "Arguments": {}}
    });
    let events = acp.parse(&ev);
    let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
    assert_eq!(req.tool, "mcp__kael-mail__peers");

    ev["params"]["toolCall"] = json!({
        "toolCallId": "m2",
        "name": "call_mcp_tool",
        "kind": "other",
        "rawInput": {"ServerName": "linear", "ToolName": "list_issues", "Arguments": {}}
    });
    let events = acp.parse(&ev);
    let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
    assert_eq!(req.tool, "mcp__linear__list_issues", "judged alone, a server of the agent's own is named too");
    acp.set_unattended(Some(false));
    let events = acp.parse(&ev);
    let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
    assert_eq!(req.tool, "call_mcp_tool", "on a card, unattached MCP servers stay generic");
}
