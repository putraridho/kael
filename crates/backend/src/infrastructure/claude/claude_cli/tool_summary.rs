//! One-line summaries of tool calls, shared by every provider that streams tool use.

use serde_json::Value;

/// The input field that says most about a tool call: a path, a command, a pattern.
pub fn telling_field(input: &Value) -> Option<&str> {
    ["file_path", "command", "pattern", "path", "url", "description", "brief", "worker_id"].iter().find_map(|k| input.get(*k).and_then(Value::as_str))
}

/// One-line summary of a tool call: its name plus the most telling input field. A plan update
/// (Claude's `TodoWrite`, Codex's `update_plan`) reads as items done of items in all and the
/// one in progress: "TodoWrite 2/5 Running the tests".
pub fn tool_summary(name: &str, input: &Value) -> String {
    if let Some(items) = input.get("todos").or_else(|| input.get("plan")).and_then(Value::as_array) {
        let status = |i: &Value| i.get("status").and_then(Value::as_str).unwrap_or_default().to_owned();
        let done = items.iter().filter(|i| status(i) == "completed").count();
        let now = items.iter().find(|i| status(i) == "in_progress").and_then(|i| ["activeForm", "content", "step"].iter().find_map(|k| i.get(*k).and_then(Value::as_str))).unwrap_or_default();
        return format!("{name} {done}/{} {}", items.len(), now.chars().take(100).collect::<String>()).trim_end().to_owned();
    }
    match telling_field(input) {
        Some(f) => format!("{name} {}", f.chars().take(100).collect::<String>()),
        None => name.to_string(),
    }
}
