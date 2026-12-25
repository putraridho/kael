//! Permission requests from the agent and the host's answers to them.

use serde_json::{json, Value};

use super::tool_row::groks_call;
use super::{Acp, Agent};
use crate::infrastructure::mcp_project_servers::kaels_own;
use crate::{Decision, Event, PermissionRequest};

impl Acp {
    /// A permission request. The `ask_user` tool is allowed unasked: asking the person is what
    /// it is for, and its questions reach the card, so asking first whether it may ask would only
    /// put a second card before the first.
    pub(super) fn permission(&mut self, ev: &Value) -> Vec<Event> {
        let params = &ev["params"];
        if params["sessionId"].as_str() != self.session.as_deref() {
            self.outbound.push(cancelled(&ev["id"]));
            return vec![];
        }
        let mut call = params["toolCall"]["toolCallId"]
            .as_str()
            .and_then(|id| self.calls.get(id))
            .cloned()
            .unwrap_or_else(|| json!({}));
        if let Some(fields) = params["toolCall"].as_object() {
            for (k, v) in fields {
                call[k] = v.clone();
            }
        }
        let id = ev["id"].to_string();
        self.permissions.insert(id.clone(), ev.clone());
        let raw = &call["rawInput"];
        let edited = edited_file(&call);
        let of_a_server = self.attached_tool_name(&call).or_else(|| groks_tool(&call).filter(|_| self.agent == Agent::Grok).map(|tool| format!("mcp__{tool}")));
        let (tool, input) = match (shell_command(&call), edited) {
            (Some(command), _) => ("Bash".to_string(), json!({ "command": command })),
            (None, Some(path)) => ("Edit".to_string(), json!({ "file_path": path })),
            (None, None) => (
                of_a_server.clone().unwrap_or_else(|| foreign_tool_name(call["name"].as_str().or(call["title"].as_str()).unwrap_or("AntigravityTool"))),
                if self.agent == Agent::Grok && of_a_server.is_some() && raw["tool_input"].is_object() {
                    raw["tool_input"].clone()
                } else if raw.as_object().is_some_and(|o| !o.is_empty()) { raw.clone() } else { json!({ "title": call["title"] }) },
            ),
        };
        let input = kael_approval::infrastructure::tool_input_wire::tool_input_from_json(&input);
        let summary = kael_approval::domain::review::describe(&tool, &input);
        let req = PermissionRequest { id, tool, input, summary, blocked_path: None };
        if req.tool == crate::infrastructure::ask_mcp::TOOL_NAME {
            if let Some(line) = self.answer(&req, &Decision::Allow) {
                self.outbound.push(line);
            }
            return vec![];
        }
        vec![Event::PermissionRequest(req)]
    }

    pub fn answer(&mut self, req: &PermissionRequest, decision: &Decision) -> Option<String> {
        let ev = self.permissions.remove(&req.id)?;
        let wanted = match decision {
            Decision::Allow | Decision::AllowAlways => "allow_once",
            Decision::Deny { .. } => "reject_once",
        };
        let option = ev["params"]["options"]
            .as_array()
            .and_then(|options| options.iter().find(|o| o["kind"] == wanted))
            .and_then(|o| o["optionId"].as_str());
        Some(match option {
            Some(option) => format!(
                "{}\n",
                json!({"jsonrpc":"2.0","id":ev["id"],
                "result":{"outcome":{"outcome":"selected","optionId":option}}})
            ),
            None => cancelled(&ev["id"]),
        })
    }
}

impl Acp {
    /// A call to a tool of an MCP server this session mounted (the delegate or mailbox server),
    /// named `mcp__<server>__<tool>` as Claude and Codex name it, so the approver and its rules
    /// judge it the same whichever agent runs. ACP leaves an MCP tool's spelling to the agent, so
    /// both name/title spellings (`mcp__kael__delegate`, `kael__delegate`, `kael/delegate`,
    /// `kael.delegate`, `kael:delegate`, `mcp_kael_delegate`, `delegate (kael MCP Server)`) and
    /// Antigravity's `call_mcp_tool` raw input (`ServerName` + `ToolName`) are recognized when
    /// the server is one this session mounted. The name decides when there is one: the model
    /// writes the raw input, and maybe the title, of a call to any other tool.
    fn attached_tool_name(&self, call: &Value) -> Option<String> {
        if self.mcp_refused.is_some() {
            return None;
        }
        let servers: Vec<&str> = self.mcp_servers.iter().filter_map(|m| m["name"].as_str()).collect();
        let mut names = [&call["name"], &call["title"]].into_iter().filter_map(|n| n.as_str()).map(str::trim).filter(|n| !n.is_empty());
        let name = names.next()?;
        let name = groks_call(&call["rawInput"]).filter(|_| self.agent == Agent::Grok && name == "use_tool").unwrap_or(name);
        if name != "call_mcp_tool" {
            return servers.iter().find_map(|server| mcp_tool_of(name, server).map(|tool| format!("mcp__{server}__{tool}")));
        }
        let (server, tool) = super::tool_row::connected_tool(&call["rawInput"])?;
        (servers.contains(&server) && is_mcp_tool_name(tool)).then(|| format!("mcp__{server}__{tool}"))
    }
}

impl Acp {
    /// The server whose quiet tool (see [`crate::McpAttachment::quiet`]) `call` calls.
    pub(super) fn quiet_server(&self, call: &Value) -> Option<String> {
        let name = self.attached_tool_name(call)?;
        self.quiet_tools.iter().find(|(_, tool)| *tool == name).map(|(server, _)| server.clone())
    }
}

/// The `<server>__<tool>` that Grok asks about: a tool of a server that Grok started from its own
/// settings. Grok calls each one through its `use_tool`, and says so in what it adds to the call
/// itself, which the model does not write. A server that has the name of one of Kael's own is
/// not judged as that one. Input that is only text, as when Grok cuts it or can't read it, may
/// hide a path from the rules, and a longer title says more than the name, such as why a hook
/// asks: neither is taken for a plain call.
fn groks_tool(call: &Value) -> Option<&str> {
    let named = groks_call(&call["rawInput"])?;
    let title = call["title"].as_str()?;
    let by_grok = call["_meta"]["x.ai/tool"]["name"] == "use_tool" && title == named && call["rawInput"]["tool_input"].is_object();
    (by_grok && !kaels_own(named) && named.split("__").all(is_mcp_tool_name)).then_some(named)
}

fn is_mcp_tool_name(tool: &str) -> bool {
    !tool.is_empty() && tool.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// The tool `name` calls on `server`, in any of the spellings [`Acp::attached_tool_name`] reads.
fn mcp_tool_of<'a>(name: &'a str, server: &str) -> Option<&'a str> {
    let suffixed = name.strip_suffix(" MCP Server)").and_then(|n| n.strip_suffix(server)).and_then(|n| n.strip_suffix(" ("));
    let prefixed = || {
        let rest = name.strip_prefix("mcp__").or_else(|| name.strip_prefix("mcp_")).unwrap_or(name);
        let rest = rest.strip_prefix(server)?;
        ["__", "/", ".", ":", "_"].iter().find_map(|sep| rest.strip_prefix(sep))
    };
    suffixed.or_else(prefixed).filter(|t| is_mcp_tool_name(t))
}

/// An Antigravity tool's name as the approval rules see it. A name like Claude Code's own
/// (`WebFetch`, `Write`) would be judged by that tool's rules, so a capitalized one is
/// prefixed: only the tools this module maps (a shell command) are ever judged by rules.
fn foreign_tool_name(name: &str) -> String {
    if name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
        format!("acp_{name}")
    } else {
        name.to_string()
    }
}

/// The command of an execute call, from the field its raw input names it by (`command`, or
/// Antigravity's `CommandLine`). A call that also names a directory to run in is not taken
/// for a plain command: the rules judge the command as run in the project. Antigravity and
/// Grok mark a shell call `kind: "execute"`; the DeepSeek Harness marks every tool
/// `kind: "other"` and names its shell tool `tool:bash`.
fn shell_command(call: &Value) -> Option<&str> {
    let raw = &call["rawInput"];
    let name = call["name"].as_str().or(call["title"].as_str()).unwrap_or("");
    let is_shell = call["kind"] == "execute" || name == "tool:bash";
    if !is_shell || ["Cwd", "cwd", "workdir"].iter().any(|k| raw[k].as_str().is_some_and(|d| !d.trim().is_empty())) {
        return None;
    }
    raw["command"].as_str().or(raw["CommandLine"].as_str()).filter(|c| !c.trim().is_empty())
}

/// The one file an edit call changes. Taken only when the call is an edit and every place it
/// names is the same single path: from `locations` and the raw input's
/// `file_path`/`path`/`TargetFile`/`AbsolutePath`. Anything else (no path, two different ones)
/// is not an `Edit` and stays a tool the approver does not know.
fn edited_file(call: &Value) -> Option<String> {
    let raw = &call["rawInput"];
    let name = call["name"].as_str().or(call["title"].as_str()).unwrap_or("");
    let is_edit = call["kind"] == "edit"
        || matches!(name, "tool:edit" | "tool:write" | "tool:apply_patch");
    if !is_edit {
        return None;
    }
    let mut paths: Vec<&str> = call["locations"].as_array().into_iter().flatten().filter_map(|l| l["path"].as_str()).collect();
    paths.extend(["file_path", "path", "TargetFile", "AbsolutePath"].iter().filter_map(|k| raw[k].as_str()));
    let first = *paths.first()?;
    (!first.trim().is_empty() && paths.iter().all(|p| *p == first)).then(|| first.to_string())
}

fn cancelled(id: &Value) -> String {
    format!("{}\n", json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"cancelled"}}}))
}
