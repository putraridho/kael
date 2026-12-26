//! Parsing of `streaming-messages-json` lines into events.

use serde_json::Value;

use crate::domain::event::of_call;
use crate::infrastructure::claude::claude_cli::tool_summary::tool_summary;
use crate::infrastructure::usage_measurement::measurement_of;
use crate::{Event, Finish, Usage};

fn count(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap_or(0)
}

/// Grok's `input_tokens` is the uncached share only, so the total adds both cache
/// buckets. The context size is not reported per call here, hence `None`.
fn usage_of(result: &Value) -> Usage {
    let u = &result["usage"];
    let cached = count(u, "cache_read_input_tokens");
    Usage {
        input_tokens: count(u, "input_tokens") + cached + count(u, "cache_creation_input_tokens"),
        cached_input_tokens: cached,
        output_tokens: count(u, "output_tokens"),
        context_tokens: None,
        measurement: measurement_of(u),
        cache_written_tokens: Usage::narrow(u["cache_creation_input_tokens"].as_u64()),
        cache_written_1h_tokens: None,
        window_tokens: None }
}

fn assistant_events(ev: &Value) -> Vec<Event> {
    let nested = !ev["parent_tool_use_id"].is_null();
    let blocks = ev["message"]["content"].as_array().into_iter().flatten();
    let mut out = Vec::new();
    for b in blocks {
        match b["type"].as_str() {
            Some("tool_use") => {
                let row = Event::Tool(tool_summary(b["name"].as_str().unwrap_or("?"), &b["input"]));
                if nested {
                    out.push(row);
                } else {
                    out.extend(of_call(b["id"].as_str(), vec![row]));
                }
            }
            Some("thinking") if !nested => {
                let t = b["thinking"].as_str().unwrap_or("").trim();
                if !t.is_empty() {
                    out.push(Event::Thinking(t.to_string()));
                }
            }
            Some("text") if !nested => {
                let t = b["text"].as_str().unwrap_or("").trim();
                if !t.is_empty() {
                    out.push(Event::Text(t.to_string()));
                }
            }
            _ => {}
        }
    }
    out
}

fn result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn user_events(ev: &Value) -> Vec<Event> {
    if !ev["parent_tool_use_id"].is_null() {
        return Vec::new();
    }
    let blocks = ev["message"]["content"].as_array().into_iter().flatten();
    blocks
        .filter(|b| b["type"] == "tool_result")
        .flat_map(|b| {
            let text = result_text(&b["content"]);
            let ok = b["is_error"].as_bool() != Some(true);
            of_call(b["tool_use_id"].as_str(), vec![Event::ToolResult { ok, text, exit: None }])
        })
        .collect()
}

/// How Grok says that it has a session no longer.
const LOST: &str = "No session found with ID";

/// Why a `result` failed: its `errors[]`, else its text, else its subtype.
fn failure_message(ev: &Value) -> String {
    let errors: Vec<String> = ev["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| e.as_str().map_or_else(|| e.to_string(), String::from))
        .collect();
    let text = ev["result"].as_str().unwrap_or("").trim();
    if errors.iter().any(|e| e.contains(LOST)) {
        crate::LOST_THREAD.to_string()
    } else if !errors.is_empty() {
        errors.join("; ")
    } else if !text.is_empty() {
        text.to_string()
    } else {
        ev["subtype"].as_str().map_or_else(|| "grok reported an error".into(), |s| format!("grok failed: {s}"))
    }
}

fn result_event(ev: &Value) -> Event {
    if ev["is_error"].as_bool() == Some(true) {
        return Event::Failed { message: failure_message(ev) };
    }
    Event::Finished(Finish {
        text: ev["result"].as_str().unwrap_or("").to_string(),
        session_id: ev["session_id"].as_str().map(String::from),
        usage: usage_of(ev),
    })
}

/// The events of a line; `copies` when the turn goes on in a copy, whose id the first line has.
pub(super) fn parse_line(line: &str, copies: bool) -> Vec<Event> {
    let Ok(ev) = serde_json::from_str::<Value>(line) else { return vec![] };
    match ev["type"].as_str() {
        Some("system") if copies && ev["subtype"] == "init" => ev["session_id"].as_str().filter(|id| !id.is_empty()).map(|id| Event::Copied(id.into())).into_iter().collect(),
        Some("assistant") => assistant_events(&ev),
        Some("user") => user_events(&ev),
        Some("result") => vec![result_event(&ev)],
        Some("error") => vec![Event::Failed { message: ev["message"].as_str().unwrap_or("grok reported an error").into() }],
        _ => vec![],
    }
}
