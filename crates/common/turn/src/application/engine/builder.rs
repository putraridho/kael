//! Building an [`Engine`]: the real wiring and the `with_*` switches.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::domain::effort::EffortSetting;
use kael_changes::domain::turn_activity::TurnActivity;
use crate::application::guards::Guards;
use kael_approval::application::extension_hooks::Hooks;
use kael_session::domain::session::Sessions;
use kael_approval::domain::mode::Mode;
use kael_orchestration::application::ports::{Checks, QuickChecks};
use crate::domain::outcomes::Outcomes;
use kael_shared::application::deferred::Deferred;
use crate::domain::verify_mode::VerifyMode;
use kael_orchestration::domain::orchestration_gate::Setup;
use kael_approval::domain::permission_rule;
use kael_providers::application::provider_registry::Runtime;
use kael_judgment::application::judge::Router;
use kael_routing::domain::decide::{Pin, PinOrigin, RoutingState};
use kael_routing::domain::sticky::Sticky;
use super::{Clock, Engine};
use kael_backend::BackendFactory;
use crate::application::ports::{Adapters, GitStatus};

impl Engine {
    /// The given backends, git, turn log writer and idle timeout, the real clock, and the turn
    /// log path from `JEV_CODE_LOG`. Routing is on.
    pub fn new(runtime: Runtime, router: Router, dir: PathBuf, adapters: Adapters) -> Self {
        let host = adapters.host;
        let clock = host.clone();
        let mut guards = Guards { home: host.home(), ..Guards::default() };
        guards.set_fundings(runtime.fundings.clone());
        let turn_log = host.env("JEV_CODE_LOG").or_else(|| Some(host.state_dir()?.join("code-turns.jsonl").to_string_lossy().into_owned()));
        let allowed_tools = permission_rule::split_rules(&host.env("CODE_ALLOWED_TOOLS").unwrap_or_default());
        let auto_guard = false;
        let trial = crate::domain::trial::TrialState::from_setting(host.env(crate::domain::trial::SETTING).as_deref());
        Self {
            mcp_discovery: Arc::new(adapters.mcp_discovery),
            named_mcp: Vec::new(),
            runtime,
            sessions: Sessions::new(),
            routing: RoutingState::default(),
            guards,
            router,
            pin: Pin::Auto,
            pin_origin: PinOrigin::User,
            asked: Default::default(),
            session_asks: Default::default(),
            asks_dropped: 0,
            lent: Vec::new(),
            picks: 0,
            naming_spend: Vec::new(),
            hooks: Arc::new(Hooks::none(&dir)),
            dir,
            enabled: true,
            backend_factory: Arc::new(adapters.backend_factory),
            git_status: Arc::new(adapters.git_status),
            now: Arc::new(Box::new(move || clock.now_ms())),
            host,
            path_facts: adapters.path_facts,
            remembered_rules: adapters.remembered_rules,
            privacy_audit: adapters.privacy_audit,
            session_store: adapters.sessions,
            idle_timeout: adapters.idle_timeout,
            stream_text: false,
            turn_log,
            turn_log_writer: adapters.turn_log,
            write_mcp: Arc::new(adapters.write_mcp),
            previous: None,
            last_context_tokens: 0,
            cache_book: Default::default(),
            ratios: Default::default(),
            attempt_started_ms: 0,
            turn_asked_ms: None,
            sticky: Sticky::default(),
            downgrade_after: 2,
            orchestrate: false,
            uncensored_model: None,
            orch_setup: None,
            calling_back: None,
            held_by_plan: false,
            waits_for_workers: false,
            lifted: Vec::new(),
            team_words: None,
            work_grill: None,
            grilling: Default::default(),
            open_work: None,
            track_changes: true,
            working_tree: None,
            last_changes: None,
            checkpoints: Default::default(),
            rewound: None,
            undone: None,
            images: Vec::new(),
            session_dirs: Vec::new(),
            next_folders: None,
            folders_told: Default::default(),
            settings_told: Default::default(),
            turn_activity: TurnActivity::default(),
            turn_started_ms: 0,
            persist: None,
            settings: None,
            git_snapshot: None,
            kept_from_own: None,
            session_file: None,
            compacted_from: None,
            opened: 0,
            conversation_ms: None,
            session_rev: None,
            mode: Mode::default(),
            skips: Default::default(),
            turn_skipped: Vec::new(),
            told_alone: Vec::new(),
            saves_mode: false,
            only_opened: false,
            saved_mode: None,
            effort: EffortSetting::default(),
            last_effort: None,
            persistent: None,
            show_thinking: Some(true),
            allowed_tools,
            auto_guard,
            quality: super::quality::QualityState::default(),
            trial,
            trial_coin: Arc::new(Box::new(super::trial::fresh_draw)),
            turn_trial: Default::default(),
            turn_route: None,
            own_words: None,
            work: Default::default(),
            surface: Default::default(),
            feed: None,
            so_far: Default::default(),
            copied: false,
            plans: None,
            plan_starts: Vec::new(),
        }
    }

    /// The front end running this engine (the editor agent says so; the terminal one is the default).
    pub fn with_surface(mut self, surface: kael_shared::domain::audit::Surface) -> Self {
        self.surface = surface;
        self
    }

    /// Keep a summary of what each turn changed, for `/diff` and `/undo` (on by default;
    /// it costs two `git` runs per turn and does nothing outside a repository).
    pub fn with_track_changes(mut self, on: bool) -> Self {
        self.track_changes = on;
        self
    }

    /// Save the session after every turn under `state_dir/sessions/` so it can be resumed
    /// after a restart. `None` (the default of the library) saves nothing; the binary
    /// passes the host's state directory.
    pub fn with_persistence(self, state_dir: Option<PathBuf>) -> Self {
        let settings = state_dir.clone();
        self.with_persistence_and_settings(state_dir, settings.as_deref())
    }

    /// Save sessions in `persist` (or not at all), but read the router's settings (privacy,
    /// failover, routing rules) from `settings`: a one-shot keeps no session yet still obeys
    /// them.
    pub fn with_persistence_and_settings(mut self, persist: Option<PathBuf>, settings: Option<&std::path::Path>) -> Self {
        self.guards = Guards::load(&*self.host, self.privacy_audit.clone(), settings, &self.dir);
        self.guards.set_fundings(self.runtime.fundings.clone());
        self.persist = persist;
        self.settings = settings.map(Path::to_path_buf);
        if let Some(val) = settings.and_then(|dir| self.host.read_text(&dir.join("auto-guard")).ok()) {
            match val.trim() {
                "on" => self.auto_guard = true,
                "off" => self.auto_guard = false,
                _ => {}
            }
        }
        self.cache_book = crate::application::cache_store::load(
            &*self.host,
            settings,
            self.host.now_ms());
        self
    }

    /// Show assistant text the moment it arrives (see the field).
    pub fn with_streaming(mut self) -> Self {
        self.stream_text = true;
        self
    }

    /// Start in this mode (`--mode`, else the last session's, else edit).
    pub fn with_mode(mut self, mode: Mode) -> Self {
        self.mode = mode;
        self
    }

    /// Save the mode with the conversation (see [`Engine::chat_mode`]).
    pub fn with_saved_mode(mut self) -> Self {
        self.saves_mode = true;
        self
    }

    /// Start with orchestration on or off (the last session's `/agents on|off`, else on in a session).
    pub fn with_orchestrate(mut self, on: bool) -> Self {
        self.orchestrate = on;
        self
    }

    /// Check each turn's changes by `mode` (the last session's `/verify`, else auto), running the
    /// check with `checks` and finding the cheap one with `quick`. Without `checks` nothing
    /// is verified.
    pub fn with_verify(mut self, mode: VerifyMode, checks: Option<Arc<dyn Checks>>, quick: Option<Arc<dyn QuickChecks>>) -> Self {
        self.quality.verify = mode;
        self.quality.checks = checks;
        self.quality.quick = quick;
        self
    }

    /// Whether a check the turn already ran and passed after its last change is taken
    /// instead of running it again (the binary reads `JEV_VERIFY_REUSE`).
    pub fn with_verify_reuse(mut self, on: bool) -> Self {
        self.quality.reuse_turn_check = on;
        self
    }

    /// What past turns came to (from the audit log), and whether accepted outcomes may
    /// reorder equal-tier models (the binary reads `JEV_LEARNED_ROUTING`).
    pub fn with_outcomes(self, outcomes: Outcomes, learn: bool) -> Self {
        self.with_past(Deferred::ready(outcomes.into()), learn)
    }

    /// [`Engine::with_outcomes`] for outcomes still being worked out (reading a long audit
    /// log on another thread): `make` is called, and waited for, by the first turn that
    /// routes or records an outcome, so start-up does not wait for it.
    pub fn with_outcomes_later(self, make: impl FnOnce() -> Outcomes + Send + 'static, learn: bool) -> Self {
        self.with_past(Deferred::later(move || make().into()), learn)
    }

    fn with_past(mut self, past: Deferred<super::quality::Learned>, learn: bool) -> Self {
        self.quality.past = past;
        self.quality.learn = learn;
        self
    }

    /// Where the `delegate_mcp` binary and the MCP config directory are.
    pub fn with_orch_setup(mut self, setup: Option<Setup>) -> Self {
        self.orch_setup = setup;
        self
    }

    pub fn with_backend_factory(mut self, f: BackendFactory) -> Self {
        self.backend_factory = Arc::new(f);
        self
    }

    pub fn with_git_status(mut self, f: GitStatus) -> Self {
        self.git_status = Arc::new(f);
        self
    }

    pub fn with_clock(mut self, f: Clock) -> Self {
        self.now = Arc::new(f);
        self
    }

    /// The rules allowed without asking, in place of `CODE_ALLOWED_TOOLS`.
    pub fn with_allowed_tools(mut self, list: &str) -> Self {
        self.allowed_tools = permission_rule::split_rules(list);
        self
    }

    /// Whether `auto` mode runs [`kael_approval::domain::auto_guard`] checks (default off, toggled by `/guard on|off`).
    pub fn with_auto_guard(mut self, on: bool) -> Self {
        self.auto_guard = on;
        self
    }

    pub fn with_idle_timeout(mut self, d: Duration) -> Self {
        self.idle_timeout = d;
        self
    }

    pub fn with_turn_log(mut self, path: Option<String>) -> Self {
        self.turn_log = path;
        self
    }

    pub fn with_enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// Easier turns before the legacy path steps back down a tier.
    pub fn with_downgrade_after(mut self, n: u32) -> Self {
        self.downgrade_after = n;
        self
    }
}
