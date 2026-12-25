//! The app server's thread items in the shape `stream_events` reads (the `codex exec --json`
//! item), so one set of rules shows both: each v2 field is renamed here and nowhere else.

use serde_json::{json, Value};

use crate::{Todo, TodoState};

/// The exec-shaped item for a v2 `ThreadItem`, `Null` for kinds jev does not show (the
/// person's own message, plans, compaction).
pub(super) fn exec_item(item: &Value) -> Value {
    let status = status(item);
    match item["type"].as_str() {
        Some("agentMessage") => json!({"type": "agent_message", "text": item["text"]}),
        Some("reasoning") => json!({"type": "reasoning", "thoughts": thoughts(item)}),
        Some("commandExecution") => json!({
            "type": "command_execution",
            "command": item["command"],
            "aggregated_output": item["aggregatedOutput"],
            "exit_code": item["exitCode"],
            "status": status,
        }),
        Some("fileChange") => json!({"type": "file_change", "changes": item["changes"], "status": status}),
        Some("mcpToolCall") => json!({
            "type": "mcp_tool_call",
            "tool": item["tool"],
            "arguments": item["arguments"],
            "status": status,
            "error": item["error"],
            "result": content_text(&item["result"]["content"]),
        }),
        Some("dynamicToolCall") => json!({
            "type": "tool_call",
            "tool": item["tool"],
            "arguments": item["arguments"],
            "status": if item["success"] == false { "failed" } else { status },
            "result": content_text(&item["contentItems"]),
        }),
        Some("webSearch") => json!({
            "type": "web_search",
            "query": item["query"],
            "action": item["action"],
            "result": item["result"],
            "status": status,
        }),
        Some("collabAgentToolCall") => collab_agent_item(item, status),
        Some("contextCompaction") => json!({"type": "context_compaction"}),
        _ => Value::Null,
    }
}

/// Codex's own multi-agent tool calls (`spawnAgent`, `wait`, `closeAgent`, ...): kept as its
/// own exec-shaped type so `stream_events` can tell one agent's steps apart and show what it
/// actually reported, instead of collapsing every call to the same `spawn_agent <prompt>` row.
///
/// VERIFIED against installed codex-cli 0.177.4 app-server (2026-12-17), a real spawned agent:
/// `item["tool"]` is `spawnAgent`/`wait`/`closeAgent` (camelCase, [`CollabAgentTool`] in the
/// server's own schema); `item["receiverThreadIds"]` is empty on a spawn's own `item/started`
/// (the new agent's id is assigned only once the spawn call itself completes) but already
/// carries the known id when `wait` or `closeAgent` starts. `item["agentsStates"]` keys the
/// agent's own status (`pendingInit`/`running`/`completed`/`errored`/`interrupted`/`shutdown`/
/// `notFound`, [`CollabAgentStatus`]) and its own final `message` by that id; this is the
/// agent's real reply (a `wait` call's completed item is where a sub-agent's full report
/// first appears) and is read here instead of the (absent, for this item kind) `result`/
/// `output` fields `stream_events` reads for other tool kinds.
fn collab_agent_item(item: &Value, status: &'static str) -> Value {
    let states = item["agentsStates"].as_object();
    let agents: Vec<Value> = item["receiverThreadIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|agent_id| {
            let state = states.and_then(|s| s.get(agent_id));
            json!({
                "agent_id": agent_id,
                "agent_status": state.and_then(|s| s["status"].as_str()),
                "agent_message": state.and_then(|s| s["message"].as_str()),
            })
        })
        .collect();
    json!({
        "type": "collab_agent_tool_call",
        "tool": item["tool"],
        "agents": agents,
        "model": item["model"],
        "prompt": item["prompt"],
        "status": status,
    })
}

/// The entries of Codex's own plan (`turn/plan/updated`, its `update_plan` tool).
pub(super) fn todos(plan: &Value) -> Vec<Todo> {
    let entry = |step: &Value| {
        let state = match step["status"].as_str() {
            Some("completed") => TodoState::Done,
            Some("inProgress") => TodoState::Doing,
            _ => TodoState::Open,
        };
        Some(Todo { text: step["step"].as_str()?.to_string(), state })
    };
    plan.as_array().into_iter().flatten().filter_map(entry).collect()
}

/// The exec spelling of an item's status. A declined command or patch did not run, so it is
/// failed.
fn status(item: &Value) -> &'static str {
    match item["status"].as_str() {
        Some("inProgress") => "in_progress",
        Some("failed" | "declined") => "failed",
        _ => "completed",
    }
}

/// The parts of the reasoning summary, each a thought under a title of its own, or of the raw
/// reasoning when there is no summary.
fn thoughts(item: &Value) -> Vec<&str> {
    let parts = |key: &str| item[key].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).collect::<Vec<_>>();
    let summary = parts("summary");
    if summary.is_empty() { parts("content") } else { summary }
}

/// The text parts of a tool's result.
fn content_text(content: &Value) -> String {
    content.as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n")
}
