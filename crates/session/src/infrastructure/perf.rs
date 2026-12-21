//! Timing harness for the session store and the history import (ignored; run with
//! `cargo test --release -p kael-session perf:: -- --ignored --nocapture`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kael_backend::ProviderId;
use crate::domain::saved_session::SavedSession;
use crate::domain::session::Sessions;
use crate::domain::turn_record::TurnRecord;
use crate::infrastructure::{session_file, session_import};

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jev-perf-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn turn(i: usize) -> TurnRecord {
    TurnRecord {
        prompt: format!("prompt {i}: please fix the parser and explain {}", "why ".repeat(20)),
        provider: if matches!(i % 3, 0) { ProviderId::Codex } else { ProviderId::Claude },
        model: "claude-sonnet-5-5".into(),
        reply: format!("reply {i}: {}", "The lexer splits tokens on whitespace. ".repeat(50)),
        tools: (0..4).map(|t| format!("Edit src/file_{i}_{t}.rs")).collect(),
        ok: true,
        shown: Default::default(),
    }
}

fn session_of(project: &str, at: u64, turns: usize) -> SavedSession {
    let mut sessions = Sessions::new();
    sessions.set_session_id(ProviderId::Claude, "abc".into());
    for i in 0..turns {
        sessions.record(turn(i));
    }
    SavedSession { project: project.into(), saved_ms: at, sessions, current: Some((ProviderId::Claude, "m".into())) }
}

fn best<T>(n: usize, mut f: impl FnMut() -> T) -> Duration {
    (0..n).map(|_| { let t = Instant::now(); std::hint::black_box(f()); t.elapsed() }).min().unwrap()
}

#[test]
#[ignore]
fn perf_save_after_each_of_500_turns() {
    let state = temp("save");
    let project = state.join("proj");
    std::fs::create_dir_all(&project).unwrap();
    let key_text = session_file::project_key(&project);
    for s in 0..150u64 {
        let path = session_file::new_session_file(&state, &project, 1_000 + s);
        session_file::save(&state, &path, &session_of(&key_text, 1_000 + s, 20), None).unwrap();
    }
    let mut saved = session_of(&key_text, 10_000, 0);
    let mut path = session_file::new_session_file(&state, &project, 10_000);
    let mut rev = None;
    let start = Instant::now();
    let (mut in_save, mut in_prune) = (Duration::ZERO, Duration::ZERO);
    for i in 0..500 {
        saved.sessions.record(turn(i));
        saved.saved_ms = 10_000 + i as u64;
        let t = Instant::now();
        let at = session_file::save(&state, &path, &saved, rev).unwrap();
        in_save += t.elapsed();
        let t = Instant::now();
        session_file::prune(&state, &project, &at.key);
        in_prune += t.elapsed();
        path = at.key;
        rev = Some(at.rev);
    }
    eprintln!("PERF save+prune x500 (150 other sessions): {:?} (save {in_save:?}, prune {in_prune:?})", start.elapsed());
}

#[test]
#[ignore]
fn perf_list_1000_sessions() {
    let state = temp("list");
    let project = state.join("proj");
    std::fs::create_dir_all(&project).unwrap();
    let key_text = session_file::project_key(&project);
    {
        let mut db = crate::infrastructure::session_db::open(&state).unwrap();
        for s in 0..1000u64 {
            let key = session_file::project_sessions_dir(&state, &project).join(format!("{s}-1.json"));
            crate::infrastructure::session_db::save(&mut db, &key, &session_of(&key_text, 1_000 + s, 10), None, |_| unreachable!()).unwrap();
        }
    }
    let now = 2_000;
    eprintln!("PERF list_sessions 1000: {:?}", best(5, || session_file::list_sessions(&state, &project, now, None).len()));
    eprintln!("PERF load_latest 1000: {:?}", best(5, || session_file::load_latest(&state, &project, now, None).is_ok()));
    eprintln!("PERF session_files 1000: {:?}", best(5, || session_file::session_files(&state, &project).len()));
    eprintln!("PERF prune 1000: {:?}", best(5, || session_file::prune(&state, &project, Path::new("/none"))));
    eprintln!("PERF history_page 50: {:?}", best(5, || session_file::history_page(&state, None, 50).unwrap().1.len()));
    eprintln!("PERF scan_all 1000: {:?}", best(5, || session_file::scan_all(&state).len()));
}

/// A Claude Code history of about `mb` megabytes: prompts, answers, tool calls with big
/// inputs and big tool results.
pub(crate) fn claude_history(mb: usize) -> String {
    let mut out = String::new();
    let mut i = 0;
    let body = "fn main() { println!(\"hello\"); }\\n".repeat(60);
    while out.len() < mb * 1024 * 1024 {
        out.push_str(&format!("{{\"type\":\"user\",\"uuid\":\"u{i}\",\"message\":{{\"role\":\"user\",\"content\":\"please change file {i} and run the tests\"}}}}\n"));
        out.push_str(&format!("{{\"type\":\"assistant\",\"uuid\":\"a{i}\",\"message\":{{\"model\":\"claude-sonnet-5-5\",\"content\":[{{\"type\":\"thinking\",\"thinking\":\"{body}\"}},{{\"type\":\"text\",\"text\":\"Working on {i}.\"}},{{\"type\":\"tool_use\",\"id\":\"t{i}\",\"name\":\"Write\",\"input\":{{\"file_path\":\"/p/src/f{i}.rs\",\"content\":\"{body}\"}}}}]}}}}\n"));
        out.push_str(&format!("{{\"type\":\"user\",\"uuid\":\"r{i}\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"t{i}\",\"content\":\"{body}\"}}]}},\"toolUseResult\":{{\"stdout\":\"{body}\"}}}}\n"));
        out.push_str(&format!("{{\"type\":\"assistant\",\"uuid\":\"b{i}\",\"message\":{{\"model\":\"claude-sonnet-5-5\",\"content\":[{{\"type\":\"text\",\"text\":\"Done with {i}: {body}\"}}]}}}}\n"));
        i += 1;
    }
    out
}

#[test]
#[ignore]
fn perf_import_20mb_claude_history() {
    let dir = temp("import");
    let path = dir.join("history.jsonl");
    std::fs::write(&path, claude_history(20)).unwrap();
    let found = session_import::Found { source: session_import::Source::ClaudeCode, path, modified_ms: 0 };
    let n = session_import::load(&found).unwrap().len();
    eprintln!("PERF import 20MB claude ({n} turns): {:?}", best(5, || session_import::load(&found).unwrap().len()));
}

#[test]
#[ignore]
fn perf_parts_of_a_500_turn_save() {
    let state = temp("parts");
    let saved = session_of("/p", 1, 500);
    let key = state.join("sessions/x/1-1.json");
    let body = crate::infrastructure::saved_session_wire::render_full(&saved);
    eprintln!("PERF body bytes: {}", body.len());
    eprintln!("PERF render_full: {:?}", best(10, || crate::infrastructure::saved_session_wire::render_full(&saved).len()));
    eprintln!("PERF parse: {:?}", best(10, || crate::infrastructure::saved_session_wire::parse(&body).is_ok()));
    eprintln!("PERF open: {:?}", best(10, || crate::infrastructure::session_db::open(&state).is_ok()));
    let mut db = crate::infrastructure::session_db::open(&state).unwrap();
    let mut rev = None;
    eprintln!("PERF db save: {:?}", best(10, || { rev = Some(crate::infrastructure::session_db::save(&mut db, &key, &saved, rev, |_| unreachable!()).unwrap().rev); }));
}

#[test]
#[ignore]
fn perf_save_at_turn_10_100_500() {
    let state = temp("at-turn");
    let project = state.join("proj");
    std::fs::create_dir_all(&project).unwrap();
    let key_text = session_file::project_key(&project);
    for turns in [10, 100, 500] {
        let saved = session_of(&key_text, 5_000 + turns as u64, turns);
        let path = session_file::new_session_file(&state, &project, 5_000 + turns as u64);
        let mut rev = None;
        let mut times = (0..10)
            .map(|_| { let t = Instant::now(); rev = Some(session_file::save(&state, &path, &saved, rev).unwrap().rev); t.elapsed() })
            .collect::<Vec<_>>();
        times.sort();
        eprintln!("PERF save at turn {turns}: best {:?}, median {:?}", times[0], times[5]);
    }
}
