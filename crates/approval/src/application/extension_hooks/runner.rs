//! Running hook commands: the child process, its stdin and bounded stderr, the timeout.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Event, Hooks, Outcome};

pub(super) fn clip(command: &str) -> String {
    let one_line = command.lines().next().unwrap_or("");
    if one_line.chars().count() > 50 {
        format!("{}...", one_line.chars().take(47).collect::<String>())
    } else {
        one_line.to_string()
    }
}

pub(super) enum Ran {
    Exited { code: i32, stderr: String },
    TimedOut,
    NotStarted(String),
}

/// How much of a hook's stderr is kept.
pub(super) const STDERR_LIMIT: usize = 64 * 1024;

/// The gathered stderr as text: cut at a character boundary, and marked when it was cut (the
/// reader keeps one byte past the limit to tell).
pub(super) fn kept_text(bytes: &[u8]) -> String {
    if bytes.len() <= STDERR_LIMIT {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let cut = &bytes[..STDERR_LIMIT];
    let end = match std::str::from_utf8(cut) {
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        _ => STDERR_LIMIT,
    };
    let mut text = String::from_utf8_lossy(&cut[..end]).into_owned();
    text.push_str("…(cut)");
    text
}

/// The hook's command line through the platform's shell: `sh -c`, `cmd /C` on Windows. The same
/// shape as `kael_shared::infrastructure::platform::shell`, kept here because this layer may not
/// reach that one (the architecture test).
fn shell(script: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new("cmd");
        cmd.args(["/D", "/S", "/C"]).raw_arg(format!("\"{script}\""));
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(script);
        cmd
    }
}

/// Stop the hook and everything it started: its process group on Unix (made with
/// `process_group(0)` below), its process tree on Windows.
fn kill_tree(pid: u32) {
    #[cfg(unix)]
    if let Some(target) = i32::try_from(pid).ok().filter(|p| *p > 0).map(|p| -p) {
        // SAFETY: plain `kill(2)` on a negative pid: the process group made below.
        unsafe {
            libc::kill(target, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

pub(super) fn run_command(command: &str, dir: &Path, input: &str, event: Event, tool: Option<&str>, timeout: Duration) -> Ran {
    let mut cmd = shell(command);
    cmd.current_dir(dir)
        .env("KAEL_HOOK_EVENT", event.as_str())
        .env("KAEL_HOOK_TOOL", tool.unwrap_or(""))
        .env("JEV_HOOK_EVENT", event.as_str())
        .env("JEV_HOOK_TOOL", tool.unwrap_or(""))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Ran::NotStarted(e.to_string()),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let input = input.to_string();
        std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
    }
    let written = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
    let (sent, received) = std::sync::mpsc::channel::<()>();
    if let Some(mut s) = child.stderr.take() {
        let written = written.clone();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            loop {
                let n = match std::io::Read::read(&mut s, &mut chunk) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                if let Ok(mut w) = written.lock() {
                    let room = (STDERR_LIMIT + 1).saturating_sub(w.len());
                    w.extend_from_slice(&chunk[..n.min(room)]);
                }
            }
            let _ = sent.send(());
        });
    } else {
        drop(sent);
    }
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                kill_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return Ran::TimedOut;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Ran::NotStarted(e.to_string()),
        }
    };
    let _ = received.recv_timeout(Duration::from_millis(500));
    let stderr = written.lock().map(|w| kept_text(&w)).unwrap_or_default();
    Ran::Exited { code: status.code().unwrap_or(-1), stderr }
}

/// Run `pre_tool` hooks off the async runtime's threads; the refusal text when one refused.
pub async fn refusal_for(hooks: &Arc<Hooks>, tool: &str, summary: &str) -> Option<Outcome> {
    if hooks.is_empty() {
        return None;
    }
    let (hooks, tool, summary) = (hooks.clone(), tool.to_string(), summary.to_string());
    tokio::task::spawn_blocking(move || hooks.run(Event::PreTool, Some(&tool), Some(&summary))).await.ok()
}

/// Run hooks for an event nobody waits for: on their own thread, results dropped.
pub fn fire(hooks: &Arc<Hooks>, event: Event, tool: Option<&str>, summary: Option<&str>) {
    if hooks.is_empty() {
        return;
    }
    let (hooks, tool, summary) = (hooks.clone(), tool.map(str::to_string), summary.map(str::to_string));
    std::thread::spawn(move || {
        hooks.run(event, tool.as_deref(), summary.as_deref());
    });
}
