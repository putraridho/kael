//! Grok Build's saved chats: `sessions/<folder it ran in, percent-encoded>/<id>/`, with what a
//! list shows in `summary.json` and the conversation in `updates.jsonl` (checked against grok
//! 1.0.116 on 2026-12-26).

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use super::lines::{each_line, read_json, Part};
use super::calls::starts_an_agent;
use super::turns::{UNREADABLE, is_injected, is_of_person, tool_summary, Call, TurnBuilder, FILE, PICTURE};
use super::{has_kaels_note, is_an_id, About};
use kael_backend::ProviderId;
use crate::domain::own_chat::ChatNow;
use crate::domain::shell_words::percent_decoded;

/// The file of a chat's folder that has the conversation.
pub(super) const CONVERSATION: &str = "updates.jsonl";
/// The file in a group's folder that names the real one when its path was too long for a name.
const FOLDER_FILE: &str = ".cwd";

/// The chats of the project whose key is `project`: a folder each.
pub(super) fn grok_chats(sessions: &Path, is_project: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let folders = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>();
    folders(sessions).into_iter().filter(|group| folder_of(group).is_some_and(|f| is_project(&f))).flat_map(|group| folders(&group)).collect()
}

/// The folder that Grok knows `chat` by, written as Grok wrote it: a link stays one.
pub(super) fn started_in(chat: &Path) -> Option<PathBuf> {
    folder_of(chat.parent()?)
}

fn folder_of(group: &Path) -> Option<PathBuf> {
    if let Ok(named) = std::fs::read_to_string(group.join(FOLDER_FILE)) {
        return Some(PathBuf::from(named.trim_end_matches(['\n', '\r'])));
    }
    percent_decoded(group.file_name()?.to_str()?).map(PathBuf::from)
}

#[derive(Deserialize)]
struct Summary {
    session_kind: Option<String>,
    generated_title: Option<String>,
    session_summary: Option<String>,
    forked_at: Option<String>,
    last_active_at: Option<String>,
}

impl Summary {
    /// A copy that nothing was sent to yet, which is what is left of a message that was stopped.
    /// The times are all written alike, so they compare as text.
    fn is_an_unused_copy(&self) -> bool {
        self.forked_at.as_ref().zip(self.last_active_at.as_ref()).is_some_and(|(copied, used)| used <= copied)
    }
}

#[derive(Deserialize)]
struct Line {
    params: Option<Params>,
}

#[derive(Deserialize)]
struct Params {
    update: Option<Update>,
    #[serde(rename = "_meta")]
    meta: Option<Sent>,
}

#[derive(Deserialize)]
struct Sent {
    #[serde(rename = "agentTimestampMs")]
    at: Option<u64>,
}

#[derive(Deserialize)]
struct Update {
    #[serde(rename = "sessionUpdate")]
    kind: String,
    content: Option<Content>,
    title: Option<String>,
    #[serde(rename = "toolCallId")]
    call: Option<String>,
    #[serde(rename = "rawInput")]
    input: Option<Value>,
    #[serde(rename = "rawOutput")]
    output: Option<Value>,
    status: Option<String>,
    /// The files that a call is about.
    #[serde(default)]
    locations: Vec<Location>,
    target_prompt_index: Option<usize>,
    /// The chat of an agent that worked for this one.
    child_session_id: Option<String>,
    /// What a task in the background printed.
    task_snapshot: Option<Value>,
    #[serde(rename = "_meta")]
    meta: Option<AboutUpdate>,
}

#[derive(Deserialize)]
struct Location {
    path: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text {
        text: String,
        #[serde(rename = "_meta")]
        meta: Option<AboutText>,
    },
    /// A file that an editor put beside the words.
    File { resource: Link },
    Attached {
        #[serde(rename = "mimeType")]
        kind: String,
        uri: Option<String>,
    },
    Link(Link),
    /// What a tool gave back.
    Parts(Vec<Value>),
    Other(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
struct Link {
    uri: String,
}

impl Content {
    /// What stands for it in a message without words.
    fn placeholder(&self) -> Option<&'static str> {
        match self {
            Self::Attached { kind, .. } if kind.starts_with("image/") => Some(PICTURE),
            Self::Attached { .. } | Self::File { .. } | Self::Link(_) => Some(FILE),
            Self::Text { .. } | Self::Parts(_) | Self::Other(_) => None,
        }
    }

    /// Where what is no text is from.
    fn from(&self) -> Option<&str> {
        match self {
            Self::File { resource: link } | Self::Link(link) => Some(&link.uri),
            Self::Attached { uri, .. } => uri.as_deref(),
            Self::Text { .. } | Self::Parts(_) | Self::Other(_) => None,
        }
    }
}

#[derive(Deserialize)]
struct AboutText {
    /// The person ran it themselves (`!ls`).
    bash_command: Option<String>,
}

#[derive(Deserialize)]
struct AboutUpdate {
    #[serde(rename = "modelId")]
    model: Option<String>,
    /// Which message of the person it belongs to, from 0.
    #[serde(rename = "promptIndex")]
    prompt: Option<usize>,
    /// Grok wrote it itself, to have the model go on.
    #[serde(rename = "syntheticPrompt", default)]
    of_grok: bool,
    #[serde(rename = "hideFromScrollback", default)]
    hidden: bool,
}

impl Update {
    fn read(line: &str) -> Option<(Self, Option<u64>)> {
        let params = read_json::<Line>(line)?.params?;
        Some((params.update?, params.meta.and_then(|m| m.at)))
    }

    fn text(&self) -> String {
        match &self.content {
            Some(Content::Text { meta: Some(AboutText { bash_command: Some(command) }), .. }) => format!("!{command}"),
            Some(Content::Text { text, .. }) => text.clone(),
            _ => String::new(),
        }
    }

    /// The texts that a tool gave back. Before it is done, its call has only words about it.
    fn results(&self) -> Vec<String> {
        let mut texts = Vec::new();
        if self.input.is_some() && self.output.is_none() && !self.status.as_deref().is_some_and(|status| matches!(status, "completed" | "failed")) {
            return texts;
        }
        if let Some(Content::Parts(parts)) = &self.content {
            parts.iter().for_each(|part| add_texts(part, &mut texts));
        }
        self.output.iter().for_each(|output| add_texts(output, &mut texts));
        texts
    }

    /// Tells `turns` which files the call had to do with, beside what it was called with, and
    /// `agents` when it starts one.
    fn add_files(&self, turns: &mut TurnBuilder, agents: &mut Agents) {
        self.locations.iter().for_each(|file| turns.showed_file(&file.path));
        let ran = self.output.as_ref().and_then(|output| Some(serde_json::json!({ "command": output.get("command")?, "cwd": output.get("current_dir")? })));
        if let Some(input) = &ran {
            turns.got(&Call { id: self.call.as_deref(), input, folder: None });
        }
        let results = self.results();
        if !results.is_empty() {
            turns.result(self.call.as_deref(), &results);
        }
        let title = self.title.as_deref().unwrap_or_default();
        if self.input.as_ref().is_some_and(|input| starts_an_agent(title, input)) {
            agents.asked_for = Some(title.to_string());
        }
    }

    fn tool_summary(&self) -> String {
        let title = self.title.as_deref().unwrap_or("tool");
        let arg = self.input.as_ref().and_then(|input| ["command", "path", "file_path", "target_file"].iter().find_map(|key| input.get(key)?.as_str()));
        tool_summary(title, arg.filter(|_| !title.trim().contains(' ')))
    }
}

/// Grok writes what a program printed as a list of its bytes.
fn add_texts(value: &Value, texts: &mut Vec<String>) {
    let printed = |all: &[Value]| all.iter().map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok())).collect::<Option<Vec<u8>>>();
    match value {
        Value::String(text) => texts.push(text.clone()),
        Value::Array(all) => match printed(all) {
            Some(bytes) => texts.push(String::from_utf8_lossy(&bytes).into_owned()),
            None => all.iter().for_each(|one| add_texts(one, texts)),
        },
        Value::Object(all) => all.values().for_each(|one| add_texts(one, texts)),
        _ => {}
    }
}

/// The other agents that work for a chat. Each has a chat of its own, which says what it read.
struct Agents {
    /// Where the chats of every folder are.
    sessions: Option<PathBuf>,
    /// A call that starts one, until Grok says which.
    asked_for: Option<String>,
    /// Those that are not done yet.
    at_work: Vec<String>,
    /// How many chats this one is inside of.
    depth: usize,
}

/// An agent of an agent of an agent is followed, and no further.
const DEEPEST: usize = 4;

impl Agents {
    fn began(&mut self, id: &str) {
        self.asked_for = None;
        self.at_work.push(id.to_string());
    }

    fn ended(&mut self, id: &str, turns: &mut TurnBuilder) {
        self.asked_for = None;
        self.at_work.retain(|one| one != id);
        let chats = self.sessions.iter().filter(|_| is_an_id(id) && self.depth < DEEPEST).flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten()).map(|group| group.path().join(id));
        let chat = chats.filter(|chat| chat.join(CONVERSATION).is_file()).find_map(|chat| read(&chat, Path::new(""), Part::Whole, false, self.depth + 1).ok());
        match chat {
            Some(chat) => turns.saw(&chat.files),
            None => turns.can_be_any("(another agent worked for it)"),
        }
    }

    /// The model is done for now: what is known of its agents is all there is.
    fn rest(&mut self, turns: &mut TurnBuilder) {
        for id in std::mem::take(&mut self.at_work) {
            self.ended(&id, turns);
        }
        if let Some(call) = self.asked_for.take() {
            turns.can_be_any(&call);
        }
    }
}

/// Messages come in pieces: those of one kind that follow each other are one message.
#[derive(Default)]
struct Pieces {
    of_person: bool,
    of_grok: bool,
    /// Which message of the person it is, where Grok says so, and when it was sent: one that was
    /// taken back before an answer came gives its number to the next.
    number: Option<usize>,
    at: Option<u64>,
    placeholder: Option<&'static str>,
    /// Where the pictures and files in it are from.
    files: Vec<String>,
    /// The person ran it in the shell; Grok does not number those.
    of_shell: bool,
    text: String,
    model: Option<String>,
}

impl Pieces {
    fn flush(&mut self, turns: &mut TurnBuilder) {
        let mut text = std::mem::take(&mut self.text);
        if let Some(placeholder) = self.placeholder.take().filter(|_| text.trim().is_empty()) {
            text = placeholder.into();
        }
        if !self.of_person {
            turns.answer(&text, self.model.as_deref());
        } else if is_of_person(&text) {
            turns.left_out(&text);
        } else if !self.of_grok && !is_injected(&text) {
            match self.number {
                Some(number) => turns.prompt_numbered(number, &text),
                None if self.of_shell => turns.prompt_beside(&text),
                None => turns.prompt(&text),
            }
        }
        self.files.drain(..).for_each(|file| turns.left_out(&file));
    }
}

pub(super) fn grok_turns(chat: &Path, project: &Path, part: Part) -> std::io::Result<ChatNow> {
    read(chat, project, part, false, 0)
}

/// The turns of a part of the chat, or of its beginning up to the first one.
fn read(chat: &Path, project: &Path, part: Part, first_only: bool, depth: usize) -> std::io::Result<ChatNow> {
    let mut turns = TurnBuilder::new(ProviderId::Grok, project);
    let folder = started_in(chat).map(|folder| folder.to_string_lossy().into_owned());
    let mut pieces = Pieces::default();
    let mut calls: HashMap<String, usize> = HashMap::new();
    let mut agents = Agents { sessions: chat.parent().and_then(Path::parent).map(Path::to_path_buf), asked_for: None, at_work: Vec::new(), depth };
    each_line(&chat.join(CONVERSATION), part, |line| {
        let Some((update, at)) = Update::read(line) else {
            if line.contains("\"tool_call") {
                turns.can_be_any(UNREADABLE);
            }
            return ControlFlow::Continue(());
        };
        match update.kind.as_str() {
            kind @ ("user_message_chunk" | "agent_message_chunk") => {
                let of_person = kind == "user_message_chunk";
                let number = update.meta.as_ref().and_then(|m| m.prompt);
                if pieces.of_person != of_person || (of_person && (pieces.number, pieces.at) != (number, at)) {
                    pieces.flush(&mut turns);
                    (pieces.of_person, pieces.number, pieces.at) = (of_person, number, at);
                    pieces.of_shell = matches!(&update.content, Some(Content::Text { meta: Some(AboutText { bash_command: Some(_) }), .. }));
                    pieces.of_grok = update.meta.as_ref().is_some_and(|m| m.of_grok || m.hidden);
                }
                pieces.placeholder = pieces.placeholder.or(update.content.as_ref().and_then(Content::placeholder));
                pieces.files.extend(update.content.as_ref().and_then(Content::from).map(String::from));
                if let Some(model) = update.meta.as_ref().and_then(|m| m.model.clone()) {
                    pieces.model = Some(model);
                }
                let text = update.text();
                if of_person && !(pieces.text.is_empty() || text.is_empty() || pieces.text.ends_with(char::is_whitespace) || text.starts_with(char::is_whitespace)) {
                    pieces.text.push(' ');
                }
                pieces.text.push_str(&text);
            }
            kind @ ("tool_call" | "turn_completed" | "rewind_marker") => {
                pieces.flush(&mut turns);
                match kind {
                    "tool_call" => {
                        let at = turns.tool(update.tool_summary(), &Call { id: update.call.as_deref(), input: update.input.as_ref().unwrap_or(&Value::Null), folder: folder.as_deref() });
                        update.add_files(&mut turns, &mut agents);
                        if let Some(id) = update.call {
                            calls.insert(id, at);
                        }
                    }
                    "turn_completed" if !first_only => {
                        agents.rest(&mut turns);
                        calls.clear();
                    }
                    "rewind_marker" => turns.back_to(update.target_prompt_index.unwrap_or(usize::MAX)),
                    _ => calls.clear(),
                }
            }
            "tool_call_update" => {
                if let Some((at, input)) = update.call.as_ref().and_then(|id| calls.get(id)).zip(update.input.as_ref()).filter(|_| update.title.is_some()) {
                    turns.rename_tool(*at, update.tool_summary(), &Call { id: update.call.as_deref(), input, folder: folder.as_deref() });
                }
                update.add_files(&mut turns, &mut agents);
            }
            "subagent_spawned" => update.child_session_id.iter().for_each(|id| agents.began(id)),
            "subagent_finished" if !first_only => update.child_session_id.iter().for_each(|id| agents.ended(id, &mut turns)),
            "task_completed" => {
                if let Some(task) = &update.task_snapshot {
                    let mut printed = Vec::new();
                    task.get("output").into_iter().for_each(|output| add_texts(output, &mut printed));
                    let folder = ["cwd", "current_dir"].iter().find_map(|key| task.get(*key)?.as_str()).or(folder.as_deref());
                    turns.ran_inside(&serde_json::json!({ "command": task.get("command") }), folder, &printed.join("\n"));
                }
            }
            _ => {}
        }
        if first_only && turns.has_one() { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    })?;
    pieces.flush(&mut turns);
    if !first_only {
        agents.rest(&mut turns);
    }
    Ok(turns.finish())
}

/// How much of a conversation is looked into for its first message, and at its end for a note.
const HEAD: u64 = 1024 * 1024;

/// What a list shows of the chat; `None` for one that a program or another chat ran, a
/// copy of Kael's or an unused one, and one without a message.
pub(super) fn grok_about(chat: &Path) -> Option<About> {
    let summary: Summary = serde_json::from_str(&std::fs::read_to_string(chat.join("summary.json")).ok()?).ok()?;
    let copy = summary.session_kind.as_deref();
    if copy.is_some_and(|kind| kind != "fork") || summary.is_an_unused_copy() {
        return None;
    }
    if copy.is_some() && grok_turns(chat, Path::new(""), Part::End(HEAD)).ok()?.turns.iter().any(|turn| has_kaels_note(&turn.prompt)) {
        return None;
    }
    let first = read(chat, Path::new(""), Part::Start(HEAD), true, 0).ok()?.turns.into_iter().next()?.prompt;
    let name = [summary.generated_title, summary.session_summary].into_iter().flatten().find(|t| !t.trim().is_empty());
    Some(About { id: chat.file_name()?.to_str()?.to_string(), first, name })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_name_reads_back_as_the_path_it_was_made_of() {
        assert_eq!(percent_decoded("%2Fhome%2Fme%2Fmy%20app").as_deref(), Some("/home/me/my app"));
        assert_eq!(percent_decoded("caf%C3%A9").as_deref(), Some("café"));
        assert_eq!(percent_decoded("50%"), None);
    }
}
