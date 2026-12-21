//! Timing harness for the per-call IO helpers (run with `--release -- --ignored --nocapture`).

use std::time::Instant;

use kael_shared::infrastructure::{env_file, jsonl_log};

fn best_of<F: FnMut()>(n: usize, mut f: F) -> std::time::Duration {
    (0..n).map(|_| { let t = Instant::now(); f(); t.elapsed() }).min().unwrap()
}

#[test]
#[ignore]
fn time_env_lookups_and_appends() {
    let dir = std::env::temp_dir().join(format!("jev-perf-io-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let env = dir.join("router.env");
    let mut text = String::new();
    for i in 0..30 { text.push_str(&format!("export SETTING_{i}=\"value-{i}\"\n")); }
    text.push_str("JEV_API_KEY=sk-test\n");
    std::fs::write(&env, text).unwrap();
    std::env::set_var("JEV_ROUTER_ENV", &env);
    std::env::set_var("XDG_STATE_HOME", dir.join("state"));
    let hit = best_of(5, || for _ in 0..10_000 { assert!(env_file::lookup("JEV_API_KEY").is_some()); });
    let miss = best_of(5, || for _ in 0..10_000 { assert!(env_file::lookup("JEV_NOT_SET").is_none()); });
    let log = dir.join("a.jsonl");
    let log = log.to_str().unwrap();
    let line = "{\"ts\":1,\"model\":\"claude-sonnet\",\"tokens\":1234,\"text\":\"".to_string() + &"x".repeat(300) + "\"}";
    let append = best_of(5, || for _ in 0..10_000 { jsonl_log::append_line(log, &line); });
    let state = best_of(5, || for _ in 0..10_000 { assert!(jsonl_log::state_dir().is_some()); });
    eprintln!("10k lookup hit {hit:?}, miss {miss:?}; 10k append_line {append:?}; 10k state_dir {state:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
