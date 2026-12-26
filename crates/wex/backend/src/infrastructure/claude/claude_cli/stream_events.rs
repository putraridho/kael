//! Claude Code's stream-json output, one event kind at a time.

use std::borrow::Cow;

use serde::de::IgnoredAny;
use serde::Deserialize;
use serde_json::Value;

use super::tool_summary::tool_summary;
use crate::domain::event::of_call;
use crate::infrastructure::json_object::Object;
use crate::infrastructure::usage_measurement::measurement_of;
use crate::{Event, Finish, PlanUsage, PlanWindow, Usage};
use kael_shared::domain::limit_notice::is_limit_message;

fn count(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap_or(0)
}

/// Everything sent in one call: fresh input plus cache reads plus cache writes.
fn total_input(v: &Value) -> u64 {
    count(v, "input_tokens") + count(v, "cache_read_input_tokens") + count(v, "cache_creation_input_tokens")
}

/// `usage` sums every API call in the turn; the context size is the last call's
/// input, so it comes from the final `iterations` entry.
fn usage_of(result: &Value) -> Usage {
    let u = &result["usage"];
    let last = u["iterations"].as_array().and_then(|iterations| iterations.last());
    Usage {
        input_tokens: total_input(u),
        cached_input_tokens: count(u, "cache_read_input_tokens"),
        output_tokens: count(u, "output_tokens"),
        context_tokens: last.filter(|usage| usage["input_tokens"].as_u64().is_some()).map(total_input),
        measurement: measurement_of(u),
        cache_written_tokens: Usage::narrow(u["cache_creation_input_tokens"].as_u64()),
        cache_written_1h_tokens: Usage::narrow(u["cache_creation"]["ephemeral_1h_input_tokens"].as_u64()),
        window_tokens: Usage::narrow(model_window(&result["modelUsage"])) }
}

/// The window Claude Code reports for the model that ran (`modelUsage.<model>.contextWindow`);
/// `None` when it reports none or the turn used several models (a subagent on another model),
/// since one number could not say which model it belongs to.
fn model_window(model_usage: &Value) -> Option<u64> {
    let models = model_usage.as_object()?;
    let mut windows = models.values().map(|m| m["contextWindow"].as_u64());
    let only = windows.next()??;
    windows.next().is_none().then_some(only)
}

pub(super) fn assistant_events(ev: &Value) -> Vec<Event> {
    let nested = !ev["parent_tool_use_id"].is_null();
    let blocks = ev["message"]["content"].as_array().into_iter().flatten();
    let mut out = Vec::new();
    for b in blocks {
        match b["type"].as_str() {
            Some("tool_use") => {
                let name = b["name"].as_str().unwrap_or("?");
                let row = Event::Tool(tool_summary(name, &b["input"]));
                if nested {
                    out.push(row);
                } else {
                    let edit = edit_event(name, &b["input"]);
                    out.extend(of_call(b["id"].as_str(), std::iter::once(row).chain(edit).collect()));
                }
            }
            Some("text") if !nested => {
                let t = b["text"].as_str().unwrap_or("").trim();
                if !t.is_empty() && !is_limit_message(t) {
                    out.push(Event::Text(t.to_string()));
                }
            }
            Some("thinking") if !nested => {
                let t = b["thinking"].as_str().unwrap_or("").trim();
                if !t.is_empty() {
                    out.push(Event::Thinking(t.to_string()));
                }
            }
            _ => {}
        }
    }
    out
}

/// A piece of the answer as Claude writes it (`--include-partial-messages`). Only top-level
/// text deltas: a subagent's text, thinking and tool input stay out. The whole message still
/// arrives as `assistant` and is what the turn commits.
pub(super) fn stream_delta(ev: &Value) -> Vec<Event> {
    let inner = &ev["event"];
    let is_text = inner["type"] == "content_block_delta" && inner["delta"]["type"] == "text_delta";
    answer_delta(ev["parent_tool_use_id"].is_null(), is_text, inner["delta"]["text"].as_str().unwrap_or(""))
}

/// The answer text a `stream_event` adds: only a text delta of the main agent's own message
/// (a subagent's carries its `parent_tool_use_id`), and only when it has text.
fn answer_delta(main_agent: bool, is_text: bool, text: &str) -> Vec<Event> {
    if !main_agent || !is_text || text.is_empty() {
        return Vec::new();
    }
    vec![Event::TextDelta(text.to_string())]
}

/// A `stream_event` line read straight into borrowed fields: deltas are most of a turn's lines,
/// and this costs a fraction of a full [`Value`] tree. `None` for any other line, and for any
/// shape the borrowed read does not take (an escaped `type`, a duplicate key, a field of
/// another type), which [`stream_delta`] then reads from the line's [`Value`] instead.
pub(super) fn stream_delta_line(line: &str) -> Option<Vec<Event>> {
    let Object(StreamLine { kind, parent_tool_use_id, event }) = serde_json::from_str(line).ok()?;
    if kind != "stream_event" {
        return None;
    }
    let Some(Object(event)) = event else { return Some(Vec::new()) };
    let delta = event.delta.map(|Object(d)| d);
    let is_text = event.kind == Some("content_block_delta") && delta.as_ref().is_some_and(|d| d.kind == Some("text_delta"));
    let text = delta.as_ref().and_then(|d| d.text.as_deref()).unwrap_or("");
    Some(answer_delta(parent_tool_use_id.is_none(), is_text, text))
}

#[derive(Deserialize)]
struct StreamLine<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    /// `None` when null or absent, the only case [`stream_delta`] reads as the main agent's.
    parent_tool_use_id: Option<IgnoredAny>,
    #[serde(borrow)]
    event: Option<Object<StreamInner<'a>>>,
}

#[derive(Deserialize)]
struct StreamInner<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<&'a str>,
    #[serde(borrow)]
    delta: Option<Object<StreamDelta<'a>>>,
}

#[derive(Deserialize)]
struct StreamDelta<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<&'a str>,
    #[serde(borrow)]
    text: Option<Cow<'a, str>>,
}

fn lines_of(v: &Value) -> Vec<String> {
    v.as_str().map(|s| s.lines().map(String::from).collect()).unwrap_or_default()
}

/// What an Edit, MultiEdit or Write call changes, from its input.
fn edit_event(tool: &str, input: &Value) -> Option<Event> {
    let path = input["file_path"].as_str()?.to_string();
    match tool {
        "Edit" => Some(Event::Edit { path, removed: lines_of(&input["old_string"]), added: lines_of(&input["new_string"]) }),
        "MultiEdit" => {
            let edits = input["edits"].as_array()?;
            let removed = edits.iter().flat_map(|e| lines_of(&e["old_string"])).collect();
            let added = edits.iter().flat_map(|e| lines_of(&e["new_string"])).collect();
            Some(Event::Edit { path, removed, added })
        }
        "Write" => Some(Event::Edit { path, removed: Vec::new(), added: lines_of(&input["content"]) }),
        _ => None,
    }
}

/// The text of a `tool_result` block: a string, or a list of text parts.
fn result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// Claude Code wraps a failed call's message in `<tool_use_error>…</tool_use_error>`, markup
/// meant for the model; the person reading the tool row wants the message alone.
fn without_error_markup(text: String) -> String {
    let t = text.trim();
    match t.strip_prefix("<tool_use_error>") {
        Some(inner) => inner.strip_suffix("</tool_use_error>").unwrap_or(inner).trim().to_string(),
        None => text,
    }
}

/// Tool results of the main conversation (a sub-agent's are its own business).
pub(super) fn user_events(ev: &Value) -> Vec<Event> {
    if !ev["parent_tool_use_id"].is_null() {
        return Vec::new();
    }
    if ev["isReplay"].as_bool() == Some(true) {
        let content = &ev["message"]["content"];
        let text = match content.as_str() {
            Some(text) => text.to_string(),
            None => content.as_array().into_iter().flatten().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n"),
        };
        return vec![Event::Steered(text)];
    }
    let blocks = ev["message"]["content"].as_array().into_iter().flatten();
    blocks
        .filter(|b| b["type"] == "tool_result")
        .flat_map(|b| {
            let text = without_error_markup(result_text(&b["content"]));
            let ok = b["is_error"].as_bool() != Some(true);
            let exit = if ok { None } else { exit_code_line(&text) };
            of_call(b["tool_use_id"].as_str(), vec![Event::ToolResult { ok, text, exit }])
        })
        .collect()
}

/// Claude Code compacted its own copy of the conversation (`compact_boundary`). In `-p` it
/// does so near 400K tokens on 1M models unless its auto-compact window is set, so a long
/// session shrinks without Kael asking: say so, with how much it held before.
pub(super) fn compaction_note(ev: &Value) -> Event {
    let meta = &ev["compact_metadata"];
    let how = if meta["trigger"] == "manual" { "compacted" } else { "auto-compacted" };
    let before = meta["pre_tokens"].as_u64().map(|t| format!(" at {}K tokens", t.div_ceil(1000))).unwrap_or_default();
    Event::Hint(format!("Claude {how} this conversation{before}; later turns send its summary instead"))
}

/// How Claude Code says that it has a conversation no longer.
const LOST: &str = "No conversation found with session ID";

pub(super) fn result_event(ev: &Value) -> Event {
    let text = ev["result"].as_str().unwrap_or("").to_string();
    if ev["is_error"].as_bool() == Some(true) {
        let errors: Vec<&str> = ev["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let message = match (text.trim().is_empty(), errors.is_empty()) {
            _ if errors.iter().any(|e| e.contains(LOST)) => crate::LOST_THREAD.to_string(),
            (true, true) => "claude reported an error".to_string(),
            (true, false) => errors.join("; "),
            (false, _) => text,
        };
        return Event::Failed { message };
    }
    Event::Finished(Finish { text, session_id: ev["session_id"].as_str().map(String::from), usage: usage_of(ev) })
}

/// The busiest plan window (highest utilization) from a `rate_limit_event`, with the second
/// window carried alongside so the UI can show both.
pub(super) fn plan_of(ev: &Value) -> Option<PlanUsage> {
    let windows = ev["rate_limit_info"]["unifiedWindows"].as_object()?;
    let mut windows: Vec<PlanWindow> = windows
        .iter()
        .filter_map(|(k, w)| {
            Some(PlanWindow {
                window: k.clone(),
                utilization: w["utilization"].as_f64()?,
                resets_at: w["resetsAt"].as_u64(),
            })
        })
        .collect();
    windows.sort_by(|a, b| b.utilization.total_cmp(&a.utilization));
    let mut it = windows.into_iter();
    let busy = it.next()?;
    Some(PlanUsage { window: busy.window, utilization: busy.utilization, resets_at: busy.resets_at, other: it.next() })
}

/// The exit code a failed command's result names on its first line (`Exit code 101`, or
/// `Error: Exit code 101`), as Claude Code reports a failing Bash call.
fn exit_code_line(text: &str) -> Option<i32> {
    let first = text.lines().find(|l| !l.trim().is_empty())?.trim();
    let rest = first.strip_prefix("Error: ").unwrap_or(first);
    rest.strip_prefix("Exit code ")?.split_whitespace().next()?.parse().ok()
}
