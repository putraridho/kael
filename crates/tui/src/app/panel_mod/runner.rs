//! Running a panel's program off the screen's thread: one run at a time, the newest snapshot
//! only, at most one run every [`GAP`], each stopped after [`TIMEOUT`] with everything it
//! started. The screen never waits on a panel: it offers a snapshot and later takes what came
//! back.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::found::{program, PanelDef};

/// How long one run may take before it is stopped.
pub const TIMEOUT: Duration = Duration::from_secs(1);
/// The least time from the start of one run to the start of the next.
pub const GAP: Duration = Duration::from_millis(750);
/// The most output kept from one run; the rest is not read.
pub const OUTPUT_MOST: usize = 64 * 1024;
/// The most of stderr kept, for the reason a run failed.
const STDERR_MOST: usize = 2 * 1024;

/// What one run came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// It exited 0; what it printed (cut at [`OUTPUT_MOST`]).
    Printed(String),
    /// Why it did not: it could not start, took too long, or exited with an error.
    Failed(String),
}

#[derive(Default)]
struct State {
    /// The next snapshot to run on; a newer one replaces it.
    next: Option<String>,
    running: bool,
    done: Vec<Outcome>,
    quit: bool,
}

/// One panel's runs, on a thread of their own while it lives.
pub struct Runner {
    shared: Arc<(Mutex<State>, Condvar)>,
}

impl Runner {
    /// Start the thread that runs `def` on the snapshots it is offered.
    pub fn start(def: PanelDef) -> Self {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let theirs = shared.clone();
        let spawned = std::thread::Builder::new().name(format!("panel-{}", def.name)).spawn(move || serve(&def, &theirs));
        if let Err(e) = spawned {
            if let Ok(mut s) = shared.0.lock() {
                s.done.push(Outcome::Failed(format!("could not start its thread: {e}")));
            }
        }
        Self { shared }
    }

    /// Run on `input` as soon as the last run is over and [`GAP`] has passed.
    pub fn offer(&self, input: String) {
        let (lock, wake) = &*self.shared;
        if let Ok(mut s) = lock.lock() {
            s.next = Some(input);
            wake.notify_all();
        }
    }

    /// What the runs since the last call came to, oldest first.
    pub fn take(&self) -> Vec<Outcome> {
        self.shared.0.lock().map(|mut s| std::mem::take(&mut s.done)).unwrap_or_default()
    }

    /// A run is going or waits to go, or its outcome has not been taken: the screen should
    /// look again soon.
    pub fn busy(&self) -> bool {
        self.shared.0.lock().is_ok_and(|s| s.running || s.next.is_some() || !s.done.is_empty())
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        let (lock, wake) = &*self.shared;
        if let Ok(mut s) = lock.lock() {
            s.quit = true;
            s.next = None;
            wake.notify_all();
        }
    }
}

fn serve(def: &PanelDef, shared: &(Mutex<State>, Condvar)) {
    let (lock, wake) = shared;
    let mut last_start: Option<Instant> = None;
    loop {
        let input = {
            let Ok(mut s) = lock.lock() else { return };
            loop {
                if s.quit {
                    return;
                }
                let wait = last_start.map_or(Duration::ZERO, |at| GAP.saturating_sub(at.elapsed()));
                if s.next.is_some() && wait.is_zero() {
                    break;
                }
                let pause = if s.next.is_some() { wait } else { Duration::from_secs(3600) };
                s = match wake.wait_timeout(s, pause) {
                    Ok((s, _)) => s,
                    Err(_) => return,
                };
            }
            s.running = true;
            s.next.take().unwrap_or_default()
        };
        last_start = Some(Instant::now());
        let outcome = run_once(def, &input, TIMEOUT);
        let Ok(mut s) = lock.lock() else { return };
        s.running = false;
        if s.quit {
            return;
        }
        s.done.push(outcome);
    }
}

/// Everything read from a pipe until it closes, of which the first `most` bytes are kept. The
/// rest is read and dropped, so a program that prints a little too much is not stopped by a
/// closed pipe; one that never stops printing runs into the timeout.
fn read_some(mut pipe: impl Read, most: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => kept.extend_from_slice(&chunk[..n.min(most - kept.len())]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    kept
}

/// Text from bytes, cut back to the last whole character.
fn text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned(),
        Err(_) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Stop the panel's program and everything it started: its process group on Unix, its
/// process tree on Windows.
fn stop_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    if let Some(group) = i32::try_from(child.id()).ok().filter(|p| *p > 0) {
        // SAFETY: `kill(2)` on the negated id of the process group the child leads (made with `process_group(0)`).
        unsafe {
            libc::kill(-group, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill").args(["/PID", &child.id().to_string(), "/T", "/F"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Run `def` once with `input` on its stdin, in its folder, for at most `timeout`.
pub fn run_once(def: &PanelDef, input: &str, timeout: Duration) -> Outcome {
    let mut cmd = Command::new(program(def));
    cmd.args(&def.command[1..]).current_dir(&def.dir).env("KAEL_PANEL", &def.name).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Outcome::Failed(format!("could not start `{}`: {e}", def.command[0])),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let input = input.to_string();
        std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
    }
    let (sent, got) = std::sync::mpsc::channel();
    if let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) {
        let sent_err = sent.clone();
        std::thread::spawn(move || {
            let _ = sent.send((true, read_some(out, OUTPUT_MOST)));
        });
        std::thread::spawn(move || {
            let _ = sent_err.send((false, read_some(err, STDERR_MOST)));
        });
    }
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                stop_tree(&mut child);
                return Outcome::Failed(format!("took longer than {}s", timeout.as_secs_f32()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => {
                stop_tree(&mut child);
                return Outcome::Failed(e.to_string());
            }
        }
    };
    let (mut out, mut err) = (None, None);
    let left = timeout.saturating_sub(started.elapsed()).max(Duration::from_millis(100));
    while out.is_none() || err.is_none() {
        match got.recv_timeout(left) {
            Ok((true, bytes)) => out = Some(bytes),
            Ok((false, bytes)) => err = Some(bytes),
            Err(_) => break,
        }
    }
    if status.success() {
        return match out {
            Some(bytes) => Outcome::Printed(text(&bytes)),
            None => {
                stop_tree(&mut child);
                Outcome::Failed("something it started kept its output open".into())
            }
        };
    }
    let why = err.map(|e| text(&e)).and_then(|e| e.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.chars().filter(|c| !c.is_control()).take(80).collect::<String>()));
    let code = status.code().map_or_else(|| "was stopped by a signal".to_string(), |c| format!("exited with {c}"));
    Outcome::Failed(match why {
        Some(why) => format!("{code}: {why}"),
        None => code,
    })
}
