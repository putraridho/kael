//! The start-up performance budget, checked against the real `code` binary with no provider
//! CLI on `PATH` (so nothing real runs and no quota is spent). Later starts must read the
//! probe cache and keep every phase within its budget of
//! [`kael::tui::app::startup_timeline::Phase::budget`], counting each phase's fastest start, with
//! more room in a debug build.

use std::path::Path;
use std::process::{Command, Output};

fn profile(root: &Path, extra_env: &[(&str, &str)]) -> Output {
    let (home, state, bin, project) = (root.join("home"), root.join("state"), root.join("bin"), root.join("project"));
    for d in [&home, &state, &bin, &project] {
        assert!(std::fs::create_dir_all(d).is_ok());
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_code"));
    cmd.arg("--startup-profile")
        .arg("--no-color")
        .arg(&project)
        .env_clear()
        .env("HOME", &home)
        .env("XDG_STATE_HOME", &state)
        .env("PATH", &bin)
        .env("JEV_API_KEY", "test-key-not-real");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.output().unwrap_or_else(|e| panic!("cannot run the code binary: {e}"))
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn temp_root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("jev-perf-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

/// Starts measured after the first: each phase counts its fastest, so one slow moment on a busy
/// machine (a shared CI runner running other tests beside this one) does not fail the test, but
/// a real slowdown, which shows in every start, still does.
const STARTS: usize = 3;

/// How much longer than its budget a phase may take in a debug build. The budgets
/// ([`Phase::budget`]) are for the optimised build people run; the tests run unoptimised code.
const DEBUG_SLACK: f64 = 2.0;

/// The milliseconds `report` gives for the phase labelled `label`.
fn phase_ms(report: &str, label: &str) -> Option<f64> {
    report.lines().find_map(|line| line.trim_start().strip_prefix(label)?.trim_start().split(" ms").next()?.parse().ok())
}

#[test]
fn the_second_start_reads_the_probe_cache_and_stays_within_budget() {
    use kael::providers::domain::probe_source::ProbeSource;
    use kael::tui::app::startup_timeline::Phase;
    let root = temp_root("budget");
    let first = profile(&root, &[]);
    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    assert!(stdout(&first).contains("providers live"), "{}", stdout(&first));

    let phases = [Phase::JevClient, Phase::ProviderProbe, Phase::SavedState, Phase::Engine, Phase::Banner];
    let mut fastest = [f64::MAX; 5];
    let mut reports = Vec::new();
    for _ in 0..STARTS {
        let again = profile(&root, &[]);
        let report = stdout(&again);
        assert!(again.status.success(), "{}", String::from_utf8_lossy(&again.stderr));
        assert!(report.contains("providers cached"), "{report}");
        for (best, phase) in fastest.iter_mut().zip(phases) {
            let ms = phase_ms(&report, phase.label()).unwrap_or_else(|| panic!("no {} line in:\n{report}", phase.label()));
            *best = best.min(ms);
        }
        reports.push(report);
    }
    let slack = if cfg!(debug_assertions) { DEBUG_SLACK } else { 1.0 };
    let over: Vec<String> = phases
        .iter()
        .zip(fastest)
        .filter_map(|(phase, ms)| {
            let budget = phase.budget(ProbeSource::Cache).as_secs_f64() * 1000.0 * slack;
            (ms > budget).then(|| format!("{}: fastest {ms:.1} ms, allowed {budget:.1} ms", phase.label()))
        })
        .collect();
    assert!(over.is_empty(), "start-up over budget in every one of {STARTS} starts:\n{}\n\n{}", over.join("\n"), reports.join("\n"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_phase_time_is_read_from_the_profile_report() {
    let report = "start-up profile: 145.2 ms in total (providers cached)\n  jev client          0.1 ms\n  engine            143.1 ms  over budget (80.0 ms)\nover budget: engine\n";
    assert_eq!(phase_ms(report, "engine"), Some(143.1));
    assert_eq!(phase_ms(report, "jev client"), Some(0.1));
    assert_eq!(phase_ms(report, "banner"), None);
}

#[test]
fn the_cache_can_be_turned_off_and_the_start_is_live_again() {
    let root = temp_root("off");
    let _ = profile(&root, &[]);
    let out = profile(&root, &[("JEV_PROBE_CACHE", "off")]);
    assert!(stdout(&out).contains("providers live"), "{}", stdout(&out));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_changed_path_does_not_reuse_the_cache() {
    let root = temp_root("path");
    let _ = profile(&root, &[]);
    let other = root.join("bin2");
    assert!(std::fs::create_dir_all(&other).is_ok());
    let out = profile(&root, &[("PATH", other.to_str().unwrap_or(""))]);
    assert!(stdout(&out).contains("providers live"), "{}", stdout(&out));
    let _ = std::fs::remove_dir_all(&root);
}

/// The cost of drawing the full screen, measured on the real renderer. Budgets are generous
/// (a debug build on a shared CI machine) and each figure is the fastest of several runs, so
/// only a change in how the work grows fails them: an answer laid out again in full on every
/// frame, or rows measured over and over.
mod render_cost {
    use std::time::{Duration, Instant};

    use kael::tui::app::screen_state::{App, ProviderChip, WorkerChip};
    use kael::tui::console::front::FrontMsg;
    use kael::tui::render::Style;
    use kael::tui::views::frontend_view::render_full;

    const ON: Style = Style { enabled: true, terminal: true };
    const PARA: &str = "The parser keeps **trailing commas** and reports `span` for each token; see `src/lexer.rs`.\n\n";
    const DELTA: &str = "more words stream in, with `code` and **bold** here and there, and a sentence that runs on. ";

    /// A working session with plans, context, workers and a long conversation.
    fn session() -> App {
        let mut a = App::new(std::path::PathBuf::from("/nonexistent"), Default::default(), kael::approval::domain::mode::Mode::Edit, "auto".into(), Vec::new());
        a.fullscreen = true;
        a.context = Some(42);
        a.sent = 3;
        a.providers = ["claude", "codex", "gemini", "grok"]
            .iter()
            .map(|n| ProviderChip { shared: None, name: (*n).into(), used: Some(40), window: None, other: None, cooling: None, via: None, credit: None })
            .collect();
        let line = format!("\x1b[38;2;242;239;232m{}\x1b[0m", "words in the conversation ".repeat(10));
        a.show(&vec![line.as_str(); 2_000].join("\n"));
        a.workers = (0..5)
            .map(|i| WorkerChip { id: format!("w{i}"), provider: "codex".into(), model: "gpt-6".into(), running: i % 2 == 0, age_ms: 42_000, tools: 3, activity: Some("cargo test".into()), ..Default::default() })
            .collect();
        a.on_front(FrontMsg::TurnStarted);
        a.on_front(FrontMsg::Label("claude · opus".into()));
        a
    }

    /// The fastest of `runs` frames, each drawn after `step` changed the app.
    fn fastest(a: &mut App, runs: usize, cols: usize, rows: usize, step: impl Fn(&mut App)) -> Duration {
        let now = Instant::now();
        let mut best = Duration::MAX;
        for _ in 0..runs {
            step(a);
            let t = Instant::now();
            std::hint::black_box(render_full(a, cols, rows, now, ON));
            best = best.min(t.elapsed());
        }
        best
    }

    /// A frame of an answer `kb` long being streamed: one delta, then the frame.
    fn streamed_frame(kb: usize) -> Duration {
        let mut a = session();
        a.live_answer = Some(PARA.repeat(kb * 1024 / PARA.len()));
        std::hint::black_box(render_full(&a, 300, 80, Instant::now(), ON));
        fastest(&mut a, 12, 300, 80, |a| {
            if let Some(live) = a.live_answer.as_mut() {
                live.push_str(DELTA);
                live.push_str("\n\n");
            }
        })
    }

    #[test]
    fn a_frame_of_a_long_streamed_answer_beside_the_panel_stays_within_budget() {
        let frame = streamed_frame(200);
        assert!(frame < Duration::from_millis(60), "a 300x80 frame of a 200 KB answer took {frame:?}");
        let mut a = session();
        let still = fastest(&mut a, 8, 300, 80, |_| {});
        assert!(still < Duration::from_millis(40), "a 300x80 frame with the panel took {still:?}");
    }

    #[test]
    fn the_cost_of_a_streamed_frame_does_not_grow_with_the_answer() {
        let (short, long) = (streamed_frame(20), streamed_frame(200));
        assert!(long < short * 3 + Duration::from_millis(2), "20 KB: {short:?}, 200 KB: {long:?}");
    }
}
