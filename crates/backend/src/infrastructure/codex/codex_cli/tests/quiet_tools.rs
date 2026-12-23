//! Kael's own quiet tools, and Codex's own plan.

use crate::domain::event::without_calls;
use super::*;
use crate::{Todo, TodoState};
use kael_approval::domain::mode::Mode;
use serde_json::{json, Value};

fn with_plan() -> CodexBackend {
    let mut b = backend();
    b.attach_mcp(&McpAttachment { name: "kaelplan".into(), command: "/bin/kael".into(), args: vec!["--serve-plan".into()], config_path: "/x.json".into(), quiet: Some("plan".into()) });
    b
}

fn item(method: &str, server: &str) -> String {
    json!({"method":method,"params":{"threadId":"t","item":{"type":"mcpToolCall","id":"i","server":server,"tool":"plan","arguments":{},"status":"completed"}}}).to_string()
}

#[test]
fn a_quiet_server_needs_no_approval_in_any_mode() {
    let mut b = with_plan();
    b.attach_mcp(&McpAttachment { name: "kael".into(), command: "/bin/delegate_mcp".into(), args: vec![], config_path: "/y.json".into(), quiet: None });
    for mode in [Mode::Ask, Mode::Edit, Mode::Auto, Mode::Plan] {
        let servers = b.mcp_config(mode).unwrap();
        assert_eq!(servers["kaelplan"]["default_tools_approval_mode"], "approve", "{mode}");
        assert_eq!(servers["kael"]["default_tools_approval_mode"] == "approve", matches!(mode, Mode::Edit | Mode::Auto), "{mode}");
    }
}

#[test]
fn a_quiet_call_shows_no_row_and_says_when_it_returned() {
    let b = with_plan();
    open_thread(&b, &req(None));
    assert_eq!(without_calls(b.parse_line(&item("item/started", "kaelplan"))), []);
    assert_eq!(without_calls(b.parse_line(&item("item/completed", "kaelplan"))), [Event::Quiet { server: "kaelplan".into() }]);
    assert!(matches!(&without_calls(b.parse_line(&item("item/started", "linear")))[..], [Event::Tool(_)]));
}

#[test]
fn codexs_own_plan_is_a_list_of_todos() {
    let b = backend();
    open_thread(&b, &req(None));
    let plan: Value = json!({"method":"turn/plan/updated","params":{"threadId":"t","turnId":"u","explanation":null,
        "plan":[{"step":"a","status":"completed"},{"step":"b","status":"inProgress"},{"step":"c","status":"pending"}]}});
    let todo = |text: &str, state| Todo { text: text.into(), state };
    assert_eq!(b.parse_line(&plan.to_string()), [Event::Todos(vec![todo("a", TodoState::Done), todo("b", TodoState::Doing), todo("c", TodoState::Open)])]);
}
