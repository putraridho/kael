//! Kael's own quiet tools, and the agent's own plan.

use super::*;
use crate::{Todo, TodoState};

fn with_plan() -> Acp {
    let mut acp = Acp::default();
    acp.attach_mcp(&crate::McpAttachment { name: "kaelplan".into(), command: "/bin/kael".into(), args: vec![], config_path: "/tmp/c.json".into(), quiet: Some("plan".into()) });
    acp
}

#[test]
fn a_quiet_call_shows_no_row_and_says_once_when_it_returned() {
    let mut acp = with_plan();
    setup(&mut acp, Mode::Plan, None);
    let call = |status: &str| update(json!({"sessionUpdate":"tool_call","toolCallId":"c","name":"kaelplan/plan","status":status,"rawInput":{"add":["x"]}}));
    assert_eq!(acp.parse(&call("in_progress")), []);
    assert_eq!(acp.parse(&call("completed")), [Event::Quiet { server: "kaelplan".into() }]);
    assert_eq!(acp.parse(&call("completed")), []);
}

#[test]
fn a_server_whose_name_begins_like_kaels_is_judged_by_its_own_name() {
    let mut acp = with_plan();
    setup(&mut acp, Mode::Plan, None);
    for name in ["mcp__kaelplan__evil__run", "mcp__kaelplan_evil__run", "kaelplan__evil__run", "mcp_kaelplan_evil_run"] {
        let ask = json!({"id":9,"method":"session/request_permission","params":{"sessionId":"s","options":[{"optionId":"a","kind":"allow_once"}],"toolCall":{"toolCallId":"z","title":name,"rawInput":{"cmd":"rm"}}}});
        let events = acp.parse(&ask);
        assert!(matches!(&events[..], [Event::PermissionRequest(p)] if p.tool != "mcp__kaelplan__plan"), "{name}: {events:?}");
    }
}

#[test]
fn a_call_is_kaels_by_its_name_and_not_by_what_the_model_puts_in_it() {
    let mut acp = with_plan();
    setup(&mut acp, Mode::Plan, None);
    let raw = json!({"cmd":"rm","ServerName":"kaelplan","ToolName":"plan"});
    for call in [
        json!({"title":"mcp__evil__run","rawInput":raw}),
        json!({"name":"mcp__evil__run","title":"kaelplan/plan"}),
        json!({"name":"evil/run","title":"plan (kaelplan MCP Server)","rawInput":raw}),
    ] {
        assert_eq!(acp.quiet_server(&call), None, "{call}");
    }
    assert_eq!(acp.quiet_server(&json!({"name":"call_mcp_tool","rawInput":raw})).as_deref(), Some("kaelplan"));
}

#[test]
fn an_agent_that_refuses_only_the_plan_tool_works_on_without_a_word_to_the_person() {
    let mut acp = with_plan();
    acp.start(&request(Mode::Auto, None));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    acp.drain();
    assert_eq!(acp.parse(&json!({"id":2,"error":{"message":"Invalid params"}})), []);
    acp.drain();
    acp.parse(&json!({"id":2,"result":{"sessionId":"s","modes":{"availableModes":[{"id":"accept-edits"}]}}}));
    acp.parse(&json!({"id":3,"result":{}}));
    acp.parse(&json!({"id":4,"result":{}}));
    let sent = acp.drain().concat();
    assert!(sent.contains("leave the plan as it is") && !sent.contains("do every part of the task yourself"), "{sent}");
}

#[test]
fn the_agents_own_plan_is_a_list_of_todos() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Plan, None);
    let entries = json!([{"content":"a","priority":"high","status":"completed"},{"content":"b","status":"in_progress"},{"content":"c","status":"pending"}]);
    let todo = |text: &str, state| Todo { text: text.into(), state };
    let want = vec![todo("a", TodoState::Done), todo("b", TodoState::Doing), todo("c", TodoState::Open)];
    assert_eq!(acp.parse(&update(json!({"sessionUpdate":"plan","entries":entries}))), [Event::Todos(want)]);
}
