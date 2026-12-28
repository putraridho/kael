//! Builds turns from a stream of user prompts, answers and tool calls, whichever tool wrote them.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use kael_backend::ProviderId;
use kael_shared::domain::path_text::without_a_spaced_root;
use kael_shared::domain::text::strip_ansi;
use serde_json::Value;

use super::calls;
use crate::domain::files_seen::FilesSeen;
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
    /// Where each call ran, by its id, and where those did that have none, since the model last
    /// spoke.
    ran_in: HashMap<String, Vec<String>>,
    last_ran_in: Vec<String>,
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
            ran_in: HashMap::new(),
            last_ran_in: Vec::new(),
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
        if let Some(command) = text.trim_start().strip_prefix('!') {
            self.shell_line(command);
        }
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
        self.last_ran_in.clear();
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

    /// The model has `text` and the person's turns don't show it.
    pub(super) fn left_out(&mut self, text: &str) {
        let text = &*without_a_spaced_root(Path::new(&self.project), text);
        let mut files = FilesSeen::default();
        files.text(text);
        files.result(text, &[]);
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
        let ran_in = calls::add(&mut files, &self.written_from_project(call.input), &folders);
        match call.id {
            Some(id) => _ = self.ran_in.insert(id.to_string(), ran_in),
            None => self.last_ran_in.extend(ran_in),
        }
        self.saw(&files);
    }

    /// What the call `id` gave back, or one of the last where the app names none.
    pub(super) fn result(&mut self, id: Option<&str>, text: &str) {
        let text = &*without_a_spaced_root(Path::new(&self.project), text);
        let folders = id.and_then(|id| self.ran_in.get(id)).unwrap_or(&self.last_ran_in);
        let mut files = FilesSeen::default();
        files.result(text, folders);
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
        self.close();
        self.files.write_from_project(&self.project);
        let mut turns: Vec<TurnRecord> = self.done.into_iter().map(|t| t.turn).collect();
        let mut before = FilesSeen::default();
        for files in turns.iter_mut().map(|turn| &mut turn.shown.files) {
            files.write_from_project(&self.project);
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
