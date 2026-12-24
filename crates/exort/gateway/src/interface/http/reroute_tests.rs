use serde_json::Value;

use kael_catalog::domain::model_table::{MODEL_MID, MODEL_STRONG};

use super::golden_rig::{anthropic_answers, jev_answers, Rig};

const SUBAGENT: &str = r#"{"model":"jev-code","max_tokens":5,"messages":[{"role":"user","content":"look through the tests"}]}"#;

fn models(rig: &Rig) -> Vec<String> {
    rig.upstream.lock().unwrap().iter().map(|body| serde_json::from_str::<Value>(body).unwrap()["model"].as_str().unwrap().to_string()).collect()
}

fn sonnet_overloaded(body: &str) -> (u16, &'static str, String) {
    if serde_json::from_str::<Value>(body).unwrap()["model"] == MODEL_MID {
        (529, "application/json", r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#.to_string())
    } else {
        anthropic_answers(body)
    }
}

fn everything_overloaded(_: &str) -> (u16, &'static str, String) {
    (529, "application/json", r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#.to_string())
}

#[tokio::test]
async fn an_overloaded_routed_model_is_rerouted_before_claude_code_sees_an_error() {
    let rig = Rig::with_upstream("reroute-overloaded", jev_answers, sonnet_overloaded).await;
    let (status, _, _) = rig.send_response("s", None, "subagent", SUBAGENT).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(models(&rig), [MODEL_MID, MODEL_STRONG]);
    let usage: Value = serde_json::from_str(rig.log("usage.jsonl").trim()).unwrap();
    assert_eq!(usage["model"], MODEL_STRONG);
    assert_eq!(usage["fallback_from"]["model"], MODEL_MID);
    assert_eq!(usage["fallback_from"]["status"], 529);
}

#[tokio::test]
async fn a_request_is_rerouted_once_and_then_passed_on() {
    let rig = Rig::with_upstream("reroute-once", jev_answers, everything_overloaded).await;
    let (status, _, _) = rig.send_response("s", None, "subagent", SUBAGENT).await;
    assert_eq!(status.as_u16(), 529, "Claude Code's own retry takes it from here");
    assert_eq!(models(&rig), [MODEL_MID, MODEL_STRONG]);
}

#[tokio::test]
async fn a_model_claude_code_named_itself_is_never_rerouted() {
    let rig = Rig::with_upstream("reroute-explicit", jev_answers, sonnet_overloaded).await;
    let explicit = SUBAGENT.replace("jev-code", MODEL_MID);
    let (status, _, _) = rig.send_response("s", None, "subagent", &explicit).await;
    assert_eq!(status.as_u16(), 529);
    assert_eq!(models(&rig), [MODEL_MID]);
}
