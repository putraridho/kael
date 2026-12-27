//! Streamed `session/update` messages: answer text, thinking, tool rows and usage.

use std::borrow::Cow;

use serde::Deserialize;
use serde_json::{json, Value};

use super::tool_row::{tool_row_diffs, tool_row_output, tool_row_summary};
use super::Acp;
use crate::domain::event::{of_call, SubAgentKind, SubAgentStep};
use crate::infrastructure::json_object::Object;
use crate::{Event, Todo, TodoState};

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
                    if let Some(step) = sub_agent_ended(id, &self.calls[id]) {
                        events.push(Event::SubAgent(step));
                    } else {
                        events.extend(completed_call_events(id, &self.calls[id]));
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
            let call = &self.calls[&id];
            let status = call["status"].as_str();
            if matches!(status, Some("completed" | "failed")) {
                if let Some(step) = sub_agent_ended(&id, call) {
                    events.push(Event::SubAgent(step));
                } else {
                    events.extend(completed_call_events(&id, call));
                }
            } else if sub_agent_spawn(&id, call).is_none() {
                events.extend(of_call(Some(&id), vec![Event::ToolResult { ok: true, text: STILL_RUNNING.into(), exit: None }]));
            }
        }
        events
    }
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
