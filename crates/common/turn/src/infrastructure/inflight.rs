//! Crash recovery of the turn that was running: while a turn runs, a small marker file in
//! the state folder names it (`inflight-<pid>.json`); a turn that ends, however it ends,
//! removes it. A marker whose process is gone is a turn that never got to finish (a crash,
//! a power cut, `kill -9`), and the next `kael` in that folder says so and shows the
//! prompt, so it is not lost.
//!
//! The marker keeps only the redacted first line of the prompt (see [`kael_shared::domain::audit::preview`]).
//!
//! The same marker tells another kael or Turnout with the session open that a turn is
//! running in it, where, and what it is doing now, so only one of them sends at a time.
//!
//! A terminal runs one turn at a time and marks it with [`begin`], [`doing`] and [`end`].
//! Turnout runs one in each of several chats: each keeps a [`RunningTurn`] of its own
//! (`inflight-<pid>-<n>.json`), so one that ends leaves the others marked. Both kinds of
//! file read the same, in this version and in older ones.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use kael_shared::domain::utc::utc_stamp;

#[cfg(windows)]
mod windows;

const PREFIX: &str = "inflight-";
/// How much later than something was written a process must have started to be another
/// process given the same pid: room for the clock readings to differ a little.
#[cfg(any(test, unix, windows))]
const REUSE_SLACK_MS: u64 = 2000;

/// What a running turn leaves behind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub pid: u32,
    pub started_ms: u64,
    pub project: String,
    pub prompt: String,
    /// The saved session the turn runs in; empty before its first save, and in markers
    /// written before this was kept.
    #[serde(default)]
    pub session: String,
    /// Where it was sent from: [`TERMINAL`] or [`DESKTOP`]. Empty in older markers.
    #[serde(default)]
    pub surface: String,
    /// The step it is on now, e.g. `Edit src/parser.rs`; empty until the first.
    #[serde(default)]
    pub doing: String,
    /// The provider running it, e.g. `codex`; empty until the turn is routed.
    #[serde(default)]
    pub by: String,
}

/// [`Marker::surface`] of a turn sent from jev-code in a terminal.
pub const TERMINAL: &str = "terminal";
/// [`Marker::surface`] of a turn sent from Turnout.
pub const DESKTOP: &str = "desktop";

fn marker_path(state_dir: &Path, pid: u32) -> PathBuf {
    state_dir.join(format!("{PREFIX}{pid}.json"))
}

/// One of the turns a program runs at once, marked for as long as it runs. Dropping it without
/// [`RunningTurn::end`] leaves the marker, as a turn cut off in the middle should.
#[derive(Debug)]
pub struct RunningTurn {
    path: PathBuf,
    marker: Marker,
}

impl RunningTurn {
    /// Note that a turn of the saved `session` (none before its first save) started, sent from
    /// `surface`. Failing to write is not worth a lost turn, so it is ignored.
    pub fn begin(state_dir: &Path, project: &Path, session: Option<&Path>, surface: &str, prompt: &str, now_ms: u64) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let marker = marker(project, session, surface, prompt, now_ms);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let turn = Self { path: state_dir.join(format!("{PREFIX}{}-{n}.json", marker.pid)), marker };
        turn.write();
        turn
    }

    fn write(&self) {
        write_to(&self.path, &self.marker);
    }

    /// Note the step it is on.
    pub fn doing(&mut self, step: &str) {
        let step = kael_shared::domain::audit::preview(step);
        if self.marker.doing != step {
            self.marker.doing = step;
            self.write();
        }
    }

    /// Notes the provider it was routed to.
    pub fn routed(&mut self, provider: &str) {
        if self.marker.by != provider {
            self.marker.by = provider.to_owned();
            self.write();
        }
    }

    /// Note that it ended.
    pub fn end(self) {
        let _ = std::fs::remove_file(self.path);
    }
}

/// Note that a turn started. Failing to write is not worth a lost turn, so it is ignored.
pub fn begin(state_dir: &Path, project: &Path, prompt: &str, now_ms: u64) {
    begin_in(state_dir, project, None, TERMINAL, prompt, now_ms);
}

/// [`begin`] for a turn of the saved `session`, sent from `surface`.
pub fn begin_in(state_dir: &Path, project: &Path, session: Option<&Path>, surface: &str, prompt: &str, now_ms: u64) {
    write(state_dir, &marker(project, session, surface, prompt, now_ms));
}

/// What marks a turn of this process that starts now.
fn marker(project: &Path, session: Option<&Path>, surface: &str, prompt: &str, now_ms: u64) -> Marker {
    Marker {
        pid: std::process::id(),
        started_ms: now_ms,
        project: project.to_string_lossy().into_owned(),
        prompt: kael_shared::domain::audit::preview(prompt),
        session: session.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        surface: surface.to_string(),
        doing: String::new(),
        by: String::new(),
    }
}

fn write(state_dir: &Path, marker: &Marker) {
    write_to(&marker_path(state_dir, marker.pid), marker);
}

fn write_to(path: &Path, marker: &Marker) {
    if let Ok(text) = serde_json::to_string(marker) {
        let _ = kael_shared::infrastructure::private_file::write_atomic(path, &text);
    }
}

fn read(path: &Path) -> Option<Marker> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Marker>(&t).ok())
}

/// Note the step this process's running turn is on, for whoever follows the session
/// elsewhere. Nothing happens when no turn of this process is marked.
pub fn doing(state_dir: &Path, step: &str) {
    let path = marker_path(state_dir, std::process::id());
    if let Some(mut marker) = read(&path) {
        let step = kael_shared::domain::audit::preview(step);
        if marker.doing != step {
            marker.doing = step;
            write(state_dir, &marker);
        }
    }
}

/// Notes the provider this process's turn was routed to.
pub fn routed(state_dir: &Path, provider: &str) {
    let path = marker_path(state_dir, std::process::id());
    if let Some(mut marker) = read(&path) {
        if marker.by != provider {
            marker.by = provider.to_owned();
            write(state_dir, &marker);
        }
    }
}

/// The turn another process is running in the saved `session`, when there is one (by
/// `alive`). Only one of jev-code and Turnout sends in a session at a time.
pub fn running_elsewhere(state_dir: &Path, session: &Path, alive: &dyn Fn(&Marker) -> bool) -> Option<Marker> {
    let session = session.to_string_lossy();
    marked_elsewhere(state_dir).filter(|m| m.session == session && alive(m)).max_by_key(|m| m.started_ms)
}

/// Every turn that another process (by `alive`) is running in a saved session, the newest
/// first.
pub fn others(state_dir: &Path, alive: &dyn Fn(&Marker) -> bool) -> Vec<Marker> {
    let mut all: Vec<Marker> = marked_elsewhere(state_dir).filter(|m| alive(m)).collect();
    all.sort_by_key(|m| std::cmp::Reverse((m.started_ms, m.pid)));
    all
}

/// The markers of other processes that name a session.
fn marked_elsewhere(state_dir: &Path) -> impl Iterator<Item = Marker> {
    let own = std::process::id();
    std::fs::read_dir(state_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.starts_with(PREFIX) && name.ends_with(".json")
        })
        .filter_map(|e| read(&e.path()))
        .filter(move |m| m.pid != own && !m.session.is_empty())
}

/// Note that the turn of this process ended.
pub fn end(state_dir: &Path) {
    let _ = std::fs::remove_file(marker_path(state_dir, std::process::id()));
}

/// Whether a process with this id exists (on Windows: still runs). On a platform that is
/// neither Unix nor Windows every process counts as alive, so nothing is reported as crashed.
pub fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        let Ok(pid) = i32::try_from(pid) else { return true };
        // SAFETY: signal 0 delivers nothing; it only asks whether the process exists.
        unsafe { libc::kill(pid, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
    }
    #[cfg(windows)]
    {
        windows::alive(pid)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        true
    }
}

/// Whether a process that started at `process_started_ms` started after `written_ms`: then
/// its pid belongs to a newer, unrelated process (the number was reused).
#[cfg(any(test, unix, windows))]
fn born_after(process_started_ms: u64, written_ms: u64) -> bool {
    process_started_ms > written_ms.saturating_add(REUSE_SLACK_MS)
}

/// Whether a process that has run for `elapsed_secs` started after the marker was written:
/// then the pid belongs to a newer, unrelated process (the number was reused).
#[cfg(any(test, unix))]
fn started_after(elapsed_secs: u64, now_ms: u64, marker_started_ms: u64) -> bool {
    born_after(now_ms.saturating_sub(elapsed_secs.saturating_mul(1000)), marker_started_ms)
}

/// `ps` elapsed time (`[[dd-]hh:]mm:ss`) in seconds.
#[cfg(any(test, unix))]
fn parse_etime(text: &str) -> Option<u64> {
    let text = text.trim();
    let (days, rest) = match text.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, text),
    };
    let parts: Vec<&str> = rest.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut secs = 0u64;
    for p in parts {
        secs = secs * 60 + p.parse::<u64>().ok()?;
    }
    Some(days * 86_400 + secs)
}

/// Whether the process that wrote `marker` is still running: its pid exists and is not a
/// newer process that was given the same number.
pub fn marker_alive(marker: &Marker) -> bool {
    written_by_live(marker.pid, marker.started_ms)
}

/// Whether process `pid`, which wrote something at `written_ms`, is still running: its pid
/// exists and is not a newer process that was given the same number.
pub fn written_by_live(pid: u32, written_ms: u64) -> bool {
    process_alive(pid) && !started_since(pid, written_ms)
}

/// Whether the process now running as `pid` started after `written_ms`, so it is not the one
/// that wrote then. Read from `ps`; false when `ps` can't tell.
#[cfg(unix)]
fn started_since(pid: u32, written_ms: u64) -> bool {
    let out = std::process::Command::new("ps").args(["-o", "etime=", "-p", &pid.to_string()]).output();
    out.ok()
        .and_then(|o| parse_etime(&String::from_utf8_lossy(&o.stdout)))
        .is_some_and(|elapsed| started_after(elapsed, kael_shared::infrastructure::jsonl_log::now_ms(), written_ms))
}

/// Whether the process now running as `pid` started after `written_ms`, as Windows tells its
/// start time; false when it can't tell.
#[cfg(windows)]
fn started_since(pid: u32, written_ms: u64) -> bool {
    windows::started_ms(pid).is_some_and(|started| born_after(started, written_ms))
}

/// Elsewhere a reused pid can't be told apart, so the process counts as the writer.
#[cfg(not(any(unix, windows)))]
fn started_since(_pid: u32, _written_ms: u64) -> bool {
    false
}

/// The interrupted turns of `project`: markers whose process is gone (by `alive`), removed
/// as they are read, newest first. Markers of other projects and of live processes stay.
pub fn take_interrupted(state_dir: &Path, project: &Path, alive: &dyn Fn(&Marker) -> bool) -> Vec<Marker> {
    let project = project.to_string_lossy();
    let mut found: Vec<Marker> = Vec::new();
    for entry in std::fs::read_dir(state_dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(PREFIX) || !name.ends_with(".json") {
            continue;
        }
        let Some(marker) = read(&entry.path()) else {
            continue;
        };
        if marker.project == project && !alive(&marker) {
            let _ = std::fs::remove_file(entry.path());
            found.push(marker);
        }
    }
    found.sort_by_key(|m| std::cmp::Reverse(m.started_ms));
    found
}

/// The line shown at startup for the newest interrupted turn, when there is one. A turn of
/// Kael's own that collected its workers' results is not the person's to ask again: Kael goes on
/// with it when the conversation is open.
pub fn notice(markers: &[Marker]) -> Option<String> {
    let asked: Vec<&Marker> = markers.iter().filter(|m| m.prompt != kael_session::domain::turn_record::CALL_BACK_LABEL).collect();
    let newest = asked.first()?;
    let more = if asked.len() > 1 { format!(" (and {} earlier)", asked.len() - 1) } else { String::new() };
    Some(format!(
        "  The last session ended in the middle of a turn{more}: \"{}\" ({}). Check git status for any partial edits before asking again, or /resume the session.",
        newest.prompt,
        utc_stamp(newest.started_ms).0
    ))
}

/// Startup: what to tell the person about turns that did not finish in `project`.
pub fn recovery_notice(state_dir: &Path, project: &Path) -> Option<String> {
    notice(&take_interrupted(state_dir, project, &marker_alive))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jev-inflight-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(state: &Path, pid: u32, project: &str, started_ms: u64, prompt: &str) {
        let m = Marker { pid, started_ms, project: project.into(), prompt: prompt.into(), ..Marker::default() };
        std::fs::write(marker_path(state, pid), serde_json::to_string(&m).unwrap()).unwrap();
    }

    #[test]
    fn a_turn_that_ends_leaves_nothing_and_one_that_does_not_is_found() {
        let state = dir("lifecycle");
        begin(&state, Path::new("/p"), "fix the parser\nsecond", 5);
        assert!(marker_path(&state, std::process::id()).exists());
        end(&state);
        assert!(!marker_path(&state, std::process::id()).exists());
        begin(&state, Path::new("/p"), "fix the parser\nsecond", 5);
        let found = take_interrupted(&state, Path::new("/p"), &|_: &Marker| false);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].prompt, "fix the parser");
        assert!(take_interrupted(&state, Path::new("/p"), &|_: &Marker| false).is_empty(), "a marker is reported once");
    }

    #[test]
    fn live_processes_and_other_projects_are_left_alone() {
        let state = dir("others");
        write(&state, 111, "/p", 1, "live one");
        write(&state, 222, "/other", 2, "other project");
        write(&state, 333, "/p", 3, "dead one");
        let found = take_interrupted(&state, Path::new("/p"), &|m: &Marker| m.pid == 111);
        assert_eq!(found.iter().map(|m| m.prompt.as_str()).collect::<Vec<_>>(), ["dead one"]);
        assert!(marker_path(&state, 111).exists() && marker_path(&state, 222).exists());
        std::fs::write(state.join("inflight-9.json"), "garbage").unwrap();
        let rest = take_interrupted(&state, Path::new("/p"), &|_: &Marker| false);
        assert_eq!(rest.iter().map(|m| m.prompt.as_str()).collect::<Vec<_>>(), ["live one"], "garbage is skipped");
    }

    #[test]
    fn the_notice_names_the_newest_and_counts_the_rest() {
        assert_eq!(notice(&[]), None);
        let m = |t, p: &str| Marker { pid: 1, started_ms: t, project: "/p".into(), prompt: p.into(), ..Marker::default() };
        let text = notice(&[m(2000, "newest"), m(1000, "older")]).unwrap();
        assert!(text.contains("\"newest\"") && text.contains("(and 1 earlier)") && text.contains("1970-01-01") && text.contains("git status"), "{text}");
    }

    #[test]
    fn a_reused_pid_is_not_the_process_that_wrote_the_marker() {
        assert_eq!(parse_etime("05:07"), Some(307));
        assert_eq!(parse_etime("1-02:03:04"), Some(86_400 + 7_384));
        assert_eq!(parse_etime("junk"), None);
        assert!(started_after(5, 1_000_000, 10_000));
        assert!(!started_after(995, 1_000_000, 10_000));
        #[cfg(any(unix, windows))]
        {
            let now = kael_shared::infrastructure::jsonl_log::now_ms();
            let own = |started_ms| Marker { pid: std::process::id(), started_ms, project: "/p".into(), ..Marker::default() };
            assert!(marker_alive(&own(now)), "a marker this process wrote is alive");
            assert!(!marker_alive(&own(0)), "a marker from long before this process started is not");
        }
    }

    #[test]
    fn a_turn_in_the_same_session_elsewhere_is_found_with_its_step() {
        let state = dir("elsewhere");
        let session = Path::new("/s/sessions/abc/1-2.json");
        let other = Marker { pid: 4242, started_ms: 9, project: "/p".into(), prompt: "speed up the lexer".into(), session: session.display().to_string(), surface: TERMINAL.into(), doing: "Edit src/lexer.rs".into(), by: String::new() };
        super::write(&state, &other);
        super::write(&state, &Marker { pid: 4343, session: "/s/sessions/abc/other.json".into(), ..other.clone() });
        let found = running_elsewhere(&state, session, &|_: &Marker| true).unwrap();
        assert_eq!((found.pid, found.surface.as_str(), found.doing.as_str()), (4242, TERMINAL, "Edit src/lexer.rs"));
        assert!(running_elsewhere(&state, session, &|_: &Marker| false).is_none(), "a dead process runs nothing");
        begin_in(&state, Path::new("/p"), Some(session), DESKTOP, "mine", 10);
        doing(&state, "Read src/a.rs");
        routed(&state, "codex");
        let own = read(&marker_path(&state, std::process::id())).unwrap();
        assert_eq!((own.surface.as_str(), own.doing.as_str(), own.by.as_str()), (DESKTOP, "Read src/a.rs", "codex"));
        assert_eq!(running_elsewhere(&state, session, &|_: &Marker| true).unwrap().pid, 4242, "this process's own turn is not elsewhere");
        end(&state);
    }

    #[test]
    fn turns_run_at_once_are_marked_apart_and_one_ending_leaves_the_others() {
        let state = dir("several");
        let mine = || {
            let mut all: Vec<Marker> = std::fs::read_dir(&state).unwrap().flatten().filter_map(|e| read(&e.path())).collect();
            all.sort_by_key(|m| m.started_ms);
            all
        };
        let (a, b) = (Path::new("/s/sessions/abc/a.json"), Path::new("/s/sessions/abc/b.json"));
        let first = RunningTurn::begin(&state, Path::new("/p"), Some(a), DESKTOP, "first", 1);
        let mut second = RunningTurn::begin(&state, Path::new("/p"), Some(b), DESKTOP, "second", 2);
        second.doing("Edit src/lexer.rs");
        second.routed("claude");
        first.end();
        let left = mine();
        assert_eq!(left.len(), 1);
        assert_eq!((left[0].session.as_str(), left[0].doing.as_str(), left[0].by.as_str()), ("/s/sessions/abc/b.json", "Edit src/lexer.rs", "claude"));
        let other = Marker { pid: 4242, ..left[0].clone() };
        super::write_to(&state.join("inflight-4242-7.json"), &other);
        super::write_to(&state.join("inflight-4242-8.json"), &Marker { session: a.display().to_string(), started_ms: 3, ..other.clone() });
        assert_eq!(running_elsewhere(&state, b, &|_: &Marker| true), Some(other));
        assert_eq!(running_elsewhere(&state, a, &|_: &Marker| true).map(|m| m.started_ms), Some(3));
        let elsewhere = |alive: &dyn Fn(&Marker) -> bool| others(&state, alive).iter().map(|m| m.started_ms).collect::<Vec<_>>();
        assert_eq!(elsewhere(&|_: &Marker| true), [3, 2], "both of theirs, the newest first, and none of this process");
        assert!(elsewhere(&|_: &Marker| false).is_empty());
        assert_eq!(take_interrupted(&state, Path::new("/p"), &|m: &Marker| m.pid != 4242).len(), 2);
        second.end();
        assert!(mine().is_empty());
    }

    #[test]
    fn an_older_marker_without_a_session_still_reads() {
        let old: Marker = serde_json::from_str(r#"{"pid":1,"started_ms":2,"project":"/p","prompt":"x"}"#).unwrap();
        assert_eq!((old.session.as_str(), old.surface.as_str(), old.doing.as_str()), ("", "", ""));
    }

    #[test]
    fn this_process_is_alive_and_an_impossible_pid_is_not() {
        assert!(!process_alive(0));
        assert!(process_alive(std::process::id()));
        #[cfg(any(unix, windows))]
        assert!(!process_alive(0x7fff_fff0));
    }
}
