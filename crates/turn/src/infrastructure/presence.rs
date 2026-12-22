//! Which programs have a saved session open: while jev-code or Turnout holds a session, a
//! small file in the state folder names it (`open-<pid>.json`), so the other can say the
//! session is also open there. A file whose process is gone counts for nothing and is
//! removed by whoever reads it.
//!
//! A terminal holds one session at a time ([`announce`]); Turnout holds several, each with a
//! [`Held`] of its own (`open-<pid>-<n>.json`). Both kinds of file read the same, in this
//! version and in older ones.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::infrastructure::inflight::written_by_live;

const PREFIX: &str = "open-";

/// One program holding a session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Open {
    pub pid: u32,
    /// When the file was written, in ms since 1970.
    pub since_ms: u64,
    /// [`crate::infrastructure::inflight::TERMINAL`] or [`crate::infrastructure::inflight::DESKTOP`].
    pub surface: String,
    /// The saved session it holds.
    pub session: String,
}

fn path(state_dir: &Path, pid: u32) -> PathBuf {
    state_dir.join(format!("{PREFIX}{pid}.json"))
}

/// Say that this process holds `session` (none: holds no saved session). Written only when
/// it changed, so calling it before every prompt costs a read.
pub fn announce(state_dir: &Path, surface: &str, session: Option<&Path>, now_ms: u64) {
    let pid = std::process::id();
    let file = path(state_dir, pid);
    let Some(session) = session else {
        let _ = std::fs::remove_file(file);
        return;
    };
    let session = session.to_string_lossy().into_owned();
    if read(&file).is_some_and(|o| o.session == session && o.surface == surface) {
        return;
    }
    write(&file, &Open { pid, since_ms: now_ms, surface: surface.to_string(), session });
}

fn write(file: &Path, open: &Open) {
    if let Ok(text) = serde_json::to_string(open) {
        let _ = kael_shared::infrastructure::private_file::write_atomic(file, &text);
    }
}

/// One of the sessions a program holds at once. Dropped, it is held no more.
#[derive(Debug)]
pub struct Held {
    file: PathBuf,
    surface: String,
    session: Option<String>,
}

impl Held {
    /// Room to say, from `surface`, that a session is held; none is yet.
    pub fn new(state_dir: &Path, surface: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self { file: state_dir.join(format!("{PREFIX}{}-{n}.json", std::process::id())), surface: surface.to_owned(), session: None }
    }

    /// Say that `session` is held here now, or that none is.
    pub fn hold(&mut self, session: Option<&Path>, now_ms: u64) {
        let session = session.map(|s| s.to_string_lossy().into_owned());
        if self.session == session {
            return;
        }
        match &session {
            Some(session) => write(&self.file, &Open { pid: std::process::id(), since_ms: now_ms, surface: self.surface.clone(), session: session.clone() }),
            None => drop(std::fs::remove_file(&self.file)),
        }
        self.session = session;
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.hold(None, 0);
    }
}

/// This process is closing: it holds nothing.
pub fn leave(state_dir: &Path) {
    let _ = std::fs::remove_file(path(state_dir, std::process::id()));
}

fn read(file: &Path) -> Option<Open> {
    std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok())
}

/// Every other live program holding a session, by `alive`; files of gone processes are removed.
pub fn others(state_dir: &Path, alive: &dyn Fn(&Open) -> bool) -> Vec<Open> {
    let own = std::process::id();
    let mut found = Vec::new();
    for entry in std::fs::read_dir(state_dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(PREFIX) || !name.ends_with(".json") {
            continue;
        }
        let Some(open) = read(&entry.path()) else { continue };
        if open.pid == own {
            continue;
        }
        if alive(&open) {
            found.push(open);
        } else {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    found.sort_by_key(|o| (o.since_ms, o.pid));
    found
}

/// [`others`] that hold `session`.
pub fn open_elsewhere(state_dir: &Path, session: &Path, alive: &dyn Fn(&Open) -> bool) -> Vec<Open> {
    let session = session.to_string_lossy();
    others(state_dir, alive).into_iter().filter(|o| o.session == session).collect()
}

/// Whether the process that wrote `open` is still running.
pub fn open_alive(open: &Open) -> bool {
    written_by_live(open.pid, open.since_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jev-presence-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn another_program_with_the_session_open_is_found_and_a_gone_one_is_cleared() {
        let state = dir("found");
        let session = Path::new("/s/sessions/abc/1-2.json");
        let other = Open { pid: 777, since_ms: 5, surface: "terminal".into(), session: session.display().to_string() };
        std::fs::write(path(&state, 777), serde_json::to_string(&other).unwrap()).unwrap();
        std::fs::write(path(&state, 778), serde_json::to_string(&Open { pid: 778, session: "/elsewhere.json".into(), ..other.clone() }).unwrap()).unwrap();
        announce(&state, "desktop", Some(session), 9);
        assert_eq!(open_elsewhere(&state, session, &|_: &Open| true), vec![other], "this process is not elsewhere");
        assert!(open_elsewhere(&state, session, &|o: &Open| o.pid != 777).is_empty());
        assert!(!path(&state, 777).exists(), "a gone process's file is removed");
        announce(&state, "desktop", None, 10);
        assert!(!path(&state, std::process::id()).exists(), "holding nothing writes nothing");
        announce(&state, "desktop", Some(session), 11);
        leave(&state);
        assert!(!path(&state, std::process::id()).exists());
    }

    #[test]
    fn a_program_holds_several_sessions_and_letting_one_go_keeps_the_others() {
        let state = dir("several");
        let held = || {
            let mut all: Vec<String> = std::fs::read_dir(&state).unwrap().flatten().filter_map(|e| read(&e.path())).map(|o| o.session).collect();
            all.sort();
            all
        };
        let (mut a, mut b) = (Held::new(&state, "desktop"), Held::new(&state, "desktop"));
        a.hold(Some(Path::new("/s/a.json")), 1);
        b.hold(Some(Path::new("/s/b.json")), 2);
        assert_eq!(held(), ["/s/a.json", "/s/b.json"]);
        assert!(others(&state, &|_: &Open| true).is_empty(), "this program's own are not elsewhere");
        a.hold(Some(Path::new("/s/c.json")), 3);
        assert_eq!(held(), ["/s/b.json", "/s/c.json"], "one file each");
        a.hold(None, 4);
        assert_eq!(held(), ["/s/b.json"]);
        drop(b);
        assert!(held().is_empty());
    }
}
