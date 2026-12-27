//! `kael party`: a terminal onto the daemon's party task. It runs nothing itself,
//! so closing it stops nothing.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{Event as TermEvent, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use futures_util::StreamExt;
use kael_orchestration::interface::mcp::daemon::PartyHello;
use kael_orchestration::interface::mcp::proxy::connect_party;
use kael_turn::domain::party_event::{BoardTask, Numbered, PartyCommand, PartyEvent, PartyLine};
use kael_turn::infrastructure::party_wire::{parse_line, write_command};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use super::party_board;
use super::party_chat::{self, ChatEntry};
use crate::render::look::Look;
use crate::render::width::{clean, clean_keep_tabs, terminal_width};
use crate::render::Style;

const RECONNECT_TRIES: u32 = 5;
const WEB_LINK_ID: &str = "web1";
const NO_WEB_PAGE: &str = "this daemon has no web page; restart it";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Chat,
    Board,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenQuestion {
    pub id: String,
    pub ask: String,
    pub summary: String,
    pub choices: Vec<String>,
}

pub struct Drawer {
    pub(super) style: Style,
    /// Survives other output, so the answer's whole text is not drawn twice.
    answer: Option<(u64, String)>,
    mid_line: bool,
    /// A turn's end often repeats the note just shown; it is said once.
    last_note: Option<String>,
    /// A reconnect asks for events after this.
    pub last: u64,
    /// The daemon run `last` counts in; a reconnect names it, so a new run sends everything.
    pub epoch: String,
    pub screen: Screen,
    pub board: Vec<BoardTask>,
    pub selected: usize,
    pub current_task: Option<String>,
    pub open_questions: Vec<OpenQuestion>,
    pub show_help: bool,
    pub(super) task_dir: String,
    pub(super) task_mode: String,
    pub(super) task_status: String,
    pub(super) task_terminals: usize,
    pub(super) last_speaker: String,
    pub(super) chat_scroll: usize,
    pub(super) chat_entries: Vec<ChatEntry>,
}

impl Drawer {
    pub fn new(style: Style) -> Self {
        Self {
            style,
            answer: None,
            mid_line: false,
            last_note: None,
            last: 0,
            epoch: String::new(),
            screen: Screen::Chat,
            board: Vec::new(),
            selected: 0,
            current_task: None,
            open_questions: Vec::new(),
            show_help: false,
            task_dir: String::new(),
            task_mode: String::new(),
            task_status: String::new(),
            task_terminals: 0,
            last_speaker: "kael".into(),
            chat_scroll: 0,
            chat_entries: Vec::new(),
        }
    }

    pub fn ordered_tasks(&self) -> Vec<&BoardTask> {
        let mut out = Vec::with_capacity(self.board.len());
        for group in ["important", "suggested", "resolved"] {
            out.extend(self.board.iter().filter(|t| t.group == group));
        }
        out.extend(self.board.iter().filter(|t| !matches!(t.group.as_str(), "important" | "suggested" | "resolved")));
        out
    }

    pub fn selected_task(&self) -> Option<&BoardTask> {
        self.ordered_tasks().get(self.selected).copied()
    }

    pub fn clamp_selection(&mut self) {
        let len = self.ordered_tasks().len();
        if len == 0 {
            self.selected = 0;
        } else if self.selected >= len {
            self.selected = len - 1;
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        let len = self.ordered_tasks().len();
        if len == 0 {
            self.selected = 0;
            return;
        }
        let next = (self.selected as isize + delta).clamp(0, (len - 1) as isize);
        self.selected = next as usize;
    }

    pub fn toggle_screen(&mut self) -> Screen {
        self.screen = match self.screen {
            Screen::Chat => Screen::Board,
            Screen::Board => Screen::Chat,
        };
        self.screen
    }

    pub fn find_task<'a>(&'a self, key_or_index: &str) -> Option<&'a BoardTask> {
        let ordered = self.ordered_tasks();
        if let Ok(idx) = key_or_index.parse::<usize>() {
            if idx >= 1 {
                if let Some(task) = ordered.get(idx - 1) {
                    return Some(task);
                }
            }
        }
        ordered.into_iter().find(|t| t.task == key_or_index)
    }

    pub fn resolve_or_reopen_command(&self, id: String, target: Option<&str>) -> Option<PartyCommand> {
        let task = match target {
            Some(key) => self.find_task(key)?,
            None => self.selected_task()?,
        };
        if task.status == "resolved" {
            Some(PartyCommand::Reopen { id, task: task.task.clone() })
        } else {
            Some(PartyCommand::Resolve { id, task: task.task.clone() })
        }
    }

    /// The selected suggestion, if the selected row is one.
    pub fn selected_suggestion(&self) -> Option<&BoardTask> {
        self.selected_task().filter(|t| t.group == "suggested")
    }

    /// Clears what the chat showed, before another task's lines arrive.
    fn leave_for_chat(&mut self) {
        self.screen = Screen::Chat;
        self.show_help = false;
        self.current_task = None;
        self.last = 0;
        self.answer = None;
        self.mid_line = false;
        self.last_note = None;
        self.open_questions.clear();
        self.task_status.clear();
        self.chat_scroll = 0;
        self.chat_entries.clear();
    }

    pub fn render_board_at(&self, width: usize, height: usize) -> String {
        party_board::render_board_at(self, width, height)
    }

    pub fn render_chat_at(&self, chat_input: &str, width: usize, height: usize) -> String {
        party_chat::render_chat_at(self, chat_input, width, height)
    }

    pub fn render_board(&self) -> String {
        self.render_board_at(terminal_width(), 24)
    }

    pub fn render_question(&self, q: &OpenQuestion) -> String {
        let lk = Look::new(self.style);
        let header = format!("[{}] {}:", clean(&q.id), q.ask);
        let painted_header = if self.style.enabled {
            format!("\x1b[1m{}", lk.decide(&header))
        } else {
            header
        };
        let mut lines = vec![format!("{painted_header} {}", q.summary)];
        for (i, choice) in q.choices.iter().enumerate() {
            lines.push(format!("  {}. {}", i + 1, clean(choice)));
        }
        let hint = if self.open_questions.first().is_some_and(|first| first.id != q.id) {
            format!("  /answer {} <choice> (1.. keys answer [{}])", q.id, self.open_questions[0].id)
        } else {
            match q.choices.len() {
                0 => "  /answer <choice>".to_string(),
                1 => "  press 1 or /answer <choice>".to_string(),
                n @ 2..=9 => format!("  press 1..{n} or /answer <choice>"),
                _ => "  press 1..9 or /answer <choice>".to_string(),
            }
        };
        lines.push(lk.faint(&hint));
        lines.join("\n")
    }

    fn close(&mut self) -> &'static str {
        if std::mem::take(&mut self.mid_line) {
            "\n"
        } else {
            ""
        }
    }

    fn answer_text(&mut self, text: &str) -> String {
        if !text.is_empty() {
            self.mid_line = !text.ends_with('\n');
        }
        text.to_string()
    }

    pub fn draw(&mut self, line: &PartyLine) -> String {
        match line {
            PartyLine::Joined { task, dir, mode, last, terminals, epoch, .. } => {
                let next_task = (!task.is_empty()).then(|| task.clone());
                let task_changed = self.current_task != next_task;
                let restarted = !epoch.is_empty() && !self.epoch.is_empty() && *epoch != self.epoch;
                if !epoch.is_empty() {
                    self.epoch = epoch.clone();
                }
                self.task_dir = dir.clone();
                self.task_mode = mode.clone();
                self.task_terminals = *terminals;
                if task_changed || restarted || *last < self.last {
                    self.answer = None;
                    self.mid_line = false;
                    self.last_note = None;
                    self.open_questions.clear();
                    self.chat_entries.clear();
                    self.chat_scroll = 0;
                    self.task_status.clear();
                    self.current_task = next_task;
                    self.last = if task_changed || restarted { 0 } else { *last };
                    if restarted && !task_changed && !task.is_empty() {
                        self.chat_entries.push(ChatEntry::Warn("Kael restarted: replaying task from start, then live.".into()));
                    }
                }
                let others = match terminals.saturating_sub(1) {
                    0 => String::new(),
                    1 => ", 1 other terminal on it".into(),
                    n => format!(", {n} other terminals on it"),
                };
                let close = self.close();
                let summary = if task.is_empty() {
                    format!("Kael Party · board in {dir} · {mode} mode. Type a message or /board; /quit leaves.")
                } else {
                    format!("Kael Party · task {task} in {dir} · {mode} mode{others}. Type a message; /stop stops the turn, /quit leaves.")
                };
                let again = if restarted && !task_changed && !task.is_empty() { format!("{}\n", self.style.dim("Kael restarted: the task so far, then what is new.")) } else { String::new() };
                format!("{close}{}\n{again}", self.style.dim(&summary))
            }
            PartyLine::Board { tasks } => {
                let kept = self.selected_task().map(|t| t.task.clone());
                self.board = tasks.clone();
                match kept.and_then(|key| self.ordered_tasks().iter().position(|t| t.task == key)) {
                    Some(at) => self.selected = at,
                    None => self.clamp_selection(),
                }
                if self.screen == Screen::Board {
                    self.render_board()
                } else {
                    String::new()
                }
            }
            PartyLine::Event(Numbered { n, .. }) if *n <= self.last => String::new(),
            PartyLine::Event(Numbered { n, event, .. }) => {
                self.last = *n;
                let clean_event = cleaned(event);
                party_chat::record_event(self, &clean_event);
                self.event(&clean_event)
            }
            PartyLine::Ack { .. } => String::new(),
            PartyLine::WebLink { .. } | PartyLine::Bye { .. } => String::new(),
            PartyLine::Refused { why, .. } => {
                self.chat_entries.push(ChatEntry::Error(format!("(not done: {})", clean(why))));
                let close = self.close();
                format!("{close}{}\n", self.style.dim(&format!("  (not done: {why})")))
            }
        }
    }

    fn event(&mut self, event: &PartyEvent) -> String {
        let lk = Look::new(self.style);
        let faint = |s: &str| lk.faint(s);
        match event {
            PartyEvent::TextDelta { answer, text } => {
                if let Some((_, drawn)) = self.answer.as_mut().filter(|(open, _)| open == answer) {
                    drawn.push_str(text);
                    return self.answer_text(text);
                }
                let close = self.close();
                self.answer = Some((*answer, text.clone()));
                format!("{close}{}", self.answer_text(text))
            }
            PartyEvent::Text { answer, text } => {
                let drawn = self.answer.take().filter(|(open, _)| open == answer).map(|(_, drawn)| drawn);
                match drawn {
                    Some(drawn) if text.trim_end() == drawn.trim_end() => self.close().to_string(),
                    Some(drawn) if text.starts_with(&drawn) => {
                        let rest = &text[drawn.len()..];
                        let mut shown = self.answer_text(rest);
                        shown.push_str(self.close());
                        shown
                    }
                    Some(_) => {
                        let close = self.close();
                        let ends = if text.ends_with('\n') { "" } else { "\n" };
                        format!("{}{text}{ends}", if close.is_empty() { "\n" } else { close })
                    }
                    None => {
                        let close = self.close();
                        let ends = if text.ends_with('\n') { "" } else { "\n" };
                        format!("{close}{text}{ends}")
                    }
                }
            }
            other => {
                let shown = match other {
                    PartyEvent::User { text } => format!("{} {text}", lk.strong("›")),
                    PartyEvent::TurnStarted { .. } | PartyEvent::Terminals { .. } | PartyEvent::Todos { .. } => return String::new(),
                    PartyEvent::Status { status } => format!("{}{}", faint("  status: "), lk.paint(party_board::status_role(status), status)),
                    PartyEvent::Question { id, ask, summary, choices } => {
                        self.open_questions.retain(|q| q.id != *id);
                        self.open_questions.push(OpenQuestion {
                            id: id.clone(),
                            ask: ask.clone(),
                            summary: summary.clone(),
                            choices: choices.clone(),
                        });
                        let q = self.open_questions.last().expect("question was just pushed");
                        self.render_question(q)
                    }
                    PartyEvent::Answered { id, choice, by } => {
                        self.open_questions.retain(|q| q.id != *id);
                        faint(&format!("  answered [{id}]: {choice} ({by})"))
                    }
                    PartyEvent::QuestionWithdrawn { id } => {
                        self.open_questions.retain(|q| q.id != *id);
                        faint(&format!("  question withdrawn [{id}]"))
                    }
                    PartyEvent::Route { text, .. } => faint(&format!("  {text}")),
                    PartyEvent::Thinking { text } => faint(&format!("  thinking: {}", text.lines().next().unwrap_or_default())),
                    PartyEvent::Tool { text, .. } => faint(&format!("  · {text}")),
                    PartyEvent::Edit { path, removed, added, .. } => faint(&format!("  · edit {path} (-{} +{})", removed.len(), added.len())),
                    PartyEvent::ToolResult { ok: false, text, .. } => lk.alert(&format!("  ✗ {}", text.lines().next().unwrap_or_default())),
                    PartyEvent::ToolResult { .. } => return String::new(),
                    PartyEvent::Hint { text } | PartyEvent::Note { text } => faint(&format!("  {text}")),
                    PartyEvent::Failover { text, answer: Some(_), .. } => lk.decide(&format!("  {text} (the text above was taken back)")),
                    PartyEvent::Failover { text, .. } => lk.decide(&format!("  {text}")),
                    PartyEvent::Moved { text, .. } => faint(&format!("  → {text}")),
                    PartyEvent::SubAgent { agent_id, nickname, state, .. } => faint(&format!("  · agent {} {state}", nickname.as_deref().unwrap_or(agent_id))),
                    PartyEvent::BackgroundGroup { command, .. } => faint(&format!("  · left running: {command}")),
                    PartyEvent::Steered { text } => faint(&format!("  (added to the turn: {text})")),
                    PartyEvent::TurnEnded { status, .. } if status == "answered" => return self.close().to_string(),
                    PartyEvent::TurnEnded { status, text, .. } => {
                        let (status_s, why) = (status.replace('_', " "), text.lines().next().unwrap_or_default());
                        let line = match self.last_note.take() {
                            Some(note) if note == why => format!("  turn {status_s}"),
                            _ => format!("  turn {status_s}: {why}"),
                        };
                        if matches!(status.as_str(), "failed" | "no_route") {
                            lk.alert(&line)
                        } else {
                            faint(&line)
                        }
                    }
                    PartyEvent::TextDelta { .. } | PartyEvent::Text { .. } => unreachable!("drawn above"),
                };
                if let PartyEvent::Hint { text } | PartyEvent::Note { text } = other {
                    self.last_note = Some(text.lines().next().unwrap_or_default().to_string());
                }
                let close = self.close();
                format!("{close}{shown}\n")
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Typed {
    Send(String),
    Stop,
    Quit,
    Board,
    New(String),
    Open(String),
    Resolve(Option<String>),
    Reopen(Option<String>),
    Answer(String),
    Accept(Option<String>),
    Dismiss(Option<String>),
    Nothing,
}

fn split_cmd<'a>(trimmed: &'a str, name: &str) -> Option<&'a str> {
    let rest = trimmed.strip_prefix(name)?;
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest.trim())
    } else {
        None
    }
}

pub fn typed(line: &str) -> Typed {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Typed::Nothing;
    }
    if trimmed == "/stop" {
        return Typed::Stop;
    }
    if matches!(trimmed, "/quit" | "/exit") {
        return Typed::Quit;
    }
    if trimmed == "/board" {
        return Typed::Board;
    }
    if let Some(arg) = split_cmd(trimmed, "/new") {
        return if arg.is_empty() { Typed::Nothing } else { Typed::New(arg.to_string()) };
    }
    if let Some(arg) = split_cmd(trimmed, "/open") {
        return if arg.is_empty() { Typed::Nothing } else { Typed::Open(arg.to_string()) };
    }
    if let Some(arg) = split_cmd(trimmed, "/resolve") {
        return Typed::Resolve((!arg.is_empty()).then(|| arg.to_string()));
    }
    if let Some(arg) = split_cmd(trimmed, "/reopen") {
        return Typed::Reopen((!arg.is_empty()).then(|| arg.to_string()));
    }
    if let Some(arg) = split_cmd(trimmed, "/accept") {
        return Typed::Accept((!arg.is_empty()).then(|| arg.to_string()));
    }
    if let Some(arg) = split_cmd(trimmed, "/dismiss") {
        return Typed::Dismiss((!arg.is_empty()).then(|| arg.to_string()));
    }
    if let Some(arg) = split_cmd(trimmed, "/answer") {
        return if arg.is_empty() { Typed::Nothing } else { Typed::Answer(arg.to_string()) };
    }
    Typed::Send(trimmed.to_string())
}

#[derive(Debug, PartialEq, Eq)]
enum CommandAction {
    Send(PartyCommand),
    ShowBoard,
    LocalNote(String),
    Quit,
    Nothing,
}

fn next_cmd_id(next_id: &mut u64) -> String {
    let id = format!("c{next_id}");
    *next_id += 1;
    id
}

fn resolve_choice(q: &OpenQuestion, choice: &str) -> String {
    if !q.choices.iter().any(|c| c == choice) {
        choice
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| q.choices.get(i))
            .cloned()
            .unwrap_or_else(|| choice.to_string())
    } else {
        choice.to_string()
    }
}

const NO_SUGGESTION: &str = "no suggestion selected: /accept <number> or /dismiss <number>";

/// The task a `/accept` or `/dismiss` names: a board number or key, else the selected suggestion.
fn suggestion_target(drawer: &Drawer, target: Option<String>) -> Option<String> {
    match target {
        Some(key) => Some(drawer.find_task(&key).map_or(key, |t| t.task.clone())),
        None => drawer.selected_suggestion().map(|t| t.task.clone()),
    }
}

fn command_from_typed(action: Typed, drawer: &Drawer, dir: &Path, next_id: &mut u64) -> CommandAction {
    match action {
        Typed::Quit => CommandAction::Quit,
        Typed::Nothing => CommandAction::Nothing,
        Typed::Board => CommandAction::ShowBoard,
        Typed::Stop => CommandAction::Send(PartyCommand::Stop { id: next_cmd_id(next_id) }),
        Typed::Send(text) => {
            let id = next_cmd_id(next_id);
            if drawer.current_task.is_some() {
                CommandAction::Send(PartyCommand::Send { id, text })
            } else {
                CommandAction::Send(PartyCommand::NewTask { id, dir: dir.display().to_string(), text })
            }
        }
        Typed::New(text) => CommandAction::Send(PartyCommand::NewTask {
            id: next_cmd_id(next_id),
            dir: dir.display().to_string(),
            text,
        }),
        Typed::Open(target) => {
            let task = drawer.find_task(&target).map(|t| t.task.clone()).unwrap_or(target);
            CommandAction::Send(PartyCommand::Open { id: next_cmd_id(next_id), task })
        }
        Typed::Resolve(target) => {
            let task = match target.as_deref() {
                Some(key) => drawer.find_task(key).map(|t| t.task.clone()).unwrap_or_else(|| key.to_string()),
                None => match drawer.selected_task().map(|t| t.task.clone()).or_else(|| drawer.current_task.clone()) {
                    Some(t) => t,
                    None => return CommandAction::Nothing,
                },
            };
            CommandAction::Send(PartyCommand::Resolve { id: next_cmd_id(next_id), task })
        }
        Typed::Reopen(target) => {
            let task = match target.as_deref() {
                Some(key) => drawer.find_task(key).map(|t| t.task.clone()).unwrap_or_else(|| key.to_string()),
                None => match drawer.selected_task().map(|t| t.task.clone()).or_else(|| drawer.current_task.clone()) {
                    Some(t) => t,
                    None => return CommandAction::Nothing,
                },
            };
            CommandAction::Send(PartyCommand::Reopen { id: next_cmd_id(next_id), task })
        }
        Typed::Accept(target) => match suggestion_target(drawer, target) {
            Some(task) => CommandAction::Send(PartyCommand::Accept { id: next_cmd_id(next_id), task }),
            None => CommandAction::LocalNote(NO_SUGGESTION.into()),
        },
        Typed::Dismiss(target) => match suggestion_target(drawer, target) {
            Some(task) => CommandAction::Send(PartyCommand::Dismiss { id: next_cmd_id(next_id), task }),
            None => CommandAction::LocalNote(NO_SUGGESTION.into()),
        },
        Typed::Answer(arg) => {
            if drawer.open_questions.is_empty() {
                return CommandAction::LocalNote("no open question to answer".into());
            }
            let first_q = &drawer.open_questions[0];
            match arg.split_once(char::is_whitespace) {
                Some((first, rest)) => {
                    let rest = rest.trim_start();
                    if !rest.is_empty() {
                        if let Some(q) = drawer.open_questions.iter().find(|q| q.id == first) {
                            return CommandAction::Send(PartyCommand::Answer {
                                id: next_cmd_id(next_id),
                                question: q.id.clone(),
                                choice: resolve_choice(q, rest),
                            });
                        }
                    }
                    if first_q.choices.iter().any(|c| c == &arg) || first_q.choices.is_empty() {
                        CommandAction::Send(PartyCommand::Answer {
                            id: next_cmd_id(next_id),
                            question: first_q.id.clone(),
                            choice: resolve_choice(first_q, &arg),
                        })
                    } else {
                        CommandAction::LocalNote(format!("no open question [{first}]"))
                    }
                }
                None => CommandAction::Send(PartyCommand::Answer {
                    id: next_cmd_id(next_id),
                    question: first_q.id.clone(),
                    choice: resolve_choice(first_q, &arg),
                }),
            }
        }
    }
}

struct RawModeGuard;

impl RawModeGuard {
    fn enter() -> std::io::Result<Self> {
        crossterm::terminal::enable_raw_mode()?;
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x1b[?1049h\x1b[?25l");
        let _ = out.flush();
        Ok(Self)
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x1b[?25h\x1b[?1049l");
        let _ = out.flush();
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// `event` with every escape sequence and control character (but newlines and tabs) taken out of the
/// text it carries: model output, tool output and file names reach the terminal as text,
/// never as commands to it. Question choices stay as sent, so answering still matches them.
fn cleaned(event: &PartyEvent) -> PartyEvent {
    let c = |s: &String| clean_keep_tabs(s).into_owned();
    let co = |s: &Option<String>| s.as_ref().map(c);
    match event {
        PartyEvent::User { text } => PartyEvent::User { text: c(text) },
        PartyEvent::Route { text, provider, model } => PartyEvent::Route { text: c(text), provider: co(provider), model: co(model) },
        PartyEvent::TextDelta { answer, text } => PartyEvent::TextDelta { answer: *answer, text: c(text) },
        PartyEvent::Text { answer, text } => PartyEvent::Text { answer: *answer, text: c(text) },
        PartyEvent::Thinking { text } => PartyEvent::Thinking { text: c(text) },
        PartyEvent::Tool { call, text } => PartyEvent::Tool { call: call.clone(), text: c(text) },
        PartyEvent::Edit { call, path, removed, added } => PartyEvent::Edit { call: call.clone(), path: c(path), removed: removed.clone(), added: added.clone() },
        PartyEvent::ToolResult { call, ok, text, exit } => PartyEvent::ToolResult { call: call.clone(), ok: *ok, text: c(text), exit: *exit },
        PartyEvent::Hint { text } => PartyEvent::Hint { text: c(text) },
        PartyEvent::Note { text } => PartyEvent::Note { text: c(text) },
        PartyEvent::Failover { text, will_retry, discarded, answer, provider, model } => PartyEvent::Failover {
            text: c(text),
            will_retry: *will_retry,
            discarded: *discarded,
            answer: *answer,
            provider: co(provider),
            model: co(model),
        },
        PartyEvent::Moved { text, dropped } => PartyEvent::Moved { text: c(text), dropped: *dropped },
        PartyEvent::SubAgent { agent_id, nickname, model, prompt, state, message } => PartyEvent::SubAgent {
            agent_id: c(agent_id),
            nickname: co(nickname),
            model: co(model),
            prompt: co(prompt),
            state: c(state),
            message: co(message),
        },
        PartyEvent::BackgroundGroup { pgid, command } => PartyEvent::BackgroundGroup { pgid: *pgid, command: c(command) },
        PartyEvent::Steered { text } => PartyEvent::Steered { text: c(text) },
        PartyEvent::TurnEnded { turn, status, text } => PartyEvent::TurnEnded { turn: *turn, status: c(status), text: c(text) },
        PartyEvent::Status { status } => PartyEvent::Status { status: c(status) },
        PartyEvent::Question { id, ask, summary, choices } => PartyEvent::Question { id: id.clone(), ask: c(ask), summary: c(summary), choices: choices.clone() },
        PartyEvent::Answered { id, choice, by } => PartyEvent::Answered { id: c(id), choice: c(choice), by: c(by) },
        PartyEvent::QuestionWithdrawn { id } => PartyEvent::QuestionWithdrawn { id: c(id) },
        PartyEvent::TurnStarted { .. } | PartyEvent::Todos { .. } | PartyEvent::Terminals { .. } => event.clone(),
    }
}

fn write_tty(out: &mut impl Write, text: &str, raw: bool) {
    if raw {
        let normalized = text.replace("\r\n", "\n").replace('\n', "\r\n");
        let _ = out.write_all(normalized.as_bytes());
    } else {
        let _ = out.write_all(text.as_bytes());
    }
    let _ = out.flush();
}

fn board_dimensions() -> (usize, usize) {
    crossterm::terminal::size()
        .ok()
        .filter(|&(w, h)| w > 0 && h > 0)
        .map(|(w, h)| (w as usize, h as usize))
        .unwrap_or_else(|| (terminal_width(), 24))
}

fn draw_board_screen(out: &mut impl Write, drawer: &Drawer, dir: &Path, new_prompt: Option<&str>) {
    let (w, h) = board_dimensions();
    let board_h = if new_prompt.is_some() && w >= 40 && h >= 10 {
        h.saturating_sub(5).max(10)
    } else {
        h
    };
    let mut body = drawer.render_board_at(w, board_h);
    if let Some(buf) = new_prompt.filter(|_| w >= 40 && h >= 10) {
        body.push_str(&party_board::render_new_task_composer(&dir.display().to_string(), buf, w, &Look::new(drawer.style)));
    }
    let screen = format!("\x1b[?2026h\x1b[H\x1b[J{body}\x1b[?2026l");
    write_tty(out, &screen, true);
}

fn draw_chat_screen(out: &mut impl Write, drawer: &Drawer, chat_input: &str) {
    let (w, h) = board_dimensions();
    let frame = drawer.render_chat_at(chat_input, w, h);
    let screen = format!("\x1b[?2026h\x1b[H\x1b[J{frame}\x1b[?2026l");
    write_tty(out, &screen, true);
}

enum KeyOutcome {
    Continue,
    Quit,
    Send(PartyCommand),
}

fn handle_new_prompt_key(
    key: KeyEvent,
    drawer: &mut Drawer,
    dir: &Path,
    next_id: &mut u64,
    new_prompt: &mut Option<String>,
    out: &mut impl Write,
) -> KeyOutcome {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let Some(buf) = new_prompt.as_mut() else {
        return KeyOutcome::Continue;
    };
    match key.code {
        KeyCode::Char('c') | KeyCode::Char('d') if ctrl => return KeyOutcome::Quit,
        KeyCode::Esc => {
            *new_prompt = None;
            draw_board_screen(out, drawer, dir, None);
        }
        KeyCode::Backspace => {
            buf.pop();
            draw_board_screen(out, drawer, dir, Some(buf));
        }
        KeyCode::Enter => {
            let text = buf.trim().to_string();
            *new_prompt = None;
            if text.is_empty() {
                draw_board_screen(out, drawer, dir, None);
            } else {
                drawer.leave_for_chat();
                draw_chat_screen(out, drawer, "");
                return KeyOutcome::Send(PartyCommand::NewTask {
                    id: next_cmd_id(next_id),
                    dir: dir.display().to_string(),
                    text,
                });
            }
        }
        KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
            buf.push(c);
            draw_board_screen(out, drawer, dir, Some(buf));
        }
        _ => {}
    }
    KeyOutcome::Continue
}

fn handle_board_key(
    key: KeyEvent,
    drawer: &mut Drawer,
    dir: &Path,
    next_id: &mut u64,
    new_prompt: &mut Option<String>,
    chat_input: &str,
    out: &mut impl Write,
) -> KeyOutcome {
    if new_prompt.is_some() {
        return handle_new_prompt_key(key, drawer, dir, next_id, new_prompt, out);
    }
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if drawer.show_help {
        return match key.code {
            KeyCode::Char('c') | KeyCode::Char('d') if ctrl => KeyOutcome::Quit,
            KeyCode::Char('?') | KeyCode::Esc | KeyCode::Char('q') => {
                drawer.show_help = false;
                draw_board_screen(out, drawer, dir, None);
                KeyOutcome::Continue
            }
            _ => KeyOutcome::Continue,
        };
    }

    match key.code {
        KeyCode::Char('q') | KeyCode::Char('c') | KeyCode::Char('d') if key.code == KeyCode::Char('q') || ctrl => KeyOutcome::Quit,
        KeyCode::Char('?') => {
            drawer.show_help = true;
            draw_board_screen(out, drawer, dir, None);
            KeyOutcome::Continue
        }
        KeyCode::Char('b') if ctrl => {
            drawer.toggle_screen();
            draw_chat_screen(out, drawer, chat_input);
            KeyOutcome::Continue
        }
        KeyCode::Up | KeyCode::Char('k') => {
            drawer.move_selection(-1);
            draw_board_screen(out, drawer, dir, None);
            KeyOutcome::Continue
        }
        KeyCode::Down | KeyCode::Char('j') => {
            drawer.move_selection(1);
            draw_board_screen(out, drawer, dir, None);
            KeyOutcome::Continue
        }
        KeyCode::Enter => {
            if drawer.selected_suggestion().is_some() {
                return KeyOutcome::Continue;
            }
            let Some(task) = drawer.selected_task().map(|t| t.task.clone()) else {
                return KeyOutcome::Continue;
            };
            drawer.leave_for_chat();
            draw_chat_screen(out, drawer, "");
            KeyOutcome::Send(PartyCommand::Open { id: next_cmd_id(next_id), task })
        }
        KeyCode::Char('a') => {
            let Some(task) = drawer.selected_suggestion().map(|t| t.task.clone()) else {
                return KeyOutcome::Continue;
            };
            drawer.leave_for_chat();
            draw_chat_screen(out, drawer, "");
            KeyOutcome::Send(PartyCommand::Accept { id: next_cmd_id(next_id), task })
        }
        KeyCode::Char('x') => match drawer.selected_suggestion() {
            Some(t) => KeyOutcome::Send(PartyCommand::Dismiss { id: next_cmd_id(next_id), task: t.task.clone() }),
            None => KeyOutcome::Continue,
        },
        KeyCode::Char('r') => {
            let id = next_cmd_id(next_id);
            match drawer.resolve_or_reopen_command(id, None) {
                Some(cmd) => KeyOutcome::Send(cmd),
                None => KeyOutcome::Continue,
            }
        }
        KeyCode::Char('n') => {
            *new_prompt = Some(String::new());
            draw_board_screen(out, drawer, dir, Some(""));
            KeyOutcome::Continue
        }
        _ => KeyOutcome::Continue,
    }
}

fn handle_chat_key(
    key: KeyEvent,
    drawer: &mut Drawer,
    dir: &Path,
    next_id: &mut u64,
    chat_input: &mut String,
    out: &mut impl Write,
) -> KeyOutcome {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Char('b') if ctrl => {
            drawer.toggle_screen();
            draw_board_screen(out, drawer, dir, None);
            KeyOutcome::Continue
        }
        KeyCode::Char('c') | KeyCode::Char('d') if ctrl => {
            if chat_input.is_empty() {
                KeyOutcome::Quit
            } else {
                chat_input.clear();
                draw_chat_screen(out, drawer, chat_input);
                KeyOutcome::Continue
            }
        }
        KeyCode::PageUp => {
            drawer.chat_scroll = drawer.chat_scroll.saturating_add(10);
            draw_chat_screen(out, drawer, chat_input);
            KeyOutcome::Continue
        }
        KeyCode::PageDown => {
            drawer.chat_scroll = drawer.chat_scroll.saturating_sub(10);
            draw_chat_screen(out, drawer, chat_input);
            KeyOutcome::Continue
        }
        KeyCode::End if chat_input.is_empty() => {
            drawer.chat_scroll = 0;
            draw_chat_screen(out, drawer, chat_input);
            KeyOutcome::Continue
        }
        KeyCode::Esc => KeyOutcome::Send(PartyCommand::Stop { id: next_cmd_id(next_id) }),
        KeyCode::Backspace => {
            chat_input.pop();
            draw_chat_screen(out, drawer, chat_input);
            KeyOutcome::Continue
        }
        KeyCode::Enter => {
            let line = std::mem::take(chat_input);
            match command_from_typed(typed(&line), drawer, dir, next_id) {
                CommandAction::Quit => KeyOutcome::Quit,
                CommandAction::ShowBoard => {
                    drawer.screen = Screen::Board;
                    draw_board_screen(out, drawer, dir, None);
                    KeyOutcome::Continue
                }
                CommandAction::LocalNote(note) => {
                    drawer.chat_entries.push(ChatEntry::Meta(note));
                    draw_chat_screen(out, drawer, chat_input);
                    KeyOutcome::Continue
                }
                CommandAction::Send(cmd) => {
                    drawer.chat_scroll = 0;
                    draw_chat_screen(out, drawer, chat_input);
                    KeyOutcome::Send(cmd)
                }
                CommandAction::Nothing => {
                    draw_chat_screen(out, drawer, chat_input);
                    KeyOutcome::Continue
                }
            }
        }
        KeyCode::Char(c @ '1'..='9')
            if !ctrl
                && !key.modifiers.contains(KeyModifiers::ALT)
                && chat_input.is_empty()
                && drawer
                    .open_questions
                    .first()
                    .is_some_and(|q| ((c as usize) - ('1' as usize)) < q.choices.len()) =>
        {
            let idx = (c as usize) - ('1' as usize);
            let q = &drawer.open_questions[0];
            KeyOutcome::Send(PartyCommand::Answer {
                id: next_cmd_id(next_id),
                question: q.id.clone(),
                choice: q.choices[idx].clone(),
            })
        }
        KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
            chat_input.push(c);
            draw_chat_screen(out, drawer, chat_input);
            KeyOutcome::Continue
        }
        _ => KeyOutcome::Continue,
    }
}

async fn next_tty_event(stream: &mut Option<EventStream>) -> Option<std::io::Result<TermEvent>> {
    match stream {
        Some(events) => events.next().await,
        None => std::future::pending().await,
    }
}

async fn next_piped_line(rx: &mut Option<tokio::sync::mpsc::UnboundedReceiver<String>>) -> Option<String> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

fn delegate_bin() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    kael_orchestration::domain::orchestration_gate::Setup::detect(Some(PathBuf::new()), kael_shared::infrastructure::env_file::lookup("JEV_DELEGATE_BIN"), exe.as_deref(), &|p| p.is_file())?.bin
}

/// A plain thread, not Tokio's stdin: the runtime waits on that read at exit, so `/quit`
/// would hang until one more line was typed.
fn typed_lines() -> tokio::sync::mpsc::UnboundedReceiver<String> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

fn is_loopback_party_url(url: &str) -> bool {
    let Some(port) = url.strip_prefix("http://127.0.0.1:").and_then(|rest| rest.strip_suffix('/')) else {
        return false;
    };
    !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p > 0)
}

fn sanitize_single_line(text: &str) -> String {
    clean(text).replace(['\r', '\n'], " ")
}

async fn request_web_link<R, W>(read: R, mut write: W, timeout: Duration) -> Result<(String, String), String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let payload = format!("{}\n", write_command(&PartyCommand::WebLink { id: WEB_LINK_ID.into() }));
    let wait = async {
        write.write_all(payload.as_bytes()).await.map_err(|_| NO_WEB_PAGE.to_string())?;
        write.flush().await.map_err(|_| NO_WEB_PAGE.to_string())?;
        let mut lines = read.lines();
        while let Some(text) = lines.next_line().await.map_err(|_| NO_WEB_PAGE.to_string())? {
            match parse_line(&text) {
                Some(PartyLine::WebLink { id, url, code }) if id == WEB_LINK_ID => {
                    if !is_loopback_party_url(&url) || code.is_empty() || code.chars().any(char::is_control) {
                        return Err("daemon returned an invalid web link".into());
                    }
                    return Ok((url, code));
                }
                Some(PartyLine::Refused { id, why }) if id == WEB_LINK_ID => {
                    return if why == "unknown command" {
                        Err(NO_WEB_PAGE.to_string())
                    } else {
                        Err(why)
                    };
                }
                _ => {}
            }
        }
        Err(NO_WEB_PAGE.to_string())
    };
    tokio::time::timeout(timeout, wait).await.unwrap_or_else(|_| Err(NO_WEB_PAGE.to_string()))
}

fn browser_command_args(url: &str) -> (&'static str, Vec<String>) {
    browser_command_args_for(std::env::consts::OS, url)
}

fn browser_command_args_for(os: &str, url: &str) -> (&'static str, Vec<String>) {
    match os {
        "macos" => ("open", vec![url.to_string()]),
        "windows" => ("cmd", vec!["/C".into(), "start".into(), String::new(), url.to_string()]),
        _ => ("xdg-open", vec![url.to_string()]),
    }
}

fn open_browser(url: &str) {
    if !is_loopback_party_url(url) {
        return;
    }
    let (program, args) = browser_command_args(url);
    let _ = std::process::Command::new(program)
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// `mode`: the name of the one given with `--mode`, or empty.
pub async fn party_web_command(dir: &Path, mode: &str) -> i32 {
    let Some(state) = kael_shared::infrastructure::jsonl_log::state_dir() else {
        eprintln!("kael party: no state folder (HOME is not set)");
        return 1;
    };
    let Some(bin) = delegate_bin() else {
        eprintln!("kael party: the delegate_mcp program was not found beside kael (set JEV_DELEGATE_BIN to its path)");
        return 1;
    };
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let hello = PartyHello { after: 0, mode: mode.to_string(), epoch: String::new() };
    let Some((read, write)) = connect_party(&state, &dir, None, hello, &bin).await else {
        eprintln!("kael party: the daemon cannot be reached");
        return 1;
    };
    match request_web_link(read, write, Duration::from_secs(5)).await {
        Ok((url, code)) => {
            println!("{}\nCode: {}", sanitize_single_line(&url), sanitize_single_line(&code));
            open_browser(&url);
            0
        }
        Err(msg) => {
            eprintln!("kael party: {}", sanitize_single_line(&msg));
            1
        }
    }
}

/// `mode`: the name of the one given with `--mode`, or empty: a task then keeps its own.
pub async fn party_command(dir: &Path, mode: &str, style: Style) -> i32 {
    if kael_backend::is_in_a_turn() {
        eprintln!("kael party: {}", crate::repl::session::IN_A_TURN);
        return 1;
    }
    let Some(state) = kael_shared::infrastructure::jsonl_log::state_dir() else {
        eprintln!("kael party: no state folder (HOME is not set)");
        return 1;
    };
    let Some(bin) = delegate_bin() else {
        eprintln!("kael party: the delegate_mcp program was not found beside kael (set JEV_DELEGATE_BIN to its path)");
        return 1;
    };
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let _raw_guard = if std::io::stdin().is_terminal() { RawModeGuard::enter().ok() } else { None };
    let is_raw = _raw_guard.is_some();
    let mut tty_events = is_raw.then(EventStream::new);
    let mut typed_rx = (!is_raw).then(typed_lines);
    let mut drawer = Drawer::new(style);
    if is_raw {
        drawer.screen = Screen::Board;
    }
    let mut next_id = 0u64;
    let mut tries = 0;
    let mut chat_input = String::new();
    let mut new_prompt: Option<String> = None;
    loop {
        let hello = PartyHello { after: drawer.last, mode: mode.to_string(), epoch: drawer.epoch.clone() };
        let Some((read, mut write)) = connect_party(&state, &dir, drawer.current_task.clone(), hello, &bin).await else {
            tries += 1;
            if tries > RECONNECT_TRIES {
                eprintln!("kael party: the daemon cannot be reached");
                return 1;
            }
            tokio::time::sleep(Duration::from_millis(300 * u64::from(tries))).await;
            continue;
        };
        tries = 0;
        let mut lines = read.lines();
        let mut out = std::io::stdout();
        let lost = loop {
            tokio::select! {
                line = lines.next_line() => match line {
                    Ok(Some(text)) => {
                        let Some(line) = parse_line(&text) else { continue };
                        let shown = drawer.draw(&line);
                        if is_raw {
                            match drawer.screen {
                                Screen::Board => draw_board_screen(&mut out, &drawer, &dir, new_prompt.as_deref()),
                                Screen::Chat => draw_chat_screen(&mut out, &drawer, &chat_input),
                            }
                        } else if !shown.is_empty() {
                            write_tty(&mut out, &shown, false);
                        }
                    }
                    _ => break true,
                },
                event = next_tty_event(&mut tty_events) => {
                    let key = match event {
                        Some(Ok(TermEvent::Resize(_, _))) => {
                            match drawer.screen {
                                Screen::Board => draw_board_screen(&mut out, &drawer, &dir, new_prompt.as_deref()),
                                Screen::Chat => draw_chat_screen(&mut out, &drawer, &chat_input),
                            }
                            continue;
                        }
                        Some(Ok(TermEvent::Key(key))) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => key,
                        _ => continue,
                    };
                    let outcome = match drawer.screen {
                        Screen::Board => handle_board_key(key, &mut drawer, &dir, &mut next_id, &mut new_prompt, &chat_input, &mut out),
                        Screen::Chat => handle_chat_key(key, &mut drawer, &dir, &mut next_id, &mut chat_input, &mut out),
                    };
                    match outcome {
                        KeyOutcome::Continue => {}
                        KeyOutcome::Quit => break false,
                        KeyOutcome::Send(cmd) => {
                            if write.write_all(format!("{}\n", write_command(&cmd)).as_bytes()).await.is_err() {
                                break true;
                            }
                        }
                    }
                }
                typed_line = next_piped_line(&mut typed_rx) => {
                    let Some(typed_line) = typed_line else { break false };
                    match command_from_typed(typed(&typed_line), &drawer, &dir, &mut next_id) {
                        CommandAction::Quit => break false,
                        CommandAction::Nothing => continue,
                        CommandAction::ShowBoard => {
                            drawer.screen = Screen::Board;
                            write_tty(&mut out, &drawer.render_board(), false);
                        }
                        CommandAction::LocalNote(note) => {
                            write_tty(&mut out, &format!("{}\n", style.dim(&format!("  {note}"))), false);
                        }
                        CommandAction::Send(cmd) => {
                            if matches!(cmd, PartyCommand::Open { .. } | PartyCommand::NewTask { .. }) {
                                drawer.screen = Screen::Chat;
                            }
                            if matches!(cmd, PartyCommand::Accept { .. }) {
                                drawer.leave_for_chat();
                            }
                            if write.write_all(format!("{}\n", write_command(&cmd)).as_bytes()).await.is_err() {
                                break true;
                            }
                        }
                    }
                }
            }
        };
        if !lost {
            return 0;
        }
        if is_raw {
            drawer.chat_entries.push(ChatEntry::Warn("connection to daemon lost; reconnecting…".into()));
            match drawer.screen {
                Screen::Board => draw_board_screen(&mut out, &drawer, &dir, new_prompt.as_deref()),
                Screen::Chat => draw_chat_screen(&mut out, &drawer, &chat_input),
            }
        } else {
            write_tty(&mut out, &format!("\n{}\n", style.dim("  (the connection to the daemon was lost; joining again)")), false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(n: u64, event: PartyEvent) -> PartyLine {
        PartyLine::Event(Numbered { task: "t".into(), n, at_ms: 0, event })
    }

    fn drawn(lines: &[PartyLine]) -> String {
        let mut drawer = Drawer::new(Style::off());
        lines.iter().map(|l| drawer.draw(l)).collect()
    }

    fn board_task(task: &str, title: &str, status: &str, group: &str) -> BoardTask {
        BoardTask {
            task: task.into(),
            title: title.into(),
            dir: "/repo".into(),
            status: status.into(),
            group: group.into(),
            updated_ms: 0,
            prompt: (group == "suggested").then(|| format!("Prompt of {title}")),
        }
    }

    fn board_key(drawer: &mut Drawer, code: KeyCode) -> (KeyOutcome, String) {
        let (mut next_id, mut new_prompt, mut out) = (0u64, None, Vec::new());
        let outcome = handle_board_key(KeyEvent::new(code, KeyModifiers::NONE), drawer, Path::new("/repo"), &mut next_id, &mut new_prompt, "", &mut out);
        (outcome, String::from_utf8(out).unwrap())
    }

    #[test]
    fn a_selected_suggestion_shows_its_whole_text_before_it_can_be_accepted() {
        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        let mut deps = board_task("s1", "Weekly deps", "suggested", "suggested");
        deps.prompt = Some("Update the dependencies.\nThen run the tests.\x1b[8mhidden".into());
        drawer.draw(&PartyLine::Board { tasks: vec![board_task("t1", "First", "working", "important"), deps] });
        assert!(!drawer.render_board().contains("Update the dependencies."), "only the selected suggestion is shown");
        drawer.move_selection(1);
        let shown = drawer.render_board();
        assert!(shown.contains("Update the dependencies.\n") && shown.contains("Then run the tests.") && shown.contains("a accept"), "{shown}");
        assert!(!shown.contains('\x1b'), "escape codes in the text are removed: {shown:?}");
    }

    #[test]
    fn keys_on_a_suggestion_accept_or_dismiss_it_and_enter_never_opens_it() {
        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        drawer.board = vec![board_task("s1", "Weekly deps", "suggested", "suggested"), board_task("t1", "First", "working", "resolved")];
        assert!(matches!(board_key(&mut drawer, KeyCode::Enter).0, KeyOutcome::Continue));
        assert_eq!(drawer.screen, Screen::Board);
        assert!(matches!(board_key(&mut drawer, KeyCode::Char('x')).0, KeyOutcome::Send(PartyCommand::Dismiss { ref task, .. }) if task == "s1"));
        assert!(matches!(board_key(&mut drawer, KeyCode::Char('a')).0, KeyOutcome::Send(PartyCommand::Accept { ref task, .. }) if task == "s1"));
        assert_eq!(drawer.screen, Screen::Chat, "accepting opens the chat for the task's first turn");
        drawer.screen = Screen::Board;
        drawer.move_selection(1);
        assert!(matches!(board_key(&mut drawer, KeyCode::Char('a')).0, KeyOutcome::Continue), "a does nothing on a task that is no suggestion");
    }

    #[test]
    fn the_selection_stays_on_its_task_when_a_suggestion_arrives_above_it() {
        let mut drawer = Drawer::new(Style::off());
        drawer.draw(&PartyLine::Board { tasks: vec![board_task("t1", "First", "working", "important"), board_task("r1", "Old", "resolved", "resolved")] });
        drawer.move_selection(1);
        drawer.draw(&PartyLine::Board {
            tasks: vec![board_task("t1", "First", "working", "important"), board_task("s1", "New", "suggested", "suggested"), board_task("r1", "Old", "resolved", "resolved")],
        });
        assert_eq!(drawer.selected_task().map(|t| t.task.as_str()), Some("r1"));
    }

    #[test]
    fn accept_and_dismiss_can_be_typed_with_a_number_or_on_the_selection() {
        assert_eq!(typed("/accept 2"), Typed::Accept(Some("2".into())));
        assert_eq!(typed("/dismiss"), Typed::Dismiss(None));
        let mut drawer = Drawer::new(Style::off());
        drawer.board = vec![board_task("t1", "First", "working", "important"), board_task("s1", "Deps", "suggested", "suggested")];
        let mut next_id = 0;
        assert_eq!(
            command_from_typed(typed("/accept 2"), &drawer, Path::new("/repo"), &mut next_id),
            CommandAction::Send(PartyCommand::Accept { id: "c0".into(), task: "s1".into() })
        );
        assert_eq!(command_from_typed(typed("/dismiss"), &drawer, Path::new("/repo"), &mut next_id), CommandAction::LocalNote(NO_SUGGESTION.into()));
        drawer.move_selection(1);
        assert_eq!(
            command_from_typed(typed("/dismiss"), &drawer, Path::new("/repo"), &mut next_id),
            CommandAction::Send(PartyCommand::Dismiss { id: "c1".into(), task: "s1".into() })
        );
    }

    #[test]
    fn pieces_are_drawn_as_they_come_and_the_whole_text_only_ends_the_line() {
        let shown = drawn(&[
            event(1, PartyEvent::User { text: "hi".into() }),
            event(2, PartyEvent::TextDelta { answer: 1, text: "Hel".into() }),
            event(3, PartyEvent::TextDelta { answer: 1, text: "lo".into() }),
            event(4, PartyEvent::Text { answer: 1, text: "Hello".into() }),
            event(5, PartyEvent::Tool { call: None, text: "Bash ls".into() }),
        ]);
        assert_eq!(shown, "› hi\nHello\n  · Bash ls\n");
    }

    #[test]
    fn a_tool_call_in_the_middle_of_an_answer_starts_on_its_own_line() {
        let shown = drawn(&[event(1, PartyEvent::TextDelta { answer: 1, text: "Let me look".into() }), event(2, PartyEvent::Tool { call: None, text: "Read a.rs".into() }), event(3, PartyEvent::TextDelta { answer: 2, text: "Done".into() })]);
        assert_eq!(shown, "Let me look\n  · Read a.rs\nDone");
    }

    #[test]
    fn an_event_that_shows_nothing_does_not_make_the_whole_text_drawn_again() {
        let shown = drawn(&[
            event(1, PartyEvent::TextDelta { answer: 1, text: "1. one\n".into() }),
            event(2, PartyEvent::Terminals { count: 1 }),
            event(3, PartyEvent::TextDelta { answer: 1, text: "2. two".into() }),
            event(4, PartyEvent::Text { answer: 1, text: "1. one\n2. two".into() }),
        ]);
        assert_eq!(shown, "1. one\n2. two\n", "found live: a terminal leaving mid-answer made the list appear twice");
    }

    #[test]
    fn a_tool_call_between_the_pieces_and_the_whole_text_does_not_draw_it_again() {
        let shown = drawn(&[
            event(1, PartyEvent::TextDelta { answer: 1, text: "Looking".into() }),
            event(2, PartyEvent::Tool { call: None, text: "Read a.rs".into() }),
            event(3, PartyEvent::Text { answer: 1, text: "Looking".into() }),
        ]);
        assert_eq!(shown, "Looking\n  · Read a.rs\n");
    }

    #[test]
    fn a_whole_text_that_differs_from_its_pieces_is_drawn_whole_on_its_own_line() {
        let shown = drawn(&[event(1, PartyEvent::TextDelta { answer: 1, text: "draft".into() }), event(2, PartyEvent::Text { answer: 1, text: "final".into() })]);
        assert_eq!(shown, "draft\nfinal\n");
    }

    #[test]
    fn an_answer_that_was_not_streamed_is_drawn_whole() {
        assert_eq!(drawn(&[event(1, PartyEvent::Text { answer: 1, text: "All at once".into() })]), "All at once\n");
    }

    #[test]
    fn an_event_already_drawn_is_not_drawn_again_after_a_reconnect() {
        let mut drawer = Drawer::new(Style::off());
        let first = event(1, PartyEvent::User { text: "hi".into() });
        assert_eq!(drawer.draw(&first), "› hi\n");
        assert_eq!(drawer.draw(&first), "", "the daemon sent it again: it is shown once");
        assert_eq!(drawer.last, 1);
    }

    #[test]
    fn a_failed_turn_and_a_refusal_are_said_in_plain_words() {
        let shown = drawn(&[
            event(1, PartyEvent::TurnEnded { turn: 1, status: "no_route".into(), text: "No model can take this turn".into() }),
            PartyLine::Refused { id: "c1".into(), why: "nothing is running".into() },
        ]);
        assert_eq!(shown, "  turn no route: No model can take this turn\n  (not done: nothing is running)\n");
    }

    #[test]
    fn a_stopped_turn_says_why_once() {
        let why = "[cancelled] stopped by the user; the turn was not retried";
        let shown = drawn(&[
            event(1, PartyEvent::TextDelta { answer: 1, text: "1. one".into() }),
            event(2, PartyEvent::Note { text: why.into() }),
            event(3, PartyEvent::TurnEnded { turn: 1, status: "cancelled".into(), text: why.into() }),
        ]);
        assert_eq!(shown, format!("1. one\n  {why}\n  turn cancelled\n"), "found live: the reason was printed twice");
    }

    #[test]
    fn the_first_line_says_where_it_joined_and_how_to_use_it() {
        let shown = drawn(&[PartyLine::Joined { task: "party-1".into(), dir: "/repo".into(), mode: "auto".into(), first: 0, last: 0, terminals: 2, epoch: String::new() }]);
        assert!(shown.contains("task party-1 in /repo · auto mode, 1 other terminal on it") && shown.contains("/stop"), "{shown}");
    }

    #[test]
    fn status_event_is_drawn_cleanly() {
        let shown = drawn(&[event(1, PartyEvent::Status { status: "ready for review".into() })]);
        assert_eq!(shown, "  status: ready for review\n");
    }

    #[test]
    fn grouped_board_rendering_shows_important_and_resolved_and_skips_empty_suggested() {
        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        let shown = drawer.draw(&PartyLine::Board {
            tasks: vec![
                board_task("t2", "Ship feature", "resolved", "resolved"),
                board_task("t1", "Fix login", "working", "important"),
            ],
        });
        assert!(shown.contains("IMPORTANT ─"), "{shown}");
        assert!(shown.contains("▸ 1. Fix login") && shown.contains("◌ working"), "{shown}");
        assert!(shown.contains("RESOLVED ─"), "{shown}");
        assert!(shown.contains("  2. Ship feature") && shown.contains("resolved"), "{shown}");
        assert!(!shown.contains("SUGGESTED") && !shown.contains('['), "{shown}");
    }

    #[test]
    fn responsive_board_renders_wide_standard_narrow_and_too_small() {
        use crate::render::display_width;

        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        let empty = drawer.render_board_at(80, 24);
        assert!(empty.contains("No tasks yet — press n to start one"), "{empty}");
        assert!(empty.contains("~/.config/kael/party-schedules.json"), "{empty}");

        drawer.board = vec![
            board_task("t1", "Approve deployment to production cluster after integration checks", "waiting for you", "important"),
            board_task("t2", "Investigate memory leak in worker pool", "working", "important"),
            board_task("s1", "Weekly dependency audit", "suggested", "suggested"),
            board_task("r1", "Update README", "resolved", "resolved"),
        ];

        let wide = drawer.render_board_at(120, 34);
        assert!(wide.contains("KAEL PARTY · Board") && wide.contains("● 1 waiting"), "{wide}");
        assert!(wide.contains("↑↓ move · Enter open · n new · a accept · x dismiss · r resolve · ? help · q quit"), "{wide}");
        assert!(wide.lines().all(|l| display_width(l) <= 120), "{wide}");

        let standard = drawer.render_board_at(80, 24);
        assert!(standard.contains("KAEL PARTY · Board") && standard.contains("● 1 waiting"), "{standard}");
        assert!(standard.contains("? help") && standard.contains("q quit"), "{standard}");
        assert!(standard.lines().all(|l| display_width(l) <= 80), "{standard}");

        let narrow = drawer.render_board_at(60, 24);
        assert!(narrow.contains("↑↓ · ↵ open · n new · a/x · ? help · q"), "{narrow}");
        assert!(narrow.lines().all(|l| display_width(l) <= 60), "{narrow}");

        assert_eq!(
            drawer.render_board_at(36, 8),
            "Terminal too small (need 40×10)\nResize window or press q to quit\n"
        );
        assert_eq!(
            drawer.render_board_at(40, 9),
            "Terminal too small (need 40×10)\nResize window or press q to quit\n"
        );
    }

    #[test]
    fn no_color_board_has_zero_escapes_and_distinct_semantic_glyphs() {
        let mut drawer = Drawer::new(Style::off());
        drawer.board = vec![
            board_task("t1", "Need decision", "waiting for you", "important"),
            board_task("t2", "Running checks", "working", "important"),
            board_task("t3", "PR ready", "ready for review", "important"),
            board_task("t4", "Build broke", "failed", "important"),
            board_task("s1", "Nightly sweep", "suggested", "suggested"),
            board_task("r1", "Old fix", "resolved", "resolved"),
        ];
        let plain = drawer.render_board_at(100, 24);
        assert!(!plain.contains('\x1b'), "{plain:?}");
        assert!(!plain.contains('['), "{plain}");
        for expected in ["● waiting", "◌ working", "✓ ready", "✗ failed", "◇ schedule", "resolved"] {
            assert!(plain.contains(expected), "missing {expected} in:\n{plain}");
        }

        let mut colored_drawer = Drawer::new(Style::on());
        colored_drawer.board = drawer.board;
        let colored = colored_drawer.render_board_at(100, 24);
        assert!(colored.contains('\x1b'), "color mode emits SGR codes");
        assert_eq!(crate::render::strip_ansi(&colored), plain);
    }

    #[test]
    fn help_overlay_toggles_with_question_mark_and_closes_cleanly() {
        use crate::render::display_width;

        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        assert!(!drawer.show_help);

        let (outcome, rendered) = board_key(&mut drawer, KeyCode::Char('?'));
        assert!(matches!(outcome, KeyOutcome::Continue));
        assert!(drawer.show_help);
        assert!(rendered.starts_with("\x1b[?2026h\x1b[H\x1b[J") && rendered.ends_with("\x1b[?2026l"));

        for w in [60, 80, 120] {
            let help = drawer.render_board_at(w, 24);
            assert!(help.contains("BOARD KEYS") && help.contains("LIVE TASK KEYS"), "{help}");
            assert!(help.lines().all(|l| display_width(l) <= w), "overflow at {w}: {help}");
        }

        let (outcome, _) = board_key(&mut drawer, KeyCode::Esc);
        assert!(matches!(outcome, KeyOutcome::Continue));
        assert!(!drawer.show_help);

        board_key(&mut drawer, KeyCode::Char('?'));
        assert!(drawer.show_help);
        let (outcome, _) = board_key(&mut drawer, KeyCode::Char('q'));
        assert!(matches!(outcome, KeyOutcome::Continue));
        assert!(!drawer.show_help);
    }

    #[test]
    fn new_task_composer_renders_ruled_block_and_synchronized_redraw() {
        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        let (mut next_id, mut new_prompt, mut out) = (0u64, None, Vec::new());
        let outcome = handle_board_key(
            KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
            &mut drawer,
            Path::new("/repo"),
            &mut next_id,
            &mut new_prompt,
            "",
            &mut out,
        );
        assert!(matches!(outcome, KeyOutcome::Continue));
        assert_eq!(new_prompt.as_deref(), Some(""));
        let screen = String::from_utf8(out).unwrap();
        assert!(screen.starts_with("\x1b[?2026h\x1b[H\x1b[J") && screen.ends_with("\x1b[?2026l"));
        assert!(screen.contains("NEW TASK") && screen.contains("in /repo") && screen.contains("Enter start · Esc cancel"), "{screen}");
    }

    #[test]
    fn board_selection_toggle_and_resolve_or_reopen_helpers() {
        let mut drawer = Drawer::new(Style::off());
        drawer.board = vec![
            board_task("t1", "First", "working", "important"),
            board_task("t2", "Second", "resolved", "resolved"),
        ];
        assert_eq!(drawer.toggle_screen(), Screen::Board);
        assert_eq!(drawer.selected_task().map(|t| t.task.as_str()), Some("t1"));
        assert_eq!(drawer.resolve_or_reopen_command("c1".into(), None), Some(PartyCommand::Resolve { id: "c1".into(), task: "t1".into() }));

        drawer.move_selection(1);
        assert_eq!(drawer.selected_task().map(|t| t.task.as_str()), Some("t2"));
        assert_eq!(drawer.resolve_or_reopen_command("c2".into(), None), Some(PartyCommand::Reopen { id: "c2".into(), task: "t2".into() }));

        drawer.move_selection(5);
        assert_eq!(drawer.selected, 1);
        drawer.move_selection(-5);
        assert_eq!(drawer.selected, 0);
        assert_eq!(drawer.toggle_screen(), Screen::Chat);
    }

    #[test]
    fn typed_lines() {
        assert_eq!(typed("  add dark mode "), Typed::Send("add dark mode".into()));
        assert_eq!(typed("/stop"), Typed::Stop);
        assert_eq!(typed("/quit"), Typed::Quit);
        assert_eq!(typed("/board"), Typed::Board);
        assert_eq!(typed("/new fix tests"), Typed::New("fix tests".into()));
        assert_eq!(typed("/new   "), Typed::Nothing);
        assert_eq!(typed("/open 2"), Typed::Open("2".into()));
        assert_eq!(typed("/resolve"), Typed::Resolve(None));
        assert_eq!(typed("/resolve t1"), Typed::Resolve(Some("t1".into())));
        assert_eq!(typed("/reopen"), Typed::Reopen(None));
        assert_eq!(typed("/reopen 1"), Typed::Reopen(Some("1".into())));
        assert_eq!(typed("/answer allow"), Typed::Answer("allow".into()));
        assert_eq!(typed("/answer q1 deny"), Typed::Answer("q1 deny".into()));
        assert_eq!(typed("/answer keep fixing"), Typed::Answer("keep fixing".into()));
        assert_eq!(typed("/answer"), Typed::Nothing);
        assert_eq!(typed("   "), Typed::Nothing);
    }

    #[test]
    fn question_answered_and_withdrawn_rendering_and_tracking() {
        let mut drawer = Drawer::new(Style::off());
        let q1 = drawer.draw(&event(
            1,
            PartyEvent::Question {
                id: "q1".into(),
                ask: "permission".into(),
                summary: "run cargo test".into(),
                choices: vec!["allow".into(), "always".into(), "deny".into()],
            },
        ));
        assert_eq!(
            q1,
            "[q1] permission: run cargo test\n  1. allow\n  2. always\n  3. deny\n  press 1..3 or /answer <choice>\n"
        );
        assert_eq!(drawer.open_questions.len(), 1);

        let q2 = drawer.draw(&event(
            2,
            PartyEvent::Question {
                id: "q2".into(),
                ask: "confirm".into(),
                summary: "delete file".into(),
                choices: vec!["yes".into(), "no".into()],
            },
        ));
        assert!(q2.contains("[q2] confirm: delete file"));
        assert_eq!(drawer.open_questions.len(), 2);

        let ans = drawer.draw(&event(3, PartyEvent::Answered { id: "q1".into(), choice: "allow".into(), by: "alice".into() }));
        assert_eq!(ans, "  answered [q1]: allow (alice)\n");
        assert_eq!(drawer.open_questions.len(), 1);
        assert_eq!(drawer.open_questions[0].id, "q2");

        let withdrawn = drawer.draw(&event(4, PartyEvent::QuestionWithdrawn { id: "q2".into() }));
        assert_eq!(withdrawn, "  question withdrawn [q2]\n");
        assert!(drawer.open_questions.is_empty());
    }

    #[test]
    fn switching_tasks_clears_open_questions() {
        let mut drawer = Drawer::new(Style::off());
        drawer.draw(&PartyLine::Joined { task: "t1".into(), dir: "/repo".into(), mode: "auto".into(), first: 0, last: 0, terminals: 1, epoch: String::new() });
        drawer.draw(&event(1, PartyEvent::Question { id: "q1".into(), ask: "ask".into(), summary: "sum".into(), choices: vec!["yes".into()] }));
        assert_eq!(drawer.open_questions.len(), 1);

        drawer.draw(&PartyLine::Joined { task: "t2".into(), dir: "/repo".into(), mode: "auto".into(), first: 0, last: 0, terminals: 1, epoch: String::new() });
        assert!(drawer.open_questions.is_empty());
    }

    #[test]
    fn answer_command_and_numbered_key_selection() {
        let mut drawer = Drawer::new(Style::off());
        let dir = Path::new("/repo");
        let mut next_id = 0u64;

        assert_eq!(
            command_from_typed(typed("/answer allow"), &drawer, dir, &mut next_id),
            CommandAction::LocalNote("no open question to answer".into())
        );

        drawer.draw(&event(
            1,
            PartyEvent::Question {
                id: "q1".into(),
                ask: "permission".into(),
                summary: "run tests".into(),
                choices: vec!["allow".into(), "always".into(), "deny".into()],
            },
        ));
        drawer.draw(&event(
            2,
            PartyEvent::Question {
                id: "q2".into(),
                ask: "confirm".into(),
                summary: "overwrite".into(),
                choices: vec!["yes".into(), "no".into()],
            },
        ));

        assert_eq!(
            command_from_typed(typed("/answer always"), &drawer, dir, &mut next_id),
            CommandAction::Send(PartyCommand::Answer { id: "c0".into(), question: "q1".into(), choice: "always".into() })
        );
        assert_eq!(
            command_from_typed(typed("/answer q2 2"), &drawer, dir, &mut next_id),
            CommandAction::Send(PartyCommand::Answer { id: "c1".into(), question: "q2".into(), choice: "no".into() })
        );
        assert_eq!(
            command_from_typed(typed("/answer q99 yes"), &drawer, dir, &mut next_id),
            CommandAction::LocalNote("no open question [q99]".into())
        );

        let mut chat_input = String::new();
        let mut out = Vec::new();
        let outcome = handle_chat_key(
            KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE),
            &mut drawer,
            dir,
            &mut next_id,
            &mut chat_input,
            &mut out,
        );
        assert!(matches!(
            outcome,
            KeyOutcome::Send(PartyCommand::Answer { ref id, ref question, ref choice })
                if id == "c2" && question == "q1" && choice == "always"
        ));

        chat_input.push_str("hello ");
        let typing_outcome = handle_chat_key(
            KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE),
            &mut drawer,
            dir,
            &mut next_id,
            &mut chat_input,
            &mut out,
        );
        assert!(matches!(typing_outcome, KeyOutcome::Continue));
        assert_eq!(chat_input, "hello 1");
    }

    #[test]
    fn answer_command_multi_word_choices_with_and_without_question_id() {
        let mut drawer = Drawer::new(Style::off());
        let dir = Path::new("/repo");
        let mut next_id = 0u64;

        drawer.draw(&event(
            1,
            PartyEvent::Question {
                id: "q1".into(),
                ask: "review".into(),
                summary: "next step".into(),
                choices: vec!["keep fixing".into(), "ship now".into()],
            },
        ));
        drawer.draw(&event(
            2,
            PartyEvent::Question {
                id: "q2".into(),
                ask: "review".into(),
                summary: "second step".into(),
                choices: vec!["keep fixing".into(), "abort".into()],
            },
        ));

        assert_eq!(
            command_from_typed(typed("/answer keep fixing"), &drawer, dir, &mut next_id),
            CommandAction::Send(PartyCommand::Answer {
                id: "c0".into(),
                question: "q1".into(),
                choice: "keep fixing".into(),
            })
        );
        assert_eq!(
            command_from_typed(typed("/answer q2 keep fixing"), &drawer, dir, &mut next_id),
            CommandAction::Send(PartyCommand::Answer {
                id: "c1".into(),
                question: "q2".into(),
                choice: "keep fixing".into(),
            })
        );
        assert_eq!(
            command_from_typed(typed("/answer q99 yes"), &drawer, dir, &mut next_id),
            CommandAction::LocalNote("no open question [q99]".into())
        );
    }

    #[test]
    fn out_of_range_digit_types_into_chat_input() {
        let mut drawer = Drawer::new(Style::off());
        let dir = Path::new("/repo");
        let mut next_id = 0u64;
        drawer.draw(&event(
            1,
            PartyEvent::Question {
                id: "q1".into(),
                ask: "confirm".into(),
                summary: "proceed".into(),
                choices: vec!["yes".into(), "no".into()],
            },
        ));

        let mut chat_input = String::new();
        let mut out = Vec::new();
        let outcome = handle_chat_key(
            KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE),
            &mut drawer,
            dir,
            &mut next_id,
            &mut chat_input,
            &mut out,
        );
        assert!(matches!(outcome, KeyOutcome::Continue));
        assert_eq!(chat_input, "5");
    }

    #[test]
    fn ctrl_b_from_board_to_chat_redisplays_open_questions() {
        let mut drawer = Drawer::new(Style::off());
        let dir = Path::new("/repo");
        let mut next_id = 0u64;
        let mut new_prompt = None;

        drawer.draw(&event(
            1,
            PartyEvent::Question {
                id: "q1".into(),
                ask: "permission".into(),
                summary: "run tests".into(),
                choices: vec!["allow".into(), "deny".into()],
            },
        ));
        drawer.screen = Screen::Board;

        let mut out = Vec::new();
        let outcome = handle_board_key(
            KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL),
            &mut drawer,
            dir,
            &mut next_id,
            &mut new_prompt,
            "draft",
            &mut out,
        );
        assert!(matches!(outcome, KeyOutcome::Continue));
        assert_eq!(drawer.screen, Screen::Chat);
        let rendered = String::from_utf8(out).expect("utf8 output");
        assert!(rendered.contains("[q1] permission: run tests"), "{rendered}");
        assert!(rendered.contains("press 1..2 or /answer <choice>"), "{rendered}");
        assert!(rendered.contains("› draft"), "{rendered}");
    }

    #[test]
    fn reconnect_after_daemon_restart_clears_stale_questions_and_accepts_new_events() {
        let mut drawer = Drawer::new(Style::off());
        drawer.draw(&PartyLine::Joined {
            task: "t1".into(),
            dir: "/repo".into(),
            mode: "auto".into(),
            first: 0,
            last: 0,
            terminals: 1,
            epoch: String::new(),
        });
        drawer.draw(&event(
            5,
            PartyEvent::Question {
                id: "q1".into(),
                ask: "confirm".into(),
                summary: "old question".into(),
                choices: vec!["yes".into(), "no".into()],
            },
        ));
        assert_eq!(drawer.last, 5);
        assert_eq!(drawer.open_questions.len(), 1);

        drawer.draw(&PartyLine::Joined {
            task: "t1".into(),
            dir: "/repo".into(),
            mode: "auto".into(),
            first: 0,
            last: 0,
            terminals: 1,
            epoch: String::new(),
        });
        assert!(drawer.open_questions.is_empty());
        assert_eq!(drawer.last, 0);

        let fresh = drawer.draw(&event(1, PartyEvent::User { text: "after restart".into() }));
        assert_eq!(fresh, "› after restart\n");
        assert_eq!(drawer.last, 1);
    }

    #[test]
    fn a_new_daemon_run_with_more_events_than_the_old_one_is_drawn_from_its_first_event() {
        let joined = |last: u64, epoch: &str| PartyLine::Joined { task: "t1".into(), dir: "/repo".into(), mode: "auto".into(), first: 1, last, terminals: 1, epoch: epoch.into() };
        let mut drawer = Drawer::new(Style::off());
        drawer.draw(&joined(0, "run-1"));
        drawer.draw(&event(5, PartyEvent::Question { id: "q1".into(), ask: "confirm".into(), summary: "old".into(), choices: vec!["yes".into()] }));
        assert_eq!((drawer.last, drawer.epoch.as_str()), (5, "run-1"));

        let shown = drawer.draw(&joined(9, "run-2"));
        assert!(shown.contains("Kael restarted"), "{shown}");
        assert_eq!((drawer.last, drawer.epoch.as_str()), (0, "run-2"));
        assert!(drawer.open_questions.is_empty());
        assert_eq!(drawer.draw(&event(1, PartyEvent::User { text: "said before".into() })), "› said before\n", "event 1 of the new run is not taken for one already seen");
        assert_eq!(drawer.draw(&event(6, PartyEvent::User { text: "new".into() })), "› new\n");

        let same = drawer.draw(&joined(9, "run-2"));
        assert!(!same.contains("Kael restarted"));
        assert_eq!(drawer.last, 6, "a reconnect to the same run keeps its place");
        drawer.draw(&joined(9, ""));
        assert_eq!((drawer.last, drawer.epoch.as_str()), (6, "run-2"), "an older daemon's joined changes nothing");
    }

    #[test]
    fn question_hints_cover_multi_question_single_choice_and_more_than_nine_choices() {
        let mut drawer = Drawer::new(Style::off());
        let q1 = drawer.draw(&event(
            1,
            PartyEvent::Question {
                id: "q1".into(),
                ask: "ack".into(),
                summary: "continue".into(),
                choices: vec!["ok".into()],
            },
        ));
        assert!(q1.ends_with("  press 1 or /answer <choice>\n"), "{q1}");

        let q2 = drawer.draw(&event(
            2,
            PartyEvent::Question {
                id: "q2".into(),
                ask: "confirm".into(),
                summary: "second".into(),
                choices: vec!["yes".into(), "no".into()],
            },
        ));
        assert!(q2.ends_with("  /answer q2 <choice> (1.. keys answer [q1])\n"), "{q2}");

        let mut drawer_many = Drawer::new(Style::off());
        let many_choices: Vec<String> = (1..=11).map(|i| format!("opt{i}")).collect();
        let q_many = drawer_many.draw(&event(
            1,
            PartyEvent::Question {
                id: "q10".into(),
                ask: "pick".into(),
                summary: "many options".into(),
                choices: many_choices,
            },
        ));
        assert!(q_many.ends_with("  press 1..9 or /answer <choice>\n"), "{q_many}");
    }

    #[test]
    fn escape_sequences_in_task_text_never_reach_the_terminal_but_answers_still_match() {
        let esc = "\u{1b}]52;c;cHduZWQ=\u{7}\u{1b}[2J";
        let text = drawn(&[
            event(1, PartyEvent::User { text: format!("hi{esc}") }),
            event(2, PartyEvent::TextDelta { answer: 1, text: format!("Hel{esc}lo\tthere ") }),
            event(3, PartyEvent::TextDelta { answer: 1, text: "you\tall".into() }),
            event(4, PartyEvent::Text { answer: 1, text: format!("Hel{esc}lo\tthere you\tall") }),
            event(5, PartyEvent::Tool { call: None, text: format!("cat {esc}x") }),
            event(6, PartyEvent::TurnEnded { turn: 1, status: "failed".into(), text: format!("oops{esc}") }),
        ]);
        assert!(!text.contains('\u{1b}') && !text.contains('\u{7}'), "{text:?}");
        assert_eq!(text.matches("Hello\tthere you\tall").count(), 1, "the final text matched the pieces once: {text:?}");

        let mut drawer = Drawer::new(Style::off());
        let shown = drawer.draw(&event(1, PartyEvent::Question { id: "q1".into(), ask: format!("Run{esc}?"), summary: "s".into(), choices: vec![format!("yes{esc}")] }));
        assert!(!shown.contains('\u{1b}'), "{shown:?}");
        assert_eq!(drawer.open_questions[0].choices, [format!("yes{esc}")], "the choice is kept as sent, so answering it matches");
    }

    #[tokio::test]
    async fn request_web_link_returns_url_and_code_past_other_lines() {
        use kael_turn::infrastructure::party_wire::{parse_command, write_line};
        use tokio::io::{duplex, BufReader};

        let (client, server) = duplex(4096);
        let (client_read, client_write) = tokio::io::split(client);
        let (server_read, mut server_write) = tokio::io::split(server);

        let daemon = tokio::spawn(async move {
            let mut lines = BufReader::new(server_read).lines();
            let req = lines.next_line().await.unwrap().unwrap();
            assert_eq!(parse_command(&req), Some(PartyCommand::WebLink { id: "web1".into() }));
            let reply = [
                write_line(&PartyLine::Joined {
                    task: String::new(),
                    dir: "/repo".into(),
                    mode: "ask".into(),
                    first: 0,
                    last: 0,
                    terminals: 1,
                    epoch: "run-1".into(),
                }),
                write_line(&PartyLine::Board { tasks: vec![] }),
                r#"{"v":1,"type":"future_event"}"#.to_string(),
                write_line(&PartyLine::WebLink {
                    id: "other".into(),
                    url: "http://127.0.0.1:9999/wrong".into(),
                    code: "000000".into(),
                }),
                write_line(&PartyLine::WebLink {
                    id: "web1".into(),
                    url: "http://127.0.0.1:4321/".into(),
                    code: "654321".into(),
                }),
                write_line(&PartyLine::Ack { id: "web1".into(), n: 0 }),
            ];
            for line in reply {
                server_write.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            }
            server_write.flush().await.unwrap();
        });

        let result = request_web_link(BufReader::new(client_read), client_write, Duration::from_secs(1)).await;
        assert_eq!(result, Ok(("http://127.0.0.1:4321/".into(), "654321".into())));
        daemon.await.unwrap();
    }

    #[tokio::test]
    async fn request_web_link_times_out_when_daemon_never_answers() {
        use tokio::io::{duplex, BufReader};

        let (client, _server) = duplex(1024);
        let (client_read, client_write) = tokio::io::split(client);
        let result = request_web_link(BufReader::new(client_read), client_write, Duration::from_millis(40)).await;
        assert_eq!(result, Err("this daemon has no web page; restart it".into()));
    }

    #[tokio::test]
    async fn request_web_link_reports_old_daemon_on_unknown_command_or_eof() {
        use kael_turn::infrastructure::party_wire::write_line;
        use tokio::io::{duplex, BufReader};

        let (client, server) = duplex(1024);
        let (client_read, client_write) = tokio::io::split(client);
        let (_server_read, mut server_write) = tokio::io::split(server);
        let refused = write_line(&PartyLine::Refused { id: "web1".into(), why: "unknown command".into() });
        server_write.write_all(format!("{refused}\n").as_bytes()).await.unwrap();
        server_write.flush().await.unwrap();
        let result = request_web_link(BufReader::new(client_read), client_write, Duration::from_secs(1)).await;
        assert_eq!(result, Err("this daemon has no web page; restart it".into()));

        let (client2, server2) = duplex(1024);
        let (client2_read, client2_write) = tokio::io::split(client2);
        drop(server2);
        let eof_result = request_web_link(BufReader::new(client2_read), client2_write, Duration::from_secs(1)).await;
        assert_eq!(eof_result, Err("this daemon has no web page; restart it".into()));
    }

    #[tokio::test]
    async fn request_web_link_surfaces_other_refusal_reasons() {
        use kael_turn::infrastructure::party_wire::write_line;
        use tokio::io::{duplex, BufReader};

        let (client, server) = duplex(1024);
        let (client_read, client_write) = tokio::io::split(client);
        let (_server_read, mut server_write) = tokio::io::split(server);
        let refused = write_line(&PartyLine::Refused { id: "web1".into(), why: "web page unavailable".into() });
        server_write.write_all(format!("{refused}\n").as_bytes()).await.unwrap();
        server_write.flush().await.unwrap();
        let result = request_web_link(BufReader::new(client_read), client_write, Duration::from_secs(1)).await;
        assert_eq!(result, Err("web page unavailable".into()));
    }

    #[test]
    fn browser_command_args_passes_only_the_url_and_no_secret() {
        let url = "http://127.0.0.1:4321/";
        let secret = "654321";
        for (os, expected_prog, expected_args) in [
            ("linux", "xdg-open", vec![url.to_string()]),
            ("macos", "open", vec![url.to_string()]),
            ("windows", "cmd", vec!["/C".into(), "start".into(), String::new(), url.to_string()]),
        ] {
            let (prog, args) = browser_command_args_for(os, url);
            assert_eq!(prog, expected_prog);
            assert_eq!(args, expected_args);
            assert!(!args.iter().any(|a| a.contains(secret)));
        }
        let (_prog, current_args) = browser_command_args(url);
        assert!(current_args.contains(&url.to_string()));
        assert!(!current_args.iter().any(|a| a.contains(secret)));
    }

    #[test]
    fn is_loopback_party_url_accepts_only_loopback_root_with_nonzero_port() {
        assert!(is_loopback_party_url("http://127.0.0.1:4321/"));
        assert!(is_loopback_party_url("http://127.0.0.1:1/"));
        assert!(is_loopback_party_url("http://127.0.0.1:65535/"));
        for bad in [
            "http://127.0.0.1:0/",
            "http://127.0.0.1:65536/",
            "http://127.0.0.1:/",
            "http://127.0.0.1:4321/party",
            "http://127.0.0.1:4321/party/",
            "http://127.0.0.1:4321/?a=1&calc",
            "http://127.0.0.1:4321/%TEMP%",
            "http://127.0.0.1:4321/#frag",
            "https://127.0.0.1:4321/",
            "http://evil.example:4321/",
            "http://127.0.0.1:4321",
            "http://127.0.0.1:+4321/",
            "http://127.0.0.1: 4321/",
            "http://127.0.0.1:4321/\n",
            "http://127.0.0.1:4321\n/",
            "",
        ] {
            assert!(!is_loopback_party_url(bad), "expected reject for {bad:?}");
        }
    }

    #[tokio::test]
    async fn request_web_link_rejects_invalid_urls_and_control_char_codes() {
        use kael_turn::infrastructure::party_wire::write_line;
        use tokio::io::{duplex, BufReader};

        for (url, code) in [
            ("http://evil.example:4321/", "654321"),
            ("http://127.0.0.1:4321/?a=1&calc", "654321"),
            ("http://127.0.0.1:4321/%TEMP%", "654321"),
            ("http://127.0.0.1:4321/party", "654321"),
            ("http://127.0.0.1:0/", "654321"),
            ("http://127.0.0.1:4321/", ""),
            ("http://127.0.0.1:4321/", "654\n321"),
            ("http://127.0.0.1:4321/", "654\x1b[31m321"),
        ] {
            let (client, server) = duplex(1024);
            let (client_read, client_write) = tokio::io::split(client);
            let (_server_read, mut server_write) = tokio::io::split(server);
            let reply = write_line(&PartyLine::WebLink {
                id: "web1".into(),
                url: url.into(),
                code: code.into(),
            });
            server_write.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
            server_write.flush().await.unwrap();
            let result = request_web_link(BufReader::new(client_read), client_write, Duration::from_secs(1)).await;
            assert_eq!(result, Err("daemon returned an invalid web link".into()), "url={url:?} code={code:?}");
        }
    }

    #[test]
    fn sanitize_single_line_strips_ansi_escapes_and_newlines() {
        let dirty = "\x1b]52;c;cHduZWQ=\x07\x1b[31mhello\r\nworld\nline3\x1b[0m\x00!";
        assert_eq!(sanitize_single_line(dirty), "hello world line3!");
        assert_eq!(sanitize_single_line("plain text"), "plain text");
    }

    /// Every raw JSON line in `tests/golden/party_view/*.jsonl` is fed through `parse_line` and
    /// `draw` and compared with the `*.txt` beside it, so the chat view of the party protocol
    /// cannot change without the golden files saying so. Set `KAEL_UPDATE_GOLDEN` to rewrite them.
    #[test]
    fn party_view_golden_files() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/golden/party_view");
        let expected_cases = [
            "bad_version",
            "deltas_replaced_by_text",
            "esc_sequences",
            "failover_discarded",
            "late_join",
            "moved_dropped",
            "n_gaps",
            "unknown_kind",
        ];
        let mut found_cases: Vec<String> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                if path.extension()?.to_str()? == "jsonl" {
                    Some(path.file_stem()?.to_str()?.to_string())
                } else {
                    None
                }
            })
            .collect();
        found_cases.sort();
        assert_eq!(found_cases, expected_cases);
        for case in expected_cases {
            let input = std::fs::read_to_string(dir.join(format!("{case}.jsonl")))
                .unwrap_or_else(|e| panic!("cannot read {case}.jsonl: {e}"));
            let mut drawer = Drawer::new(Style::off());
            let mut actual = String::new();
            for raw in input.lines() {
                if raw.trim().is_empty() {
                    continue;
                }
                if let Some(line) = parse_line(raw) {
                    actual.push_str(&drawer.draw(&line));
                }
            }
            let golden = dir.join(format!("{case}.txt"));
            if std::env::var("KAEL_UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
                std::fs::write(&golden, &actual)
                    .unwrap_or_else(|e| panic!("cannot write {}: {e}", golden.display()));
                continue;
            }
            let expected = std::fs::read_to_string(&golden).unwrap_or_else(|e| {
                panic!("cannot read {}: {e} (run with KAEL_UPDATE_GOLDEN=1 to write it)", golden.display())
            });
            assert_eq!(
                actual, expected,
                "golden mismatch for {case}: what `Drawer::new(Style::off())` draws from {case}.jsonl differs from {case}.txt"
            );
        }
    }

    #[test]
    fn fullscreen_chat_renders_gutter_pinned_question_card_no_status_spam_and_scrolls() {
        use crate::render::display_width;

        let mut drawer = Drawer::new(Style::off());
        drawer.draw(&PartyLine::Joined {
            task: "t1".into(),
            dir: "/repo".into(),
            mode: "ask".into(),
            first: 0,
            last: 0,
            terminals: 2,
            epoch: "e1".into(),
        });
        drawer.draw(&PartyLine::Board { tasks: vec![board_task("t1", "Fix login", "working", "important")] });
        drawer.draw(&event(1, PartyEvent::User { text: "check the logs".into() }));
        drawer.draw(&event(2, PartyEvent::Route { text: "task: standard -> claude-opus-5-5".into(), provider: Some("claude".into()), model: Some("claude-opus-5-5".into()) }));
        drawer.draw(&event(3, PartyEvent::Status { status: "working".into() }));
        drawer.draw(&event(4, PartyEvent::TextDelta { answer: 1, text: "Checking ".into() }));
        drawer.draw(&event(5, PartyEvent::Text { answer: 1, text: "Checking now.".into() }));
        drawer.draw(&event(6, PartyEvent::Status { status: "waiting for you".into() }));
        drawer.draw(&event(
            7,
            PartyEvent::Question {
                id: "q1".into(),
                ask: "Bash".into(),
                summary: "ls -la".into(),
                choices: vec!["allow".into(), "deny".into()],
            },
        ));

        for (w, h) in [(120, 30), (80, 24), (60, 20)] {
            let frame = drawer.render_chat_at("draft", w, h);
            assert!(!frame.contains('\x1b'), "NO_COLOR frame has escapes at {w}x{h}");
            assert!(frame.lines().all(|l| display_width(l) <= w), "overflow at {w}x{h}:\n{frame}");
            assert!(frame.contains("Fix login") && frame.contains("● waiting"), "{frame}");
            assert!(frame.contains("you") && frame.contains("opus") && frame.contains("Checking now."), "{frame}");
            assert!(!frame.contains("status: working") && !frame.contains("status: waiting"), "no status spam in transcript:\n{frame}");
            assert!(frame.contains("╭─") && frame.contains("[q1] Bash: ls -la") && frame.contains("press 1..2 or /answer <choice>"), "{frame}");
            assert!(frame.contains("› draft"), "{frame}");
        }

        assert_eq!(
            drawer.render_chat_at("", 36, 8),
            "Terminal too small (need 40×10)\nResize window or press q to quit\n"
        );

        let mut colored = Drawer::new(Style::on());
        colored.draw(&PartyLine::Joined { task: "t1".into(), dir: "/repo".into(), mode: "ask".into(), first: 0, last: 0, terminals: 1, epoch: "e1".into() });
        colored.draw(&event(1, PartyEvent::User { text: "hi".into() }));
        let painted = colored.render_chat_at("", 80, 24);
        assert!(painted.contains('\x1b'));
        assert!(painted.lines().all(|l| display_width(l) <= 80), "{painted}");

        let (mut next_id, mut input, mut out) = (0u64, String::new(), Vec::new());
        handle_chat_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE), &mut drawer, Path::new("/repo"), &mut next_id, &mut input, &mut out);
        assert_eq!(drawer.chat_scroll, 10);
        handle_chat_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE), &mut drawer, Path::new("/repo"), &mut next_id, &mut input, &mut out);
        assert_eq!(drawer.chat_scroll, 0);
    }
}
