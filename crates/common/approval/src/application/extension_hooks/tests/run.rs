use super::*;
use crate::application::extension_hooks::runner::{kept_text, run_command, refusal_for, Ran, STDERR_LIMIT};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// About five seconds and one second of waiting in `cmd` (which has no `sleep`), output dropped.
#[cfg(windows)]
const LONG_WAIT: &str = "ping -n 6 127.0.0.1 >nul";
#[cfg(windows)]
const SHORT_WAIT: &str = "ping -n 2 127.0.0.1 >nul";

#[test]
fn a_status_2_pre_tool_hook_refuses_with_what_it_said() {
    let dir = temp("refuse");
    #[cfg(not(windows))]
    let h = hooks_with(&dir, r#"{"hooks":[{"event":"pre_tool","tool":"Bash","run":"echo no rm please >&2; exit 2"}]}"#);
    #[cfg(windows)]
    let h = hooks_with(&dir, r#"{"hooks":[{"event":"pre_tool","tool":"Bash","run":"echo no rm please>&2& exit 2"}]}"#);
    let out = h.run(Event::PreTool, Some("Bash"), Some("rm -rf /"));
    assert_eq!(out.refused.as_deref(), Some("no rm please"));
    assert_eq!(h.run(Event::PreTool, Some("Read"), Some("a.txt")), Outcome::default());
    assert_eq!(h.run(Event::PostTool, Some("Bash"), None), Outcome::default());
}

#[test]
fn the_event_arrives_as_json_on_stdin_and_in_the_environment() {
    let dir = temp("payload");
    #[cfg(not(windows))]
    let run = format!("cat > {0}/stdin.json; echo \"$KAEL_HOOK_EVENT:$KAEL_HOOK_TOOL $JEV_HOOK_EVENT:$JEV_HOOK_TOOL\" > {0}/env.txt", dir.display());
    #[cfg(windows)]
    let run = format!("more > \"{0}\\stdin.json\"& echo %KAEL_HOOK_EVENT%:%KAEL_HOOK_TOOL% %JEV_HOOK_EVENT%:%JEV_HOOK_TOOL%> \"{0}\\env.txt\"", dir.display());
    let h = hooks_with(&dir, &serde_json::json!({"hooks":[{"event":"post_tool","run":run}]}).to_string());
    assert_eq!(h.run(Event::PostTool, Some("Edit"), Some("src/a.rs")), Outcome::default());
    let stdin = std::fs::read_to_string(dir.join("stdin.json")).unwrap();
    assert!(stdin.contains(r#""event":"post_tool""#) && stdin.contains(r#""tool":"Edit""#) && stdin.contains("src/a.rs"), "{stdin}");
    assert_eq!(std::fs::read_to_string(dir.join("env.txt")).unwrap().trim(), "post_tool:Edit post_tool:Edit");
}

#[test]
fn failures_and_timeouts_warn_but_do_not_refuse() {
    let dir = temp("warn");
    let h = hooks_with(&dir, r#"{"hooks":[{"event":"turn_end","run":"exit 3"},{"event":"turn_end","run":"sleep 5","timeout_secs":0},{"event":"post_tool","run":"exit 2"}]}"#);
    let out = h.run(Event::TurnEnd, None, None);
    assert_eq!(out.refused, None);
    assert_eq!(out.warnings.len(), 2, "{:?}", out.warnings);
    assert!(out.warnings[0].contains("status 3") && out.warnings[1].contains("was stopped"));
    let post = h.run(Event::PostTool, Some("Bash"), None);
    assert_eq!((post.refused, post.warnings.len()), (None, 1));
}

#[test]
fn a_hook_that_leaves_a_background_process_does_not_hold_the_turn() {
    let dir = temp("background");
    #[cfg(not(windows))]
    let h = hooks_with(&dir, r#"{"hooks":[{"event":"turn_end","run":"sleep 5 &"}]}"#);
    #[cfg(windows)]
    let h = hooks_with(&dir, &serde_json::json!({"hooks":[{"event":"turn_end","run":format!("start /b \"\" {LONG_WAIT}")}]}).to_string());
    let started = Instant::now();
    let out = h.run(Event::TurnEnd, None, None);
    assert_eq!(out, Outcome::default());
    assert!(started.elapsed() < Duration::from_secs(3), "waited {:?} for a background process", started.elapsed());
}

#[test]
fn a_refusal_keeps_its_reason_when_a_background_process_holds_stderr() {
    let dir = temp("background-refusal");
    #[cfg(not(windows))]
    let h = hooks_with(&dir, r#"{"hooks":[{"event":"pre_tool","run":"echo no rm please >&2; sleep 5 & exit 2"}]}"#);
    #[cfg(windows)]
    let h = hooks_with(&dir, &serde_json::json!({"hooks":[{"event":"pre_tool","run":format!("echo no rm please>&2& start /b \"\" {LONG_WAIT}& exit 2")}]}).to_string());
    let started = Instant::now();
    let out = h.run(Event::PreTool, Some("Bash"), Some("rm -rf /"));
    assert!(out.refused.as_deref().is_some_and(|r| r.contains("no rm please")), "{out:?}");
    assert!(started.elapsed() < Duration::from_secs(3), "waited {:?}", started.elapsed());
}

#[test]
fn long_stderr_is_cut_at_a_character_and_marked() {
    assert_eq!(kept_text(b"short"), "short");
    let mut bytes = format!("x{}", "é".repeat(STDERR_LIMIT)).into_bytes();
    bytes.truncate(STDERR_LIMIT + 1);
    let kept = kept_text(&bytes);
    assert!(kept.ends_with("é…(cut)") && !kept.contains('\u{FFFD}'));
    let mut bad = vec![b'a'; STDERR_LIMIT + 1];
    bad[STDERR_LIMIT - 1] = 0xFF;
    assert!(kept_text(&bad).ends_with("\u{FFFD}…(cut)"));
}

#[test]
fn a_timeout_stops_what_the_hook_started() {
    let dir = temp("tree");
    let marker = dir.join("survived");
    #[cfg(not(windows))]
    let cmd = format!("(sleep 1; touch {}) & sleep 5", marker.display());
    #[cfg(windows)]
    let cmd = format!("start /b \"\" cmd /c \"{SHORT_WAIT}& type nul> {}\"& {LONG_WAIT}", marker.display());
    let ran = run_command(&cmd, &dir, "", Event::TurnEnd, None, Duration::from_millis(200));
    assert!(matches!(ran, Ran::TimedOut));
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!marker.exists(), "a process the hook started outlived its timeout");
}

#[test]
fn a_hook_that_never_reads_a_large_input_still_times_out() {
    let dir = temp("unread-input");
    let input = "x".repeat(1 << 20);
    let started = Instant::now();
    let ran = run_command("sleep 5", &dir, &input, Event::PostTool, None, Duration::from_millis(300));
    assert!(matches!(ran, Ran::TimedOut));
    assert!(started.elapsed() < Duration::from_secs(3), "waited {:?} on the input pipe", started.elapsed());
}

#[tokio::test]
async fn the_async_helper_returns_the_refusal() {
    let dir = temp("async");
    let h = Arc::new(hooks_with(&dir, r#"{"hooks":[{"event":"pre_tool","run":"exit 2"}]}"#));
    let out = refusal_for(&h, "Bash", "ls").await.unwrap();
    assert!(out.refused.unwrap().contains("refused by the hook"));
    assert!(refusal_for(&Arc::new(Hooks::none(&dir)), "Bash", "ls").await.is_none());
}

#[test]
fn a_needs_you_hook_is_read_and_runs_for_its_tool() {
    let dir = temp("needs-you");
    #[cfg(not(windows))]
    let run = format!("cat > {0}/stdin.json", dir.display());
    #[cfg(windows)]
    let run = format!("more > \"{0}\\stdin.json\"", dir.display());
    let h = hooks_with(&dir, &serde_json::json!({"hooks":[{"event":"needs_you","tool":"Bash","run":run}]}).to_string());
    assert_eq!(h.run(Event::NeedsYou, Some("Edit"), Some("w1: Edit a.rs")), Outcome::default());
    assert!(!dir.join("stdin.json").exists(), "a hook for Bash does not run for an Edit");
    assert_eq!(h.run(Event::NeedsYou, Some("Bash"), Some("w2: Bash rm -rf target")), Outcome::default());
    let stdin = std::fs::read_to_string(dir.join("stdin.json")).unwrap();
    assert!(stdin.contains(r#""event":"needs_you""#) && stdin.contains("w2: Bash rm -rf target"), "{stdin}");
}
