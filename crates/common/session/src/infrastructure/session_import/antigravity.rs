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
use super::calls::starts_an_agent;
use super::turns::{UNREADABLE, inside, is_injected, plain, tool_summary, Call, TurnBuilder, PICTURE};
use super::{has_kaels_note, is_an_id, modified_ms, About};
use kael_backend::ProviderId;
use kael_shared::domain::utc::parse_utc;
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
    timestamp: Option<Value>,
}

/// A time in ms since 1970, however it is written: Google does not say, so one that can't be read
/// is no reason to lose a chat.
fn time(at: &Value) -> Option<u64> {
    let number = at.as_f64().or_else(|| at.as_str()?.parse().ok()).filter(|n| *n > 0.0 && n.is_finite());
    match number {
        Some(seconds) if seconds < 1e11 => Some((seconds * 1000.0) as u64),
        Some(ms) => std::iter::successors(Some(ms), |finer| Some(finer / 1000.0)).find(|ms| *ms < 1e14).map(|ms| ms as u64),
        None => parse_utc(at.as_str()?).map(|at| at * 1000),
    }
}

/// A message that was typed before its chat had an id.
struct First {
    at: Option<u64>,
    is_here: bool,
}

/// What was typed before a chat had an id, by its text: each begins one chat, and what the person
/// had copied of it in the app.
#[derive(Default)]
struct Firsts {
    typed: HashMap<String, Vec<First>>,
    /// By the text and the time of a chat that is known: whether it is of this project.
    known: HashMap<(String, u64), bool>,
}

/// How long after it was typed the first message of a chat can be written down there.
const SAME_TIME: u64 = 10 * 60 * 1000;
/// How much earlier than it was typed, as the one time has no fractions of a second.
const EARLIER: u64 = 2000;

impl Firsts {
    /// Takes out the one that began a chat whose first message is `text`, from `at`, and says
    /// whether it was typed in this project; `is_here` is what is known of the chat. Without
    /// times, nobody can say for a text that was typed elsewhere too.
    fn take(&mut self, text: &str, at: Option<u64>, is_here: Option<bool>) -> Option<bool> {
        let typed = self.typed.get_mut(text)?;
        let apart = |first: &First| first.at.zip(at).map(|(typed, begun)| (typed > begun + EARLIER, typed.abs_diff(begun)));
        let in_another = |first: &First| is_here.is_some_and(|here| here != first.is_here);
        let nearest = typed.iter().enumerate().map(|(i, first)| (apart(first).unwrap_or((true, SAME_TIME)), in_another(first), i)).filter(|((_, apart), ..)| *apart <= SAME_TIME).min();
        let (.., i) = nearest?;
        let is_sure = apart(&typed[i]).is_some() || typed.iter().all(|first| first.is_here);
        Some(typed.swap_remove(i).is_here && is_sure)
    }

    /// Whether the chat that begins with `text`, `at` that time, was begun in this project.
    fn begins_here(&mut self, text: &str, at: Option<u64>) -> bool {
        self.take(text, at, None).or_else(|| self.known.remove(&(text.to_string(), at?))).unwrap_or(false)
    }
}

/// The chats of the project: the folder of each, without `kaels`. What was typed first in a chat is
/// written down before the chat has an id, so a chat of a single message is found by what it says
/// and when, once each chat that is known has its own first message.
pub(super) fn antigravity_chats(home: &Path, is_project: &dyn Fn(&Path) -> bool, kaels: &HashSet<String>) -> Vec<PathBuf> {
    let mut folders: HashMap<String, bool> = HashMap::new();
    let mut known: HashMap<String, (bool, HashSet<String>)> = HashMap::new();
    let mut firsts = Firsts::default();
    let _ = each_line(&home.join("history.jsonl"), Part::End(RECENT), |line| {
        if let Some(Typed { workspace: Some(folder), conversation_id, display, timestamp }) = read_json(line) {
            let at = timestamp.as_ref().and_then(time);
            let is_here = *folders.entry(folder).or_insert_with_key(|folder| is_project(Path::new(folder)));
            let typed = display.map(|text| text.trim().to_string());
            match conversation_id.filter(|id| is_an_id(id)) {
                Some(id) => {
                    let chat = known.entry(id).or_default();
                    chat.0 |= is_here;
                    chat.1.extend(typed);
                }
                None => typed.into_iter().for_each(|text| firsts.typed.entry(text).or_default().push(First { at, is_here })),
            }
        }
        ControlFlow::Continue(())
    });
    let brain = home.join("brain");
    if firsts.typed.values().flatten().any(|first| first.is_here) {
        for (id, (is_here, typed)) in known.iter().filter(|(id, _)| !kaels.contains(*id)) {
            if let Some((text, at)) = begins_with(&brain.join(id)).filter(|(text, _)| !typed.contains(text)) {
                let begun_here = firsts.take(&text, at, Some(*is_here));
                if let Some(at) = at {
                    let known = firsts.known.entry((text, at)).or_insert(*is_here);
                    *known = begun_here.unwrap_or(*known);
                }
            }
        }
        let mut unknown: Vec<(u64, String)> = std::fs::read_dir(&brain).into_iter().flatten().flatten().filter_map(|e| Some((e.path(), e.file_name().into_string().ok()?))).filter(|(_, id)| is_an_id(id) && !known.contains_key(id) && !kaels.contains(id)).map(|(path, id)| (modified_ms(&conversation(&path)), id)).collect();
        unknown.sort_unstable();
        for (_, id) in unknown {
            let is_here = begins_with(&brain.join(&id)).is_some_and(|(text, at)| firsts.begins_here(&text, at));
            known.insert(id, (is_here, HashSet::new()));
        }
    }
    known.into_iter().filter(|(_, (is_here, _))| *is_here).map(|(id, _)| brain.join(id)).collect()
}

/// The first message of a chat, and when it was sent, in ms since 1970.
fn begins_with(chat: &Path) -> Option<(String, Option<u64>)> {
    let mut first = None;
    each_line(&conversation(chat), Part::Start(HEAD), |line| {
        let Some(step) = read_json::<Step>(line) else { return ControlFlow::Continue(()) };
        let Some(typed) = step.typed() else { return ControlFlow::Continue(()) };
        first = Some((typed.trim().to_string(), step.created_at.as_ref().and_then(time)));
        ControlFlow::Break(())
    })
    .ok()?;
    first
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

/// A step of the chat. Nobody says how the app writes one, so what a tool was called with is read
/// under each name that it is known by.
#[derive(Deserialize)]
struct Step {
    source: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(alias = "output", alias = "result")]
    content: Option<Value>,
    model: Option<Value>,
    created_at: Option<Value>,
    #[serde(default, alias = "toolCalls")]
    tool_calls: Value,
    /// What the shorter log leaves out of the step.
    #[serde(default)]
    truncated_fields: Value,
}

impl Step {
    /// What the person typed, when this is a message of theirs.
    fn typed(&self) -> Option<&str> {
        let is_theirs = self.kind.as_deref() == Some("USER_INPUT") && self.source.as_deref() == Some("USER_EXPLICIT");
        let text = is_theirs.then(|| self.content.as_ref().and_then(Value::as_str).unwrap_or_default())?;
        let typed = inside(text, "USER_REQUEST").unwrap_or(text);
        (typed.is_empty() || !is_injected(typed)).then_some(if typed.is_empty() { PICTURE } else { typed })
    }

    fn calls(&self) -> Vec<ToolCall> {
        match &self.tool_calls {
            Value::Array(all) => all.iter().map(ToolCall::read).collect(),
            Value::Object(_) => vec![ToolCall::read(&self.tool_calls)],
            _ => Vec::new(),
        }
    }

    /// The texts of it, in whatever it has them.
    fn texts(&self) -> Vec<String> {
        fn add(value: &Value, texts: &mut Vec<String>) {
            match value {
                Value::String(text) => texts.push(text.clone()),
                Value::Array(all) if all.iter().all(|one| one.is_string() || one.get("text").is_some()) => all.iter().for_each(|one| add(one.get("text").unwrap_or(one), texts)),
                Value::Array(_) | Value::Object(_) => texts.push(value.to_string()),
                _ => {}
            }
        }
        let mut texts = Vec::new();
        self.content.iter().for_each(|content| add(content, &mut texts));
        texts
    }

    fn is_cut(&self) -> bool {
        let says_so = |value: &Value| value.to_string().contains("<truncated ");
        !matches!(&self.truncated_fields, Value::Null | Value::Bool(false)) && self.truncated_fields != serde_json::json!([]) || says_so(&self.tool_calls) || self.content.as_ref().is_some_and(says_so)
    }
}

struct ToolCall {
    /// Empty when the call has none that Kael knows to read.
    name: String,
    args: Value,
}

impl ToolCall {
    fn read(call: &Value) -> Self {
        let function = call.get("function").unwrap_or(call);
        let name = ["name", "tool_name", "toolName", "tool"].iter().find_map(|key| function.get(key)?.as_str()).unwrap_or_default().to_string();
        let args = ["args", "arguments", "argumentsJson", "arguments_json", "input", "parameters"].iter().find_map(|key| function.get(key)).unwrap_or(call);
        let args = args.as_str().and_then(|text| serde_json::from_str(text).ok()).unwrap_or_else(|| args.clone());
        Self { name, args }
    }

    /// The text of the argument `key`, which is JSON written as text.
    fn text(&self, key: &str) -> Option<String> {
        let text = self.args.get(key)?.as_str()?;
        Some(serde_json::from_str::<String>(text).unwrap_or_else(|_| text.to_string()))
    }

    fn summary(&self) -> String {
        let arg = ["Path", "AbsolutePath", "TargetFile", "CommandLine", "Query", "DirectoryPath", "SearchPath"].iter().find_map(|key| self.text(key));
        tool_summary(if self.name.is_empty() { "tool" } else { &self.name }, arg.as_deref())
    }

    /// Whether its result is of one file that the call names, or of none.
    fn names_its_file(&self) -> bool {
        ["view_file", "view_code_item", "list_dir", "find_by_name", "write_to_file", "replace_file_content", "multi_replace_file_content"].contains(&self.name.as_str())
    }

    /// Where it looks for a text, when it does.
    fn looks_in(&self) -> Option<String> {
        let is_search = ["grep_search", "codebase_search", "search_in_file", "file_search"].contains(&self.name.as_str());
        is_search.then(|| ["SearchPath", "SearchDirectory", "TargetDirectories", "AbsolutePath", "path"].iter().find_map(|key| self.text(key)).unwrap_or_default())
    }
}

pub(super) fn antigravity_turns(chat: &Path, project: &Path, part: Part) -> std::io::Result<ChatNow> {
    let mut turns = TurnBuilder::new(ProviderId::Gemini, project);
    let mut names_files = true;
    each_line(&conversation(chat), part, |line| {
        let Some(step) = read_json::<Step>(line) else {
            if !line.trim().is_empty() {
                turns.can_be_any(UNREADABLE);
            }
            return ControlFlow::Continue(());
        };
        let calls = step.calls();
        if let Some(typed) = step.typed() {
            turns.prompt(typed);
            turns.left_out(step.content.as_ref().and_then(Value::as_str).unwrap_or_default());
        } else if step.kind.as_deref() == Some("PLANNER_RESPONSE") {
            turns.answer(step.content.as_ref().and_then(Value::as_str).unwrap_or_default(), step.model.as_ref().and_then(Value::as_str));
        } else if matches!(step.kind.as_deref(), Some("USER_INPUT" | "CHECKPOINT" | "KNOWLEDGE_ARTIFACTS" | "CONVERSATION_HISTORY" | "EPHEMERAL_MESSAGE" | "SYSTEM_MESSAGE")) {
            step.texts().iter().for_each(|text| turns.left_out(text));
        } else if step.content.is_some() {
            turns.result(None, &step.texts());
            if step.is_cut() && !names_files {
                turns.can_be_any("a result that the chat has only a part of");
            }
        }
        if !calls.is_empty() {
            names_files = calls.iter().all(ToolCall::names_its_file);
        }
        for call in &calls {
            turns.tool(call.summary(), &Call { id: None, input: &call.args, folder: None });
            if let Some(place) = call.looks_in() {
                turns.looks_in(&place, &call.summary());
            }
            if starts_an_agent(&call.name, &call.args) || call.name.is_empty() || call.args.to_string().contains("<truncated ") {
                turns.can_be_any(if call.name.is_empty() { UNREADABLE.to_string() } else { call.summary() }.as_str());
            }
        }
        ControlFlow::Continue(())
    })?;
    Ok(turns.finish())
}

/// How much of a conversation is looked into for its first message.
const HEAD: u64 = 1024 * 1024;

/// `None` too for a copy that Kael went on in: it begins like the person's own chat.
fn first_message(chat: &Path) -> Option<String> {
    let (mut first, mut is_kaels) = (None, false);
    each_line(&conversation(chat), Part::Start(HEAD), |line| {
        if let Some(step) = line.contains("USER_INPUT").then(|| read_json::<Step>(line)).flatten() {
            is_kaels |= step.typed().is_some_and(has_kaels_note);
            first = first.take().or_else(|| step.typed().map(plain));
        }
        if is_kaels { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    })
    .ok()?;
    first.filter(|_| !is_kaels)
}

pub(super) fn antigravity_about(chat: &Path) -> Option<About> {
    let first = first_message(chat)?;
    Some(About { id: chat.file_name()?.to_str()?.to_string(), first, name: None })
}
