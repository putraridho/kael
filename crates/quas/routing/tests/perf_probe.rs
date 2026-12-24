//! Timing probe for reading a long message (run with `--release -- --ignored --nocapture`).

use kael_routing::domain::prompt_route::PromptRoute;
use std::time::Instant;

fn long_prompt() -> String {
    let para = "Please fix the integration with claude so the session cache works again, and then refactor the parser. \
It crashes when the user pastes a long log: see `src/parser.rs` and the \"tokenizer\" module. \
Can you also check why codex fails on Windows? Don't touch the CI config, it's fine. \
- step one, read the code\n- step two, write a test\n> quoted line about gemini\n";
    let mut s = String::new();
    while s.len() < 9_500 {
        s.push_str(para);
    }
    s.push_str("```rust\nfn main() { println!(\"use opus\"); }\n```\nfrom now on use codex.");
    s
}

#[test]
#[ignore]
fn time_prompt_route_read() {
    let prompt = long_prompt();
    println!("prompt {} chars, read: {:?}", prompt.len(), PromptRoute::read(&prompt));
    let mut best = f64::MAX;
    let n: usize = std::env::var("PROBE_N").ok().and_then(|v| v.parse().ok()).unwrap_or(1_000);
    for _ in 0..5 {
        let t = Instant::now();
        for _ in 0..n {
            std::hint::black_box(PromptRoute::read(std::hint::black_box(&prompt)));
        }
        best = best.min(t.elapsed().as_secs_f64() * 1e6 / n as f64);
    }
    println!("PromptRoute::read 10k chars: best {best:.1} us/call");
}
