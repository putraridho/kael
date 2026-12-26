//! Builds turns from a stream of user prompts, answers and tool calls, whichever tool wrote them.

use std::collections::HashSet;

use kael_backend::ProviderId;
use kael_shared::domain::text::strip_ansi;
use serde_json::Value;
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

/// Builds turns from a stream of user prompts, answers and tool calls. What the files say is
/// plain text here: nothing in it can move a terminal's cursor or pose as a note of Kael's.
pub(super) struct TurnBuilder {
    /// All that tools got and what [`TurnBuilder::left_out`] was told, also of turns that were
    /// taken back: Grok still gives the model some of it, and a rule that stops too much is better
    /// than one that lets a protected file through.
    inputs: String,
    /// The [`hidden_paths`] that `inputs` has already.
    named: HashSet<String>,
    provider: ProviderId,
    done: Vec<Numbered>,
    open: Option<Numbered>,
    /// The last text of the open turn's answer.
    last_said: String,
}

impl TurnBuilder {
    pub(super) fn new(provider: ProviderId) -> Self {
        Self { inputs: String::new(), named: HashSet::new(), provider, done: Vec::new(), open: None, last_said: String::new() }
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
    pub(super) fn tool(&mut self, summary: String, input: &Value) -> usize {
        self.got(input);
        let Some(Numbered { turn, .. }) = self.open.as_mut() else { return 0 };
        turn.tools.push(one_line(&summary));
        turn.tools.len() - 1
    }

    /// The model has `text` and the person's turns don't show it.
    pub(super) fn left_out(&mut self, text: &str) {
        self.inputs.push_str(text);
        self.inputs.push('\n');
        for path in hidden_paths(text) {
            if !self.named.contains(&path) {
                self.inputs.push_str(&path);
                self.inputs.push('\n');
                self.named.insert(path);
            }
        }
    }

    /// Keeps every text in what a tool got, of which a summary shows one line.
    fn got(&mut self, input: &Value) {
        match input {
            Value::String(text) => self.left_out(text),
            Value::Array(all) => all.iter().for_each(|one| self.got(one)),
            Value::Object(all) => all.values().for_each(|one| self.got(one)),
            _ => {}
        }
    }

    /// The app says later what a call was.
    pub(super) fn rename_tool(&mut self, at: usize, summary: String, input: &Value) {
        self.got(input);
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
            self.left_out(&open.turn.prompt);
        }
    }

    /// Whether there is a turn that counts whatever follows.
    pub(super) fn has_one(&self) -> bool {
        !self.done.is_empty() || self.open.as_ref().is_some_and(|open| !open.unsure || open.is_answered())
    }

    pub(super) fn finish(mut self) -> ChatNow {
        self.close();
        ChatNow { turns: self.done.into_iter().map(|t| t.turn).collect(), inputs: self.inputs, started_in: None }
    }
}

const QUOTES: [char; 3] = ['"', '\'', '`'];
/// What a command has right beside a path: `--file=a.rs`, `sort<a.rs`, `{a.rs,b.rs}`.
const MARKS: [char; 8] = ['=', '<', '>', '|', '&', ';', '{', ','];
const FILE_ADDRESS: &str = "file://";

/// Where `text` may name a path that does not stand there as a word of its own, which is all that
/// the privacy rules look at: in quotes (`read({path:"a.rs"})`), beside a mark, in the address of a
/// file, and behind the escapes of a program that wrote it.
fn hidden_paths(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    add_hidden(text, &mut found);
    if text.contains('\\') {
        let text = without_escapes(text);
        found.extend(text.lines().map(String::from));
        add_hidden(&text, &mut found);
    }
    found
}

fn add_hidden(text: &str, found: &mut Vec<String>) {
    for line in text.lines() {
        for quoted in line.split(QUOTES) {
            let is_whole = quoted.len() == line.len();
            let named = quoted.split(MARKS).filter(|named| named.len() < quoted.len());
            let pieces = Some(quoted).filter(|_| !is_whole).into_iter().chain(named).map(without_code);
            found.extend(pieces.filter(|piece| !piece.is_empty()).map(String::from));
        }
    }
    found.extend(text.split(FILE_ADDRESS).skip(1).map(|rest| {
        let path = rest.split(|c: char| c.is_whitespace() || QUOTES.contains(&c) || matches!(c, ')' | '>')).next().unwrap_or_default();
        let path = path.strip_prefix("localhost").unwrap_or(path);
        percent_decoded(path).unwrap_or_else(|| path.to_string())
    }));
}

/// `piece` without the words of a program that were cut at its ends: `).env(` between two texts in
/// quotes is a call and no file `.env`.
fn without_code(piece: &str) -> &str {
    let piece = piece.trim();
    let first = piece.split_whitespace().next().filter(|word| word.starts_with([')', ']', '}']));
    let piece = piece[first.map_or(0, str::len)..].trim_start();
    let last = piece.split_whitespace().next_back().filter(|word| word.ends_with(['(', '[']));
    piece[..piece.len() - last.map_or(0, str::len)].trim_end().trim_end_matches(['\\', '}'])
}

/// `text` as it was before a program wrote it inside quotes.
fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('\\') {
        out.push_str(before);
        let sign = after.strip_prefix('u').and_then(|hex| Some((char::from_u32(u32::from_str_radix(hex.get(..4)?, 16).ok()?)?, &hex[4..])));
        rest = if let Some((sign, rest)) = sign {
            out.push(sign);
            rest
        } else if let Some(rest) = after.strip_prefix(['n', 'r', 't']) {
            out.push('\n');
            rest
        } else {
            after
        };
    }
    out + rest
}

pub(super) fn percent_decoded(name: &str) -> Option<String> {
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
