//! What a key or a typed line does in `kael party`. Nothing here draws or talks to the daemon:
//! a key changes the [`Drawer`], or comes back as a command to send.

use kael_shared::domain::kbd::{text, word};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use kael_approval::domain::mode::Mode;
use kael_turn::domain::party_event::{PartyCommand, EVERYTHING_KEY};

use super::party::{BoardTab, Drawer, OpenQuestion, Screen, WEB_LINK_ID};
use super::party_board::{self, mode_words, title_of};
use super::party_chat::{self, ChatEntry};
use crate::input::editor::Editor;
use crate::render::look::Role;

/// A number key answers a question only once it has been on screen this long, so that a number
/// typed as it comes up is not taken for an answer nobody meant.
const CARD_GRACE: Duration = Duration::from_millis(400);

#[derive(Debug, PartialEq, Eq)]
pub enum Typed {
    Send(String),
    Stop,
    Quit,
    Board,
    Everything,
    Help,
    Agents,
    Web,
    Mode(Option<String>),
    New(String),
    Open(String),
    Resolve(Option<String>),
    Reopen(Option<String>),
    Delete(Option<String>),
    Answer(String),
    Accept(Option<String>),
    Dismiss(Option<String>),
    Rename(Option<String>),
    Copy,
    Skipped(String),
    /// A command that cannot be run as typed, and what to say about it.
    Wrong(String),
    Nothing,
}

const COMMANDS: &[&str] =
    &["/stop", "/quit", "/exit", "/board", "/everything", "/help", "/agents", "/web", "/mode", "/new", "/open", "/resolve", "/reopen", "/delete", "/accept", "/dismiss", "/answer", "/rename", "/copy", "/skipped"];

pub(super) const SLASH_HELP: &[(&str, &str)] = &[
    ("/board", "open the task board"),
    ("/everything", "open Everything coordinator chat"),
    ("/agents", "inspect all sub-agents"),
    ("/skipped", "show or run calls skipped in auto mode"),
    ("/rename", "rename task (or auto-name)"),
    ("/mode", "set ask, edit, plan, or auto"),
    ("/new", "start a new background task"),
    ("/open", "open a task by number or key"),
    ("/resolve", "mark task done"),
    ("/reopen", "reopen a resolved task"),
    ("/delete", "delete a resolved task"),
    ("/accept", "accept a suggested task"),
    ("/dismiss", "dismiss a suggested task"),
    ("/answer", "answer an open question"),
    ("/copy", "copy last answer to clipboard"),
    ("/web", "open watch-only web board"),
    ("/stop", "stop the running turn"),
    ("/help", "show keyboard shortcuts"),
    ("/quit", "leave (tasks keep running)"),
];

pub(super) fn slash_matches(prefix: &str) -> Vec<(&'static str, &'static str)> {
    let p = prefix.trim().to_ascii_lowercase();
    SLASH_HELP.iter().copied().filter(|(cmd, _)| cmd.starts_with(&p)).collect()
}

/// `/hlep` looks like a command; `/etc/hosts is wrong` and `/ hm` do not.
fn looks_like_command(word: &str) -> bool {
    word.strip_prefix('/').is_some_and(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
}

fn unknown(word: &str) -> String {
    let near = |known: &&&str| {
        let (a, b) = (word.trim_start_matches('/'), known.trim_start_matches('/'));
        let mut sorted = (a.chars().collect::<Vec<_>>(), b.chars().collect::<Vec<_>>());
        sorted.0.sort_unstable();
        sorted.1.sort_unstable();
        sorted.0 == sorted.1 || (a.len() >= 2 && (b.starts_with(a) || a.starts_with(b)))
    };
    match COMMANDS.iter().find(near) {
        Some(known) => format!("There is no {word} here. Did you mean {known}?"),
        None => format!("There is no {word} here. /help lists what there is."),
    }
}

pub fn typed(line: &str) -> Typed {
    let line = line.trim();
    let (word, arg) = line.split_once(char::is_whitespace).map_or((line, ""), |(w, a)| (w, a.trim()));
    let maybe = || (!arg.is_empty()).then(|| arg.to_string());
    let needs = |example: &str, made: fn(String) -> Typed| if arg.is_empty() { Typed::Wrong(format!("Write it like this: {example}")) } else { made(arg.to_string()) };
    match word {
        "" => Typed::Nothing,
        "/stop" => Typed::Stop,
        "/quit" | "/exit" => Typed::Quit,
        "/board" => Typed::Board,
        "/everything" => Typed::Everything,
        "/help" => Typed::Help,
        "/agents" => Typed::Agents,
        "/web" => Typed::Web,
        "/mode" => Typed::Mode(maybe()),
        "/new" => needs("/new fix the login page", Typed::New),
        "/open" => needs("/open 2", Typed::Open),
        "/answer" => needs("/answer allow", Typed::Answer),
        "/resolve" => Typed::Resolve(maybe()),
        "/reopen" => Typed::Reopen(maybe()),
        "/delete" => Typed::Delete(maybe()),
        "/accept" => Typed::Accept(maybe()),
        "/dismiss" => Typed::Dismiss(maybe()),
        "/rename" => Typed::Rename(maybe()),
        "/copy" => Typed::Copy,
        "/skipped" => Typed::Skipped(line.to_string()),
        _ if looks_like_command(word) => Typed::Wrong(unknown(word)),
        _ => Typed::Send(line.to_string()),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum CommandAction {
    Send(PartyCommand),
    ShowBoard,
    ShowHelp,
    ShowAgents,
    CopyLast,
    LocalNote(String),
    Quit,
    Nothing,
}

pub(super) fn next_cmd_id(next_id: &mut u64) -> String {
    let id = format!("c{next_id}");
    *next_id += 1;
    id
}

fn resolve_choice(q: &OpenQuestion, choice: &str) -> String {
    if q.choices.iter().any(|c| c == choice) {
        return choice.to_string();
    }
    let numbered = choice.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).and_then(|i| q.choices.get(i));
    numbered.cloned().unwrap_or_else(|| choice.to_string())
}

pub(super) const NO_SUGGESTION: &str = "no suggestion selected: /accept <number> or /dismiss <number>";

/// The task a `/accept` or `/dismiss` names: a board number or key, else the selected suggestion.
fn suggestion_target(drawer: &Drawer, target: Option<String>) -> Option<String> {
    match target {
        Some(key) => Some(drawer.find_task(&key).map_or(key, |t| t.task.clone())),
        None => drawer.selected_suggestion().map(|t| t.task.clone()),
    }
}

/// The task a `/resolve` or `/reopen` names, else the open one, else the selected one.
fn task_target(drawer: &Drawer, target: Option<String>) -> Option<String> {
    match target {
        Some(key) => Some(drawer.find_task(&key).map_or(key, |t| t.task.clone())),
        None => drawer.current_task.clone().or_else(|| drawer.selected_task().map(|t| t.task.clone())),
    }
}

fn looks_like_question_id(word: &str) -> bool {
    word.strip_prefix('q').is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

fn answer_from(arg: &str, drawer: &Drawer, next_id: &mut u64) -> CommandAction {
    let Some(first_q) = drawer.open_questions.first() else {
        return CommandAction::LocalNote("no open question to answer".into());
    };
    let mut answer = |q: &OpenQuestion, choice: &str| {
        CommandAction::Send(PartyCommand::Answer { id: next_cmd_id(next_id), question: q.id.clone(), choice: resolve_choice(q, choice) })
    };
    let Some((first, rest)) = arg.split_once(char::is_whitespace) else { return answer(first_q, arg) };
    let rest = rest.trim_start();
    if let Some(q) = drawer.open_questions.iter().find(|q| q.id == first).filter(|_| !rest.is_empty()) {
        return answer(q, rest);
    }
    if first_q.choices.iter().any(|c| c == arg) || first_q.choices.is_empty() {
        return answer(first_q, arg);
    }
    if looks_like_question_id(first) {
        return CommandAction::LocalNote(format!("no open question [{first}]"));
    }
    answer(first_q, arg)
}

/// The command that puts the open task (`here`), or the tasks started from the board, in `mode`.
fn set_mode(drawer: &mut Drawer, here: bool, mode: Mode, next_id: &mut u64) -> PartyCommand {
    let task = drawer.current_task.clone().filter(|_| here).unwrap_or_default();
    let id = next_cmd_id(next_id);
    drawer.pending_modes.push((id.clone(), task.clone(), mode));
    PartyCommand::SetMode { id, task, mode: mode.name().into() }
}

/// Shift-Tab: the mode after the one last asked for.
fn cycle_mode(drawer: &mut Drawer, here: bool, next_id: &mut u64) -> PartyCommand {
    let task = drawer.current_task.clone().filter(|_| here).unwrap_or_default();
    let shown = if task.is_empty() { &drawer.board_mode } else { &drawer.task_mode };
    let asked = drawer.pending_modes.iter().rev().find(|(_, of, _)| *of == task).map(|(_, _, mode)| *mode);
    let now = asked.or_else(|| shown.parse().ok()).unwrap_or(Mode::Ask);
    set_mode(drawer, here, now.next(), next_id)
}

pub(super) fn command_from_typed(action: Typed, drawer: &mut Drawer, next_id: &mut u64) -> CommandAction {
    let start = |text: String, next_id: &mut u64, dir: String| CommandAction::Send(PartyCommand::NewTask { id: next_cmd_id(next_id), dir, text });
    let no_task = || CommandAction::LocalNote("no task open: name one by its number on the board".into());
    match action {
        Typed::Mode(_) | Typed::Rename(_) if drawer.opening => CommandAction::LocalNote(OPENING.into()),
        Typed::Quit => CommandAction::Quit,
        Typed::Nothing => CommandAction::Nothing,
        Typed::Board => CommandAction::ShowBoard,
        Typed::Everything => {
            let resolved = drawer.board.iter().any(|t| t.task == EVERYTHING_KEY && t.group == "resolved");
            if drawer.current_task.as_deref() == Some(EVERYTHING_KEY) && !resolved {
                CommandAction::LocalNote("Already in Everything.".into())
            } else {
                CommandAction::Send(PartyCommand::Open { id: next_cmd_id(next_id), task: EVERYTHING_KEY.into() })
            }
        }
        Typed::Help => CommandAction::ShowHelp,
        Typed::Agents => CommandAction::ShowAgents,
        Typed::Copy => CommandAction::CopyLast,
        Typed::Wrong(why) => CommandAction::LocalNote(why),
        Typed::Web => CommandAction::Send(PartyCommand::WebLink { id: WEB_LINK_ID.into() }),
        Typed::Stop => CommandAction::Send(PartyCommand::Stop { id: next_cmd_id(next_id) }),
        Typed::Mode(None) => CommandAction::LocalNote(format!("{}. Change it with /mode ask, edit, plan or auto.", mode_words(party_chat::mode_here(drawer)))),
        Typed::Mode(Some(name)) => match name.parse::<Mode>() {
            Ok(mode) => CommandAction::Send(set_mode(drawer, true, mode, next_id)),
            Err(why) => CommandAction::LocalNote(why.to_string()),
        },
        Typed::Skipped(text) if drawer.current_task.is_some() => CommandAction::Send(PartyCommand::Send { id: next_cmd_id(next_id), text }),
        Typed::Skipped(_) => CommandAction::LocalNote("no task open".into()),
        Typed::Send(text) if drawer.current_task.is_some() || drawer.opening => CommandAction::Send(PartyCommand::Send { id: next_cmd_id(next_id), text }),
        Typed::Send(text) | Typed::New(text) => start(text, next_id, drawer.new_task_dir().to_string()),
        Typed::Open(target) => {
            let task = drawer.find_task(&target).map(|t| t.task.clone()).unwrap_or(target);
            CommandAction::Send(PartyCommand::Open { id: next_cmd_id(next_id), task })
        }
        Typed::Resolve(target) => match task_target(drawer, target) {
            Some(task) => CommandAction::Send(PartyCommand::Resolve { id: next_cmd_id(next_id), task }),
            None => no_task(),
        },
        Typed::Reopen(target) => match task_target(drawer, target) {
            Some(task) => CommandAction::Send(PartyCommand::Reopen { id: next_cmd_id(next_id), task }),
            None => no_task(),
        },
        Typed::Delete(target) => match task_target(drawer, target) {
            Some(task) => {
                let id = next_cmd_id(next_id);
                drawer.pending_deletes.push((id.clone(), task.clone()));
                CommandAction::Send(PartyCommand::Delete { id, task })
            }
            None => no_task(),
        },
        Typed::Accept(target) => match suggestion_target(drawer, target) {
            Some(task) => CommandAction::Send(PartyCommand::Accept { id: next_cmd_id(next_id), task }),
            None => CommandAction::LocalNote(NO_SUGGESTION.into()),
        },
        Typed::Dismiss(target) => match suggestion_target(drawer, target) {
            Some(task) => CommandAction::Send(PartyCommand::Dismiss { id: next_cmd_id(next_id), task }),
            None => CommandAction::LocalNote(NO_SUGGESTION.into()),
        },
        Typed::Rename(title) => match task_target(drawer, None) {
            Some(task) => CommandAction::Send(PartyCommand::Rename { id: next_cmd_id(next_id), task, title }),
            None => no_task(),
        },
        Typed::Answer(arg) => answer_from(&arg, drawer, next_id),
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum KeyOutcome {
    Continue,
    Quit,
    CopyLast,
    Send(PartyCommand),
}

fn ctrl(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
}

fn alt(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::ALT)
}

/// Enter that adds a line instead of sending: with Alt or Shift, or after a `\`.
fn breaks_line(key: &KeyEvent, text: &Editor) -> bool {
    key.code == KeyCode::Enter && (key.modifiers.intersects(KeyModifiers::ALT | KeyModifiers::SHIFT) || text.before_cursor().ends_with('\\'))
}

/// The keys that write and move in `text`; `false` when `key` is none of them.
fn edit(text: &mut Editor, key: &KeyEvent) -> bool {
    match key.code {
        _ if breaks_line(key, text) => {
            if !key.modifiers.intersects(KeyModifiers::ALT | KeyModifiers::SHIFT) && text.before_cursor().ends_with('\\') {
                text.backspace();
            }
            text.insert_char('\n');
        }
        KeyCode::Char('j') if ctrl(key) => text.insert_char('\n'),
        KeyCode::Backspace if ctrl(key) || alt(key) => text.delete_word_back(),
        KeyCode::Backspace => text.backspace(),
        KeyCode::Delete => text.delete(),
        KeyCode::Left if ctrl(key) || alt(key) => text.word_left(),
        KeyCode::Right if ctrl(key) || alt(key) => text.word_right(),
        KeyCode::Left => text.left(),
        KeyCode::Right => text.right(),
        KeyCode::Home => text.home(),
        KeyCode::End => text.end(),
        KeyCode::Char('a') if ctrl(key) => text.home(),
        KeyCode::Char('e') if ctrl(key) => text.end(),
        KeyCode::Char('w') if ctrl(key) => text.delete_word_back(),
        KeyCode::Char('u') if ctrl(key) => text.kill_to_start(),
        KeyCode::Char('k') if ctrl(key) => text.kill_to_end(),
        KeyCode::Char('b') if alt(key) => text.word_left(),
        KeyCode::Char('f') if alt(key) => text.word_right(),
        KeyCode::Char(c) if !ctrl(key) && !alt(key) => text.insert_char(c),
        _ => return false,
    }
    true
}

pub(super) fn can_paste(drawer: &Drawer) -> bool {
    !drawer.show_help && !drawer.show_agents && (drawer.writing_new || drawer.screen == Screen::Chat || (drawer.screen == Screen::Board && (drawer.replying || drawer.filtering)))
}

pub(super) fn handle_paste(text: &str, drawer: &mut Drawer) {
    if drawer.show_help || drawer.show_agents {
        return;
    }
    drawer.notice = None;
    if drawer.writing_new {
        drawer.new_task.insert_str(text);
    } else if drawer.screen == Screen::Board && drawer.replying {
        drawer.reply_input.insert_str(text);
    } else if drawer.screen == Screen::Board && drawer.filtering {
        for c in text.chars() {
            if !c.is_control() {
                drawer.board_filter.push(c);
            }
        }
        drawer.clamp_selection();
    } else if drawer.screen == Screen::Chat {
        drawer.input.insert_str(text);
        drawer.slash_selected = 0;
    } else {
        drawer.tell(Role::Secondary, "Press n first, then paste the task's message.");
    }
}

const OPENING: &str = "Not yet: the chat is still opening.";

/// A key while there is no daemon to talk to: what is written stays, to be sent later. `true` leaves.
pub(super) fn key_while_away(key: &KeyEvent, drawer: &mut Drawer) -> bool {
    if ctrl(key) && matches!(key.code, KeyCode::Char('c' | 'd')) {
        return true;
    }
    match drawer.screen {
        _ if drawer.writing_new => drop(edit(&mut drawer.new_task, key)),
        Screen::Board if drawer.replying => drop(edit(&mut drawer.reply_input, key)),
        Screen::Chat => drop(edit(&mut drawer.input, key)),
        Screen::Board => return !drawer.filtering && key.code == KeyCode::Char('q'),
    }
    false
}

pub(super) fn handle_key(key: KeyEvent, drawer: &mut Drawer, next_id: &mut u64) -> KeyOutcome {
    drawer.notice = None;
    let confirming = drawer.confirming.take();
    if drawer.show_help {
        match key.code {
            KeyCode::Char('c' | 'd') if ctrl(&key) => return KeyOutcome::Quit,
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?' | 'q') => drawer.show_help = false,
            _ => {}
        }
        return KeyOutcome::Continue;
    }
    if drawer.show_agents {
        match key.code {
            KeyCode::Char('c' | 'd') if ctrl(&key) => return KeyOutcome::Quit,
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => drawer.show_agents = false,
            KeyCode::Char('a') if alt(&key) => drawer.show_agents = false,
            KeyCode::Up | KeyCode::Char('k') => drawer.move_agent_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => drawer.move_agent_selection(1),
            KeyCode::PageUp => drawer.move_agent_selection(-6),
            KeyCode::PageDown => drawer.move_agent_selection(6),
            KeyCode::Home => drawer.selected_agent = 0,
            KeyCode::End => drawer.move_agent_selection(isize::MAX / 2),
            _ => {}
        }
        return KeyOutcome::Continue;
    }
    if key.code == KeyCode::BackTab || (key.code == KeyCode::Tab && key.modifiers.contains(KeyModifiers::SHIFT)) {
        let here = drawer.screen == Screen::Chat && !drawer.writing_new;
        if here && drawer.opening {
            drawer.tell(Role::Secondary, OPENING);
            return KeyOutcome::Continue;
        }
        return KeyOutcome::Send(cycle_mode(drawer, here, next_id));
    }
    if drawer.writing_new {
        return new_task_key(key, drawer, next_id);
    }
    if drawer.screen == Screen::Board && drawer.replying {
        return board_reply_key(key, drawer, next_id);
    }
    if drawer.screen == Screen::Board && drawer.filtering {
        return board_filter_key(key, drawer);
    }
    if key.code == KeyCode::Tab {
        if drawer.screen == Screen::Chat && drawer.input.text().starts_with('/') && !drawer.input.text().contains(char::is_whitespace) {
            let matches = slash_matches(drawer.input.text());
            if let Some((cmd, _)) = matches.get(drawer.slash_selected.min(matches.len().saturating_sub(1))) {
                drawer.input.set(cmd);
                drawer.slash_selected = 0;
                return KeyOutcome::Continue;
            }
        }
        return next_waiting(drawer, next_id);
    }
    match drawer.screen {
        Screen::Board => board_key(key, drawer, confirming, next_id),
        Screen::Chat => chat_key(key, drawer, next_id),
    }
}

fn new_task_key(key: KeyEvent, drawer: &mut Drawer, next_id: &mut u64) -> KeyOutcome {
    match key.code {
        KeyCode::Esc => {
            drawer.writing_new = false;
            if !drawer.new_task.is_empty() {
                drawer.tell(Role::Secondary, "Your message is kept: n opens it again.");
            }
        }
        KeyCode::Char('c' | 'd') if ctrl(&key) => {
            if drawer.new_task.is_empty() {
                drawer.writing_new = false;
            } else {
                drawer.new_task.take();
            }
        }
        KeyCode::Enter if !breaks_line(&key, &drawer.new_task) => {
            let text = drawer.new_task.text().trim().to_string();
            if !text.is_empty() {
                let dir = drawer.new_task_dir().to_string();
                drawer.new_task.take();
                drawer.writing_new = false;
                drawer.leave_for_chat();
                drawer.sending.push(text.clone());
                return KeyOutcome::Send(PartyCommand::NewTask { id: next_cmd_id(next_id), dir, text });
            }
        }
        KeyCode::Up => {
            drawer.new_task.up();
        }
        KeyCode::Down => {
            drawer.new_task.down();
        }
        _ => {
            edit(&mut drawer.new_task, &key);
        }
    }
    KeyOutcome::Continue
}

fn open(drawer: &mut Drawer, task: String, next_id: &mut u64) -> KeyOutcome {
    let resolved = drawer.board.iter().any(|t| t.task == task && t.group == "resolved");
    if drawer.current_task.as_deref() == Some(task.as_str()) && !resolved {
        drawer.screen = Screen::Chat;
        return KeyOutcome::Continue;
    }
    drawer.leave_for_chat();
    KeyOutcome::Send(PartyCommand::Open { id: next_cmd_id(next_id), task })
}

/// Tab: the next task after the open one that waits for the person or failed.
fn next_waiting(drawer: &mut Drawer, next_id: &mut u64) -> KeyOutcome {
    let wanting: Vec<String> = drawer.ordered_tasks().iter().filter(|t| matches!(t.status.as_str(), "waiting for you" | "failed")).map(|t| t.task.clone()).collect();
    let here = drawer.current_task.as_ref().filter(|_| drawer.screen == Screen::Chat).and_then(|key| wanting.iter().position(|t| t == key));
    match (wanting.len(), here) {
        (0, _) | (1, Some(_)) => {
            drawer.tell(Role::Secondary, "No other task needs you.");
            KeyOutcome::Continue
        }
        (n, here) => open(drawer, wanting[here.map_or(0, |i| (i + 1) % n)].clone(), next_id),
    }
}

fn board_reply_key(key: KeyEvent, drawer: &mut Drawer, next_id: &mut u64) -> KeyOutcome {
    match key.code {
        KeyCode::Esc => {
            drawer.replying = false;
            drawer.reply_target = None;
            drawer.reply_input.take();
        }
        KeyCode::Char('c' | 'd') if ctrl(&key) => {
            if drawer.reply_input.is_empty() {
                drawer.replying = false;
                drawer.reply_target = None;
            } else {
                drawer.reply_input.take();
            }
        }
        KeyCode::Enter if !breaks_line(&key, &drawer.reply_input) => {
            let text = drawer.reply_input.text().trim().to_string();
            if !text.is_empty() {
                let target = drawer.reply_target.take().or_else(|| drawer.selected_task().map(|t| t.task.clone()));
                if let Some(task) = target {
                    drawer.reply_input.take();
                    drawer.replying = false;
                    return KeyOutcome::Send(PartyCommand::SendTask { id: next_cmd_id(next_id), task, text });
                }
            }
        }
        KeyCode::Up => {
            drawer.reply_input.up();
        }
        KeyCode::Down => {
            drawer.reply_input.down();
        }
        _ => {
            edit(&mut drawer.reply_input, &key);
        }
    }
    KeyOutcome::Continue
}

fn board_filter_key(key: KeyEvent, drawer: &mut Drawer) -> KeyOutcome {
    match key.code {
        KeyCode::Char('c' | 'd') if ctrl(&key) => return KeyOutcome::Quit,
        KeyCode::Esc => {
            drawer.board_filter.clear();
            drawer.filtering = false;
            drawer.clamp_selection();
        }
        KeyCode::Enter => {
            drawer.filtering = false;
        }
        KeyCode::Up => drawer.move_selection(-1),
        KeyCode::Down => drawer.move_selection(1),
        KeyCode::Backspace => {
            drawer.board_filter.pop();
            drawer.clamp_selection();
        }
        KeyCode::Char('u') if ctrl(&key) => {
            drawer.board_filter.clear();
            drawer.clamp_selection();
        }
        KeyCode::Char(c) if !ctrl(&key) && !alt(&key) => {
            drawer.board_filter.push(c);
            drawer.clamp_selection();
        }
        _ => {}
    }
    KeyOutcome::Continue
}

fn board_key(key: KeyEvent, drawer: &mut Drawer, confirming: Option<String>, next_id: &mut u64) -> KeyOutcome {
    let scheduled = drawer.board_tab == BoardTab::Scheduled;
    let selected = if scheduled { None } else { drawer.selected_task().cloned() };
    let suggestion = selected.as_ref().is_some_and(|t| t.group == "suggested");
    let again = |task: &str| confirming.as_deref() == Some(task);
    let board_question_visible = party_board::preview_visible(drawer, drawer.cols, drawer.rows);
    let board_card_fresh = drawer.selected_at.is_some_and(|t| t.elapsed() < CARD_GRACE);
    if !scheduled && board_question_visible && !board_card_fresh && !ctrl(&key) && !alt(&key) && key.kind != KeyEventKind::Repeat {
        if let KeyCode::Char(c @ '1'..='9') = key.code {
            let at = c as usize - '1' as usize;
            if let Some(task) = selected.as_ref() {
                if let Some(q) = task.question.as_ref().filter(|q| at < q.choices.len()) {
                    return KeyOutcome::Send(PartyCommand::AnswerTask {
                        id: next_cmd_id(next_id),
                        task: task.task.clone(),
                        question: q.id.clone(),
                        choice: q.choices[at].clone(),
                    });
                }
                if drawer.current_task.as_deref() == Some(task.task.as_str()) {
                    if let Some(q) = drawer.open_questions.first().filter(|q| at < q.choices.len()) {
                        return KeyOutcome::Send(PartyCommand::AnswerTask {
                            id: next_cmd_id(next_id),
                            task: task.task.clone(),
                            question: q.id.clone(),
                            choice: q.choices[at].clone(),
                        });
                    }
                }
            }
        }
    }
    match key.code {
        KeyCode::Char('c' | 'd') if ctrl(&key) => return KeyOutcome::Quit,
        KeyCode::Char('b') if ctrl(&key) || alt(&key) => drawer.screen = Screen::Chat,
        KeyCode::Char('g') if ctrl(&key) => drawer.screen = Screen::Chat,
        KeyCode::Char(_) if ctrl(&key) || alt(&key) => {}
        KeyCode::Char('q') => return KeyOutcome::Quit,
        KeyCode::Char('?') => drawer.show_help = true,
        KeyCode::Esc if !drawer.board_filter.is_empty() => {
            drawer.board_filter.clear();
            drawer.clamp_selection();
        }
        KeyCode::Char('[') | KeyCode::Char('h') | KeyCode::Left => drawer.set_board_tab(drawer.board_tab.prev()),
        KeyCode::Char(']') | KeyCode::Char('l') | KeyCode::Right => drawer.set_board_tab(drawer.board_tab.next()),
        KeyCode::Char('/') => drawer.filtering = true,
        KeyCode::Up | KeyCode::Char('k') => drawer.move_selection(-1),
        KeyCode::Down | KeyCode::Char('j') => drawer.move_selection(1),
        KeyCode::PageUp => drawer.move_selection(-8),
        KeyCode::PageDown => drawer.move_selection(8),
        KeyCode::Home => drawer.move_selection(isize::MIN / 2),
        KeyCode::End => drawer.move_selection(isize::MAX / 2),
        KeyCode::Char('n') => drawer.writing_new = true,
        KeyCode::Char('e') => return open(drawer, EVERYTHING_KEY.into(), next_id),
        KeyCode::Char('w') => return KeyOutcome::Send(PartyCommand::WebLink { id: WEB_LINK_ID.into() }),
        KeyCode::Char('i') if scheduled => {}
        KeyCode::Char('i') if suggestion => drawer.tell(Role::Secondary, "This one is a suggestion: a starts it, x drops it."),
        KeyCode::Char('i') if selected.is_some() => {
            drawer.reply_target = selected.as_ref().map(|t| t.task.clone());
            drawer.replying = true;
        }
        KeyCode::Enter if scheduled => {}
        KeyCode::Enter if suggestion => drawer.tell(Role::Secondary, "This one is a suggestion: a starts it, x drops it."),
        KeyCode::Enter => {
            if let Some(task) = selected {
                return open(drawer, task.task, next_id);
            }
            if drawer.board_tab == BoardTab::Active && drawer.board_filter.is_empty() {
                drawer.writing_new = true;
            }
        }
        KeyCode::Char('a') if scheduled => {}
        KeyCode::Char('a') if suggestion => {
            let task = selected.expect("a suggestion is selected").task;
            drawer.leave_for_chat();
            return KeyOutcome::Send(PartyCommand::Accept { id: next_cmd_id(next_id), task });
        }
        KeyCode::Char('a') => drawer.tell(Role::Secondary, "a is for suggested tasks."),
        KeyCode::Char('x') if scheduled => {}
        KeyCode::Char('x') if suggestion => {
            let task = selected.expect("a suggestion is selected");
            if again(&task.task) {
                return KeyOutcome::Send(PartyCommand::Dismiss { id: next_cmd_id(next_id), task: task.task });
            }
            drawer.tell(Role::Decide, &format!("Press x again to drop “{}”. It cannot be brought back.", title_of(&task)));
            drawer.confirming = Some(task.task);
        }
        KeyCode::Char('x') => {
            let Some(task) = selected else { return KeyOutcome::Continue };
            if task.task == EVERYTHING_KEY {
                drawer.tell(Role::Secondary, "Everything cannot be deleted.");
            } else if task.group == "resolved" {
                if again(&task.task) {
                    let id = next_cmd_id(next_id);
                    drawer.pending_deletes.push((id.clone(), task.task.clone()));
                    return KeyOutcome::Send(PartyCommand::Delete { id, task: task.task });
                }
                drawer.tell(Role::Decide, &format!("Press x again to delete “{}”. It cannot be brought back.", title_of(&task)));
                drawer.confirming = Some(task.task);
            } else {
                drawer.tell(Role::Secondary, "Resolve it first with r, then press x twice to delete.");
            }
        }
        KeyCode::Char('r') if scheduled => {}
        KeyCode::Char('r') if suggestion => drawer.tell(Role::Secondary, "This one is a suggestion: a starts it, x drops it."),
        KeyCode::Char('r') => {
            let Some(task) = selected else { return KeyOutcome::Continue };
            if matches!(task.status.as_str(), "working" | "waiting for you") && !again(&task.task) {
                drawer.tell(Role::Decide, "It is still running; resolving stops the turn. Press r again to resolve it.");
                drawer.confirming = Some(task.task);
            } else if let Some(cmd) = drawer.resolve_or_reopen_command(next_cmd_id(next_id), None) {
                return KeyOutcome::Send(cmd);
            }
        }
        _ => {}
    }
    KeyOutcome::Continue
}

/// ↑ and ↓ past the first and last line: the messages this task was sent before.
fn recall(drawer: &mut Drawer, back: bool) {
    let mut sent: Vec<String> = Vec::new();
    for entry in drawer.chat_entries.iter().rev() {
        if let ChatEntry::User { text, .. } = entry {
            if sent.last() != Some(text) {
                sent.push(text.clone());
            }
        }
    }
    let at = if back { (drawer.recalled + 1).min(sent.len()) } else { drawer.recalled.saturating_sub(1) };
    if at == drawer.recalled {
        return;
    }
    if drawer.recalled == 0 {
        drawer.unsent = drawer.input.text().to_string();
    }
    drawer.recalled = at;
    let text = if at == 0 { drawer.unsent.clone() } else { sent[at - 1].clone() };
    drawer.input.set(&text);
}

fn number_answers(key: &KeyEvent, drawer: &Drawer) -> Option<usize> {
    let KeyCode::Char(c @ '1'..='9') = key.code else { return None };
    let at = c as usize - '1' as usize;
    let fits = drawer.open_questions.first().is_some_and(|q| at < q.choices.len());
    (fits && drawer.input.is_empty() && !ctrl(key) && !alt(key)).then_some(at)
}

/// Alt-↑ / Alt-↓ in chat: jump directly to the previous or next non-suggested task.
fn step_task(drawer: &mut Drawer, delta: isize, next_id: &mut u64) -> KeyOutcome {
    let tasks: Vec<String> = drawer.ordered_tasks().iter().filter(|t| t.group != "suggested").map(|t| t.task.clone()).collect();
    if tasks.len() < 2 {
        return KeyOutcome::Continue;
    }
    let cur = drawer.current_task.as_deref().and_then(|k| tasks.iter().position(|t| t == k)).unwrap_or(0);
    let next = (cur as isize + delta).rem_euclid(tasks.len() as isize) as usize;
    open(drawer, tasks[next].clone(), next_id)
}

fn chat_key(key: KeyEvent, drawer: &mut Drawer, next_id: &mut u64) -> KeyOutcome {
    if let Some(at) = number_answers(&key, drawer) {
        let fresh = drawer.asked_at.is_some_and(|t: Instant| t.elapsed() < CARD_GRACE);
        if fresh || key.kind == KeyEventKind::Repeat {
            return KeyOutcome::Continue;
        }
        let q = &drawer.open_questions[0];
        let (question, choice) = (q.id.clone(), q.choices[at].clone());
        drawer.answering = Some(format!("{} {}", q.ask, q.summary.lines().next().unwrap_or_default()));
        return KeyOutcome::Send(PartyCommand::Answer { id: next_cmd_id(next_id), question, choice });
    }
    match key.code {
        KeyCode::Char('b') if ctrl(&key) || (alt(&key) && drawer.input.is_empty()) => {
            drawer.select_current_task();
            drawer.screen = Screen::Board;
            drawer.selected_at = Some(Instant::now());
        }
        KeyCode::Char('g') if ctrl(&key) => {
            drawer.select_current_task();
            drawer.screen = Screen::Board;
            drawer.selected_at = Some(Instant::now());
        }
        KeyCode::Char('a') if alt(&key) => {
            if !drawer.has_agents() {
                drawer.tell(Role::Secondary, "No sub-agents in this task yet.");
            } else {
                drawer.selected_agent = 0;
                drawer.show_agents = true;
            }
        }
        KeyCode::Char('d') if ctrl(&key) && !drawer.input.is_empty() => drawer.input.delete(),
        KeyCode::Char('c' | 'd') if ctrl(&key) => {
            if drawer.input.is_empty() {
                return KeyOutcome::Quit;
            }
            drawer.input.take();
        }
        KeyCode::Char('?') if drawer.input.is_empty() => drawer.show_help = true,
        KeyCode::PageUp => drawer.chat_scroll = drawer.chat_scroll.saturating_add(drawer.page),
        KeyCode::PageDown => drawer.chat_scroll = drawer.chat_scroll.saturating_sub(drawer.page),
        KeyCode::End if drawer.chat_scroll > 0 => drawer.chat_scroll = 0,
        KeyCode::Esc => {
            let typed_now = drawer.input.text();
            if typed_now.starts_with('/') && !typed_now.contains(char::is_whitespace) && !slash_matches(typed_now).is_empty() {
                drawer.input.take();
                drawer.slash_selected = 0;
                return KeyOutcome::Continue;
            }
            if matches!(party_chat::status_now(drawer), "working" | "waiting for you") {
                return KeyOutcome::Send(PartyCommand::Stop { id: next_cmd_id(next_id) });
            }
            drawer.tell(Role::Secondary, text!("Nothing is running. ", word::CTRL_B, " goes to the board."));
        }
        KeyCode::Up if alt(&key) => return step_task(drawer, -1, next_id),
        KeyCode::Down if alt(&key) => return step_task(drawer, 1, next_id),
        KeyCode::Up if key.modifiers.contains(KeyModifiers::SHIFT) => drawer.chat_scroll = drawer.chat_scroll.saturating_add(3),
        KeyCode::Down if key.modifiers.contains(KeyModifiers::SHIFT) => drawer.chat_scroll = drawer.chat_scroll.saturating_sub(3),
        KeyCode::Up => {
            let typed_now = drawer.input.text();
            if typed_now.starts_with('/') && !typed_now.contains(char::is_whitespace) {
                let matches = slash_matches(typed_now);
                if !matches.is_empty() {
                    let cur = drawer.slash_selected.min(matches.len() - 1);
                    drawer.slash_selected = if cur == 0 { matches.len() - 1 } else { cur - 1 };
                    return KeyOutcome::Continue;
                }
            }
            if !drawer.input.up() {
                recall(drawer, true);
            }
        }
        KeyCode::Down => {
            let typed_now = drawer.input.text();
            if typed_now.starts_with('/') && !typed_now.contains(char::is_whitespace) {
                let matches = slash_matches(typed_now);
                if !matches.is_empty() {
                    let cur = drawer.slash_selected.min(matches.len() - 1);
                    drawer.slash_selected = (cur + 1) % matches.len();
                    return KeyOutcome::Continue;
                }
            }
            if !drawer.input.down() {
                recall(drawer, false);
            }
        }
        KeyCode::Enter if !breaks_line(&key, &drawer.input) => {
            let typed_now = drawer.input.text().trim();
            if typed_now.starts_with('/') && !typed_now.contains(char::is_whitespace) && !COMMANDS.contains(&typed_now) {
                let matches = slash_matches(typed_now);
                if let Some(&(cmd, _)) = matches.get(drawer.slash_selected.min(matches.len().saturating_sub(1))) {
                    drawer.slash_selected = 0;
                    if matches!(cmd, "/new" | "/open" | "/answer") {
                        drawer.input.set(&format!("{cmd} "));
                        return KeyOutcome::Continue;
                    }
                    drawer.input.set(cmd);
                    return send_line(drawer, next_id);
                }
            }
            drawer.slash_selected = 0;
            return send_line(drawer, next_id);
        }
        _ => {
            if edit(&mut drawer.input, &key) {
                drawer.slash_selected = 0;
            }
        }
    }
    KeyOutcome::Continue
}

fn send_line(drawer: &mut Drawer, next_id: &mut u64) -> KeyOutcome {
    let line = typed(drawer.input.text());
    let kept = matches!(line, Typed::Wrong(_));
    let action = command_from_typed(line, drawer, next_id);
    if !kept {
        drawer.input.take();
        drawer.recalled = 0;
    }
    match action {
        CommandAction::Quit => return KeyOutcome::Quit,
        CommandAction::ShowBoard => {
            drawer.select_current_task();
            drawer.screen = Screen::Board;
            drawer.selected_at = Some(Instant::now());
        }
        CommandAction::ShowHelp => drawer.show_help = true,
        CommandAction::ShowAgents => {
            if !drawer.has_agents() {
                drawer.tell(Role::Secondary, "No sub-agents in this task yet.");
            } else {
                drawer.selected_agent = 0;
                drawer.show_agents = true;
            }
        }
        CommandAction::CopyLast => return KeyOutcome::CopyLast,
        CommandAction::LocalNote(note) => drawer.tell(Role::Decide, &note),
        CommandAction::Nothing => {}
        CommandAction::Send(cmd) => {
            drawer.chat_scroll = 0;
            match &cmd {
                PartyCommand::Open { .. } | PartyCommand::Accept { .. } => drawer.leave_for_chat(),
                PartyCommand::NewTask { text, .. } => {
                    drawer.leave_for_chat();
                    drawer.sending.push(text.clone());
                }
                PartyCommand::Send { text, .. } if text.split_whitespace().next() != Some("/skipped") => {
                    drawer.sending.push(text.clone());
                }
                _ => {}
            }
            return KeyOutcome::Send(cmd);
        }
    }
    KeyOutcome::Continue
}
