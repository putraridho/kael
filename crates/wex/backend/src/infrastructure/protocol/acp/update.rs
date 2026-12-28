//! Streamed `session/update` messages: answer text, thinking, tool rows and usage.

use std::borrow::Cow;

use serde::Deserialize;
use serde_json::{json, Value};

use super::tool_row::{tool_row_diffs, tool_row_output, tool_row_summary};
use super::Acp;
use crate::domain::event::{of_call, SubAgentKind, SubAgentStep};
use crate::infrastructure::json_object::Object;
use crate::{Event, Todo, TodoState};

/// Background subagent started by `invoke_subagent` and still tracked as running until
/// `manage_subagents` reports it idle/killed or the turn finishes.
pub(super) struct RunningSubAgent {
    pub(super) agent_id: String,
    pub(super) conversation_id: Option<String>,
    pub(super) nickname: Option<String>,
    pub(super) model: Option<String>,
}

impl Acp {
    /// The streamed answer text, read straight off the line into borrowed fields: it is most of
    /// what an agent sends, and a full [`Value`] tree per delta cost twice as much. `None` when
    /// the line is anything else, for [`Acp::parse`] to read whole.
    pub(super) fn answer_chunk_line(&mut self, line: &str) -> Option<Vec<Event>> {
        let Object(ChunkLine { method, params: Object(params) }) = serde_json::from_str(line).ok()?;
        let Object(ChunkUpdate { kind, content: Object(content) }) = params.update;
        if method != "session/update" || kind != "agent_message_chunk" || content.kind != "text" {
            return None;
        }
        Some(if self.in_session(Some(params.session_id)) { self.answer_chunk(&content.text) } else { vec![] })
    }

    /// The thinking gathered since the last other event, as one [`Event::Thinking`]: an agent
    /// streams it in small pieces, and the screen shows each event as its own block.
    pub(super) fn thought_so_far(&mut self) -> Option<Event> {
        let thought = std::mem::take(&mut self.thought);
        (!thought.trim().is_empty()).then_some(Event::Thinking(thought))
    }

    /// The answer text written since the last piece, as one [`Event::Text`]: an agent streams
    /// its text as one run across tool calls ("Let me check.It builds."), so each tool call
    /// and the end of the turn close a piece, as Claude Code reports each text block. The
    /// turn then puts the answer back together with each piece as its own paragraph.
    pub(super) fn piece_so_far(&mut self) -> Option<Event> {
        let piece = self.text.get(self.piece_start..).unwrap_or("").trim().to_string();
        self.piece_start = self.text.len();
        (!piece.is_empty()).then_some(Event::Text(piece))
    }

    fn in_session(&self, session: Option<&str>) -> bool {
        self.active && session == self.session.as_deref()
    }

    fn answer_chunk(&mut self, text: &str) -> Vec<Event> {
        self.text.push_str(text);
        if text.is_empty() {
            return vec![];
        }
        let mut events: Vec<Event> = self.thought_so_far().into_iter().collect();
        events.push(Event::TextDelta(text.to_string()));
        events
    }

    pub(super) fn update(&mut self, params: &Value) -> Vec<Event> {
        if !self.in_session(params["sessionId"].as_str()) {
            return vec![];
        }
        let update = &params["update"];
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") if update["content"]["type"] == "text" => {
                return self.answer_chunk(update["content"]["text"].as_str().unwrap_or(""));
            }
            Some("agent_thought_chunk") if update["content"]["type"] == "text" => {
                self.thought.push_str(update["content"]["text"].as_str().unwrap_or(""));
            }
            Some("tool_call" | "tool_call_update") => {
                let Some(id) = update["toolCallId"].as_str() else { return vec![] };
                if update["sessionUpdate"] == "tool_call" {
                    self.begins(id);
                }
                let call = self.calls.entry(id.into()).or_insert_with(|| json!({}));
                if let Some(fields) = update.as_object() {
                    for (k, v) in fields {
                        call[k] = v.clone();
                    }
                }
                let ended = matches!(call["status"].as_str(), Some("completed" | "failed"));
                if call["status"] == "completed" {
                    self.finished_a_call(id);
                }
                let mut events: Vec<Event> = self.piece_so_far().into_iter().collect();
                events.extend(self.skips.unsaid.take());
                events.extend(self.thought_so_far());
                if !self.announced.contains(id) {
                    let call = &self.calls[id];
                    if let Some(server) = self.quiet_server(call) {
                        let over = ended && self.quiet_done.insert(id.into());
                        events.extend(over.then_some(Event::Quiet { server }));
                        return events;
                    }
                    if let Some(step) = sub_agent_spawn(id, call) {
                        self.announced.insert(id.into());
                        self.awaiting.push_back(id.into());
                        events.push(Event::SubAgent(step));
                    } else {
                        let name = call["name"].as_str().or(call["title"].as_str()).unwrap_or("tool").to_string();
                        let Some(summary) = tool_row_summary(call).or_else(|| ended.then_some(name)) else { return events };
                        self.announced.insert(id.into());
                        self.awaiting.push_back(id.into());
                        events.extend(of_call(Some(id), vec![Event::Tool(summary)]));
                    }
                }
                if ended && self.awaiting.iter().any(|waiting| waiting == id) {
                    self.awaiting.retain(|waiting| waiting != id);
                    let call = self.calls[id].clone();
                    if let Some(step) = sub_agent_ended(id, &call) {
                        self.track_sub_agent(&step, &call);
                        events.push(Event::SubAgent(step));
                    } else {
                        events.extend(completed_call_events(id, &call));
                        events.extend(self.reconcile_sub_agents(&call));
                    }
                }
                return events;
            }
            Some("plan") => return vec![Event::Todos(todos(&update["entries"]))],
            Some("usage_update") => {
                if let Some(used) = update["used"].as_u64() {
                    self.usage.context_tokens = Some(used);
                }
                if let Some(size) = update["size"].as_u64() {
                    self.usage.window_tokens = crate::Usage::narrow(Some(size));
                }
            }
            _ => {}
        }
        vec![]
    }

    /// Close any calls still waiting when the turn ends (`turn_over`), reporting them as still
    /// running so no row is left waiting.
    pub(super) fn results_in_order(&mut self, turn_over: bool) -> Vec<Event> {
        if !turn_over {
            return Vec::new();
        }
        let mut events = Vec::new();
        while let Some(id) = self.awaiting.pop_front() {
            let call = self.calls[&id].clone();
            let status = call["status"].as_str();
            if matches!(status, Some("completed" | "failed")) {
                if let Some(step) = sub_agent_ended(&id, &call) {
                    self.track_sub_agent(&step, &call);
                    events.push(Event::SubAgent(step));
                } else {
                    events.extend(completed_call_events(&id, &call));
                    events.extend(self.reconcile_sub_agents(&call));
                }
            } else if let Some(mut step) = sub_agent_spawn(&id, &call) {
                step.prompt = None;
                step.kind = SubAgentKind::Stopped { message: None };
                events.push(Event::SubAgent(step));
            } else {
                events.extend(of_call(Some(&id), vec![Event::ToolResult { ok: true, text: STILL_RUNNING.into(), exit: None }]));
            }
        }
        events.extend(self.drain_sub_agents(false));
        events
    }

    pub(super) fn drain_sub_agents(&mut self, stopped: bool) -> Vec<Event> {
        let mut events = Vec::new();
        let mut rest = std::collections::VecDeque::new();
        while let Some(id) = self.awaiting.pop_front() {
            let call = &self.calls[&id];
            if let Some(mut step) = sub_agent_spawn(&id, call) {
                step.prompt = None;
                step.kind = SubAgentKind::Stopped { message: None };
                events.push(Event::SubAgent(step));
            } else {
                rest.push_back(id);
            }
        }
        self.awaiting = rest;
        for running in self.running_sub_agents.drain(..) {
            let kind = if stopped {
                SubAgentKind::Stopped { message: None }
            } else {
                SubAgentKind::Done { message: String::new() }
            };
            events.push(Event::SubAgent(SubAgentStep {
                agent_id: running.agent_id,
                nickname: running.nickname,
                model: running.model,
                prompt: None,
                kind,
            }));
        }
        events
    }

    fn track_sub_agent(&mut self, step: &SubAgentStep, call: &Value) {
        self.running_sub_agents.retain(|a| a.agent_id != step.agent_id);
        if matches!(step.kind, SubAgentKind::Running) {
            let (text, _) = tool_row_output(call);
            let conversation_id = extract_conversation_id(&text);
            self.running_sub_agents.push(RunningSubAgent {
                agent_id: step.agent_id.clone(),
                conversation_id,
                nickname: step.nickname.clone(),
                model: step.model.clone(),
            });
        }
    }

    fn reconcile_sub_agents(&mut self, call: &Value) -> Vec<Event> {
        if self.running_sub_agents.is_empty()
            || call["name"].as_str() != Some("manage_subagents")
            || call["status"].as_str() != Some("completed")
        {
            return Vec::new();
        }
        let action = call["rawInput"]["Action"]
            .as_str()
            .or(call["rawInput"]["action"].as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut events = Vec::new();
        match action.as_str() {
            "kill_all" => {
                for a in self.running_sub_agents.drain(..) {
                    events.push(Event::SubAgent(SubAgentStep {
                        agent_id: a.agent_id,
                        nickname: a.nickname,
                        model: a.model,
                        prompt: None,
                        kind: SubAgentKind::Stopped { message: None },
                    }));
                }
            }
            "kill" => {
                let ids: Vec<String> = call["rawInput"]
                    .get("ConversationIds")
                    .or_else(|| call["rawInput"].get("conversationIds"))
                    .or_else(|| call["rawInput"].get("conversation_ids"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect();
                let mut i = 0;
                while i < self.running_sub_agents.len() {
                    if self.running_sub_agents[i].conversation_id.as_ref().is_some_and(|cid| ids.contains(cid)) {
                        let a = self.running_sub_agents.remove(i);
                        events.push(Event::SubAgent(SubAgentStep {
                            agent_id: a.agent_id,
                            nickname: a.nickname,
                            model: a.model,
                            prompt: None,
                            kind: SubAgentKind::Stopped { message: None },
                        }));
                    } else {
                        i += 1;
                    }
                }
            }
            "list" => {
                let (text, _) = tool_row_output(call);
                let finished = finished_conversation_states(&text);
                let mut i = 0;
                while i < self.running_sub_agents.len() {
                    let matched = self.running_sub_agents[i]
                        .conversation_id
                        .as_deref()
                        .and_then(|cid| finished.iter().find(|(id, _)| id == cid).map(|&(_, stopped)| stopped));
                    if let Some(stopped) = matched {
                        let a = self.running_sub_agents.remove(i);
                        let kind = if stopped {
                            SubAgentKind::Stopped { message: None }
                        } else {
                            SubAgentKind::Done { message: String::new() }
                        };
                        events.push(Event::SubAgent(SubAgentStep {
                            agent_id: a.agent_id,
                            nickname: a.nickname,
                            model: a.model,
                            prompt: None,
                            kind,
                        }));
                    } else {
                        i += 1;
                    }
                }
            }
            _ => {}
        }
        events
    }
}

fn scan_json_values(text: &str, opener: char) -> impl Iterator<Item = Value> + '_ {
    text.match_indices(opener).filter_map(|(idx, _)| {
        serde_json::Deserializer::from_str(&text[idx..]).into_iter::<Value>().next().and_then(Result::ok)
    })
}

fn extract_conversation_id(text: &str) -> Option<String> {
    scan_json_values(text, '{').find_map(|v| {
        v.get("conversationId")
            .or_else(|| v.get("conversation_id"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
    })
}

fn finished_conversation_states(text: &str) -> Vec<(String, bool)> {
    for v in scan_json_values(text, '[') {
        let Value::Array(items) = v else { continue };
        let parsed: Vec<(String, bool)> = items
            .into_iter()
            .filter_map(|item| {
                let cid = item
                    .get("conversationId")
                    .or_else(|| item.get("conversation_id"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())?;
                let state = item.get("state").and_then(Value::as_str).unwrap_or("").trim();
                if state.is_empty() || state.eq_ignore_ascii_case("running") {
                    return None;
                }
                let stopped = matches!(
                    state.to_ascii_lowercase().as_str(),
                    "killed" | "stopped" | "cancelled" | "canceled" | "failed" | "error"
                );
                Some((cid.to_string(), stopped))
            })
            .collect();
        if !parsed.is_empty() {
            return parsed;
        }
    }
    Vec::new()
}

fn sub_agent_spawn(id: &str, call: &Value) -> Option<SubAgentStep> {
    if call["name"].as_str() != Some("invoke_subagent") {
        return None;
    }
    let input = &call["rawInput"];
    let nickname = input["Role"].as_str().or(input["role"].as_str()).filter(|s| !s.is_empty()).map(String::from);
    let prompt = input["Prompt"].as_str().or(input["prompt"].as_str()).filter(|s| !s.is_empty()).map(String::from);
    let model = input["Model"].as_str().or(input["model"].as_str()).filter(|s| !s.is_empty() && *s != "inherit").map(String::from);
    Some(SubAgentStep { agent_id: id.into(), nickname, model, prompt, kind: SubAgentKind::Spawned })
}

fn sub_agent_ended(id: &str, call: &Value) -> Option<SubAgentStep> {
    let mut step = sub_agent_spawn(id, call)?;
    let (text, _) = tool_row_output(call);
    let ok = call["status"].as_str() == Some("completed");
    step.prompt = None;
    step.kind = if !ok {
        SubAgentKind::Stopped { message: (!text.is_empty()).then_some(text) }
    } else if text.contains("conversationId") {
        SubAgentKind::Running
    } else {
        SubAgentKind::Done { message: text }
    };
    Some(step)
}

fn completed_call_events(id: &str, call: &Value) -> Vec<Event> {
    let status = call["status"].as_str();
    let mut events: Vec<Event> = tool_row_diffs(call)
        .into_iter()
        .map(|(path, removed, added)| Event::Edit { path, removed, added })
        .collect();
    let (text, exit) = tool_row_output(call);
    events.push(Event::ToolResult { ok: status == Some("completed"), text, exit });
    of_call(Some(id), events)
}

/// The entries of the agent's own plan.
fn todos(entries: &Value) -> Vec<Todo> {
    let entry = |item: &Value| {
        let state = match item["status"].as_str() {
            Some("completed") => TodoState::Done,
            Some("in_progress") => TodoState::Doing,
            _ => TodoState::Open,
        };
        Some(Todo { text: item["content"].as_str()?.to_string(), state })
    };
    entries.as_array().into_iter().flatten().filter_map(entry).collect()
}

/// The result of a call the agent never finished before its turn ended.
const STILL_RUNNING: &str = "still running when the turn ended";

/// A `session/update` line carrying answer text, as far as [`Acp::answer_chunk_line`] reads it.
/// Any other shape (a missing field, another type, a duplicate key, an array) fails to deserialize
/// and the line is read as a [`Value`] instead, so this never decides differently from [`Acp::update`].
#[derive(Deserialize)]
struct ChunkLine<'a> {
    method: &'a str,
    #[serde(borrow)]
    params: Object<ChunkParams<'a>>,
}

#[derive(Deserialize)]
struct ChunkParams<'a> {
    #[serde(rename = "sessionId")]
    session_id: &'a str,
    #[serde(borrow)]
    update: Object<ChunkUpdate<'a>>,
}

#[derive(Deserialize)]
struct ChunkUpdate<'a> {
    #[serde(rename = "sessionUpdate")]
    kind: &'a str,
    #[serde(borrow)]
    content: Object<ChunkContent<'a>>,
}

#[derive(Deserialize)]
struct ChunkContent<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(borrow)]
    text: Cow<'a, str>,
}
