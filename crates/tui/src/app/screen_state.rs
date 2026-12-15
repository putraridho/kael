//! The state of the interactive screen and what each key and each session message does to
//! it. No terminal here: [`App::on_key`] and [`App::on_front`] return [`Action`]s for the loop
//! in [`super::run`] to carry out, so every interaction is a unit test.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc as std_mpsc;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use tokio::sync::oneshot;

use crate::input::editor::Editor;
use crate::input::history::History;
use crate::input::menu;
use crate::input::menu::{Menu, Then};
use crate::console::front::{ApprovalAsk, FrontMsg};
use crate::input::line_editor::approval::AnswerKey;
use crate::input::line_editor::interrupt::INTERRUPT_WINDOW;
use jev_approval::domain::mode::Mode;
use crate::render::CompleteCtx;
use crate::input::keymap::{Keymap, UserAction};
use crate::input::vim;
use crate::input::vim::{Outcome, Vim};

mod dialogs;
mod asking;
mod elicitation;
pub use asking::Asking;
pub use elicitation::Elicitation;
mod front;
mod keys;
mod mouse;
mod completion;
mod picker;
mod sheet;
pub use sheet::OpenSheet;
mod view;
mod stop_menu;
mod moments;
pub use moments::Moments;
use crate::render::motion::Motion;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod tests_support {
    /// An app for the view tests.
    pub(crate) fn app_for_view() -> super::App {
        super::App::new("/nonexistent".into(), crate::input::history::History::from_entries(&[]), super::Mode::Edit, "auto".into(), Vec::new())
    }
}

/// What the loop must do after a key or a message.
#[derive(Debug)]
pub enum Action {
    /// Run this line now (the session is idle).
    Submit(String),
    /// Offer this queued message to the running turn.
    Steer(String),
    /// The person took this message back out of the queue to edit it: the turn must not
    /// send the copy it was offered.
    Unsteer(String),
    /// Stop the running turn.
    Stop,
    /// End the program.
    Quit,
    /// Put finished output above the live area.
    Print(String),
    /// The person picked another mode (Shift-Tab).
    Mode(Mode),
    /// The session's new name, already saved with it (see `FrontMsg::SessionTitle`).
    SetTitle(String),
    ClearScreen,
    Bell,
    /// Give the terminal to a command; say so on the sender once it is free.
    Suspend(std_mpsc::Sender<()>),
    /// Take the terminal back.
    Resume,
    /// Put this text on the clipboard (what the mouse selected).
    Copy(String),
    /// Open this link in the browser.
    Open(String),
}

/// A worker watched in the chat pane's place (`/worker`, or a click on its id): every step
/// it has logged, read again while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerView {
    pub id: String,
    pub steps: Vec<jev_orchestration::domain::worker_step::WorkerStep>,
    /// Rows scrolled back from the newest step; 0 follows the worker.
    pub scroll: usize,
}

/// A tool call waiting for the person: the card that replaces the input box.
#[derive(Debug)]
pub struct Approval {
    pub tool: String,
    pub notes: Vec<String>,
    pub lines: Vec<String>,
    /// What "don't ask again" saves; `None` when it is not on offer.
    pub always: Option<String>,
    pub note: Option<String>,
    reply: Option<oneshot::Sender<AnswerKey>>,
    pub selected: usize,
    /// First input row shown, when the input is longer than the card.
    pub scroll: usize,
    /// When the card appeared: keys in the first moments were typed before it could be read.
    shown_at: Instant,
}

/// Keys pressed this soon after a card appears were meant for something else (typing ahead);
/// they never answer it. Ctrl-C still stops the turn.
pub const CARD_GRACE: Duration = Duration::from_millis(250);

impl Approval {
    fn new(ask: ApprovalAsk, now: Instant) -> Self {
        Self { tool: ask.tool, notes: ask.notes, lines: ask.lines, always: ask.always, note: ask.note, reply: Some(ask.reply), selected: 0, scroll: 0, shown_at: now }
    }

    /// When the card appeared.
    pub fn shown_at(&self) -> Instant {
        self.shown_at
    }

    /// The choices, in order, with their answers.
    pub fn choices(&self) -> Vec<(AnswerKey, String)> {
        let mut v = vec![(AnswerKey::Yes, "Yes".to_string())];
        if let Some(always) = &self.always {
            v.push((AnswerKey::Always, format!("Yes, and don't ask again ({always})")));
        }
        v.push((AnswerKey::No, "No, and tell the model what to do instead".to_string()));
        v
    }

    /// The session dropped the question (the CLI withdrew the call).
    fn withdrawn(&self) -> bool {
        self.reply.as_ref().is_none_or(oneshot::Sender::is_closed)
    }

    fn answer(&mut self, key: AnswerKey) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(key);
        }
    }
}

/// A yes/no question from a command (`/undo`).
#[derive(Debug)]
pub struct Confirm {
    pub question: String,
    reply: Option<std_mpsc::Sender<bool>>,
    /// 0 is yes, 1 is no; no is the default, as `[y/N]` was.
    pub selected: usize,
    /// When the card appeared.
    pub shown_at: Instant,
}

impl Confirm {
    fn answer(&mut self, yes: bool) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(yes);
        }
    }
}

/// One worker of the team as the workers rows show it: an open one from the registry, or
/// one whose attempt failed during this team's run (from the orchestration log).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkerChip {
    pub id: String,
    pub provider: String,
    pub model: String,
    /// Starting or running: still working.
    pub running: bool,
    /// How long ago it started (a failed one: how long it ran).
    pub age_ms: u64,
    /// Tool calls made so far, and the latest one.
    pub tools: usize,
    pub activity: Option<String>,
    /// The part of the plan it carries (title empty when its record predates parts).
    pub part: jev_orchestration::domain::worker_part::Part,
    pub state: jev_orchestration::domain::worker_part::WorkerState,
    /// Why a failed worker failed, in one line.
    pub failure: Option<String>,
    /// The files a finished worker changed (from the orchestration log).
    pub files: Vec<String>,
}

impl WorkerChip {
    /// The part's title, else the model: what the role column shows.
    pub fn role(&self) -> &str {
        if self.part.title.is_empty() { &self.model } else { &self.part.title }
    }

    /// Its state as drawn: a chip that is not running is never drawn as live.
    pub fn status(&self) -> jev_orchestration::domain::worker_part::WorkerState {
        use jev_orchestration::domain::worker_part::WorkerState;
        if !self.running && self.state.live() { WorkerState::Done } else { self.state }
    }

    /// The short id the person types and reads: `w7-2` gives `w2`.
    pub fn short_id(&self) -> String {
        short_worker_id(&self.id)
    }
}

pub use crate::render::text::short_worker_id;

/// The working row while a turn runs.
#[derive(Debug, Clone)]
pub struct Working {
    pub label: String,
    pub activity: Option<String>,
    pub started: Instant,
}

pub struct App {
    pub editor: Editor,
    history: History,
    pub menu: Option<Menu>,
    /// The menu was closed with Esc for this exact text; it opens again once the text changes.
    menu_closed_for: Option<String>,
    pub working: Option<Working>,
    pub approval: Option<Approval>,
    pub confirm: Option<Confirm>,
    pub elicitation: Option<Elicitation>,
    /// The model's questions (`AskUserQuestion`) waiting for answers.
    pub asking: Option<Asking>,
    /// Messages typed during a turn, run after it in order.
    pub queue: VecDeque<String>,
    pub mode: Mode,
    /// The pin or routing state, shown in the footer: `auto`, `codex`, `by tier`.
    pub route: String,
    pub ctx: CompleteCtx,
    project: PathBuf,
    /// The project folder as the header shows it: `~/Playground/jev-switch`.
    pub place: String,
    tracked: Vec<String>,
    last_ctrl_c: Option<Instant>,
    /// A short note in the footer (`Press Ctrl-C again to exit`) and when it was set.
    pub notice: Option<(String, Instant)>,
    /// The terminal belongs to a command right now.
    pub suspended: bool,
    /// Messages sent so far: the first one has no rule above it.
    pub sent: usize,
    /// The git branch and how many files differ from it: `main ±3`. `None` outside a repo.
    pub git: Option<String>,
    /// How full the model's context window was after the last turn, in percent.
    pub context: Option<u8>,
    /// The session's name (`/rename`), or the one its first message or the title model gave it.
    pub session_name: Option<String>,
    /// The key this conversation's workers carry (the engine's `conversation_key`), so the
    /// worker rows show only this conversation's; `None` before its first turn.
    pub conversation: Option<String>,
    /// The folder's last saved session, for the welcome's `/resume` row: its title and how
    /// long ago it was used (`fix flaky watch test`, `2h ago`). `None` when there is none.
    pub last_session: Option<(String, String)>,
    /// The subscriptions the router can use right now, for the router row.
    pub providers: Vec<ProviderChip>,
    /// A planner may hand pieces to workers (`/orchestrate`).
    pub orchestrate: bool,
    /// The workers the planner has open, oldest first, for the workers rows above the box.
    pub workers: Vec<WorkerChip>,
    /// When each worker in `workers` became ready to review, so its mark blinks once, on the
    /// change, and not on every frame after. Kept by [`App::set_workers`].
    pub ready_since: HashMap<String, Instant>,
    /// Vim input mode (`JEV_VIM=1`); `None` when off.
    pub vim: Option<Vim>,
    /// The user's own key bindings.
    pub keymap: Keymap,
    /// What the last answer offered to do next, shown dim in the empty box; Right takes it.
    pub suggestion: Option<String>,
    /// The full-screen layout: the app keeps the conversation and draws the whole terminal.
    pub fullscreen: bool,
    /// The conversation, in the full-screen layout.
    pub transcript: crate::views::transcript::Transcript,
    /// Rows the chat still has to scroll (positive goes back in time): a wheel notch or a
    /// page asks for them and [`App::step_scroll`] eases the view there a few rows a frame.
    pub scroll_pending: isize,
    /// Rows of the chat pane at the last draw, for how far a page scrolls.
    pub pane_rows: usize,
    /// Terminal columns at the last draw (0 before the first), so the side panel folds or
    /// unfolds as the terminal crosses its width.
    pub cols: usize,
    /// The answer as it is being written, for the live preview in the full-screen layout.
    /// Never part of the conversation: the finished answer arrives as a `Print`.
    pub live_answer: Option<String>,
    /// The run of tool calls going on now, as the session laid it out (see
    /// [`FrontMsg::Run`]); drawn under the conversation, never kept in it.
    pub run_rows: Vec<String>,
    /// The rows of `live_answer` already laid out, so a frame lays out only what is new.
    pub answer_preview: crate::views::frontend_view::AnswerPreview,
    /// The rows drawn last, without the highlight: what the mouse selects from.
    pub screen_rows: Vec<String>,
    /// The panes of the rows drawn last (the chat, the side panel): a selection stays inside
    /// the one it started in. Empty when the screen is one column of text.
    pub screen_panes: Vec<crate::views::screen_selection::Pane>,
    /// What the mouse has selected, highlighted until the next key or click.
    pub selection: Option<crate::views::screen_selection::Selection>,
    /// The left button is down and a drag extends the selection.
    dragging: bool,
    /// The last press and where, to tell a double-click.
    last_press: Option<(Instant, (usize, usize))>,
    /// The worker being watched, if any.
    pub worker_view: Option<WorkerView>,
    /// The last finished turn, how it was routed and the context it filled, for the side panel.
    pub last_turn: Option<crate::render::SummaryFacts>,
    pub last_route: Option<crate::render::RouteFacts>,
    pub context_tokens: Option<u64>,
    /// A report or setting sheet open over the full screen; Esc closes it.
    pub sheet: Option<OpenSheet>,
    /// An interactive view a command opened over the full screen, and when it appeared.
    pub view: Option<(crate::views::interactive::ViewBox, Instant)>,
    /// When the running (or last) turn started, Unix ms: the start of its team.
    pub turn_started_ms: Option<u64>,
    /// The STOP menu Esc opens while a team works, and its selected choice.
    pub stop_menu: Option<usize>,
    /// A picker open over the full screen (`/model`, `/mode`, …); Esc closes it.
    pub picker: Option<crate::input::picker::PickerState>,
    /// Whether the screen moves ([`Motion::STILL`] until the loop says otherwise, so a test
    /// sees every final state at once).
    pub motion: Motion,
    /// When each thing on the screen appeared or changed, for the motions that play then.
    pub moments: Moments,
    /// When the answer being written was last dropped from the preview: the finished answer
    /// that follows at once is already on screen and lands without an ink-in.
    preview_dropped: Option<Instant>,
}

/// One subscription on the router row: its name, how much of its plan window is used, or how
/// long it is cooling down after a limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderChip {
    pub name: String,
    pub used: Option<u8>,
    /// Short name of the window `used` is from (`5h`, `week`).
    pub window: Option<String>,
    /// The second plan window the CLI reported (percent, short name), so the panel can
    /// show both numbers at once.
    pub other: Option<(u8, String)>,
    pub cooling: Option<String>,
    /// The CLI behind it when the name does not say (see `AvailRow::via`).
    pub via: Option<String>,
    /// Account credit left, for a pay-per-token provider: `$12.34 left`.
    pub credit: Option<String>,
}

/// How long a footer notice stays.
pub const NOTICE_FOR: Duration = Duration::from_secs(3);

/// The finished answer arrives this soon after its preview is dropped.
const PREVIEW_HANDOVER: Duration = Duration::from_millis(250);

fn ctrl(k: &KeyEvent) -> bool {
    k.modifiers.contains(KeyModifiers::CONTROL)
}

fn alt(k: &KeyEvent) -> bool {
    k.modifiers.contains(KeyModifiers::ALT)
}

impl App {
    /// When the card the turn waits on (an approval, a question, a yes/no) appeared; `None`
    /// when nothing waits for the person.
    pub fn waiting_since(&self) -> Option<Instant> {
        let approval = self.approval.as_ref().map(Approval::shown_at);
        let question = self.elicitation.as_ref().map(elicitation::Elicitation::shown_at);
        let asking = self.asking.as_ref().map(Asking::shown_at);
        approval.or(question).or(asking).or(self.confirm.as_ref().map(|c| c.shown_at))
    }

    /// Take the workers as read at `now`, noting when each became ready to review. Workers
    /// that are gone or running again are forgotten, so a later change blinks again.
    pub fn set_workers(&mut self, workers: Vec<WorkerChip>, now: Instant) {
        self.ready_since.retain(|id, _| workers.iter().any(|w| &w.id == id && !w.running));
        for w in workers.iter().filter(|w| !w.running) {
            self.ready_since.entry(w.id.clone()).or_insert(now);
        }
        self.workers = workers;
    }

    pub fn new(project: PathBuf, history: History, mode: Mode, route: String, tracked: Vec<String>) -> Self {
        let place = crate::views::status_facts::startup::display_path(&project, std::env::var("HOME").ok().as_deref());
        Self {
            place,
            editor: Editor::default(),
            history,
            menu: None,
            menu_closed_for: None,
            working: None,
            approval: None,
            confirm: None,
            elicitation: None,
            asking: None,
            queue: VecDeque::new(),
            mode,
            route,
            ctx: CompleteCtx::default(),
            project,
            tracked,
            last_ctrl_c: None,
            notice: None,
            suspended: false,
            sent: 0,
            git: None,
            context: None,
            session_name: None,
            conversation: None,
            last_session: None,
            providers: Vec::new(),
            orchestrate: false,
            workers: Vec::new(),
            ready_since: HashMap::new(),
            vim: vim::enabled_from(std::env::var("JEV_VIM").ok().as_deref()).then(Vim::default),
            keymap: Keymap::default(),
            suggestion: None,
            fullscreen: false,
            transcript: crate::views::transcript::Transcript::default(),
            scroll_pending: 0,
            pane_rows: 20,
            cols: 0,
            live_answer: None,
            run_rows: Vec::new(),
            answer_preview: Default::default(),
            screen_rows: Vec::new(),
            screen_panes: Vec::new(),
            selection: None,
            dragging: false,
            last_press: None,
            worker_view: None,
            last_turn: None,
            last_route: None,
            context_tokens: None,
            sheet: None,
            view: None,
            turn_started_ms: None,
            stop_menu: None,
            picker: None,
            motion: Motion::STILL,
            moments: Moments::default(),
            preview_dropped: None,
        }
    }

    /// Since when the team's failed attempts count: the running turn's start; between turns,
    /// `None` (the oldest open worker's start is used then).
    pub fn team_since_ms(&self) -> Option<u64> {
        self.turn_started_ms.filter(|_| self.working.is_some())
    }

    /// Scroll the chat pane: positive goes back in time. A no-op inline (the terminal's own
    /// scrollback does it). Eased, unless motion is reduced: then it jumps at once.
    pub fn scroll_chat(&mut self, by: isize) {
        if !self.fullscreen {
            return;
        }
        if crate::tty::accessibility::reduced_motion() {
            self.transcript.scroll_by(by, self.pane_rows);
        } else {
            self.scroll_pending = self.scroll_pending.saturating_add(by);
        }
    }

    /// One frame of the eased scroll: a third of what is left, at least a row, so a notch
    /// glides and a long page slows as it lands. Reaching either end drops what is left.
    pub fn step_scroll(&mut self) {
        if self.scroll_pending == 0 {
            return;
        }
        let step = (self.scroll_pending.abs() / 3).max(1) * self.scroll_pending.signum();
        let before = self.transcript.scrolled();
        self.transcript.scroll_by(step, self.pane_rows);
        self.scroll_pending -= step;
        if self.transcript.scrolled() == before {
            self.scroll_pending = 0;
        }
    }

    /// Add finished output to the conversation (full-screen layout).
    pub fn show(&mut self, text: &str) {
        self.show_at(text, Instant::now());
    }

    /// [`App::show`] at `now`: while the screen moves, the new rows ink in.
    pub fn show_at(&mut self, text: &str, now: Instant) {
        let seen = self.preview_dropped.take().is_some_and(|at| now.saturating_duration_since(at) < PREVIEW_HANDOVER);
        let arrives = if seen || self.motion.is_still() { None } else { Some(now) };
        let rows = self.transcript.push_text_at(text, arrives);
        if arrives.is_some() {
            self.moments.hold(now + crate::render::motion::Motion::stagger(rows) + crate::render::motion::INK_TIME, now);
        }
    }

    /// Something to animate or expire: the loop redraws on its timer only then.
    pub fn needs_ticks(&self) -> bool {
        self.moments.busy()
            || self.working.is_some() || self.notice.is_some() || self.scroll_pending != 0 || self.workers.iter().any(|w| w.running) || self.worker_view.is_some()
    }

    /// Something moves between frames at `now` (a turn's meter, a notice, an eased scroll, a
    /// worker's log, a review blink), so the timer runs at the frame rate. Otherwise only the
    /// running workers' clocks change, once a second, and a slow timer is enough.
    pub fn animating(&self, now: Instant) -> bool {
        let blink = crate::render::motion::BLINK_HALF * 2 * crate::render::motion::REVIEW_BLINKS;
        self.moments.busy()
            || self.working.is_some()
            || self.notice.is_some()
            || self.scroll_pending != 0
            || self.worker_view.is_some()
            || self.ready_since.values().any(|t| now.saturating_duration_since(*t) < blink)
    }

    /// Drop a notice that has been up long enough.
    pub fn expire(&mut self, now: Instant) {
        self.moments.expire(now);
        if self.notice.as_ref().is_some_and(|(_, at)| now.duration_since(*at) >= NOTICE_FOR) {
            self.notice = None;
        }
    }
}
