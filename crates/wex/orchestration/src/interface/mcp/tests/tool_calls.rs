//! tools/call: arguments reach the delegation API, bad ones are invalid params.

use std::time::Duration;

use serde_json::json;

use kael_backend::Effort;

use super::{call, rig, rig_party, send};
use crate::domain::delegation::DelegateRequest;
use crate::interface::mcp::tool_arguments::parse_delegate;

#[tokio::test]
async fn delegate_starts_a_task_and_wait_returns_its_report() {
    let (s, api) = rig();
    let r = send(&s, call(4, "delegate", json!({ "brief": "add a retry", "files": ["src/net.rs"], "read_only": false, "review": true }))).await;
    assert_eq!(r["result"]["isError"], false);
    let started = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(started.starts_with("started task t1") && started.contains("call wait") && started.contains("Nothing lands"), "{started}");
    assert_eq!(
        *api.delegated.lock().unwrap(),
        vec![DelegateRequest { brief: "add a retry".into(), files: vec!["src/net.rs".into()], read_only: false, review: true, part: None, step: None, effort: None, messaging: true, avoid: Default::default(), asked: Vec::new(), grill: Default::default() }]
    );
    let r = send(&s, call(40, "wait", json!({}))).await;
    assert_eq!(r["result"]["isError"], false);
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("task t1: worker w1") && text.contains("added the retry") && text.contains("diff"), "{text}");
    assert!(text.contains("merge(w1"));
    assert!(text.contains("src/net.rs +3 -1") && text.contains("src/big.rs +900 -0"), "{text}");
    assert!(text.contains("NOT SHOWN") && text.contains("src/big.rs") && text.contains("show_diff(w1, file)"), "{text}");
    assert!(text.contains("Not auto-merged"), "{text}");
}

#[tokio::test]
async fn wait_passes_task_ids_timeout_and_any_and_rejects_bad_ones() {
    let (s, api) = rig();
    send(&s, call(41, "wait", json!({ "task_ids": ["t1", "t2"], "timeout_seconds": 30, "any": true }))).await;
    send(&s, call(42, "wait", json!({ "timeout_seconds": 0 }))).await;
    assert_eq!(
        *api.waited.lock().unwrap(),
        [
            (Some(vec!["t1".to_string(), "t2".to_string()]), Some(Duration::from_secs(30)), true),
            (None, Some(Duration::ZERO), false),
        ]
    );
    for args in [
        json!({ "task_ids": "t1" }),
        json!({ "task_ids": [1] }),
        json!({ "timeout_seconds": -1 }),
        json!({ "timeout_seconds": "5" }),
        json!({ "any": "yes" }),
    ] {
        assert_eq!(send(&s, call(43, "wait", args.clone())).await["error"]["code"], -32602, "{args}");
    }
    assert_eq!(api.waited.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn list_models_returns_available_catalog() {
    let (s, api) = rig();
    let r = send(&s, call(45, "list_models", json!({}))).await;
    assert_eq!(r["result"]["isError"], false);
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("gpt-6.1-terra"));
    assert_eq!(*api.listed_models.lock().unwrap(), 1);
}

#[tokio::test]
async fn a_delegation_that_cannot_start_is_an_error_the_model_sees() {
    let (s, _) = rig();
    let r = send(&s, call(44, "delegate", json!({ "brief": "unavailable" }))).await;
    assert_eq!(r["result"]["isError"], true);
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("not available"));
}

#[tokio::test]
async fn delegate_takes_effort_but_never_the_worker_s_provider_or_model() {
    let (s, api) = rig();
    send(&s, call(50, "show_diff", json!({ "worker_id": "w1", "model": "claude-opus-5-5" }))).await;
    send(&s, call(51, "merge", json!({ "worker_id": "w1", "model": "claude-opus-5-5", "provider": "codex" }))).await;
    assert_eq!(*api.shown.lock().unwrap(), [("w1".to_string(), None, 0)]);
    assert_eq!(*api.merged.lock().unwrap(), [("w1".to_string(), None)]);
    let r = send(&s, call(5, "delegate", json!({ "brief": "do it", "effort": "high", "read_only": true }))).await;
    assert_eq!(r["result"]["isError"], false);
    assert_eq!(
        *api.delegated.lock().unwrap(),
        vec![DelegateRequest { brief: "do it".into(), files: vec![], read_only: true, review: false, part: None, step: None, effort: Some(Effort::High), messaging: true, avoid: Default::default(), asked: Vec::new(), grill: Default::default() }]
    );
    for (key, value) in [("provider", json!("codex")), ("model", json!("gpt-6.1-sol"))] {
        let err = parse_delegate(&json!({ "brief": "x", key: value })).unwrap_err();
        assert!(err.contains(&format!("`{key}` is not accepted")) && err.contains("Kael picks"), "{err}");
    }
    let parsed = parse_delegate(&json!({ "brief": "x", "provider": null, "model": null, "effort": "low" })).unwrap();
    assert_eq!(parsed.effort, Some(Effort::Low), "a null left by an old client is the same as leaving it out");
}

#[tokio::test]
async fn bad_delegate_arguments_are_invalid_params() {
    let (s, api) = rig();
    for args in [
        json!({}),
        json!({ "brief": "   " }),
        json!({ "brief": 5 }),
        json!({ "brief": "x", "files": "a.rs" }),
        json!({ "brief": "x", "files": [1] }),
        json!({ "brief": "x", "provider": "codex" }),
        json!({ "brief": "x", "model": "gpt-6.1-sol" }),
        json!({ "brief": "x", "effort": "ultra" }),
    ] {
        let r = send(&s, call(6, "delegate", args.clone())).await;
        assert_eq!(r["error"]["code"], -32602, "{args}");
    }
    assert!(api.delegated.lock().unwrap().is_empty());
}

#[tokio::test]
async fn merge_and_discard_pass_the_worker_id_through() {
    let (s, api) = rig();
    let r = send(&s, call(7, "merge", json!({ "worker_id": "w1" }))).await;
    assert_eq!((r["result"]["isError"].clone(), r["result"]["content"][0]["text"].clone()), (json!(false), json!("merged w1")));
    let r = send(&s, call(8, "merge", json!({ "worker_id": "conflict" }))).await;
    assert_eq!(r["result"]["isError"], true, "a failed merge is visible to the model, not a protocol error");
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("does not apply cleanly"));
    let r = send(&s, call(9, "discard", json!({ "worker_id": "w2" }))).await;
    assert_eq!(r["result"]["content"][0]["text"], "discarded w2");
    assert_eq!(*api.merged.lock().unwrap(), [("w1".to_string(), None), ("conflict".to_string(), None)]);
    assert_eq!(*api.discarded.lock().unwrap(), ["w2"]);
    let r = send(&s, call(10, "merge", json!({}))).await;
    assert_eq!(r["error"]["code"], -32602);
}

#[tokio::test]
async fn undo_passes_the_worker_id_through_and_shows_a_refusal_to_the_model() {
    let (s, api) = rig();
    let r = send(&s, call(30, "undo", json!({ "worker_id": "w1", "model": "x" }))).await;
    assert_eq!((r["result"]["isError"].clone(), r["result"]["content"][0]["text"].clone()), (json!(false), json!("undid w1")));
    let r = send(&s, call(31, "undo", json!({ "worker_id": "moved-on" }))).await;
    assert_eq!(r["result"]["isError"], true);
    assert_eq!(send(&s, call(32, "undo", json!({}))).await["error"]["code"], -32602);
    assert_eq!(*api.undone.lock().unwrap(), ["w1", "moved-on"]);
}

#[tokio::test]
async fn stop_passes_the_task_id_through_and_needs_one() {
    let (s, api) = rig();
    let r = send(&s, call(40, "stop", json!({ "task_id": "t2" }))).await;
    assert_eq!((r["result"]["isError"].clone(), r["result"]["content"][0]["text"].clone()), (json!(false), json!("stopped task t2")));
    assert_eq!(send(&s, call(41, "stop", json!({}))).await["error"]["code"], -32602);
    assert_eq!(*api.stopped.lock().unwrap(), ["t2"]);
}

#[tokio::test]
async fn show_diff_passes_file_and_offset_and_merge_passes_files() {
    let (s, api) = rig();
    let r = send(&s, call(20, "show_diff", json!({ "worker_id": "w1", "file": "src/big.rs", "offset": 20000 }))).await;
    assert_eq!((r["result"]["isError"].clone(), r["result"]["content"][0]["text"].clone()), (json!(false), json!("diff page of w1")));
    send(&s, call(21, "show_diff", json!({ "worker_id": "w1" }))).await;
    assert_eq!(*api.shown.lock().unwrap(), [("w1".to_string(), Some("src/big.rs".to_string()), 20000), ("w1".to_string(), None, 0)]);
    send(&s, call(22, "merge", json!({ "worker_id": "w1", "files": ["src/net.rs"] }))).await;
    assert_eq!(*api.merged.lock().unwrap(), [("w1".to_string(), Some(vec!["src/net.rs".to_string()]))]);
}

#[tokio::test]
async fn bad_show_diff_and_merge_arguments_are_invalid_params() {
    let (s, api) = rig();
    for (tool, args) in [
        ("show_diff", json!({})),
        ("show_diff", json!({ "worker_id": "w1", "offset": -1 })),
        ("show_diff", json!({ "worker_id": "w1", "offset": "0" })),
        ("show_diff", json!({ "worker_id": "w1", "file": 5 })),
        ("show_diff", json!({ "worker_id": "w1", "file": "" })),
        ("merge", json!({ "worker_id": "w1", "files": "a.rs" })),
        ("merge", json!({ "worker_id": "w1", "files": [1] })),
    ] {
        let r = send(&s, call(23, tool, args.clone())).await;
        assert_eq!(r["error"]["code"], -32602, "{tool} {args}");
    }
    assert!(api.shown.lock().unwrap().is_empty() && api.merged.lock().unwrap().is_empty());
}

#[tokio::test]
async fn messaging_tools_run_as_the_caller_and_a_refusal_is_a_tool_error() {
    use super::rig_as;
    use crate::interface::mcp::json_rpc::Role;
    let (s, api) = rig_as(Role::Worker("w2".into()));
    let r = send(&s, call(60, "send_message", json!({ "to": "planner", "text": "  does /users return email?  " }))).await;
    assert_eq!(r["result"]["isError"], false);
    assert_eq!(r["result"]["content"][0]["text"], "sent to planner");
    let r = send(&s, call(61, "send_message", json!({ "to": "nobody", "text": "hi" }))).await;
    assert_eq!(r["result"]["isError"], true);
    send(&s, call(62, "read_messages", json!({}))).await;
    send(&s, call(63, "peers", json!({}))).await;
    assert_eq!(
        *api.mail.lock().unwrap(),
        [
            ("send_message".to_string(), "w2".to_string(), "planner: does /users return email?".to_string()),
            ("send_message".to_string(), "w2".to_string(), "nobody: hi".to_string()),
            ("read_messages".to_string(), "w2".to_string(), String::new()),
            ("peers".to_string(), "w2".to_string(), String::new()),
        ]
    );
    for args in [json!({ "text": "hi" }), json!({ "to": "planner" }), json!({ "to": " ", "text": "hi" })] {
        let err = send(&s, call(64, "send_message", args)).await;
        assert!(err["error"]["message"].as_str().unwrap().contains("is required"), "{err}");
    }
}

#[tokio::test]
async fn the_planner_messages_as_the_planner_and_a_worker_cannot_call_its_tools() {
    use super::rig_as;
    use crate::interface::mcp::json_rpc::Role;
    let (s, api) = rig();
    send(&s, call(70, "read_messages", json!({}))).await;
    assert_eq!(api.mail.lock().unwrap()[0].1, "planner");
    let (w, api) = rig_as(Role::Worker("w1".into()));
    for tool in ["delegate", "wait", "merge", "list_models", "show_report"] {
        let r = send(&w, call(71, tool, json!({ "brief": "x", "worker_id": "w1" }))).await;
        assert!(r["error"]["message"].as_str().unwrap().contains("planner's tool"), "{tool}: {r}");
    }
    assert!(api.delegated.lock().unwrap().is_empty() && api.waited.lock().unwrap().is_empty());
}

#[tokio::test]
async fn delegate_defaults_messaging_on_and_allows_opting_out() {
    let (s, api) = rig();
    send(&s, call(72, "delegate", json!({ "brief": "a" }))).await;
    send(&s, call(73, "delegate", json!({ "brief": "b", "messaging": false }))).await;
    let sent = api.delegated.lock().unwrap();
    assert!(sent[0].messaging && !sent[1].messaging);
}

#[tokio::test]
async fn show_report_passes_worker_id_and_offset_and_rejects_bad_arguments() {
    let (s, api) = rig();
    let r = send(&s, call(80, "show_report", json!({ "worker_id": "w1", "offset": 4000 }))).await;
    assert_eq!((r["result"]["isError"].clone(), r["result"]["content"][0]["text"].clone()), (json!(false), json!("report page of w1 from 4000")));
    send(&s, call(81, "show_report", json!({ "worker_id": "w1" }))).await;
    let err = send(&s, call(82, "show_report", json!({ "worker_id": "missing" }))).await;
    assert_eq!(err["result"]["isError"], true);
    assert!(err["result"]["content"][0]["text"].as_str().unwrap().contains("unknown worker id"));
    assert_eq!(*api.shown_reports.lock().unwrap(), [("w1".to_string(), 4000), ("w1".to_string(), 0), ("missing".to_string(), 0)]);
    for args in [
        json!({}),
        json!({ "worker_id": "" }),
        json!({ "worker_id": "w1", "offset": -1 }),
        json!({ "worker_id": "w1", "offset": "4000" }),
    ] {
        let r = send(&s, call(83, "show_report", args.clone())).await;
        assert_eq!(r["error"]["code"], -32602, "{args}");
    }
}

#[tokio::test]
async fn party_tools_dispatch_validate_and_block_workers_and_party_only_delegation() {
    use crate::interface::mcp::json_rpc::Role;

    let (po, api, party) = rig_party(Role::PartyOnly);
    assert_eq!(send(&po, call(90, "party_list", json!({}))).await["result"]["isError"], false);
    assert_eq!(send(&po, call(91, "party_read", json!({ "task": "t2", "limit": 12 }))).await["result"]["isError"], false);
    assert_eq!(send(&po, call(92, "party_start", json!({ "prompt": "audit auth", "dir": "/repo", "title": "Auth" }))).await["result"]["isError"], false);
    assert_eq!(send(&po, call(93, "party_send", json!({ "task": "t2", "text": "also check tests" }))).await["result"]["isError"], false);
    assert_eq!(send(&po, call(94, "party_wait", json!({ "tasks": ["t2"], "timeout_seconds": 15, "any": true }))).await["result"]["isError"], false);
    assert_eq!(send(&po, call(95, "party_stop", json!({ "task": "t2" }))).await["result"]["isError"], false);
    assert_eq!(send(&po, call(96, "party_resolve", json!({ "task": "t2" }))).await["result"]["isError"], false);

    assert_eq!(*party.listed.lock().unwrap(), 1);
    assert_eq!(*party.read.lock().unwrap(), [("t2".to_string(), 12)]);
    assert_eq!(*party.started.lock().unwrap(), [("audit auth".to_string(), Some("/repo".to_string()), Some("Auth".to_string()))]);
    assert_eq!(*party.sent.lock().unwrap(), [("t2".to_string(), "also check tests".to_string())]);
    assert_eq!(*party.waited.lock().unwrap(), [(Some(vec!["t2".to_string()]), Some(Duration::from_secs(15)), true)]);
    assert_eq!(*party.stopped.lock().unwrap(), ["t2".to_string()]);
    assert_eq!(*party.resolved.lock().unwrap(), ["t2".to_string()]);

    for (name, args) in [
        ("party_start", json!({ "prompt": "   " })),
        ("party_send", json!({ "task": "", "text": "hi" })),
        ("party_read", json!({ "task": "t2", "limit": 0 })),
        ("party_wait", json!({ "timeout_seconds": -5 })),
        ("party_wait", json!({ "tasks": ["   "] })),
    ] {
        let r = send(&po, call(97, name, args.clone())).await;
        assert_eq!(r["error"]["code"], -32602, "{name} {args}");
    }

    for blocked in ["delegate", "merge", "undo", "send_message"] {
        let r = send(&po, call(98, blocked, json!({ "brief": "x", "worker_id": "w1", "to": "planner", "text": "hi" }))).await;
        assert!(r["error"]["message"].is_string(), "PartyOnly must not run {blocked}: {r}");
    }
    assert!(api.delegated.lock().unwrap().is_empty());

    let (worker, _, w_party) = rig_party(Role::Worker("w1".into()));
    for tool in ["party_list", "party_start", "party_send", "party_resolve"] {
        let r = send(&worker, call(99, tool, json!({ "prompt": "hi", "task": "t2", "text": "yo" }))).await;
        assert!(r["error"]["message"].as_str().unwrap().contains("not available to workers"), "{tool}: {r}");
    }
    assert_eq!(*w_party.listed.lock().unwrap(), 0);
    assert!(w_party.started.lock().unwrap().is_empty());

    let (ro, ro_api, ro_party) = rig_party(Role::PartyReadOnly);
    assert_eq!(send(&ro, call(100, "party_list", json!({}))).await["result"]["isError"], false);
    assert_eq!(send(&ro, call(101, "party_read", json!({ "task": "t2" }))).await["result"]["isError"], false);
    assert_eq!(send(&ro, call(102, "party_wait", json!({ "tasks": ["t2"] }))).await["result"]["isError"], false);
    for blocked in ["party_start", "party_send", "party_stop", "party_resolve", "delegate", "merge"] {
        let r = send(&ro, call(103, blocked, json!({ "prompt": "hi", "task": "t2", "text": "yo", "brief": "x", "worker_id": "w1" }))).await;
        assert!(r["error"]["message"].is_string(), "PartyReadOnly must refuse {blocked}: {r}");
    }
    assert!(ro_party.started.lock().unwrap().is_empty());
    assert!(ro_party.sent.lock().unwrap().is_empty());
    assert!(ro_api.delegated.lock().unwrap().is_empty());
}
