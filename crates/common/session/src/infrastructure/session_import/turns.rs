//! Builds turns from a stream of user prompts, answers and tool calls, whichever tool wrote them.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use kael_backend::ProviderId;
use kael_shared::domain::path_text::without_a_spaced_root;
use kael_shared::domain::text::strip_ansi;
use serde_json::Value;

use super::{calls, printed};
use crate::domain::files_seen::{FilesSeen, Kept, Ran, ANY_PATH};
use crate::domain::shell::{Told, Unknown};
use crate::domain::own_chat::ChatNow;
use crate::domain::turn_record::TurnRecord;

/// A turn, and which one the app counts it as.
struct Numbered {
    number: usize,
    turn: TurnRecord,
    /// A command of the app's own, which counts only once a model answers it.
    unsure: bool,
    /// The person wrote on while the model worked, so that it has no answer of its own is no failure.
    went_on: bool,
}

impl Numbered {
    fn is_answered(&self) -> bool {
        !(self.turn.reply.is_empty() && self.turn.tools.is_empty())
    }
}

/// A call of a tool, as the app wrote it down.
#[derive(Clone, Copy)]
pub(super) struct Call<'a> {
    pub(super) id: Option<&'a str>,
    pub(super) input: &'a Value,
    /// The folder the app was in.
    pub(super) folder: Option<&'a str>,
}

/// What to say of a part of a chat that Kael can't read.
pub(super) const UNREADABLE: &str = "(a step of the chat that Kael can't read)";

/// A call, or a few of them, while its result can still come.
#[derive(Default)]
struct Asked {
    what: Ran,
    has_a_result: bool,
}

/// Builds turns from a stream of user prompts, answers and tool calls. What the files say is
/// plain text here: nothing in it can move a terminal's cursor or pose as a note of Kael's.
pub(super) struct TurnBuilder {
    /// What tools had to do with and what [`TurnBuilder::left_out`] was told, also of turns that
    /// were taken back: Grok still gives the model some of it, and a rule that stops too much is
    /// better than one that lets a protected file through.
    files: FilesSeen,
    /// The same of what came before the first turn, or after one that does not count: the next
    /// answer can have it.
    waiting: FilesSeen,
    /// The folder the chat is about.
    project: String,
    /// Where each call ran and what it left open, by its id, and the same of those that have none,
    /// since the model last spoke.
    ran: HashMap<String, Asked>,
    last_ran: Asked,
    /// What the commands left open that still ran when their call ended.
    running: Vec<Unknown>,
    provider: ProviderId,
    done: Vec<Numbered>,
    open: Option<Numbered>,
    /// The last text of the open turn's answer.
    last_said: String,
}

impl TurnBuilder {
    pub(super) fn new(provider: ProviderId, project: &Path) -> Self {
        Self {
            files: FilesSeen::default(),
            waiting: FilesSeen::default(),
            project: project.to_string_lossy().into_owned(),
            ran: HashMap::new(),
            last_ran: Asked::default(),
            running: Vec::new(),
            provider,
            done: Vec::new(),
            open: None,
            last_said: String::new(),
        }
    }

    fn last_number(&self) -> Option<usize> {
        self.open.as_ref().or(self.done.last()).map(|t| t.number)
    }

    pub(super) fn prompt(&mut self, text: &str) {
        let goes_on = self.open.as_ref().is_some_and(|open| open.went_on);
        let next = self.last_number().map_or(0, |n| if goes_on { n } else { n.saturating_add(1) });
        self.start(next, text);
    }

    /// [`TurnBuilder::prompt`], where the app says itself which one it is. One that was not
    /// answered was taken back when another one takes its number.
    pub(super) fn prompt_numbered(&mut self, number: usize, text: &str) {
        if let Some(taken_back) = self.open.take_if(|open| open.number == number && !open.is_answered()) {
            self.left_out(&taken_back.turn.prompt);
        }
        self.start(number, text);
    }

    /// [`TurnBuilder::prompt`] of something the app does not count, like a shell line: it belongs
    /// to the message before it.
    pub(super) fn prompt_beside(&mut self, text: &str) {
        self.start(self.last_number().unwrap_or(0), text);
    }

    fn start(&mut self, number: usize, text: &str) {
        self.close();
        let turn = TurnRecord { prompt: plain(text), provider: self.provider, model: String::new(), reply: String::new(), tools: Vec::new(), ok: true, shown: Default::default() };
        self.open = Some(Numbered { number, turn: turn.of_another_app(), unsure: false, went_on: false });
        let before = std::mem::take(&mut self.waiting);
        self.saw(&before);
        text.split('@').skip(1).for_each(|named| self.named_by_person(named));
        if let Some(command) = text.trim_start().strip_prefix('!') {
            self.shell_line(command);
        }
    }

    /// What follows an `@` in a message: a file whose text the app puts beside it.
    fn named_by_person(&mut self, text: &str) {
        let quoted = ['"', '\''].iter().find_map(|quote| text.strip_prefix(*quote)?.split(*quote).next());
        let name = quoted.unwrap_or_else(|| text.split_whitespace().next().unwrap_or_default().trim_end_matches([',', '.', ';', ':', ')', '?', '!']));
        if !name.is_empty() && !text.starts_with(char::is_whitespace) {
            self.showed_file(name);
        }
    }

    /// A command that ran inside a call, in `folder`, and what it printed.
    pub(super) fn ran_inside(&mut self, input: &Value, folder: Option<&str>, printed: &str) {
        let folders: Vec<String> = folder.filter(|folder| !self.is_the_project(folder)).map(String::from).into_iter().collect();
        let mut files = FilesSeen::default();
        let ran = calls::add(&mut files, &self.written_from_project(input), &folders);
        let text = &*without_a_spaced_root(Path::new(&self.project), printed);
        files.result(text, &printed::sources(text, ran.is_a_search()), &ran);
        self.ran.values_mut().filter(|ran| !ran.has_a_result).for_each(|ran| ran.what.open.retain(|open| open.told != Told::Program));
        self.saw(&files);
    }

    /// The app ran `command` and gave the model what it `said`.
    pub(super) fn ran_beside(&mut self, command: &str, said: &[&str]) {
        let mut files = FilesSeen::default();
        let ran = files.command(command, &[]);
        let text = said.join("\n");
        let sources = printed::sources(&text, ran.is_a_search());
        if said.is_empty() {
            ran.open.iter().filter(|open| open.told != Told::Lines).for_each(|open| files.cannot_tell(&open.path, &open.by));
        }
        files.result(&text, &sources, &ran);
        self.saw(&files);
    }

    /// The person ran `command` themselves.
    fn shell_line(&mut self, command: &str) {
        let mut files = FilesSeen::default();
        files.command(command, &[]);
        self.saw(&files);
    }

    /// A command typed in the app (`/review`, `!ls`): a turn only if something answers it.
    pub(super) fn command(&mut self, text: &str) {
        self.prompt(text);
        if let Some(open) = &mut self.open {
            open.unsure = true;
        }
    }

    /// What comes next was typed while the model worked on the open turn.
    pub(super) fn goes_on(&mut self) {
        if let Some(open) = &mut self.open {
            open.went_on = true;
        }
    }

    /// One text of the answer; an answer has several when the model spoke between its steps.
    pub(super) fn answer(&mut self, text: &str, model: Option<&str>) {
        let last = std::mem::take(&mut self.last_ran);
        self.never_answered(last);
        let Some(Numbered { turn, .. }) = self.open.as_mut() else { return };
        let text = plain(text);
        if !text.is_empty() {
            if !turn.reply.is_empty() {
                turn.reply.push_str("\n\n");
            }
            turn.reply.push_str(&text);
            self.last_said = text;
        }
        if let Some(m) = model.filter(|m| !m.is_empty()) {
            turn.model = one_line(m);
        }
    }

    /// The last text of the answer was no part of it when `summary` has it: the model was asked to
    /// sum the chat up.
    pub(super) fn unsay(&mut self, summary: &str) {
        let said = std::mem::take(&mut self.last_said);
        if let Some(Numbered { turn, .. }) = self.open.as_mut().filter(|_| !said.is_empty() && plain(summary).contains(&said)) {
            turn.reply.truncate(turn.reply.strip_suffix(said.as_str()).map_or(turn.reply.len(), |kept| kept.trim_end().len()));
        }
    }

    /// Adds a call to the open turn; where it is, for [`TurnBuilder::rename_tool`].
    pub(super) fn tool(&mut self, summary: String, call: &Call) -> usize {
        self.got(call);
        let Some(Numbered { turn, .. }) = self.open.as_mut() else { return 0 };
        turn.tools.push(one_line(&summary));
        turn.tools.len() - 1
    }

    /// The model has `text`, which an app wrote. Only what it says it is of counts.
    pub(super) fn shown_text(&mut self, text: &str) {
        let text = &*without_a_spaced_root(Path::new(&self.project), text);
        let mut files = FilesSeen::default();
        files.result(text, &printed::sources(text, true), &Ran::default());
        self.saw(&files);
    }

    /// The model has `text` and the person's turns don't show it.
    pub(super) fn left_out(&mut self, text: &str) {
        let between = |from: &str, to: &str| text.split_once(from).and_then(|(_, rest)| rest.split_once(to)).map(|(path, _)| path.to_string()).filter(|path| !path.contains('\n'));
        if text.trim_start().starts_with("<ide_") {
            between(" from ", ":\n").into_iter().chain(between("opened the file ", " in the IDE")).for_each(|path| self.showed_file(&path));
        }
        let text = &*without_a_spaced_root(Path::new(&self.project), text);
        let mut files = FilesSeen::default();
        files.text(text);
        files.result(text, &printed::sources(text, false), &Ran::default());
        if let Some(command) = inside(text, "bash-input") {
            files.command(command, &[]);
        }
        self.saw(&files);
    }

    /// The model was shown the file at `path`.
    pub(super) fn showed_file(&mut self, path: &str) {
        let mut files = FilesSeen::default();
        files.path(path, &[]);
        self.saw(&files);
    }

    /// Keeps which files a call had to do with, of which its summary shows one line.
    pub(super) fn got(&mut self, call: &Call) {
        let folders: Vec<String> = call.folder.filter(|folder| !self.is_the_project(folder)).map(String::from).into_iter().collect();
        let mut files = FilesSeen::default();
        let mut ran = calls::add(&mut files, &self.written_from_project(call.input), &folders);
        if calls::goes_on_with_one(call.input) {
            ran.open.extend(self.running.iter().cloned());
        }
        let known = match call.id {
            Some(id) => self.ran.entry(id.to_string()).or_default(),
            None => &mut self.last_ran,
        };
        known.what.folders.extend(ran.folders);
        known.what.open.extend(ran.open);
        self.saw(&files);
    }

    /// What the call `id` gave back, in one text or more, or one of the last where the app names
    /// none.
    pub(super) fn result<T: AsRef<str>>(&mut self, id: Option<&str>, texts: &[T]) {
        let all = texts.iter().map(|text| text.as_ref().trim_end()).filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n");
        let text = &*without_a_spaced_root(Path::new(&self.project), &all);
        let ran = match id.and_then(|id| self.ran.get_mut(id)) {
            Some(ran) => ran,
            None => &mut self.last_ran,
        };
        let sources: Vec<String> = texts.iter().flat_map(|one| printed::sources(&without_a_spaced_root(Path::new(&self.project), one.as_ref()), ran.what.is_a_search())).collect();
        ran.has_a_result = true;
        if text.contains("running with session ID") || text.contains("\"session_id\"") {
            self.running.extend(ran.what.open.iter().filter(|open| !self.running.contains(open)).cloned().collect::<Vec<_>>());
        }
        let mut files = FilesSeen::default();
        files.result(text, &sources, &ran.what);
        self.saw(&files);
    }

    /// A tool looks for a text in `place` (the project where it is empty): its result says where it
    /// found it, or nobody can tell.
    pub(super) fn looks_in(&mut self, place: &str, by: &str) {
        let any = |place: &str| format!("{}/{ANY_PATH}", place.trim_end_matches('/'));
        let path = if matches!(place, "" | "." | "./") || self.is_the_project(place) { ANY_PATH.to_string() } else { any(place) };
        self.last_ran.what.open.push(Unknown { path, by: by.to_string(), told: Told::Search });
    }

    /// Nobody can tell which files the model had by `by`.
    pub(super) fn can_be_any(&mut self, by: &str) {
        let mut any = FilesSeen::default();
        any.cannot_tell(ANY_PATH, by);
        self.saw(&any);
    }

    /// What `ran` left open can be any of its files when the chat has no result of it.
    fn never_answered(&mut self, ran: Asked) {
        let mut files = FilesSeen::default();
        if !ran.has_a_result {
            ran.what.open.iter().filter(|open| open.told != Told::Lines).for_each(|open| files.cannot_tell(&open.path, &open.by));
        }
        self.saw(&files);
    }

    /// Something else of the chat had to do with `files`: another agent that worked for it.
    pub(super) fn saw(&mut self, files: &FilesSeen) {
        self.files.extend(files);
        match self.open.as_mut() {
            Some(open) => open.turn.shown.files.extend(files),
            None => self.waiting.extend(files),
        }
    }

    /// `input` with the paths written from the project where its own path has a space in it.
    fn written_from_project<'a>(&self, input: &'a Value) -> Cow<'a, Value> {
        fn rewrite(root: &Path, input: &mut Value) {
            match input {
                Value::String(text) => *text = without_a_spaced_root(root, text).into_owned(),
                Value::Array(all) => all.iter_mut().for_each(|one| rewrite(root, one)),
                Value::Object(all) => all.values_mut().for_each(|one| rewrite(root, one)),
                _ => {}
            }
        }
        if !self.project.contains(char::is_whitespace) {
            return Cow::Borrowed(input);
        }
        let mut input = input.clone();
        rewrite(Path::new(&self.project), &mut input);
        Cow::Owned(input)
    }

    fn is_the_project(&self, folder: &str) -> bool {
        folder.trim_end_matches('/') == self.project.trim_end_matches('/')
    }

    /// The app says later what a call was.
    pub(super) fn rename_tool(&mut self, at: usize, summary: String, call: &Call) {
        self.got(call);
        if let Some(tool) = self.open.as_mut().and_then(|open| open.turn.tools.get_mut(at)) {
            *tool = one_line(&summary);
        }
    }

    /// The person went back in the app to before turn `number`: it and those after it don't count.
    pub(super) fn back_to(&mut self, number: usize) {
        self.close();
        self.done.retain(|t| t.number < number);
    }

    /// The person took back the last `turns` turns in the app, each with what was typed while the
    /// model worked on it.
    pub(super) fn take_back(&mut self, turns: usize) {
        self.close();
        for _ in 0..turns {
            let Some(last) = self.last_number() else { return };
            self.done.retain(|t| t.number != last);
        }
    }

    fn close(&mut self) {
        self.last_said.clear();
        let Some(mut open) = self.open.take() else { return };
        let answered = open.is_answered();
        open.turn.ok = answered || open.went_on;
        if answered || !open.unsure {
            self.done.push(open);
        } else {
            self.waiting.extend(&open.turn.shown.files);
            self.left_out(&open.turn.prompt);
        }
    }

    /// Whether there is a turn that counts whatever follows.
    pub(super) fn has_one(&self) -> bool {
        !self.done.is_empty() || self.open.as_ref().is_some_and(|open| !open.unsure || open.is_answered())
    }

    pub(super) fn finish(mut self) -> ChatNow {
        let last = std::mem::take(&mut self.last_ran);
        std::mem::take(&mut self.ran).into_values().chain([last]).for_each(|ran| self.never_answered(ran));
        self.close();
        self.files.write_from_project(&self.project);
        let mut turns: Vec<TurnRecord> = self.done.into_iter().map(|t| t.turn).collect();
        let mut before = FilesSeen::default();
        for files in turns.iter_mut().map(|turn| &mut turn.shown.files) {
            files.write_from_project(&self.project);
            *files = std::mem::take(files).as_kept(Kept::Whole);
            files.without(&before);
            before.extend(files);
            files.keep_the_most();
        }
        ChatNow { turns, files: self.files, started_in: None }
    }
}

/// `text` without what a terminal would act on, and without the marks that turn text around
/// (U+202E), which can make a line read as another one.
pub(super) fn plain(text: &str) -> String {
    let turns_text = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let text: String = strip_ansi(text).chars().filter(|c| matches!(c, '\n' | '\t') || !(c.is_control() || turns_text(*c))).collect();
    text.trim().to_string()
}

fn one_line(text: &str) -> String {
    plain(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What stands for a message that is only a picture.
pub(super) const PICTURE: &str = "[Image]";
/// The same for a file.
pub(super) const FILE: &str = "[File]";

/// How the apps begin what they add to a conversation as a message of the person: what they tell
/// the model, and what a command or a shell line of the person did.
const ADDED: &[&str] = &[
    "# AGENTS.md instructions",
    "Caveat: The messages below",
    "[Request interrupted",
    "<bash-stderr>",
    "<bash-stdout>",
    "<codex_internal_context",
    "<command-",
    "<environment_context>",
    "<git_status>",
    "<goal_context>",
    "<hook_prompt",
    "<local-command-",
    "<permissions instructions>",
    "<session-start-hook>",
    "<skill>",
    "<subagent_notification>",
    "<system-reminder>",
    "<task-notification>",
    "<turn_aborted>",
    "<user-prompt-submit-hook>",
    "<user_action>",
    "<user_info>",
    "<user_instructions>",
    "<user_shell_command>",
];

/// Of [`ADDED`], what comes from something the person did: a shell line, a command, a review, a goal.
const DONE_BY_PERSON: &[&str] = &["<bash-", "<command-", "<local-command-", "<user_action>", "<user_shell_command>", "<goal_context>", "<codex_internal_context"];

/// Whether an added message has what the person themselves put into the chat.
pub(super) fn is_of_person(text: &str) -> bool {
    DONE_BY_PERSON.iter().any(|start| text.trim_start().starts_with(start))
}

/// A "user" message the person did not type: injected context and command wrappers.
pub(super) fn is_injected(text: &str) -> bool {
    let text = text.trim_start();
    text.is_empty() || ADDED.iter().any(|start| text.starts_with(start))
}

/// What stands between `<tag>` and `</tag>`.
pub(super) fn inside<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let from = text.split_once(&format!("<{tag}>"))?.1;
    Some(from.split_once(&format!("</{tag}>")).map_or(from, |(inner, _)| inner).trim())
}

pub(super) fn tool_summary(name: &str, arg: Option<&str>) -> String {
    match arg.map(str::trim).filter(|a| !a.is_empty()) {
        Some(a) => format!("{name} {}", a.lines().next().unwrap_or_default()),
        None => name.to_string(),
    }
}
