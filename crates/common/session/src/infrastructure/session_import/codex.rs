//! Codex rollout files: finding them, the project they belong to, and their turns.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use super::lines::{each_line, read_json, Part};
use super::calls::{starts_an_agent, SCRIPT};
use super::turns::{UNREADABLE, inside, is_injected, is_of_person, tool_summary, Call, TurnBuilder, PICTURE};
use super::About;
use kael_backend::ProviderId;
use crate::domain::files_seen::{FilesSeen, ANY_PATH};
use crate::domain::shell_words::percent_decoded;
use crate::domain::own_chat::ChatNow;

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

/// Every rollout of one home, looked up once.
pub(super) struct Rollouts {
    now: Vec<PathBuf>,
    home: PathBuf,
    archived: OnceCell<Vec<PathBuf>>,
}

impl Rollouts {
    pub(super) fn of(home: &Path) -> Self {
        Self { now: codex_rollouts(&home.join("sessions")), home: home.to_path_buf(), archived: OnceCell::new() }
    }

    pub(super) fn now(&self) -> &[PathBuf] {
        &self.now
    }

    /// The file of the thread, or of the segment of one, that is called `id`, also when it was
    /// archived.
    fn file_of(&self, id: &str) -> Option<&PathBuf> {
        let ends = [format!("-{id}.jsonl"), format!("_{id}.jsonl")];
        let is_it = |p: &&PathBuf| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| ends.iter().any(|end| n.ends_with(end)));
        self.now.iter().find(is_it).or_else(|| self.archived.get_or_init(|| codex_rollouts(&self.home.join("archived_sessions"))).iter().find(is_it))
    }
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

/// How a thread was started: a word (`cli`, `vscode`, `exec`), another program's own word, or what
/// a sub-agent's says.
#[derive(Deserialize)]
#[serde(untagged)]
enum Started {
    By(String),
    ByAnApp { #[serde(rename = "custom")] _app: String },
    ByAnotherThread(serde::de::IgnoredAny),
}

/// A copied thread, and one that the person went back in, holds only what came after: the rest is
/// in the file this names, by its thread or by its segment (see [`segment_of`]), up to this byte.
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
        matches!(self.originator.as_deref(), Some("kael" | "jev-code" | "codex_exec")) || match &self.source {
            Some(Started::By(word)) => matches!(word.as_str(), "exec" | "mcp"),
            Some(Started::ByAnotherThread(_)) => true,
            Some(Started::ByAnApp { .. }) | None => false,
        }
    }
}

/// Which part of thread `id` is in the file at `path`: each time the person goes back, Codex goes
/// on in a new file `rollout-<time>-<thread>_<segment>.jsonl`, and the first one has no segment.
/// Segments sort by when they were made. `None` for a file of another thread.
fn segment_of(path: &Path, id: &str) -> Option<String> {
    let name = path.file_name()?.to_str()?.strip_suffix(".jsonl")?;
    if name.ends_with(&format!("-{id}")) {
        return Some(String::new());
    }
    let (start, segment) = name.rsplit_once('_')?;
    start.ends_with(&format!("-{id}")).then(|| segment.to_string())
}

/// The threads among `rollouts` whose folder is `of_project`: for each the file it goes on in now.
pub(super) fn codex_threads(rollouts: impl Iterator<Item = PathBuf>, of_project: impl Fn(&Path) -> bool) -> Vec<(PathBuf, Meta)> {
    let mut threads: HashMap<String, (String, PathBuf, Meta)> = HashMap::new();
    for path in rollouts {
        let Some(meta) = Meta::read(&path).filter(|m| m.cwd.as_deref().map(Path::new).is_some_and(|cwd| cwd.is_absolute() && of_project(cwd))) else { continue };
        let Some((id, segment)) = meta.id.clone().and_then(|id| Some((id.clone(), segment_of(&path, &id)?))) else { continue };
        if threads.get(&id).is_none_or(|(had, ..)| *had < segment) {
            threads.insert(id, (segment, path, meta));
        }
    }
    threads.into_values().map(|(_, path, meta)| (path, meta)).collect()
}

/// The file that thread `id`, which was read at `path`, goes on in now.
pub(super) fn newest(path: &Path, id: &str) -> PathBuf {
    let all = home_of(path).map(|home| codex_rollouts(&home.join("sessions"))).unwrap_or_default();
    all.into_iter().filter_map(|p| Some((segment_of(&p, id)?, p))).max().map_or(path.to_path_buf(), |(_, p)| p)
}

/// Codex's folder, of a chat in it.
fn home_of(path: &Path) -> Option<&Path> {
    path.ancestors().find(|a| a.file_name().is_some_and(|n| n == "sessions"))?.parent()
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
    /// What a tool gave back.
    output: Option<Value>,
    /// What a `local_shell_call` ran.
    action: Option<CodexArguments>,
    /// What a `compacted` line sums the chat up as.
    message: Option<Value>,
    /// What an `item_completed` line is about.
    item: Option<Item>,
    /// What a review that begins is of.
    user_facing_hint: Option<String>,
    /// How many turns the person took back.
    num_turns: Option<usize>,
    #[serde(rename = "internal_chat_message_metadata_passthrough")]
    about: Option<AboutMessage>,
    model: Option<String>,
    call_id: Option<String>,
    /// The folder of the turns that follow.
    cwd: Option<String>,
}

#[derive(Deserialize)]
struct Item {
    #[serde(rename = "type")]
    kind: Option<String>,
    user_facing_hint: Option<String>,
    /// What a command that ran was, where, and what it printed: a script of the model's can put a
    /// command together, and give back what it printed in a form of its own.
    command: Option<Value>,
    cwd: Option<String>,
    aggregated_output: Option<String>,
}

#[derive(Deserialize)]
struct AboutMessage {
    /// What each part of the message is: `user.text` for what a person typed,
    /// `environments.environment_context` and the like for what Codex adds. Older versions leave
    /// it out.
    content_item_kinds: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct CodexPart {
    #[serde(rename = "type")]
    kind: Option<String>,
    text: Option<String>,
}

#[derive(Deserialize, Default)]
struct CodexArguments {
    command: Option<CodexCommand>,
    cmd: Option<String>,
    input: Option<String>,
    working_directory: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CodexCommand {
    Line(String),
    Argv(Vec<String>),
}

impl CodexArguments {
    fn ran(&self) -> Option<String> {
        match (&self.command, &self.cmd) {
            (Some(CodexCommand::Line(line)), _) | (None, Some(line)) => Some(line.clone()),
            (Some(CodexCommand::Argv(argv)), _) => match &argv[..] {
                [_, option, script] if option.ends_with('c') => Some(script.clone()),
                argv => Some(argv.join(" ")),
            },
            (None, None) => None,
        }
    }
}

/// The first file a patch is of. One inside a script has its line ends written out.
fn patched_file(patch: &str) -> Option<&str> {
    let at = ["*** Update File: ", "*** Add File: ", "*** Delete File: "].iter().filter_map(|mark| Some(patch.find(mark)? + mark.len())).min()?;
    patch[at..].split(['\n', '\\', '"']).next()
}

/// The command that a script for the `exec` tool runs: `await tools.exec_command({cmd:"ls"})`.
fn scripted_command(script: &str) -> Option<String> {
    let (_, after) = script.split_once("tools.exec_command(")?;
    let (_, after) = after.split_once("cmd")?;
    let text = after.trim_start_matches(['"', ':', ' ']);
    serde_json::Deserializer::from_str(&after[(after.len() - text.len()).checked_sub(1)?..]).into_iter::<String>().next()?.ok()
}

/// How the editors that Codex runs in begin a message, and what stands before the person's words.
const IN_AN_EDITOR: &str = "# Context from my IDE setup:";
const THEIR_WORDS: [&str; 2] = ["## My request for Codex:", "## My request:"];

fn without_the_editors_words(text: String) -> String {
    let theirs = || THEIR_WORDS.iter().find_map(|mark| text.split_once(mark)).map(|(_, theirs)| theirs.trim().to_string());
    if text.trim_start().starts_with(IN_AN_EDITOR) { theirs().unwrap_or(text) } else { text }
}

impl CodexPayload {
    fn read(line: &str) -> Option<Self> {
        read_json::<CodexLine>(line)?.payload
    }

    fn text(&self) -> String {
        self.content.iter().flatten().filter_map(|p| p.text.as_deref()).collect::<Vec<_>>().join("\n")
    }

    /// What the person typed, when this is a message of theirs.
    fn typed(&self) -> Option<String> {
        if self.kind.as_deref() != Some("message") || self.role.as_deref() != Some("user") {
            return None;
        }
        let parts = self.content.as_ref()?;
        let kinds = self.about.as_ref().and_then(|a| a.content_item_kinds.as_ref()).filter(|kinds| kinds.len() == parts.len());
        let is_theirs = |at: usize, part: &CodexPart| match kinds {
            Some(kinds) => kinds[at].starts_with("user."),
            None => part.text.as_deref().is_none_or(|text| !is_injected(text) && !text.starts_with("<image ") && text != "</image>"),
        };
        let theirs: Vec<&CodexPart> = parts.iter().enumerate().filter(|(at, part)| is_theirs(*at, part)).map(|(_, part)| part).collect();
        let text = theirs.iter().filter_map(|p| p.text.as_deref()).collect::<Vec<_>>().join("\n");
        if text.trim().is_empty() {
            return theirs.iter().any(|p| p.kind.as_deref() == Some("input_image")).then(|| PICTURE.to_string());
        }
        Some(without_the_editors_words(text))
    }

    /// What the person put into the chat with this line that their message does not show: a shell
    /// line and what it said, what an editor added, where a picture is from, a goal.
    fn beside_the_message(&self) -> impl Iterator<Item = &str> {
        let is_theirs = self.role.as_deref() == Some("user");
        let is_beside = move |text: &&str| is_theirs && (is_of_person(text) || [IN_AN_EDITOR, "<image "].iter().any(|start| text.trim_start().starts_with(start)));
        let goal = self.output.as_ref().filter(|_| self.name.as_deref() == Some("goal_objective")).and_then(Value::as_str);
        self.content.iter().flatten().filter_map(|p| p.text.as_deref()).filter(is_beside).chain(goal)
    }

    /// The command the person ran themselves (`!ls`).
    fn shell_line(&self) -> Option<&str> {
        self.beside_the_message().find(|text| text.trim_start().starts_with("<user_shell_command>")).and_then(|text| inside(text, "command"))
    }

    /// What a review that the person asked for is of, where it begins.
    fn reviews(&self) -> Option<&str> {
        match (self.kind.as_deref(), &self.item) {
            (Some("entered_review_mode"), _) => Some(self.user_facing_hint.as_deref().unwrap_or_default()),
            (Some("item_completed"), Some(item)) if item.kind.as_deref() == Some("EnteredReviewMode") => Some(item.user_facing_hint.as_deref().unwrap_or_default()),
            _ => None,
        }
    }

    /// `bash ls -la` for a shell call, `apply_patch src/a.rs` for a patch, else the name.
    fn tool_summary(&self) -> Option<String> {
        if let Some(action) = &self.action {
            return Some(tool_summary("bash", action.ran().as_deref()));
        }
        let name = self.name.as_deref()?;
        let args: CodexArguments = self.arguments.as_deref().and_then(|a| serde_json::from_str(a).ok()).unwrap_or_default();
        if let Some(input) = self.input.as_deref().or(args.input.as_deref()) {
            let file = patched_file(input);
            if file.is_some() || name == "apply_patch" {
                return Some(tool_summary("apply_patch", file));
            }
            let first = input.lines().find(|line| !line.trim().is_empty() && !line.trim_start().starts_with("//"));
            return Some(scripted_command(input).map_or_else(|| tool_summary(name, first), |command| tool_summary("bash", Some(&command))));
        }
        Some(args.ran().map_or_else(|| tool_summary(name, None), |command| tool_summary("bash", Some(&command))))
    }

    /// What a call was made with; its arguments are JSON written as text.
    fn tool_input(&self) -> Value {
        let mut all = serde_json::Map::new();
        if let Some(arguments) = &self.arguments {
            all.insert("arguments".into(), serde_json::from_str(arguments).unwrap_or_else(|_| arguments.as_str().into()));
        }
        if let Some(input) = &self.input {
            all.insert(SCRIPT.into(), input.as_str().into());
        }
        if let Some(action) = &self.action {
            all.insert("command".into(), action.ran().into());
            all.insert("cwd".into(), action.working_directory.clone().into());
        }
        Value::Object(all)
    }
}

/// The texts in what a tool gave back.
fn texts_of<'a>(output: &'a Value, texts: &mut Vec<&'a str>) {
    match output {
        Value::String(text) => texts.push(text),
        Value::Array(all) => all.iter().for_each(|one| texts_of(one, texts)),
        Value::Object(all) => all.values().for_each(|one| texts_of(one, texts)),
        _ => {}
    }
}

/// Copies of copies that are followed; more would be a loop.
const MOST_COPIES: usize = 16;

/// The turns of a rollout, after those of the thread it is a copy of; an error when that one is
/// gone, since Codex can't go on with the copy then either.
pub(super) fn codex_turns(path: &Path, project: &Path, part: Part) -> std::io::Result<ChatNow> {
    turns_of(path, project, part, &OnceCell::new())
}

fn turns_of(path: &Path, project: &Path, part: Part, rollouts: &OnceCell<Rollouts>) -> std::io::Result<ChatNow> {
    let mut files = vec![(path.to_path_buf(), part)];
    if part == Part::Whole {
        let mut base = Meta::read(path).and_then(|m| m.history_base);
        while let Some(from) = base.take() {
            let original = rollouts.get_or_init(|| Rollouts::of(home_of(path).unwrap_or(path))).file_of(&from.thread_id).filter(|_| files.len() < MOST_COPIES).cloned();
            let original = original.ok_or_else(|| std::io::Error::other("the chat it is a copy of is gone, and its beginning with it"))?;
            base = Meta::read(&original).and_then(|m| m.history_base);
            files.push((original, Part::Start(from.end_byte_offset)));
        }
    }
    let mut chat = Chat { turns: TurnBuilder::new(ProviderId::Codex, project), folder: None, model: String::new(), works: false, asked: false, reviews: false };
    for (file, part) in files.into_iter().rev() {
        each_line(&file, part, |line| {
            match CodexPayload::read(line) {
                Some(payload) => chat.add(&payload),
                None if line.contains("_call") => chat.turns.can_be_any(UNREADABLE),
                None => {}
            }
            ControlFlow::Continue(())
        })?;
    }
    Ok(chat.turns.finish())
}

/// A conversation while its lines are read.
struct Chat {
    turns: TurnBuilder,
    folder: Option<String>,
    model: String,
    /// The model works on a task, where the version of Codex says so.
    works: bool,
    /// It has a message of the person's already: the next one was typed while it worked.
    asked: bool,
    /// A review began, and the chat has nothing of what it read yet.
    reviews: bool,
}

impl Chat {
    fn add(&mut self, payload: &CodexPayload) {
        self.add_shown(payload);
        payload.beside_the_message().for_each(|text| self.turns.left_out(text));
    }

    fn add_shown(&mut self, payload: &CodexPayload) {
        let turns = &mut self.turns;
        if let Some(command) = payload.shell_line() {
            if !(self.works && self.asked) {
                turns.prompt_beside(&format!("!{command}"));
            }
            turns.tool(tool_summary("bash", Some(command)), &Call { id: None, input: &serde_json::json!({ "command": command }), folder: self.folder.as_deref() });
            return;
        }
        if let Some(typed) = payload.typed() {
            if self.works && std::mem::replace(&mut self.asked, true) {
                turns.goes_on();
            }
            return turns.prompt(&typed);
        }
        if matches!(payload.kind.as_deref(), Some("function_call" | "custom_tool_call" | "local_shell_call")) || payload.item.as_ref().is_some_and(|item| item.command.is_some()) {
            self.reviews = false;
        }
        if payload.kind.as_deref() == Some("exited_review_mode") && std::mem::take(&mut self.reviews) {
            turns.can_be_any("(a review of Codex's)");
        }
        if let Some(what) = payload.reviews() {
            self.reviews = true;
            return turns.command(&format!("/review {what}"));
        }
        if let Some(Item { command: Some(command), cwd, aggregated_output, .. }) = payload.item.as_ref().filter(|item| item.kind.as_deref() == Some("CommandExecution")) {
            let cwd = cwd.as_deref().map(|cwd| cwd.strip_prefix("file://").and_then(percent_decoded).unwrap_or_else(|| cwd.to_string()));
            turns.ran_inside(&serde_json::json!({ "command": command }), cwd.as_deref(), aggregated_output.as_deref().unwrap_or_default());
            return;
        }
        match (payload.kind.as_deref(), payload.role.as_deref()) {
            (Some("message"), Some("assistant")) => turns.answer(&payload.text(), Some(&self.model)),
            (Some("function_call" | "custom_tool_call" | "local_shell_call"), _) => {
                if let Some(summary) = payload.tool_summary() {
                    let input = payload.tool_input();
                    turns.tool(summary, &Call { id: payload.call_id.as_deref(), input: &input, folder: self.folder.as_deref() });
                    let name = payload.name.as_deref().unwrap_or_default();
                    if starts_an_agent(name, &input) {
                        let mut any = FilesSeen::default();
                        any.cannot_tell(ANY_PATH, &format!("{name} {}", payload.arguments.as_deref().unwrap_or_default()));
                        turns.saw(&any);
                    }
                }
            }
            (Some("function_call_output" | "custom_tool_call_output" | "local_shell_call_output"), _) => {
                let mut texts = Vec::new();
                payload.output.iter().for_each(|output| texts_of(output, &mut texts));
                turns.result(payload.call_id.as_deref(), &texts);
            }
            (Some("thread_rolled_back"), _) => turns.take_back(payload.num_turns.unwrap_or(0)),
            (Some("task_started"), _) => (self.works, self.asked) = (true, false),
            (Some("task_complete" | "turn_aborted"), _) => self.works = false,
            (None, None) => {
                if let Some(summary) = payload.message.as_ref().and_then(Value::as_str) {
                    turns.unsay(summary);
                }
                if let Some(folder) = &payload.cwd {
                    self.folder = Some(folder.clone());
                }
                if let Some(model) = &payload.model {
                    self.model.clone_from(model);
                }
            }
            _ => {}
        }
    }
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
/// A file up to this size is read whole for it, so that one that was taken back is no title.
const NEAR: u64 = 256 * 1024;

/// The first message in the first `end` bytes of a file, or the review it begins with.
fn first_message(path: &Path, end: u64) -> Option<String> {
    let mut first = None;
    each_line(path, Part::Start(end), |line| {
        first = CodexPayload::read(line).and_then(|p| p.typed().or_else(|| p.reviews().map(|what| format!("/review {what}"))));
        if first.is_some() { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    })
    .ok()?;
    first
}

/// What a list shows of the chat; `None` for one that a program ran, one without a message, and a
/// copy that nothing was sent to yet. A chat that the person went back in begins in the file it
/// went on from.
pub(super) fn codex_about(path: &Path, meta: Meta, names: &HashMap<String, String>, rollouts: &OnceCell<Rollouts>) -> Option<About> {
    if meta.is_a_programs() {
        return None;
    }
    let mut first = first_message(path, HEAD);
    let id = meta.id?;
    let is_a_copy = meta.history_base.is_some();
    let mut base = meta.history_base.filter(|_| !segment_of(path, &id).is_none_or(|segment| segment.is_empty()));
    for _ in 0..MOST_COPIES {
        let Some((before, end)) = base.take().and_then(|from| Some((rollouts.get()?.file_of(&from.thread_id)?, from.end_byte_offset))) else { break };
        first = first_message(before, HEAD.min(end)).or(first);
        base = Meta::read(before)?.history_base;
    }
    let is_small = path.metadata().is_ok_and(|m| m.len() < NEAR);
    let has_gone_back = segment_of(path, &id).is_some_and(|segment| !segment.is_empty()) || !is_a_copy;
    if let Some(turn) = (is_small && has_gone_back && first.is_some()).then(|| turns_of(path, Path::new(""), Part::Whole, rollouts).ok()?.turns.into_iter().find(|turn| !turn.prompt.starts_with('!'))).flatten() {
        first = Some(turn.prompt);
    }
    Some(About { name: names.get(&id).cloned(), id, first: first? })
}
