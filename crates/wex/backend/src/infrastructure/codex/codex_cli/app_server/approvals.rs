//! The app server's questions (server requests) as jev's permission and elicitation requests,
//! and the answers to them. Each question is kept until it is answered or the server says it
//! no longer needs the answer (`serverRequest/resolved`).
//!
//! - `item/commandExecution/requestApproval`: a command, judged as `Bash`.
//! - `item/fileChange/requestApproval`: a patch; one file is judged as `Edit`.
//! - `item/permissions/requestApproval`: more sandbox access for the rest of the turn.
//! - `mcpServer/elicitation/request`: an MCP tool approval (marked by `codex_approval_kind`),
//!   judged as `mcp__<server>__<tool>` like Claude's MCP tools; any other elicitation is the
//!   server asking the person for information.
//!
//! Anything else (dynamic tools, auth refresh) is refused, as
//! `codex exec` refuses it.

use serde_json::{json, Value};

use super::super::stream_events::shell_script;
use super::{line, CodexBackend};
use crate::domain::left_out::{told_beside, LeftOut};
use crate::infrastructure::command_folder::name_folder;
use crate::infrastructure::mcp_elicitation_wire;
use kael_approval::domain::mode::Mode;
use crate::{Decision, ElicitationAnswer, ElicitationRequest, Event, PermissionRequest};

const COMMAND: &str = "item/commandExecution/requestApproval";
/// How the id of a command's second approval begins: its sandbox stopped it after a yes, and
/// Codex asks to run it again without one.
const SANDBOX_RETRY: &str = "sandbox-retry:";
/// The `kind` of a question about text typed into a running terminal, which is quoted at the end of
/// its command (`write_stdin --session-id 3 'ls\n'`). FOUND with codex 0.180.0 (2026-12-26): only for a
/// terminal that runs outside the sandbox.
const TYPED: &str = "writeStdin";
const FILE_CHANGE: &str = "item/fileChange/requestApproval";
const PERMISSIONS: &str = "item/permissions/requestApproval";
const ELICITATION: &str = "mcpServer/elicitation/request";
const USER_INPUT: &str = "item/tool/requestUserInput";

/// Told to the person of a patch refused because its files are unknown.
const UNKNOWN_PATCH: &str = "\u{2717} skipped, auto mode goes on: a patch of which Codex did not say the files";

/// The `_meta` key and value Codex marks an MCP tool approval with.
const APPROVAL_KIND_KEY: &str = "codex_approval_kind";
const MCP_TOOL_CALL: &str = "mcp_tool_call";

/// A question that waits for its answer: the server's request id and what it asked.
pub(in super::super) struct Pending {
    id: Value,
    method: &'static str,
    params: Value,
}

impl CodexBackend {
    /// With nobody there, a patch that Kael knows no file of is refused: it may change any.
    fn refuse_unknown_patch(&self, id: &Value, params: &Value) -> Vec<Event> {
        let left_out = LeftOut::Call { summary: "your patch".into(), why: "Kael could not see which files it changes. Make the change with a command instead.".into() };
        let answer = self.with_reason(Some(left_out), params, reply(id, json!({"decision": "decline"})));
        self.state().outbound.push(format!("{answer}\n"));
        vec![Event::Hint(UNKNOWN_PATCH.into())]
    }

    pub(super) fn server_request(&self, method: &str, id: &Value, params: &Value) -> Vec<Event> {
        let key = id.to_string();
        if method == FILE_CHANGE && self.nobody_there() && self.patch_of(params).is_empty() {
            return self.refuse_unknown_patch(id, params);
        }
        let asked = match method {
            COMMAND => Some((COMMAND, Event::PermissionRequest(self.command_request(key.clone(), params)))),
            FILE_CHANGE => Some((FILE_CHANGE, Event::PermissionRequest(self.file_change_request(key.clone(), params)))),
            PERMISSIONS => Some((PERMISSIONS, Event::PermissionRequest(permissions_request(key.clone(), params)))),
            ELICITATION => Some((ELICITATION, elicitation(key.clone(), params))),
            USER_INPUT => {
                let Some(req) = super::user_input::request(key.clone(), params) else {
                    self.state().outbound.push(line(json!({"id": id, "error": {"code": -32602,
                        "message": "Malformed or unsupported agent questions (secret input is unavailable)"}})));
                    return vec![];
                };
                Some((USER_INPUT, Event::QuestionRequest(req)))
            }
            _ => None,
        };
        let mut state = self.state();
        match asked {
            Some((method, event)) => {
                state.pending.insert(key, Pending { id: id.clone(), method, params: params.clone() });
                vec![event]
            }
            None => {
                let refusal = json!({"code": -32601, "message": format!("Kael does not answer {method}")});
                state.outbound.push(line(json!({"id": id, "error": refusal})));
                vec![]
            }
        }
    }

    /// The server settled a question by itself (the turn was interrupted, it timed out).
    pub(super) fn resolved(&self, id: &Value) -> Vec<Event> {
        let key = id.to_string();
        match self.state().pending.remove(&key) {
            Some(_) => vec![Event::PermissionWithdrawn { id: key }],
            None => vec![],
        }
    }

    /// The reply to a permission question; `None` when it is no longer waiting. A `decline` has no
    /// room for a reason (the model reads "rejected by user"), so with nobody there it goes with a
    /// message into the turn that asked, a sub-agent's into its own. The message is written first: the turn waits for the reply, so the
    /// model has both at its next step. VERIFIED against codex 0.180.0 (2026-12-26).
    pub(in super::super) fn permission_answer(&self, req: &PermissionRequest, decision: &Decision) -> Option<String> {
        let pending = self.state().pending.remove(&req.id)?;
        let result = match pending.method {
            COMMAND | FILE_CHANGE => json!({"decision": match decision {
                Decision::Allow => "accept",
                Decision::AllowAlways => "acceptForSession",
                Decision::Deny { .. } => "decline",
            }}),
            PERMISSIONS => {
                let granted = match decision {
                    Decision::Deny { .. } => json!({}),
                    _ => pending.params["permissions"].clone(),
                };
                json!({"permissions": granted, "scope": "turn"})
            }
            _ => json!({"action": if matches!(decision, Decision::Deny { .. }) { "decline" } else { "accept" }, "content": null}),
        };
        Some(self.with_reason(LeftOut::of(req, decision, self.nobody_there()), &pending.params, reply(&pending.id, result)))
    }

    /// `reply`, after a message that tells the model of `left_out`. It is Kael's and not the
    /// person's, so no steer waits for its answer (see [`CodexBackend::steer_response`]) and it is
    /// never reported as theirs.
    fn with_reason(&self, left_out: Option<LeftOut>, asked: &Value, reply: String) -> String {
        let told = left_out.and_then(|left_out| self.steer_quietly(&told_beside(&left_out), asked));
        told.map_or_else(|| reply.clone(), |told| format!("{told}\n{reply}"))
    }

    /// The reply to a server's question for information; `None` when it is no longer waiting. In
    /// auto mode nobody declined it, and the model is told so.
    pub(in super::super) fn elicitation_answer(&self, req: &ElicitationRequest, answer: &ElicitationAnswer) -> Option<String> {
        let pending = self.state().pending.remove(&req.id)?;
        let left_out = (self.nobody_there() && !matches!(answer, ElicitationAnswer::Accept(_))).then(|| LeftOut::question(&req.message));
        Some(self.with_reason(left_out, &pending.params, reply(&pending.id, mcp_elicitation_wire::result(&req.kind, answer))))
    }

    pub(in super::super) fn question_answer(&self, req: &kael_approval::domain::question::QuestionRequest, answers: &[kael_approval::domain::question::Answer]) -> Option<String> {
        let mut state = self.state();
        if state.pending.get(&req.id)?.method != USER_INPUT { return None; }
        let pending = state.pending.remove(&req.id)?;
        let original = super::user_input::request(req.id.clone(), &pending.params)?;
        Some(reply(&pending.id, super::user_input::result(&original, answers)))
    }

    /// A command, without the `bash -lc` wrapper, so the rules see what the person would type.
    /// Run in a folder other than the turn's, it names that folder, which is also the path that
    /// blocks it when it is outside the project. One with no command (a network approval) is
    /// named by its reason.
    fn command_request(&self, id: String, params: &Value) -> PermissionRequest {
        let command = shell_script(params["command"].as_str().unwrap_or("")).trim().to_string();
        let typed = shlex::split(&command).filter(|_| params["kind"] == TYPED && self.nobody_there()).and_then(|mut words| words.pop());
        let command = typed.map_or(command, |text| text.replace("\\n", "\n").trim().to_string());
        if command.is_empty() {
            return permission(id, "codex_command", json!({"reason": params["reason"]}), None);
        }
        let mut input = json!({"command": command});
        if let Some(reason) = params["reason"].as_str() {
            input["description"] = json!(reason);
        }
        if params["approvalId"].as_str().is_some_and(|id| id.starts_with(SANDBOX_RETRY)) {
            input[kael_approval::domain::auto_skip::ASKED_AGAIN] = json!("Codex's sandbox stopped it; a yes runs it again without the sandbox");
        }
        let project = self.state().request.as_ref().map(|r| r.dir.clone()).unwrap_or_default();
        let outside = params["cwd"].as_str().and_then(|cwd| name_folder(&mut input, cwd, &project));
        permission(id, "Bash", input, outside)
    }

    /// What the patch a question is about changes, as its item said.
    fn patch_of(&self, params: &Value) -> Vec<Value> {
        params["itemId"].as_str().and_then(|item| self.state().file_changes.get(item).cloned()).unwrap_or_default()
    }

    /// Whether nobody is there to answer.
    pub(super) fn nobody_there(&self) -> bool {
        let state = self.state();
        state.unattended.unwrap_or_else(|| state.request.as_ref().is_some_and(|req| req.mode == Mode::Auto))
    }

    /// A patch: one file is an `Edit` of it, judged by the edit rules; several, or one that moves,
    /// are one question naming every place. The changes come from the patch's `item/started`.
    fn file_change_request(&self, id: String, params: &Value) -> PermissionRequest {
        let changes = self.patch_of(params);
        let paths: Vec<Value> = changes.iter().flat_map(|c| [&c["path"], &c["move_path"]]).filter(|p| p.is_string()).cloned().collect();
        let blocked = params["grantRoot"].as_str().map(String::from);
        match paths.as_slice() {
            [path] => permission(id, "Edit", json!({"file_path": path, "changes": changes}), blocked),
            _ => permission(id, "codex_apply_patch", json!({"paths": paths, "reason": params["reason"], "changes": changes}), blocked),
        }
    }
}

/// One file of a patch as its question carries it: the path, what is done to it (`add`, `delete`
/// or `update`), the diff, and where it moves.
pub(super) fn file_change(change: &Value) -> Value {
    let kind = &change["kind"];
    let mut flat = json!({"path": change["path"], "kind": kind["type"].as_str().or(kind.as_str()), "diff": change["diff"]});
    if let Some(to) = kind["move_path"].as_str() {
        flat["move_path"] = to.into();
    }
    flat
}

/// The answer line (without the newline: the runner adds it).
fn reply(id: &Value, result: Value) -> String {
    json!({"id": id, "result": result}).to_string()
}

fn permission(id: String, tool: &str, input: Value, blocked_path: Option<String>) -> PermissionRequest {
    let input = kael_approval::infrastructure::tool_input_wire::tool_input_from_json(&input);
    let summary = kael_approval::domain::review::describe(tool, &input);
    PermissionRequest { id, tool: tool.to_string(), input, summary, blocked_path }
}

fn permissions_request(id: String, params: &Value) -> PermissionRequest {
    permission(id, "codex_permissions", json!({"permissions": params["permissions"], "reason": params["reason"]}), None)
}

/// An MCP tool approval as a permission request for `mcp__<server>__<tool>` with the call's
/// arguments; any other elicitation as a question for the person.
fn elicitation(id: String, params: &Value) -> Event {
    let meta = &params["_meta"];
    let server = params["serverName"].as_str().unwrap_or("mcp");
    if meta[APPROVAL_KIND_KEY] == MCP_TOOL_CALL {
        let tool = meta["tool_name"].as_str().unwrap_or("tool");
        let input = if meta["tool_params"].is_object() { meta["tool_params"].clone() } else { json!({}) };
        return Event::PermissionRequest(permission(id, &format!("mcp__{server}__{tool}"), input, None));
    }
    let mode = params["mode"].as_str().unwrap_or("form");
    Event::ElicitationRequest(ElicitationRequest {
        id,
        server: server.to_string(),
        message: params["message"].as_str().unwrap_or("The server needs your input").to_string(),
        kind: mcp_elicitation_wire::kind(mode, &params["requestedSchema"], &Value::Null, params["url"].as_str()),
    })
}
