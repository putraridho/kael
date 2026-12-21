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
//! - `item/tool/requestUserInput`: the model's own questions (its `request_user_input`
//!   tool), as jev's question card, when the backend asks questions (see
//!   [`CodexBackend::with_questions`]); refused otherwise.
//!
//! Anything else (dynamic tools, auth refresh) is refused, as `codex exec` refuses it.

use serde_json::{json, Value};

use super::super::stream_events::shell_script;
use super::{line, CodexBackend};
use crate::infrastructure::mcp_elicitation_wire;
use crate::{Decision, ElicitationAnswer, ElicitationRequest, Event, PermissionRequest};
use jev_approval::domain::question::{self, Answer, Question, QuestionOption, QuestionRequest};

const COMMAND: &str = "item/commandExecution/requestApproval";
const FILE_CHANGE: &str = "item/fileChange/requestApproval";
const PERMISSIONS: &str = "item/permissions/requestApproval";
const ELICITATION: &str = "mcpServer/elicitation/request";
const USER_INPUT: &str = "item/tool/requestUserInput";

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
    pub(super) fn server_request(&self, method: &str, id: &Value, params: &Value) -> Vec<Event> {
        let key = id.to_string();
        let asked = match method {
            COMMAND => Some((COMMAND, Event::PermissionRequest(command_request(key.clone(), params)))),
            FILE_CHANGE => Some((FILE_CHANGE, Event::PermissionRequest(self.file_change_request(key.clone(), params)))),
            PERMISSIONS => Some((PERMISSIONS, Event::PermissionRequest(permissions_request(key.clone(), params)))),
            ELICITATION => Some((ELICITATION, elicitation(key.clone(), params))),
            USER_INPUT if self.questions => questions(key.clone(), params).map(|q| (USER_INPUT, Event::QuestionRequest(q))),
            _ => None,
        };
        let mut state = self.state();
        match asked {
            Some((method, event)) => {
                state.pending.insert(key, Pending { id: id.clone(), method, params: params.clone() });
                vec![event]
            }
            None => {
                let refusal = json!({"code": -32601, "message": format!("jev-code does not answer {method}")});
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

    /// The reply to a permission question; `None` when it is no longer waiting.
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
        Some(reply(&pending.id, result))
    }

    /// The reply to a server's question for information; `None` when it is no longer waiting.
    pub(in super::super) fn elicitation_answer(&self, req: &ElicitationRequest, answer: &ElicitationAnswer) -> Option<String> {
        let pending = self.state().pending.remove(&req.id)?;
        Some(reply(&pending.id, mcp_elicitation_wire::result(&req.kind, answer)))
    }

    /// The reply to the model's questions; `None` when it is no longer waiting. Each answer
    /// goes under its question's id. Codex has no way to decline, so a skipped set answers
    /// every question with the reason, which the model reads.
    pub(in super::super) fn question_answer(&self, req: &QuestionRequest, answers: &[Answer]) -> Option<String> {
        let pending = self.state().pending.remove(&req.id)?;
        let ids: Vec<&str> = pending.params["questions"].as_array().into_iter().flatten().map(|q| q["id"].as_str().unwrap_or("")).collect();
        let declined = match question::reply(req, answers) {
            question::Reply::Answered(_) => None,
            question::Reply::Declined(why) => Some(why),
        };
        let mut by_id = serde_json::Map::new();
        for (i, id) in ids.iter().enumerate() {
            let said: Vec<String> = match (declined, answers.get(i)) {
                (Some(why), _) => vec![why.to_string()],
                (None, Some(Answer::Picked { labels, other })) => {
                    labels.iter().cloned().chain(other.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(String::from)).collect()
                }
                (None, _) => Vec::new(),
            };
            by_id.insert((*id).to_string(), json!({"answers": said}));
        }
        Some(reply(&pending.id, json!({"answers": by_id})))
    }

    /// A patch: one file is an `Edit` of it, judged by the edit rules; several are one
    /// question naming them all. The files come from the patch's `item/started`.
    fn file_change_request(&self, id: String, params: &Value) -> PermissionRequest {
        let paths = params["itemId"].as_str().and_then(|item| self.state().file_changes.get(item).cloned()).unwrap_or_default();
        let blocked = params["grantRoot"].as_str().map(String::from);
        match paths.as_slice() {
            [path] => permission(id, "Edit", json!({"file_path": path}), blocked),
            _ => permission(id, "codex_apply_patch", json!({"paths": paths, "reason": params["reason"]}), blocked),
        }
    }
}

/// The answer line (without the newline: the runner adds it).
fn reply(id: &Value, result: Value) -> String {
    json!({"id": id, "result": result}).to_string()
}

fn permission(id: String, tool: &str, input: Value, blocked_path: Option<String>) -> PermissionRequest {
    let input = jev_approval::infrastructure::tool_input_wire::tool_input_from_json(&input);
    let summary = jev_approval::domain::review::describe(tool, &input);
    PermissionRequest { id, tool: tool.to_string(), input, summary, blocked_path }
}

/// A command, without the `bash -lc` wrapper, so the rules see what the person would type.
/// One with no command (a network approval) is named by its reason.
fn command_request(id: String, params: &Value) -> PermissionRequest {
    let command = shell_script(params["command"].as_str().unwrap_or("")).trim().to_string();
    if command.is_empty() {
        return permission(id, "codex_command", json!({"reason": params["reason"]}), None);
    }
    let mut input = json!({"command": command});
    if let Some(reason) = params["reason"].as_str() {
        input["description"] = json!(reason);
    }
    permission(id, "Bash", input, None)
}

fn permissions_request(id: String, params: &Value) -> PermissionRequest {
    permission(id, "codex_permissions", json!({"permissions": params["permissions"], "reason": params["reason"]}), None)
}

/// The model's questions as jev's: header, question and choices. Codex has no multi-select;
/// its "other" answer is the card's own box. `None` when it asked nothing, which is refused.
fn questions(id: String, params: &Value) -> Option<QuestionRequest> {
    let questions: Vec<Question> = params["questions"]
        .as_array()?
        .iter()
        .map(|q| Question {
            header: q["header"].as_str().unwrap_or("").to_string(),
            text: q["question"].as_str().unwrap_or("").to_string(),
            options: q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|o| QuestionOption { label: o["label"].as_str().unwrap_or("").to_string(), description: o["description"].as_str().unwrap_or("").to_string() })
                .collect(),
            multi_select: false,
        })
        .filter(|q| !q.text.is_empty())
        .collect();
    if questions.is_empty() {
        return None;
    }
    let input = jev_approval::infrastructure::tool_input_wire::tool_input_from_json(params);
    Some(QuestionRequest { id, questions, input })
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
