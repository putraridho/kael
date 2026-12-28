//! Tool-call arguments: parsing what the planner sent and running one tool against the
//! delegation API.

use std::time::Duration;

use serde_json::{json, Value};

use kael_backend::Effort;

use super::json_rpc::{Role, Server};
use crate::domain::delegation::DelegateRequest;
use crate::domain::grilling::GrillMode;

fn optional_str(args: &Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Some(_) => Err(format!("`{key}` must be a string")),
    }
}

/// Kael picks every worker's provider and model, whichever client is planning. A planner that
/// still sends either is told so rather than silently ignored.
fn refuse_worker_choice(args: &Value) -> Result<(), String> {
    for key in ["provider", "model"] {
        if args.get(key).is_some_and(|v| !v.is_null()) {
            return Err(format!("`{key}` is not accepted: Kael picks every worker's provider and model. Leave it out."));
        }
    }
    Ok(())
}

fn parse_effort(args: &Value) -> Result<Option<Effort>, String> {
    let Some(raw) = optional_str(args, "effort")? else { return Ok(None) };
    Effort::ALL
        .into_iter()
        .find(|e| e.name().eq_ignore_ascii_case(&raw))
        .map(Some)
        .ok_or_else(|| format!("unknown `effort` `{raw}` (expected low, medium, or high)"))
}

/// The request the planner's `delegate` arguments mean.
pub(super) fn parse_delegate(args: &Value) -> Result<DelegateRequest, String> {
    let brief = args["brief"].as_str().map(str::trim).filter(|b| !b.is_empty()).ok_or("`brief` is required: a non-empty string")?;
    let files = string_list(args, "files")?.unwrap_or_default();
    let flag = |key: &str| args.get(key).and_then(Value::as_bool).unwrap_or(false);
    let messaging = args.get("messaging").and_then(Value::as_bool).unwrap_or(true);
    let part = args.get("part").and_then(Value::as_str).map(str::trim).filter(|p| !p.is_empty()).map(String::from);
    let step = optional_str(args, "step")?;
    refuse_worker_choice(args)?;
    let effort = parse_effort(args)?;
    Ok(DelegateRequest { brief: brief.to_string(), files, read_only: flag("read_only"), review: flag("review"), part, step, effort, messaging, avoid: Default::default(), asked: Vec::new(), grill: GrillMode::Off })
}

/// A `files` argument: absent (or null) is `None`, otherwise a list of strings.
fn string_list(args: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => items.iter().map(|f| f.as_str().map(String::from).ok_or(format!("`{key}` must be a list of strings"))).collect::<Result<_, _>>().map(Some),
        Some(_) => Err(format!("`{key}` must be a list of strings")),
    }
}

/// What a `wait` call asks for: which tasks, for how long, and whether the first to finish is enough.
struct WaitArguments {
    task_ids: Option<Vec<String>>,
    timeout: Option<Duration>,
    any: bool,
}

/// `wait`'s optional `task_ids`, `timeout_seconds`, and `any`.
fn parse_wait(args: &Value) -> Result<WaitArguments, String> {
    let ids = string_list(args, "task_ids")?;
    let timeout = match args.get("timeout_seconds") {
        None | Some(Value::Null) => None,
        Some(v) => Some(Duration::from_secs(v.as_u64().ok_or("`timeout_seconds` must be a non-negative integer")?)),
    };
    let any = match args.get("any") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or("`any` must be a boolean")?,
    };
    Ok(WaitArguments { task_ids: ids, timeout, any })
}

/// What the planner reads after starting a task.
fn started_text(task_id: &str, called_back: bool) -> String {
    if called_back {
        return format!(
            "started task {task_id}. The worker runs in the background: start the other independent pieces, do what is yours, then end \
             your turn. Kael starts your next turn once every task has ended; you call wait then, and nothing lands in the working tree before."
        );
    }
    format!(
        "started task {task_id}. The worker runs in the background: carry on with other work, then call wait (no arguments \
         collects every task, or any: true returns the next finished one) to get its result. Nothing lands in your working tree until you call wait."
    )
}

fn parse_offset(args: &Value) -> Result<usize, String> {
    match args.get("offset") {
        None | Some(Value::Null) => Ok(0),
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| "`offset` must be a non-negative integer".to_string())?;
            usize::try_from(n).map_err(|_| "`offset` is too large".to_string())
        }
    }
}

/// `show_diff`'s optional `file` and `offset`.
fn parse_show_diff(args: &Value) -> Result<(Option<String>, usize), String> {
    let file = match args.get("file") {
        None | Some(Value::Null) => None,
        Some(Value::String(f)) if !f.is_empty() => Some(f.clone()),
        Some(_) => return Err("`file` must be a non-empty string".into()),
    };
    Ok((file, parse_offset(args)?))
}

fn worker_id_arg(args: &Value) -> Result<String, String> {
    args["worker_id"].as_str().filter(|w| !w.is_empty()).map(String::from).ok_or_else(|| "`worker_id` is required".to_string())
}

fn text_result(text: impl Into<String>, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "isError": is_error })
}

/// Run one tool. `Err` is a malformed call (a protocol error); a tool that ran and
/// failed is an `Ok` result flagged `isError`, which is how MCP lets the model see it.
pub(super) async fn call_tool(server: &Server, params: &Value) -> Result<Value, String> {
    let name = params["name"].as_str().ok_or("tools/call needs a tool `name`")?;
    let args = &params["arguments"];
    if matches!(server.role, Role::Worker(_)) {
        if PLANNER_ONLY.contains(&name) {
            return Err(format!("`{name}` is a planner's tool; a worker has send_message, read_messages and peers"));
        }
        if PARTY_TOOLS.contains(&name) {
            return Err(format!("`{name}` is not available to workers; a worker has send_message, read_messages and peers"));
        }
    }
    if server.role == Role::PartyOnly && !PARTY_TOOLS.contains(&name) {
        return Err(format!("`{name}` is not available in party-only mode; available tools: {}", PARTY_TOOLS.join(", ")));
    }
    if server.role == Role::PartyReadOnly && !PARTY_READ_ONLY_TOOLS.contains(&name) {
        return Err(format!("`{name}` is not available in Plan mode; read-only tools: {}", PARTY_READ_ONLY_TOOLS.join(", ")));
    }
    if PARTY_TOOLS.contains(&name) {
        let Some(party) = server.party.as_deref() else {
            return Ok(outcome(Err("party cross-chat control is not available in this session".into())));
        };
        return match name {
            "party_list" => Ok(outcome(party.list().await)),
            "party_read" => {
                let task = required_str(args, "task")?;
                let limit = match args.get("limit") {
                    None | Some(Value::Null) => 12,
                    Some(v) => {
                        let n = v.as_u64().filter(|&n| n >= 1).ok_or("`limit` must be a positive integer")?;
                        usize::try_from(n).unwrap_or(50).min(50)
                    }
                };
                Ok(outcome(party.read(task, limit).await))
            }
            "party_start" => {
                let prompt = required_str(args, "prompt")?;
                let dir = optional_str(args, "dir")?;
                let title = optional_str(args, "title")?;
                Ok(outcome(party.start(prompt, dir, title).await))
            }
            "party_send" => {
                let task = required_str(args, "task")?;
                let text = required_str(args, "text")?;
                Ok(outcome(party.send(task, text).await))
            }
            "party_wait" => {
                let tasks = match string_list(args, "tasks")? {
                    Some(list) => {
                        let cleaned: Vec<String> = list.into_iter().map(|s| s.trim().to_string()).collect();
                        if cleaned.iter().any(String::is_empty) {
                            return Err("`tasks` entries must be non-empty strings".into());
                        }
                        Some(cleaned)
                    }
                    None => None,
                };
                let timeout = match args.get("timeout_seconds") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(Duration::from_secs(v.as_u64().ok_or("`timeout_seconds` must be a non-negative integer")?.min(120))),
                };
                let any = match args.get("any") {
                    None | Some(Value::Null) => false,
                    Some(v) => v.as_bool().ok_or("`any` must be a boolean")?,
                };
                Ok(outcome(party.wait(tasks, timeout, any).await))
            }
            "party_stop" => Ok(outcome(party.stop(required_str(args, "task")?).await)),
            "party_resolve" => Ok(outcome(party.resolve(required_str(args, "task")?).await)),
            _ => unreachable!(),
        };
    }
    match name {
        "list_models" => Ok(outcome(server.api.list_models().await)),
        "delegate" if server.only_collects => Ok(outcome(Err(ONLY_COLLECTS.into()))),
        "delegate" => Ok(outcome(server.api.start(parse_delegate(args)?).await.map(|id| started_text(&id, server.called_back)))),
        "wait" => {
            let wait = parse_wait(args)?;
            Ok(outcome(match server.called_back {
                true => server.api.collect(wait.task_ids).await,
                false => server.api.wait(wait.task_ids, wait.timeout, wait.any).await,
            }))
        }
        "show_diff" => {
            let (file, offset) = parse_show_diff(args)?;
            Ok(outcome(server.api.show_diff(worker_id_arg(args)?, file, offset).await))
        }
        "show_report" => {
            let offset = parse_offset(args)?;
            Ok(outcome(server.api.show_report(worker_id_arg(args)?, offset).await))
        }
        "merge" => {
            let files = string_list(args, "files")?;
            Ok(outcome(server.api.merge(worker_id_arg(args)?, files).await))
        }
        "discard" => Ok(outcome(server.api.discard(worker_id_arg(args)?).await)),
        "undo" => Ok(outcome(server.api.undo(worker_id_arg(args)?).await)),
        "stop" => Ok(outcome(server.api.stop(required_str(args, "task_id")?).await)),
        "send_message" => {
            let to = required_str(args, "to")?;
            let text = required_str(args, "text")?;
            Ok(outcome(server.mail.send_message(server.role.mailbox_name().to_string(), to, text).await))
        }
        "read_messages" => Ok(outcome(server.mail.read_messages(server.role.mailbox_name().to_string()).await)),
        "peers" => Ok(outcome(server.mail.peers(server.role.mailbox_name().to_string()).await)),
        other => Err(format!("unknown tool `{other}` ({TOOL_NAMES})")),
    }
}

const ONLY_COLLECTS: &str = "no new worker can start in this turn: Kael's settings, keys or version changed since these workers started. \
Collect them and do what is left yourself.";

const TOOL_NAMES: &str = "list_models, delegate, wait, stop, show_diff, show_report, merge, discard, undo, send_message, read_messages, peers, party_list, party_read, party_start, party_send, party_wait, party_stop, party_resolve";

const PLANNER_ONLY: [&str; 9] = ["list_models", "delegate", "wait", "stop", "show_diff", "show_report", "merge", "discard", "undo"];

const PARTY_TOOLS: [&str; 7] = ["party_list", "party_read", "party_start", "party_send", "party_wait", "party_stop", "party_resolve"];

const PARTY_READ_ONLY_TOOLS: [&str; 3] = ["party_list", "party_read", "party_wait"];

fn required_str(args: &Value, key: &str) -> Result<String, String> {
    args[key].as_str().map(str::trim).filter(|v| !v.is_empty()).map(String::from).ok_or_else(|| format!("`{key}` is required: a non-empty string"))
}

fn outcome(r: Result<String, String>) -> Value {
    match r {
        Ok(text) => text_result(text, false),
        Err(text) => text_result(text, true),
    }
}
