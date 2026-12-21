//! Owns how a run is set up: the Jev client, the provider probe and the engine. Must not run a turn.

use std::io::IsTerminal;
use std::path::PathBuf;
use crate::cli_args::Args;
use crate::console::terminal_ui::Console;
use kael_shared::infrastructure::env_file as envfile;
use kael_shared::infrastructure::jsonl_log as log;
use kael_approval::domain::mode;
use kael_orchestration::domain::orchestration_gate as orchestrate;
use kael_orchestration::domain::orchestration_gate::Setup;
use crate::app::preferences::Saved;
use kael_providers::domain::probe_source::ProbeSource;
use kael_providers::infrastructure::probe_cache as probecache;
use kael_providers::application::provider_registry::{ProbeCache, Runtime};
use kael_judgment::application::judge::Router;
use kael_judgment::domain::thresholds::CODE_STRONG_THRESHOLD;
use kael_turn::application::engine::Engine;
use kael_turn::domain::outcomes::Outcomes;
use kael_turn::infrastructure::audit;
use kael_judgment::infrastructure::typesafe_http::TypeSafe;

/// How long the check after a turn may run before it counts as not checked.
const VERIFY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);


/// The Jev client, or the unconfigured placeholder when no key is set. A missing key is not an
/// error: Jev is simply not asked, and each turn is judged by the local keyword rules
/// (`kael_judgment::domain::local_judge`), so the key stays an optional precision upgrade.
pub(super) fn jev_client() -> TypeSafe {
    TypeSafe::from_env().unwrap_or_else(|_| TypeSafe::unconfigured())
}

/// Whether the provider probe may reuse the last run's answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ProbeMode {
    /// Sessions and one-shot turns: a fresh cached answer is used at once and checked in the
    /// background, so the prompt never waits for the provider CLIs.
    Cached,
    /// `doctor` reports what is true now.
    Live,
}

/// The probe cache of this machine, unless the user turned it off.
pub(super) fn probe_cache() -> Option<ProbeCache> {
    if probecache::disabled(envfile::lookup("JEV_PROBE_CACHE").as_deref()) {
        return None;
    }
    Some(ProbeCache { path: probecache::default_path()?, fingerprint: probecache::fingerprint(&|name| envfile::lookup(name)) })
}

/// Probe the providers. On a terminal, when it has to ask the CLIs (that can take seconds),
/// the boot screen ([`crate::render::boot`]) shows meanwhile and is erased once they have
/// answered; a cached answer needs none.
pub(super) async fn start_runtime(console: &Console, mode: ProbeMode) -> (Runtime, ProbeSource) {
    let cache = (mode == ProbeMode::Cached).then(probe_cache).flatten();
    let warm = cache.as_ref().is_some_and(|c| probecache::load(&c.path, log::now_ms(), c.fingerprint).is_some());
    let live = !warm && console.err_style().enabled && std::io::stderr().is_terminal();
    let probe = Runtime::start_cached(cache, std::sync::Arc::new(kael_providers::infrastructure::probe_facts::SystemProbes));
    if !live {
        return probe.await;
    }
    boot_screen(console, probe).await
}

/// Draw the boot screen until `probe` is done, then erase it and show the cursor again.
async fn boot_screen<T>(console: &Console, probe: impl std::future::Future<Output = T>) -> T {
    use crate::render::{boot, look::Look, motion::{Motion, FRAME}};
    use std::io::Write as _;
    let style = console.err_style();
    let (look, motion) = (Look::new(style), Motion::for_style(style));
    let width = crossterm::terminal::size().map_or(80, |(w, _)| usize::from(w));
    let started = std::time::Instant::now();
    let mut shown = 0usize;
    let mut draw = |since: std::time::Duration| {
        let rows = boot::screen(&look, motion, env!("CARGO_PKG_VERSION"), since, width);
        let mut out = String::from(if shown == 0 { "\x1b[?25l" } else { "\r" });
        if shown > 1 {
            out.push_str(&format!("\x1b[{}A", shown - 1));
        }
        out.push_str("\x1b[J");
        out.push_str(&rows.join("\r\n"));
        shown = rows.len();
        let mut err = std::io::stderr().lock();
        let _ = err.write_all(out.as_bytes());
        let _ = err.flush();
        shown
    };
    draw(std::time::Duration::ZERO);
    tokio::pin!(probe);
    let mut tick = tokio::time::interval(FRAME);
    let done = loop {
        tokio::select! {
            done = &mut probe => break done,
            _ = tick.tick(), if !motion.is_still() => {
                draw(started.elapsed());
            }
        }
    };
    let rows = draw(started.elapsed());
    let mut erase = String::from("\r");
    if rows > 1 {
        erase.push_str(&format!("\x1b[{}A", rows - 1));
    }
    erase.push_str("\x1b[J\x1b[?25h");
    eprint!("{erase}");
    done
}

/// What past turns came to (`Outcomes` from the audit log), worked out on a thread of its
/// own. Reading a long audit log is the slowest step of start-up, and it needs nothing the run
/// sets up after the settings are applied, so it starts first and runs beside the rest of
/// start-up; the engine waits for it only when the first turn routes. The thread hands the
/// outcomes over before it frees the entries, so that is off the critical path too.
pub(super) struct PastOutcomes(std::sync::mpsc::Receiver<Outcomes>);

impl PastOutcomes {
    /// Start reading the audit log of this machine's state directory. Call it after the
    /// layered settings reached the process environment (they can move the state directory).
    pub(super) fn start() -> Self {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let load = move || {
            let entries = Self::entries();
            let _ = tx.send(Outcomes::from_entries(&entries));
        };
        if std::thread::Builder::new().name("past-outcomes".into()).spawn(load).is_ok() {
            return Self(rx);
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let _ = tx.send(Outcomes::from_entries(&Self::entries()));
        Self(rx)
    }

    fn entries() -> Vec<kael_shared::domain::audit::Entry> {
        log::state_dir().map(|d| audit::read(&audit::path_in(&d))).unwrap_or_default()
    }

    /// The outcomes; none when the read could not finish.
    fn wait(self) -> Outcomes {
        self.0.recv().unwrap_or_default()
    }
}

/// Settings come from the environment or `~/.kael.env`, like every other setting.
/// `console`: whether it can put an approval question to a person ([`Console::can_ask`];
/// otherwise the CLIs run without the host prompt protocol) and whether it can also show the
/// model's own questions ([`Console::can_question`]; only then is Claude's `AskUserQuestion` left on).
/// `past`: what past turns came to, loading since [`PastOutcomes::start`]; the engine waits
/// for it at its first routed turn.
/// `session`: what the last session left (`/mode`, `/model`, `/effort`, `/verify`,
/// `/orchestrate`, `/provider`, `/thinking`) for an interactive session; a one-shot run
/// nobody can answer passes `None` and starts from the flags and the defaults alone.
pub(super) fn engine_for(args: &Args, runtime: Runtime, router: Router, dir: PathBuf, console: &Console, session: Option<Saved>, past: PastOutcomes) -> Engine {
    let (can_ask, can_question) = (console.can_ask(), console.can_question());
    let is_session = session.is_some();
    let saved = session.unwrap_or_default();
    let mut runtime = runtime;
    runtime.attach_project(&dir);
    let mode = mode::start(args.mode, saved.mode);
    let routing = saved.routing.unwrap_or(true);
    let orchestrate = orchestrate::start(saved.orchestrate, is_session);
    let verify = saved.verify.clone().unwrap_or_default();
    let hooks = std::sync::Arc::new(kael_approval::application::extension_hooks::Hooks::load(&kael_approval::application::extensions::Places::from_env(&dir)));
    let checks = std::sync::Arc::new(kael_orchestration::infrastructure::worker_check::ProjectChecks { timeout: VERIFY_TIMEOUT });
    let mut engine = Engine::new(runtime, router, dir, kael_turn::infrastructure::engine_adapters::real())
        .with_working_tree(std::sync::Arc::new(kael_changes::infrastructure::git_tree::GitWorkingTree))
        .with_backend_factory(Box::new(kael_providers::infrastructure::backend_factory::run_backends_with_questions(can_ask, can_question)))
        .with_enabled(routing)
        .with_mode(mode)
        .with_orchestrate(orchestrate)
        .with_verify(verify, Some(checks.clone()), Some(checks))
        .with_verify_reuse(kael_orchestration::domain::orchestration_gate::env_choice(envfile::lookup("JEV_VERIFY_REUSE").as_deref()) == Some(true))
        .with_outcomes_later(
            move || past.wait(),
            kael_orchestration::domain::orchestration_gate::env_choice(envfile::lookup("JEV_LEARNED_ROUTING").as_deref()) != Some(false),
        )
        .with_orch_setup(
            Setup::detect(kael_shared::infrastructure::jsonl_log::state_dir(), envfile::lookup("JEV_DELEGATE_BIN"), std::env::current_exe().ok().as_deref(), &|p| p.is_file())
                .map(|s| s.with_gate(kael_orchestration::infrastructure::gate_settings::from_env())),
        )
        .with_hooks(hooks)
        .with_downgrade_after(envfile::lookup_f64("DOWNGRADE_AFTER", 2.0) as u32);
    if let Some(pin) = args.pin.as_ref().or(saved.pin.as_ref()) {
        engine.set_pin(pin.clone());
    }
    if let Some(effort) = saved.effort {
        engine.set_effort(effort);
    }
    engine.set_uncensored_model(saved.uncensored_model);
    if let Some(line) = trial_line(engine.trial_problem(), engine.trial_control()) {
        console.err(&line);
    }
    engine
}

/// What a person in a routing trial is told once at start: that it runs, and never which side
/// a session is on; or why `JEV_TRIAL` was not read.
fn trial_line(problem: Option<&str>, control: Option<&kael_routing::domain::decide::Pin>) -> Option<String> {
    let setting = kael_turn::domain::trial::SETTING;
    match (problem, control) {
        (Some(problem), _) => Some(format!("[trial] {setting} is not read, so no trial runs: {problem}")),
        (None, Some(control)) => Some(format!("[trial] A routing trial is on: each session runs on {control} or on auto, picked at random. Unset {setting} to end it.")),
        (None, None) => None,
    }
}

pub(super) fn router_for(ts: TypeSafe) -> Router {
    Router::new(ts, 1.0).with_jev_timeout_from(&kael_shared::infrastructure::system_host::SystemHost).with_strong_threshold(envfile::lookup_f64("CODE_STRONG_THRESHOLD", CODE_STRONG_THRESHOLD))
}

#[cfg(test)]
mod tests {
    use kael_shared::domain::audit::{Entry, Event, Outcome, Surface};

    #[test]
    fn the_trial_line_says_it_runs_without_the_side_or_why_it_does_not() {
        let setting = kael_turn::domain::trial::TrialSetting::parse(Some("codex")).unwrap();
        let on = super::trial_line(None, setting.control()).unwrap();
        assert!(on.contains("routing trial is on") && on.contains("codex or on auto") && on.contains("Unset JEV_TRIAL"), "{on}");
        assert!(!on.contains("control") && !on.contains("treatment"), "{on}");
        let off = super::trial_line(Some("auto is not a usual model"), None).unwrap();
        assert!(off.contains("JEV_TRIAL is not read") && off.contains("auto is not a usual model"), "{off}");
        assert_eq!(super::trial_line(None, None), None);
    }
    use kael_turn::domain::outcomes::Outcomes;
    use kael_turn::infrastructure::audit;

    /// What [`super::PastOutcomes`] takes off start-up's critical path: reading a long audit
    /// log into outcomes. `cargo test --release -p kael-tui past_outcomes_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn past_outcomes_timing() {
        let dir = kael_testkit::temp_folder::Dir::new();
        let path = audit::path_in(dir.path());
        let models = ["claude/opus", "codex/gpt-6", "gemini/pro", "grok/4", "deepseek/v4"];
        for i in 0..20_000u64 {
            let event = Event::Turn {
                model: models[i as usize % models.len()].into(),
                outcome: if i % 9 == 0 { Outcome::Failed } else { Outcome::Answered },
                measurement: Default::default(),
                elapsed_ms: 4_000 + i % 3_000,
                in_tokens: 20_000 + i,
                out_tokens: 900,
                prompt: format!("fix the failing test in src/module_{i}.rs and explain why it broke"),
                cached_tokens: 12_000,
                context_tokens: 30_000,
                tool_calls: 7,
                verdict: None,
                quality: Default::default(),
                why: None,
                surface: Surface::Tui,
                trial: Default::default(),
                route: None,
            };
            audit::append(&path, &Entry { ts_ms: 1_700_000_000_000 + i * 60_000, project: "/home/someone/project".into(), event });
        }
        let mut best = std::time::Duration::MAX;
        for _ in 0..5 {
            let t = std::time::Instant::now();
            std::hint::black_box(Outcomes::from_entries(&audit::read(&path)));
            best = best.min(t.elapsed());
        }
        println!("20000-turn audit log into outcomes: {best:?}");
    }
}
