//! Claude's SDK `elicitation` control request and response. Keep wire schemas here.

use serde_json::{json, Value};
use crate::infrastructure::mcp_elicitation_wire;
use crate::{ElicitationRequest, ElicitationAnswer};

pub(super) fn request(ev: &Value) -> Option<ElicitationRequest> {
    let r = &ev["request"];
    if r["subtype"] != "elicitation" { return None; }
    let mode = r.get("mode").map_or("form", |m| m.as_str().unwrap_or("unsupported"));
    let kind = mcp_elicitation_wire::kind(mode, &r["requested_schema"], &r["property_order"], r["url"].as_str());
    Some(ElicitationRequest {
        id: ev["request_id"].as_str()?.into(),
        server: r["mcp_server_name"].as_str().unwrap_or("MCP server").into(),
        message: r["message"].as_str().unwrap_or("The server needs your input").into(),
        kind,
    })
}

pub(super) fn response(req: &ElicitationRequest, answer: &ElicitationAnswer) -> String {
    let answer = mcp_elicitation_wire::result(&req.kind, answer);
    json!({"type":"control_response","response":{"subtype":"success","request_id":req.id,"response":answer}}).to_string()
}
