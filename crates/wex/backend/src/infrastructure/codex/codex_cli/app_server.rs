//! Codex's app-server protocol (`codex app-server`): JSON-RPC over stdio, one message a line,
//! without the `jsonrpc` field. `codex exec` rejects every approval it receives and cancels an
//! MCP tool approval; the app server instead asks its client and waits, so jev passes each
//! question to its approver and writes the answer back (see `approvals`).
//!
//! One turn: `initialize`, the `initialized` notification, `config/read` when `/thinking` has a
//! say (see [`summary_for`]), `thread/start` (or `thread/resume`
//! with the saved thread id, `thread/fork` to go on in a copy of it), then `turn/start`. The server streams `item/*` notifications and
//! sends its questions as requests until `turn/completed`; stdin then closes and it exits.
//! Protocol: `codex app-server generate-json-schema` (checked against codex 0.177.1: its
//! changes since 0.175.0 only add optional fields, so every message jev reads or sends is the same).

use kael_approval::domain::auto_skip;
use kael_approval::domain::question::{left_to_the_model, Question, QuestionRequest};
use kael_approval::infrastructure::claude_settings_file::before_codex_writes;
use std::sync::atomic::Ordering;
use std::sync::PoisonError;

use kael_shared::infrastructure::system_host::SystemHost;
use serde_json::{json, Value};

use super::command::approval_policy;
use super::stream_events::{started_events, usage_of};
use super::CodexBackend;
use crate::domain::event::of_call;
use crate::infrastructure::codex::leaves_out;
use crate::{Event, Finish, TurnRequest, Usage};

pub(super) mod approvals;
mod items;
mod user_input;

/// The ids of jev's own requests, one of each per turn.
const INITIALIZE: u64 = 1;
const THREAD: u64 = 2;
const TURN: u64 = 3;
const CONFIG: u64 = 4;
/// The first id a `turn/steer` (a message typed during the turn) may use; each one takes the
/// next id, below [`FIRST_LOOKUP_ID`].
pub(super) const FIRST_STEER_ID: u64 = 500;
/// The first id a `thread/read` nickname lookup may use (see [`CodexBackend::lookup_nickname`]);
/// every fixed id above is free for jev's own per-turn requests, which never repeat.
pub(super) const FIRST_LOOKUP_ID: u64 = 1000;

/// How the server says that a saved thread is gone, or the one it is a copy of (VERIFIED against
/// codex 0.180.0, 2026-12-26: a copy points at the rollout of its original).
const LOST: [&str; 2] = ["no rollout found for thread", "missing source rollout"];

/// One framed message for the server's stdin.
fn line(message: Value) -> String {
    format!("{message}\n")
}

fn request(id: u64, method: &str, params: Value) -> String {
    line(json!({"id": id, "method": method, "params": params}))
}

/// The `initialize` request that opens the conversation; also what a handshake can send to
/// learn that the CLI still speaks the protocol, without starting a thread.
pub fn initialize_request() -> String {
    let version = env!("CARGO_PKG_VERSION");
    request(INITIALIZE, "initialize", json!({"clientInfo": {"name": "kael", "title": "Kael", "version": version}}))
}

/// The `summary` of `turn/start`, and whether it is Kael's own: the person's
/// `model_reasoning_summary` when they set one, else a summary only when `/thinking` shows it. Off
/// says so too, since a thread keeps the summary it was once asked for. `None`, so Codex decides,
/// when it could not say what the person set. VERIFIED against codex 0.180.0 (2026-12-25, a local
/// stand-in for the API): the models it lists default to `none` (one it does not know, to `auto`),
/// `auto` returns text, and a resumed thread goes on with `auto`. `config/read` leaves out a
/// project's config that is trusted for this thread only.
fn summary_for(show: bool, config_read: &Value) -> Option<(String, bool)> {
    let config = config_read["result"]["config"].as_object()?;
    let own = config.get("model_reasoning_summary").and_then(Value::as_str);
    Some((own.unwrap_or(if show { "auto" } else { "none" }).to_string(), own.is_none()))
}

/// What the person is told when the account may not have reasoning summaries.
const SUMMARY_REFUSED: &str = "This OpenAI account gets no reasoning summaries. /thinking off stops asking.";

/// What the person is told where Codex goes without all plugins, because it can't go without only those `held`.
/// A screen cuts the end off, so what to do comes first and the names last.
fn without_plugins(version: &str, held: &[String]) -> String {
    let which = if version.is_empty() { "this one" } else { version };
    let are = if held.len() == 1 { "is" } else { "are" };
    format!("Update Codex: {which} runs no plugins, see /plugins ({} {are} off)", leaves_out::in_a_few_words(held))
}

impl CodexBackend {
    /// Forget the previous turn and open this one.
    pub(super) fn start(&self, req: &TurnRequest) -> String {
        *self.state() = super::TurnState { request: Some(req.clone()), ..super::TurnState::default() };
        initialize_request()
    }

    /// What one message from the server means: a question for the person, news of the turn,
    /// or the answer to one of jev's requests.
    pub(super) fn on_message(&self, message: &Value) -> Vec<Event> {
        let params = &message["params"];
        match (message["method"].as_str(), message.get("id")) {
            (Some(method), Some(id)) => self.server_request(method, id, params),
            (Some(method), None) => self.notification(method, params),
            (None, Some(id)) => self.response(id, message),
            (None, None) => vec![],
        }
    }

    fn response(&self, id: &Value, message: &Value) -> Vec<Event> {
        let Some(id) = id.as_u64() else { return vec![] };
        if id >= FIRST_LOOKUP_ID {
            return self.lookup_response(id, message);
        }
        if id >= FIRST_STEER_ID {
            return self.steer_response(id, message);
        }
        if !(INITIALIZE..=CONFIG).contains(&id) {
            return vec![];
        }
        if id == CONFIG {
            return self.config_read(message);
        }
        if let Some(error) = message.get("error") {
            let text = error["message"].as_str().filter(|m| !m.trim().is_empty()).unwrap_or("request failed");
            let resumes = self.state().request.as_ref().is_some_and(|req| req.session_id.is_some());
            if id == THREAD && resumes && LOST.iter().any(|lost| text.contains(lost)) {
                return vec![Event::Failed { message: crate::LOST_THREAD.into() }];
            }
            return vec![Event::Failed { message: format!("codex app-server: {text}") }];
        }
        let result = &message["result"];
        let mut state = self.state();
        let Some(req) = state.request.clone() else { return vec![] };
        match id {
            INITIALIZE => {
                state.version = leaves_out::version_of(result["userAgent"].as_str().unwrap_or_default()).to_string();
                leaves_out::note(&self.bin, &state.version);
                self.leaves_out_one.store(leaves_out::one(&state.version), Ordering::Relaxed);
                state.outbound.push(line(json!({"method": "initialized"})));
                state.outbound.push(if self.show_thinking.is_some() {
                    let cwd = crate::infrastructure::mcp_project_servers::real_dir(&req.dir);
                    request(CONFIG, "config/read", json!({"cwd": cwd}))
                } else {
                    self.open_thread(&req)
                });
            }
            THREAD => {
                let Some(thread) = result["thread"]["id"].as_str() else {
                    return vec![Event::Failed { message: "codex app-server returned no thread id".into() }];
                };
                if self.copies && req.session_id.as_deref() == Some(thread) {
                    return vec![Event::Failed { message: crate::CANT_COPY.into() }];
                }
                let mut events: Vec<Event> = (self.copies && req.session_id.is_some()).then(|| Event::Copied(thread.to_string())).into_iter().collect();
                if req.session_id.is_some() && self.has_held_back_roots(&req, &result["sandbox"]) {
                    events.push(Event::Failed { message: crate::KEEPS_OLD_FOLDERS.into() });
                    return events;
                }
                if self.watch_settings {
                    before_codex_writes(&SystemHost, &self.writable_folders(&req, &result["sandbox"]));
                }
                state.thread_id = Some(thread.to_string());
                let turn = turn_request(thread, &turn_input(&req), state.summary.as_deref());
                state.outbound.push(turn);
                let held = self.misses_plugins.lock().unwrap_or_else(PoisonError::into_inner);
                let line = (!held.is_empty()).then(|| without_plugins(&state.version, &held));
                events.extend(leaves_out::news(thread, line).map(Event::Hint));
                return events;
            }
            _ => state.turn_id = result["turn"]["id"].as_str().map(String::from),
        }
        vec![]
    }

    /// The answer to `config/read`, also a refusal: the thread opens either way.
    fn config_read(&self, message: &Value) -> Vec<Event> {
        let mut state = self.state();
        let Some(req) = state.request.clone() else { return vec![] };
        if let Some((summary, kaels)) = self.show_thinking.and_then(|show| summary_for(show, message)) {
            (state.summary, state.summary_is_kaels) = (Some(summary), kaels);
        }
        state.outbound.push(self.open_thread(&req));
        vec![]
    }

    fn open_thread(&self, req: &TurnRequest) -> String {
        let (method, params) = self.thread_request(req);
        request(THREAD, method, params)
    }

    /// A spawned agent's name, once seen as a `collabAgentToolCall`'s `receiverThreadIds`, is
    /// not on that item: only on the agent's own thread. Ask for it once per agent id with
    /// `thread/read` (metadata only: `includeTurns` stays unset, so this never hydrates or pages
    /// the agent's own history). A failed or malformed response leaves the id unresolved
    /// (`agent_nicknames` keeps no entry for it), so the row falls back to its short agent id
    /// rather than wait forever or show a wrong name.
    pub(super) fn lookup_nickname(&self, agent_id: &str) {
        let mut state = self.state();
        if state.agent_nicknames.contains_key(agent_id) || state.agent_lookups.values().any(|a| a == agent_id) {
            return;
        }
        let id = FIRST_LOOKUP_ID + state.next_lookup_id;
        state.next_lookup_id += 1;
        state.agent_lookups.insert(id, agent_id.to_string());
        state.outbound.push(request(id, "thread/read", json!({"threadId": agent_id})));
    }

    /// A message the person typed during the turn, as `turn/steer`: the server adds it to the
    /// turn that is running, which the model reads at its next step. `None` until the turn
    /// has an id (`turn/start` has not answered yet) or once it ended: the message then waits
    /// in the person's queue and runs as the next turn.
    pub(super) fn steer_request(&self, text: &str) -> Option<String> {
        let (id, line) = self.steer(text, &Value::Null)?;
        self.state().steers.insert(id, text.to_string());
        Some(line)
    }

    /// A message of Kael's own into the turn that `about` names (a sub-agent has its own), else the
    /// person's, who is told nothing of it.
    fn steer_quietly(&self, text: &str, about: &Value) -> Option<String> {
        self.steer(text, about).map(|(_, line)| line)
    }

    fn steer(&self, text: &str, about: &Value) -> Option<(u64, String)> {
        let mut state = self.state();
        let named = about["threadId"].as_str().zip(about["turnId"].as_str()).map(|(thread, turn)| (thread.to_string(), turn.to_string()));
        let (thread, turn) = named.or_else(|| state.thread_id.clone().zip(state.turn_id.clone()))?;
        let id = FIRST_STEER_ID + state.next_steer_id;
        state.next_steer_id += 1;
        let params = json!({"threadId": thread, "input": [{"type": "text", "text": text, "text_elements": []}], "expectedTurnId": turn});
        Some((id, json!({"id": id, "method": "turn/steer", "params": params}).to_string()))
    }

    /// The server took the message into the running turn ([`Event::Steered`]), or refused it
    /// (the turn had just ended): then it stays queued for the next turn.
    fn steer_response(&self, id: u64, message: &Value) -> Vec<Event> {
        let Some(text) = self.state().steers.remove(&id) else { return vec![] };
        if message.get("error").is_some() || message["result"].is_null() {
            return vec![];
        }
        vec![Event::Steered(text)]
    }

    fn lookup_response(&self, id: u64, message: &Value) -> Vec<Event> {
        let mut state = self.state();
        let Some(agent_id) = state.agent_lookups.remove(&id) else { return vec![] };
        let nickname = message["result"]["thread"]["agentNickname"].as_str().map(String::from);
        state.agent_nicknames.insert(agent_id, nickname);
        vec![]
    }

    /// `thread/start` for a new conversation, `thread/resume` for a saved one, `thread/fork` for a
    /// copy of one. The approval
    /// policy and the turn's settings ([`CodexBackend::thread_config`]) go with both, and
    /// approvals go to the person (`user`), never to a reviewer model the person's own config
    /// may name.
    fn thread_request(&self, req: &TurnRequest) -> (&'static str, Value) {
        let mut params = json!({
            "cwd": crate::infrastructure::mcp_project_servers::real_dir(&req.dir),
            "model": req.model,
            "sandbox": self.sandbox_for(req),
            "approvalPolicy": approval_policy(req.mode),
            "approvalsReviewer": "user",
        });
        if let Some(config) = self.thread_config(req) {
            params["config"] = config;
        }
        match &req.session_id {
            Some(thread) => {
                params["threadId"] = json!(thread);
                if self.copies {
                    params["excludeTurns"] = json!(true);
                    return ("thread/fork", params);
                }
                ("thread/resume", params)
            }
            None => ("thread/start", params),
        }
    }

    fn notification(&self, method: &str, params: &Value) -> Vec<Event> {
        if matches!(method, "item/started" | "item/completed") {
            self.remember_patch(&params["item"]);
        }
        let ours = params["threadId"].as_str().is_none_or(|t| self.state().thread_id.as_deref() == Some(t));
        let asked = if method == "item/completed" { self.leave_the_pick(params) } else { None };
        if !ours {
            return asked.into_iter().collect();
        }
        match method {
            "item/started" | "item/completed" if self.quiet_server(&params["item"]).is_some() => {
                let server = self.quiet_server(&params["item"]).filter(|_| method == "item/completed");
                server.map(|server| Event::Quiet { server }).into_iter().collect()
            }
            "turn/plan/updated" => vec![Event::Todos(items::todos(&params["plan"]))],
            "item/agentMessage/delta" if self.streaming => params["delta"]
                .as_str()
                .filter(|d| !d.is_empty())
                .map(|d| Event::TextDelta(d.to_string()))
                .into_iter()
                .collect(),
            "thread/compacted" => vec![super::stream_events::compaction_hint()],
            "item/started" => {
                self.remember_item(&params["item"]);
                of_call(params["item"]["id"].as_str(), started_events(&self.exec_item(&params["item"])))
            }
            "item/completed" => {
                self.remember_item(&params["item"]);
                let item = self.exec_item(&params["item"]);
                of_call(params["item"]["id"].as_str(), self.completed_events(&item)).into_iter().chain(asked).collect()
            }
            "thread/tokenUsage/updated" => {
                let mut state = self.state();
                let resumed = state.request.as_ref().is_some_and(|req| req.session_id.is_some());
                if resumed && state.turn_id.is_none() {
                    state.used_before = params["tokenUsage"]["total"].clone();
                }
                state.token_usage = params["tokenUsage"].clone();
                vec![]
            }
            "error" if params["willRetry"] != true => {
                self.state().last_error = params["error"]["message"].as_str().map(String::from);
                vec![]
            }
            "turn/completed" => self.turn_completed(&params["turn"]),
            "serverRequest/resolved" => self.resolved(&params["requestId"]),
            _ => vec![],
        }
    }

    /// The quiet server (see [`crate::McpAttachment::quiet`]) whose tool `item` calls.
    fn quiet_server(&self, item: &Value) -> Option<String> {
        let (server, tool) = item["server"].as_str().zip(item["tool"].as_str()).filter(|_| item["type"] == "mcpToolCall")?;
        self.mcp.iter().find(|m| m.name == server && m.quiet.as_deref() == Some(tool)).map(|m| m.name.clone())
    }

    fn turn_completed(&self, turn: &Value) -> Vec<Event> {
        let (text, thread, usage, failure) = {
            let state = self.state();
            let failure = turn["error"]["message"].as_str().map(String::from).or_else(|| state.last_error.clone());
            let usage = (state.token_usage.clone(), state.used_before.clone());
            (state.answer.clone(), state.thread_id.clone(), usage, failure)
        };
        match turn["status"].as_str() {
            Some("completed") => {
                let usage = self.turn_usage(&usage.0, &usage.1, thread.as_deref());
                vec![Event::Finished(Finish { text, session_id: thread, usage })]
            }
            status => {
                let message = failure.unwrap_or_else(|| format!("codex turn {}", status.unwrap_or("ended")));
                if self.again_without_summary(&message) {
                    return vec![Event::Hint(SUMMARY_REFUSED.into())];
                }
                vec![Event::Failed { message }]
            }
        }
    }

    /// Start the turn once more with no reasoning summary, when it failed because Kael asked for
    /// one: an OpenAI API organization that is not verified may be refused them, with "Your
    /// organization must be verified to generate reasoning summaries". That is refused before the
    /// model runs, and the thread keeps the prompt, so it is not sent again (VERIFIED against codex
    /// 0.180.0). A summary the person's own settings ask for fails as it does in Codex itself.
    fn again_without_summary(&self, failure: &str) -> bool {
        let mut state = self.state();
        if !state.summary_is_kaels || state.summary.as_deref() == Some("none") || !failure.to_ascii_lowercase().contains("verified to generate reasoning summar") {
            return false;
        }
        let Some(thread) = state.thread_id.clone() else { return false };
        (state.summary, state.last_error, state.turn_id) = (Some("none".into()), None, None);
        state.outbound.push(turn_request(&thread, &json!([]), Some("none")));
        true
    }

    /// The turn's consumption from the last `thread/tokenUsage/updated`, as `codex exec`
    /// reported it: the `total`, without what a resumed thread brought along. FOUND with codex
    /// 0.180.0 (2026-12-26): the total goes on from turn to turn, and `thread/resume` is followed by
    /// one that has it as it was, before the turn has an id. The context size is the last request alone (`last`), and the
    /// window the one the server names; the thread's rollout stands in for either when missing.
    fn turn_usage(&self, token_usage: &Value, before: &Value, thread: Option<&str>) -> Usage {
        let total = &token_usage["total"];
        let since = |key: &str| total[key].as_u64().map(|now| now.saturating_sub(before[key].as_u64().unwrap_or(0)));
        let usage = json!({
            "input_tokens": since("inputTokens"),
            "cached_input_tokens": since("cachedInputTokens"),
            "output_tokens": since("outputTokens"),
        });
        let (reported, reported_window) = (token_usage["last"]["inputTokens"].as_u64(), Usage::narrow(token_usage["modelContextWindow"].as_u64()));
        let facts = if reported.is_none() || reported_window.is_none() { self.last_request(thread) } else { None };
        let last_request = reported.or_else(|| facts.map(|f| f.input_tokens));
        let window = reported_window.or_else(|| Usage::narrow(facts.and_then(|f| f.window_tokens)));
        usage_of(&usage, last_request, window)
    }

    /// What a patch changes, for its approval question, which names none of it: of a sub-agent's too,
    /// whose own steps are not shown.
    fn remember_patch(&self, item: &Value) {
        let Some(id) = item["id"].as_str().filter(|_| item["type"] == "fileChange") else { return };
        let changes = item["changes"].as_array().into_iter().flatten().filter(|c| c["path"].is_string()).map(approvals::file_change).collect();
        self.state().file_changes.insert(id.to_string(), changes);
    }

    /// A question the model asks without waiting for the answer (its `request_user_input_async`,
    /// which arrives as a message): with nobody there it is told to pick for itself, or it might wait
    /// for hours. FOUND with codex 0.180.0 (2026-12-26).
    fn leave_the_pick(&self, params: &Value) -> Option<Event> {
        let questions = params["item"]["questions"].as_array().filter(|all| !all.is_empty() && params["item"]["type"] == "agentMessage" && self.nobody_there())?;
        let told = self.steer_quietly(auto_skip::PICK_YOURSELF, params)?;
        self.state().outbound.push(format!("{told}\n"));
        let text = |question: &Value| ["question", "title"].iter().find_map(|field| question[*field].as_str()).unwrap_or("its question").to_string();
        let questions = questions.iter().map(|q| Question { id: String::new(), header: String::new(), text: text(q), options: Vec::new(), multi_select: false, allow_other: true }).collect();
        Some(Event::Hint(left_to_the_model(&QuestionRequest { id: String::new(), questions, input: Default::default() })))
    }

    /// Keep what a later question or row needs and this item alone does not carry: a lookup sent
    /// for a sub-agent's nickname
    /// the first time its id is seen (started or completed: `spawnAgent`'s own id appears only
    /// once it completes, while `wait`/`closeAgent` already carry it when they start).
    fn remember_item(&self, item: &Value) {
        if item["type"] == "collabAgentToolCall" {
            for agent_id in item["receiverThreadIds"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                self.lookup_nickname(agent_id);
            }
        }
    }

    /// [`items::exec_item`], with a sub-agent's `nickname` filled in from the cache
    /// [`CodexBackend::lookup_nickname`] fills ([`items::collab_agent_item`] alone has no
    /// access to it: the nickname lives on the agent's own thread, read separately).
    fn exec_item(&self, item: &Value) -> Value {
        let mut exec = items::exec_item(item);
        if exec["type"] == "collab_agent_tool_call" {
            let nicknames = &self.state().agent_nicknames;
            if let Some(agents) = exec["agents"].as_array_mut() {
                for agent in agents {
                    if let Some(nickname) = agent["agent_id"].as_str().and_then(|id| nicknames.get(id)).cloned().flatten() {
                        agent["nickname"] = json!(nickname);
                    }
                }
            }
        }
        exec
    }
}

fn turn_request(thread: &str, input: &Value, summary: Option<&str>) -> String {
    let mut params = json!({"threadId": thread, "input": input});
    if let Some(summary) = summary {
        params["summary"] = json!(summary);
    }
    request(TURN, "turn/start", params)
}

/// The prompt, with every image attached by path: the protocol takes a path as JSON, so even
/// one with a comma (which `exec --image` split) goes as an image.
fn turn_input(req: &TurnRequest) -> Value {
    let text = std::iter::once(json!({"type": "text", "text": req.prompt, "text_elements": []}));
    let images = req.images.iter().map(|path| json!({"type": "localImage", "path": path}));
    Value::Array(text.chain(images).collect())
}
