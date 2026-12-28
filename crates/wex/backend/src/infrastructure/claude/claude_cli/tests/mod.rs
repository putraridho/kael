//! Tests of the Claude backend, by subject; the fakes and recorded fixtures are shared here.

use serde_json::{json, Value};
use tokio::process::Command;

use super::*;
use crate::{Decision, ErrorKind, Event, McpAttachment, PermissionRequest, ProviderId, TurnRequest};

mod command;
mod errors;
mod hidden_tools;
mod mcp_config;
mod permission_wire;
mod elicitation;
#[cfg(unix)]
mod provider_rules;
mod question_wire;
mod service;
mod stream_events;
mod stream_input;
mod perf;
#[cfg(unix)]
mod steered_run;


const TURN1: &str = fixture!("claude/turn1.jsonl");

fn parse_all(backend: &ClaudeBackend) -> Vec<Event> {
    TURN1.lines().flat_map(|l| backend.parse_line(l)).collect()
}

fn args(cmd: &Command) -> Vec<String> {
    cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect()
}

fn backend() -> ClaudeBackend {
    ClaudeBackend {
        bin: "claude".into(),
        provider: ProviderId::Claude,
        env: vec![],
        route: None,
        settle: None,
        allowed_tools: None,
        builtin_tools: builtin_tools::BuiltinTools::All,
        mcp: Vec::new(),
        hidden: Default::default(),
        interactive: false,
        steering: false,
        questions: false,
        streaming: false,
        show_thinking: false,
        copies: false,
        effort: None,
        outbound: Default::default(),
        door: Default::default(),
    }
}

fn req(session: Option<&str>) -> TurnRequest {
    TurnRequest {
        dir: "/tmp".into(),
        model: "sonnet-x".into(),
        prompt: "hi".into(),
        images: vec![],
        session_id: session.map(String::from),
        mode: Default::default(),
        trust_project_settings: false,
        extra_dirs: vec![],
    }
}

fn attachment() -> McpAttachment {
    McpAttachment {
        name: "kael".into(),
        command: "/bin/delegate_mcp".into(),
        args: vec!["--dir".into(), "/repo".into()],
        config_path: "/state/mcp.json".into(),
        quiet: None,
    }
}

const ALLOW_TURN: &str = fixture!("claude/permission_allow.jsonl");
const DENY_TURN: &str = fixture!("claude/permission_deny.jsonl");
const ALLOW_LINE: &str = fixture!("claude/control_response_allow.jsonl");
const DENY_LINE: &str = fixture!("claude/control_response_deny.jsonl");
const USER_LINE: &str = fixture!("claude/user_message.jsonl");

fn session() -> ClaudeBackend {
    backend().in_session()
}

fn request_from(turn: &str) -> PermissionRequest {
    let events: Vec<Event> = turn.lines().flat_map(|l| backend().parse_line(l)).collect();
    events
        .into_iter()
        .find_map(|e| match e {
            Event::PermissionRequest(r) => Some(r),
            _ => None,
        })
        .expect("the recorded turn holds a control request")
}

fn json_of(line: &str) -> Value {
    serde_json::from_str(line).unwrap()
}

/// One golden case: `=== name`, then the arguments as a JSON array on one line. The
/// `--setting-sources` value depends on the developer's trust settings, so it is masked, and so is
/// the port of Kael's relay in `--settings`.
fn golden_case(name: &str, cmd: &Command) -> String {
    let mut a = args(cmd);
    if let Some(i) = a.iter().position(|x| x == "--setting-sources") {
        a[i + 1] = "<SOURCES>".into();
    }
    if let Some(i) = a.iter().position(|x| x == "--settings") {
        let mut settings = json_of(&a[i + 1]);
        let env = settings["env"].as_object_mut().unwrap();
        env.retain(|name, _| !name.eq_ignore_ascii_case("no_proxy"));
        assert!(env["ANTHROPIC_BASE_URL"].as_str().unwrap().starts_with("http://127.0.0.1:"));
        env["ANTHROPIC_BASE_URL"] = "<RELAY>".into();
        a[i + 1] = settings.to_string();
    }
    format!("=== {name}\n{}\n", serde_json::to_string(&a).unwrap())
}
