//! Timing for the width helpers every frame runs on each row:
//! `cargo test --release -p kael-tui render::perf_tests -- --ignored --nocapture`.
//! Not budgets (`tests/perf_budget.rs` holds those): numbers to compare before and after a
//! change. Whole frames are timed in `views::frontend_view::tests::perf`.

use std::time::{Duration, Instant};

use crate::render::{answer_text, display_width, truncate_to_width, wrap_styled, Style};

const ON: Style = Style { enabled: true, terminal: true };
const PARA: &str = "The parser keeps **trailing commas** and reports `span` for each token; see `src/lexer.rs`.\n\n";

fn best(runs: usize, mut f: impl FnMut()) -> Duration {
    let mut best = Duration::MAX;
    for _ in 0..runs {
        let t = Instant::now();
        f();
        best = best.min(t.elapsed());
    }
    best
}

#[test]
#[ignore]
fn width_helper_timings() {
    let colored: Vec<String> = (0..2_000).map(|i| format!("\x1b[38;2;242;239;232m{} \x1b[1mbold {i}\x1b[0m tail 日本語 end", "words in the conversation ".repeat(10))).collect();
    let plain: Vec<String> = (0..2_000).map(|i| format!("\x1b[2m{i:>4}\x1b[0m {}", "plain ascii words ".repeat(12))).collect();
    for (name, lines) in [("ansi+cjk", &colored), ("ansi ascii", &plain)] {
        let widths = best(8, || lines.iter().for_each(|l| { std::hint::black_box(display_width(l)); }));
        let cuts = best(8, || lines.iter().for_each(|l| { std::hint::black_box(truncate_to_width(l, 120)); }));
        let wraps = best(8, || lines.iter().for_each(|l| { std::hint::black_box(wrap_styled(l, 80)); }));
        println!("2000 {name} lines: width {widths:?} truncate {cuts:?} wrap {wraps:?}");
    }
    let text = PARA.repeat(50 * 1024 / PARA.len());
    let md = best(8, || {
        std::hint::black_box(answer_text(&text, ON, 200));
    });
    println!("answer_text 50KB: {md:?}");
}
