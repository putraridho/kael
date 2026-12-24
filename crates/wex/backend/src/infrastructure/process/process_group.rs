//! Stopping a CLI together with everything it started.
//!
//! A CLI is asked to end first (SIGTERM to its process group) and only killed when it has not
//! ended after [`GRACE`]. The order matters: Claude Code runs each shell command in a session of
//! its own, outside the group, and ends it when it is told to end itself. Killed at once, it
//! leaves the command running to its end behind a turn that says it stopped.

use std::collections::BTreeSet;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use kael_shared::infrastructure::platform;
use tokio::process::{Child, ChildStdout};
use tokio::sync::watch;

/// How long a CLI has to end by itself. Claude Code takes about 0.2s, and 1.5s when the command
/// it runs ignores the request and it kills it.
const GRACE: Duration = Duration::from_secs(3);

/// How long a killed CLI may take to be gone.
const REAP: Duration = Duration::from_millis(500);

/// How often a CLI that was asked to end is looked at.
const LOOK: Duration = Duration::from_millis(10);

/// How many stopped CLIs have not ended yet.
static ENDING: LazyLock<watch::Sender<usize>> = LazyLock::new(|| watch::Sender::new(0));

/// Resolves once every CLI that was stopped has ended, at the latest a moment after [`GRACE`].
/// Whoever drops a running turn waits here before saying that it stopped, or before starting the
/// next one in the same folder: until then its last command may still be writing.
pub async fn stops_ended() {
    let mut ending = ENDING.subscribe();
    let _ = tokio::time::timeout(GRACE + Duration::from_secs(1), ending.wait_for(|n| *n == 0)).await;
}

/// [`stops_ended`] for a thread that may block.
pub fn wait_until_stops_ended() {
    let started = Instant::now();
    while *ENDING.borrow() > 0 && started.elapsed() < GRACE + Duration::from_secs(1) {
        std::thread::sleep(LOOK);
    }
}

/// The CLIs this process runs, by process id.
static RUNNING: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

fn running() -> MutexGuard<'static, BTreeSet<u32>> {
    RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Tell every running CLI to end, for a process that is ending itself and drops nothing: when
/// its terminal window is closed, the turn must not go on changing files with nobody watching.
pub fn end_all() {
    for pid in running().iter() {
        if cfg!(windows) {
            platform::kill_tree(*pid);
        } else {
            platform::ask_tree_to_end(*pid);
        }
    }
}

/// A command that is not a turn's, told to end by [`end_all`] while this lives.
pub(in crate::infrastructure) struct Registered(u32);

impl Registered {
    pub(in crate::infrastructure) fn new(pid: u32) -> Self {
        running().insert(pid);
        Self(pid)
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        running().remove(&self.0);
    }
}

/// One stopped CLI that has not ended yet, counted in [`ENDING`].
struct Ending;

impl Ending {
    fn begin() -> Self {
        ENDING.send_modify(|n| *n += 1);
        Self
    }
}

impl Drop for Ending {
    fn drop(&mut self) {
        ENDING.send_modify(|n| *n -= 1);
    }
}

/// Owns a running CLI in its own process group (on Windows, its process tree). The CLIs spawn
/// helpers (shells, test runs, MCP servers) and killing the direct child does not reach them, so
/// when the turn ends badly or is cancelled (the future dropped) the CLI and its group are
/// stopped. A turn that finished cleanly [`let_go`](Self::let_go)s of it: background work an
/// agent started on purpose is not ours to kill.
pub(super) struct RunningCli {
    /// `None` once the CLI is stopped or let go.
    child: Option<Child>,
    /// Its process id, which `child` forgets when it has ended. What it started may still run.
    pid: Option<u32>,
    output: Output,
}

impl RunningCli {
    pub(super) fn new(child: Child, stdout: &ChildStdout) -> Self {
        running().extend(child.id());
        Self { pid: child.id(), child: Some(child), output: Output::of(stdout) }
    }

    /// Wait up to `limit` for the CLI to end by itself. `None` when it did not.
    pub(super) async fn ended(&mut self, limit: Duration) -> Option<std::process::ExitStatus> {
        tokio::time::timeout(limit, self.child.as_mut()?.wait()).await.ok()?.ok()
    }

    /// Leave what the CLI started running.
    pub(super) fn let_go(&mut self) {
        self.child = None;
        self.forget();
    }

    fn forget(&self) {
        if let Some(pid) = self.pid {
            running().remove(&pid);
        }
    }

    /// Stop the CLI and wait until it has ended.
    pub(super) async fn stop(mut self) {
        if let Some(done) = self.stop_in_background() {
            let _ = done.await;
        }
    }

    /// Stop the CLI on a thread of its own, since a drop cannot wait. The request to end goes
    /// out before this returns; the receiver resolves when the CLI has ended. A turn that has its
    /// answer does not wait for it.
    pub(super) fn stop_in_background(&mut self) -> Option<tokio::sync::oneshot::Receiver<()>> {
        let (mut child, pid) = (self.child.take()?, self.pid?);
        self.forget();
        let ending = Ending::begin();
        let mut output = std::mem::take(&mut self.output);
        let (ended, done) = tokio::sync::oneshot::channel::<()>();
        platform::ask_tree_to_end(pid);
        let waiting = std::thread::Builder::new().name("stop-cli".into()).spawn(move || {
            let (_ending, _ended) = (ending, ended);
            if cfg!(unix) {
                wait_for_end(&mut child, &mut output, GRACE);
            }
            platform::kill_tree(pid);
            wait_for_end(&mut child, &mut output, REAP);
        });
        if waiting.is_err() {
            platform::kill_tree(pid);
        }
        Some(done)
    }
}

impl Drop for RunningCli {
    fn drop(&mut self) {
        let _ = self.stop_in_background();
    }
}

/// Block until `child` has ended, for at most `limit`, reading what it still prints.
fn wait_for_end(child: &mut Child, output: &mut Output, limit: Duration) {
    let started = Instant::now();
    while started.elapsed() < limit && matches!(child.try_wait(), Ok(None)) {
        output.discard();
        std::thread::sleep(LOOK);
    }
}

/// A second handle on a CLI's stdout. Whoever read it is gone once the turn is dropped, and Claude
/// Code told to end waits 2s for a reader that closed the pipe, so it is read until the CLI ends.
#[derive(Default)]
struct Output(#[cfg(unix)] Option<std::fs::File>);

impl Output {
    #[cfg(unix)]
    fn of(stdout: &ChildStdout) -> Self {
        use std::os::fd::AsFd;
        Self(stdout.as_fd().try_clone_to_owned().ok().map(std::fs::File::from))
    }

    #[cfg(not(unix))]
    fn of(_: &ChildStdout) -> Self {
        Self()
    }

    /// Read what is there. The pipe does not block: tokio opened it.
    fn discard(&mut self) {
        #[cfg(unix)]
        if let Some(pipe) = &mut self.0 {
            use std::io::Read;
            let mut bytes = [0u8; 16 << 10];
            (0..64).take_while(|_| matches!(pipe.read(&mut bytes), Ok(n) if n > 0)).for_each(drop);
        }
    }
}

/// Whether any process in process group `pgid` is still alive: how a front end tells that a
/// group a turn left running (see `left_running`) has finished.
#[cfg(unix)]
pub fn process_group_alive(pgid: u32) -> bool {
    let Ok(pgid) = i32::try_from(pgid) else {
        return false;
    };
    if pgid <= 0 {
        return false;
    }
    // SAFETY: signal 0 delivers nothing; negative pgid queries the process group.
    unsafe { libc::kill(-pgid, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
}

/// Non-Unix platforms do not track process groups here.
#[cfg(not(unix))]
pub fn process_group_alive(_pgid: u32) -> bool {
    false
}

/// Alive means running: a killed process that nobody has reaped yet is a zombie, which
/// `kill(pid, 0)` still reports as there. Unix only, like the process groups it tests.
#[cfg(all(any(test, feature = "testing"), unix))]
pub fn process_alive(pid: i32) -> bool {
    // SAFETY: signal 0 delivers nothing; it only asks whether the process exists.
    let exists = unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    exists && !is_zombie(pid)
}

/// Linux: the state letter in `/proc/<pid>/stat` (after the `(name)`, which may hold spaces).
#[cfg(all(any(test, feature = "testing"), target_os = "linux"))]
fn is_zombie(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|stat| stat.rsplit(')').next().unwrap_or("").trim_start().starts_with('Z'))
}

/// macOS and the BSDs have no `/proc`: ask `ps` for the state.
#[cfg(all(any(test, feature = "testing"), unix, not(target_os = "linux")))]
fn is_zombie(pid: i32) -> bool {
    std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim_start().starts_with('Z'))
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::process_alive as alive;
    #[cfg(unix)]
    use std::time::Duration;

    #[cfg(unix)]
    #[test]
    fn process_alive_tells_running_from_zombie_from_gone() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        assert!(alive(pid), "a running process is alive");
        assert!(alive(std::process::id() as i32), "so is this one");
        child.kill().unwrap();
        for _ in 0..200 {
            if !alive(pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!alive(pid), "a zombie is not alive");
        child.wait().unwrap();
        assert!(!alive(pid), "a reaped process is gone");
    }

    #[cfg(unix)]
    #[test]
    fn process_group_alive_reports_whether_any_process_remains() {
        use std::os::unix::process::CommandExt;
        assert!(!super::process_group_alive(0));
        let mut child = std::process::Command::new("sleep");
        child.arg("30").process_group(0);
        let mut child = child.spawn().unwrap();
        let pgid = child.id();
        assert!(super::process_group_alive(pgid));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!super::process_group_alive(pgid));
    }
}
