//! Timing of the git work one turn costs, on a repository with 5,000 tracked files.
//! Run: `cargo test --release -p kael-changes turn_overhead -- --ignored --nocapture`.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::domain::turn_activity::TurnActivity;
use crate::infrastructure::git_working_tree::{snapshot, summarize_turn};
use crate::test_support::Scratch;
use kael_testkit::git_repo::{git as run_git, init_with_commit};

fn big_repo() -> Scratch {
    let s = Scratch::new("perf");
    init_with_commit(s.path(), &[(".gitignore", "*.log\n")]);
    for i in 0..5000 {
        s.write(&format!("d{}/e{}/f{}.txt", i % 20, i % 7, i), &format!("line {i}\nsecond\n"));
    }
    run_git(s.path(), &["add", "-A"]);
    run_git(s.path(), &["commit", "-q", "-m", "files"]);
    for i in 0..50 {
        s.write(&format!("loose/u{i}.txt"), "untracked\n");
    }
    s
}

fn one_turn(dir: &Path, n: u32) -> Duration {
    let started = Instant::now();
    let before = snapshot(dir).unwrap();
    for i in 0..5 {
        std::fs::write(dir.join(format!("d{i}/e{i}/f{i}.txt")), format!("changed {n}\nsecond\n")).unwrap();
    }
    std::fs::write(dir.join(format!("made-{n}.txt")), "new\n").unwrap();
    let after = snapshot(dir).unwrap();
    let sum = summarize_turn(dir, &before, &after, &TurnActivity::default()).unwrap();
    assert_eq!(sum.files.len(), 6);
    started.elapsed()
}

#[test]
#[ignore]
fn turn_overhead() {
    let s = big_repo();
    let mut times: Vec<Duration> = (0..7).map(|n| one_turn(s.path(), n)).collect();
    times.sort();
    println!("turn overhead on 5000 files: best {:?}, median {:?}", times[0], times[times.len() / 2]);
}

/// Spawns per turn, counted by a `git` shim first on PATH that logs each argv.
#[test]
#[ignore]
fn turn_spawns() {
    let s = big_repo();
    let shim = Scratch::new("shim");
    let log = shim.path().join("log");
    let real = String::from_utf8(std::process::Command::new("sh").args(["-c", "command -v git"]).output().unwrap().stdout).unwrap();
    let script = format!("#!/bin/sh\necho \"$*\" >> {}\nexec {} \"$@\"\n", log.display(), real.trim());
    let bin = shim.path().join("git");
    std::fs::write(&bin, script).unwrap();
    std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", shim.path().display(), std::env::var("PATH").unwrap());
    std::env::set_var("PATH", path);
    one_turn(s.path(), 100);
    let text = std::fs::read_to_string(&log).unwrap();
    println!("git spawns per turn: {}", text.lines().count());
    for l in text.lines() {
        println!("  {}", l.chars().take(150).collect::<String>());
    }
}
