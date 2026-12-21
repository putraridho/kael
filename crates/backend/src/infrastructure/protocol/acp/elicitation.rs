//! Standard ACP v1 elicitation, kept separate from tool permission decisions.
//! Wire reference: https://agentclientprotocol.com/protocol/v1/elicitation

use serde_json::{json, Value};
use super::Acp;
use crate::{ElicitationAnswer, ElicitationRequest, Event};
use crate::infrastructure::mcp_elicitation_wire;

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
        Some(json!({"jsonrpc":"2.0","id":id,"result":mcp_elicitation_wire::result(&req.kind, answer)}).to_string())
    }

    pub(super) fn cancel_elicitation(&mut self, id: &Value) -> Vec<Event> {
        let key = id.to_string();
        if self.elicitations.remove(&key).is_none() { return vec![]; }
        self.outbound.push(format!("{}\n", json!({"jsonrpc":"2.0","id":id,
            "error":{"code":-32800,"message":"Request cancelled"}})));
        vec![Event::PermissionWithdrawn { id: key }]
    }
}
