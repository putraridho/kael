//! Gemini CLI `stream-json` events, one match arm per event kind.

use std::borrow::Cow;

use serde::Deserialize;
use serde_json::Value;

use super::{GeminiBackend, Pending, EMPTY_ANSWER};
use crate::domain::event::of_call;
use crate::infrastructure::claude::claude_cli::tool_summary::tool_summary;
use crate::infrastructure::json_object::Object;
use crate::infrastructure::usage_measurement::measurement_of;
use crate::{Event, Finish, Usage};

pub(super) fn uint(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap_or(0)
}

/// Gemini's `input_tokens` is the prompt count, which already includes the cached
/// share (`cached`), so it maps straight onto [`Usage`].
fn gemini_usage(stats: &Value) -> Usage {
    Usage {
        input_tokens: uint(stats, "input_tokens"),
        cached_input_tokens: uint(stats, "cached"),
        output_tokens: uint(stats, "output_tokens"),
        context_tokens: None,
        measurement: measurement_of(stats),
        ..Usage::default()
    }
}

/// The shared success rule. Antigravity can report `SUCCESS` with an empty
/// response when it did nothing (google-antigravity/antigravity-cli#1065) and
/// Gemini CLI can end a turn with no text, so a blank answer is a failure, never a
/// `Finished` that the caller would show as a reply.
pub fn finish_or_empty(text: &str, session_id: Option<String>, usage: Usage, note: &str) -> Event {
    if text.trim().is_empty() {
        return Event::Failed { message: format!("{EMPTY_ANSWER}{note}") };
    }
    Event::Finished(Finish { text: text.to_string(), session_id, usage })
}

/// A tool that failed, shown as a hint: in headless mode a denied tool is the
/// usual reason a turn goes nowhere, and nothing else tells the user.
pub(super) fn tool_failure(message: Option<&str>) -> Option<Event> {
    let message = message?.trim();
    (!message.is_empty()).then(|| Event::Hint(format!("\u{2717} tool failed: {}", message.chars().take(200).collect::<String>())))
}

/// A `message` line, as far as [`GeminiBackend::gemini_line`] reads it. Any other shape (a
/// missing field, another type, a duplicate key, an array) fails to deserialize and the line is read
/// as a [`Value`] instead, so this never decides differently from [`GeminiBackend::gemini_events`].
#[derive(Deserialize)]
struct MessageLine<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    role: &'a str,
    #[serde(borrow)]
    content: Cow<'a, str>,
    delta: Option<bool>,
}

impl GeminiBackend {
    /// One Gemini CLI line. A `message` (most of a turn: one per streamed piece of the
    /// answer) is read straight into borrowed fields, which costs a fraction of a full
    /// [`Value`] tree; every other line goes through [`GeminiBackend::gemini_events`].
    pub(super) fn gemini_line(&self, line: &str) -> Vec<Event> {
        match serde_json::from_str::<Object<MessageLine>>(line) {
            Ok(Object(m)) if m.kind == "message" => self.message(m.role, &m.content, m.delta == Some(true)),
            _ => serde_json::from_str::<Value>(line).map(|ev| self.gemini_events(&ev)).unwrap_or_default(),
        }
    }

    /// A `message`: the assistant's text joins the answer so far, and a streamed piece is shown.
    fn message(&self, role: &str, text: &str, delta: bool) -> Vec<Event> {
        if role != "assistant" {
            return vec![];
        }
        self.pending().text.push_str(text);
        if delta && !text.is_empty() {
            return vec![Event::TextDelta(text.to_string())];
        }
        vec![]
    }

    /// Gemini CLI `--output-format stream-json`: `init`, `message`, `tool_use`,
    /// `tool_result`, `error` and a final `result`.
    pub(super) fn gemini_events(&self, ev: &Value) -> Vec<Event> {
        if ev["type"] == "message" {
            let role = ev["role"].as_str().unwrap_or("");
            return self.message(role, ev["content"].as_str().unwrap_or(""), ev["delta"] == true);
        }
        let mut pending = self.pending();
        match ev["type"].as_str() {
            Some("init") => {
                *pending = Pending { session_id: ev["session_id"].as_str().map(String::from), ..Pending::default() };
                vec![]
            }
            Some("tool_use") => {
                let tool = tool_summary(ev["tool_name"].as_str().unwrap_or("?"), &ev["parameters"]);
                let narration = std::mem::take(&mut pending.text);
                let narration = narration.trim();
                let said = (!narration.is_empty()).then(|| Event::Text(narration.to_string()));
                said.into_iter().chain(of_call(ev["tool_id"].as_str(), vec![Event::Tool(tool)])).collect()
            }
            Some("tool_result") => {
                let ok = ev["status"] != "error";
                let err_msg = (!ok).then(|| ev["error"]["message"].as_str()).flatten();
                let text = err_msg.or_else(|| ev["output"].as_str()).unwrap_or("").to_string();
                let hint = if ok { None } else { tool_failure(err_msg.or(ev["output"].as_str())) };
                of_call(ev["tool_id"].as_str(), vec![Event::ToolResult { ok, text, exit: None }])
                    .into_iter()
                    .chain(hint)
                    .collect()
            }
            Some("error") => {
                let message = ev["message"].as_str().unwrap_or("").to_string();
                if ev["severity"] == "error" {
                    pending.notice = Some(message.clone());
                }
                vec![Event::Text(format!("! {message}"))]
            }
            Some("result") => vec![gemini_result(ev, std::mem::take(&mut *pending))],
            _ => vec![],
        }
    }
}

/// `error.message` exists only when the CLI died with an exception; a failed
/// generation (empty reply, safety block) leaves just the earlier `error` event.
fn gemini_result(ev: &Value, pending: Pending) -> Event {
    if ev["status"] != "success" {
        let message = ev["error"]["message"].as_str().map(String::from).or(pending.notice);
        return Event::Failed { message: message.unwrap_or_else(|| "gemini reported an error".into()) };
    }
    finish_or_empty(&pending.text, pending.session_id, gemini_usage(&ev["stats"]), "")
}
