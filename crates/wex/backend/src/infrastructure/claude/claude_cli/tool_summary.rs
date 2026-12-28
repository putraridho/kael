//! One-line summaries of tool calls, shared by every provider that streams tool use.

use serde_json::Value;

/// The input field that says most about a tool call: a path, a command, a pattern.
pub fn telling_field(input: &Value) -> Option<&str> {
    ["file_path", "command", "pattern", "path", "url", "description", "brief", "worker_id", "title", "task", "prompt", "text"]
        .iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()))
}

/// One-line summary of a tool call: its name plus the most telling input field. A command run
/// in the background (`run_in_background`, or a trailing `&` the cut would lose) keeps a ` &`,
/// so whoever reads the summary still sees it left something running. A plan update (Claude's
/// `TodoWrite`, Codex's `update_plan`) reads as items done of items in all and the one in
/// progress: "TodoWrite 2/5 Running the tests".
pub fn tool_summary(name: &str, input: &Value) -> String {
    use kael_shared::domain::background::backgrounds;
    if let Some(items) = input.get("todos").or_else(|| input.get("plan")).and_then(Value::as_array) {
        let status = |i: &Value| i.get("status").and_then(Value::as_str).unwrap_or_default().to_owned();
        let done = items.iter().filter(|i| status(i) == "completed").count();
        let now = items.iter().find(|i| status(i) == "in_progress").and_then(|i| ["activeForm", "content", "step"].iter().find_map(|k| i.get(*k).and_then(Value::as_str))).unwrap_or_default();
        return format!("{name} {done}/{} {}", items.len(), now.chars().take(100).collect::<String>()).trim_end().to_owned();
    }
    if let Some(field) = telling_field(input) {
        let shown: String = field.chars().take(100).collect();
        let command = input.get("command").and_then(Value::as_str);
        let background = input.get("run_in_background").and_then(Value::as_bool) == Some(true) || command.is_some_and(backgrounds);
        if background && command == Some(field) && !backgrounds(&shown) {
            return format!("{name} {shown} &");
        }
        return format!("{name} {shown}");
    }
    if let Some(tasks) = input.get("tasks").and_then(Value::as_array) {
        let keys: Vec<&str> = tasks.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).collect();
        if !keys.is_empty() {
            let preview = keys.iter().take(2).copied().collect::<Vec<_>>().join(", ");
            let suffix = if keys.len() > 2 { "…" } else { "" };
            return format!("{name} {preview}{suffix}");
        }
    }
    name.to_string()
}

#[cfg(test)]
mod tests {
    use super::tool_summary;
    use serde_json::json;

    #[test]
    fn a_background_command_keeps_its_ampersand() {
        assert_eq!(tool_summary("Bash", &json!({"command": "npm run dev", "run_in_background": true})), "Bash npm run dev &");
        assert_eq!(tool_summary("Bash", &json!({"command": "npm test"})), "Bash npm test");
        assert_eq!(tool_summary("Bash", &json!({"command": "nohup ./loop.sh &", "run_in_background": true})), "Bash nohup ./loop.sh &");
        let long = format!("{} &", "x".repeat(120));
        assert!(tool_summary("Bash", &json!({"command": long})).ends_with(" &"), "the cut keeps it");
        assert_eq!(tool_summary("mcp__kael__party_start", &json!({"title": "Auth audit", "prompt": "check auth"})), "mcp__kael__party_start Auth audit");
        assert_eq!(tool_summary("mcp__kael__party_read", &json!({"task": "t2"})), "mcp__kael__party_read t2");
        assert_eq!(tool_summary("mcp__kael__party_wait", &json!({"tasks": ["t1", "t2", "t3"]})), "mcp__kael__party_wait t1, t2…");
    }
}
