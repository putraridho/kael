//! The session: what each typed command does, and how one turn runs. The binary reads
//! lines (from the line editor or a pipe) and hands them to [`Repl::handle`]; everything
//! that follows is here, over an [`Engine`] and a [`Console`], so it is tested with fake
//! backends instead of a terminal.
//!
//! The command dispatch is in `handle.rs`, one turn in `turn.rs`, the Ctrl-C race in
//! `turn_race.rs`; the commands that read or change the setup are in `commands.rs`,
//! `saved_session.rs` and `undo.rs`.

use kael_turn::infrastructure::presence;
use crate::console::terminal_ui::Console;
use crate::repl::{library_cmds, mcp_cmds};
use kael_shared::infrastructure::jsonl_log as log;
use crate::render as uifmt;
use crate::render::Style;
use kael_turn::application::engine::Engine;
use kael_session::domain::session_log::SessionLog;

mod commands;
mod handle;
pub use handle::sessionless;
pub(crate) use handle::IN_A_TURN;
mod asked_name;
pub(crate) mod own_chats;
mod saved_session;
mod shared_session;
mod turn;
mod undo;
pub mod pager;
pub mod turn_race;
#[cfg(any(test, feature = "testing"))]
pub mod tests;

use turn_race::Interrupt;

/// Answers a yes/no question through the terminal.
pub trait Confirm: Send {
    fn confirm(&mut self, question: &str) -> bool;
}

/// What the loop does after a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Quit,
    /// Exit at once (a second Ctrl-C during a stopping turn).
    Aborted,
}

/// The terminal-facing parts one command may need.
pub struct Io<'a> {
    pub interrupt: &'a mut dyn Interrupt,
    /// Present only in an interactive session; without it `/undo` refuses.
    pub confirm: Option<&'a mut dyn Confirm>,
}

/// What was set when a copy ([`Repl::beside`]) was made.
pub struct Before {
    pub settings: kael_turn::application::engine::Settings,
    library: crate::repl::library_cmds::LibraryState,
    panel: crate::app::panel_mod::PanelPick,
    name: Option<kael_session::domain::session_name::SessionName>,
    mode_before_chat: Option<kael_approval::domain::mode::Mode>,
    project_servers: mcp_cmds::ProjectServersSeen,
}

pub struct Repl {
    pub engine: Engine,
    pub console: Console,
    pub home: Option<String>,
    /// Whether stdout is a terminal, which decides if long output may go through a pager.
    pub paging: bool,
    pub last_summary: Option<uifmt::SummaryFacts>,
    /// The turns of this session, for `/cost`, `/export` and `/copy`.
    pub log: SessionLog,
    /// Notes that go with the next message: `!command` output, a `/compact` summary.
    pub carry: Vec<String>,
    /// Where scratch files go (`/edit`); the temp folder when `None`.
    pub state_dir: Option<std::path::PathBuf>,
    /// The last `/sessions` listing, which its numbers refer to.
    pub library: library_cmds::LibraryState,
    /// Each provider's plan window as read before the running turn, so the turn's own share
    /// of it can be told (`+2% of codex 5h`).
    pub plan_before: Vec<(kael_backend::ProviderId, f64)>,
    /// The side panel picked with `/panel` (kept in the state folder).
    pub panel: crate::app::panel_mod::PanelPick,
    /// The mode before Plan mode, which building the plan goes back to.
    pub(super) before_plan: Option<kael_approval::domain::mode::Mode>,
    naming_due: bool,
    /// The person asked for a new name (`/rename` alone), which a copy sees to.
    rename_asked: bool,
    /// Whether `--mode` set the mode of this session, whatever conversation it opens.
    pub(in crate::repl) mode_by_flag: bool,
    /// The mode to go back to for the next conversation, while one was reopened in its own.
    pub(in crate::repl) mode_before_chat: Option<kael_approval::domain::mode::Mode>,
    /// What the person was told and shown of the project's MCP servers.
    pub(in crate::repl) project_servers: mcp_cmds::ProjectServersSeen,
    /// What of that had been shown when this copy was made ([`Repl::beside`]).
    shown_before: std::collections::BTreeSet<String>,
    /// True when running non-interactively via `-p` (`one_shot`).
    pub(in crate::repl) one_shot: bool,
    /// An AI started this Kael in its own turn: what is typed is not the person's yes
    /// ([`Command::gives_a_yes`]).
    ///
    /// [`Command::gives_a_yes`]: crate::command::Command::gives_a_yes
    pub(in crate::repl) in_a_turn: bool,
}

impl Repl {
    pub fn new(engine: Engine, console: Console, home: Option<String>, paging: bool) -> Self {
        Self { engine, console, home, paging, last_summary: None, log: SessionLog::default(), carry: Vec::new(), state_dir: None, library: Default::default(), plan_before: Vec::new(), panel: Default::default(), before_plan: None, naming_due: false, rename_asked: false, mode_by_flag: false, mode_before_chat: None, project_servers: Default::default(), shown_before: Default::default(), one_shot: false, in_a_turn: false }
    }

    pub fn with_in_a_turn(mut self, in_a_turn: bool) -> Self {
        self.in_a_turn = in_a_turn;
        self
    }

    /// A copy that runs commands while this session runs a turn ([`Engine::beside`]): it shows
    /// what the session holds, changes settings, and sends no prompt itself.
    pub fn beside(&self) -> Self {
        Self {
            engine: self.engine.beside(),
            console: self.console.beside(),
            home: self.home.clone(),
            paging: self.paging,
            last_summary: self.last_summary.clone(),
            log: self.log.clone(),
            carry: Vec::new(),
            state_dir: self.state_dir.clone(),
            library: self.library.clone(),
            plan_before: Vec::new(),
            panel: self.panel.clone(),
            before_plan: self.before_plan,
            naming_due: false,
            rename_asked: false,
            mode_by_flag: self.mode_by_flag,
            mode_before_chat: self.mode_before_chat,
            project_servers: self.project_servers.clone(),
            shown_before: self.project_servers.shown.clone(),
            one_shot: self.one_shot,
            in_a_turn: self.in_a_turn,
        }
    }

    /// Take in what the person set on a copy ([`Repl::beside`]) that began with `before`.
    /// What the session itself set meanwhile (`/panel team`, run while a copy stood by) stays.
    pub fn take_in(&mut self, before: &Before, copy: Self) {
        self.mode_by_flag = copy.mode_by_flag;
        if copy.mode_before_chat != before.mode_before_chat {
            self.mode_before_chat = copy.mode_before_chat;
        }
        let renamed = copy.engine.sessions.full_name() != before.name.as_ref();
        self.engine.take_settings(&before.settings, copy.engine.settings());
        if renamed {
            let saved = self.engine.save_name();
            self.said_if_failed(saved, "the name");
        }
        self.engine.runtime.take_probe(&copy.engine.runtime);
        self.carry.extend(copy.carry);
        if copy.library != before.library {
            self.library = copy.library;
        }
        if copy.panel != before.panel {
            self.panel = copy.panel;
        }
        self.project_servers.take_in(&before.project_servers, copy.project_servers);
    }

    /// What is set now, for [`Repl::take_in`].
    pub fn before(&self) -> Before {
        Before { settings: self.engine.settings(), library: self.library.clone(), panel: self.panel.clone(), name: self.engine.sessions.full_name().cloned(), mode_before_chat: self.mode_before_chat, project_servers: self.project_servers.clone() }
    }

    /// Take in what a command that only shows something found out on a copy: the providers it
    /// asked, what goes with the next message, and what the same line again says yes to.
    pub fn take_shown(&mut self, copy: Self) {
        let shown = &copy.project_servers.shown;
        self.project_servers.shown.retain(|mark| shown.contains(mark) || !copy.shown_before.contains(mark));
        self.project_servers.shown.extend(shown.difference(&copy.shown_before).cloned());
        self.engine.runtime.take_probe(&copy.engine.runtime);
        self.carry.extend(copy.carry);
    }

    /// Drop what goes with the next message: it belongs to another conversation.
    pub fn forget_notes(&mut self) {
        self.carry.clear();
    }

    /// Hand `line` to the session, for a copy sends no prompt: `true` when this is one.
    pub(in crate::repl) fn hands_over(&self, line: &str) -> bool {
        if !self.console.is_beside() {
            return false;
        }
        if let Some(front) = self.console.front() {
            front.send(crate::console::front::FrontMsg::Submit(line.to_string()));
        }
        true
    }

    /// Keep the mode the person just chose for the next session. Only their choices come
    /// here: the read-only mode `/review` and `/compact` borrow for one turn is not kept.
    pub fn remember_mode(&self) {
        if let Some(dir) = &self.state_dir {
            self.said_if_failed(kael_approval::application::mode_store::save(&kael_shared::infrastructure::system_host::SystemHost, dir, self.engine.mode()), "the mode");
        }
    }

    /// Keep a preference the person just chose in the state folder.
    pub(in crate::repl) fn remember_pref(&self, what: &str, save: impl FnOnce(&std::path::Path) -> std::io::Result<()>) {
        if let Some(dir) = &self.state_dir {
            self.said_if_failed(save(dir), what);
        }
    }

    /// Keep an on/off setting the person just chose (`/agents`, `/provider`).
    pub(in crate::repl) fn remember_flag(&self, flag: crate::app::preferences::Flag, on: bool, what: &str) {
        self.remember_pref(what, |dir| crate::app::preferences::save_flag(dir, flag, on));
    }

    fn said_if_failed(&self, saved: std::io::Result<()>, what: &str) {
        if let Err(e) = saved {
            self.console.err(&format!("  could not keep {what} for the next session: {e}"));
        }
    }

    /// The person picked a mode: it is no longer the flag's, nor borrowed from a conversation.
    pub(in crate::repl) fn mode_picked(&mut self) {
        (self.mode_by_flag, self.mode_before_chat) = (false, None);
        let (Some(dir), Some(key)) = (&self.state_dir, self.engine.session_path()) else { return };
        if presence::open_elsewhere(dir, key, &presence::open_alive).is_empty() {
            self.engine.claim_workers();
        }
    }

    /// `--mode` was given: a conversation opened in this session does not bring its own mode.
    pub fn with_mode_by_flag(mut self, given: bool) -> Self {
        self.mode_by_flag = given;
        self
    }

    /// Keep scratch files (the message `/edit` composes) in the state folder.
    pub fn with_state_dir(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.panel.name = dir.as_deref().and_then(crate::app::preferences::load_panel);
        self.console.note_steps_in(dir.clone());
        self.state_dir = dir;
        self
    }

    /// Where the worker registry and scratch files live.
    pub fn state_dir(&self) -> Option<&std::path::Path> {
        self.state_dir.as_deref()
    }

    /// The session's turns so far.
    pub fn log(&self) -> &SessionLog {
        &self.log
    }

    pub fn now(&self) -> u64 {
        log::now_ms()
    }

    /// `/agents` as text: this conversation's workers, its earlier work and the switch.
    fn agents_text(&self, style: Style) -> String {
        let conversation = self.engine.conversation_key();
        let dir = self.engine.dir();
        let (workers, _) = crate::app::frontend_loop::status::worker_chips(self.state_dir.as_deref(), dir, conversation.as_deref(), None, None);
        let earlier = crate::app::frontend_loop::agents::earlier(dir, conversation.as_deref());
        crate::views::agent_view::agents_text(&workers, &earlier, self.engine.orchestrate(), self.console.width(), style)
    }

    /// When this session starts workers by itself.
    pub(crate) fn team_rule(&self) -> crate::views::agent_view::TeamRule {
        use kael_catalog::domain::model_table::{models, Tier};
        let gate = self.engine.gate();
        let usable = self.engine.runtime.usable(self.now());
        let planner = models().iter().find(|m| m.tier == Tier::Top && usable.contains(m)).map(|m| m.id.to_string());
        crate::views::agent_view::TeamRule { cutoff: gate.cutoff, top_only: gate.require_top, planner }
    }

    /// `/agents <worker>` as text: the worker's logged steps.
    fn worker_text(&self, name: &str, style: Style) -> String {
        let Some(state) = log::state_dir() else { return "no state directory: workers keep no log".to_string() };
        let id = self.worker_called(name);
        if !self.is_conversation_worker(&id) {
            return format!("no worker {name} in this conversation: /agents lists its workers");
        }
        let steps = kael_orchestration::infrastructure::worker_file::worker_steps(&state, &id);
        crate::views::frontend_view::worker_log_text(name, &steps, self.console.width(), style)
    }

    /// The id of the newest worker whose short name (`w1`) `name` is, an open one before one whose
    /// work is merged or gone; else `name` itself.
    fn worker_called(&self, name: &str) -> String {
        let is_it = |id: &str| id != name && kael_orchestration::domain::worker::short_name(id) == name;
        let open = self.stored_workers().into_iter().filter(|w| is_it(&w.id)).max_by_key(|w| w.created_ms).map(|w| w.id);
        open.or_else(|| self.logged_workers().into_iter().rev().find(|id| is_it(id))).unwrap_or_else(|| name.to_string())
    }

    /// Whether worker `id` is this conversation's: open on record, or in the orchestration log.
    fn is_conversation_worker(&self, id: &str) -> bool {
        self.stored_workers().iter().any(|w| w.id == id) || self.logged_workers().iter().any(|logged| logged == id)
    }

    /// This conversation's workers in the orchestration log, newest last.
    fn logged_workers(&self) -> Vec<String> {
        let Some(conversation) = self.engine.conversation_key() else { return Vec::new() };
        let Some(path) = log::path_from_env("JEV_DELEGATE_LOG", "orchestration.jsonl") else { return Vec::new() };
        let logged = kael_orchestration::infrastructure::delegation_log::recent_delegations(std::path::Path::new(&path), self.engine.dir(), 200);
        logged.into_iter().filter(|d| d.conversation.as_deref() == Some(conversation.as_str())).filter_map(|d| d.worker_id).collect()
    }

    /// This conversation's open workers in this project, oldest first.
    fn open_workers(&self) -> Vec<kael_orchestration::infrastructure::worker_file::OpenWorker> {
        let (Some(state), Some(conversation)) = (log::state_dir(), self.engine.conversation_key()) else { return Vec::new() };
        kael_orchestration::infrastructure::worker_file::open_workers(&state, self.engine.dir(), &conversation)
    }

    /// This conversation's worker records on disk: none without a state directory or before
    /// its first turn. Workers that other conversations started, in this terminal or
    /// another, are not listed.
    fn stored_workers(&self) -> Vec<kael_orchestration::infrastructure::worker_file::StoredWorker> {
        let Some(conversation) = self.engine.conversation_key() else { return Vec::new() };
        log::state_dir().map(|d| kael_orchestration::infrastructure::worker_file::stored_workers(&d, &conversation)).unwrap_or_default()
    }

    pub fn out_style(&self) -> Style {
        self.console.out_style()
    }

    /// Print command output, followed by a blank line. A sheet (it opens under the bright
    /// `━━ TITLE ──` rule) goes to [`Console::sheet`], so the full screen shows it over the
    /// chat until Esc closes it.
    ///
    /// [`Console::sheet`]: crate::console::terminal_ui::Console::sheet
    /// Offer `picker` (the full screen opens it to choose from); anywhere else print `text`,
    /// its sheet, as [`Repl::page_out`] does.
    pub fn pick_out(&self, picker: crate::render::picker::Picker, text: &str) {
        if !self.console.pick(picker, text) {
            self.page_out(text);
        }
    }

    pub fn page_out(&self, text: &str) {
        for shown in crate::console::terminal_ui::shown::Shown::page(text) {
            self.console.show(shown);
        }
    }

}
