//! One coding turn, end to end: ask Jev what the turn is, pick a model that is really
//! usable, bring that model up to date on what the others did, run it, and if it
//! fails in a way another provider can fix, try the next one.
//!
//! The policy lives elsewhere ([`kael_routing::domain::decide`] picks, [`kael_catalog::domain::model_table`] knows the
//! models, [`kael_session::domain::catch_up`] writes the catch-up, [`kael_providers::application::provider_registry`] knows who is
//! usable). This module only sequences them, so each step stays testable on its own
//! and the `kael` binary is a thin shell that prints what a [`Ui`] is handed.
//!
//! Two hard rules hold on every path:
//! - a provider that is not usable is never started (the choice always goes through
//!   [`routing::decide`] with the live usable set, also after a failure);
//! - a failed attempt never produces an answer: only a successful attempt returns text.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::domain::effort::EffortSetting;
use crate::domain::team_choice::{Grilling, TeamWords};
use kael_changes::application::ports::WorkingTree;
use kael_changes::domain::change_set::ChangeSummary;
use kael_changes::domain::turn_activity::TurnActivity;
use crate::application::guards::Guards;
use kael_approval::application::extension_hooks::Hooks;
use kael_session::domain::session::Sessions;
use kael_approval::domain::mode::Mode;
use kael_orchestration::domain::grilling::GrillMode;
use kael_orchestration::domain::orchestration_gate::Setup;
use kael_providers::application::provider_registry::Runtime;
use kael_judgment::application::judge::Router;
use kael_routing::domain::decide::{Pin, PinOrigin, RoutingState};
use kael_routing::domain::sticky::Sticky;

use kael_backend::BackendFactory;
use kael_session::application::ports::SessionStore;
use kael_shared::application::host::Host;
use super::ports::{GitStatus, McpWriter, TurnLog};

mod accessors;
mod attempt;
mod builder;
mod change_commands;
mod claims;
mod rewind_commands;
mod choose_model;
mod finish_turn;
mod plan_list;
mod plan_orchestration;
mod run_attempt;
mod run_attempts;
mod run_turn;
mod quality;
mod quality_retry;
mod route_note;
mod scout;
mod session_commands;
mod session_naming;
mod beside;
mod settings;
mod trial;
mod uncensored;
pub use accessors::CallBackBlocked;
pub use uncensored::uncensored_blocker;
pub use session_commands::Chat;
pub use session_naming::{Landed, Naming, NoName};
pub use settings::Settings;
pub use trial::{fresh_draw, Coin};
#[cfg(test)]
mod tests;

/// Budget for the catch-up block put in front of a prompt after a provider switch.
const CATCH_UP_TOKENS: usize = 10_000;

type Clock = Box<dyn Fn() -> u64 + Send + Sync>;

/// A function the engine was built with, shared with its copies ([`Engine::beside`]).
type Shared<F> = Arc<F>;
/// Reads what workers of the conversation have now, if anything.
pub type OpenWorkReader = Arc<dyn Fn() -> Option<kael_orchestration::domain::open_tasks::OpenWork> + Send + Sync>;

pub struct Engine {
    mcp_discovery: Shared<crate::application::ports::McpDiscovery>,
    /// The MCP servers the turn in progress names (a refusal naming one fails over).
    named_mcp: Vec<String>,
    pub runtime: Runtime,
    pub sessions: Sessions,
    pub routing: RoutingState,
    /// Privacy policy, routing rules, failover policy and the session's meters.
    pub guards: Guards,
    router: Router,
    pin: Pin,
    pin_origin: PinOrigin,
    /// What routing obeys on the next turn: its message's asks over the session's.
    asked: kael_routing::domain::route_intent::RouteIntent,
    /// What the person asked for the rest of the session ("never use claude"); in memory only.
    session_asks: kael_routing::domain::route_intent::SessionAsks,
    asks_dropped: u32,
    lent: Vec<settings::Lent>,
    picks: u32,
    /// What a copy used for naming the session, for the engine that takes the name.
    naming_spend: Vec<(&'static kael_catalog::domain::model_table::ModelSpec, kael_shared::Usage)>,
    dir: PathBuf,
    enabled: bool,
    backend_factory: Shared<BackendFactory>,
    git_status: Shared<GitStatus>,
    now: Shared<Clock>,
    /// Settings, the state directory and private file writes.
    host: Arc<dyn Host>,
    /// What grant checks ask about the disk.
    path_facts: Arc<dyn kael_approval::domain::grantable::PathFacts>,
    /// The rules the person already saved, and where an "always" answer is saved.
    remembered_rules: Arc<dyn kael_approval::application::ports::RememberedRules>,
    /// Where the privacy audit log is written.
    privacy_audit: Arc<dyn crate::application::ports::PrivacyAudit>,
    /// Where saved sessions are kept.
    session_store: Arc<dyn SessionStore>,
    idle_timeout: Duration,
    /// Show assistant text as it arrives instead of holding it until the attempt succeeds
    /// (the interactive screen: a failed attempt's text is then followed by a note saying it
    /// was cut off, which the failover line already says).
    stream_text: bool,
    turn_log: Option<String>,
    turn_log_writer: Arc<dyn TurnLog>,
    write_mcp: Shared<McpWriter>,
    /// The last (prompt, reply), for Jev's correction question.
    previous: Option<(String, String)>,
    /// Context size the last answering CLI reported.
    last_context_tokens: u64,
    /// What counted turns showed about each prompt cache (per provider, model and backend),
    /// kept between sessions in the state folder; advisory only.
    cache_book: kael_routing::domain::cache_facts::CacheBook,
    /// Each provider's measured characters per token (the prior until a turn measures it).
    ratios: crate::domain::delivered_context::Ratios,
    /// When the attempt in progress started, in ms since 1970 (the gap a cache survived).
    attempt_started_ms: u64,
    /// When the turn in progress was asked, in ms since 1970: saved with the turn, so a
    /// reopened session shows its time and how long it took.
    turn_asked_ms: Option<u64>,
    /// Legacy (routing off) stickiness.
    sticky: Sticky,
    downgrade_after: u32,
    /// `/agents on`: off until asked for, because a planner plus workers costs more
    /// than one model on a small task.
    orchestrate: bool,
    /// The uncensored model picked in `/settings`, for turns that ask for uncensored (see
    /// [`uncensored`]); `None` takes the first one on a host whose key is set.
    uncensored_model: Option<&'static kael_catalog::domain::model_table::ModelSpec>,
    /// Where the delegate tool is; `None` means orchestration cannot attach it.
    orch_setup: Option<Setup>,
    /// The planner the running turn is given back to, to collect its workers' results.
    calling_back: Option<String>,
    /// Plan mode stopped the last turn that collected workers' results.
    held_by_plan: bool,
    /// What earlier messages asked not to use for work that is still open, in routing's words, and
    /// the person took back ([`Engine::lift`]). A message that asks for it anew drops it here.
    lifted: Vec<String>,
    /// The next turns' planners wait for their workers ([`Engine::set_waits_for_workers`]).
    waits_for_workers: bool,
    /// What the person's own words ask about workers, once read ([`Engine::read_prompt_route`]):
    /// the notes that go in front of them (a `/compact` summary) ask for nothing.
    team_words: Option<TeamWords>,
    /// Whether the work the next turn collects is grilled: pieces it starts are too.
    work_grill: Option<GrillMode>,
    /// `/settings grilling`: what to do with work Jev finds risky.
    grilling: Grilling,
    /// Reads the pieces that workers still have, for the model that takes the turn or takes it over.
    open_work: Option<OpenWorkReader>,
    /// Snapshot the working tree around every turn (see [`kael_changes::application::track_turn`]).
    track_changes: bool,
    /// The working tree those snapshots and diffs read; `None` tracks nothing. Set with [`Engine::with_working_tree`].
    working_tree: Option<Arc<dyn WorkingTree>>,
    /// What the last turn that started a model changed; consumed by an undo.
    last_changes: Option<ChangeSummary>,
    /// Every turn of this session that changed files, oldest first: the checkpoints that
    /// `/diff --turn`, `/diff --all` and `/rewind` work on.
    checkpoints: crate::domain::checkpoints::Checkpoints,
    /// What the last rewind took away, until the next turn: what a restore puts back.
    rewound: Option<rewind_commands::Rewound>,
    /// The last undo, until the next turn: what a redo puts back.
    undone: Option<rewind_commands::Undone>,
    /// Images for the next turn (dropped or pasted paths, see [`crate::application::attach`]); sent with
    /// every attempt of that turn, then dropped.
    images: Vec<PathBuf>,
    /// The session's other repositories (a multi-repo session): every turn may read and edit
    /// them besides `dir`, and only providers that can reach them are routed to.
    session_dirs: Vec<PathBuf>,
    /// What [`Engine::extra_dirs`] is for the attempt that starts next, once the turn has looked.
    next_folders: Option<Vec<PathBuf>>,
    /// The folders the project asks for that the person was told of ([`Engine::folder_news`]).
    folders_told: std::collections::BTreeSet<PathBuf>,
    /// The new settings they were told of ([`Engine::settings_news`]).
    settings_told: std::collections::BTreeSet<String>,
    /// What the tools of the turn in progress did (all attempts), to tell its changes from
    /// other processes'.
    turn_activity: TurnActivity,
    /// When the turn in progress started, in ms since 1970: claims other conversations
    /// made since then are left out of its changes.
    turn_started_ms: u64,
    /// Where saved sessions live (the state directory); `None` means nothing is saved.
    persist: Option<PathBuf>,
    /// Where `/privacy` and `/failover` read and save their settings; the state directory
    /// even for a one-shot that keeps no session.
    settings: Option<PathBuf>,
    /// The `git status` the privacy check saw for this attempt's catch-ups, reused when the
    /// catch-up is sent so the text checked is the text that leaves.
    git_snapshot: Option<String>,
    /// The file this session saves to: chosen at its first save, or the one `/resume` took
    /// over. `/new` clears it, so the next save starts another file and the old one stays.
    session_file: Option<PathBuf>,
    /// The session `/compact` made this one of, until this one is saved itself.
    compacted_from: Option<PathBuf>,
    /// How many conversations were opened before this one ([`Engine::chat`]).
    opened: u64,
    /// When this conversation's first attempt began: the number that tells its turn-log rows
    /// from another conversation's. Kept across `/resume` through the saved session's name.
    conversation_ms: Option<u64>,
    /// The revision of the stored session this one was read or last saved at; a save over
    /// a newer revision (another program saved it) goes to a new session instead.
    session_rev: Option<u64>,
    /// What a turn may do without asking (`/mode`, Shift-Tab).
    mode: Mode,
    /// What auto mode skipped in this conversation, and what the person allowed of it since.
    skips: super::skips::Skips,
    /// What it skipped in the turn in progress, all attempts, for the report.
    turn_skipped: Vec<kael_approval::domain::auto_skip::Skipped>,
    /// The providers whose own conversation still says that nobody is there: they hear once that
    /// somebody is again.
    told_alone: Vec<kael_shared::ProviderId>,
    /// Whether the mode is saved with the conversation, as in a session the person sits at. A
    /// one-shot run leaves the one the conversation has.
    saves_mode: bool,
    /// Until a turn runs or the person picks a mode: the conversation was only opened, in a mode
    /// that is not its own, and keeps the saved one.
    only_opened: bool,
    /// The mode saved with the conversation, last read or written.
    saved_mode: Option<Mode>,
    /// The mode is saved with the conversation, or was picked in another program, which did that.
    mode_saved: bool,
    /// The mode file of the workers that a turn of this engine, or one it is a copy of, handed work
    /// out to.
    workers_told: Arc<std::sync::Mutex<Option<std::path::PathBuf>>>,
    /// `/effort`: the reasoning effort passed to CLIs that have the control.
    effort: EffortSetting,
    /// The level the last attempt ran at, which a plain follow-up keeps under `/effort auto`.
    last_effort: Option<kael_backend::Effort>,
    /// `/persistent`: Codex's persistent mode for this session, or `None` to keep what the
    /// backend starts with (`CODEX_PERSISTENT`).
    persistent: Option<bool>,
    /// `/thinking`: whether the models are asked for their reasoning; `None` until someone chooses
    /// (never where the front end has no such setting), which leaves it to each CLI.
    show_thinking: Option<bool>,
    /// Shell commands run on tool calls and turn events ([`kael_approval::application::extension_hooks`]).
    hooks: Arc<Hooks>,
    /// `CODE_ALLOWED_TOOLS`, split into rules: what a turn may do without asking, on every CLI.
    allowed_tools: Vec<String>,
    /// Whether [`kael_approval::domain::auto_guard`] filters tool calls in `auto` mode (`KAEL_AUTO_GUARD`, default on).
    auto_guard: bool,
    /// Checking turns, judging their work and learning from it (see [`quality`]).
    quality: quality::QualityState,
    /// The routing trial (`JEV_TRIAL`), if one is running (see [`trial`]).
    trial: crate::domain::trial::TrialState,
    /// Where the trial's draws come from.
    trial_coin: Shared<trial::Coin>,
    /// The trial facts of the turn in progress, as it started.
    turn_trial: kael_shared::domain::trial::TrialFacts,
    /// Why this turn's latest started attempt went to its model; the report carries it.
    turn_route: Option<kael_shared::domain::route_note::RouteNote>,
    /// The front end running this engine, for the turn log.
    surface: kael_shared::domain::audit::Surface,
    /// Where a running turn hears of settings the person changed meanwhile.
    feed: Option<settings::Feed>,
    /// What the person wrote of the next message, when Kael wrote a part of it ([`Engine::judge_by`]).
    own_words: Option<String>,
    /// What the turn in progress is asked, for what must not go to every provider.
    work: TurnWork,
    /// What the running turn did so far, shared with the copies that answer commands meanwhile.
    so_far: beside::SoFar,
    /// This engine is such a copy: it runs no turn and never saves the conversation.
    copied: bool,
    /// Where plans are kept and how agents reach them; `None` keeps none.
    plans: Option<super::plan_watch::PlanTool>,
    /// The plan as each turn since the checkpoints began found it, with the logged turn it
    /// started at.
    plan_starts: Vec<(usize, Option<kael_session::domain::work_plan::WorkPlan>)>,
}

/// What a request for a summary asks for: its history is no request.
const SUMMARY_WORDS: &str = "Summarise our conversation so far.";

/// What a turn is asked.
#[derive(Clone, Default)]
struct TurnWork {
    /// The person's own words, and a plan's build by its steps.
    text: String,
    /// How [`TurnWork::text`] was judged by itself, when only what Kael wrote around it made the
    /// message security work.
    alone: Option<std::sync::Arc<super::judged::Judged>>,
    /// What the person typed while it ran, as far as a model took it.
    typed: Vec<String>,
}

pub struct SummaryContext<'a> {
    pub engine: &'a mut Engine,
    sessions: Sessions,
    routing: RoutingState,
    sticky: Sticky,
    previous: Option<(String, String)>,
    last_context_tokens: u64,
    last_changes: Option<ChangeSummary>,
    images: Vec<PathBuf>,
    persist: Option<PathBuf>,
    track_changes: bool,
    folders_told: std::collections::BTreeSet<PathBuf>,
    settings_told: std::collections::BTreeSet<String>,
}

impl Drop for SummaryContext<'_> {
    fn drop(&mut self) {
        self.engine.sessions = std::mem::take(&mut self.sessions).with_security_of(&self.engine.sessions);
        self.engine.routing = std::mem::take(&mut self.routing);
        self.engine.sticky = std::mem::take(&mut self.sticky);
        self.engine.previous = self.previous.take();
        self.engine.last_context_tokens = self.last_context_tokens;
        self.engine.last_changes = self.last_changes.take();
        self.engine.images = std::mem::take(&mut self.images);
        self.engine.persist = self.persist.take();
        self.engine.take_back_mode();
        self.engine.track_changes = self.track_changes;
        self.engine.folders_told = std::mem::take(&mut self.folders_told);
        self.engine.settings_told = std::mem::take(&mut self.settings_told);
        self.engine.own_words = None;
    }
}

impl Engine {
    /// Borrow a fresh, read-only CLI context without changing the saved conversation,
    /// even if the summary fails or its future is dropped. Usage is still metered.
    /// `focus` is what the person wants kept.
    pub fn summary_context(&mut self, focus: Option<&str>) -> SummaryContext<'_> {
        self.lend_mode(Mode::Plan);
        self.judge_by(&format!("{SUMMARY_WORDS} {}", focus.unwrap_or_default()));
        let known = Sessions::default().with_security_of(&self.sessions).with_files_of(&self.sessions);
        SummaryContext {
            sessions: std::mem::replace(&mut self.sessions, known),
            routing: std::mem::take(&mut self.routing),
            sticky: std::mem::take(&mut self.sticky),
            previous: self.previous.take(),
            last_context_tokens: std::mem::take(&mut self.last_context_tokens),
            last_changes: self.last_changes.take(),
            images: std::mem::take(&mut self.images),
            persist: self.persist.take(),
            folders_told: self.folders_told.clone(),
            settings_told: self.settings_told.clone(),
            track_changes: std::mem::replace(&mut self.track_changes, false),
            engine: self,
        }
    }

    /// Of the next message, only `words` are the person's: the rest is Kael's own (project notes, a
    /// summary, a command's instructions), and does not by itself keep a provider out of the turn.
    pub fn judge_by(&mut self, words: &str) {
        self.own_words = Some(words.to_string());
    }
}
