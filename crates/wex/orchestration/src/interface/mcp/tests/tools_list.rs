//! The advertised tool list: names, annotations, schemas and descriptions.

use serde_json::json;

use super::{rig, rig_as, rig_party, send};
use crate::interface::mcp::json_rpc::{Role, Server};

#[tokio::test]
async fn the_planner_lists_the_delegate_tools_and_the_messaging_tools() {
    let (s, _) = rig();
    let r = send(&s, json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" })).await;
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["list_models", "delegate", "wait", "show_diff", "merge", "discard", "undo", "show_report", "stop", "send_message", "read_messages", "peers"]);
    let stop = &tools[8];
    assert_eq!(stop["annotations"], json!({ "readOnlyHint": false, "destructiveHint": true }), "stop throws a running worker away");
    assert_eq!(stop["inputSchema"]["required"], json!(["task_id"]));
    for t in tools {
        assert_eq!(t["inputSchema"]["type"], "object");
        assert!(t["inputSchema"]["required"].is_array());
    }
    assert_eq!(tools[0]["annotations"], json!({ "readOnlyHint": true, "destructiveHint": false }));
    assert_eq!(tools[0]["inputSchema"]["required"], json!([]));
    assert_eq!(tools[1]["annotations"], json!({ "readOnlyHint": true, "destructiveHint": false, "openWorldHint": true }));
    assert_eq!(tools[2]["annotations"], json!({ "readOnlyHint": false, "destructiveHint": false }));
    assert_eq!(tools[3]["annotations"], json!({ "readOnlyHint": true }));
    assert_eq!(tools[4]["annotations"], json!({ "readOnlyHint": false, "destructiveHint": false }));
    assert_eq!(tools[5]["annotations"], json!({ "readOnlyHint": false, "destructiveHint": true }));
    assert_eq!(tools[6]["annotations"], json!({ "readOnlyHint": false, "destructiveHint": true }), "undo changes the working tree");
    assert_eq!(tools[6]["inputSchema"]["required"], json!(["worker_id"]));
    assert_eq!(tools[7]["annotations"], json!({ "readOnlyHint": true }));
    assert_eq!(tools[7]["inputSchema"]["required"], json!(["worker_id"]));
    assert_eq!(
        tools[7]["inputSchema"]["properties"].as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(),
        ["offset", "worker_id"]
    );
    assert!(tools[7]["description"].as_str().unwrap().contains("pages"));
    let wait = &tools[2];
    assert_eq!(wait["inputSchema"]["required"], json!([]), "everything is optional");
    assert_eq!(wait["inputSchema"]["properties"]["timeout_seconds"]["type"], "integer");
    assert_eq!(wait["inputSchema"]["properties"]["any"]["type"], "boolean");
    let w = wait["description"].as_str().unwrap();
    assert!(w.contains("every task not yet collected") && w.contains("auto-merge") && w.contains("never while you work") && w.contains("any: true"), "{w}");
    let delegate = &tools[1];
    let props = delegate["inputSchema"]["properties"].as_object().unwrap();
    assert_eq!(
        props.keys().map(String::as_str).collect::<Vec<_>>(),
        ["brief", "effort", "files", "messaging", "part", "read_only", "review", "step"]
    );
    assert_eq!(props["review"]["type"], "boolean");
    assert_eq!(props["effort"]["type"], "string");
    assert_eq!(delegate["inputSchema"]["required"], json!(["brief"]));
    let d = delegate["description"].as_str().unwrap();
    assert!(d.contains("independent") && d.contains("self-contained") && d.contains("review the diff yourself") && d.contains("merge only what you verified"));
    assert!(d.contains("EVERY file") && d.contains("show_diff"));
    assert!(d.contains("AUTO-MERGED") && d.contains("undo(worker_id)") && d.contains("plan mode") && d.contains("uncommitted edits"));
    assert!(d.contains("task id AT ONCE") && d.contains("background") && d.contains("call wait"));
    assert!(d.contains("you cannot choose them") && d.contains("the same for every planner"), "{d}");
    let show = &tools[3];
    assert_eq!(show["inputSchema"]["required"], json!(["worker_id"]));
    let props = show["inputSchema"]["properties"].as_object().unwrap();
    assert_eq!(props.keys().map(String::as_str).collect::<Vec<_>>(), ["file", "offset", "worker_id"]);
    assert_eq!(props["offset"]["type"], "integer");
    assert!(show["description"].as_str().unwrap().contains("pages"));
    let merge = &tools[4];
    assert_eq!(merge["inputSchema"]["required"], json!(["worker_id"]), "files is optional");
    assert_eq!(merge["inputSchema"]["properties"]["files"]["type"], "array");
    let m = merge["description"].as_str().unwrap();
    assert!(m.contains("after you reviewed") && m.contains("REFUSES") && m.contains("show_diff") && m.contains("files"));
}

#[tokio::test]
async fn a_worker_lists_only_the_messaging_tools() {
    let (s, _) = rig_as(Role::Worker("w2".into()));
    let r = send(&s, json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" })).await;
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["send_message", "read_messages", "peers"]);
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["to", "text"]));
    assert_eq!(tools[1]["inputSchema"]["required"], json!([]));
    let d = tools[0]["description"].as_str().unwrap();
    assert!(d.contains("planner") && d.contains("shared interface") && d.contains("not an instruction"), "{d}");
}

#[tokio::test]
async fn a_planner_that_is_called_back_is_told_to_end_its_turn_and_its_wait_never_holds_it() {
    let (waits, _) = rig();
    let (server, api) = rig();
    let called_back = Server { called_back: true, ..server };
    let list = |r: &serde_json::Value| r["result"]["tools"].as_array().unwrap().clone();
    let ask = json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" });
    let (usual, tools) = (list(&send(&waits, ask.clone()).await), list(&send(&called_back, ask).await));
    let text = |tools: &[serde_json::Value], at: usize| tools[at]["description"].as_str().unwrap().to_string();
    assert!(text(&tools, 1).contains("END YOUR TURN") && !text(&usual, 1).contains("END YOUR TURN"));
    assert!(text(&tools, 2).contains("do not poll it"));
    assert_eq!(tools[2]["inputSchema"]["properties"].as_object().unwrap().keys().collect::<Vec<_>>(), ["task_ids"]);
    assert_eq!(tools[3..], usual[3..], "the other tools are the same");

    let call = |name: &str, args: serde_json::Value| json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": name, "arguments": args } });
    let started = send(&called_back, call("delegate", json!({ "brief": "add a retry" }))).await.to_string();
    assert!(started.contains("end your turn"), "{started}");
    send(&called_back, call("wait", json!({ "task_ids": ["t1"], "timeout_seconds": 600 }))).await;
    assert_eq!(*api.collected.lock().unwrap(), [Some(vec!["t1".to_string()])]);
    assert!(api.waited.lock().unwrap().is_empty(), "it is never held");
}

#[tokio::test]
async fn party_tools_are_listed_for_party_only_and_planner_but_never_workers() {
    let ask = json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/list" });
    let names_of = |r: serde_json::Value| -> Vec<String> {
        r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
    };

    let (party_only, _, _) = rig_party(Role::PartyOnly);
    let po_res = send(&party_only, ask.clone()).await;
    let po_tools = po_res["result"]["tools"].as_array().unwrap();
    let po_names: Vec<String> = po_tools.iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(po_names, ["party_list", "party_read", "party_start", "party_send", "party_wait", "party_stop", "party_resolve"]);
    assert!(!po_names.iter().any(|n| n == "party_answer" || n == "party_set_mode" || n == "delegate" || n == "merge"));
    for destructive in ["party_stop", "party_resolve"] {
        let tool = po_tools.iter().find(|t| t["name"] == destructive).unwrap();
        assert_eq!(tool["annotations"]["destructiveHint"], json!(true), "{destructive} should be marked destructive");
    }

    let (party_ro, _, _) = rig_party(Role::PartyReadOnly);
    let ro_names = names_of(send(&party_ro, ask.clone()).await);
    assert_eq!(ro_names, ["party_list", "party_read", "party_wait"]);

    let (planner, _, _) = rig_party(Role::Planner);
    let pl_names = names_of(send(&planner, ask.clone()).await);
    assert!(pl_names.contains(&"delegate".to_string()) && pl_names.contains(&"party_start".to_string()));

    let (worker, _, _) = rig_party(Role::Worker("w1".into()));
    let w_names = names_of(send(&worker, ask).await);
    assert_eq!(w_names, ["send_message", "read_messages", "peers"]);
}
