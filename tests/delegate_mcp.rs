//! The program `delegate_mcp` itself, as a planner runs it.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A planner keeps the program's input open while it waits for an answer, so the program has to end
/// by itself: only then does the planner learn that no answer comes.
#[test]
fn the_program_ends_when_its_daemon_dies_though_the_planner_still_listens() {
    let home = kael_testkit::scratch_dir::scratch_dir("root", "delegate-daemon-dies");
    let state = home.join("state");
    let mut planner = Command::new(env!("CARGO_BIN_EXE_delegate_mcp"))
        .args(["--conversation", "170-1", "--dir"])
        .arg(&home)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", &home)
        .env("XDG_STATE_HOME", &state)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = planner.stdin.take().unwrap();
    writeln!(input, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#).unwrap();
    let mut answer = String::new();
    BufReader::new(planner.stdout.take().unwrap()).read_line(&mut answer).unwrap();
    assert!(answer.contains("kael-delegate"), "{answer}");

    let address = std::fs::read_dir(state.join("kael")).unwrap().flatten().map(|f| f.path()).find(|p| {
        p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("delegate-daemon-") && n.ends_with(".json"))
    });
    let address: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(address.expect("a daemon answered")).unwrap()).unwrap();
    assert!(Command::new("kill").args(["-9", &address["pid"].to_string()]).status().unwrap().success());

    let deadline = Instant::now() + Duration::from_secs(10);
    while planner.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = planner.kill();
            panic!("the program still runs 10 s after its daemon died");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(input);
}
