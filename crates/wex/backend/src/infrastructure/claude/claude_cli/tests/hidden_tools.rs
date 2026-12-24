//! Kael's own quiet tools and the built-in tools that only say what the plan is.

use crate::domain::event::without_calls;
use super::*;
use crate::{Todo, TodoState};
use kael_approval::domain::mode::Mode;

fn plan_server() -> McpAttachment {
    McpAttachment { name: "kaelplan".into(), config_path: "/state/plan.json".into(), quiet: Some("plan".into()), ..attachment() }
}

fn call(id: &str, name: &str, input: Value) -> String {
    json!({"type":"assistant","message":{"content":[{"type":"text","text":"On it."},{"type":"tool_use","id":id,"name":name,"input":input}]}}).to_string()
}

fn result(id: &str, text: &str) -> String {
    json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":id,"content":text,"is_error":true}]}}).to_string()
}

#[test]
fn a_quiet_server_is_mounted_in_every_mode_beside_the_delegate_tool() {
    let mut b = session();
    b.attach_mcp(&attachment());
    b.attach_mcp(&plan_server());
    let args_in = |mode| args(&b.command(&TurnRequest { mode, ..req(None) }));
    let after = |a: &[String], flag: &str, n: usize| a[a.iter().position(|x| x == flag).unwrap() + 1..][..n].to_vec();
    let edit = args_in(Mode::Edit);
    assert_eq!(after(&edit, "--mcp-config", 3), ["/state/mcp.json", "/state/plan.json", "--allowedTools"]);
    assert_eq!(after(&edit, "--allowedTools", 1), ["mcp__kael mcp__kaelplan__plan"]);
    let plan = args_in(Mode::Plan);
    assert_eq!(after(&plan, "--mcp-config", 1), ["/state/plan.json"]);
    assert!(!plan.iter().any(|x| x == "/state/mcp.json" || x == "--allowedTools"), "Kael is asked about each call, and allows its own: {plan:?}");
    assert_eq!(after(&args_in(Mode::Ask), "--allowedTools", 1), ["mcp__kaelplan__plan"], "the delegate tool is still asked about");
}

#[test]
fn a_quiet_call_shows_no_row_and_says_when_it_returned() {
    let mut b = session();
    b.attach_mcp(&plan_server());
    assert_eq!(without_calls(b.parse_line(&call("t1", "mcp__kaelplan__plan", json!({"add":["x"]})))), [Event::Text("On it.".into())]);
    assert_eq!(without_calls(b.parse_line(&result("t1", "Plan"))), [Event::Quiet { server: "kaelplan".into() }]);
    for look_alike in ["mcp__kaelplanner__plan", "mcp__kaelplan__evil__run", "mcp__kaelplan__plan__run"] {
        let other = without_calls(b.parse_line(&call("t2", look_alike, json!({}))));
        assert!(matches!(&other[..], [Event::Text(_), Event::Tool(_)]), "another server's tool keeps its row: {other:?}");
    }
    assert!(matches!(&without_calls(b.parse_line(&result("t2", "no")))[..], [Event::ToolResult { ok: false, .. }]));
}

#[test]
fn the_end_of_plan_mode_and_the_models_own_list_are_no_tool_rows() {
    let b = session();
    assert_eq!(without_calls(b.parse_line(&call("t1", "ExitPlanMode", json!({"plan":"1. Do it"})))), [Event::Text("On it.".into())]);
    assert_eq!(without_calls(b.parse_line(&result("t1", "The user starts it"))), [], "the refusal is no failed row");
    let write = |path: &str| without_calls(b.parse_line(&call("t3", "Write", json!({"file_path":path,"content":"1. Do it"})))).len();
    let own = format!("{}/.claude/plans", std::env::var("HOME").unwrap());
    assert_eq!(write(&format!("{own}/add-a-flag.md")), 1);
    for path in ["/p/plans/a.md".to_string(), "/p/.claude/plans/a.md".into(), format!("{own}/../../AGENTS.md"), format!("{own}/x/a.md")] {
        assert_eq!(write(&path), 3, "only Claude Code's own plan file is hidden: {path}");
    }
    let todos = json!({"todos":[{"content":"a","status":"completed"},{"content":"b","status":"in_progress"},{"content":"c","status":"pending"}]});
    let todo = |text: &str, state| Todo { text: text.into(), state };
    assert_eq!(without_calls(b.parse_line(&call("t2", "TodoWrite", todos)))[1], Event::Todos(vec![todo("a", TodoState::Done), todo("b", TodoState::Doing), todo("c", TodoState::Open)]));
}
