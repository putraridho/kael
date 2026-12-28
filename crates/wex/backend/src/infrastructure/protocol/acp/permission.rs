//! Permission requests from the agent and the host's answers to them.

use serde_json::{json, Value};

use super::tool_row::{connected_tool, groks_call};
use super::{Acp, Agent};
use crate::domain::left_out::LeftOut;
use crate::infrastructure::command_folder::name_folder;
use crate::infrastructure::mcp_project_servers::kaels_own;
use kael_approval::domain::{auto_skip, mode::Mode, plan_mode};
use crate::{Decision, Event, PermissionRequest};

impl Acp {
    /// A permission request. The `ask_user` tool is allowed unasked: asking the person is what
    /// it is for, and its questions reach the card, so asking first whether it may ask would only
    /// put a second card before the first.
    pub(super) fn permission(&mut self, ev: &Value) -> Vec<Event> {
        let params = &ev["params"];
        let ours = params["sessionId"].as_str() == self.session.as_deref();
        if !ours && !self.nobody_there() {
            self.outbound.push(cancelled(&ev["id"]));
            return vec![];
        }
        let mut call = params["toolCall"]["toolCallId"]
            .as_str()
            .filter(|_| ours)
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
        self.leave_out_remarks(&mut call);
        let raw = &call["rawInput"];
        let edited = edited_file(&call);
        let of_a_server = self.attached_tool_name(&call).or_else(|| groks_tool(&call).filter(|_| self.agent == Agent::Grok).map(|tool| format!("mcp__{tool}")));
        let mut blocked_path = None;
        let looked_at = groks_look(&call).filter(|(tool, _)| self.agent == Agent::Grok && (tool != "monitor" || self.nobody_there()));
        let (tool, input) = match (shell_command(&call), edited) {
            _ if looked_at.is_some() => looked_at.unwrap_or_default(),
            (Some(command), _) => {
                let mut input = json!({ "command": command });
                blocked_path = self.name_command_folder(&mut input, raw);
                ("Bash".to_string(), input)
            }
            (None, Some(path)) => ("Edit".to_string(), json!({ "file_path": path })),
            (None, None) => (
                of_a_server.clone().unwrap_or_else(|| foreign_tool_name(call["name"].as_str().or(call["title"].as_str()).unwrap_or("AntigravityTool"))),
                if self.agent == Agent::Grok && of_a_server.is_some() && raw["tool_input"].is_object() {
                    raw["tool_input"].clone()
                } else if raw.as_object().is_some_and(|o| !o.is_empty()) { raw.clone() } else { json!({ "title": call["title"] }) },
            ),
        };
        let (tool, input) = if self.nobody_there() && tool != "Bash" { said_in_full(&call, tool, input) } else { (tool, input) };
        let input = kael_approval::infrastructure::tool_input_wire::tool_input_from_json(&input);
        let summary = kael_approval::domain::review::describe(&tool, &input);
        let req = PermissionRequest { id, tool, input, summary, blocked_path };
        if req.tool == crate::infrastructure::ask_mcp::TOOL_NAME {
            if let Some(line) = self.answer(&req, &Decision::Allow) {
                self.outbound.push(line);
            }
            return vec![];
        }
        vec![Event::PermissionRequest(req)]
    }

    /// The answer to a permission question. ACP has no field for the reason of a no, so with nobody
    /// there it is kept, for the prompt that has the agent go on (see [`super::go_on`]). A yes is for
    /// this once: an agent that only offers one for good gets a no.
    pub fn answer(&mut self, req: &PermissionRequest, decision: &Decision) -> Option<String> {
        let ev = self.permissions.remove(&req.id)?;
        self.keep_the_no(&ev, LeftOut::of(req, decision, self.nobody_there()));
        let wanted = match decision {
            Decision::Allow | Decision::AllowAlways => "allow_once",
            Decision::Deny { .. } => "reject_once",
        };
        if ev["method"] == EXIT_PLAN_MODE {
            let outcome = if wanted == "allow_once" { "approved" } else { "cancelled" };
            return Some(format!("{}\n", json!({"jsonrpc":"2.0","id":ev["id"],"result":{"outcome":outcome}})));
        }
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
            None => {
                let only_for_good = Decision::Deny { reason: ONLY_FOR_GOOD.into() };
                self.keep_the_no(&ev, LeftOut::of(req, &only_for_good, self.nobody_there() && wanted == "allow_once"));
                cancelled(&ev["id"])
            }
        })
    }

    fn keep_the_no(&mut self, ev: &Value, left_out: Option<LeftOut>) {
        let Some(left_out) = left_out else { return };
        let session = self.session.as_deref();
        let call = &ev["params"]["toolCall"];
        let asks = call["_meta"]["x.ai/requestingSessionId"].as_str().or(ev["params"]["sessionId"].as_str());
        if ev["method"] != EXIT_PLAN_MODE && asks != session {
            self.leave_out_of_a_sub_agent(left_out);
        } else {
            self.leave_out(left_out, call["toolCallId"].as_str());
        }
    }
}

/// Why a call that was allowed did not run after all.
const ONLY_FOR_GOOD: &str = "it can only be allowed for good, not this once.";

/// A call as the agent names it in all its fields, for a judge that answers at once and shows it to
/// nobody: a command that is a list of words, or only the title (which never makes it a `Bash` that a
/// rule may allow), a tool of a server of the agent's
/// own by that server, and every file of an edit, a move or a delete, wherever it is named.
fn said_in_full(call: &Value, tool: String, mut input: Value) -> (String, Value) {
    let (raw, kind) = (&call["rawInput"], call["kind"].as_str().unwrap_or_default());
    let title = call["title"].as_str().unwrap_or_default();
    if kind == "execute" {
        let words = ["command", "CommandLine"].iter().find_map(|field| raw[*field].as_array());
        let joined = words.and_then(|words| shlex::try_join(words.iter().filter_map(Value::as_str)).ok());
        if raw.as_object().is_none_or(serde_json::Map::is_empty) {
            return (tool, json!({"command": title}));
        }
        if let Some(command) = joined {
            let folder = FOLDER_FIELDS.iter().find_map(|field| raw[*field].as_str());
            return ("Bash".into(), folder.map_or_else(|| json!({"command": command}), |folder| json!({"command": command, "folder": folder})));
        }
    }
    if tool == "call_mcp_tool" {
        let named = connected_tool(raw).filter(|(server, tool)| is_mcp_tool_name(server) && is_mcp_tool_name(tool)).map(|(server, tool)| format!("{server}__{tool}"));
        if let Some(named) = named.filter(|named| !kaels_own(named)) {
            let given = raw.get("Arguments").or_else(|| raw.get("arguments")).cloned().unwrap_or_else(|| json!({}));
            let given = given.as_str().and_then(|text| serde_json::from_str(text).ok()).unwrap_or(given);
            return (format!("mcp__{named}"), if given.is_object() { given } else { raw.clone() });
        }
    }
    let known = input["file_path"].as_str().map(String::from);
    let files: Vec<String> = files_named(call).into_iter().filter(|file| Some(file) != known.as_ref()).collect();
    if let (false, Some(fields)) = (files.is_empty(), input.as_object_mut()) {
        fields.insert("paths".into(), json!(files));
    }
    let says_so = |word: &str| tool.to_ascii_lowercase().contains(word);
    let by_kind = matches!(kind, "edit" | "delete" | "move") && !["edit", "write", "patch", "delete", "remove", "move", "rename", "create", "replace"].iter().any(|word| says_so(word));
    (if by_kind { format!("acp_{kind}") } else { tool }, input)
}

/// The files a call names outside its plain fields: its `locations`, the diffs in its content, and
/// the headers of a patch in its input.
fn files_named(call: &Value) -> Vec<String> {
    let list = |field: &str| call[field].as_array().into_iter().flatten();
    let located = list("locations").filter_map(|place| place["path"].as_str());
    let changed = list("content").filter(|part| part["type"] == "diff").filter_map(|part| part["path"].as_str());
    let texts = call["rawInput"].as_object().into_iter().flat_map(|fields| fields.values()).filter_map(Value::as_str).filter(|text| text.contains("*** "));
    let patched = texts.flat_map(str::lines).filter_map(|line| ["*** Update File: ", "*** Add File: ", "*** Delete File: ", "*** Move to: "].iter().find_map(|header| line.strip_prefix(header)));
    let mut files: Vec<String> = Vec::new();
    for file in located.chain(changed).chain(patched).map(str::trim).filter(|file| !file.is_empty()) {
        if !files.iter().any(|known| known == file) {
            files.push(file.to_string());
        }
    }
    files
}

impl Acp {
    /// Antigravity's own remarks on a call, which it adds to the input of every tool: no part of
    /// what the call does, and a rule that looks for paths would read them as such.
    fn leave_out_remarks(&self, call: &mut Value) {
        if self.agent != Agent::Antigravity {
            return;
        }
        if let Some(raw) = call["rawInput"].as_object_mut() {
            REMARKS.iter().for_each(|remark| drop(raw.remove(*remark)));
        }
    }

    /// Names the folder a command runs in, when it is not the session's own, and returns it when
    /// it is outside the project (see [`name_folder`]). Of two folders the one that differs counts.
    fn name_command_folder(&self, input: &mut Value, raw: &Value) -> Option<String> {
        let project = self.request.as_ref().map(|req| req.dir.clone()).unwrap_or_default();
        for folder in FOLDER_FIELDS.iter().filter_map(|field| raw[*field].as_str()).map(str::trim).filter(|dir| !dir.is_empty()) {
            let outside = name_folder(input, folder, &project);
            if input.get("folder").is_some() {
                return outside;
            }
        }
        None
    }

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

/// Grok's own request, beside ACP, to leave the plan mode that its model can enter by itself.
const EXIT_PLAN_MODE: &str = "_x.ai/exit_plan_mode";

impl Acp {
    pub(super) fn asks_grok_in_auto(&self) -> bool {
        self.agent == Agent::Grok && self.request.as_ref().is_some_and(|req| req.mode == Mode::Auto)
    }

    /// In auto mode, one of the two questions Grok asks its client beside ACP. In any other they are
    /// refused as unknown, and then a plan that Grok's model shows ends its turn. FOUND with grok
    /// 1.0.116 (2026-12-26): it stops with `cancelled`. So here the plan is asked about, as Claude
    /// Code's is, and `approved` has Grok go on with it; to its own question the model is told to
    /// pick, which Grok passes on as the tool's failure.
    pub(super) fn groks_own_question(&mut self, method: &str, ev: &Value) -> Vec<Event> {
        if method != EXIT_PLAN_MODE {
            self.outbound.push(format!("{}\n", json!({"jsonrpc":"2.0","id":ev["id"],"error":{"code":-32601,"message":auto_skip::PICK_YOURSELF}})));
            return vec![];
        }
        let id = ev["id"].to_string();
        self.permissions.insert(id.clone(), ev.clone());
        let tool = plan_mode::SHOWS_THE_PLAN;
        let input = kael_approval::infrastructure::tool_input_wire::tool_input_from_json(&json!({"plan": ev["params"]["planContent"].as_str().unwrap_or("")}));
        let summary = kael_approval::domain::review::describe(tool, &input);
        vec![Event::PermissionRequest(PermissionRequest { id, tool: tool.into(), input, summary, blocked_path: None })]
    }
}

/// What Grok reads with a tool of its own, as Claude Code's tool for the same: it asks about these
/// when a hook has it ask (Kael's own in auto mode, see `grok_cli::asks_kael`). What Grok adds to the
/// call says which tool it is, which the model does not write.
fn groks_look(call: &Value) -> Option<(String, Value)> {
    let about = &call["_meta"]["x.ai/tool"];
    let raw = &call["rawInput"];
    if about["namespace"] != "grok_build" {
        return None;
    }
    match about["name"].as_str()? {
        "monitor" => raw["command"].is_string().then(|| ("monitor".to_string(), json!({"command": raw["command"]}))),
        "read_file" => raw["target_file"].as_str().map(|file| ("Read".to_string(), json!({"file_path": file}))),
        "grep" => {
            let fields = ["pattern", "path", "glob"].iter().filter(|field| raw[**field].is_string());
            raw["pattern"].is_string().then(|| ("Grep".to_string(), fields.map(|field| (field.to_string(), raw[*field].clone())).collect::<serde_json::Map<_, _>>().into()))
        }
        _ => None,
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

/// The input fields that say where a command runs: Antigravity's, Grok's and dsh's.
const FOLDER_FIELDS: [&str; 3] = ["Cwd", "cwd", "workdir"];

/// See [`Acp::leave_out_remarks`].
pub(super) const REMARKS: [&str; 2] = ["toolSummary", "toolAction"];

/// The command of an execute call, from the field its raw input names it by (`command`, or
/// Antigravity's `CommandLine`, which nearly always names its folder too: see
/// [`Acp::name_command_folder`]). One whose folder can't be read is not taken for a plain
/// command: the rules judge a command as run in the project. Antigravity and Grok mark a shell
/// call `kind: "execute"`; the DeepSeek Harness marks every tool `kind: "other"` and names its
/// shell tool `tool:bash`.
fn shell_command(call: &Value) -> Option<&str> {
    let raw = &call["rawInput"];
    let name = call["name"].as_str().or(call["title"].as_str()).unwrap_or("");
    let is_shell = call["kind"] == "execute" || name == "tool:bash";
    if !is_shell || FOLDER_FIELDS.iter().any(|k| !raw[*k].is_null() && !raw[*k].is_string()) {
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
