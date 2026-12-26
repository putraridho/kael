//! Codex rollout files: finding them, the project they belong to, and their turns.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::lines::{each_line, Part};
use super::turns::{is_injected, tool_summary, TurnBuilder};
use super::About;
use kael_backend::ProviderId;
use crate::domain::turn_record::TurnRecord;

/// `sessions/YYYY/MM/DD/rollout-*.jsonl`, found without knowing the date folders.
pub(super) fn codex_rollouts(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                pending.push(path);
            } else if path.extension().is_some_and(|x| x == "jsonl") {
                out.push(path);
            }
        }
    }
    out
}

/// The first line of a rollout: whose thread it is.
#[derive(Deserialize)]
pub(super) struct Meta {
    pub(super) id: Option<String>,
    pub(super) cwd: Option<String>,
    originator: Option<String>,
    source: Option<Started>,
    history_base: Option<HistoryBase>,
}

/// How a thread was started: a word (`cli`, `vscode`, `exec`), or what a sub-agent's says.
#[derive(Deserialize)]
#[serde(untagged)]
enum Started {
    By(String),
    ByAnotherThread(serde::de::IgnoredAny),
}

/// A copied thread holds only what came after the copy: the rest is in the thread it was made of,
/// up to this byte.
#[derive(Deserialize)]
struct HistoryBase {
    thread_id: String,
    end_byte_offset: u64,
}

impl Meta {
    pub(super) fn read(path: &Path) -> Option<Self> {
        #[derive(Deserialize)]
        struct First {
            payload: Meta,
        }
        let mut meta = None;
        each_line(path, Part::Whole, |line| {
            meta = serde_json::from_str::<First>(line).ok().map(|first| first.payload);
            ControlFlow::Break(())
        })
        .ok()?;
        meta
    }

    /// One that a program ran (Kael, `codex exec`) or another thread started: Codex's own list
    /// leaves those out too.
    fn is_a_programs(&self) -> bool {
        matches!(self.originator.as_deref(), Some("kael" | "codex_exec")) || match &self.source {
            Some(Started::By(word)) => word == "exec",
            Some(Started::ByAnotherThread(_)) => true,
            None => false,
        }
    }
}

#[derive(Deserialize)]
struct CodexLine {
    payload: Option<CodexPayload>,
}

#[derive(Deserialize)]
struct CodexPayload {
    #[serde(rename = "type")]
    kind: Option<String>,
    role: Option<String>,
    content: Option<Vec<CodexPart>>,
    name: Option<String>,
    arguments: Option<String>,
    /// What a tool that takes text got: the patch of an `apply_patch` call.
    input: Option<String>,
    /// How many turns the person took back.
    num_turns: Option<usize>,
    #[serde(rename = "internal_chat_message_metadata_passthrough")]
    about: Option<AboutMessage>,
    model: Option<String>,
}

#[derive(Deserialize)]
struct AboutMessage {
    /// `user.text` for what a person typed, `environments.environment_context` and the like for
    /// what Codex adds. Older versions leave it out.
    content_item_kinds: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct CodexPart {
    text: Option<String>,
}

#[derive(Deserialize)]
struct CodexArguments {
    command: Option<CodexCommand>,
    cmd: Option<String>,
    input: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CodexCommand {
    Line(String),
    Argv(Vec<String>),
}

fn patched_file(patch: &str) -> Option<&str> {
    patch.lines().find_map(|l| ["*** Update File: ", "*** Add File: ", "*** Delete File: "].iter().find_map(|p| l.strip_prefix(p)))
}

impl CodexPayload {
    fn read(line: &str) -> Option<Self> {
        serde_json::from_str::<CodexLine>(line).ok()?.payload
    }

    fn text(&self) -> String {
        self.content.iter().flatten().filter_map(|p| p.text.as_deref()).collect::<Vec<_>>().join("\n")
    }

    /// What the person typed, when this is a message of theirs.
    fn typed(&self) -> Option<String> {
        if self.kind.as_deref() != Some("message") || self.role.as_deref() != Some("user") {
            return None;
        }
        let text = self.text();
        let theirs = match self.about.as_ref().and_then(|a| a.content_item_kinds.as_ref()).filter(|kinds| !kinds.is_empty()) {
            Some(kinds) => kinds.iter().any(|k| k.starts_with("user.")) && !text.trim().is_empty(),
            None => !is_injected(&text) && !text.starts_with("# AGENTS.md instructions"),
        };
        theirs.then_some(text)
    }

    /// `bash ls -la` for a shell call, `apply_patch src/a.rs` for a patch, else the name.
    fn tool_summary(&self) -> Option<String> {
        let name = self.name.as_deref()?;
        let args: Option<CodexArguments> = self.arguments.as_deref().and_then(|a| serde_json::from_str(a).ok());
        if let Some(patch) = self.input.as_deref().or(args.as_ref().and_then(|a| a.input.as_deref())) {
            let file = patched_file(patch);
            return Some(if file.is_some() || name == "apply_patch" { tool_summary("apply_patch", file) } else { tool_summary(name, Some(patch)) });
        }
        let Some(args) = args else { return Some(tool_summary(name, None)) };
        match (args.command, args.cmd) {
            (Some(CodexCommand::Line(c)), _) | (None, Some(c)) => Some(tool_summary("bash", Some(&c))),
            (Some(CodexCommand::Argv(argv)), _) => Some(tool_summary("bash", argv.last().map(String::as_str))),
            (None, None) => Some(tool_summary(name, None)),
        }
    }
}

/// Copies of copies that are followed; more would be a loop.
const MOST_COPIES: usize = 16;

/// The turns of a rollout, after those of the thread it is a copy of; an error when that one is
/// gone, since Codex can't go on with the copy then either.
pub(super) fn codex_turns(path: &Path, part: Part) -> std::io::Result<Vec<TurnRecord>> {
    let mut files = vec![(path.to_path_buf(), part)];
    if part == Part::Whole {
        let mut base = Meta::read(path).and_then(|m| m.history_base);
        while let Some(from) = base.take() {
            let original = rollout_of(path, &from.thread_id).filter(|_| files.len() < MOST_COPIES);
            let original = original.ok_or_else(|| std::io::Error::other("the chat it is a copy of is gone, and its beginning with it"))?;
            base = Meta::read(&original).and_then(|m| m.history_base);
            files.push((original, Part::Start(from.end_byte_offset)));
        }
    }
    let mut turns = TurnBuilder::new(ProviderId::Codex);
    let mut model = String::new();
    for (file, part) in files.into_iter().rev() {
        each_line(&file, part, |line| {
            if let Some(payload) = CodexPayload::read(line) {
                add(&mut turns, &mut model, &payload);
            }
            ControlFlow::Continue(())
        })?;
    }
    Ok(turns.finish())
}

fn add(turns: &mut TurnBuilder, model: &mut String, payload: &CodexPayload) {
    if let Some(typed) = payload.typed() {
        return turns.prompt(&typed);
    }
    match (payload.kind.as_deref(), payload.role.as_deref()) {
        (Some("message"), Some("assistant")) => turns.answer(&payload.text(), Some(model)),
        (Some("function_call" | "custom_tool_call" | "local_shell_call"), _) => {
            if let Some(summary) = payload.tool_summary() {
                turns.tool(summary);
            }
        }
        (Some("thread_rolled_back"), _) => turns.take_back(payload.num_turns.unwrap_or(0)),
        (None, None) => *model = payload.model.clone().unwrap_or(std::mem::take(model)),
        _ => {}
    }
}

/// The rollout of thread `id` in the same home as `path`, also when it was archived.
fn rollout_of(path: &Path, id: &str) -> Option<PathBuf> {
    let home = path.ancestors().find(|a| a.file_name().is_some_and(|n| n == "sessions"))?.parent()?;
    let end = format!("-{id}.jsonl");
    ["sessions", "archived_sessions"].iter().flat_map(|folder| codex_rollouts(&home.join(folder))).find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(&end)))
}

/// The names given in Codex, by thread: the last one of each counts.
pub(super) fn codex_names(home: &Path) -> HashMap<String, String> {
    #[derive(Deserialize)]
    struct Named {
        id: String,
        thread_name: String,
    }
    let mut names = HashMap::new();
    let _ = each_line(&home.join("session_index.jsonl"), Part::Whole, |line| {
        if let Ok(Named { id, thread_name }) = serde_json::from_str(line) {
            names.insert(id, thread_name);
        }
        ControlFlow::Continue(())
    });
    names
}

/// How much of a file is looked into for its first message.
const HEAD: u64 = 4 * 1024 * 1024;

/// What a list shows of the chat; `None` for one that a program ran, one without a message, and a
/// copy that nothing was sent to yet.
pub(super) fn codex_about(path: &Path, meta: Meta, names: &HashMap<String, String>) -> Option<About> {
    if meta.is_a_programs() {
        return None;
    }
    let mut first = None;
    each_line(path, Part::Start(HEAD), |line| {
        first = CodexPayload::read(line).and_then(|p| p.typed());
        if first.is_some() { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    })
    .ok()?;
    let id = meta.id?;
    Some(About { name: names.get(&id).cloned(), id, first: first? })
}
