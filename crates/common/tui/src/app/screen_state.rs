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
use kael_approval::domain::mode::Mode;
use crate::render::CompleteCtx;
use crate::input::keymap::{Keymap, UserAction};
use crate::input::vim;
use crate::input::vim::{Outcome, Vim};

mod dialogs;
pub mod desk;
mod asking;
mod elicitation;
pub use asking::Asking;
pub use elicitation::Elicitation;
mod front;
mod agent_view;
mod keys;
mod mouse;
mod team_focus;
mod completion;
mod picker;
mod sheet;
pub use sheet::OpenSheet;
mod view;
mod stop_menu;
mod while_working;
mod plan_panel;
pub use plan_panel::{PlanPanel, Typing};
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
    /// The turn must not send the copy of this message it was offered (the queue was dropped).
    Unsteer(String),
    /// The person took this message back out of the queue to edit it (↑): the turn must not
    /// send it, and if it already has, the message goes back to the queue and they are told.
    TakeBack(String),
    /// Stop the running turn.
    Stop,
    /// Stop this conversation's workers.
    StopWorkers,
    /// Stop each `/project check` that runs beside the turn.
    StopChecks,
    /// Show help, a usage line or a typo's note: it needs no session.
    Explain(String),
    /// Say why a command can't run.
    Problem(String),
    /// Run this command at once, though the session works, on a copy of it.
    RunNow(String),
    /// End the program.
    Quit,
    /// Put finished output above the live area.
    Print(String),
    /// Put a collapsible block in the full-screen transcript (inline prints `body`).
    PrintCollapsible { summary: String, body: String, collapsed: bool },
    /// The person picked another mode (Shift-Tab).
    Mode(Mode),
    /// The person answered a question about grilling.
    Desk(desk::DeskAnswer),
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
    /// Change the plan beside the chat as the person asked.
    Plan(kael_session::domain::work_plan::PersonChange),
    /// Leave Plan mode for this one and have the agent build the plan.
    BuildPlan(Mode),
    /// Leave Plan mode for this one and keep building the plan across turns until done.
    AutoBuildPlan(Mode),
    /// Send a running worker something from its view: a message, a stop, a restart or the
    /// answer to its question.
    Pilot { worker: String, message: kael_orchestration::domain::worker_pilot::PilotMessage },
}

/// A worker watched in the chat pane's place (opened from `/agents`, or a click on its id): every step
/// it has logged, read again while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerView {
    pub id: String,
    pub steps: Vec<kael_orchestration::domain::worker_step::WorkerStep>,
    /// Rows scrolled back from the newest step; 0 follows the worker.
    pub scroll: usize,
    /// The tool call the worker asks the person about, read again while it runs.
    pub question: Option<kael_orchestration::domain::worker_pilot::PilotQuestion>,
    /// When `/stop` was first typed here: a second one soon after stops the worker.
    pub stop_asked: Option<Instant>,
}

/// A worker's question on the screen with nothing over it.
#[derive(Debug, Clone)]
pub struct WorkerAsks {
    pub worker: String,
    pub question: kael_orchestration::domain::worker_pilot::PilotQuestion,
    /// Since when; a key that is ignored for coming too soon starts it again, so a key held down
    /// never answers.
    pub since: Instant,
    /// In the opened worker: how many of its rows are scrolled away above.
    pub from: usize,
    /// The rows from the first one that have been on the screen without a gap, at this `width`.
    pub seen: usize,
    pub width: usize,
    /// All of it has been on the screen.
    pub read: bool,
}

/// How a worker's question fits the screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QuestionRoom {
    /// It does not fit whole.
    pub cut: bool,
    /// How many rows it has when it is wrapped to `width`.
    pub all: usize,
    pub width: usize,
    /// The first row that shows, and how many show at once.
    pub from: usize,
    pub page: usize,
    /// Something hides part of those rows, such as the side panel while it folds away.
    pub covered: bool,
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
    /// Being grilled before merge.
    pub grilling: bool,
    /// Already collected by the planner in this turn (kept visible so every agent can still be checked).
    pub collected: bool,
    /// How long ago it started (a failed one: how long it ran).
    pub age_ms: u64,
    /// Tool calls made so far, and the latest one.
    pub tools: usize,
    pub activity: Option<String>,
    /// The part of the plan it carries (title empty when its record predates parts).
    pub part: kael_orchestration::domain::worker_part::Part,
    pub state: kael_orchestration::domain::worker_part::WorkerState,
    /// Why a failed worker failed, in one line.
    pub failure: Option<String>,
    /// The files a finished worker changed (from the orchestration log).
    pub files: Vec<String>,
    /// The question a running worker waits on the person for.
    pub asks: Option<Asked>,
    /// It worked on while nobody watched: started before this terminal took the
    /// conversation up (a resume, or a new terminal on it).
    pub away: Option<Away>,
}

/// The conversation this terminal has, and since when (see [`App::take_up`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenUp {
    pub key: String,
    /// When this terminal took it up: workers that started before worked while it was away.
    pub at_ms: u64,
    /// When it was last saved before that, about when the person left it: a worker that
    /// finished earlier finished while they were still here.
    pub left_ms: Option<u64>,
}

/// A worker's question for the person, as the panel shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// The tool (`Bash`) and what it would do (`rm -rf target`).
    pub tool: String,
    pub detail: String,
    /// How long, when it was read, until its rules answer no if nobody opens the worker.
    pub answers_in_ms: Option<u64>,
}

/// A worker waiting on the person (see [`App::needs_you`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need<'a> {
    /// It waits on the answer to a question.
    Asks(&'a WorkerChip, &'a Asked),
    /// It ran on, or finished, while the conversation was away, and has not been opened since.
    Away(&'a WorkerChip, Away),
}

impl<'a> Need<'a> {
    /// The worker that waits.
    pub fn worker(&self) -> &'a WorkerChip {
        match self {
            Need::Asks(w, _) | Need::Away(w, _) => w,
        }
    }
}

/// What a worker did while the conversation was away (see [`WorkerChip::away`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Away {
    /// It started before and still runs.
    KeptRunning,
    /// It finished before this terminal took the conversation up.
    Finished,
}

impl WorkerChip {
    /// The part's title, else the model: what the role column shows.
    pub fn role(&self) -> &str {
        if self.part.title.is_empty() { &self.model } else { &self.part.title }
    }

    /// Its state as drawn: a chip that is not running is never drawn as live.
    pub fn status(&self) -> kael_orchestration::domain::worker_part::WorkerState {
        use kael_orchestration::domain::worker_part::WorkerState;
        if !self.running && self.state.live() { WorkerState::Done } else { self.state }
    }

    /// The short id the person types and reads: `w7-2` gives `w2`.
    pub fn short_id(&self) -> String {
        short_worker_id(&self.id)
    }
}

pub use crate::render::text::short_worker_id;

/// One agent of a CLI's own native multi-agent feature (Codex's `spawn_agent`), as the rows
/// above the box show it, built fresh from this turn's [`kael_backend::Event::SubAgent`] steps
/// (not read from disk: unlike [`WorkerChip`], the CLI alone keeps this agent's own state,
/// and jev remembers only what it was told this turn).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubAgentChip {
    /// The CLI's own id for the agent (stable across its spawn/wait/close calls).
    pub agent_id: String,
    pub nickname: Option<String>,
    pub model: Option<String>,
    pub prompt: Option<String>,
    pub kind: kael_backend::SubAgentKind,
}

impl SubAgentChip {
    pub fn from_step(step: &kael_backend::SubAgentStep) -> Self {
        Self { agent_id: step.agent_id.clone(), nickname: step.nickname.clone(), model: step.model.clone(), prompt: step.prompt.clone(), kind: step.kind.clone() }
    }

    /// The agent's name as a row names it: its nickname once resolved, else its short id.
    pub fn who(&self) -> String {
        self.nickname.clone().unwrap_or_else(|| crate::render::roles::sub_agent::short_agent_id(&self.agent_id).to_string())
    }
}

/// The working row while a turn runs.
#[derive(Debug, Clone)]
pub struct Working {
    pub label: String,
    pub activity: Option<String>,
    pub started: Instant,
}

/// A team of workers over the turns it spans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TeamSpan {
    /// When the turn that handed out its pieces started (Unix ms).
    pub began_ms: u64,
    /// How long its planner's turns took so far.
    pub plan_ms: u64,
    /// Its planner handed out more when it collected the first pieces: no single turn has all
    /// the files the team changed.
    pub more_rounds: bool,
}

/// A process group a turn's CLI left running, shown until it exits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundProc {
    pub pgid: u32,
    /// The command line of its oldest process, as the person would recognize it.
    pub command: String,
    /// When the turn that left it ended.
    pub since: Instant,
}

pub struct App {
    pub editor: Editor,
    history: History,
    pub menu: Option<Menu>,
    /// The menu was closed with Esc for this exact text; it opens again once the text changes.
    menu_closed_for: Option<String>,
    pub working: Option<Working>,
    pub approval: Option<Approval>,
    /// The person types a command while a question waits: the box is back in its card's place until
    /// the command is sent or gone, so no letter of it answers the question.
    pub command_over_card: bool,
    /// What was in the box before that command.
    draft: Option<String>,
    pub confirm: Option<Confirm>,
    pub elicitation: Option<Elicitation>,
    /// The model's questions (`AskUserQuestion`) waiting for answers.
    pub asking: Option<Asking>,
    /// Messages typed during a turn, run after it in order.
    pub queue: VecDeque<String>,
    /// Commands the turn was stopped for (`/new`, `/undo`): they run before the queue.
    pub after_stop: VecDeque<String>,
    /// Output that arrived while the terminal belonged to a command, shown once it is back.
    pub held_back: Vec<String>,
    /// Whether a `/project check` runs beside the session: Ctrl-C stops it.
    pub checking: bool,
    /// The turn is over on the screen, and the session comes back in a moment: what is typed now
    /// waits for it.
    pub ending: bool,
    /// What runs was told to stop and has not ended yet. Only a second Ctrl-C tells it again: that
    /// gives up on waiting for it, and Kael exits.
    stopping: bool,
    /// The person asked for something that comes after all that runs now: each part of it that
    /// still starts is stopped.
    pub stopping_all: bool,
    /// `/quit` was typed during a turn: the turn was stopped, and the program ends once it has.
    pub quit_after_turn: bool,
    /// The last answer, for `/copy` while a turn works.
    pub last_answer: Option<String>,
    pub mode: Mode,
    /// When Shift-Tab last picked `mode`, until that reached the session.
    pub mode_picked: Option<Instant>,
    /// The pin or routing state, shown in the footer: `auto`, `codex`, `by tier`.
    pub route: String,
    pub ctx: CompleteCtx,
    project: PathBuf,
    /// The project folder as the header shows it: `~/Playground/kael`.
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
    /// The app whose chat is on the screen, while the person only reads it.
    pub reading: Option<&'static str>,
    /// The key this conversation's workers carry (the engine's `conversation_key`), so the
    /// worker rows show only this conversation's; `None` before its first turn.
    pub conversation: Option<String>,
    /// The folder's last saved session, for the welcome's `/resume` row: its title and how
    /// long ago it was used (`fix flaky watch test`, `2h ago`). `None` when there is none.
    pub last_session: Option<(String, String)>,
    /// The subscriptions the router can use right now, for the router row.
    pub providers: Vec<ProviderChip>,
    /// A planner may hand pieces to workers (the switch in `/agents`).
    pub orchestrate: bool,
    /// The workers the planner has open, oldest first, for the workers rows above the box.
    pub workers: Vec<WorkerChip>,
    /// The pieces the conversation's planner handed out and has not collected yet, as last read.
    pub open_tasks: Option<kael_orchestration::domain::open_tasks::OpenTasks>,
    /// Kael's questions about grilling the workers' work, and what grillings came to.
    pub desk: desk::Desk,
    /// The person was told that finished work waits because nothing may merge now.
    pub held_said: Option<&'static str>,
    /// In auto mode: when finished work that could not be collected is tried again.
    pub collect_again: Option<Instant>,
    /// How many workers the person was last told keep running, so it is said once a batch.
    pub running_said: usize,
    /// Workers outlive the turn that started them: not with the delegate daemon off.
    pub workers_outlive_turns: bool,
    /// When Esc was first pressed to stop the workers, where the STOP menu cannot open.
    pub stop_workers_asked: Option<Instant>,
    /// The team whose pieces are open, for the `TEAM DONE` that sums it up once they are collected.
    pub team: Option<TeamSpan>,
    /// This conversation's workers whose work is over and collected (merged, discarded),
    /// from the orchestration log: `/agents` still opens their steps.
    pub collected: Vec<String>,
    /// The conversation this terminal took up, when (ms since the epoch), and when it was
    /// last saved before that (about when the person left it), so the workers that ran on
    /// meanwhile are marked ([`WorkerChip::away`]).
    pub taken_up: Option<TakenUp>,
    /// Workers whose [`WorkerChip::away`] mark the person has seen by opening them: it
    /// shows no more.
    pub away_seen: std::collections::HashSet<String>,
    /// Non-running finished/failed workers the person dismissed from the live worker panel
    /// (their history/logs stay on disk and open via `/agents`).
    pub dismissed_workers: std::collections::HashSet<String>,
    /// When this terminal's session began (ms since the epoch; 0 in tests): a conversation
    /// that started later started here, and nothing of it went on while it was away.
    pub opened_ms: u64,
    /// Agents a CLI's own native multi-agent feature has spawned this turn (Codex's
    /// `spawn_agent`), oldest first. Not [`WorkerChip`]: these are not jev's tracked workers
    /// (no worktree, merge or cost tracking; jev only shows what the CLI reports), so they are
    /// kept and shown apart from `workers`, never merged into it.
    pub sub_agents: Vec<SubAgentChip>,
    /// Process groups left running in the background by turns in this session, pruned when
    /// their processes exit.
    pub background_pgids: Vec<BackgroundProc>,
    /// Number of skipped calls waiting in `/skipped` for this conversation.
    pub skipped_count: usize,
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
    /// The worker the list of workers has selected (the side panel's TEAM, or the team strip):
    /// `←` on an empty box puts the selection there. While a worker opened from the list is
    /// watched it stays set, so Esc comes back to the list.
    pub team_focus: Option<String>,
    /// The plan beside the chat, and where the person is in it.
    pub plan_panel: PlanPanel,
    /// Whether auto-build keeps queuing `Build the plan.` across turns until done or stopped.
    pub plan_auto: bool,
    /// Auto-build turns started so far in this run.
    pub plan_auto_turns: u32,
    /// Consecutive auto-build turns where no step state changed.
    pub plan_auto_stalled: u8,
    /// Completed step count at the previous auto-build check.
    pub plan_auto_last_done: usize,
    /// Step states at the previous auto-build check.
    plan_auto_last_states: Vec<(u32, kael_session::domain::work_plan::StepState)>,
    /// Whether the last turn finished cleanly (answered, not failed or cancelled).
    plan_auto_last_ok: bool,
    /// The worker being watched, if any.
    pub worker_view: Option<WorkerView>,
    /// The `/agents` list, when open; a worker opened from it is watched in its place.
    pub agent_view: Option<crate::views::agent_view::State>,
    /// The question last answered for each worker, so it is not offered again before the worker
    /// takes it away.
    pub agent_answered: HashMap<String, kael_orchestration::domain::worker_pilot::PilotQuestion>,
    /// The worker's question on screen now, and since when: y and n count only a moment later, so
    /// a key meant for what stood there before answers nothing.
    pub asking_worker: Option<WorkerAsks>,
    /// When a worker's question was last answered: a y or n right after it is one press too many,
    /// and no text for the box.
    pub worker_answered: Option<Instant>,
    /// How much of that question the last frame showed.
    pub question_room: QuestionRoom,
    /// When Kael starts workers by itself, for the switch in `/agents`.
    pub team_rule: Option<crate::views::agent_view::TeamRule>,
    /// The last finished turn, how it was routed and the context it filled, for the side panel.
    pub last_turn: Option<crate::render::SummaryFacts>,
    pub last_route: Option<crate::render::RouteFacts>,
    pub context_tokens: Option<u64>,
    /// The panel picked with `/panel` (from the session), the pick the running panel was
    /// started for, the running panel, and why the picked one could not start.
    pub panel_pick: crate::app::panel_mod::PanelPick,
    pub panel_applied: Option<crate::app::panel_mod::PanelPick>,
    pub panel_mod: Option<crate::app::panel_mod::PanelMod>,
    pub panel_missing: Option<String>,
    /// The percent of the context window at which the conversation compacts itself before a
    /// message (`JEV_AUTOCOMPACT`), or `None` when that is off.
    pub compact_at: Option<u8>,
    /// The next message is sent only after the conversation compacts itself.
    pub compacts_next: bool,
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
    /// The product this plan's allowance is shared with (`ChatGPT` for Codex on Plus, Pro and
    /// Business), whose use also moves the meter.
    pub shared: Option<&'static str>,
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
        self.turn_waits_since().or(self.desk_card().map(Asking::shown_at))
    }

    /// When the card that holds up the turn itself appeared. Kael's own questions hold up a
    /// merge, not the turn.
    pub fn turn_waits_since(&self) -> Option<Instant> {
        let approval = self.approval.as_ref().map(Approval::shown_at);
        let question = self.elicitation.as_ref().map(elicitation::Elicitation::shown_at);
        let asking = self.asking.as_ref().map(Asking::shown_at);
        approval.or(question).or(asking).or(self.confirm.as_ref().map(|c| c.shown_at))
    }

    /// Note that this terminal has conversation `key` now (`now_ms`), last saved at
    /// `left_ms`: when it took it up, for [`WorkerChip::away`]. A conversation that started in
    /// this terminal was taken up when it started (its key begins with that time), so none of
    /// its workers were away.
    pub fn take_up(&mut self, key: &str, now_ms: u64, left_ms: Option<u64>) {
        if self.has_taken_up(key) {
            return;
        }
        let started = key.split('-').next().and_then(|ms| ms.parse::<u64>().ok());
        let at_ms = match started {
            Some(ms) if self.opened_ms > 0 && ms >= self.opened_ms => ms,
            _ => now_ms,
        };
        self.taken_up = Some(TakenUp { key: key.to_string(), at_ms, left_ms });
    }

    /// Whether `key` is the conversation already taken up.
    pub fn has_taken_up(&self, key: &str) -> bool {
        self.taken_up.as_ref().is_some_and(|t| t.key == key)
    }

    /// The workers waiting on the person, most pressing first: those with a question (the one
    /// whose rules answer soonest first), then those that ran on or finished while the
    /// conversation was away. The worker being watched is not among them: its view already
    /// shows its question. `ctrl t` opens the first.
    pub fn needs_you(&self) -> Vec<Need<'_>> {
        let watched = self.worker_view.as_ref().map(|v| v.id.as_str());
        let others = || self.workers.iter().filter(move |w| Some(w.id.as_str()) != watched);
        let mut asking: Vec<Need<'_>> = others().filter(|w| w.running).filter_map(|w| w.asks.as_ref().map(|q| Need::Asks(w, q))).collect();
        asking.sort_by_key(|n| match n {
            Need::Asks(_, q) => q.answers_in_ms.unwrap_or(u64::MAX),
            Need::Away(..) => u64::MAX,
        });
        let away = others().filter(|w| !(w.running && w.asks.is_some())).filter_map(|w| w.away.map(|a| Need::Away(w, a)));
        asking.into_iter().chain(away).collect()
    }

    /// Unified count of everything waiting on the person: pending approval/question/form/confirm
    /// cards, workers in [`App::needs_you`], shared-file conflicts, and `/skipped` items.
    pub fn attention_count(&self) -> usize {
        let cards = usize::from(self.approval.is_some())
            + usize::from(self.asking.is_some())
            + usize::from(self.elicitation.is_some())
            + usize::from(self.confirm.is_some());
        cards + self.needs_you().len() + crate::views::team::shared_files(&self.workers).len() + self.skipped_count
    }

    /// Whether `Ctrl-.` currently has a target to jump to.
    pub fn can_jump_needs_you(&self) -> bool {
        let has_card = self.approval.is_some() || self.asking.is_some() || self.elicitation.is_some() || self.confirm.is_some();
        let obscured_card = has_card && (self.command_over_card || self.worker_view.is_some() || self.open_tasks.is_some() || self.agent_view.is_some());
        obscured_card || !self.needs_you().is_empty() || self.skipped_count > 0
    }

    /// Take the workers as read at `now`, noting when each became ready to review. Workers
    /// that are gone or running again are forgotten, so a later change blinks again.
    pub fn set_workers(&mut self, mut workers: Vec<WorkerChip>, now: Instant) {
        workers.retain(|w| w.running || !self.dismissed_workers.contains(&w.id));
        for w in workers.iter_mut().filter(|w| self.away_seen.contains(&w.id)) {
            w.away = None;
        }
        self.ready_since.retain(|id, _| workers.iter().any(|w| &w.id == id && !w.running && !w.collected));
        for w in workers.iter().filter(|w| !w.running && !w.collected) {
            self.ready_since.entry(w.id.clone()).or_insert(now);
        }
        self.agent_answered.retain(|id, _| workers.iter().any(|w| w.id == *id && w.asks.is_some()));
        self.workers = workers;
        if self.team_focus.as_ref().is_some_and(|id| !self.workers.iter().any(|w| &w.id == id)) {
            self.team_focus = None;
        }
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
            command_over_card: false,
            draft: None,
            confirm: None,
            elicitation: None,
            asking: None,
            queue: VecDeque::new(),
            after_stop: VecDeque::new(),
            held_back: Vec::new(),
            checking: false,
            ending: false,
            stopping_all: false,
            stopping: false,
            quit_after_turn: false,
            last_answer: None,
            mode,
            mode_picked: None,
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
            reading: None,
            conversation: None,
            last_session: None,
            providers: Vec::new(),
            orchestrate: false,
            workers: Vec::new(),
            open_tasks: None,
            desk: desk::Desk::default(),
            held_said: None,
            collect_again: None,
            running_said: 0,
            workers_outlive_turns: true,
            stop_workers_asked: None,
            team: None,
            collected: Vec::new(),
            taken_up: None,
            opened_ms: 0,
            away_seen: std::collections::HashSet::new(),
            dismissed_workers: std::collections::HashSet::new(),
            sub_agents: Vec::new(),
            background_pgids: Vec::new(),
            skipped_count: 0,
            ready_since: HashMap::new(),
            vim: vim::enabled_from(kael_shared::infrastructure::env_file::lookup("JEV_VIM").as_deref()).then(Vim::default),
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
            team_focus: None,
            plan_panel: PlanPanel::default(),
            plan_auto: false,
            plan_auto_turns: 0,
            plan_auto_stalled: 0,
            plan_auto_last_done: 0,
            plan_auto_last_states: Vec::new(),
            plan_auto_last_ok: true,
            worker_view: None,
            agent_view: None,
            agent_answered: HashMap::new(),
            asking_worker: None,
            worker_answered: None,
            question_room: QuestionRoom::default(),
            team_rule: None,
            last_turn: None,
            last_route: None,
            context_tokens: None,
            panel_pick: crate::app::panel_mod::PanelPick::default(),
            panel_applied: None,
            panel_mod: None,
            panel_missing: None,
            compact_at: Some(kael_session::domain::context_intelligence::DEFAULT_AT),
            compacts_next: false,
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

    /// Add a collapsible section to the conversation (full-screen layout).
    pub fn show_collapsible(&mut self, summary: &str, body: &str, collapsed: bool) {
        let arrives = if self.motion.is_still() { None } else { Some(Instant::now()) };
        let rows = self.transcript.push_collapsible_at(summary, body, collapsed, arrives);
        if let Some(now) = arrives {
            self.moments.hold(now + crate::render::motion::Motion::stagger(rows) + crate::render::motion::INK_TIME, now);
        }
    }

    /// Something to animate or expire: the loop redraws on its timer only then.
    pub fn needs_ticks(&self) -> bool {
        self.moments.busy()
            || self.working.is_some() || self.notice.is_some() || self.scroll_pending != 0 || self.workers.iter().any(|w| w.running) || self.open_tasks.is_some() || self.worker_view.is_some()
            || !self.background_pgids.is_empty()
            || self.panel_mod.as_ref().is_some_and(crate::app::panel_mod::PanelMod::waiting)
            || self.view.as_ref().is_some_and(|(view, _)| view.0.waiting())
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
