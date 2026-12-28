//! Real process liveness: `/proc` where there is one, else `kill -0`.

#[cfg(not(windows))]
use std::path::Path;
#[cfg(not(windows))]
use std::process::{Command, Stdio};

use crate::application::ports::Liveness;
use crate::domain::worker::Owner;

/// The state letter of `pid` and its start time in clock ticks since boot: fields 3 and 22 of
/// `/proc/<pid>/stat`, counted after the `)` that ends the command name (which may itself hold
/// spaces).
fn proc_stat(pid: u32) -> Option<(char, u64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    let state = fields.next()?.chars().next()?;
    Some((state, fields.nth(18)?.parse().ok()?))
}

fn proc_start(pid: u32) -> Option<u64> {
    proc_stat(pid).map(|(_, start)| start)
}

/// Ended, and only not yet waited for by its parent.
#[cfg(not(windows))]
fn is_zombie(pid: u32) -> bool {
    proc_stat(pid).is_some_and(|(state, _)| matches!(state, 'Z' | 'X'))
}

/// Real liveness: `/proc` where there is one, else `kill -0` (pid only).
pub struct ProcLiveness;

impl Liveness for ProcLiveness {
    fn me(&self) -> Owner {
        let pid = std::process::id();
        Owner { pid, start: proc_start(pid) }
    }

    fn alive(&self, o: &Owner) -> bool {
        #[cfg(windows)]
        {
            if o.pid == std::process::id() {
                return true;
            }
            windows_process_alive(o.pid)
        }
        #[cfg(not(windows))]
        {
            if Path::new("/proc/self").exists() {
                Path::new(&format!("/proc/{}", o.pid)).exists() && o.start.zip(proc_start(o.pid)).is_none_or(|(then, now)| then == now) && !is_zombie(o.pid)
            } else {
                Command::new("kill").arg("-0").arg(o.pid.to_string()).stderr(Stdio::null()).status().map_or(true, |s| s.success())
            }
        }
    }
}

/// Check whether `pid` is still running on Windows via `OpenProcess(SYNCHRONIZE)` and
/// `WaitForSingleObject(handle, 0) == WAIT_TIMEOUT` (avoids `GetExitCodeProcess` `STILL_ACTIVE`
/// exit-code-259 ambiguity). Treats `ERROR_ACCESS_DENIED` as alive (the process exists but is
/// elevated or owned by another user).
///
/// Safety: Win32 `kernel32` calls validate non-null handles and always close any opened handle.
#[cfg(windows)]
fn windows_process_alive(pid: u32) -> bool {
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;
    const ERROR_ACCESS_DENIED: u32 = 5;
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
        fn WaitForSingleObject(handle: *mut std::ffi::c_void, millis: u32) -> u32;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        fn GetLastError() -> u32;
    }
    unsafe {
        let handle = OpenProcess(SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let alive = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
        CloseHandle(handle);
        alive
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn real_liveness_knows_a_running_process_and_a_recycled_pid() {
        let me = ProcLiveness.me();
        assert!(me.start.is_some(), "the start time is read from /proc");
        assert!(ProcLiveness.alive(&me));
        assert!(ProcLiveness.alive(&Owner { pid: me.pid, start: None }), "pid alone is enough when no start time was saved");
        assert!(!ProcLiveness.alive(&Owner { pid: me.pid, start: me.start.map(|s| s + 1) }), "same pid, other start time: a different process");
        assert!(!ProcLiveness.alive(&Owner { pid: u32::MAX, start: Some(1) }), "no such process");
    }

    #[test]
    fn a_process_that_ended_but_was_not_waited_for_is_dead() {
        let mut child = Command::new("true").spawn().unwrap();
        let owner = Owner { pid: child.id(), start: None };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !is_zombie(owner.pid) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!ProcLiveness.alive(&owner));
        let _ = child.wait();
    }
}
