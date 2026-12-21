//! Frame timing for the full screen, as `tests/perf_budget.rs` (`render_cost`) measures it:
//! `cargo test --release -p kael-tui frontend_view::tests::perf -- --ignored --nocapture`.

use super::*;
use crate::app::screen_state::{ProviderChip, WorkerChip};
use std::time::Duration;

const PARA: &str = "The parser keeps **trailing commas** and reports `span` for each token; see `src/lexer.rs`.\n\n";
const DELTA: &str = "more words stream in, with `code` and **bold** here and there, and a sentence that runs on. ";

/// A working session with plans, context, workers and a long conversation.
fn session() -> App {
    let mut a = app();
    a.fullscreen = true;
    a.context = Some(42);
    a.sent = 3;
    a.providers = ["claude", "codex", "gemini", "grok"].iter().map(|n| ProviderChip { shared: None, name: (*n).into(), used: Some(40), window: None, other: None, cooling: None, via: None, credit: None }).collect();
    let line = format!("\x1b[38;2;242;239;232m{}\x1b[0m", "words in the conversation ".repeat(10));
    a.show(&vec![line.as_str(); 2_000].join("\n"));
    a.workers = (0..5).map(|i| WorkerChip { id: format!("w{i}"), provider: "codex".into(), model: "gpt-6".into(), running: i % 2 == 0, age_ms: 42_000, tools: 3, activity: Some("cargo test".into()), ..Default::default() }).collect();
    a.on_front(FrontMsg::TurnStarted);
    a.on_front(FrontMsg::Label("claude · opus".into()));
    a
}

fn fastest(a: &mut App, runs: usize, cols: usize, rows: usize, step: impl Fn(&mut App)) -> Duration {
    let now = Instant::now();
    let mut best = Duration::MAX;
    for _ in 0..runs {
        step(a);
        let t = Instant::now();
        measured_frame(a, cols, rows, now);
        best = best.min(t.elapsed());
    }
    best
}

/// One timed frame, its own function so `callgrind --toggle-collect=*measured_frame*` sees only these.
#[inline(never)]
fn measured_frame(a: &App, cols: usize, rows: usize, now: Instant) {
    std::hint::black_box(render_full(a, cols, rows, now, ON));
}

fn streamed(a: &mut App) {
    if let Some(live) = a.live_answer.as_mut() {
        live.push_str(DELTA);
        live.push_str("\n\n");
    }
}

#[test]
#[ignore]
fn frame_timing() {
    let runs: usize = std::env::var("JEV_FRAME_RUNS").ok().and_then(|n| n.parse().ok()).unwrap_or(30);
    for (cols, rows) in [(300, 80), (120, 40)] {
        let mut a = session();
        let still = fastest(&mut a, runs, cols, rows, |_| {});
        let mut a = session();
        a.live_answer = Some(PARA.repeat(200 * 1024 / PARA.len()));
        std::hint::black_box(render_full(&a, cols, rows, Instant::now(), ON));
        let stream = fastest(&mut a, runs, cols, rows, streamed);
        eprintln!("{cols}x{rows}: still {still:?}, streamed 200 KB {stream:?}");
    }
}
