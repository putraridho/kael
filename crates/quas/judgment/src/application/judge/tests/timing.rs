//! Timing harness for the local (non-network) part of a judgment:
//! `cargo test --release -p kael-judgment timing:: -- --ignored --nocapture`

use std::time::Instant;

use crate::domain::local_judge::judge;
use crate::domain::request::judged_text;
use crate::domain::security::{is_short_follow_up, security_level};

use super::*;

fn prompts() -> [(&'static str, String); 3] {
    let short = "please add a retry to the upload handler and fix the flaky test in cards.ts".repeat(2)[..150].to_string() + " thanks for the help";
    let code = format!("Look at this module and refactor it\n{}\nwhy does the Session cache leak?", "```rust\nfn handle(req: &Request) -> Result<Response> { let token = req.header(\"x\"); Ok(Response::new()) }\n```\n".repeat(95));
    let log = format!("{}\nplease explain why this crashed", "2026-11-02T10:11:12Z INFO worker[3] processed batch id=12345 in 14ms status=ok\n".repeat(1400));
    [("200 chars", short), ("10k code", code), ("100k log", log)]
}

fn best_ns(iters: u32, mut f: impl FnMut()) -> f64 {
    (0..5).map(|_| {
        let t = Instant::now();
        for _ in 0..iters {
            f();
        }
        t.elapsed().as_nanos() as f64 / f64::from(iters)
    }).fold(f64::MAX, f64::min)
}

#[test]
#[ignore]
fn local_judgment_cost_per_call() {
    for (name, p) in prompts() {
        let iters = 2000;
        let sec = best_ns(iters, || { std::hint::black_box(security_level(std::hint::black_box(&p))); });
        let loc = best_ns(iters, || { std::hint::black_box(judge(std::hint::black_box(&p))); });
        let jt = best_ns(iters, || { std::hint::black_box(judged_text(std::hint::black_box(&p))); });
        let st = best_ns(iters, || { std::hint::black_box(request_state(std::hint::black_box(&p), "")); });
        let sf = best_ns(iters, || { std::hint::black_box(is_short_follow_up(std::hint::black_box(&p))); });
        println!("{name:>9}: security_level {sec:>10.0} ns  local judge {loc:>10.0} ns  judged_text {jt:>9.0} ns  request_state {st:>9.0} ns  short_follow_up {sf:>8.0} ns");
    }
}
