//! What the router has learned about providers while it runs (who is logged in, who
//! hit a limit, which models were refused), kept in [`Runtime`].
//!
//! The struct and its constructors live here; its behaviour is split by concern into
//! child modules, so the fields stay private to this subtree: [`probing`] (start, refresh,
//! late probe answers), [`usable`] (what routing may pick, cooldowns), [`react`] (what a
//! failed attempt teaches), [`plan`] (plan utilization, prepaid balances) and [`render`]
//! (the `/providers` text). The pure rules are in `providers/domain`
//! ([`usability`](crate::domain::usability), [`login_hints`](crate::domain::login_hints)).

mod health;
mod readiness;
mod plan;
mod copy;
pub mod disk_watch;
mod probing;
mod react;
mod render;
mod switching;
#[cfg(test)]
mod tests;
mod usable;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use kael_backend::{PlanUsage, ProviderId};
use kael_catalog::domain::model_table::{Allowances, Overrides};
use crate::application::ports::ProviderHost;
use crate::domain::window_book::WindowBook;
use crate::domain::availability::Availability;
use crate::domain::breaker::Breakers;
use crate::domain::credit::CreditReading;
use crate::domain::funding::Fundings;
use crate::domain::readiness::{Readiness, ReadinessKey};
use crate::domain::reset_time::cooldowns::Cooldowns;
use disk_watch::DiskWatch;
pub use switching::Switched;

/// What the router knows about providers right now. Availability comes from probes;
/// cooldowns persist across runs; unusable models and plan utilization live only for
/// this run.
#[derive(Debug)]
pub struct Runtime {
    pub avail: Vec<Availability>,
    pub cooldowns: Cooldowns,
    pub allow: Allowances,
    /// How each provider's CLI is funded, read from its configuration at start and at every
    /// refresh. The catalog's billing label is trusted only where this says the native login.
    pub fundings: Fundings,
    pub overrides: Overrides,
    /// Where cooldowns are saved; `None` when there is no state directory.
    pub cooldown_path: Option<PathBuf>,
    /// The last copy of the cooldown file read, so limits other processes saved
    /// (`kael`, `delegate_mcp`) are seen without a restart. Behind a mutex because
    /// [`Runtime::usable`] only has `&self`.
    disk: Mutex<DiskWatch>,
    /// Models a provider refused at run time (e.g. not entitled), so they are not retried.
    pub unusable_models: HashSet<(ProviderId, String)>,
    /// The latest plan utilization each provider reported.
    pub plan: HashMap<ProviderId, PlanUsage>,
    /// Where `plan` is saved after every new reading; `None` in tests and without a state dir.
    plan_path: Option<PathBuf>,
    /// Fixture runtimes use supplied account observations without reading live accounts.
    refresh_accounts: bool,
    /// Remaining prepaid balances (DeepSeek, Oathbreaker, NanoGPT) and when each was read,
    /// filled in by balance fetches (they are pay per token, so a balance is what "credit left"
    /// means there, not a plan percentage). An account that cannot pay is left out of routing
    /// (see [`plan`]).
    balances: std::sync::Arc<Mutex<HashMap<ProviderId, CreditReading>>>,
    /// Codex's quota, filled in by a background `codex app-server` fetch when rollouts lack one.
    codex_plan: plan::PlanSlot,
    /// When the Codex reading in `plan` was taken (unix milliseconds; 0 for a saved one).
    codex_noted_ms: u64,
    /// Gemini's quota, filled in by a background fetch (see [`plan`]).
    gemini_plan: plan::PlanSlot,
    /// Whether Antigravity's third-party (`3p-*`) quota bucket is exhausted (0% remaining).
    gemini_third_party_exhausted: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// False while `avail` still comes from a stale probe cache hit and live refresh has not
    /// yet confirmed Gemini's status, preventing `agy -p /usage` from running on cached hits.
    gemini_live_confirmed: bool,
    /// Providers that failed in a way another provider can cover and that is not a usage
    /// limit, with why. Session-only and kept out of the persisted cooldowns on purpose:
    /// a login problem or an unusable directory is not a limit, and an hour-long cooldown
    /// would only outlast a re-login. See [`BlockReason`] for what clears each.
    pub blocked: HashMap<ProviderId, BlockReason>,
    /// Providers paused after failing again and again, saved across runs (see [`crate::domain::breaker`]).
    /// Read at start: another process's later pauses are seen at the next start, not mid-session.
    breakers: Breakers,
    /// Transient in-memory cooldowns for brief connectivity blips (`ErrorKind::Network`),
    /// never persisted to `provider-health.json` or `cooldowns.json`.
    network_cooldowns: HashMap<ProviderId, health::NetworkCooldown>,
    /// Where `breakers` are saved; `None` when there is no state directory.
    breaker_path: Option<PathBuf>,
    /// What each rung of the readiness ladder showed, saved across runs (see [`crate::domain::readiness`]).
    readiness: Readiness,
    /// Where `readiness` is saved; `None` until a project is attached, and without a state directory.
    readiness_path: Option<PathBuf>,
    /// The project folder the session works in, once attached ([`Runtime::attach_project`]).
    project_dir: Option<PathBuf>,
    /// What each provider's saved verdicts depend on right now (its CLI, backend and account).
    keys: HashMap<ProviderId, ReadinessKey>,
    /// Each provider's project part of that key (the folder and its trust).
    project_keys: HashMap<ProviderId, String>,
    /// When the availability was last probed (epoch ms): the time of the install and login evidence.
    probed_ms: u64,
    /// When a turn here last met a limit of OpenCode's Go plan (epoch ms; 0 for never).
    go_limited_ms: u64,
    /// Context windows the machine's own backends reported, read at start; they replace the
    /// catalog's fixed sizes in [`Runtime::usable`].
    windows: WindowBook,
    /// The background retry of probes that timed out at startup, until
    /// [`Runtime::absorb_late`] has folded its answers into `avail`.
    late: Option<LateProbes>,
    /// The providers the person turned off, as last read from `switches_path`.
    switch_watch: Mutex<switching::SwitchWatch>,
    /// Where the switches are saved; `None` in tests and without a state directory.
    switches_path: Option<PathBuf>,
    /// The models the person turned off, as last read from `model_switches_path`.
    model_switch_watch: Mutex<switching::ModelSwitchWatch>,
    /// Where the model switches are saved; `None` in tests and without a state directory.
    model_switches_path: Option<PathBuf>,
    /// The machine: probes, probe cache, saved plan readings, Codex's plan, prepaid balances.
    host: Arc<dyn ProviderHost>,
}

/// Answers from the background retry, and what to tell the user about the ones applied.
struct LateProbes {
    answers: tokio::sync::mpsc::UnboundedReceiver<Availability>,
    /// What an answer may change: only a provider still Unknown (the slow-probe retry), or
    /// any provider whose answer differs from the cached one the start used.
    merge: LateMerge,
    /// Called from `absorb_late`, only for a provider that really became Ready.
    on_ready: Box<dyn Fn(&Availability) + Send + Sync>,
}

/// How a background answer is folded into the availability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LateMerge {
    /// [`availability::merge_late`].
    FillUnknown,
    /// [`availability::merge_refresh`].
    Refresh,
}

/// The cache a start may read, and keep up to date.
#[derive(Debug, Clone)]
pub struct ProbeCache {
    pub path: PathBuf,
    pub fingerprint: u64,
}

impl fmt::Debug for LateProbes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LateProbes")
    }
}

/// Why a provider is skipped for the rest of the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockReason {
    /// The login failed. `/providers refresh` clears it once the probe sees a login.
    Auth,
    /// The CLI refuses to run in this directory (Codex outside a git repo, Gemini in an
    /// untrusted workspace). Probing cannot change that, so only `/new` or another
    /// project directory (a new session) clears it.
    UnusableHere,
    /// The service no longer accepts this CLI at all (Gemini CLI migrated to Antigravity).
    /// Neither a probe nor `/new` can change that; only an updated or replaced CLI, so it
    /// lasts the session.
    Unsupported,
}

impl Runtime {
    /// The one place a `Runtime` is assembled, so `start` and the tests share it.
    fn build(
        avail: Vec<Availability>,
        cooldowns: Cooldowns,
        allow: Allowances,
        overrides: Overrides,
        cooldown_path: Option<PathBuf>,
        host: Arc<dyn ProviderHost>,
    ) -> Self {
        Self {
            avail,
            cooldowns,
            allow,
            fundings: host.fundings(),
            overrides,
            cooldown_path,
            disk: Mutex::new(DiskWatch::default()),
            unusable_models: HashSet::new(),
            plan: HashMap::new(),
            plan_path: None,
            refresh_accounts: true,
            balances: std::sync::Arc::default(),
            codex_plan: Default::default(),
            codex_noted_ms: 0,
            gemini_plan: Default::default(),
            gemini_third_party_exhausted: std::sync::Arc::default(),
            gemini_live_confirmed: true,
            blocked: HashMap::new(),
            breakers: Breakers::default(),
            network_cooldowns: HashMap::new(),
            breaker_path: None,
            readiness: Readiness::default(),
            readiness_path: None,
            project_dir: None,
            keys: HashMap::new(),
            project_keys: HashMap::new(),
            probed_ms: host.now_ms(),
            go_limited_ms: 0,
            windows: WindowBook::default(),
            late: None,
            switch_watch: Mutex::default(),
            switches_path: None,
            model_switch_watch: Mutex::default(),
            model_switches_path: None,
            host,
        }
    }

    #[cfg(any(test, feature = "testing"))]
    pub fn for_tests(avail: Vec<Availability>) -> Self {
        let allow = crate::domain::usability::allowances_for(&avail);
        let mut runtime = Self::build(avail, Cooldowns::default(), allow, Overrides::default(), None, Arc::new(crate::infrastructure::probe_facts::SystemProbes));
        runtime.fundings = Fundings::default();
        runtime.refresh_accounts = false;
        runtime
    }
}
