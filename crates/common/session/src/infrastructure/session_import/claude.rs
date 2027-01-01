//! Claude Code history files: typed readers for the fields used.

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use super::lines::{each_line, read_json, Part};
use super::calls::starts_an_agent;
use super::turns::{UNREADABLE, inside, is_injected, is_of_person, tool_summary, Call, TurnBuilder, PICTURE};
use super::About;
use kael_backend::ProviderId;
use crate::domain::files_seen::{FilesSeen, ANY_PATH};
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
    /// What the app keeps of a call beside what the model got of it.
    tool_use_result: Option<Value>,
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
    /// editor had open, what a CLAUDE.md takes in, and the command of a hook.
    #[serde(flatten)]
    rest: Value,
}

/// What an attachment calls a file whose text it has.
const SHOWN_FILES: &[&str] = &["path", "filename", "filePath", "file_path", "planFilePath", "uri"];
/// What it calls the text that a hook gave the model.
const SAID_BY_A_HOOK: &[&str] = &["content", "stdout", "stderr", "blockingError"];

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
    ToolUse { #[serde(default)] id: String, name: String, #[serde(default)] input: Value },
    #[serde(rename = "tool_result")]
    ToolResult { #[serde(default)] tool_use_id: String, #[serde(default)] content: Value },
    #[serde(rename = "image")]
    Image,
    #[serde(other)]
    Other,
}

/// Tells `turns` of each file that `shown` names, and of what hooks ran.
fn add_shown(turns: &mut TurnBuilder, shown: &Value) {
    match shown {
        Value::Array(all) => all.iter().for_each(|one| add_shown(turns, one)),
        Value::Object(all) => {
            SHOWN_FILES.iter().filter_map(|key| all.get(*key)?.as_str()).for_each(|path| turns.showed_file(path));
            let says = |value: &Value| value.as_str().is_none_or(|text| !text.trim().is_empty()) && !value.is_null();
            if let Some(command) = all.get("command").and_then(Value::as_str).filter(|_| all.iter().any(|(key, value)| SAID_BY_A_HOOK.contains(&key.as_str()) && says(value))) {
                let said: Vec<&str> = SAID_BY_A_HOOK.iter().filter_map(|key| all.get(*key)?.as_str()).collect();
                turns.ran_beside(command, &said);
            }
            all.values().filter(|one| one.is_array() || one.is_object()).for_each(|one| add_shown(turns, one));
        }
        _ => {}
    }
}

/// The commands that the text of a skill has run for it: `` !`ls` ``, and the lines of a "```!" block.
fn commands_in(text: &str) -> Vec<String> {
    let inline = text.split("!`").skip(1).filter_map(|rest| rest.split_once('`')).map(|(command, _)| command.to_string());
    let blocks = text.split("```!").skip(1).filter_map(|rest| rest.split_once("```")).map(|(command, _)| command.trim().to_string());
    inline.chain(blocks).collect()
}

/// How the text of a skill begins, which says where the skill is.
const SKILL_IS_IN: &str = "Base directory for this skill: ";

/// The commands that a skill or a command file of Claude Code's has run for its text.
fn commands_of_skill(name: &str, project: &Path, home: Option<&Path>) -> Vec<String> {
    let name = name.trim_start_matches('/').replace(':', "/");
    if name.is_empty() || name.split('/').any(|part| part.starts_with('.')) {
        return Vec::new();
    }
    let homes = [Some(project.join(".claude")), home.map(Path::to_path_buf)];
    let files = homes.into_iter().flatten().flat_map(|home| [home.join("commands").join(format!("{name}.md")), home.join("skills").join(&name).join("SKILL.md")]);
    files.filter_map(|file| std::fs::read_to_string(file).ok()).flat_map(|text| commands_in(&text)).collect()
}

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

    /// What came into the chat with this line that no message shows: what an editor or a shell
    /// line added, and the names of pictures.
    fn beside_the_message(&self) -> Vec<&str> {
        let texts: Vec<&str> = match self.message.as_ref().filter(|_| self.is("user")).and_then(|m| m.content.as_ref()) {
            Some(ClaudeContent::Text(text)) => vec![text],
            Some(ClaudeContent::Blocks(blocks)) => blocks.iter().filter_map(|b| if let ClaudeBlock::Text { text } = b { Some(text.as_str()) } else { None }).collect(),
            None => Vec::new(),
        };
        texts.into_iter().filter(|text| is_of_person(text) || ["<ide_", "[Image: "].iter().any(|start| text.trim_start().starts_with(start))).collect()
    }

    /// What the app wrote into the chat itself: the text of a skill, and what a task in the
    /// background says.
    fn written_by_the_app(&self) -> Vec<String> {
        let task = self.attachment.as_ref().filter(|attached| attached.kind.as_deref() == Some("queued_command") && attached.typed().is_none());
        let task = task.and_then(|attached| serde_json::from_value::<ClaudeContent>(attached.prompt.clone()?).ok());
        let is_one = self.is("user") && (self.is_meta || self.origin.as_ref().is_some_and(|by| by.kind != "human"));
        let message = self.message.as_ref().and_then(|m| m.content.as_ref());
        let text = message.map(ClaudeContent::text).filter(|text| is_one || text.trim_start().starts_with("<task-notification>"));
        task.map(|task| task.text()).into_iter().chain(text).filter(|text| !text.is_empty()).collect()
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
    let mut chat = Chat { turns: TurnBuilder::new(ProviderId::Claude, project), agents: HashMap::new(), agents_seen: HashSet::new(), agents_in: Some(path.with_extension("").join("subagents")), project: project.to_path_buf(), home: path.ancestors().find(|a| a.file_name().is_some_and(|name| name == "projects")).and_then(Path::parent).map(Path::to_path_buf) };
    for (line, _) in lines.into_iter().zip(counts).filter(|(_, counts)| *counts) {
        line.beside_the_message().into_iter().for_each(|text| chat.turns.left_out(text));
        line.written_by_the_app().iter().for_each(|text| chat.app_wrote(text));
        chat.files_of(&line);
        match line.typed() {
            Some(Typed::Message(text)) => {
                if line.is("attachment") {
                    chat.turns.goes_on();
                }
                chat.turns.prompt(&text);
            }
            Some(Typed::Command(text)) => {
                chat.turns.command(&text);
                chat.used_skill(text.split_whitespace().next().unwrap_or_default());
            }
            None if line.is_an_answer() => chat.add_answer(line),
            None => {}
        }
    }
    chat.end_agents();
    chat.other_agents();
    if has_an_unreadable_call {
        chat.turns.can_be_any(UNREADABLE);
    }
    Ok(chat.turns.finish())
}

/// A conversation while its lines are read.
struct Chat {
    turns: TurnBuilder,
    /// The calls that had another agent work and have no answer yet, with what it was told.
    agents: HashMap<String, String>,
    /// The chats of agents that were read.
    agents_seen: HashSet<String>,
    /// Where those agents' own chats are.
    agents_in: Option<PathBuf>,
    project: PathBuf,
    /// Claude Code's own folder.
    home: Option<PathBuf>,
}

impl Chat {
    /// Which files the results in `line` are of, and those that the app put beside a message.
    fn files_of(&mut self, line: &ClaudeLine) {
        if let Some(attached) = &line.attachment {
            add_shown(&mut self.turns, &attached.rest);
        }
        let kept = line.tool_use_result.as_ref();
        if let Some(path) = kept.and_then(|kept| kept.pointer("/file/filePath")?.as_str()) {
            self.turns.showed_file(path);
        }
        let Some(ClaudeContent::Blocks(blocks)) = line.message.as_ref().filter(|_| line.is("user")).and_then(|m| m.content.as_ref()) else { return };
        for block in blocks {
            let ClaudeBlock::ToolResult { tool_use_id, content } = block else { continue };
            self.turns.result(Some(tool_use_id), &texts_of(content));
            let agent = kept.and_then(|kept| kept.get("agentId")?.as_str()).filter(|id| super::is_an_id(id));
            if let Some(told) = self.agents.remove(tool_use_id).or_else(|| agent.map(|_| "(another agent worked for it)".to_string())) {
                self.saw_an_agent(agent, &told);
            }
        }
    }

    /// Another agent worked for the chat: what it read is in the chat it had, where that is there.
    fn saw_an_agent(&mut self, agent: Option<&str>, told: &str) {
        self.agents_seen.extend(agent.map(String::from));
        let files = agent.zip(self.agents_in.as_ref()).and_then(|(id, dir)| files_of_agent(&dir.join(format!("agent-{id}.jsonl"))));
        self.turns.saw(&files.unwrap_or_else(|| {
            let mut any = FilesSeen::default();
            any.cannot_tell(ANY_PATH, told);
            any
        }));
    }

    /// Claude Code keeps the chats of agents that no call of this one names: of a skill that the
    /// person typed and that ran by itself.
    fn other_agents(&mut self) {
        let files = self.agents_in.as_ref().and_then(|dir| std::fs::read_dir(dir).ok());
        let ids: Vec<String> = files.into_iter().flatten().flatten().filter_map(|file| Some(file.file_name().to_str()?.strip_prefix("agent-")?.strip_suffix(".jsonl")?.to_string())).collect();
        for id in ids.iter().filter(|id| !self.agents_seen.contains(*id)).cloned().collect::<Vec<_>>() {
            self.saw_an_agent(Some(&id), "(another agent worked for it)");
        }
    }

    /// The app put `text` into the chat.
    fn app_wrote(&mut self, text: &str) {
        self.turns.shown_text(&text.replace("<event>", "\n").replace("</event>", "\n"));
        let Some(folder) = text.lines().find_map(|line| line.strip_prefix(SKILL_IS_IN)) else { return };
        match std::fs::read_to_string(Path::new(folder.trim()).join("SKILL.md")) {
            Ok(text) => commands_in(&text).iter().for_each(|command| self.turns.ran_beside(command, &[])),
            Err(_) => self.turns.can_be_any("(a skill whose file is gone)"),
        }
    }

    fn used_skill(&mut self, name: &str) {
        for command in commands_of_skill(name, &self.project, self.home.as_deref()) {
            self.turns.ran_beside(&command, &[]);
        }
    }

    fn end_agents(&mut self) {
        let left: Vec<String> = self.agents.drain().map(|(_, told)| told).collect();
        left.iter().for_each(|told| self.saw_an_agent(None, told));
    }

    fn add_answer(&mut self, line: ClaudeLine) {
        let folder = line.cwd;
        let Some(ClaudeMessage { model, content: Some(ClaudeContent::Blocks(blocks)), .. }) = line.message else { return };
        for block in blocks {
            match block {
                ClaudeBlock::Text { text } => self.turns.answer(&text, model.as_deref()),
                ClaudeBlock::ToolUse { id, name, input } => {
                    self.turns.tool(tool_summary(&name, tool_arg(&input)), &Call { id: Some(&id), input: &input, folder: folder.as_deref() });
                    if let Some(skill) = input.get("skill").and_then(Value::as_str) {
                        self.used_skill(skill);
                    }
                    if starts_an_agent(&name, &input) {
                        let told = ["description", "prompt"].iter().find_map(|key| input.get(key)?.as_str()).unwrap_or_default();
                        self.agents.insert(id, format!("{name}: {told}"));
                    }
                }
                ClaudeBlock::ToolResult { .. } | ClaudeBlock::Image | ClaudeBlock::Other => {}
            }
        }
    }
}

/// The files that the agent whose chat is at `path` had to do with.
fn files_of_agent(path: &Path) -> Option<FilesSeen> {
    let mut chat = Chat { turns: TurnBuilder::new(ProviderId::Claude, Path::new("")), agents: HashMap::new(), agents_seen: HashSet::new(), agents_in: None, project: PathBuf::new(), home: None };
    each_line(path, Part::Whole, |line| {
        if let Some(line) = ClaudeLine::read(line) {
            chat.files_of(&line);
            if line.is("assistant") {
                chat.add_answer(line);
            }
        }
        ControlFlow::Continue(())
    })
    .ok()?;
    chat.end_agents();
    Some(chat.turns.finish().files)
}

/// The texts of what a tool gave back.
fn texts_of(result: &Value) -> Vec<&str> {
    match result {
        Value::String(text) => vec![text],
        Value::Array(parts) => parts.iter().filter_map(|part| part.get("text")?.as_str()).collect(),
        _ => Vec::new(),
    }
}

/// Which lines lead to the last message. A line whose parent is not in a file that was read
/// `whole` takes the one before it, so a damaged line costs itself and not everything before it; in
/// the end of a file its parent is further up, and what stands between may be taken back. Calls
/// that ran at once hang beside each other, and so do their results, so every line of a message of
/// the model counts when one does, and so does what its calls gave back.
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
    let mut hangs_off_a_result = vec![false; lines.len()];
    for (i, line) in lines.iter().enumerate() {
        let Some(parent) = line.parent_uuid.as_deref().and_then(|parent| at.get(parent)).copied().filter(|parent| counts[*parent]) else { continue };
        hangs_off_a_result[i] = line.has_a_result() || (line.is("attachment") && line.typed().is_none() && hangs_off_a_result[parent]);
        counts[i] |= hangs_off_a_result[i];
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
