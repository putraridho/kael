//! Claude Code history files: typed readers for the fields used.

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use super::lines::{each_line, read_json, Part};
use super::turns::{inside, is_injected, tool_summary, Call, TurnBuilder, PICTURE, SHELL_LINE, UNREADABLE};
use super::About;
use kael_backend::ProviderId;
use crate::domain::own_chat::ChatNow;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeLine {
    #[serde(rename = "type")]
    kind: Option<String>,
    uuid: Option<String>,
    parent_uuid: Option<String>,
    /// Where the chat went on from after it was compacted.
    logical_parent_uuid: Option<String>,
    compact_metadata: Option<Compacted>,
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
    origin: Option<Origin>,
    /// The folder Claude Code was in.
    cwd: Option<String>,
}

/// What was kept word for word when the chat was compacted: the last line of it is where the chat
/// goes on from, also when the app writes another one as the line before.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Compacted {
    preserved_segment: Option<Preserved>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Preserved {
    tail_uuid: Option<String>,
}

/// Whose message it is, in the versions that say so: `human`, or `task-notification` and the like.
#[derive(Deserialize)]
struct Origin {
    kind: String,
}

/// What Claude Code puts beside the messages. One of them is a message all the same: what the
/// person typed while the model worked.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attachment {
    #[serde(rename = "type")]
    kind: Option<String>,
    prompt: Option<Value>,
    /// `prompt`, or what else waits in the queue (a task's end, a shell line).
    command_mode: Option<String>,
    /// The rest of it, which names the files that the model was shown: one the person named, what an
    /// editor had open, what a CLAUDE.md takes in.
    #[serde(flatten)]
    rest: Value,
}

/// How the names end, in small letters, under which an attachment has the files that it shows:
/// `filePath`, `planFilePath`, `inlinedImagePaths`.
const SHOWN_FILES: &[&str] = &["path", "paths", "filename", "filenames", "uri", "uris"];
/// Attachments with a text that no file is named for: what a hook, a server or a task in the
/// background said.
const SAID_BY_OTHERS: &[&str] = &["hook", "mcp_resource", "task_status", "mailbox"];
/// What an attachment calls such a text.
const SAID: &[&str] = &["content", "stdout", "stderr", "blockingError", "deltaSummary", "description", "messages"];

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
    ToolUse { name: String, #[serde(default)] input: Value },
    /// A server's tool that the model's own side called.
    #[serde(rename = "mcp_tool_use")]
    ServerToolUse,
    #[serde(rename = "tool_result")]
    ToolResult { #[serde(default)] content: Value, #[serde(default)] is_error: bool },
    #[serde(rename = "image")]
    Image,
    #[serde(other)]
    Other,
}

/// Tells `turns` of each file that `shown` names.
fn add_shown(turns: &mut TurnBuilder, shown: &Value) {
    match shown {
        Value::Array(all) => all.iter().for_each(|one| add_shown(turns, one)),
        Value::Object(all) => {
let names_files = |key: &str| SHOWN_FILES.iter().any(|end| key.to_ascii_lowercase().ends_with(end));
            let shown = all.iter().filter(|(key, _)| names_files(key)).flat_map(|(_, one)| one.as_array().map_or(std::slice::from_ref(one), Vec::as_slice));
            shown.filter_map(Value::as_str).for_each(|path| turns.showed_file(path));
            all.values().filter(|one| one.is_array() || one.is_object()).for_each(|one| add_shown(turns, one));
        }
        _ => {}
    }
}

/// How the messages begin that the app writes in the person's place and that have nothing of a
/// file: about commands of its own, to go on.
const OF_THE_APP: &[&str] = &["Caveat: ", "<local-command-", "<command-", "Continue from where you left off"];
/// How it says what it did to a picture, and which file one is that was dropped into a message:
/// `[Image: source: /p/a.png]`, or `[Image source: /p/a.png]`.
const A_PICTURE: [&str; 2] = ["[Image: ", "[Image source: "];
/// How it says what an editor has open or selected, and the file of it.
const IN_AN_EDITOR: &str = "<ide_";

/// How the answer to a call reads that a hook refused, with the hook's reason after it:
/// `PreToolUse:Read hook error: no`.
const REFUSED_BY_A_HOOK: &str = " hook error: ";

/// What a call is about, of the arguments it got.
fn tool_arg(input: &Value) -> Option<&str> {
    ["file_path", "notebook_path", "path", "command", "pattern"].iter().find_map(|key| input.get(key)?.as_str())
}

impl ClaudeContent {
    /// The words of a message, without what an editor says beside them of the open file.
    fn text(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Blocks(blocks) => {
                let words = blocks.iter().filter_map(|b| if let ClaudeBlock::Text { text } = b { Some(text.as_str()) } else { None });
                words.filter(|text| !text.trim_start().starts_with("<ide_")).collect::<Vec<_>>().join("\n")
            }
        }
    }

    fn has_a_hooks_reason(&self) -> bool {
        matches!(self, Self::Blocks(blocks) if blocks.iter().any(|b| matches!(b, ClaudeBlock::ToolResult { content, is_error: true } if content.to_string().contains(REFUSED_BY_A_HOOK))))
    }

    fn has_a_picture(&self) -> bool {
        matches!(self, Self::Blocks(blocks) if blocks.iter().any(|b| matches!(b, ClaudeBlock::Image)))
    }
}

/// `text` without the lines that Claude Code puts around what was pasted.
fn without_paste_marks(text: &str) -> String {
    if !text.contains("<pasted_content") {
        return text.to_string();
    }
    let is_mark = |line: &str| (line.starts_with("<pasted_content") || line.starts_with("</pasted_content")) && line.ends_with('>');
    text.lines().filter(|line| !is_mark(line.trim())).collect::<Vec<_>>().join("\n")
}

/// What the person typed on a line, if they did.
enum Typed {
    Message(String),
    /// A command of the app or the shell, as typed: `/review src`, `!ls`.
    Command(String),
}

impl ClaudeLine {
    fn read(line: &str) -> Option<Self> {
        read_json(line)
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
        let by = self.origin.as_ref().map(|o| o.kind.as_str());
        if by.is_some_and(|by| by != "human") {
            return None;
        }
        let content = queued.as_ref().or(message)?;
        let text = content.text();
        if let Some(name) = inside(&text, "command-name").filter(|_| text.trim_start().starts_with("<command-")) {
            let args = inside(&text, "command-args").unwrap_or_default();
            return Some(Typed::Command(format!("{name} {args}").trim().to_string()));
        }
        if let Some(shell) = inside(&text, "bash-input").filter(|_| text.trim_start().starts_with("<bash-input>")) {
            return Some(Typed::Command(format!("!{shell}")));
        }
        match text.trim().is_empty() {
            true => content.has_a_picture().then(|| Typed::Message(PICTURE.into())),
            false => (by.is_some() || !is_injected(&text)).then(|| Typed::Message(without_paste_marks(&text))),
        }
    }

    /// Adds what came into the chat with this line that no call of a tool and no message shows:
    /// what an editor, a shell line, a hook or a task in the background added, and the text of a
    /// skill, which can have run commands for it.
    fn add_beside(&self, turns: &mut TurnBuilder) {
        if let Some(attached) = &self.attachment {
            let kind = attached.kind.as_deref().unwrap_or_default();
            let says = SAID.iter().filter_map(|key| attached.rest.get(*key)).any(|said| !matches!(said, Value::Null) && said.as_str().is_none_or(|text| !text.trim().is_empty()));
            let is_a_task = kind == "queued_command" && attached.command_mode.as_deref().is_some_and(|mode| mode != "prompt");
            if is_a_task || says && SAID_BY_OTHERS.iter().any(|other| kind.contains(other)) {
                turns.cannot_see(&if kind.contains("hook") { "(a hook)".to_string() } else { format!("({})", kind.replace('_', " ")) });
            }
            add_shown(turns, &attached.rest);
        }
        let Some(content) = self.message.as_ref().filter(|_| self.is("user")).and_then(|m| m.content.as_ref()) else { return };
        if content.has_a_hooks_reason() {
            turns.cannot_see("(a hook)");
        }
        let texts: Vec<&str> = match content {
            ClaudeContent::Text(text) => vec![text],
            ClaudeContent::Blocks(blocks) => blocks.iter().filter_map(|b| if let ClaudeBlock::Text { text } = b { Some(text.trim_start()) } else { None }).collect(),
        };
        if self.is_compact_summary {
            return turns.cannot_see("(a summary of what was before)");
        }
        let is_by_the_app = self.is_meta || self.origin.as_ref().is_some_and(|by| by.kind != "human");
        for text in texts.into_iter().filter(|text| !text.trim().is_empty()) {
            if text.starts_with(IN_AN_EDITOR) {
                match file_in_an_editor(text) {
                    Some(path) => turns.showed_file(path),
                    None => turns.cannot_see("(an editor)"),
                }
            } else if text.starts_with("<bash-") {
                turns.cannot_see(SHELL_LINE);
            } else if text.starts_with("<task-notification>") {
                turns.cannot_see("(a task in the background)");
            } else if A_PICTURE.iter().any(|start| text.starts_with(start)) {
                pictures(text).for_each(|path| turns.showed_file(path));
            } else if is_by_the_app && !OF_THE_APP.iter().any(|start| text.starts_with(start)) {
                turns.cannot_see("(a skill, a hook or another agent)");
            }
        }
    }

    /// Whether the model said this, and not the app in its place (an error, a stopped turn).
    fn is_an_answer(&self) -> bool {
        self.is("assistant") && !self.is_api_error_message && self.message.as_ref().is_some_and(|m| m.model.as_deref() != Some("<synthetic>"))
    }

    /// The line this one follows.
    fn follows(&self) -> Option<&str> {
        let kept = self.compact_metadata.as_ref().and_then(|c| c.preserved_segment.as_ref()?.tail_uuid.as_deref());
        self.parent_uuid.as_deref().or(kept).or(self.logical_parent_uuid.as_deref())
    }

    /// Whether it has what a call gave back.
    fn has_a_result(&self) -> bool {
        let content = self.message.as_ref().filter(|_| self.is("user")).and_then(|m| m.content.as_ref());
        matches!(content, Some(ClaudeContent::Blocks(blocks)) if blocks.iter().any(|b| matches!(b, ClaudeBlock::ToolResult { .. })))
    }

    /// What says the same message of the model on several lines.
    fn message_id(&self) -> Option<&str> {
        self.message.as_ref().filter(|_| self.is("assistant"))?.id.as_deref()
    }
}

/// The turns of the chat as it stands. A file keeps what the person went back from too: each
/// line names the one before it, so the lines that count are those that lead to the last one.
pub(super) fn claude_turns(path: &Path, project: &Path, part: Part) -> std::io::Result<ChatNow> {
    let mut lines = Vec::new();
    let mut has_an_unreadable_call = false;
    each_line(path, part, |line| {
        let read = ClaudeLine::read(line);
        has_an_unreadable_call |= read.is_none() && (line.contains("\"tool_") || line.contains("\"attachment\""));
        lines.extend(read.filter(|l| !l.is_sidechain && (l.uuid.is_some() || l.message.is_some())));
        ControlFlow::Continue(())
    })?;
    let counts = lines_that_count(&lines, part == Part::Whole);
    let mut turns = TurnBuilder::new(ProviderId::Claude, project);
    for (line, _) in lines.into_iter().zip(counts).filter(|(_, counts)| *counts) {
        line.add_beside(&mut turns);
        match line.typed() {
            Some(Typed::Message(text)) => {
                if line.is("attachment") {
                    turns.goes_on();
                }
                turns.prompt(&text);
            }
            Some(Typed::Command(text)) => turns.command(&text),
            None if line.is_an_answer() => add_answer(&mut turns, line),
            None => {}
        }
    }
    if has_an_unreadable_call {
        turns.cannot_see(UNREADABLE);
    }
    if has_agents(&path.with_extension("").join("subagents")) {
        turns.cannot_see("(another agent)");
    }
    Ok(turns.finish())
}

/// Claude Code keeps the chats of the agents that worked for one beside it, also of a skill that the
/// person typed and that ran by itself, which the chat does not say.
fn has_agents(folder: &Path) -> bool {
    std::fs::read_dir(folder).into_iter().flatten().flatten().any(|file| file.file_name().to_string_lossy().ends_with(".jsonl"))
}

fn add_answer(turns: &mut TurnBuilder, line: ClaudeLine) {
    let folder = line.cwd;
    let Some(ClaudeMessage { model, content: Some(ClaudeContent::Blocks(blocks)), .. }) = line.message else { return };
    for block in blocks {
        match block {
            ClaudeBlock::Text { text } => turns.answer(&text, model.as_deref()),
            ClaudeBlock::ToolUse { name, input } => turns.tool(tool_summary(&name, tool_arg(&input)), &Call { name: &name, input: &input, folder: folder.as_deref() }),
            ClaudeBlock::ServerToolUse => turns.cannot_see("(a server's tool)"),
            ClaudeBlock::ToolResult { .. } | ClaudeBlock::Image | ClaudeBlock::Other => {}
        }
    }
}

/// The file of which an editor shows something: `The user opened the file /p/a.rs in the IDE.`
fn file_in_an_editor(text: &str) -> Option<&str> {
    let between = |from: &str, to: &str| text.split_once(from)?.1.split_once(to).map(|(path, _)| path.trim()).filter(|path| !path.is_empty() && !path.contains('\n'));
    match text.starts_with("<ide_opened_file>") {
        true => between("opened the file ", " in the IDE"),
        false => between(" from ", ":\n").filter(|_| text.starts_with("<ide_selection>")),
    }
}

/// The files of the pictures that a text of the app is about, one on each line.
fn pictures(text: &str) -> impl Iterator<Item = &str> {
    let sources = text.lines().filter_map(|line| line.trim().strip_prefix("[Image")?.split_once("source: ")).map(|(_, source)| source.trim_end_matches(']'));
    sources.flat_map(|source| [Some(source), source.split_once(", original ").map(|(path, _)| path)]).flatten()
}

/// Which lines lead to the last message. A line whose parent is not in a file that was read
/// `whole` takes the one before it, so a damaged line costs itself and not everything before it; in
/// the end of a file its parent is further up, and what stands between may be taken back. Calls
/// that ran at once hang beside each other, and so do their results, so every line of a message of
/// the model counts when one does, and so does what its calls gave back and what hooks said of them.
fn lines_that_count(lines: &[ClaudeLine], whole: bool) -> Vec<bool> {
    let at: HashMap<&str, usize> = lines.iter().enumerate().filter_map(|(i, l)| Some((l.uuid.as_deref()?, i))).collect();
    let mut counts = vec![false; lines.len()];
    let mut next = lines.iter().rposition(|l| l.is("user") || l.is("assistant"));
    while let Some(i) = next {
        if std::mem::replace(&mut counts[i], true) {
            break;
        }
        let before = i.checked_sub(1);
        next = match lines[i].follows() {
            Some(parent) => at.get(parent).copied().filter(|p| *p < i).or(before.filter(|_| whole)),
            None if lines[i].uuid.is_none() => before,
            None => None,
        };
    }
    let messages: HashSet<&str> = lines.iter().zip(&counts).filter(|(_, counts)| **counts).filter_map(|(l, _)| l.message_id()).collect();
    for (line, counts) in lines.iter().zip(&mut counts) {
        *counts |= line.message_id().is_some_and(|id| messages.contains(id));
    }
    let mut is_of_a_call = vec![false; lines.len()];
    for (i, line) in lines.iter().enumerate() {
        let Some(parent) = line.parent_uuid.as_deref().and_then(|parent| at.get(parent)).copied().filter(|parent| counts[*parent]) else { continue };
        is_of_a_call[i] = line.has_a_result() || (line.is("attachment") && line.typed().is_none() && (is_of_a_call[parent] || lines[parent].is("assistant")));
        counts[i] |= is_of_a_call[i];
    }
    counts
}

/// How much of a file is looked into for its first message, how much of that also for one that took
/// the place of the first, and how much of the end for the chat's name.
const HEAD: u64 = 4 * 1024 * 1024;
const NEAR: usize = 64 * 1024;
const TAIL: u64 = 256 * 1024;

/// What a list shows of the chat; `None` for one that a program ran (Kael, `claude -p`), which
/// Claude Code's own list leaves out too, for one that no model was asked anything in, and for one
/// of another folder: the names of two folders can come out the same (`my.app`, `my-app`).
pub(super) fn claude_about(path: &Path, is_elsewhere: &dyn Fn(&Path) -> bool) -> Option<About> {
    let (mut name, mut entry, mut folder) = (None, None, None);
    let mut named = |line: &ClaudeLine| {
        name = line.custom_title.clone().map(|t| (true, t)).or_else(|| line.ai_title.clone().map(|t| (false, t)).filter(|_| !matches!(name, Some((true, _))))).or(name.take());
    };
    let (mut first, mut command): (Option<(Option<String>, String)>, _) = (None, None);
    let mut read = 0;
    each_line(path, Part::Start(HEAD), |line| {
        read += line.len();
        let Some(line) = ClaudeLine::read(line) else { return ControlFlow::Continue(()) };
        named(&line);
        entry = entry.take().or_else(|| line.entrypoint.clone());
        folder = folder.take().or_else(|| line.cwd.clone());
        match line.typed() {
            Some(Typed::Message(text)) if first.as_ref().is_none_or(|(before, _)| line.uuid.is_some() && *before == line.parent_uuid) => first = Some((line.parent_uuid, text)),
            Some(Typed::Command(text)) => command = Some((line.parent_uuid, text)),
            None if line.is_an_answer() && first.is_none() => first = command.take(),
            _ => {}
        }
        if first.is_some() && read > NEAR { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    })
    .ok()?;
    let (_, first) = first.filter(|_| !entry.is_some_and(|e| e.starts_with("sdk")) && !folder.is_some_and(|f| is_elsewhere(Path::new(&f))))?;
    each_line(path, Part::End(TAIL), |line| {
        if let Some(line) = Some(line).filter(|line| line.contains("Title\"")).and_then(ClaudeLine::read) {
            named(&line);
        }
        ControlFlow::Continue(())
    })
    .ok()?;
    Some(About { id: path.file_stem()?.to_str()?.to_string(), first, name: name.map(|(_, t)| t) })
}
