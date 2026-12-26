//! The chats of Antigravity's CLI: `brain/<id>/.system_generated/logs/transcript.jsonl`, a step a
//! line, and `history.jsonl`, which says what was typed in which folder and chat. Google does not
//! document either; the layout is from readers other projects made of it (agy 1.5, seen on
//! 2026-12-26), not from a run of `agy`. A chat that a program had through `agy acp`, as Kael
//! does, is not in `history.jsonl`, so it is not found.

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use super::lines::{each_line, read_json, Part};
use super::turns::{inside, is_injected, tool_summary, TurnBuilder, PICTURE};
use super::{has_kaels_note, is_an_id, modified_ms, About, MAX_FOUND};
use kael_backend::ProviderId;
use crate::domain::own_chat::ChatNow;

const LOGS: &str = ".system_generated/logs";
/// The whole conversation, and one with what is long cut short, which is there when that is not.
const WHOLE: &str = "transcript_full.jsonl";
const SHORT: &str = "transcript.jsonl";
/// The end of `history.jsonl` that is read: it has every prompt of every folder.
const RECENT: u64 = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Typed {
    workspace: Option<String>,
    conversation_id: Option<String>,
    /// What was typed.
    display: Option<String>,
}

/// The chats of the project: the folder of each. What was typed first in a chat is written down
/// before the chat has an id, so a chat of a single message is found by what it says, unless the
/// same was typed in another project too.
pub(super) fn antigravity_chats(home: &Path, is_project: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut known: HashMap<String, bool> = HashMap::new();
    let (mut ids, mut elsewhere) = (HashSet::new(), HashSet::new());
    let mut firsts: HashMap<String, bool> = HashMap::new();
    let _ = each_line(&home.join("history.jsonl"), Part::End(RECENT), |line| {
        if let Some(Typed { workspace: Some(folder), conversation_id, display }) = read_json(line) {
            let here = *known.entry(folder).or_insert_with_key(|folder| is_project(Path::new(folder)));
            match (conversation_id.filter(|id| is_an_id(id)), display) {
                (Some(id), _) if here => _ = ids.insert(id),
                (Some(id), _) => _ = elsewhere.insert(id),
                (None, Some(typed)) => *firsts.entry(typed.trim().to_string()).or_insert(true) &= here,
                (None, None) => {}
            }
        }
        ControlFlow::Continue(())
    });
    let brain = home.join("brain");
    if firsts.values().any(|here| *here) {
        let mut unknown: Vec<(u64, String)> = std::fs::read_dir(&brain).into_iter().flatten().flatten().filter_map(|e| Some((e.path(), e.file_name().into_string().ok()?))).filter(|(_, id)| is_an_id(id) && !ids.contains(id) && !elsewhere.contains(id)).map(|(path, id)| (modified_ms(&conversation(&path)), id)).collect();
        unknown.sort_unstable_by(|a, b| b.cmp(a));
        let is_here = |id: &String| first_message(&brain.join(id)).is_some_and(|first| firsts.get(&first).copied().unwrap_or(false));
        ids.extend(unknown.into_iter().map(|(_, id)| id).take(MAX_FOUND).filter(is_here));
    }
    ids.into_iter().map(|id| brain.join(id)).collect()
}

pub(super) fn conversation(chat: &Path) -> PathBuf {
    let whole = chat.join(LOGS).join(WHOLE);
    let mut has_a_message = false;
    let _ = each_line(&whole, Part::Start(HEAD), |line| {
        has_a_message = read_json::<Step>(line).is_some_and(|step| step.kind.as_deref() == Some("USER_INPUT"));
        if has_a_message { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    });
    if has_a_message { whole } else { chat.join(LOGS).join(SHORT) }
}

#[derive(Deserialize)]
struct Step {
    source: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    content: Option<Value>,
    model: Option<String>,
    #[serde(default)]
    tool_calls: Vec<ToolCall>,
}

#[derive(Deserialize)]
struct ToolCall {
    name: String,
    #[serde(default)]
    args: Value,
}

impl ToolCall {
    /// The arguments are JSON written as text.
    fn summary(&self) -> String {
        let arg = ["Path", "AbsolutePath", "TargetFile", "CommandLine", "Query", "DirectoryPath", "SearchPath"].iter().find_map(|key| self.args.get(key)?.as_str());
        let arg = arg.map(|text| serde_json::from_str::<String>(text).unwrap_or_else(|_| text.to_string()));
        tool_summary(&self.name, arg.as_deref())
    }
}

pub(super) fn antigravity_turns(chat: &Path, part: Part) -> std::io::Result<ChatNow> {
    let mut turns = TurnBuilder::new(ProviderId::Gemini);
    each_line(&conversation(chat), part, |line| {
        let Some(step) = read_json::<Step>(line) else { return ControlFlow::Continue(()) };
        let text = step.content.as_ref().and_then(Value::as_str).unwrap_or_default();
        match (step.kind.as_deref(), step.source.as_deref()) {
            (Some("USER_INPUT"), Some("USER_EXPLICIT")) => {
                let typed = inside(text, "USER_REQUEST").unwrap_or(text);
                if typed.is_empty() || !is_injected(typed) {
                    turns.prompt(if typed.is_empty() { PICTURE } else { typed });
                }
            }
            (Some("PLANNER_RESPONSE"), _) => {
                turns.answer(text, step.model.as_deref());
                for call in &step.tool_calls {
                    turns.tool(call.summary(), &call.args);
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })?;
    Ok(turns.finish())
}

/// How much of a conversation is looked into for its first message.
const HEAD: u64 = 1024 * 1024;

/// `None` too for a copy that Kael went on in: it begins like the person's own chat.
fn first_message(chat: &Path) -> Option<String> {
    let turns = antigravity_turns(chat, Part::Start(HEAD)).ok()?.turns;
    let first = turns.iter().all(|turn| !has_kaels_note(&turn.prompt)).then(|| turns.into_iter().next())?;
    Some(first?.prompt)
}

pub(super) fn antigravity_about(chat: &Path) -> Option<About> {
    let first = first_message(chat)?;
    Some(About { id: chat.file_name()?.to_str()?.to_string(), first, name: None })
}
