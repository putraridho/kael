//! Desktop-app composition for [`Engine`]: probes providers, attaches the workspace
//! directory and builds a session-capable, interactive [`Engine`] for Flashboard.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use kael_approval::application::extension_hooks::Hooks;
use kael_approval::application::extensions::Places;
use kael_approval::domain::mode::Mode;
use kael_catalog::domain::model_table;
use kael_changes::infrastructure::git_tree::GitWorkingTree;
use kael_judgment::application::judge::Router;
use kael_judgment::domain::thresholds::CODE_STRONG_THRESHOLD;
use kael_judgment::infrastructure::typesafe_http::TypeSafe;
use kael_orchestration::domain::orchestration_gate::{self, Setup};
use kael_orchestration::infrastructure::worker_check::ProjectChecks;
use kael_providers::application::provider_registry::{ProbeCache, Runtime};
use kael_providers::domain::availability::State as ProviderState;
use kael_providers::infrastructure::backend_factory::run_backends_with_questions;
use kael_providers::infrastructure::probe_cache as probecache;
use kael_providers::infrastructure::probe_facts::SystemProbes;
use kael_routing::domain::decide::Pin;
use kael_shared::infrastructure::env_file as envfile;
use kael_shared::infrastructure::jsonl_log as log;
use kael_shared::ProviderId;

use crate::application::engine::Engine;
use crate::domain::outcomes::Outcomes;
use crate::domain::verify_mode::VerifyMode;
use crate::infrastructure::{audit, engine_adapters};

const VERIFY_TIMEOUT: Duration = Duration::from_secs(300);

/// Result of assembling a desktop [`Engine`].
pub struct DesktopEngine {
    /// The configured engine ready to run turns in `dir`.
    pub engine: Engine,
    /// Whether `JEV_API_KEY` / `TYPESAFE_API_KEY` was found for smart task judgment.
    pub jev_key_present: bool,
}

/// Summary of one provider's readiness in the desktop chat session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderReadiness {
    pub provider: ProviderId,
    pub ready: bool,
    pub detail: String,
    pub plan: Option<String>,
}

/// Build an interactive, streaming [`Engine`] rooted at `dir`, with the AI's own questions
/// off (a window that can't show a question card).
pub async fn build_desktop_engine(
    dir: PathBuf,
    mode: Mode,
    orchestrate: bool,
    pin: Pin,
    routing_enabled: bool,
) -> DesktopEngine {
    build_desktop_engine_asking(dir, mode, orchestrate, pin, routing_enabled, false).await
}

/// [`build_desktop_engine`] for a window that shows the AI's questions: with `questions`, a
/// turn may ask the person through [`crate::application::ports::Ui::ask_questions`].
pub async fn build_desktop_engine_asking(
    dir: PathBuf,
    mode: Mode,
    orchestrate: bool,
    pin: Pin,
    routing_enabled: bool,
    questions: bool,
) -> DesktopEngine {
    let cache = if probecache::disabled(envfile::lookup("JEV_PROBE_CACHE").as_deref()) {
        None
    } else {
        probecache::default_path().map(|path| ProbeCache {
            path,
            fingerprint: probecache::fingerprint(&|name| envfile::lookup(name)),
        })
    };
    let (mut runtime, _) = Runtime::start_cached(cache, Arc::new(SystemProbes)).await;
    runtime.attach_project(&dir);

    let (ts, jev_key_present) = match TypeSafe::from_env() {
        Ok(client) => (client, true),
        Err(_) => (TypeSafe::unconfigured(), false),
    };
    let router = Router::new(ts, 1.0)
        .with_jev_timeout_from(&kael_shared::infrastructure::system_host::SystemHost)
        .with_strong_threshold(envfile::lookup_f64("CODE_STRONG_THRESHOLD", CODE_STRONG_THRESHOLD));

    let hooks = Arc::new(Hooks::load(&Places::from_env(&dir)));
    let checks = Arc::new(ProjectChecks { timeout: VERIFY_TIMEOUT });
    let state = log::state_dir();
    let entries = state
        .as_deref()
        .map(|d| audit::read(&audit::path_in(d)))
        .unwrap_or_default();
    let learn = orchestration_gate::env_choice(envfile::lookup("JEV_LEARNED_ROUTING").as_deref())
        != Some(false);
    let orch_setup = Setup::detect(
        state.clone(),
        envfile::lookup("JEV_DELEGATE_BIN"),
        std::env::current_exe().ok().as_deref(),
        &|p| p.is_file(),
    )
    .map(|s| s.with_gate(kael_orchestration::infrastructure::gate_settings::from_env()));
    let downgrade_after = envfile::lookup_f64("DOWNGRADE_AFTER", 2.0).max(0.0) as u32;

    let mode = match crate::application::team_rules::Team::load_cap(&dir) {
        Ok(cap) => kael_approval::domain::profile::Profile::of_mode(mode).capped_by(cap).mode(),
        Err(_) => kael_approval::domain::profile::Profile::of_mode(mode)
            .capped_by(Some(kael_approval::domain::profile::Profile::Locked))
            .mode(),
    };
    let mut engine = Engine::new(runtime, router, dir, engine_adapters::real())
        .with_working_tree(Arc::new(GitWorkingTree))
        .with_backend_factory(Box::new(run_backends_with_questions(true, questions)))
        .with_streaming()
        .with_enabled(routing_enabled)
        .with_mode(mode)
        .with_orchestrate(orchestrate)
        .with_verify(
            VerifyMode::default(),
            Some(checks.clone()),
            Some(checks),
        )
        .with_verify_reuse(orchestration_gate::env_choice(envfile::lookup("JEV_VERIFY_REUSE").as_deref()) == Some(true))
        .with_outcomes(Outcomes::from_entries(&entries), learn)
        .with_orch_setup(orch_setup)
        .with_hooks(hooks)
        .with_downgrade_after(downgrade_after)
        .with_plans(state.as_deref().and_then(super::plan_tool::plan_tool))
        .with_persistence_and_settings(state.clone(), state.as_deref())
        .with_saved_mode();
    engine.set_pin(pin);

    DesktopEngine { engine, jev_key_present }
}

/// Snapshot of provider readiness known by `engine`.
pub fn provider_readiness(engine: &Engine) -> Vec<ProviderReadiness> {
    engine
        .runtime
        .avail
        .iter()
        .map(|a| ProviderReadiness {
            provider: a.provider,
            ready: a.state == ProviderState::Ready,
            detail: a.detail.clone(),
            plan: a.plan.clone(),
        })
        .collect()
}

/// All catalog model `(provider, id)` pairs for UI selection.
pub fn catalog_models() -> Vec<(ProviderId, &'static str)> {
    model_table::models()
        .iter()
        .map(|spec| (spec.provider, spec.id))
        .collect()
}

/// Catalog context window size in tokens for `(provider, model)`, when known.
pub fn model_context_window(provider: ProviderId, model: &str) -> Option<u64> {
    model_table::find(provider, model).map(|spec| spec.context_tokens)
}

/// The calls that auto mode skipped for the workers of `engine`'s conversation, and that this
/// program hasn't shown yet.
pub fn workers_skipped(engine: &Engine) -> Vec<kael_approval::domain::auto_skip::Skipped> {
    let place = kael_shared::infrastructure::jsonl_log::state_dir().zip(engine.conversation_key());
    place.map(|(state, conversation)| kael_orchestration::infrastructure::grill_desk_file::take_skipped(&state, &conversation)).unwrap_or_default()
}
