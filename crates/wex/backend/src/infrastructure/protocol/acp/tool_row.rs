//! How a tool call reads on its row in the transcript.

use std::collections::HashSet;

use serde_json::Value;

/// How a call reads on its tool row: a shell command as `Bash <command>`, whichever field its
/// raw input names it by (`command`, Antigravity's `CommandLine`), so it reads as any other
/// provider's; else the tool's name and its most telling input, or the file its `locations`
/// or diff content names (Antigravity announces an edit by its title, "Edit", and says the
/// file only there). A call to a connected tool reads as its name, server and tool
/// (`call_mcp_tool linear list_issues`). `None` while the call has said nothing beyond its name, and while an
/// unfinished edit has named no file yet (it comes in a later update). Display only:
/// approval never reads a command from here.
pub(super) fn tool_row_summary(call: &Value) -> Option<String> {
    let raw = &call["rawInput"];
    let short = |s: &str| s.chars().take(100).collect::<String>();
    let name = call["name"].as_str().or(call["title"].as_str()).unwrap_or("tool");
    let title = call["title"].as_str().unwrap_or_default();
    if let Some(tool) = groks_call(raw).filter(|tool| title == "use_tool" || title.split(' ').next() == Some(*tool)) {
        return Some(format!("mcp__{tool} {}", telling_arg(&raw["tool_input"]).map(short).unwrap_or_default()).trim_end().to_string());
    }
    if title == "use_tool" {
        return None;
    }
    if let Some(command) = raw["command"].as_str().or(raw["CommandLine"].as_str()).filter(|c| !c.trim().is_empty()) {
        return Some(format!("Bash {}", short(command)));
    }
    if let Some((server, tool)) = connected_tool(raw) {
        let args = raw.get("Arguments").or_else(|| raw.get("arguments")).unwrap_or(&Value::Null);
        if matches!(server, "kael" | "jev") && (tool == "delegate" || tool.starts_with("party_")) {
            return Some(match telling_arg(args) {
                Some(t) => format!("{tool} {}", short(t)),
                None => tool.to_string(),
            });
        }
        return Some(match telling_arg(args) {
            Some(t) => format!("{name} {server} {tool} {}", short(t)),
            None => format!("{name} {server} {tool}"),
        });
    }
    if let Some(t) = telling_arg(raw) {
        return Some(format!("{name} {}", short(t)));
    }
    if let Some(path) = named_file(call) {
        return Some(format!("{name} {path}"));
    }
    if call["kind"] == "edit" {
        return None;
    }
    if raw.as_object().is_some_and(|o| !o.is_empty()) {
        return Some(name.to_string());
    }
    call["title"].as_str().filter(|t| !t.trim().is_empty() && Some(*t) != call["name"].as_str()).map(|t| format!("{name} {}", short(t)))
}

fn telling_arg(raw: &Value) -> Option<&str> {
    [
        "Role",
        "role",
        "TargetFile",
        "AbsolutePath",
        "SearchPath",
        "DirectoryPath",
        "Query",
        "Url",
        "file_path",
        "path",
        "pattern",
        "url",
        "query",
        "part",
        "brief",
        "title",
        "description",
        "Description",
        "task",
        "Task",
        "prompt",
        "Prompt",
        "text",
        "Message",
        "TypeName",
        "worker_id",
        "file",
        "to",
    ]
    .iter()
    .find_map(|k| raw[*k].as_str())
    .map(str::trim)
    .filter(|t| !t.is_empty())
}

/// The server and tool of a call to a connected (MCP) tool, when its raw input names them:
/// Antigravity's `call_mcp_tool` carries `ServerName` and `ToolName` beside its `Arguments`,
/// and says nothing else that tells one call from another.
pub(super) fn connected_tool(raw: &Value) -> Option<(&str, &str)> {
    let field = |keys: [&str; 3]| keys.iter().find_map(|k| raw[*k].as_str()).map(str::trim).filter(|v| !v.is_empty() && !v.contains(char::is_whitespace));
    Some((field(["ServerName", "server_name", "serverName"])?, field(["ToolName", "tool_name", "toolName"])?))
}

/// The `<server>__<tool>` that a call of Grok's `use_tool` names.
pub(super) fn groks_call(raw: &Value) -> Option<&str> {
    raw["tool_name"].as_str().filter(|name| name.split_once("__").is_some_and(|(server, tool)| !server.is_empty() && !tool.is_empty()) && !name.contains(char::is_whitespace))
}

/// The file a call names outside its raw input: its first `locations` entry, else the path
/// of a diff in its content.
fn named_file(call: &Value) -> Option<&str> {
    let located = call["locations"].as_array().into_iter().flatten().find_map(|l| l["path"].as_str());
    let diffed = || call["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "diff").find_map(|c| c["path"].as_str());
    located.or_else(diffed).filter(|p| !p.trim().is_empty())
}

/// What a finished call returned, and a command's exit code when the agent gives one: the
/// text blocks of its ACP `content` (a diff is shown apart), else its `rawOutput` (a string, or
/// the first text field an agent names its output by, for an MCP tool in Grok one level down).
/// Empty when it returned nothing.
pub(super) fn tool_row_output(call: &Value) -> (String, Option<i32>) {
    let blocks: Vec<&str> = call["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["type"] == "content" && c["content"]["type"] == "text")
        .filter_map(|c| c["content"]["text"].as_str())
        .collect();
    let raw = &call["rawOutput"];
    let text = if blocks.is_empty() {
        raw.as_str()
            .or_else(|| ["output", "stdout", "result", "content", "error", "message"].iter().find_map(|k| raw[*k].as_str()))
            .or_else(|| ["OkayOutput", "Error"].iter().find_map(|k| raw["output"][*k].as_str()))
            .unwrap_or_default()
            .to_string()
    } else {
        blocks.join("\n")
    };
    let exit = ["exitCode", "exit_code"].iter().find_map(|k| raw[*k].as_i64()).and_then(|c| i32::try_from(c).ok());
    (text, exit)
}

/// All diffs in a call's content as `(path, removed lines, added lines)`: ACP's
/// `{"type":"diff","path","oldText","newText"}`, with the lines both sides share left out.
pub(super) fn tool_row_diffs(call: &Value) -> Vec<(String, Vec<String>, Vec<String>)> {
    let Some(entries) = call["content"].as_array() else { return Vec::new() };
    entries
        .iter()
        .filter(|c| c["type"] == "diff")
        .filter_map(|diff| {
            let path = diff["path"].as_str()?.to_string();
            let (old, new) = (diff["oldText"].as_str().unwrap_or(""), diff["newText"].as_str().unwrap_or(""));
            Some((path, lines_missing_from(old, new), lines_missing_from(new, old)))
        })
        .collect()
}

/// The first diff in a call's content.
#[cfg(test)]
pub(super) fn tool_row_diff(call: &Value) -> Option<(String, Vec<String>, Vec<String>)> {
    tool_row_diffs(call).into_iter().next()
}

/// The lines of `side` that appear nowhere in `other`, in order, repeats kept. A set of
/// `other`'s lines keeps this linear: a scan per line was quadratic on a big file's edit.
fn lines_missing_from(side: &str, other: &str) -> Vec<String> {
    let other: HashSet<&str> = other.lines().collect();
    side.lines().filter(|l| !other.contains(l)).map(String::from).collect()
}
