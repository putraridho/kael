//! Claude Code history files: typed readers for the fields used.

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::path::Path;

use serde::Deserialize;

use super::lines::{each_line, Part};
use super::turns::{inside, is_injected, tool_summary, TurnBuilder};
use super::About;
use kael_backend::ProviderId;
use crate::domain::turn_record::TurnRecord;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeLine {
    #[serde(rename = "type")]
    kind: Option<String>,
    uuid: Option<String>,
    parent_uuid: Option<String>,
    /// Where the chat went on from after it was compacted.
    logical_parent_uuid: Option<String>,
    #[serde(default)]
    is_meta: bool,
    /// A sub-agent's own messages, which older versions kept in the same file.
    #[serde(default)]
    is_sidechain: bool,
    #[serde(default)]
    is_compact_summary: bool,
    #[serde(default)]
    is_api_error_message: bool,
    /// What ran Claude Code: `cli`, `claude-vscode`, or `sdk-cli` for one that a program ran.
    entrypoint: Option<String>,
    custom_title: Option<String>,
    ai_title: Option<String>,
    message: Option<ClaudeMessage>,
    attachment: Option<Attachment>,
    /// The folder Claude Code was in.
    cwd: Option<String>,
}

/// What Claude Code puts beside the messages. One of them is a message all the same: what the
/// person typed while the model worked.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attachment {
    #[serde(rename = "type")]
    kind: Option<String>,
    prompt: Option<serde_json::Value>,
    /// `prompt`, or what else waits in the queue (a task's end, a shell line).
    command_mode: Option<String>,
}

impl Attachment {
    fn typed(&self) -> Option<ClaudeContent> {
        let typed = self.kind.as_deref() == Some("queued_command") && self.command_mode.as_deref().is_none_or(|mode| mode == "prompt");
        serde_json::from_value(self.prompt.clone().filter(|_| typed)?).ok()
    }
}

#[derive(Deserialize)]
struct ClaudeMessage {
    id: Option<String>,
    model: Option<String>,
    content: Option<ClaudeContent>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ClaudeContent {
    Text(String),
    Blocks(Vec<ClaudeBlock>),
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum ClaudeBlock {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "tool_use")]
    ToolUse { name: String, #[serde(default)] input: ToolInput },
    #[serde(other)]
    Other,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ToolInput {
    file_path: Option<String>,
    path: Option<String>,
    command: Option<String>,
    pattern: Option<String>,
}

impl ToolInput {
    fn arg(&self) -> Option<&str> {
        [&self.file_path, &self.path, &self.command, &self.pattern].into_iter().flatten().map(String::as_str).next()
    }
}

/// What the person typed on a line, if they did.
enum Typed {
    Message(String),
    /// A command of the app, as typed: `/review src`.
    Command(String),
}

impl ClaudeLine {
    fn read(line: &str) -> Option<Self> {
        serde_json::from_str(line).ok()
    }

    fn is(&self, kind: &str) -> bool {
        self.kind.as_deref() == Some(kind)
    }

    fn typed(&self) -> Option<Typed> {
        if self.is_meta || self.is_sidechain || self.is_compact_summary {
            return None;
        }
        let queued = self.attachment.as_ref().filter(|_| self.is("attachment")).and_then(Attachment::typed);
        let message = self.message.as_ref().filter(|_| self.is("user")).and_then(|m| m.content.as_ref());
        let text = match queued.as_ref().or(message)? {
            ClaudeContent::Text(text) => text.clone(),
            ClaudeContent::Blocks(blocks) => blocks.iter().filter_map(|b| if let ClaudeBlock::Text { text } = b { Some(text.as_str()) } else { None }).collect::<Vec<_>>().join("\n"),
        };
        if let Some(name) = inside(&text, "command-name").filter(|_| text.trim_start().starts_with("<command-")) {
            let args = inside(&text, "command-args").unwrap_or_default();
            return Some(Typed::Command(format!("{name} {args}").trim().to_string()));
        }
        (!is_injected(&text)).then_some(Typed::Message(text))
    }

    /// What says the same message of the model on several lines.
    fn message_id(&self) -> Option<&str> {
        self.message.as_ref().filter(|_| self.is("assistant"))?.id.as_deref()
    }
}

/// The turns of the chat as it stands. A file keeps what the person went back from too: each
/// line names the one before it, so the lines that count are those that lead to the last one.
pub(super) fn claude_turns(path: &Path, part: Part) -> std::io::Result<Vec<TurnRecord>> {
    let mut lines = Vec::new();
    each_line(path, part, |line| {
        lines.extend(ClaudeLine::read(line).filter(|l| !l.is_sidechain && (l.uuid.is_some() || l.message.is_some())));
        ControlFlow::Continue(())
    })?;
    let counts = lines_that_count(&lines);
    let mut turns = TurnBuilder::new(ProviderId::Claude);
    for (line, _) in lines.into_iter().zip(counts).filter(|(_, counts)| *counts) {
        match line.typed() {
            Some(Typed::Message(text)) => turns.prompt(&text),
            Some(Typed::Command(text)) => turns.command(&text),
            None if line.is("assistant") && !line.is_api_error_message => add_answer(&mut turns, line.message),
            None => {}
        }
    }
    Ok(turns.finish())
}

fn add_answer(turns: &mut TurnBuilder, message: Option<ClaudeMessage>) {
    let Some(ClaudeMessage { model, content: Some(ClaudeContent::Blocks(blocks)), .. }) = message else { return };
    for block in blocks {
        match block {
            ClaudeBlock::Text { text } => turns.answer(&text, model.as_deref()),
            ClaudeBlock::ToolUse { name, input } => turns.tool(tool_summary(&name, input.arg())),
            ClaudeBlock::Other => {}
        }
    }
}

/// Which lines lead to the last message. A line whose parent is not in what was read takes the
/// one before it in the file, so a damaged line costs itself and not everything before it. Calls
/// that ran at once hang beside each other, so every line of a message of the model counts when
/// one does.
fn lines_that_count(lines: &[ClaudeLine]) -> Vec<bool> {
    let at: HashMap<&str, usize> = lines.iter().enumerate().filter_map(|(i, l)| Some((l.uuid.as_deref()?, i))).collect();
    let mut counts = vec![false; lines.len()];
    let mut next = lines.iter().rposition(|l| l.is("user") || l.is("assistant"));
    while let Some(i) = next {
        if std::mem::replace(&mut counts[i], true) {
            break;
        }
        let before = i.checked_sub(1);
        next = match lines[i].parent_uuid.as_deref().or(lines[i].logical_parent_uuid.as_deref()) {
            Some(parent) => at.get(parent).copied().filter(|p| *p < i).or(before),
            None if lines[i].uuid.is_none() => before,
            None => None,
        };
    }
    let messages: HashSet<&str> = lines.iter().zip(&counts).filter(|(_, counts)| **counts).filter_map(|(l, _)| l.message_id()).collect();
    for (line, counts) in lines.iter().zip(&mut counts) {
        *counts |= line.message_id().is_some_and(|id| messages.contains(id));
    }
    counts
}

/// How much of a file is looked into for its first message, and at its end for its name.
const HEAD: u64 = 4 * 1024 * 1024;
const TAIL: u64 = 256 * 1024;

/// What a list shows of the chat; `None` for one that a program ran (Kael, `claude -p`), which
/// Claude Code's own list leaves out too, for one without a message, and for one of another
/// folder: the names of two folders can come out the same (`my.app`, `my-app`).
pub(super) fn claude_about(path: &Path, is_elsewhere: &dyn Fn(&Path) -> bool) -> Option<About> {
    let (mut first, mut name, mut entry, mut folder) = (None, None, None, None);
    let mut named = |line: &ClaudeLine| {
        name = line.custom_title.clone().map(|t| (true, t)).or_else(|| line.ai_title.clone().map(|t| (false, t)).filter(|_| !matches!(name, Some((true, _))))).or(name.take());
    };
    each_line(path, Part::Start(HEAD), |line| {
        let Some(line) = ClaudeLine::read(line) else { return ControlFlow::Continue(()) };
        named(&line);
        entry = entry.take().or_else(|| line.entrypoint.clone());
        folder = folder.take().or_else(|| line.cwd.clone());
        first = line.typed().and_then(|typed| if let Typed::Message(text) = typed { Some(text) } else { None });
        if first.is_some() { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    })
    .ok()?;
    let first = first.filter(|_| !entry.is_some_and(|e| e.starts_with("sdk")) && !folder.is_some_and(|f| is_elsewhere(Path::new(&f))))?;
    each_line(path, Part::End(TAIL), |line| {
        if let Some(line) = ClaudeLine::read(line) {
            named(&line);
        }
        ControlFlow::Continue(())
    })
    .ok()?;
    Some(About { id: path.file_stem()?.to_str()?.to_string(), first, name: name.map(|(_, t)| t) })
}
