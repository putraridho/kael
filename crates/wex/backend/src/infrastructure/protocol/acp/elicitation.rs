//! Standard ACP v1 elicitation, kept separate from tool permission decisions.
//! Wire reference: https://agentclientprotocol.com/protocol/v1/elicitation

use serde_json::{json, Value};
use super::Acp;
use crate::{ElicitationAnswer, ElicitationRequest, Event};
use crate::domain::left_out::LeftOut;
use crate::infrastructure::mcp_elicitation_wire;
use kael_approval::domain::mode::Mode;

impl Acp {
    pub(super) fn elicit(&mut self, ev: &Value) -> Vec<Event> {
        let params = &ev["params"];
        let mode = params["mode"].as_str().unwrap_or_default();
        let valid = self.active && self.session.is_some()
            && params["sessionId"].as_str() == self.session.as_deref()
            && params.get("requestId").is_none()
            && params["message"].is_string()
            && matches!(mode, "form" | "url");
        let key = ev["id"].to_string();
        if !valid || self.elicitations.contains_key(&key) {
            if self.active {
                self.leave_question_out(params["message"].as_str().unwrap_or("a question that Kael can't show"));
            }
            self.outbound.push(format!("{}\n", json!({"jsonrpc":"2.0","id":ev["id"],
                "error":{"code":-32602,"message":"Invalid or unsupported elicitation scope or mode"}})));
            return vec![];
        }
        let kind = mcp_elicitation_wire::kind(mode, &params["requestedSchema"], &Value::Null, params["url"].as_str());
        self.elicitations.insert(key.clone(), ev["id"].clone());
        vec![Event::ElicitationRequest(ElicitationRequest {
            id: key, server: self.agent.label().to_string(),
            message: params["message"].as_str().unwrap_or_default().to_string(), kind,
        })]
    }

    pub fn elicitation_answer(&mut self, req: &ElicitationRequest, answer: &ElicitationAnswer) -> Option<String> {
        let id = self.elicitations.remove(&req.id)?;
        if !matches!(answer, ElicitationAnswer::Accept(_)) {
            self.leave_question_out(&req.message);
        }
        Some(json!({"jsonrpc":"2.0","id":id,"result":mcp_elicitation_wire::result(&req.kind, answer)}).to_string())
    }

    /// In auto mode nobody is there for a question, also not for the agent's own (Antigravity's
    /// `ask_question` comes this way), so one without an answer is left out like a call.
    fn leave_question_out(&mut self, message: &str) {
        if self.request.as_ref().is_some_and(|req| req.mode == Mode::Auto) {
            self.leave_out(LeftOut::question(message), None);
        }
    }

    pub(super) fn cancel_elicitation(&mut self, id: &Value) -> Vec<Event> {
        let key = id.to_string();
        if self.elicitations.remove(&key).is_none() { return vec![]; }
        self.outbound.push(format!("{}\n", json!({"jsonrpc":"2.0","id":id,
            "error":{"code":-32800,"message":"Request cancelled"}})));
        vec![Event::PermissionWithdrawn { id: key }]
    }
}
