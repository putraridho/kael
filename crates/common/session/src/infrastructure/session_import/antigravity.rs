//! The chats of Antigravity's CLI: `brain/<id>/.system_generated/logs/transcript.jsonl`, a step a
//! line, and `history.jsonl`, which says what was typed in which folder and chat. Google does not
//! document either; the layout is from readers other projects made of it (agy 1.5, seen on
//! 2026-12-26), not from a run of `agy`. A chat that a program had through `agy acp`, as Kael
//! does, is not in `history.jsonl`, so it is not found.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use super::lines::{each_line, Part};
use super::turns::{inside, is_injected, tool_summary, TurnBuilder};
use super::About;
use kael_backend::ProviderId;
use crate::domain::turn_record::TurnRecord;

const LOGS: &str = ".system_generated/logs";
/// Neither is always complete, so the longer one is read.
const TRANSCRIPTS: [&str; 2] = ["transcript_full.jsonl", "transcript.jsonl"];
/// The end of `history.jsonl` that is read: it has every prompt of every folder.
const RECENT: u64 = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Typed {
    workspace: Option<String>,
    conversation_id: Option<String>,
}

/// The chats of the project: the folder of each.
pub(super) fn antigravity_chats(home: &Path, is_project: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut known: HashMap<String, bool> = HashMap::new();
    let mut chats: Vec<PathBuf> = Vec::new();
    let _ = each_line(&home.join("history.jsonl"), Part::End(RECENT), |line| {
        if let Ok(Typed { workspace: Some(folder), conversation_id: Some(id) }) = serde_json::from_str(line) {
            let here = *known.entry(folder).or_insert_with_key(|folder| is_project(Path::new(folder)));
            let chat = home.join("brain").join(&id);
            if here && is_an_id(&id) && !chats.contains(&chat) {
                chats.push(chat);
            }
        }
        ControlFlow::Continue(())
    });
    chats
}

/// A plain name, so that it stays under `brain`.
fn is_an_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

pub(super) fn conversation(chat: &Path) -> PathBuf {
    let logs = chat.join(LOGS);
    TRANSCRIPTS.iter().map(|name| logs.join(name)).max_by_key(|path| path.metadata().map_or(0, |m| m.len())).unwrap_or(logs)
}

#[derive(Deserialize)]
struct Step {
    source: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    content: Option<String>,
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

pub(super) fn antigravity_turns(chat: &Path, part: Part) -> std::io::Result<Vec<TurnRecord>> {
    let mut turns = TurnBuilder::new(ProviderId::Gemini);
    each_line(&conversation(chat), part, |line| {
        let Ok(step) = serde_json::from_str::<Step>(line) else { return ControlFlow::Continue(()) };
        let text = step.content.as_deref().unwrap_or_default();
        match (step.kind.as_deref(), step.source.as_deref()) {
            (Some("USER_INPUT"), Some("USER_EXPLICIT")) => {
                let typed = inside(text, "USER_REQUEST").unwrap_or(text);
                if !is_injected(typed) {
                    turns.prompt(typed);
                }
            }
            (Some("PLANNER_RESPONSE"), _) => {
                turns.answer(text, None);
                step.tool_calls.iter().for_each(|call| turns.tool(call.summary()));
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })?;
    Ok(turns.finish())
}

/// How much of a conversation is looked into for its first message.
const HEAD: u64 = 1024 * 1024;

pub(super) fn antigravity_about(chat: &Path) -> Option<About> {
    let first = antigravity_turns(chat, Part::Start(HEAD)).ok()?.into_iter().next()?.prompt;
    Some(About { id: chat.file_name()?.to_str()?.to_string(), first, name: None })
}
