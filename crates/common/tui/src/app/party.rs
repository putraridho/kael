//! `kael party`: a terminal onto the daemon's party task. It runs nothing itself,
//! so closing it stops nothing.

use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossterm::event::{Event as TermEvent, EventStream, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use futures_util::{FutureExt, StreamExt};
use kael_approval::domain::mode::Mode;
use kael_backend::Todo;
use kael_orchestration::interface::mcp::daemon::PartyHello;
use kael_orchestration::interface::mcp::proxy::connect_party;
use kael_turn::domain::party_event::{BoardSchedule, BoardTask, BoardWorker, Numbered, PartyCommand, PartyEvent, PartyLine, is_channel, HERE};
use kael_turn::infrastructure::party_wire::{parse_line, write_command};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::{Interval, MissedTickBehavior};

use super::frontend_loop::tty_io;
use super::party_board::{self, mode_words};
use super::party_chat::{self, ChatEntry};
use super::party_frame::{self, Frame, Painter};
use super::party_keys::{can_paste, command_from_typed, handle_key, handle_paste, key_while_away, typed, CommandAction, KeyOutcome};
use super::screen_state::Moments;
use crate::input::editor::Editor;
use crate::render::look::{Look, Role};
use crate::render::motion::{self, Motion};
use crate::render::width::{clean, clean_keep_tabs, terminal_width};
use crate::render::Style;
use crate::tty::terminal_environment;
use crate::views::screen_selection::{self, Pane, Selection};

const RECONNECT_TRIES: u32 = 5;
pub(super) const WEB_LINK_ID: &str = "web1";
const NO_WEB_PAGE: &str = "this daemon has no web page; restart it";
/// Lines already waiting are taken in together, up to this many, before the screen is drawn.
const LINES_AT_ONCE: usize = 256;

pub(super) fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Chat,
    Board,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoardTab {
    #[default]
    Active,
    Suggested,
    Scheduled,
    Resolved,
}

impl BoardTab {
    pub fn next(self) -> Self {
        match self {
            Self::Active => Self::Suggested,
            Self::Suggested => Self::Scheduled,
            Self::Scheduled => Self::Resolved,
            Self::Resolved => Self::Active,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Active => Self::Resolved,
            Self::Suggested => Self::Active,
            Self::Scheduled => Self::Suggested,
            Self::Resolved => Self::Scheduled,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SubAgentEntry {
    pub id: String,
    pub name: String,
    pub model: Option<String>,
    pub prompt: Option<String>,
    pub state: String,
    pub message: Option<String>,
    pub updated_ms: u64,
    pub is_worker: bool,
}

pub(super) fn is_live_agent_state(state: &str) -> bool {
    matches!(state, "spawned" | "running" | "grilling")
}

fn worker_model_label(provider: &str, model: &str) -> Option<String> {
    let p = provider.trim();
    let m = model.trim();
    match (p, m) {
        ("", "") => None,
        ("", m) => Some(m.to_string()),
        (p, "") => Some(p.to_string()),
        (p, m) if m.starts_with(&format!("{p}/")) => Some(m.to_string()),
        (p, m) => Some(format!("{p}/{m}")),
    }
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
    /// A task came to need the person since the bell last rang.
    bell: bool,
    pub board_tab: BoardTab,
    pub schedules: Vec<BoardSchedule>,
    pub selected: usize,
    pub selected_schedule: usize,
    pub board_filter: String,
    pub filtering: bool,
    pub(super) replying: bool,
    pub(super) reply_target: Option<String>,
    pub(super) reply_input: Editor,
    pub current_task: Option<String>,
    pub open_questions: Vec<OpenQuestion>,
    pub show_help: bool,
    pub show_agents: bool,
    pub selected_agent: usize,
    pub(super) task_dir: String,
    pub(super) task_mode: String,
    pub(super) task_status: String,
    pub(super) task_terminals: usize,
    pub(super) task_todos: Vec<Todo>,
    pub(super) task_sub_agents: Vec<SubAgentEntry>,
    pub(super) last_speaker: String,
    pub(super) last_route: Option<(Option<String>, Option<String>)>,
    /// Latest reasoning line shown on the working row while a turn runs (kept out of scrollback).
    pub(super) live_thought: Option<String>,
    /// True between `TurnStarted` and `TurnEnded` on the open task.
    pub(super) turn_active: bool,
    /// Number of `PartyEvent::User` messages not yet started or absorbed via `Steered`.
    pub(super) unstarted_users: usize,
    pub(super) chat_scroll: usize,
    pub(super) chat_entries: Vec<ChatEntry>,
    /// Rows a page key scrolls.
    pub(super) page: usize,
    /// The project this terminal was started in; tasks from elsewhere say so.
    pub(super) home_dir: String,
    /// Where clipboard images are saved when pasting with Ctrl-V.
    pub(super) state_dir: Option<PathBuf>,
    /// The mode tasks started from this terminal run in.
    pub(super) board_mode: String,
    /// Mode changes asked for and not yet answered: command, task (empty: new tasks), mode.
    pub(super) pending_modes: Vec<(String, String, Mode)>,
    /// Delete commands asked for and not yet acked: `(cmd_id, task_key)`.
    pub(super) pending_deletes: Vec<(String, String)>,
    pub(super) input: Editor,
    /// Highlighted item in the `/` slash-command menu.
    pub(super) slash_selected: usize,
    /// What was being written to each task when another one was opened.
    drafts: HashMap<String, String>,
    pub(super) new_task: Editor,
    pub(super) writing_new: bool,
    /// One line above the keys, until the next key.
    pub(super) notice: Option<(Role, String)>,
    /// The task a key must be pressed twice for.
    pub(super) confirming: Option<String>,
    pub(super) opening: bool,
    /// Messages sent and not yet come back from the daemon.
    pub(super) sending: Vec<String>,
    pub(super) asked_at: Option<Instant>,
    pub(super) answering: Option<String>,
    pub(super) recalled: usize,
    pub(super) unsent: String,
    pub(super) motion: Motion,
    pub(super) moments: Moments,
    pub(super) started: Instant,
    pub(super) working_since: Option<Instant>,
    pub(super) board_seeded: bool,
    pub(super) chat_arrived: Vec<Option<Instant>>,
    pub(super) cols: usize,
    pub(super) rows: usize,
    pub(super) selected_at: Option<Instant>,
    pub(super) selection: Option<Selection>,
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
            bell: false,
            board_tab: BoardTab::Active,
            schedules: Vec::new(),
            selected: 0,
            selected_schedule: 0,
            board_filter: String::new(),
            filtering: false,
            replying: false,
            reply_target: None,
            reply_input: Editor::default(),
            current_task: None,
            open_questions: Vec::new(),
            show_help: false,
            show_agents: false,
            selected_agent: 0,
            task_dir: String::new(),
            task_mode: String::new(),
            task_status: String::new(),
            task_terminals: 0,
            task_todos: Vec::new(),
            task_sub_agents: Vec::new(),
            last_speaker: "kael".into(),
            last_route: None,
            live_thought: None,
            turn_active: false,
            unstarted_users: 0,
            chat_scroll: 0,
            chat_entries: Vec::new(),
            page: 10,
            home_dir: String::new(),
            state_dir: None,
            board_mode: Mode::default().name().into(),
            pending_modes: Vec::new(),
            pending_deletes: Vec::new(),
            input: Editor::default(),
            slash_selected: 0,
            drafts: HashMap::new(),
            new_task: Editor::default(),
            writing_new: false,
            notice: None,
            confirming: None,
            opening: false,
            sending: Vec::new(),
            asked_at: None,
            answering: None,
            recalled: 0,
            unsent: String::new(),
            motion: Motion::STILL,
            moments: Moments::default(),
            started: Instant::now(),
            working_since: None,
            board_seeded: false,
            chat_arrived: Vec::new(),
            cols: 0,
            rows: 0,
            selected_at: None,
            selection: None,
        }
    }

    pub(super) fn tell(&mut self, role: Role, text: &str) {
        self.notice = Some((role, clean(text).replace('\n', " ")));
    }

    pub fn ordered_tasks(&self) -> Vec<&BoardTask> {
        let mut out = Vec::with_capacity(self.board.len());
        for group in ["important", "suggested", "resolved"] {
            let from = out.len();
            out.extend(self.board.iter().filter(|t| t.group == group));
            if group == "important" {
                party_board::sort_by_channel(&mut out[from..]);
            }
        }
        out.extend(self.board.iter().filter(|t| !matches!(t.group.as_str(), "important" | "suggested" | "resolved")));
        out
    }

    pub fn visible_tasks(&self) -> Vec<&BoardTask> {
        let tasks = self.ordered_tasks();
        let filtered_tab: Vec<&BoardTask> = match self.board_tab {
            BoardTab::Active => tasks.into_iter().filter(|t| t.group != "resolved").collect(),
            BoardTab::Suggested => tasks.into_iter().filter(|t| t.group == "suggested").collect(),
            BoardTab::Scheduled => return Vec::new(),
            BoardTab::Resolved => tasks.into_iter().filter(|t| t.group == "resolved").collect(),
        };
        let needle = self.board_filter.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return filtered_tab;
        }
        filtered_tab
            .into_iter()
            .filter(|t| {
                party_board::title_of(t).to_ascii_lowercase().contains(&needle)
                    || t.channel.as_ref().and_then(|key| self.board.iter().find(|c| c.task == *key)).is_some_and(|c| c.title.to_ascii_lowercase().contains(&needle))
                    || t.summary.as_deref().is_some_and(|s| s.to_ascii_lowercase().contains(&needle))
                    || t.prompt.as_deref().is_some_and(|p| p.to_ascii_lowercase().contains(&needle))
            })
            .collect()
    }

    pub fn visible_schedules(&self) -> Vec<&BoardSchedule> {
        let needle = self.board_filter.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return self.schedules.iter().collect();
        }
        self.schedules
            .iter()
            .filter(|s| {
                s.title.to_ascii_lowercase().contains(&needle)
                    || s.id.to_ascii_lowercase().contains(&needle)
                    || s.every.to_ascii_lowercase().contains(&needle)
                    || s.prompt.to_ascii_lowercase().contains(&needle)
            })
            .collect()
    }

    pub fn selected_task(&self) -> Option<&BoardTask> {
        self.visible_tasks().get(self.selected).copied()
    }

    pub fn selected_schedule(&self) -> Option<&BoardSchedule> {
        (self.board_tab == BoardTab::Scheduled)
            .then(|| self.visible_schedules().get(self.selected_schedule).copied())
            .flatten()
    }

    pub fn set_board_tab(&mut self, tab: BoardTab) {
        self.board_tab = tab;
        self.replying = false;
        self.reply_target = None;
        self.reply_input.take();
        self.selected_at = Some(Instant::now());
        self.clamp_selection();
    }

    pub fn clamp_selection(&mut self) {
        let task_len = self.visible_tasks().len();
        if task_len == 0 {
            self.selected = 0;
        } else if self.selected >= task_len {
            self.selected = task_len - 1;
        }
        let sched_len = self.visible_schedules().len();
        if sched_len == 0 {
            self.selected_schedule = 0;
        } else if self.selected_schedule >= sched_len {
            self.selected_schedule = sched_len - 1;
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.board_tab == BoardTab::Scheduled {
            let len = self.visible_schedules().len();
            if len == 0 {
                self.selected_schedule = 0;
                return;
            }
            self.selected_schedule = (self.selected_schedule as isize).saturating_add(delta).clamp(0, (len - 1) as isize) as usize;
            return;
        }
        let len = self.visible_tasks().len();
        if len == 0 {
            self.selected = 0;
            return;
        }
        let next = (self.selected as isize).saturating_add(delta).clamp(0, (len - 1) as isize);
        if self.selected != next as usize {
            self.selected = next as usize;
            self.selected_at = Some(Instant::now());
        }
    }

    /// Workers of the currently open task from the latest board snapshot.
    pub(super) fn current_task_workers(&self) -> &[BoardWorker] {
        self.current_task
            .as_deref()
            .and_then(|k| self.board.iter().find(|t| t.task == k))
            .map_or(&[], |t| t.workers.as_slice())
    }

    /// Whether the current task has any native sub-agents or Kael workers.
    pub(super) fn has_agents(&self) -> bool {
        !self.task_sub_agents.is_empty() || !self.current_task_workers().is_empty()
    }

    /// Indices into `task_sub_agents` ordered with live (`spawned`/`running`) first,
    /// then newest/most-recently-updated first.
    pub(super) fn ordered_agents(&self) -> Vec<usize> {
        let mut idx: Vec<usize> = (0..self.task_sub_agents.len()).collect();
        idx.sort_by_key(|&i| {
            let a = &self.task_sub_agents[i];
            let live_rank = u8::from(!is_live_agent_state(&a.state));
            (live_rank, std::cmp::Reverse(a.updated_ms), std::cmp::Reverse(i))
        });
        idx
    }

    /// Combined native sub-agents and Kael workers for the current task, ordered with
    /// live entries (`spawned`/`running`/`grilling`) first, then newest first.
    pub(super) fn all_agents(&self) -> Vec<SubAgentEntry> {
        let mut entries: Vec<SubAgentEntry> = self.task_sub_agents.clone();
        for w in self.current_task_workers() {
            if entries.iter().any(|e| e.id == w.id) {
                continue;
            }
            entries.push(SubAgentEntry {
                id: w.id.clone(),
                name: if w.title.trim().is_empty() { w.id.clone() } else { w.title.clone() },
                model: worker_model_label(&w.provider, &w.model),
                prompt: None,
                state: w.state.clone(),
                message: w.activity.clone(),
                updated_ms: w.started_ms,
                is_worker: true,
            });
        }
        let mut idx: Vec<usize> = (0..entries.len()).collect();
        idx.sort_by_key(|&i| {
            let a = &entries[i];
            let live_rank = u8::from(!is_live_agent_state(&a.state));
            (live_rank, std::cmp::Reverse(a.updated_ms), std::cmp::Reverse(i))
        });
        idx.into_iter().map(|i| entries[i].clone()).collect()
    }

    pub(super) fn move_agent_selection(&mut self, delta: isize) {
        let len = self.all_agents().len();
        if len == 0 {
            self.selected_agent = 0;
            return;
        }
        self.selected_agent = (self.selected_agent as isize).saturating_add(delta).clamp(0, (len - 1) as isize) as usize;
    }

    pub fn toggle_screen(&mut self) -> Screen {
        self.screen = match self.screen {
            Screen::Chat => {
                self.select_current_task();
                Screen::Board
            }
            Screen::Board => Screen::Chat,
        };
        self.screen
    }

    /// Selects the currently open chat on the board when switching from Chat to Board.
    pub(super) fn select_current_task(&mut self) {
        let Some(cur) = self.current_task.clone() else { return };
        if let Some(at) = self.visible_tasks().iter().position(|t| t.task == cur) {
            self.selected = at;
            return;
        }
        if let Some(bt) = self.board.iter().find(|t| t.task == cur) {
            let target_tab = if bt.group == "resolved" { BoardTab::Resolved } else { BoardTab::Active };
            if self.board_tab != target_tab {
                self.set_board_tab(target_tab);
                if let Some(at) = self.visible_tasks().iter().position(|t| t.task == cur) {
                    self.selected = at;
                }
            }
        }
    }

    pub(super) fn clear_open_task_to_board(&mut self) {
        self.current_task = None;
        self.open_questions.clear();
        self.task_status.clear();
        self.task_dir.clear();
        self.task_todos.clear();
        self.task_sub_agents.clear();
        self.show_agents = false;
        self.selected_agent = 0;
        self.chat_entries.clear();
        self.chat_arrived.clear();
        self.chat_scroll = 0;
        self.sending.clear();
        self.answer = None;
        self.mid_line = false;
        self.last_note = None;
        self.last_route = None;
        self.live_thought = None;
        self.turn_active = false;
        self.unstarted_users = 0;
        self.last = 0;
        self.screen = Screen::Board;
        self.clamp_selection();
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
        let named = |t: &&BoardTask| t.title.eq_ignore_ascii_case(key_or_index.trim_start_matches(['#', ' ']));
        ordered.iter().find(|t| t.task == key_or_index).or_else(|| ordered.iter().find(|t| named(t))).copied()
    }

    /// Where a task starts that is written here: in the repo of the channel that is open, or selected on
    /// the board, and otherwise in the folder of this terminal.
    pub(super) fn new_task_dir(&self) -> &str {
        let at = match self.screen {
            Screen::Board if self.cols > 0 => self.selected_task(),
            _ => self.board.iter().find(|t| Some(&t.task) == self.current_task.as_ref()),
        };
        let channel = at.and_then(|t| if is_channel(&t.task) { Some(t) } else { self.board.iter().find(|c| Some(&c.task) == t.channel.as_ref()) });
        channel.map_or(&self.home_dir, |c| &c.dir)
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
    pub(super) fn leave_for_chat(&mut self) {
        let draft = self.input.take();
        if let Some(task) = self.current_task.take().filter(|_| !draft.trim().is_empty()) {
            self.drafts.insert(task, draft);
        }
        self.opening = true;
        self.sending.clear();
        self.recalled = 0;
        self.last_speaker = "kael".into();
        self.last_route = None;
        self.task_todos.clear();
        self.task_sub_agents.clear();
        self.show_agents = false;
        self.selected_agent = 0;
        self.replying = false;
        self.reply_target = None;
        self.reply_input.take();
        self.filtering = false;
        self.live_thought = None;
        self.turn_active = false;
        self.unstarted_users = 0;
        self.selection = None;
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
        self.chat_arrived.clear();
        self.working_since = None;
    }

    /// Note what the screen shows at `now`, before it is drawn: screen switches, open dialogs,
    /// question cards, mode changes, notices, new/changed board tasks, layout width folds, and
    /// new chat entries. A still screen notes nothing and never asks for frames.
    pub(super) fn observe(&mut self, now: Instant) {
        if self.opening || (self.screen == Screen::Chat && party_chat::status_now(self) == "working") {
            self.working_since.get_or_insert(now);
        } else {
            self.working_since = None;
        }
        if self.motion.is_still() {
            return;
        }
        let screen = match self.screen {
            Screen::Board => "board",
            Screen::Chat => "chat",
        };
        let dialog = if self.show_help {
            "help"
        } else if self.show_agents {
            "agents"
        } else if self.writing_new {
            "new"
        } else {
            ""
        };
        let question = self.open_questions.first().map_or("", |q| q.id.as_str()).to_string();
        let mode = match self.screen {
            Screen::Board => self.board_mode.clone(),
            Screen::Chat => party_chat::mode_here(self).to_string(),
        };
        let notice = self.notice.as_ref().map_or("", |(_, t)| t.as_str()).to_string();
        let lasting = |appeared: bool, lasts: Duration| if appeared { lasts } else { Duration::ZERO };

        let m = &mut self.moments;
        m.note("screen", screen, motion::BLOCK_TIME, now);
        m.note("dialog", dialog, lasting(!dialog.is_empty(), motion::OPEN_TIME), now);
        m.note("question", &question, lasting(!question.is_empty(), motion::BLOCK_TIME), now);
        m.note("notice", &notice, lasting(!notice.is_empty(), motion::INK_TIME), now);

        m.seed("mode", &mode, now);
        let before_mode = m.shows("mode").chars().count();
        m.note("mode", &mode, motion::swap_time(before_mode, mode.chars().count()), now);

        if self.cols > 0 {
            let wide = if self.cols >= party_board::SIDE_BY_SIDE { "wide" } else { "narrow" };
            m.seed("board_wide", wide, now);
            m.note("board_wide", wide, motion::FOLD_TIME, now);
        }

        if !self.board_seeded && !self.board.is_empty() {
            for t in &self.board {
                m.seed(&format!("task:{}", t.task), &t.status, now);
            }
            self.board_seeded = true;
        } else {
            for t in &self.board {
                let key = format!("task:{}", t.task);
                let lasts = if m.since(&key, now).is_none() {
                    motion::ARRIVE_TIME
                } else if matches!(t.status.as_str(), "waiting for you" | "ready for review" | "failed") {
                    motion::blink_time(motion::REVIEW_BLINKS)
                } else {
                    motion::INK_TIME
                };
                m.note(&key, &t.status, lasts, now);
            }
            let ids: Vec<&str> = self.board.iter().map(|t| t.task.as_str()).collect();
            m.forget("task:", |id| ids.contains(&id));
        }

        if self.chat_arrived.len() > self.chat_entries.len() {
            self.chat_arrived.truncate(self.chat_entries.len());
        }
        if self.chat_arrived.len() < self.chat_entries.len() {
            let added = self.chat_entries.len() - self.chat_arrived.len();
            self.chat_arrived.resize(self.chat_entries.len(), Some(now));
            m.hold(now + Motion::stagger(added) + motion::INK_TIME, now);
        }
    }

    pub(super) fn expire(&mut self, now: Instant) {
        self.moments.expire(now);
    }

    pub(super) fn is_working(&self) -> bool {
        self.opening
            || (self.screen == Screen::Chat && party_chat::status_now(self) == "working")
            || (self.screen == Screen::Board && self.board.iter().any(|t| t.status == "working"))
    }

    pub(super) fn animating(&self, now: Instant) -> bool {
        !self.motion.is_still() && (self.moments.playing(now) || self.is_working())
    }

    pub(super) fn needs_ticks(&self) -> bool {
        !self.motion.is_still() && (self.moments.busy() || self.is_working() || (self.screen == Screen::Board && !self.board.is_empty()))
    }

    pub(super) fn reveal(&self, key: &str, now: Instant) -> motion::Reveal {
        match self.moments.since(key, now) {
            Some(since) if !self.motion.is_still() => motion::Reveal::block(self.motion, since),
            _ => motion::Reveal::OPEN,
        }
    }

    pub(super) fn reveal_sheet(&self, now: Instant) -> motion::Reveal {
        match self.moved("dialog", now) {
            Some(since) => motion::Reveal::sheet(self.motion, since),
            None => motion::Reveal::OPEN,
        }
    }

    pub(super) fn moved(&self, key: &str, now: Instant) -> Option<Duration> {
        self.moments.since(key, now).filter(|_| !self.motion.is_still())
    }

    #[cfg(test)]
    pub(super) fn frame(&self, width: usize, height: usize) -> Frame {
        self.frame_at(width, height, Instant::now())
    }

    pub(super) fn frame_at(&self, width: usize, height: usize, now: Instant) -> Frame {
        match self.screen {
            Screen::Board => party_board::board_frame(self, width, height, now),
            Screen::Chat => party_chat::chat_frame(self, width, height, now),
        }
    }

    pub fn render_board(&self) -> String {
        party_board::plain_board(self, terminal_width())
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
            format!("  /answer {} <choice> (1.. keys answer [{}])", clean(&q.id), clean(&self.open_questions[0].id))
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
                if std::mem::take(&mut self.opening) && task.is_empty() && self.cols > 0 {
                    self.screen = Screen::Board;
                }
                if task.is_empty() {
                    self.board_mode = mode.clone();
                }
                self.task_mode = mode.clone();
                self.task_terminals = *terminals;
                if task_changed || restarted || *last < self.last {
                    self.answer = None;
                    self.mid_line = false;
                    self.last_note = None;
                    self.open_questions.clear();
                    self.chat_entries.clear();
                    self.chat_arrived.clear();
                    self.chat_scroll = 0;
                    self.task_status.clear();
                    self.task_todos.clear();
                    self.task_sub_agents.clear();
                    self.show_agents = false;
                    self.selected_agent = 0;
                    self.last_route = None;
                    self.turn_active = false;
                    self.unstarted_users = 0;
                    self.current_task = next_task;
                    if let Some(draft) = self.current_task.as_ref().filter(|_| self.input.is_empty()).and_then(|key| self.drafts.remove(key)) {
                        self.input.set(&draft);
                    }
                    self.last = if task_changed || restarted { 0 } else { *last };
                    if restarted && !task_changed && !task.is_empty() {
                        self.chat_entries.push(ChatEntry::Warn("↻ Kael restarted: the task so far, then what is new.".into()));
                    }
                }
                let others = match terminals.saturating_sub(1) {
                    0 => String::new(),
                    1 => ", 1 other terminal on it".into(),
                    n => format!(", {n} other terminals on it"),
                };
                let close = self.close();
                let summary = if task.is_empty() {
                    format!("Kael Party · board in {} · {} mode. Type a message or /board; /mode changes the mode, /quit leaves.", clean(dir), clean(mode))
                } else {
                    format!("Kael Party · {} in {} · {} mode{others}. Type a message; /stop stops the turn, /mode changes the mode, /quit leaves.", if is_channel(task) { "channel".into() } else { format!("task {}", clean(task)) }, clean(dir), clean(mode))
                };
                let again = if restarted && !task_changed && !task.is_empty() { format!("{}\n", self.style.dim("Kael restarted: the task so far, then what is new.")) } else { String::new() };
                format!("{close}{}\n{again}", self.style.dim(&summary))
            }
            PartyLine::Board { tasks } => {
                let kept = self.selected_task().map(|t| t.task.clone());
                let cur_was_on_board = self
                    .current_task
                    .as_deref()
                    .is_some_and(|cur| self.board.iter().any(|t| t.task == cur));
                self.bell |= party_board::calls_for_person(&self.board, tasks);
                self.board = tasks.clone();
                if cur_was_on_board
                    && !self.opening
                    && self.current_task.as_deref().is_some_and(|cur| !self.board.iter().any(|t| t.task == cur))
                {
                    self.clear_open_task_to_board();
                    self.tell(Role::Secondary, "This task was deleted.");
                }
                if let Some(cur) = self.current_task.as_deref() {
                    if self.task_todos.is_empty() {
                        if let Some(bt) = self.board.iter().find(|t| t.task == cur) {
                            if !bt.todos.is_empty() {
                                self.task_todos = bt.todos.clone();
                            }
                        }
                    }
                }
                match kept.and_then(|key| self.visible_tasks().iter().position(|t| t.task == key)) {
                    Some(at) => self.selected = at,
                    None => self.clamp_selection(),
                }
                if self.screen == Screen::Board {
                    self.render_board()
                } else {
                    String::new()
                }
            }
            PartyLine::Schedules { schedules } => {
                let kept = self.selected_schedule().map(|s| s.id.clone());
                self.schedules = schedules.clone();
                match kept.and_then(|id| self.visible_schedules().iter().position(|s| s.id == id)) {
                    Some(at) => self.selected_schedule = at,
                    None => self.clamp_selection(),
                }
                String::new()
            }
            PartyLine::Event(Numbered { n, .. }) if *n <= self.last => String::new(),
            PartyLine::Event(Numbered { n, at_ms, event, .. }) => {
                self.last = *n;
                let clean_event = cleaned(event);
                party_chat::record_event(self, &clean_event, *at_ms);
                self.event(&clean_event)
            }
            PartyLine::Ack { id, .. } => {
                if let Some(out) = self.delete_taken(id) {
                    return out;
                }
                self.mode_taken(id)
            }
            PartyLine::WebLink { url, code, .. } => {
                let (url, code) = (sanitize_single_line(url), sanitize_single_line(code));
                self.tell(Role::Ink, &format!("Watch at {url} · code {code} (one use, soon out of date)"));
                format!("  {url}\n  Code: {code}\n")
            }
            PartyLine::Bye { .. } => String::new(),
            PartyLine::Refused { id, why } => {
                let about_mode = self.pending_modes.iter().position(|(of, ..)| of == id).map(|at| self.pending_modes.remove(at)).is_some();
                self.pending_deletes.retain(|(of, _)| of != id);
                self.opening = false;
                self.sending.clear();
                self.answering = None;
                let why = match why.as_str() {
                    "unknown command" if about_mode => "the Kael that runs here is older and cannot change modes; it can once it restarts".into(),
                    _ => clean(why).into_owned(),
                };
                self.tell(Role::Alert, &format!("Not done: {why}"));
                let close = self.close();
                format!("{close}{}\n", self.style.dim(&format!("  (not done: {why})")))
            }
        }
    }

    fn delete_taken(&mut self, id: &str) -> Option<String> {
        let pos = self.pending_deletes.iter().position(|(of, _)| of == id)?;
        let (_, deleted_key) = self.pending_deletes.remove(pos);
        if self.current_task.as_deref() == Some(deleted_key.as_str()) {
            self.clear_open_task_to_board();
        }
        self.tell(Role::Secondary, "Task deleted.");
        Some(format!("{}{}\n", self.close(), self.style.dim("  task deleted")))
    }

    /// The daemon took a command: if it set the mode of new tasks, that is their mode now. A
    /// task's own mode comes back as an event, to every terminal on it.
    fn mode_taken(&mut self, id: &str) -> String {
        let Some(at) = self.pending_modes.iter().position(|(of, ..)| of == id) else { return String::new() };
        let (_, task, mode) = self.pending_modes.remove(at);
        let words = mode_words(mode.name());
        if !task.is_empty() {
            self.tell(Role::Secondary, &format!("This task: {words}"));
            return String::new();
        }
        self.board_mode = mode.name().into();
        self.tell(Role::Secondary, &format!("New tasks: {words}"));
        format!("{}{}\n", self.close(), self.style.dim(&format!("  new tasks: {words}")))
    }

    /// Question `id` is closed; the one behind it, if any, comes up now.
    fn next_question(&mut self, id: &str) {
        self.open_questions.retain(|q| q.id != id);
        self.asked_at = Some(Instant::now());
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
                        if self.open_questions.is_empty() {
                            self.asked_at = Some(Instant::now());
                        }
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
                        self.next_question(id);
                        faint(&format!("  answered [{}]: {choice} ({by})", clean(id)))
                    }
                    PartyEvent::QuestionWithdrawn { id } => {
                        self.next_question(id);
                        faint(&format!("  question withdrawn [{}]", clean(id)))
                    }
                    PartyEvent::Mode { mode } => faint(&format!("  now in {}", mode_words(mode))),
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

/// The whole terminal and its keys, given back when dropped.
struct FullScreen;

impl FullScreen {
    fn enter() -> std::io::Result<Self> {
        if std::env::var("TERM").ok().as_deref() == Some("dumb") {
            return Err(std::io::Error::other("dumb terminal"));
        }
        tty_io::keys_on()?;
        crate::tty::terminal_guard::note_alt_screen(true);
        let mut out = std::io::stdout();
        if let Err(err) = out.write_all(b"\x1b[?1049h\x1b[?1000h\x1b[?1002h\x1b[?1006h\x1b[?25l").and_then(|()| out.flush()) {
            crate::tty::terminal_guard::note_alt_screen(false);
            tty_io::keys_off();
            return Err(err);
        }
        Ok(Self)
    }
}

impl Drop for FullScreen {
    fn drop(&mut self) {
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x1b[0m\x1b[?25h\x1b[?1006l\x1b[?1002l\x1b[?1000l\x1b[?1049l");
        let _ = out.flush();
        crate::tty::terminal_guard::note_alt_screen(false);
        tty_io::keys_off();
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
        PartyEvent::Edit { call, path, removed, added } => PartyEvent::Edit {
            call: call.clone(),
            path: c(path),
            removed: removed.iter().map(c).collect(),
            added: added.iter().map(c).collect(),
        },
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
        PartyEvent::Todos { items } => PartyEvent::Todos {
            items: items.iter().map(|t| Todo { text: c(&t.text), state: t.state }).collect(),
        },
        PartyEvent::Steered { text } => PartyEvent::Steered { text: c(text) },
        PartyEvent::TurnEnded { turn, status, text } => PartyEvent::TurnEnded { turn: *turn, status: c(status), text: c(text) },
        PartyEvent::Status { status } => PartyEvent::Status { status: c(status) },
        PartyEvent::Mode { mode } => PartyEvent::Mode { mode: c(mode) },
        PartyEvent::Question { id, ask, summary, choices } => PartyEvent::Question {
            id: id.clone(),
            ask: c(ask),
            summary: c(summary),
            choices: choices.clone(),
        },
        PartyEvent::Answered { id, choice, by } => PartyEvent::Answered {
            id: id.clone(),
            choice: c(choice),
            by: c(by),
        },
        PartyEvent::QuestionWithdrawn { id } => PartyEvent::QuestionWithdrawn { id: id.clone() },
        PartyEvent::TurnStarted { .. } | PartyEvent::Terminals { .. } => event.clone(),
    }
}

fn say(text: &str) {
    let mut out = std::io::stdout();
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

fn screen_size() -> (usize, usize) {
    match crossterm::terminal::size() {
        Ok((w, h)) if w > 0 && h > 0 => (usize::from(w), usize::from(h)),
        _ => (terminal_width(), 24),
    }
}

/// The screen, when there is one: what was painted last, and what is painted now.
struct Shown {
    painter: Painter,
    on: bool,
    last_rows: Vec<String>,
    last_panes: Vec<Pane>,
    last_size: (usize, usize),
}

impl Shown {
    fn draw(&mut self, drawer: &mut Drawer) {
        if self.on {
            let (w, h) = screen_size();
            let now = Instant::now();
            drawer.cols = w;
            drawer.rows = h;
            drawer.page = h.saturating_sub(8).max(1);
            if drawer.screen == Screen::Chat {
                party_chat::clamp_scroll(drawer, w, h);
            }
            drawer.expire(now);
            drawer.observe(now);
            let mut frame = drawer.frame_at(w, h, now);
            self.last_rows = frame.rows.clone();
            self.last_size = (w, h);
            self.last_panes = match drawer.screen {
                Screen::Chat => party_chat::chat_panes(drawer, w, h),
                Screen::Board => party_board::board_panes(drawer, w, h),
            };
            if let Some(sel) = drawer.selection.filter(|s| !s.is_click()) {
                screen_selection::highlight(&mut frame.rows, &sel);
            }
            self.painter.paint(&mut std::io::stdout(), frame, (w, h));
            if std::mem::take(&mut drawer.bell) && !crate::tty::title::bell_off(kael_shared::infrastructure::env_file::lookup("JEV_BELL").as_deref()) {
                say("\x07");
            }
        }
    }

    /// Takes `line` in. Someone reading further up keeps their place while text comes in below.
    fn take(&self, drawer: &mut Drawer, line: &PartyLine) {
        let w = screen_size().0.saturating_sub(1).max(1);
        let cw = party_chat::chat_pane_width(drawer, w);
        let reading = self.on && drawer.chat_scroll > 0;
        let before = if reading { party_chat::rows_in_all(drawer, cw) } else { 0 };
        let said = drawer.draw(line);
        if reading && drawer.chat_scroll > 0 {
            drawer.chat_scroll += party_chat::rows_in_all(drawer, cw).saturating_sub(before);
        }
        if !self.on && !said.is_empty() {
            say(&said);
        }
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

/// `explicit_mode`: the mode given with `--mode`, or `None`. `default_mode`: mode for new tasks.
pub async fn party_web_command(dir: &Path, explicit_mode: Option<&str>, default_mode: &str) -> i32 {
    let Some(state) = kael_shared::infrastructure::jsonl_log::state_dir() else {
        eprintln!("kael party: no state folder (HOME is not set)");
        return 1;
    };
    let Some(bin) = delegate_bin() else {
        eprintln!("kael party: the delegate_mcp program was not found beside kael (set JEV_DELEGATE_BIN to its path)");
        return 1;
    };
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let hello = PartyHello {
        after: 0,
        mode: explicit_mode.unwrap_or_default().to_string(),
        default_mode: default_mode.to_string(),
        epoch: String::new(),
    };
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

/// The person leaves while there is no daemon to talk to. What they write meanwhile stays.
async fn left(tty: &mut Option<EventStream>, drawer: &mut Drawer, shown: &mut Shown) {
    loop {
        match next_tty_event(tty).await {
            Some(Ok(TermEvent::Key(key))) if key.kind != KeyEventKind::Release && key_while_away(&key, drawer) => return,
            Some(Ok(TermEvent::Paste(text))) if can_paste(drawer) => handle_paste(&terminal_environment::sanitize_paste(&text).text, drawer),
            None | Some(Err(_)) => return,
            _ => {}
        }
        shown.draw(drawer);
    }
}

/// What leaving says: the tasks go on, and how to get back to them.
fn farewell(drawer: &Drawer) -> String {
    let count = |status: &str| drawer.board.iter().filter(|t| t.status == status).count();
    let (working, waiting) = (count("working"), count("waiting for you"));
    if working + waiting == 0 {
        return String::new();
    }
    let mut parts = Vec::new();
    if working > 0 {
        parts.push(format!("{} still working", party_board::plural(working, "task")));
    }
    if waiting > 0 {
        parts.push(format!("{} waiting for you", party_board::plural(waiting, "task")));
    }
    format!("{}. kael party opens it again.\n", parts.join(", "))
}

enum Ended {
    Left,
    Lost,
}

/// `explicit_mode`: `--mode` if given on CLI (overrides opened tasks); `default_mode`: saved
/// default for new tasks only.
pub async fn party_command(dir: &Path, explicit_mode: Option<&str>, default_mode: &str, style: Style) -> i32 {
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
    let on = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let mut full = if on { FullScreen::enter().ok() } else { None };
    let mut shown = Shown { painter: Painter::default(), on: full.is_some(), last_rows: Vec::new(), last_panes: Vec::new(), last_size: (0, 0) };
    let mut tty = shown.on.then(EventStream::new);
    let mut piped = (!shown.on).then(typed_lines);
    let mut drawer = Drawer::new(style);
    drawer.home_dir = dir.display().to_string();
    drawer.state_dir = Some(state.clone());
    drawer.board_mode = default_mode.to_string();
    drawer.opening = true;
    if shown.on {
        drawer.motion = Motion::for_style(style);
        drawer.tell(Role::Secondary, "◌ Starting Kael…");
        shown.draw(&mut drawer);
    }
    let (mut next_id, mut tries) = (0u64, 0);
    loop {
        let nowhere_yet = drawer.epoch.is_empty();
        let task = drawer.current_task.clone().or_else(|| nowhere_yet.then(|| HERE.into()));
        let board_mode = drawer.board_mode.clone();
        let send_explicit = nowhere_yet && explicit_mode == Some(board_mode.as_str());
        let hello = PartyHello {
            after: drawer.last,
            mode: if send_explicit { explicit_mode.unwrap_or_default().to_string() } else { String::new() },
            default_mode: board_mode.clone(),
            epoch: drawer.epoch.clone(),
        };
        let joined = tokio::select! {
            joined = connect_party(&state, &dir, task.clone(), hello, &bin) => joined,
            () = left(&mut tty, &mut drawer, &mut shown) => return 0,
        };
        let Some((read, mut write)) = joined else {
            tries += 1;
            if tries > RECONNECT_TRIES {
                drop(full.take());
                eprintln!("✗ kael party: Kael's background service cannot be reached.\n  Run kael party to try again; kael doctor says what is wrong.");
                return 1;
            }
            drawer.tell(Role::Decide, &format!("◌ Reconnecting to Kael, try {tries} of {RECONNECT_TRIES}"));
            shown.draw(&mut drawer);
            tokio::select! {
                () = tokio::time::sleep(Duration::from_millis(300 * u64::from(tries))) => {}
                () = left(&mut tty, &mut drawer, &mut shown) => return 0,
            }
            continue;
        };
        tries = 0;
        drawer.notice = None;
        drawer.pending_modes.clear();
        drawer.pending_deletes.clear();
        match attend(&mut drawer, &mut shown, read, &mut write, &mut tty, &mut piped, &mut next_id).await {
            Ended::Left => {
                drop(full.take());
                if shown.on {
                    say(&farewell(&drawer));
                }
                return 0;
            }
            Ended::Lost if shown.on => {
                drawer.tell(Role::Decide, "◌ Reconnecting to Kael");
                shown.draw(&mut drawer);
            }
            Ended::Lost if piped.is_none() || drawer.epoch.is_empty() => {
                eprintln!("✗ kael party: Kael's background service stopped answering. Look in kael party whether the last message is there.");
                return 1;
            }
            Ended::Lost => say(&format!("\n{}\n", style.dim("  (the connection to the daemon was lost; joining again)"))),
        }
    }
}

/// How long the daemon may say nothing while piped input, or its end, waits for it.
const ANSWER_WAIT: Duration = Duration::from_secs(20);

/// How often an idle board refreshes task ages (`now`, `1m`, …).
const SLOW_TICK: Duration = Duration::from_secs(15);

fn timer(period: Duration) -> Interval {
    let mut t = tokio::time::interval(period);
    t.set_missed_tick_behavior(MissedTickBehavior::Skip);
    t
}

async fn next_tick(fast: &mut Interval, slow: &mut Interval, animating: bool) {
    if animating {
        fast.tick().await;
    } else {
        slow.tick().await;
    }
}

/// Shows what the daemon sends and sends what the person does, until either goes away.
async fn attend<R, W>(
    drawer: &mut Drawer,
    shown: &mut Shown,
    read: R,
    write: &mut W,
    tty: &mut Option<EventStream>,
    piped: &mut Option<tokio::sync::mpsc::UnboundedReceiver<String>>,
    next_id: &mut u64,
) -> Ended
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut lines = read.lines();
    let (mut unanswered, mut board_seen, mut input_ended) = (0usize, false, false);
    let mut fast = timer(terminal_environment::detect(&|name| std::env::var(name).ok()).tick(motion::FRAME));
    let mut slow = timer(SLOW_TICK);
    loop {
        if input_ended && unanswered == 0 {
            return Ended::Left;
        }
        shown.draw(drawer);
        let send = tokio::select! {
            _ = next_tick(&mut fast, &mut slow, drawer.animating(Instant::now())), if shown.on && drawer.needs_ticks() => None,
            line = lines.next_line() => {
                let Ok(Some(text)) = line else { return Ended::Lost };
                let mut text = text;
                for _ in 0..LINES_AT_ONCE {
                    if let Some(line) = parse_line(&text) {
                        if let PartyLine::WebLink { url, .. } = &line {
                            open_browser(url);
                        }
                        if matches!(&line, PartyLine::Ack { id, .. } | PartyLine::Refused { id, .. } | PartyLine::WebLink { id, .. } if !id.is_empty()) {
                            unanswered = unanswered.saturating_sub(1);
                        }
                        board_seen |= matches!(line, PartyLine::Board { .. });
                        shown.take(drawer, &line);
                    }
                    match lines.next_line().now_or_never() {
                        Some(Ok(Some(next))) => text = next,
                        Some(_) => return Ended::Lost,
                        None => break,
                    }
                }
                None
            }
            event = next_tty_event(tty) => match event {
                Some(Ok(TermEvent::Key(key)))
                    if matches!(key.code, KeyCode::Char('v' | 'V'))
                        && key.modifiers == KeyModifiers::CONTROL
                        && key.kind != KeyEventKind::Release
                        && !drawer.show_help
                        && !drawer.show_agents =>
                {
                    if can_paste(drawer) {
                        match crate::app::host::clipboard::paste_from_clipboard(drawer.state_dir.as_deref()).await {
                            Ok(text) => handle_paste(&text, drawer),
                            Err(error) => drawer.tell(Role::Alert, &error),
                        }
                    } else {
                        drawer.tell(Role::Secondary, "Press n first, then paste the task's message.");
                    }
                    None
                }
                Some(Ok(TermEvent::Paste(text))) => {
                    if text.is_empty() && can_paste(drawer) {
                        if let Ok(clip) = crate::app::host::clipboard::paste_from_clipboard(drawer.state_dir.as_deref()).await {
                            if !clip.is_empty() {
                                handle_paste(&clip, drawer);
                            }
                        }
                    } else {
                        let pasted = terminal_environment::sanitize_paste(&text);
                        handle_paste(&pasted.text, drawer);
                        if pasted.truncated {
                            drawer.tell(Role::Decide, "the paste was too long: only the first 256 KiB was kept");
                        }
                    }
                    None
                }
                Some(Ok(TermEvent::Key(key))) if key.kind != KeyEventKind::Release => {
                    drawer.selection = None;
                    match handle_key(key, drawer, next_id) {
                        KeyOutcome::Continue => None,
                        KeyOutcome::CopyLast => {
                            copy_last_answer(drawer);
                            None
                        }
                        KeyOutcome::Quit => return Ended::Left,
                        KeyOutcome::Send(cmd) => Some(cmd),
                    }
                }
                Some(Ok(TermEvent::Mouse(m))) if !drawer.show_help && !drawer.writing_new => {
                    let cell = (usize::from(m.row), usize::from(m.column));
                    if drawer.show_agents {
                        match m.kind {
                            MouseEventKind::ScrollUp => drawer.move_agent_selection(-1),
                            MouseEventKind::ScrollDown => drawer.move_agent_selection(1),
                            _ => {}
                        }
                        None
                    } else {
                    match m.kind {
                        MouseEventKind::ScrollUp => {
                            drawer.selection = None;
                            match drawer.screen {
                                Screen::Chat => drawer.chat_scroll = drawer.chat_scroll.saturating_add(3),
                                Screen::Board => drawer.move_selection(-1),
                            }
                            None
                        }
                        MouseEventKind::ScrollDown => {
                            drawer.selection = None;
                            match drawer.screen {
                                Screen::Chat => drawer.chat_scroll = drawer.chat_scroll.saturating_sub(3),
                                Screen::Board => drawer.move_selection(1),
                            }
                            None
                        }
                        MouseEventKind::Down(MouseButton::Left) => {
                            if drawer.screen == Screen::Chat {
                                let (w, h) = shown.last_size;
                                match party_chat::sidebar_hit_at(drawer, w, h, cell.0, cell.1) {
                                    Some(party_chat::SidebarHit::Agent(agent_id)) => {
                                        drawer.selection = None;
                                        let agents = drawer.all_agents();
                                        drawer.selected_agent = agents
                                            .iter()
                                            .position(|a| a.id == agent_id)
                                            .unwrap_or(0);
                                        drawer.show_agents = !agents.is_empty();
                                        None
                                    }
                                    Some(party_chat::SidebarHit::AllAgents) => {
                                        drawer.selection = None;
                                        drawer.selected_agent = 0;
                                        drawer.show_agents = true;
                                        None
                                    }
                                    Some(party_chat::SidebarHit::Task { key, suggested }) => {
                                        drawer.selection = None;
                                        if suggested {
                                            if !matches!(drawer.board_tab, BoardTab::Active | BoardTab::Suggested) {
                                                drawer.set_board_tab(BoardTab::Active);
                                            }
                                            if !drawer.board_filter.is_empty()
                                                && !drawer.visible_tasks().iter().any(|t| t.task == key)
                                            {
                                                drawer.board_filter.clear();
                                                drawer.filtering = false;
                                            }
                                            if let Some(pos) = drawer.visible_tasks().iter().position(|t| t.task == key) {
                                                drawer.selected = pos;
                                            }
                                            drawer.screen = Screen::Board;
                                            return_none_cmd()
                                        } else if drawer.current_task.as_deref() != Some(key.as_str())
                                            || drawer.board.iter().any(|t| t.task == key && t.group == "resolved")
                                        {
                                            drawer.leave_for_chat();
                                            let id = format!("c{}", *next_id);
                                            *next_id += 1;
                                            Some(PartyCommand::Open { id, task: key })
                                        } else {
                                            None
                                        }
                                    }
                                    None => {
                                        let pane = screen_selection::pane_at(&shown.last_panes, cell);
                                        drawer.selection = Some(Selection::within(pane, cell));
                                        None
                                    }
                                }
                            } else {
                                let (w, h) = shown.last_size;
                                if let Some(idx) = party_board::board_task_at(drawer, w, h, cell.0, cell.1) {
                                    drawer.selection = None;
                                    if drawer.board_tab == BoardTab::Scheduled {
                                        drawer.selected_schedule = idx;
                                        None
                                    } else if drawer.selected == idx {
                                        let clicked = drawer.visible_tasks().get(idx).map(|t| (t.task.clone(), t.group == "suggested"));
                                        if let Some((key, false)) = clicked {
                                            let resolved = drawer.board.iter().any(|t| t.task == key && t.group == "resolved");
                                            if drawer.current_task.as_deref() == Some(key.as_str()) && !resolved {
                                                drawer.screen = Screen::Chat;
                                                return_none_cmd()
                                            } else {
                                                drawer.leave_for_chat();
                                                let id = format!("c{}", *next_id);
                                                *next_id += 1;
                                                Some(PartyCommand::Open { id, task: key })
                                            }
                                        } else {
                                            None
                                        }
                                    } else {
                                        drawer.selected = idx;
                                        None
                                    }
                                } else {
                                    let pane = screen_selection::pane_at(&shown.last_panes, cell);
                                    drawer.selection = Some(Selection::within(pane, cell));
                                    None
                                }
                            }
                        }
                        MouseEventKind::Drag(MouseButton::Left) => {
                            if let Some(sel) = drawer.selection.as_mut() {
                                sel.drag_to(cell);
                            }
                            None
                        }
                        MouseEventKind::Up(MouseButton::Left) => {
                            if let Some(sel) = drawer.selection.take().filter(|s| !s.is_click()) {
                                let text = screen_selection::selected_text(&shown.last_rows, &sel);
                                if !text.trim().is_empty() {
                                    let chars = text.chars().count();
                                    let stderr_tty = std::io::stderr().is_terminal() && drawer.style.enabled;
                                    let copied = crate::app::host::clipboard::copy_to_clipboard(&text, stderr_tty).map(|by| (by, chars));
                                    let ok = copied.is_ok();
                                    let msg = screen_selection::copy_notice(copied);
                                    drawer.tell(if ok { Role::Added } else { Role::Alert }, &msg);
                                }
                            }
                            None
                        }
                        _ => None,
                    }
                    }
                }
                Some(Ok(_)) => None,
                Some(Err(_)) | None => return Ended::Left,
            },
            () = tokio::time::sleep(ANSWER_WAIT), if !shown.on && (!board_seen || input_ended) => return Ended::Lost,
            line = next_piped_line(piped), if board_seen && !drawer.opening => {
                let Some(line) = line else {
                    (input_ended, *piped) = (true, None);
                    continue;
                };
                match command_from_typed(typed(&line), drawer, next_id) {
                    CommandAction::Quit => {
                        (input_ended, *piped) = (true, None);
                        None
                    }
                    CommandAction::Nothing => None,
                    CommandAction::CopyLast => {
                        copy_last_answer(drawer);
                        None
                    }
                    CommandAction::ShowBoard => {
                        drawer.screen = Screen::Board;
                        say(&drawer.render_board());
                        None
                    }
                    CommandAction::ShowHelp => {
                        say(&party_frame::help_text());
                        None
                    }
                    CommandAction::ShowAgents => {
                        let agents = drawer.all_agents();
                        if agents.is_empty() {
                            say("  No sub-agents in this task yet.\n");
                        } else {
                            let mut out = String::new();
                            for a in &agents {
                                let kind = if a.is_worker { "worker · " } else { "" };
                                out.push_str(&format!("  [{kind}{}] {} ({})\n", a.state, clean(&a.name), clean(&a.id)));
                                if let Some(msg) = a.message.as_deref().filter(|m| !m.trim().is_empty()) {
                                    out.push_str(&format!("    {}\n", clean(msg).lines().next().unwrap_or_default()));
                                }
                            }
                            say(&out);
                        }
                        None
                    }
                    CommandAction::LocalNote(note) => {
                        say(&format!("{}\n", drawer.style.dim(&format!("  {note}"))));
                        None
                    }
                    CommandAction::Send(cmd) => {
                        match cmd {
                            PartyCommand::Open { .. } | PartyCommand::NewTask { .. } => drawer.screen = Screen::Chat,
                            PartyCommand::Accept { .. } => drawer.leave_for_chat(),
                            _ => {}
                        }
                        Some(cmd)
                    }
                }
            }
        };
        if let Some(cmd) = send {
            unanswered += 1;
            if write.write_all(format!("{}\n", write_command(&cmd)).as_bytes()).await.is_err() {
                return Ended::Lost;
            }
        }
    }
}

fn return_none_cmd() -> Option<PartyCommand> {
    None
}

fn copy_last_answer(drawer: &mut Drawer) {
    let Some(text) = party_chat::last_answer(drawer).map(str::to_string) else {
        drawer.tell(Role::Secondary, "Nothing to copy yet.");
        return;
    };
    let chars = text.chars().count();
    let stderr_tty = std::io::stderr().is_terminal() && drawer.style.enabled;
    let copied = crate::app::host::clipboard::copy_to_clipboard(&text, stderr_tty).map(|by| (by, chars));
    let ok = copied.is_ok();
    let msg = screen_selection::copy_notice(copied);
    drawer.tell(if ok { Role::Added } else { Role::Alert }, &msg);
}

#[cfg(test)]
mod tests {
    use crossterm::event::KeyEvent;

    use super::super::party_keys::{Typed, NO_SUGGESTION};
    use super::*;
    use kael_turn::domain::party_event::EVERYTHING_KEY;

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
            summary: None,
            question: None,
            todos: Vec::new(),
            workers: Vec::new(),
            grill: None,
            channel: None,
        }
    }

    fn board_key(drawer: &mut Drawer, code: KeyCode) -> KeyOutcome {
        let mut next_id = 0u64;
        handle_key(KeyEvent::new(code, KeyModifiers::NONE), drawer, &mut next_id)
    }

    #[test]
    fn a_task_that_comes_to_need_the_person_calls_once() {
        let at = |status: &str, updated_ms: u64| vec![BoardTask { updated_ms, ..board_task("k1", "Fix login", status, "important") }];
        let calls = party_board::calls_for_person;
        assert!(calls(&at("working", 1_000), &at("waiting for you", 2_000)));
        assert!(!calls(&at("waiting for you", 2_000), &at("waiting for you", 2_000)));
        assert!(calls(&at("working", 1_000), &at("failed", 2_000)));
        assert!(!calls(&at("working", 1_000), &at("ready for review", 2_000)), "a short turn: the person is still there");
        assert!(calls(&at("working", 1_000), &at("ready for review", 20_000)));
        assert!(!calls(&[], &at("waiting for you", 2_000)), "the first board a terminal gets is no news");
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
        assert!(shown.contains("Update the dependencies.\n") && shown.contains("Then run the tests.") && shown.contains("/accept"), "{shown}");
        assert!(!shown.contains('\x1b'), "escape codes in the text are removed: {shown:?}");
    }

    #[test]
    fn keys_on_a_suggestion_accept_or_dismiss_it_and_enter_never_opens_it() {
        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        drawer.board = vec![board_task("s1", "Weekly deps", "suggested", "suggested"), board_task("t1", "First", "working", "important")];
        drawer.move_selection(1);
        assert!(matches!(board_key(&mut drawer, KeyCode::Enter), KeyOutcome::Continue));
        assert_eq!(drawer.screen, Screen::Board);
        assert!(matches!(board_key(&mut drawer, KeyCode::Char('x')), KeyOutcome::Continue), "first x asks to confirm");
        assert!(matches!(board_key(&mut drawer, KeyCode::Char('x')), KeyOutcome::Send(PartyCommand::Dismiss { ref task, .. }) if task == "s1"));
        assert!(matches!(board_key(&mut drawer, KeyCode::Char('a')), KeyOutcome::Send(PartyCommand::Accept { ref task, .. }) if task == "s1"));
        assert_eq!(drawer.screen, Screen::Chat, "accepting opens the chat for the task's first turn");
        drawer.screen = Screen::Board;
        drawer.move_selection(-1);
        assert!(matches!(board_key(&mut drawer, KeyCode::Char('a')), KeyOutcome::Continue), "a does nothing on a task that is no suggestion");
    }

    #[test]
    fn the_board_lists_channels_under_everything_with_their_tasks_in_them() {
        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        drawer.home_dir = "/w".into();
        let in_channel = |key: &str, title: &str, status: &str, channel: &str| BoardTask { channel: Some(channel.into()), ..board_task(key, title, status, "important") };
        drawer.draw(&PartyLine::Board {
            tasks: vec![
                board_task("loose", "Loose end", "waiting for you", "important"),
                in_channel("k1", "Kael docs", "working", "channel-k"),
                in_channel("l1", "Folder fixes", "waiting for you", "channel-l"),
                in_channel("gone", "Of a resolved channel", "stopped", "channel-r"),
                BoardTask { group: "resolved".into(), ..in_channel("done", "Done there", "resolved", "channel-r") },
                in_channel("k2", "Kael login", "failed", "channel-k"),
                board_task("channel-k", "kael", "ready for review", "important"),
                BoardTask { dir: "/w/luna".into(), ..board_task("channel-l", "lunagraph", "ready for review", "important") },
                board_task("channel-a", "at work", "working", "important"),
                board_task("channel-r", "old", "resolved", "resolved"),
                board_task(EVERYTHING_KEY, "Everything", "ready for review", "important"),
            ],
        });
        let order: Vec<&str> = drawer.visible_tasks().iter().map(|t| t.task.as_str()).collect();
        assert_eq!(order, [EVERYTHING_KEY, "channel-l", "l1", "channel-k", "k2", "k1", "channel-a", "loose", "gone"], "a channel moves for its tasks, not for its own turns");
        let board = drawer.frame(120, 40).text();
        let row = |title: &str| board.lines().find(|line| line.contains(title)).unwrap_or_else(|| panic!("no {title} in:\n{board}")).to_string();
        assert!(row("lunagraph").contains("✓ # lunagraph"), "{board}");
        assert_eq!(row("Folder fixes").find('●'), row("# lunagraph").find('✓').map(|at| at + 2), "a task is set in under its channel:\n{board}");
        let small = drawer.frame(40, 10).text();
        assert!(small.contains("✓ # lunagraph") && small.contains("  ● Folder fixes"), "{small}");

        assert_eq!(drawer.new_task_dir(), "/w");
        drawer.selected = 2;
        drawer.home_dir = "/w/luna/trees/x".into();
        assert_eq!(drawer.new_task_dir(), "/w/luna/trees/x", "a plain terminal has no row to select");
        drawer.cols = 120;
        assert_eq!(drawer.new_task_dir(), "/w/luna", "n starts a task in the repo of the selected channel");
        assert_eq!(drawer.find_task("lunagraph").map(|t| t.task.as_str()), Some("channel-l"));
        drawer.board_filter = "luna".into();
        assert_eq!(drawer.visible_tasks().len(), 2, "a channel is found with its tasks");
        drawer.board_filter.clear();
        drawer.set_board_tab(BoardTab::Resolved);
        let resolved = drawer.frame(120, 40).text();
        assert!(resolved.lines().any(|line| line.contains("  · repo: Done there") && !line.contains("    · repo")), "nothing is set in here:\n{resolved}");

        drawer.opening = true;
        drawer.screen = Screen::Chat;
        assert!(matches!(command_from_typed(typed("fix it"), &mut drawer, &mut 0), CommandAction::Send(PartyCommand::Send { .. })), "typed before the channel is open, it goes there");
        assert!(matches!(command_from_typed(typed("/mode plan"), &mut drawer, &mut 0), CommandAction::LocalNote(_)), "and a mode is for no other chat");
        for c in "quick".chars() {
            assert!(!key_while_away(&KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE), &mut drawer));
        }
        assert_eq!(drawer.input.text(), "quick");
        drawer.draw(&PartyLine::Joined { task: "channel-k".into(), dir: "/w/kael".into(), mode: "edit".into(), first: 0, last: 0, terminals: 1, epoch: "e1".into() });
        assert_eq!(drawer.screen, Screen::Chat);
        let chat = drawer.frame(120, 40).text();
        assert!(chat.contains("# kael: say what this repo needs."), "{chat}");
    }

    #[test]
    fn the_selection_stays_on_its_task_when_an_urgent_task_arrives_above_it() {
        let mut drawer = Drawer::new(Style::off());
        drawer.draw(&PartyLine::Board { tasks: vec![board_task("t1", "First", "ready for review", "important"), board_task("t2", "Second", "ready for review", "important")] });
        drawer.move_selection(1);
        drawer.draw(&PartyLine::Board {
            tasks: vec![board_task("t1", "First", "ready for review", "important"), board_task("u1", "Urgent", "waiting for you", "important"), board_task("t2", "Second", "ready for review", "important")],
        });
        assert_eq!(drawer.selected_task().map(|t| t.task.as_str()), Some("t2"));
    }

    #[test]
    fn accept_and_dismiss_can_be_typed_with_a_number_or_on_the_selection() {
        assert_eq!(typed("/accept 2"), Typed::Accept(Some("2".into())));
        assert_eq!(typed("/dismiss"), Typed::Dismiss(None));
        let mut drawer = Drawer::new(Style::off());
        drawer.board = vec![board_task("t1", "First", "working", "important"), board_task("s1", "Deps", "suggested", "suggested")];
        let mut next_id = 0;
        assert_eq!(
            command_from_typed(typed("/accept 2"), &mut drawer, &mut next_id),
            CommandAction::Send(PartyCommand::Accept { id: "c0".into(), task: "s1".into() })
        );
        assert_eq!(command_from_typed(typed("/dismiss"), &mut drawer, &mut next_id), CommandAction::LocalNote(NO_SUGGESTION.into()));
        drawer.move_selection(1);
        assert_eq!(
            command_from_typed(typed("/dismiss"), &mut drawer, &mut next_id),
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
        drawer.home_dir = "/repo".into();
        let empty = drawer.frame(80, 24).text();
        assert!(empty.contains("No tasks yet"), "{empty}");
        assert!(empty.contains("~/.config/kael/party-schedules.json"), "{empty}");

        drawer.board = vec![
            board_task("t1", "Approve deployment to production cluster after integration checks", "waiting for you", "important"),
            board_task("t2", "Investigate memory leak in worker pool", "working", "important"),
            board_task("s1", "Weekly dependency audit", "suggested", "suggested"),
            board_task("r1", "Update README", "resolved", "resolved"),
        ];

        let wide = drawer.frame(120, 34).text();
        assert!(wide.contains("KAEL PARTY") && wide.contains("● 1 waiting"), "{wide}");
        assert!(wide.contains("[Enter] open") && wide.contains("[n] new") && wide.contains("[q] leave"), "{wide}");
        assert!(wide.lines().all(|l| display_width(l) <= 120), "{wide}");

        let standard = drawer.frame(80, 24).text();
        assert!(standard.contains("KAEL PARTY") && standard.contains("● 1 waiting"), "{standard}");
        assert!(standard.contains("[?] keys") && standard.contains("[q] leave"), "{standard}");
        assert!(standard.lines().all(|l| display_width(l) <= 80), "{standard}");

        let narrow = drawer.frame(60, 24).text();
        assert!(narrow.contains("[Enter] open") && narrow.contains("[q] leave"), "{narrow}");
        assert!(narrow.lines().all(|l| display_width(l) <= 60), "{narrow}");

        let too_small_w = drawer.frame(36, 8).text();
        assert!(too_small_w.contains("Too small: need 40×10") && too_small_w.contains("Ctrl-C leaves"), "{too_small_w}");
        let too_small_h = drawer.frame(40, 9).text();
        assert!(too_small_h.contains("Too small: need 40×10") && too_small_h.contains("Ctrl-C leaves"), "{too_small_h}");
    }

    #[test]
    fn no_color_board_has_zero_escapes_and_distinct_semantic_glyphs() {
        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        drawer.board = vec![
            board_task("t1", "Need decision", "waiting for you", "important"),
            board_task("t2", "Running checks", "working", "important"),
            board_task("t3", "PR ready", "ready for review", "important"),
            board_task("t4", "Build broke", "failed", "important"),
            board_task("s1", "Nightly sweep", "suggested", "suggested"),
            board_task("r1", "Old fix", "resolved", "resolved"),
        ];
        let plain = drawer.frame(120, 32).text();
        assert!(!plain.contains('\x1b'), "{plain:?}");
        assert!(!plain.contains("[waiting]") && !plain.contains("[working]") && !plain.contains("[ready]"), "{plain}");
        for expected in ["● Need decision", "Needs input", "◌ Running checks", "Working", "✓ PR ready", "Ready", "✗ Build broke", "Failed", "◇ Nightly sweep", "Suggested"] {
            assert!(plain.contains(expected), "missing {expected} in:\n{plain}");
        }
        drawer.set_board_tab(BoardTab::Resolved);
        let resolved_plain = drawer.frame(120, 32).text();
        assert!(!resolved_plain.contains('\x1b'), "{resolved_plain:?}");
        for expected in ["· Old fix", "Resolved"] {
            assert!(resolved_plain.contains(expected), "missing {expected} in:\n{resolved_plain}");
        }
        drawer.set_board_tab(BoardTab::Active);

        let mut colored_drawer = Drawer::new(Style::on());
        colored_drawer.screen = Screen::Board;
        colored_drawer.board = drawer.board;
        let colored = colored_drawer.frame(100, 24).text();
        assert!(colored.contains('\x1b'), "color mode emits SGR codes");
        assert!(colored.lines().all(|l| crate::render::display_width(l) <= 100), "{colored}");
    }

    #[test]
    fn two_line_task_cards_tabs_and_live_filter_on_board() {
        use kael_turn::domain::party_event::BoardSchedule;

        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        let mut t1 = board_task("t1", "Fix auth", "waiting for you", "important");
        t1.summary = Some("Run cargo test?".into());
        let mut t2 = board_task("t2", "Clippy cleanup", "working", "important");
        t2.summary = Some("cargo clippy".into());
        let s1 = board_task("s1", "Weekly deps", "suggested", "suggested");
        let r1 = board_task("r1", "Finished fix", "resolved", "resolved");
        drawer.draw(&PartyLine::Board { tasks: vec![t1, t2, s1, r1] });
        drawer.draw(&PartyLine::Schedules {
            schedules: vec![BoardSchedule {
                id: "deps".into(),
                title: "Dependency check".into(),
                dir: "/repo".into(),
                every: "0 9 * * 1".into(),
                prompt: "Audit Cargo.lock for updates.".into(),
            }],
        });

        let active_view = drawer.frame(120, 30).text();
        assert!(active_view.contains("Active (3)") && active_view.contains("Suggested (1)") && active_view.contains("Scheduled (1)") && active_view.contains("Resolved (1)"), "{active_view}");
        assert!(active_view.contains("▸ ● Fix auth") && active_view.contains("Needs input · Run cargo test?"), "{active_view}");
        assert!(active_view.contains("◌ Clippy cleanup") && active_view.contains("Working · cargo clippy"), "{active_view}");
        assert!(!active_view.contains("Finished fix"), "Active tab must hide resolved tasks:\n{active_view}");

        assert!(matches!(board_key(&mut drawer, KeyCode::Char(']')), KeyOutcome::Continue));
        assert_eq!(drawer.board_tab, BoardTab::Suggested);
        let sug_view = drawer.frame(120, 30).text();
        assert!(sug_view.contains("Weekly deps") && !sug_view.contains("Fix auth"), "{sug_view}");

        assert!(matches!(board_key(&mut drawer, KeyCode::Char('l')), KeyOutcome::Continue));
        assert_eq!(drawer.board_tab, BoardTab::Scheduled);
        let sched_view = drawer.frame(120, 30).text();
        assert!(sched_view.contains("Dependency check") && sched_view.contains("0 9 * * 1") && sched_view.contains("Audit Cargo.lock"), "{sched_view}");

        assert!(matches!(board_key(&mut drawer, KeyCode::Char(']')), KeyOutcome::Continue));
        assert_eq!(drawer.board_tab, BoardTab::Resolved);
        let res_view = drawer.frame(120, 30).text();
        assert!(res_view.contains("Finished fix") && !res_view.contains("Fix auth"), "{res_view}");

        assert!(matches!(board_key(&mut drawer, KeyCode::Char('h')), KeyOutcome::Continue));
        assert_eq!(drawer.board_tab, BoardTab::Scheduled);
        assert!(matches!(board_key(&mut drawer, KeyCode::Char('h')), KeyOutcome::Continue));
        assert!(matches!(board_key(&mut drawer, KeyCode::Char('[')), KeyOutcome::Continue));
        assert_eq!(drawer.board_tab, BoardTab::Active);

        board_key(&mut drawer, KeyCode::Char('/'));
        assert!(drawer.filtering);
        for c in "clippy".chars() {
            board_key(&mut drawer, KeyCode::Char(c));
        }
        let filtered = drawer.frame(120, 30).text();
        assert!(filtered.contains("Clippy cleanup") && !filtered.contains("Fix auth"), "{filtered}");
        board_key(&mut drawer, KeyCode::Enter);
        assert!(!drawer.filtering);
        assert_eq!(drawer.selected_task().map(|t| t.task.as_str()), Some("t2"));
        board_key(&mut drawer, KeyCode::Esc);
        assert!(drawer.board_filter.is_empty());
    }

    #[test]
    fn board_inspector_renders_plan_question_and_answers_or_replies_from_board() {
        use kael_backend::{Todo, TodoState};
        use kael_turn::domain::party_event::BoardQuestion;

        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        let mut t1 = board_task("t1", "Release prep", "waiting for you", "important");
        t1.summary = Some("Run cargo test?".into());
        t1.question = Some(BoardQuestion {
            id: "q7".into(),
            ask: "Bash".into(),
            summary: "Run cargo test?".into(),
            choices: vec!["allow".into(), "always".into(), "deny".into()],
        });
        t1.todos = vec![
            Todo { text: "Update version".into(), state: TodoState::Done },
            Todo { text: "Run full suite".into(), state: TodoState::Doing },
            Todo { text: "Tag release".into(), state: TodoState::Open },
        ];
        drawer.draw(&PartyLine::Board { tasks: vec![t1] });

        let view = drawer.frame(120, 30).text();
        assert!(view.contains("Permission needed · Bash") && view.contains("1 Allow once") && view.contains("2 Always allow"), "{view}");
        assert!(view.contains("PLAN") && view.contains("1/3") && view.contains("✓ Update version") && view.contains("● Run full suite") && view.contains("○ Tag release"), "{view}");
        assert!(!view.contains("It is working. Enter follows it live."));

        let ans = board_key(&mut drawer, KeyCode::Char('1'));
        assert!(matches!(
            ans,
            KeyOutcome::Send(PartyCommand::AnswerTask { ref task, ref question, ref choice, .. })
                if task == "t1" && question == "q7" && choice == "allow"
        ));
        assert_eq!(drawer.screen, Screen::Board);

        board_key(&mut drawer, KeyCode::Char('i'));
        assert!(drawer.replying);
        for c in "ship it".chars() {
            board_key(&mut drawer, KeyCode::Char(c));
        }
        let reply_frame = drawer.frame(120, 30);
        assert!(reply_frame.cursor.is_some());
        assert!(reply_frame.text().contains("REPLY TO TASK") && reply_frame.text().contains("› ship it"));

        let sent = board_key(&mut drawer, KeyCode::Enter);
        assert!(matches!(
            sent,
            KeyOutcome::Send(PartyCommand::SendTask { ref task, ref text, .. })
                if task == "t1" && text == "ship it"
        ));
        assert_eq!(drawer.screen, Screen::Board);
        assert!(!drawer.replying);
    }

    #[test]
    fn help_overlay_toggles_with_question_mark_and_closes_cleanly() {
        use crate::render::display_width;

        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        assert!(!drawer.show_help);

        assert!(matches!(board_key(&mut drawer, KeyCode::Char('?')), KeyOutcome::Continue));
        assert!(drawer.show_help);

        for w in [60, 80, 120] {
            let help = drawer.frame(w, 24).text();
            assert!(help.contains("Keys") && help.contains("BOARD"), "{help}");
            if w >= 84 {
                assert!(help.contains("TASK"), "{help}");
            }
            assert!(help.lines().all(|l| display_width(l) <= w), "overflow at {w}: {help}");
        }

        assert!(matches!(board_key(&mut drawer, KeyCode::Esc), KeyOutcome::Continue));
        assert!(!drawer.show_help);

        board_key(&mut drawer, KeyCode::Char('?'));
        assert!(drawer.show_help);
        assert!(matches!(board_key(&mut drawer, KeyCode::Char('q')), KeyOutcome::Continue));
        assert!(!drawer.show_help);
    }

    #[test]
    fn new_task_composer_renders_ruled_block_and_synchronized_redraw() {
        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        drawer.home_dir = "/repo".into();
        let outcome = board_key(&mut drawer, KeyCode::Char('n'));
        assert!(matches!(outcome, KeyOutcome::Continue));
        assert!(drawer.writing_new);
        let screen = drawer.frame(100, 24).text();
        assert!(screen.contains("New task") && screen.contains("in /repo") && screen.contains("Enter start") && screen.contains("Esc close"), "{screen}");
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

        drawer.set_board_tab(BoardTab::Resolved);
        assert_eq!(drawer.selected_task().map(|t| t.task.as_str()), Some("t2"));
        assert_eq!(drawer.resolve_or_reopen_command("c2".into(), None), Some(PartyCommand::Reopen { id: "c2".into(), task: "t2".into() }));

        drawer.set_board_tab(BoardTab::Active);
        drawer.move_selection(5);
        assert_eq!(drawer.selected, 0);
        drawer.move_selection(-5);
        assert_eq!(drawer.selected, 0);
        assert_eq!(drawer.toggle_screen(), Screen::Chat);
    }

    #[test]
    fn board_x_confirms_delete_on_resolved_guards_active_and_everything_and_slash_delete_returns_to_board() {
        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        drawer.board = vec![
            board_task(EVERYTHING_KEY, "Everything", "ready for review", "important"),
            board_task("t1", "Active task", "ready for review", "important"),
            board_task("r1", "Old task", "resolved", "resolved"),
        ];

        assert!(matches!(board_key(&mut drawer, KeyCode::Char('x')), KeyOutcome::Continue));
        assert_eq!(drawer.notice.as_ref().map(|(_, s)| s.as_str()), Some("Everything cannot be deleted."));

        drawer.move_selection(1);
        assert_eq!(drawer.selected_task().map(|t| t.task.as_str()), Some("t1"));
        assert!(matches!(board_key(&mut drawer, KeyCode::Char('x')), KeyOutcome::Continue));
        assert_eq!(drawer.notice.as_ref().map(|(_, s)| s.as_str()), Some("Resolve it first with r, then press x twice to delete."));

        drawer.set_board_tab(BoardTab::Resolved);
        assert_eq!(drawer.selected_task().map(|t| t.task.as_str()), Some("r1"));
        assert!(matches!(board_key(&mut drawer, KeyCode::Char('x')), KeyOutcome::Continue));
        assert_eq!(
            drawer.notice.as_ref().map(|(_, s)| s.as_str()),
            Some("Press x again to delete “Old task”. It cannot be brought back.")
        );
        assert_eq!(drawer.confirming.as_deref(), Some("r1"));
        assert!(matches!(
            board_key(&mut drawer, KeyCode::Char('x')),
            KeyOutcome::Send(PartyCommand::Delete { ref task, .. }) if task == "r1"
        ));

        drawer.board = vec![board_task("r1", "Old task", "resolved", "resolved")];
        assert!(!drawer.frame(120, 30).text().contains("No active tasks."));
        drawer.set_board_tab(BoardTab::Active);
        assert!(drawer.frame(120, 30).text().contains("No active tasks."));
        drawer.board.clear();
        drawer.set_board_tab(BoardTab::Resolved);
        assert!(drawer.frame(120, 30).text().contains("No resolved tasks."));

        drawer.board = vec![board_task("r1", "Old task", "resolved", "resolved")];
        drawer.screen = Screen::Chat;
        drawer.current_task = Some("r1".into());
        assert_eq!(typed("/delete"), Typed::Delete(None));
        let mut next_id = 10u64;
        assert_eq!(
            command_from_typed(typed("/delete"), &mut drawer, &mut next_id),
            CommandAction::Send(PartyCommand::Delete { id: "c10".into(), task: "r1".into() })
        );
        let ack_out = drawer.draw(&PartyLine::Ack { id: "c10".into(), n: 0 });
        assert_eq!(ack_out, "  task deleted\n");
        assert_eq!(drawer.screen, Screen::Board);
        assert_eq!(drawer.current_task, None);
    }

    #[test]
    fn typed_lines() {
        assert_eq!(typed("  add dark mode "), Typed::Send("add dark mode".into()));
        assert_eq!(typed("/stop"), Typed::Stop);
        assert_eq!(typed("/quit"), Typed::Quit);
        assert_eq!(typed("/board"), Typed::Board);
        assert_eq!(typed("/new fix tests"), Typed::New("fix tests".into()));
        assert!(matches!(typed("/new   "), Typed::Wrong(_)));
        assert_eq!(typed("/open 2"), Typed::Open("2".into()));
        assert_eq!(typed("/resolve"), Typed::Resolve(None));
        assert_eq!(typed("/resolve t1"), Typed::Resolve(Some("t1".into())));
        assert_eq!(typed("/reopen"), Typed::Reopen(None));
        assert_eq!(typed("/reopen 1"), Typed::Reopen(Some("1".into())));
        assert_eq!(typed("/rename"), Typed::Rename(None));
        assert_eq!(typed("/rename Fix auth flow"), Typed::Rename(Some("Fix auth flow".into())));
        assert_eq!(typed("/answer allow"), Typed::Answer("allow".into()));
        assert_eq!(typed("/answer q1 deny"), Typed::Answer("q1 deny".into()));
        assert_eq!(typed("/answer keep fixing"), Typed::Answer("keep fixing".into()));
        assert!(matches!(typed("/answer"), Typed::Wrong(_)));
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
        let mut next_id = 0u64;

        assert_eq!(
            command_from_typed(typed("/answer allow"), &mut drawer, &mut next_id),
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
            command_from_typed(typed("/answer always"), &mut drawer, &mut next_id),
            CommandAction::Send(PartyCommand::Answer { id: "c0".into(), question: "q1".into(), choice: "always".into() })
        );
        assert_eq!(
            command_from_typed(typed("/answer q2 2"), &mut drawer, &mut next_id),
            CommandAction::Send(PartyCommand::Answer { id: "c1".into(), question: "q2".into(), choice: "no".into() })
        );
        assert_eq!(
            command_from_typed(typed("/answer q99 yes"), &mut drawer, &mut next_id),
            CommandAction::LocalNote("no open question [q99]".into())
        );

        assert!(
            matches!(handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE), &mut drawer, &mut next_id), KeyOutcome::Continue),
            "digits within CARD_GRACE do not fire immediately"
        );
        drawer.asked_at = None;
        let outcome = handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE), &mut drawer, &mut next_id);
        assert!(matches!(
            outcome,
            KeyOutcome::Send(PartyCommand::Answer { ref id, ref question, ref choice })
                if id == "c2" && question == "q1" && choice == "always"
        ));

        drawer.input.set("hello ");
        let typing_outcome = handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE), &mut drawer, &mut next_id);
        assert!(matches!(typing_outcome, KeyOutcome::Continue));
        assert_eq!(drawer.input.text(), "hello 1");
    }

    #[test]
    fn answer_command_multi_word_choices_with_and_without_question_id() {
        let mut drawer = Drawer::new(Style::off());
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
            command_from_typed(typed("/answer keep fixing"), &mut drawer, &mut next_id),
            CommandAction::Send(PartyCommand::Answer {
                id: "c0".into(),
                question: "q1".into(),
                choice: "keep fixing".into(),
            })
        );
        assert_eq!(
            command_from_typed(typed("/answer q2 keep fixing"), &mut drawer, &mut next_id),
            CommandAction::Send(PartyCommand::Answer {
                id: "c1".into(),
                question: "q2".into(),
                choice: "keep fixing".into(),
            })
        );
        assert_eq!(
            command_from_typed(typed("/answer q99 yes"), &mut drawer, &mut next_id),
            CommandAction::LocalNote("no open question [q99]".into())
        );
    }

    #[test]
    fn out_of_range_digit_types_into_chat_input() {
        let mut drawer = Drawer::new(Style::off());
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
        drawer.asked_at = None;

        let outcome = handle_key(KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE), &mut drawer, &mut next_id);
        assert!(matches!(outcome, KeyOutcome::Continue));
        assert_eq!(drawer.input.text(), "5");
    }

    #[test]
    fn ctrl_b_from_board_to_chat_redisplays_open_questions() {
        let mut drawer = Drawer::new(Style::off());
        let mut next_id = 0u64;

        drawer.draw(&event(
            1,
            PartyEvent::Question {
                id: "q1".into(),
                ask: "permission".into(),
                summary: "run tests".into(),
                choices: vec!["allow".into(), "deny".into()],
            },
        ));
        drawer.input.set("draft");
        drawer.screen = Screen::Board;

        let outcome = handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL), &mut drawer, &mut next_id);
        assert!(matches!(outcome, KeyOutcome::Continue));
        assert_eq!(drawer.screen, Screen::Chat);
        let rendered = drawer.frame(100, 24).text();
        assert!(rendered.contains("Permission needed · permission") && rendered.contains("run tests"), "{rendered}");
        assert!(rendered.contains("1 Allow once") && rendered.contains("2 Deny"), "{rendered}");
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

        drawer.input.set("draft");
        for (w, h) in [(120, 30), (80, 24), (60, 20)] {
            let frame = drawer.frame(w, h).text();
            assert!(!frame.contains('\x1b'), "NO_COLOR frame has escapes at {w}x{h}");
            assert!(frame.lines().all(|l| display_width(l) <= w), "overflow at {w}x{h}:\n{frame}");
            assert!(frame.contains("Fix login") && frame.contains("● waiting"), "{frame}");
            assert!(frame.contains("you") && frame.contains("opus") && frame.contains("Checking now."), "{frame}");
            assert!(!frame.contains("status: working") && !frame.contains("status: waiting"), "no status spam in transcript:\n{frame}");
            assert!(frame.contains("╭─") && frame.contains("Permission needed · Bash") && frame.contains("ls -la") && frame.contains("1 Allow once") && frame.contains("2 Deny"), "{frame}");
            assert!(frame.contains("› draft"), "{frame}");
        }

        let small = drawer.frame(36, 8).text();
        assert!(small.contains("Too small: need 40×10") && small.contains("Ctrl-C leaves"), "{small}");

        let mut colored = Drawer::new(Style::on());
        colored.draw(&PartyLine::Joined { task: "t1".into(), dir: "/repo".into(), mode: "ask".into(), first: 0, last: 0, terminals: 1, epoch: "e1".into() });
        colored.draw(&event(1, PartyEvent::User { text: "hi".into() }));
        let painted = colored.frame(80, 24).text();
        assert!(painted.contains('\x1b'));
        assert!(painted.lines().all(|l| display_width(l) <= 80), "{painted}");

        let mut next_id = 0u64;
        handle_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE), &mut drawer, &mut next_id);
        assert_eq!(drawer.chat_scroll, 10);
        handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE), &mut drawer, &mut next_id);
        assert_eq!(drawer.chat_scroll, 0);
    }

    #[test]
    fn motion_starts_on_changes_and_settles_back_to_idle() {
        let t0 = Instant::now();
        let mut drawer = Drawer::new(Style::on());
        drawer.motion = Motion::MOVING;
        drawer.screen = Screen::Board;
        drawer.board_mode = "ask".into();
        drawer.cols = 100;
        drawer.observe(t0);
        assert!(drawer.animating(t0), "initial screen reveal animates");
        let t1 = t0 + motion::BLOCK_TIME + Duration::from_millis(10);
        drawer.expire(t1);
        drawer.observe(t1);
        assert!(!drawer.animating(t1), "initial screen settles");

        drawer.show_help = true;
        drawer.observe(t1);
        assert!(drawer.animating(t1));
        let scrim_frame = drawer.frame_at(100, 24, t1).text();
        assert!(!scrim_frame.contains("Keys"), "dialog waits while scrim dims");
        let t2 = t1 + motion::OPEN_TIME + Duration::from_millis(10);
        drawer.expire(t2);
        drawer.observe(t2);
        assert!(!drawer.animating(t2), "dialog settles after OPEN_TIME");
        assert!(drawer.frame_at(100, 24, t2).text().contains("Keys"));
        drawer.show_help = false;

        drawer.board_mode = "plan".into();
        drawer.observe(t2);
        assert!(drawer.animating(t2));
        let mid = drawer.frame_at(100, 24, t2 + motion::ERASE_CHAR * 2).text();
        assert!(!mid.contains("PLAN"), "mid-swap does not jump straight to plan: {mid}");
        let t3 = t2 + motion::swap_time(3, 4) + Duration::from_millis(10);
        drawer.expire(t3);
        drawer.observe(t3);
        assert!(!drawer.animating(t3));
        assert!(drawer.frame_at(100, 24, t3).text().contains("PLAN"));
    }

    #[test]
    fn working_state_animates_loop_meter_and_still_mode_never_ticks() {
        let t0 = Instant::now();
        let mut moving = Drawer::new(Style::on());
        moving.motion = Motion::MOVING;
        moving.started = t0;
        moving.draw(&PartyLine::Joined { task: "t1".into(), dir: "/repo".into(), mode: "ask".into(), first: 0, last: 0, terminals: 1, epoch: "e1".into() });
        moving.draw(&event(1, PartyEvent::Status { status: "working".into() }));
        moving.observe(t0);
        assert!(moving.animating(t0) && moving.needs_ticks());
        let a = moving.frame_at(80, 24, t0).text();
        let b = moving.frame_at(80, 24, t0 + motion::LOOP_STEP).text();
        assert_ne!(a, b, "working loop meter advances between steps");
        assert!(a.contains("working") && b.contains("working"));

        let mut still = Drawer::new(Style::off());
        still.draw(&PartyLine::Joined { task: "t1".into(), dir: "/repo".into(), mode: "ask".into(), first: 0, last: 0, terminals: 1, epoch: "e1".into() });
        still.draw(&event(1, PartyEvent::Status { status: "working".into() }));
        still.show_help = true;
        still.observe(t0);
        assert!(!still.animating(t0) && !still.needs_ticks(), "still screen never asks for frames");
        let plain = still.frame_at(80, 24, t0).text();
        assert!(!plain.contains('\x1b') && plain.contains("Keys"), "still screen shows final frame with zero escapes");
    }

    #[test]
    fn new_board_task_flashes_then_settles_and_status_flip_blinks() {
        let t0 = Instant::now();
        let mut drawer = Drawer::new(Style::on());
        drawer.motion = Motion::MOVING;
        drawer.screen = Screen::Board;
        drawer.cols = 100;
        drawer.draw(&PartyLine::Board { tasks: vec![board_task("t1", "First", "ready for review", "important")] });
        drawer.observe(t0);
        let t1 = t0 + motion::BLOCK_TIME + Duration::from_millis(10);
        drawer.expire(t1);
        drawer.observe(t1);
        assert!(!drawer.animating(t1));

        drawer.draw(&PartyLine::Board {
            tasks: vec![
                board_task("t1", "First", "ready for review", "important"),
                board_task("t2", "Second", "ready for review", "important"),
            ],
        });
        drawer.observe(t1);
        assert!(drawer.animating(t1));
        assert!(drawer.frame_at(100, 24, t1).text().contains("\x1b[7m"), "new task flashes");
        let t2 = t1 + motion::ARRIVE_TIME + Duration::from_millis(10);
        drawer.expire(t2);
        drawer.observe(t2);
        assert!(!drawer.animating(t2));
        assert!(!drawer.frame_at(100, 24, t2).text().contains("\x1b[7m"), "flash ends");

        drawer.draw(&PartyLine::Board {
            tasks: vec![
                board_task("t1", "First", "waiting for you", "important"),
                board_task("t2", "Second", "ready for review", "important"),
            ],
        });
        drawer.observe(t2);
        assert!(drawer.animating(t2));
        let t3 = t2 + motion::blink_time(motion::REVIEW_BLINKS) + Duration::from_millis(10);
        drawer.expire(t3);
        drawer.observe(t3);
        assert!(!drawer.animating(t3), "attention blink settles");
    }

    #[test]
    fn paste_targets_chat_and_new_task_and_guards_board_and_help() {
        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Board;
        assert!(!can_paste(&drawer));
        handle_paste(" file:///tmp/shot.png ", &mut drawer);
        assert!(drawer.notice.as_ref().is_some_and(|(_, msg)| msg.contains("Press n first")));

        drawer.writing_new = true;
        assert!(can_paste(&drawer));
        handle_paste(" file:///tmp/shot.png ", &mut drawer);
        assert_eq!(drawer.new_task.text(), " file:///tmp/shot.png ");
        assert!(drawer.notice.is_none());

        drawer.show_help = true;
        assert!(!can_paste(&drawer));
        handle_paste("ignored", &mut drawer);
        assert_eq!(drawer.new_task.text(), " file:///tmp/shot.png ");

        drawer.show_help = false;
        drawer.writing_new = false;
        drawer.screen = Screen::Chat;
        assert!(can_paste(&drawer));
        handle_paste(" file:///tmp/other.png ", &mut drawer);
        assert_eq!(drawer.input.text(), " file:///tmp/other.png ");
    }
}
