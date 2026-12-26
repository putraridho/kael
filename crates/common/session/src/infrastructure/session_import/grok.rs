//! Grok Build's saved chats: `sessions/<folder it ran in, percent-encoded>/<id>/`, with what a
//! list shows in `summary.json` and the conversation in `updates.jsonl` (checked against grok
//! 1.0.116 on 2026-12-26).

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::lines::{each_line, Part};
use super::turns::{is_injected, tool_summary, TurnBuilder};
use super::{About, KAELS_NOTE};
use kael_backend::ProviderId;
use crate::domain::turn_record::TurnRecord;

/// The file of a chat's folder that has the conversation.
pub(super) const CONVERSATION: &str = "updates.jsonl";
/// The file in a group's folder that names the real one when its path was too long for a name.
const FOLDER_FILE: &str = ".cwd";

/// The chats of the project whose key is `project`: a folder each.
pub(super) fn grok_chats(sessions: &Path, is_project: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let folders = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>();
    folders(sessions).into_iter().filter(|group| folder_of(group).is_some_and(|f| is_project(&f))).flat_map(|group| folders(&group)).collect()
}

fn folder_of(group: &Path) -> Option<PathBuf> {
    if let Ok(named) = std::fs::read_to_string(group.join(FOLDER_FILE)) {
        return Some(PathBuf::from(named.trim_end_matches(['\n', '\r'])));
    }
    percent_decoded(group.file_name()?.to_str()?).map(PathBuf::from)
}

fn percent_decoded(name: &str) -> Option<String> {
    let mut out = Vec::with_capacity(name.len());
    let mut bytes = name.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hex = [bytes.next()?, bytes.next()?];
        out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
    }
    String::from_utf8(out).ok()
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
}

#[derive(Deserialize)]
struct Update {
    #[serde(rename = "sessionUpdate")]
    kind: String,
    content: Option<Content>,
    title: Option<String>,
    target_prompt_index: Option<usize>,
    #[serde(rename = "_meta")]
    meta: Option<AboutUpdate>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text { text: String },
    Other(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
struct AboutUpdate {
    #[serde(rename = "modelId")]
    model: Option<String>,
    /// Which message of the person it belongs to, from 0.
    #[serde(rename = "promptIndex")]
    prompt: Option<usize>,
}

impl Update {
    fn read(line: &str) -> Option<Self> {
        serde_json::from_str::<Line>(line).ok()?.params?.update
    }

    fn text(&self) -> &str {
        if let Some(Content::Text { text }) = &self.content { text } else { "" }
    }
}

/// Messages come in pieces: those of one kind that follow each other are one message.
#[derive(Default)]
struct Pieces {
    of_person: bool,
    /// Which message of the person it is, where Grok says so.
    number: Option<usize>,
    text: String,
    model: Option<String>,
}

impl Pieces {
    fn flush(&mut self, turns: &mut TurnBuilder) {
        let text = std::mem::take(&mut self.text);
        if !self.of_person {
            turns.answer(&text, self.model.as_deref());
        } else if !is_injected(&text) {
            match self.number {
                Some(number) => turns.prompt_numbered(number, &text),
                None => turns.prompt(&text),
            }
        }
    }
}

pub(super) fn grok_turns(chat: &Path, part: Part) -> std::io::Result<Vec<TurnRecord>> {
    let mut turns = TurnBuilder::new(ProviderId::Grok);
    let mut pieces = Pieces::default();
    each_line(&chat.join(CONVERSATION), part, |line| {
        let Some(update) = Update::read(line) else { return ControlFlow::Continue(()) };
        match update.kind.as_str() {
            kind @ ("user_message_chunk" | "agent_message_chunk") => {
                let of_person = kind == "user_message_chunk";
                let number = update.meta.as_ref().and_then(|m| m.prompt);
                if pieces.of_person != of_person || (of_person && pieces.number != number) {
                    pieces.flush(&mut turns);
                    (pieces.of_person, pieces.number) = (of_person, number);
                }
                if let Some(model) = update.meta.as_ref().and_then(|m| m.model.clone()) {
                    pieces.model = Some(model);
                }
                pieces.text.push_str(update.text());
            }
            kind @ ("tool_call" | "turn_completed" | "rewind_marker") => {
                pieces.flush(&mut turns);
                match kind {
                    "tool_call" => turns.tool(tool_summary(update.title.as_deref().unwrap_or("tool"), None)),
                    "rewind_marker" => turns.back_to(update.target_prompt_index.unwrap_or(usize::MAX)),
                    _ => {}
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })?;
    pieces.flush(&mut turns);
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
    if copy.is_some() && grok_turns(chat, Part::End(HEAD)).ok()?.iter().any(|turn| turn.prompt.contains(KAELS_NOTE)) {
        return None;
    }
    let first = grok_turns(chat, Part::Start(HEAD)).ok()?.into_iter().next()?.prompt;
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
