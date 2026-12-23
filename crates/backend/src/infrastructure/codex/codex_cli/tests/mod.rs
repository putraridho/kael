//! Tests of the Codex backend, by subject; the fixtures and fakes are shared here.

use serde_json::json;
use tokio::process::Command;

use super::*;
use crate::Usage;

mod app_server;
mod approvals;
mod command;
mod errors;
mod models;
mod quiet_tools;
mod stream_events;

    const TURN1: &str = fixture!("codex/app_server_turn1.jsonl");
    const TURN2: &str = fixture!("codex/app_server_turn2_resume.jsonl");
    const ERR_PLAN: &str = fixture!("codex/app_server_err_model_not_on_plan.jsonl");

    fn backend() -> CodexBackend {
        CodexBackend::new("codex", "workspace-write")
    }

    /// A recorded server transcript, read the way the runner reads it: the turn is opened
    /// first (`stdin_payload`), then every line is parsed.
    fn parse_all(backend: &CodexBackend, fixture: &str) -> Vec<Event> {
        parse_turn(backend, &req(None), fixture)
    }

    fn parse_turn(backend: &CodexBackend, request: &TurnRequest, fixture: &str) -> Vec<Event> {
        backend.stdin_payload(request);
        fixture.lines().flat_map(|l| backend.parse_line(l)).collect()
    }

    /// A notification about thread `t` (the thread [`open_thread`] opens).
    fn note(method: &str, mut params: serde_json::Value) -> String {
        params["threadId"] = json!("t");
        json!({"method": method, "params": params}).to_string()
    }

    /// Open a turn on thread `t`, as the server's answers to `initialize` and `thread/start`
    /// would, and return what jev sent meanwhile.
    fn open_thread(backend: &CodexBackend, request: &TurnRequest) -> Vec<String> {
        let mut sent = vec![backend.stdin_payload(request).unwrap_or_default()];
        backend.parse_line(r#"{"id":1,"result":{}}"#);
        sent.extend(backend.take_responses());
        backend.parse_line(r#"{"id":2,"result":{"thread":{"id":"t"}}}"#);
        sent.extend(backend.take_responses());
        sent
    }

    fn args(cmd: &Command) -> Vec<String> {
        cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    fn req(session: Option<&str>) -> TurnRequest {
        TurnRequest { dir: "/tmp/proj".into(), model: "gpt-x".into(), prompt: "hi".into(), images: vec![], session_id: session.map(String::from), mode: Default::default(), trust_project_settings: false, extra_dirs: vec![] }
    }
