//! JSON-RPC 2.0 framing: one line in, at most one line out.

use std::sync::Arc;

use serde_json::{json, Value};

use super::tool_arguments::call_tool;
use super::tool_schema::tools_list;
use crate::application::ports::{DelegateApi, MailboxApi, PartyControl};
use crate::domain::worker_mailbox::PLANNER;

/// Protocol versions this server speaks, newest first. A client's requested version is
/// echoed when it is one of these, else the newest is offered (the client then decides).
pub(super) const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

fn rpc_result(id: &Value, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn rpc_error(id: &Value, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

fn initialize_result(params: &Value) -> Value {
    let requested = params["protocolVersion"].as_str();
    let version = PROTOCOL_VERSIONS.iter().find(|v| Some(**v) == requested).unwrap_or(&PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "kael-delegate", "version": env!("CARGO_PKG_VERSION") }
    })
}

/// Who is on the other end of a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Role {
    /// The planner: every tool (plus `party_*` when connected to a party task).
    Planner,
    /// A `kael party` chat whose normal delegation gate is closed: only `party_*` tools.
    PartyOnly,
    /// A `kael party` chat in Plan mode: only read-only `party_list`, `party_read`, `party_wait`.
    PartyReadOnly,
    /// A worker with this id: only the messaging tools, as itself.
    Worker(String),
}

impl Role {
    /// The name this connection sends and reads messages under.
    pub(super) fn mailbox_name(&self) -> &str {
        match self {
            Role::Planner | Role::PartyOnly | Role::PartyReadOnly => PLANNER,
            Role::Worker(id) => id,
        }
    }

    pub(super) fn is_party_only(&self) -> bool {
        matches!(self, Role::PartyOnly | Role::PartyReadOnly)
    }
}

/// What the protocol layer needs: the delegation API, mailbox, and optional party control,
/// for the one `role` that connected. Cloning shares them, which is how parallel calls run
/// concurrently.
#[derive(Clone)]
pub(super) struct Server {
    pub(super) api: Arc<dyn DelegateApi>,
    pub(super) mail: Arc<dyn MailboxApi>,
    pub(super) party: Option<Arc<dyn PartyControl>>,
    pub(super) role: Role,
    /// Kael calls this planner back when its workers have ended, so `wait` never holds its
    /// turn: it collects what has ended.
    pub(super) called_back: bool,
    /// Kael's settings, keys or version changed since these workers started: this planner may
    /// collect them, and starts none that would run with the old ones.
    pub(super) only_collects: bool,
}

/// One line in, at most one line out. A notification (no `id`) never gets a reply.
pub(super) async fn handle(line: &str, server: &Server) -> Option<String> {
    let Ok(msg) = serde_json::from_str::<Value>(line) else {
        return Some(rpc_error(&Value::Null, -32700, "parse error: not valid JSON"));
    };
    if !msg.is_object() {
        return Some(rpc_error(&Value::Null, -32600, "invalid request: expected a JSON object (batches are not supported)"));
    }
    let id = msg.get("id").filter(|i| !i.is_null())?.clone();
    let Some(method) = msg["method"].as_str() else {
        return msg.get("result").is_none().then(|| rpc_error(&id, -32600, "invalid request: no method"));
    };
    let params = &msg["params"];
    Some(match method {
        "initialize" => rpc_result(&id, initialize_result(params)),
        "ping" => rpc_result(&id, json!({})),
        "tools/list" => rpc_result(&id, tools_list(&server.role, server.called_back, server.party.is_some())),
        "tools/call" => match call_tool(server, params).await {
            Ok(result) => rpc_result(&id, result),
            Err(message) => rpc_error(&id, -32602, &message),
        },
        other => rpc_error(&id, -32601, &format!("method not found: {other}")),
    })
}
