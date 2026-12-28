//! The ACP transport of Antigravity (`agy acp`) and of Grok Build (`grok agent stdio`). Print
//! mode soft-denies tools needing approval; ACP keeps stdin open and sends those questions
//! through the host approver.
//! Protocol: https://agentclientprotocol.com/protocol/v1/tool-calls

use std::collections::HashMap;

use serde_json::{json, Value};

mod permission;
mod capabilities;
mod elicitation;
mod go_on;
mod prompt_usage;
mod tool_row;
#[cfg(test)]
mod tests;
mod update;

use crate::infrastructure::gemini::gemini_cli::errors::inline_quota_notice;
use crate::infrastructure::gemini::gemini_cli::stream_events::finish_or_empty;
use crate::infrastructure::image_file::inline_images;
use crate::infrastructure::usage_measurement::add;
use crate::{Event, Measurement, McpAttachment, TurnRequest, Usage};
use kael_approval::domain::mode::Mode;

/// Which CLI is on the other end. Only what genuinely differs branches on it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Agent {
    /// Advertises its modes (`default`, `accept-edits`, `plan`); only advertised ones are used.
    #[default]
    Antigravity,
    /// Advertises none but takes `default` and `plan` (checked against grok 1.0.92 on
    /// 2026-11-21: `acceptEdits`, `dontAsk` and `bypassPermissions` are refused as unknown).
    /// With no accept-edits mode an edit is asked about too, so an edit request is passed on
    /// as `Edit` with its path, for the approver to judge.
    Grok,
    /// DeepSeek Harness (`dsh --profile acp`). No `session/set_model` or `session/set_mode`:
    /// the model and the reasoning effort travel as `session/set_config_option`, and a resumed
    /// session is `session/resume` (checked against dsh 0.2.2-rc.5 on 2026-12-06). Every tool
    /// call is `kind: "other"`, so its bash and edit tools are recognised by name.
    DeepSeek,
}

impl Agent {
    fn label(self) -> &'static str {
        match self {
            Agent::Antigravity => "antigravity ACP",
            Agent::Grok => "grok ACP",
            Agent::DeepSeek => "dsh ACP",
        }
    }
}

/// The reasoning-effort spelling an agent's `session/set_config_option` takes. Grok uses the
/// same `low`/`medium`/`high` as [`crate::Effort::name`]; DeepSeek's native levels are
/// `off`/`low`/`high`/`max` (see [`crate::Effort::deepseek_name`]).
fn effort_value(agent: Agent, effort: crate::Effort) -> &'static str {
    match agent {
        Agent::DeepSeek => effort.deepseek_name(),
        _ => effort.name(),
    }
}

/// The option to set for `effort` among the `configOptions` a `session/new` answer carries: a
/// `select` in the ACP `thought_level` category (or, for an agent that leaves the category out,
/// one whose id names effort or thinking), and its value whose id or name is the effort's word
/// (`low`, `medium`, `high`). `None` when nothing fits, so an agent is only ever sent a value it
/// listed. Spec: https://agentclientprotocol.com/protocol/session-config-options
fn advertised_effort(options: &Value, effort: crate::Effort) -> Option<(String, String)> {
    let word = effort.name();
    let named = |o: &&Value| {
        let id = o["id"].as_str().unwrap_or_default().to_ascii_lowercase();
        o["category"] == "thought_level" || (o["category"].is_null() && (id.contains("effort") || id.contains("thinking") || id.contains("thought")))
    };
    let option = options.as_array()?.iter().filter(|o| o["type"].as_str().is_none_or(|t| t == "select")).find(named)?;
    let values = option["options"].as_array()?.iter().flat_map(|v| v["options"].as_array().cloned().unwrap_or_else(|| vec![v.clone()]));
    let value = values
        .filter_map(|v| Some((v["value"].as_str()?.to_string(), v["name"].as_str().unwrap_or_default().to_ascii_lowercase())))
        .find(|(value, name)| value.eq_ignore_ascii_case(word) || name == word)?
        .0;
    Some((option["id"].as_str()?.to_string(), value))
}

#[derive(Default)]
pub(crate) struct Acp {
    agent: Agent,
    request: Option<TurnRequest>,
    /// The session id: taken from `session/new`'s answer, or recorded from the request when
    /// resuming, since `session/resume` does not echo it.
    session: Option<String>,
    /// Every piece of answer text of the turn, run together as the agent streamed it.
    text: String,
    /// Where the piece being written starts in `text`: what came before it was sent as
    /// [`Event::Text`] when a tool call ended it (see [`Acp::piece_so_far`]).
    piece_start: usize,
    /// The turn's consumption; before its last prompt ends, what is known of the context.
    usage: Usage,
    /// What the turn's finished prompts consumed; `None` before the first ends.
    consumed: Option<Usage>,
    outbound: Vec<String>,
    calls: HashMap<String, Value>,
    /// Calls whose tool row was sent: a call is announced once it says what it does.
    announced: std::collections::HashSet<String>,
    /// Calls whose row was sent and whose result was not, oldest first: results go out in
    /// this order (see [`Acp::results_in_order`]).
    awaiting: std::collections::VecDeque<String>,
    /// Background subagents spawned via `invoke_subagent` that have not yet been observed finished.
    running_sub_agents: Vec<update::RunningSubAgent>,
    /// Thinking streamed since the last other event, sent as one block before it.
    thought: String,
    permissions: HashMap<String, Value>,
    elicitations: HashMap<String, Value>,
    mode: String,
    active: bool,
    /// The request id of the prompt that runs: a turn has more than one when the agent stopped at
    /// something auto mode left out (see [`go_on`]).
    prompt_id: u64,
    skips: go_on::Skips,
    /// Whether nobody is there to answer, when that isn't what the turn's mode says (see
    /// [`crate::Backend::set_unattended`]).
    unattended: Option<bool>,
    /// Set as a session config option before the prompt. Grok: its `reasoning_effort` (`grok
    /// agent stdio` takes no `--reasoning-effort` flag and ignores the global one, checked
    /// against grok 1.0.100 on 2026-12-04). Antigravity: the option its `session/new` answer
    /// advertises in the ACP `thought_level` category, when it advertises one (see
    /// [`advertised_effort`]); otherwise the CLI keeps its own default.
    effort: Option<crate::Effort>,
    /// Antigravity only: the advertised effort option and the value to set it to.
    effort_option: Option<(String, String)>,
    /// MCP servers mounted with the session, as the standard ACP `McpServer` entries the
    /// `session/new` (and `session/resume` / `session/load`) params carry. Those that an
    /// agent has in its own settings are not among them: it starts them itself.
    mcp_servers: Vec<Value>,
    /// Those with a quiet tool (see [`McpAttachment::quiet`]): the server, and the tool as the
    /// model calls it.
    quiet_tools: Vec<(String, String)>,
    /// Calls to a quiet tool that are over: later updates of them say nothing new.
    quiet_done: std::collections::HashSet<String>,
    /// The capabilities from this turn's initialize response. Missing before the handshake;
    /// absent optional wire capabilities become unsupported only after initialization.
    negotiated: Option<capabilities::Negotiated>,
    /// Set when the agent refused to open a session with the MCP servers attached: the session
    /// was opened again without them, and the prompt says so.
    mcp_refused: Option<String>,
    /// True while a DeepSeek `session/resume` (id 2) is in flight; if `dsh` rejects the saved
    /// session id (e.g. a Claude UUID from before switching to `dsh`, or a deleted/moved session),
    /// we clear the id and fall back once to `session/new`.
    resuming: bool,
    /// The turn goes on in a copy of the session it names (see [`crate::Backend::copy_session`]).
    copies: bool,
    /// The answer to `session/fork` is awaited.
    forking: bool,
    /// The folder the agent knows that session by, where that is not the turn's.
    started_in: Option<std::path::PathBuf>,
}

/// The id of the request that has Grok copy a session; the copy is then loaded like any other.
const GROK_FORK: u64 = 7;

/// JSON-RPC's code for a request the agent does not know, as an older Grok says of [`GROK_FORK`].
const METHOD_NOT_FOUND: i64 = -32601;

/// ACP's code for something that is not there; Grok says it in the error's data (VERIFIED against
/// grok 1.0.116, 2026-12-26).
const RESOURCE_NOT_FOUND: i64 = -32002;

/// Whether an agent refused a session because it has none with that id.
fn is_lost(error: &Value) -> bool {
    error["code"] == RESOURCE_NOT_FOUND || matches!(error["data"]["code"].as_str(), Some("FS_NOT_FOUND" | "not_found"))
}

/// The mode for edit, as different versions name it.
const ACCEPTS_EDITS: &[&str] = &["accept-edits", "auto_edit", "autoEdit"];

/// The mode for auto: the one that asks about each edit too, so that Kael, which answers at once,
/// can skip one of `.git/hooks` or `.mcp.json`. Not Antigravity's own `auto`
/// (<https://antigravity.google/docs/cli/acp/>): that one runs some commands outside its sandbox
/// without a question (google-antigravity/antigravity-cli issue 1964).
const ASKS_ABOUT_ALL: &[&str] = &["default", "ask", "accept-edits", "auto_edit", "autoEdit"];

/// Told to a planner whose agent refused the delegate tool, so it does the work itself.
const MCP_REFUSED_NOTE: &str = "the delegate tool could not be attached this turn, so there are no workers: do every part of the task yourself.";

/// Told to an agent that refused only quiet servers.
const QUIET_REFUSED_NOTE: &str = "the plan tool could not be attached this turn: leave the plan as it is.";

/// Told to Antigravity after every prompt. Its file tools refuse a relative path
/// ("declaring permissions: failed to parse path: src/a.rs must be an absolute path", reported on
/// agy 1.5.31) before `agy` asks Kael for permission, and ACP has no answer that changes a call's
/// input. So the model has to write the full path itself, and this names the folder the session
/// was opened in: a worker's is its own worktree. Shell commands stay relative, since a worker may
/// not run one that names an absolute path ([`kael_approval::domain::worker_command`]).
fn absolute_paths_note(dir: &std::path::Path) -> String {
    format!(
        "If you open or edit files: the file tools refuse relative paths, so from the first call give them full paths. You work in `{}`, \
e.g. `{}` for `src/main.rs`. Shell commands already run in that folder: keep relative paths there.",
        dir.display(),
        dir.join("src/main.rs").display()
    )
}

/// Route prefix from `dsh`'s `session/new` / `session/resume` `configOptions`, falling back
/// to `"deepseek-official"` when none is advertised.
fn deepseek_route_prefix(options: &Value, model: &str) -> String {
    let parse_pair = |v: &Value| -> Option<(String, String)> {
        if let Some(s) = v.as_str() {
            let pair: Vec<String> = serde_json::from_str(s).ok()?;
            if pair.len() == 2 {
                return Some((pair[0].clone(), pair[1].clone()));
            }
        } else if let Some(arr) = v.as_array() {
            if arr.len() == 2 {
                return Some((arr[0].as_str()?.to_string(), arr[1].as_str()?.to_string()));
            }
        }
        None
    };
    let Some(opt) = options
        .as_array()
        .and_then(|arr| arr.iter().find(|o| o["id"] == "model" || o["category"] == "model"))
    else {
        return "deepseek-official".to_string();
    };
    let listed = opt["options"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|v| v["options"].as_array().cloned().unwrap_or_else(|| vec![v.clone()]));
    let mut first_route = None;
    for item in listed {
        if let Some((route, listed_model)) = parse_pair(&item["value"]) {
            if listed_model == model {
                return route;
            }
            if first_route.is_none() {
                first_route = Some(route);
            }
        }
    }
    if let Some((route, _)) = parse_pair(&opt["currentValue"]) {
        return route;
    }
    first_route.unwrap_or_else(|| "deepseek-official".to_string())
}

fn rpc(id: u64, method: &str, params: Value) -> String {
    format!("{}\n", json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params}))
}

/// The `initialize` request that opens an ACP conversation; also what a handshake sends to
/// learn that the agent still speaks the protocol, without starting a session or a prompt.
pub fn initialize_request() -> String {
    rpc(
        1,
        "initialize",
        json!({"protocolVersion":1, "clientCapabilities":{"elicitation":{"form":{},"url":{}}},
        "clientInfo":{"name":"kael", "version":env!("CARGO_PKG_VERSION")}}),
    )
}

impl Acp {
    pub fn for_agent(agent: Agent) -> Self {
        Self { agent, ..Self::default() }
    }

    /// Go on in a copy of the session the next turn names; kept across [`Acp::start`].
    pub fn copy_session(&mut self, started_in: Option<&std::path::Path>) {
        self.copies = true;
        self.started_in = started_in.map(Into::into);
    }

    /// The effort later turns ask for; kept across [`Acp::start`] like the agent.
    pub fn set_effort(&mut self, effort: crate::Effort) {
        self.effort = Some(effort);
    }

    /// The config option and value this session's effort is set with after its mode, if any.
    fn effort_config(&self) -> Option<(String, String)> {
        match self.agent {
            Agent::Grok => self.effort.map(|e| ("reasoning_effort".to_string(), e.name().to_string())),
            Agent::Antigravity => self.effort_option.clone(),
            Agent::DeepSeek => None,
        }
    }

    /// Mount one MCP server for the session; kept across [`Acp::start`] like the agent. The
    /// standard ACP stdio shape (`name`, absolute `command`, `args`, `env`), which every ACP
    /// agent must take (https://agentclientprotocol.com/protocol/v1/session-setup).
    pub fn attach_mcp(&mut self, mcp: &McpAttachment) {
        self.quiet_tools.extend(mcp.quiet_tool().map(|tool| (mcp.name.clone(), tool)));
        self.mcp_servers.push(json!({
            "name": mcp.name,
            "command": mcp.command,
            "args": mcp.args,
            "env": [],
        }));
    }

    /// Whether the delegate tool is mounted: a server that is neither the `ask_user` tool's nor
    /// a quiet one.
    fn delegates(&self) -> bool {
        self.mcp_servers.iter().any(|m| m["name"] != crate::infrastructure::ask_mcp::SERVER && !self.quiet_tools.iter().any(|(server, _)| m["name"] == server.as_str()))
    }

    /// Every server mounted is a quiet one.
    fn only_quiet(&self) -> bool {
        self.mcp_servers.len() == self.quiet_tools.len()
    }

    pub fn start(&mut self, req: &TurnRequest) -> String {
        *self = Self {
            agent: self.agent,
            effort: self.effort,
            copies: self.copies,
            started_in: self.started_in.take(),
            mcp_servers: self.mcp_servers.clone(),
            quiet_tools: self.quiet_tools.clone(),
            request: Some(req.clone()),
            usage: Usage { measurement: Measurement::Unavailable, ..Usage::default() },
            ..Self::default()
        };
        initialize_request()
    }

    /// The params every session lifecycle request starts from: the folder, the MCP servers
    /// and, when the agent takes them, the turn's extra folders.
    fn session_params(&self, req: &TurnRequest) -> Value {
        let servers = if self.mcp_refused.is_some() { Vec::new() } else { self.mcp_servers.clone() };
        let mut params = json!({"cwd": req.dir, "mcpServers": servers});
        if self.takes_dirs() && !req.extra_dirs.is_empty() {
            params["additionalDirectories"] = json!(req.extra_dirs);
        }
        params
    }

    /// Reads what the agent takes from its `initialize` answer: extra folders and images. A
    /// turn that has extra folders fails on an agent that doesn't take them, so it fails over
    /// to one that can reach them instead of working without them. Antigravity receives them via
    /// `--add-dir` on the CLI, so its extra folders are already satisfied.
    fn read_capabilities(&mut self, req: &TurnRequest, initialized: &Value) -> Option<Vec<Event>> {
        self.negotiated = Some(capabilities::Negotiated::read(self.agent, initialized));
        let dirs_ok = self.agent == Agent::Antigravity || self.takes_dirs();
        (!dirs_ok && !req.extra_dirs.is_empty()).then(|| vec![Event::Failed { message: format!("{} can't reach the session's other folders", self.agent.label()) }])
    }

    pub fn set_unattended(&mut self, unattended: Option<bool>) {
        self.unattended = unattended;
    }

    /// Whether nobody is there to answer.
    fn nobody_there(&self) -> bool {
        self.unattended.unwrap_or_else(|| self.request.as_ref().is_some_and(|req| req.mode == Mode::Auto))
    }

    /// What the prompts that ended consumed, when the agent said it.
    pub fn consumed(&self) -> Option<Usage> {
        self.consumed.filter(|usage| usage.measurement != Measurement::Unavailable)
    }

    pub fn drain(&mut self) -> Vec<String> {
        std::mem::take(&mut self.outbound)
    }

    /// One line the agent wrote: its events, none for a line that is not JSON.
    pub fn parse_line(&mut self, line: &str) -> Vec<Event> {
        if let Some(events) = self.answer_chunk_line(line) {
            return events;
        }
        serde_json::from_str(line).map(|ev| self.parse(&ev)).unwrap_or_default()
    }

    pub fn parse(&mut self, ev: &Value) -> Vec<Event> {
        if let Some(method) = ev["method"].as_str() {
            return match method {
                "session/update" => self.update(&ev["params"]),
                "session/request_permission" => self.permission(ev),
                "elicitation/create" if ev.get("id").is_some() => self.elicit(ev),
                "_x.ai/exit_plan_mode" | "_x.ai/ask_user_question" if ev.get("id").is_some() && self.asks_grok_in_auto() => self.groks_own_question(method, ev),
                "$/cancel_request" => self.cancel_elicitation(&ev["params"]["requestId"]),
                _ if ev.get("id").is_some() => {
                    self.outbound.push(format!(
                        "{}\n",
                        json!({"jsonrpc":"2.0", "id":ev["id"],
                        "error":{"code":-32601,"message":"client method not supported"}})
                    ));
                    vec![]
                }
                _ => vec![],
            };
        }
        let Some(id) = ev["id"].as_u64() else { return vec![] };
        let label = self.agent.label();
        if let Some(error) = ev.get("error") {
            if id == 2 && self.resuming && self.agent == Agent::DeepSeek {
                self.resuming = false;
                self.session = None;
                if let Some(req) = self.request.clone() {
                    self.outbound.push(rpc(2, "session/new", self.session_params(&req)));
                    return vec![];
                }
            }
            if id == GROK_FORK && error["code"] == METHOD_NOT_FOUND {
                return vec![Event::Failed { message: crate::CANT_COPY.into() }];
            }
            let message = error["message"].as_str().unwrap_or("request failed");
            if matches!(id, 2 | GROK_FORK) && self.request.as_ref().is_some_and(|req| req.session_id.is_some()) && is_lost(error) {
                return vec![Event::Failed { message: crate::LOST_THREAD.into() }];
            }
            let detail = error["data"].as_str().filter(|d| !d.trim().is_empty()).map(|d| format!(": {d}")).unwrap_or_default();
            if id == 2 && matches!(self.agent, Agent::Antigravity | Agent::Grok) && !self.mcp_servers.is_empty() && self.mcp_refused.is_none() {
                if let Some(req) = self.request.clone() {
                    self.mcp_refused = Some(format!("{message}{detail}"));
                    self.open_session(&req);
                    if self.only_quiet() {
                        return vec![];
                    }
                    let hint = if self.delegates() {
                        format!("[orchestrate] {label} refused the delegate tool ({message}{detail}); this turn runs without workers")
                    } else {
                        format!("{label} refused the question tool ({message}{detail}); it cannot ask you questions this turn")
                    };
                    return vec![Event::Hint(hint)];
                }
            }
            return vec![Event::Failed { message: format!("{label}: {message}{detail}") }];
        }
        let Some(req) = self.request.clone() else { return vec![] };
        let result = &ev["result"];
        if self.agent == Agent::DeepSeek {
            return self.parse_deepseek(&req, id, result);
        }
        match id {
            _ if id == self.prompt_id => return self.finish_prompt(result),
            1 => {
                if result["protocolVersion"] != 1 {
                    return vec![Event::Failed { message: format!("{label} does not support protocol version 1") }];
                }
                if let Some(refused) = self.read_capabilities(&req, result) {
                    return refused;
                }
                if let Some(session) = req.session_id.as_ref().filter(|_| self.copies) {
                    return self.fork(&req, session);
                }
                self.open_session(&req);
            }
            GROK_FORK => {
                let Some(copy) = self.copy_in(&req, &result["newSessionId"]) else {
                    return vec![Event::Failed { message: crate::CANT_COPY.into() }];
                };
                self.load(&req, &copy);
                return vec![Event::Copied(copy)];
            }
            2 if self.forking => {
                self.forking = false;
                let Some(copy) = self.copy_in(&req, &result["sessionId"]) else {
                    return vec![Event::Failed { message: crate::CANT_COPY.into() }];
                };
                self.session = Some(copy.clone());
                let mut events = vec![Event::Copied(copy.clone())];
                if result["modes"].is_null() {
                    self.load(&req, &copy);
                } else {
                    events.extend(self.parse(ev));
                }
                return events;
            }
            2 => {
                if let Some(id) = result["sessionId"].as_str() {
                    self.session = Some(id.into());
                }
                if self.session.is_none() {
                    return vec![Event::Failed { message: format!("{label} returned no session ID") }];
                }
                if self.agent == Agent::Grok {
                    self.mode = if req.mode == Mode::Plan { "plan" } else { "default" }.to_string();
                    self.outbound.push(rpc(3, "session/set_model", json!({"sessionId":self.session,"modelId":req.model})));
                    return vec![];
                }
                let aliases: &[&str] = match req.mode {
                    Mode::Ask => &["default", "ask"],
                    Mode::Edit => ACCEPTS_EDITS,
                    Mode::Auto => ASKS_ABOUT_ALL,
                    Mode::Plan => &["plan"],
                };
                let modes = result["modes"]["availableModes"].as_array();
                let selected =
                    aliases.iter().find(|alias| modes.is_some_and(|ms| ms.iter().any(|m| m["id"] == **alias)));
                let Some(mode) = selected else {
                    return vec![Event::Failed { message: format!("{label} does not advertise a compatible {} mode", req.mode) }];
                };
                self.mode = mode.to_string();
                self.effort_option = self.effort.and_then(|effort| advertised_effort(&result["configOptions"], effort));
                self.outbound.push(rpc(3, "session/set_model", json!({"sessionId":self.session,"modelId":req.model})));
            }
            3 => self.outbound.push(rpc(4, "session/set_mode", json!({"sessionId":self.session,"modeId":self.mode}))),
            4 => match self.effort_config() {
                Some((config, value)) => self.outbound.push(rpc(
                    6,
                    "session/set_config_option",
                    json!({"sessionId":self.session, "configId":config, "value":value}),
                )),
                None => self.send_prompt(&req, 5),
            },
            6 => self.send_prompt(&req, 5),
            _ => {}
        }
        vec![]
    }

    /// Ask for the session: `session/load` when resuming, else `session/new`. A copy that was made
    /// is loaded, never the session it was made of.
    fn open_session(&mut self, req: &TurnRequest) {
        match self.session.clone().or_else(|| req.session_id.clone()) {
            Some(session) if !self.copies || self.session.is_some() => self.load(req, &session),
            Some(session) => self.ask_for_fork(req, &session),
            None => self.outbound.push(rpc(2, "session/new", self.session_params(req))),
        }
    }

    /// The id of the copy that an answer names; `None` when it is that of the original, which must
    /// not be gone on with.
    fn copy_in(&self, req: &TurnRequest, id: &Value) -> Option<String> {
        id.as_str().filter(|id| !id.is_empty() && req.session_id.as_deref() != Some(id)).map(String::from)
    }

    fn load(&mut self, req: &TurnRequest, session: &str) {
        let mut params = self.session_params(req);
        params["sessionId"] = json!(session);
        self.session = Some(session.to_string());
        self.outbound.push(rpc(2, "session/load", params));
    }

    /// Have the agent copy `session` and go on in the copy. Antigravity takes ACP's
    /// `session/fork`, whose answer is that of `session/new`
    /// (https://agentclientprotocol.com/rfds/session-fork; in `agy acp` since 1.5.23, by its
    /// changelog). Grok has a request of its own (VERIFIED against grok 1.0.116, 2026-12-26: the
    /// files of the original stay the same byte for byte). An agent that can do neither must not
    /// be given the original, so the turn fails and the chat goes to it as text.
    fn fork(&mut self, req: &TurnRequest, session: &str) -> Vec<Event> {
        match self.agent {
            Agent::Grok => {
                let folder = crate::infrastructure::mcp_project_servers::real_dir(&req.dir);
                self.outbound.push(rpc(GROK_FORK, "_x.ai/session/fork", json!({"sourceSessionId": session, "sourceCwd": self.started_in.as_ref().unwrap_or(&folder), "newCwd": folder})));
            }
            Agent::Antigravity if self.forks() => self.ask_for_fork(req, session),
            _ => return vec![Event::Failed { message: crate::CANT_COPY.into() }],
        }
        vec![]
    }

    fn ask_for_fork(&mut self, req: &TurnRequest, session: &str) {
        let mut params = self.session_params(req);
        params["sessionId"] = json!(session);
        self.forking = true;
        self.outbound.push(rpc(2, "session/fork", params));
    }

    /// The DeepSeek Harness flow: after `session/new` (or `session/resume`) the model and the
    /// reasoning effort are `session/set_config_option` requests, and only then the prompt.
    fn parse_deepseek(&mut self, req: &TurnRequest, id: u64, result: &Value) -> Vec<Event> {
        match id {
            _ if id == self.prompt_id => return self.finish_prompt(result),
            1 => {
                if result["protocolVersion"] != 1 {
                    return vec![Event::Failed { message: "dsh ACP does not support protocol version 1".into() }];
                }
                if let Some(refused) = self.read_capabilities(req, result) {
                    return refused;
                }
                let mut params = self.session_params(req);
                let method = match &req.session_id {
                    Some(session) => {
                        self.session = Some(session.clone());
                        self.resuming = true;
                        params["sessionId"] = json!(session);
                        "session/resume"
                    }
                    None => "session/new",
                };
                self.outbound.push(rpc(2, method, params));
            }
            2 => {
                self.resuming = false;
                if let Some(id) = result["sessionId"].as_str() {
                    self.session = Some(id.into());
                }
                if self.session.is_none() {
                    return vec![Event::Failed { message: "dsh ACP returned no session ID".into() }];
                }
                let route = deepseek_route_prefix(&result["configOptions"], &req.model);
                let value = json!([route, req.model]).to_string();
                self.outbound.push(rpc(3, "session/set_config_option", json!({"sessionId": self.session, "configId": "model", "value": value})));
            }
            3 => match self.effort {
                Some(effort) => self.outbound.push(rpc(
                    4,
                    "session/set_config_option",
                    json!({"sessionId": self.session, "configId": "reasoning_effort", "value": effort_value(Agent::DeepSeek, effort)}),
                )),
                None => self.send_prompt(req, 5),
            },
            4 => self.send_prompt(req, 5),
            _ => {}
        }
        vec![]
    }

    /// Open the turn: reset the answer so far and ask for the prompt. `id` is the request id of
    /// the `session/prompt` call, which differs between agents (Antigravity/Grok use 5 after a
    /// `session/set_mode`; DeepSeek uses 5 or 4 after its config options).
    fn send_prompt(&mut self, req: &TurnRequest, id: u64) {
        let prompt = self.prompt_blocks(req);
        self.active = true;
        self.prompt_id = id;
        self.text.clear();
        self.piece_start = 0;
        self.calls.clear();
        self.announced.clear();
        self.awaiting.clear();
        self.running_sub_agents.clear();
        self.thought.clear();
        self.outbound.push(rpc(id, "session/prompt", json!({"sessionId":self.session, "prompt":prompt})));
    }

    /// The prompt's ACP content blocks: the attached images as image blocks when the agent
    /// takes them (else their paths in the text), then the text, with a note when the
    /// delegate tool could not be attached and, for Antigravity, [`absolute_paths_note`].
    fn prompt_blocks(&self, req: &TurnRequest) -> Vec<Value> {
        let (images, mut text) = if self.takes_images() && !req.images.is_empty() {
            inline_images(req)
        } else {
            (Vec::new(), crate::prompt_with_images(req))
        };
        if self.mcp_refused.is_some() && (self.delegates() || !self.quiet_tools.is_empty()) {
            let note = if self.delegates() { MCP_REFUSED_NOTE } else { QUIET_REFUSED_NOTE };
            text.push_str(&format!("\n\n(kael: {note})"));
        }
        if self.agent == Agent::Antigravity {
            text.push_str(&format!("\n\n(kael: {})", absolute_paths_note(&req.dir)));
        }
        let mut blocks: Vec<Value> = images.into_iter().map(|i| json!({"type":"image","mimeType":i.media_type.mime(),"data":i.data})).collect();
        blocks.push(json!({"type":"text","text":text}));
        blocks
    }

    /// The finished prompt. One that ended at something auto mode left out is followed by another
    /// (see [`go_on`]), and the turn goes on. What the agent said last may have been its whole
    /// answer, so that piece stays open: when nothing was left to do, the next prompt only adds to it. Else a non-`end_turn` stop is a failure, unless a
    /// skip is what stopped an agent that had something to say; otherwise report the running calls,
    /// the consumption, and the answer.
    fn finish_prompt(&mut self, result: &Value) -> Vec<Event> {
        self.active = false;
        self.elicitations.clear();
        let stop = result["stopReason"].as_str().unwrap_or("unknown reason");
        let at_a_skip = self.stopped_at_a_skip(stop);
        let failed_event = Event::Failed { message: format!("{} stopped: {stop}", self.agent.label()) };
        if stop != "end_turn" && !at_a_skip {
            let mut out = self.drain_sub_agents(true);
            out.push(failed_event);
            return out;
        }
        let nothing_known = Usage { measurement: Measurement::Unavailable, context_tokens: self.usage.context_tokens, window_tokens: self.usage.window_tokens, ..Usage::default() };
        let prompt = prompt_usage::of_the_prompt(result, self.usage.context_tokens, self.usage.window_tokens).unwrap_or(nothing_known);
        let consumed = self.consumed.map_or(prompt, |before| add(before, prompt));
        self.consumed = Some(consumed);
        if self.agent == Agent::Antigravity {
            if let Some(notice) = inline_quota_notice(&self.text).map(str::to_string) {
                let mut out = self.drain_sub_agents(true);
                out.push(Event::Failed { message: notice });
                return out;
            }
        }
        let mut out: Vec<Event> = self.thought_so_far().into_iter().collect();
        out.extend(self.close_refused());
        let (piece, had_an_answer) = (self.piece_start, stop == "end_turn" && self.spoke_after_the_skip());
        let said = self.piece_so_far();
        if at_a_skip {
            if let Some(went_on) = self.go_on(stop) {
                if had_an_answer {
                    self.piece_start = piece;
                    self.skips.unsaid = Some(went_on);
                    out.push(Event::TextDelta("\n\n".into()));
                } else {
                    out.extend(said);
                    out.push(went_on);
                }
                return out;
            }
            if !matches!(stop, "end_turn" | "cancelled" | "refusal") {
                out.extend(self.drain_sub_agents(true));
                out.push(failed_event);
                return out;
            }
        }
        if stop != "end_turn" {
            out.extend(self.drain_sub_agents(true));
        }
        out.extend(self.results_in_order(true));
        out.extend(said);
        let running = self.calls.iter().filter(|(id, call)| self.still_runs(id, call)).count();
        out.extend(kael_shared::domain::background::notice(running, false).filter(|_| running > 0).map(Event::Hint));
        self.usage = consumed;
        out.push(finish_or_empty(&self.text, self.session.clone(), self.usage, ""));
        out
    }

}
