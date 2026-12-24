//! A worker turn run end to end through [`crate::run_turn_steered`] against a stand-in
//! `claude` that speaks Claude Code's stream-json the way 2.1 does with
//! `--input-format stream-json --replay-user-messages`: it reads user lines on stdin, echoes
//! each one back with `isReplay`, and stays up reading stdin after its result until stdin
//! closes. The parts tested elsewhere one at a time (flags, the stdin line, the replay parse,
//! the pump) are tested here together, as a worker runs them.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::*;
use crate::{Steering, TurnOutcome};

const INIT: &str = r#"{"type":"system","subtype":"init","session_id":"s1","tools":[],"model":"m"}"#;
const WORKING: &str = r#"{"type":"assistant","parent_tool_use_id":null,"session_id":"s1","message":{"id":"m1","content":[{"type":"text","text":"working"}]}}"#;
const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"result":"done","session_id":"s1","usage":{"input_tokens":1,"output_tokens":1}}"#;
/// How the stand-in replays a user line it read: Claude Code's own shape, `isReplay` added.
const REPLAY: &str = r#"sed 's/^{/{"isReplay":true,"parent_tool_use_id":null,"session_id":"s1",/'"#;

/// Writes `body` as an executable `claude` in a fresh folder; its arguments land in `args`.
fn stand_in(name: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jev-steered-claude-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("claude");
    let script = format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n{body}\n", dir.join("args").display());
    std::fs::write(&bin, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

fn worker(bin: &std::path::Path) -> ClaudeBackend {
    ClaudeBackend { bin: bin.to_string_lossy().into_owned(), ..backend() }.steering_only()
}

/// Runs one turn, sending `message` the moment the model's first words arrive (mid-turn,
/// as a person watching would), and returns the result with every message reported taken.
async fn run(backend: &ClaudeBackend, message: Option<&str>) -> (Result<TurnOutcome, crate::TurnError>, Vec<String>, Duration) {
    let (tx, rx) = mpsc::unbounded_channel::<String>();
    let mut pending = message.map(String::from);
    let mut taken = Vec::new();
    let started = Instant::now();
    let result = {
        let mut on_event = |e: &Event| match e {
            Event::Steered(t) => taken.push(t.clone()),
            Event::Text(_) | Event::TextDelta(_) => {
                if let Some(m) = pending.take() {
                    tx.send(m).unwrap();
                }
            }
            _ => {}
        };
        let prepare = |t: &str| Some(t.to_string());
        crate::run_turn_steered(backend, &req(None), Duration::from_secs(10), &mut on_event, &crate::NoApprover, Some(Steering { rx, prepare: &prepare })).await
    };
    (result, taken, started.elapsed())
}

#[tokio::test]
async fn a_claude_worker_takes_a_message_mid_turn_and_reports_it_taken() {
    let body = format!(
        "read -r prompt\necho '{INIT}'\necho \"$prompt\" | {REPLAY}\necho '{WORKING}'\nread -r msg\necho \"$msg\" | {REPLAY}\necho '{RESULT}'\ncat >/dev/null"
    );
    let bin = stand_in("mid-turn", &body);
    let (result, taken, took) = run(&worker(&bin), Some("also run the tests")).await;
    assert_eq!(result.expect("the turn ends with its result").text, "done");
    assert_eq!(taken, vec!["also run the tests".to_string()], "the message is reported once, and the replayed prompt is not");
    assert!(took < Duration::from_secs(5), "stdin closes at the result, so the CLI waiting on it exits ({took:?})");
    let args = std::fs::read_to_string(bin.with_file_name("args")).unwrap();
    assert!(args.contains("--input-format\nstream-json"), "{args}");
    assert!(args.contains("--replay-user-messages"), "{args}");
    assert!(!args.contains("--permission-prompt-tool"), "a worker never asks the host: {args}");
}

#[tokio::test]
async fn a_claude_worker_nobody_messages_still_ends_at_its_result() {
    let body = format!("read -r prompt\necho '{INIT}'\necho \"$prompt\" | {REPLAY}\necho '{WORKING}'\necho '{RESULT}'\ncat >/dev/null");
    let bin = stand_in("quiet", &body);
    let (result, taken, took) = run(&worker(&bin), None).await;
    assert_eq!(result.unwrap().text, "done");
    assert!(taken.is_empty(), "the prompt's own replay is not a message: {taken:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
}

#[tokio::test]
async fn the_prompt_goes_in_as_a_stream_json_user_line() {
    let body = format!("read -r prompt\nprintf '%s\\n' \"$prompt\" > \"$(dirname \"$0\")/prompt\"\necho '{INIT}'\necho '{RESULT}'\ncat >/dev/null");
    let bin = stand_in("prompt", &body);
    let (result, _, _) = run(&worker(&bin), None).await;
    result.unwrap();
    let line = std::fs::read_to_string(bin.with_file_name("prompt")).unwrap();
    let v: Value = serde_json::from_str(line.trim()).expect("one JSON line");
    assert_eq!(v["type"], "user");
    assert_eq!(v["message"]["role"], "user");
    assert!(v.to_string().contains("hi"), "{v}");
}

#[tokio::test]
async fn a_message_that_comes_after_the_result_is_not_reported() {
    let body = format!("read -r prompt\necho '{INIT}'\necho '{WORKING}'\nsleep 0.3\necho '{RESULT}'\ncat >/dev/null");
    let bin = stand_in("late", &body);
    let (result, taken, _) = run(&worker(&bin), Some("too late")).await;
    assert_eq!(result.unwrap().text, "done");
    assert!(taken.is_empty(), "{taken:?}");
}
