//! One-line summaries of tool calls, shared by every provider that streams tool use.

use serde_json::Value;

/// The input field that says most about a tool call: a path, a command, a pattern.
pub fn telling_field(input: &Value) -> Option<&str> {
    ["file_path", "command", "pattern", "path", "url", "description", "brief", "worker_id"].iter().find_map(|k| input.get(*k).and_then(Value::as_str))
}

/// One-line summary of a tool call: its name plus the most telling input field. A command run
/// in the background (`run_in_background`, or a trailing `&` the cut would lose) keeps a ` &`,
/// so whoever reads the summary still sees it left something running.
pub fn tool_summary(name: &str, input: &Value) -> String {
    use kael_shared::domain::background::backgrounds;
    let Some(field) = telling_field(input) else { return name.to_string() };
    let shown: String = field.chars().take(100).collect();
    let command = input.get("command").and_then(Value::as_str);
    let background = input.get("run_in_background").and_then(Value::as_bool) == Some(true) || command.is_some_and(backgrounds);
    if background && command == Some(field) && !backgrounds(&shown) {
        return format!("{name} {shown} &");
    }
    format!("{name} {shown}")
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
    }
}
