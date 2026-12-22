//! Asking Windows about a process by its id, through kernel32 (which every Windows program
//! links), so no crate is needed: whether it still runs, and when it started.

use std::ffi::c_void;

/// `PROCESS_QUERY_LIMITED_INFORMATION`: enough to read the exit code and the start time,
/// and granted for most processes of other users too.
const QUERY_LIMITED: u32 = 0x1000;
/// What `GetExitCodeProcess` reports for a process that still runs (`STILL_ACTIVE`).
const STILL_ACTIVE: u32 = 259;
/// `ERROR_ACCESS_DENIED`: the process exists, but may not be opened.
const ACCESS_DENIED: i32 = 5;
/// 100-ns ticks from 1601-01-01, where Windows counts from, to 1970-01-01.
const EPOCH_GAP_TICKS: u64 = 116_444_736_000_000_000;
/// 100-ns ticks in a millisecond.
const TICKS_PER_MS: u64 = 10_000;

/// Windows' `FILETIME`: 100-ns ticks since 1601, in two halves.
#[repr(C)]
#[derive(Default)]
struct FileTime {
    low: u32,
    high: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
    fn GetExitCodeProcess(process: *mut c_void, exit_code: *mut u32) -> i32;
    fn GetProcessTimes(process: *mut c_void, creation: *mut FileTime, exit: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

/// An open handle to a process, closed when dropped.
struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful `OpenProcess` and is closed only here.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// What opening a process by its id found.
enum Opened {
    Process(Handle),
    /// It exists, but this user may not look at it.
    Denied,
    /// No process has this id.
    Gone,
}

fn open(pid: u32) -> Opened {
    // SAFETY: plain integers in; a handle or null out.
    let handle = unsafe { OpenProcess(QUERY_LIMITED, 0, pid) };
    if !handle.is_null() {
        return Opened::Process(Handle(handle));
    }
    if std::io::Error::last_os_error().raw_os_error() == Some(ACCESS_DENIED) {
        Opened::Denied
    } else {
        Opened::Gone
    }
}

/// Whether process `pid` still runs. One that may not be opened exists, so it counts as
/// running; one that ended, though another program still holds a handle to it, does not.
pub(super) fn alive(pid: u32) -> bool {
    match open(pid) {
        Opened::Gone => false,
        Opened::Denied => true,
        Opened::Process(handle) => {
            let mut code = 0u32;
            // SAFETY: `handle` is open, and `code` is a place to write the exit code.
            let read = unsafe { GetExitCodeProcess(handle.0, &mut code) } != 0;
            !read || code == STILL_ACTIVE
        }
    }
}

/// When process `pid` started, in ms since 1970, when Windows tells.
pub(super) fn started_ms(pid: u32) -> Option<u64> {
    let Opened::Process(handle) = open(pid) else { return None };
    let (mut creation, mut exit, mut kernel, mut user) = (FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
    // SAFETY: `handle` is open, and the four are places to write the times.
    let read = unsafe { GetProcessTimes(handle.0, &mut creation, &mut exit, &mut kernel, &mut user) } != 0;
    if !read {
        return None;
    }
    let ticks = (u64::from(creation.high) << 32) | u64::from(creation.low);
    Some(ticks.checked_sub(EPOCH_GAP_TICKS)? / TICKS_PER_MS)
}
