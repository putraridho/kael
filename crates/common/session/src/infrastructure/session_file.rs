//! Saved sessions: where they are kept, and reading, listing, saving and pruning them. They
//! live in the session database (`<state dir>/sessions.db`, see
//! [`super::session_db`]), each under the key its file used to have,
//! `<state dir>/sessions/<hash of the project folder>/<time>-<pid>.json`, so a session is
//! still named by a path.

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::application::ports::{SavedAt, SessionStore};
use crate::domain::own_chat::{ChatNow, OwnChat};
use crate::domain::said::{Said, Sought};
use crate::domain::session::Sessions;
use crate::domain::session_meta::{Meta, MetaStore};
use crate::domain::saved_session::{ResumeError, SavedSession, SessionEntry, SessionInfo};
use crate::infrastructure::session_db;

/// The project folder as it is keyed on disk: canonical when it can be.
pub fn project_key(dir: &Path) -> String {
    std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf()).to_string_lossy().into_owned()
}

/// FNV-1a, 64 bit: a hash that is the same on every machine and every Rust version,
/// which `DefaultHasher` does not promise.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

pub fn project_hash(project_dir: &Path) -> String {
    format!("{:016x}", fnv1a(project_key(project_dir).as_bytes()))
}

/// `<state_dir>/sessions/<hash of the canonical project folder>/`: the folder part of the
/// project's session keys.
pub fn project_sessions_dir(state_dir: &Path, project_dir: &Path) -> PathBuf {
    state_dir.join("sessions").join(project_hash(project_dir))
}

/// The key of the single file older versions kept per project, `<state_dir>/sessions/<hash>.json`.
pub fn legacy_session_file(state_dir: &Path, project_dir: &Path) -> PathBuf {
    state_dir.join("sessions").join(format!("{}.json", project_hash(project_dir)))
}

/// A key for a session that starts now: `<project dir>/<now_ms>-<pid>.json`. A key that is
/// taken (two sessions in one millisecond of one process) moves on a millisecond, so a new
/// session never lands on, and overwrites, an older one.
pub fn new_session_file(state_dir: &Path, project_dir: &Path, now_ms: u64) -> PathBuf {
    match session_db::open(state_dir) {
        Ok(db) => fresh_key(&db, state_dir, project_dir, now_ms),
        Err(_) => fresh_key_on_disk(state_dir, project_dir, now_ms),
    }
}

fn fresh_key(db: &Connection, state_dir: &Path, project_dir: &Path, now_ms: u64) -> PathBuf {
    let dir = project_sessions_dir(state_dir, project_dir);
    let pid = std::process::id();
    (now_ms..).map(|ms| dir.join(format!("{ms}-{pid}.json"))).find(|p| !session_db::exists(db, p) && !p.exists()).expect("an unbounded range")
}

fn fresh_key_on_disk(state_dir: &Path, project_dir: &Path, now_ms: u64) -> PathBuf {
    let dir = project_sessions_dir(state_dir, project_dir);
    let pid = std::process::id();
    (now_ms..).map(|ms| dir.join(format!("{ms}-{pid}.json"))).find(|p| !p.exists()).expect("an unbounded range")
}

fn db_error(e: &std::io::Error) -> ResumeError {
    ResumeError::Io(e.to_string())
}

/// Saves `saved` under `key` in `state_dir`'s database. `base` is the revision it was read
/// at (`None` for a session not saved before); a session someone else saved since goes to a
/// fresh key instead (see [`session_db::save`]).
pub fn save(state_dir: &Path, key: &Path, saved: &SavedSession, base: Option<u64>) -> std::io::Result<SavedAt> {
    let mut db = session_db::open(state_dir)?;
    let project = PathBuf::from(&saved.project);
    let written = session_db::save(&mut db, key, saved, base, |db| fresh_key(db, state_dir, &project, saved.saved_ms))?;
    Ok(SavedAt { key: written.key, rev: written.rev })
}

/// Has the database in `state_dir` take no new session, as one on a full disk would.
#[cfg(any(test, feature = "testing"))]
pub fn refuse_new_sessions(state_dir: &Path) {
    let db = session_db::open(state_dir).expect("the database of a test");
    db.execute_batch("CREATE TRIGGER refuse_new BEFORE INSERT ON sessions BEGIN SELECT RAISE(ABORT, 'full'); END;").expect("a trigger on it");
}

/// The revision the session under `key` is at, if it is stored.
pub fn revision(key: &Path) -> Option<u64> {
    let state = session_db::state_of_key(key)?;
    let db = session_db::open(&state).ok()?;
    session_db::revision(&db, key).ok().flatten()
}

/// Names the session under `key` as the person's own choice (see [`session_db::rename`]);
/// false when there is none.
pub fn rename(state_dir: &Path, key: &Path, name: &str) -> std::io::Result<bool> {
    session_db::rename(&mut session_db::open(state_dir)?, key, name)
}

/// Keep `mode` as the one the session stored under `key` was left in: see
/// [`session_db::leave_in`].
pub fn leave_in(state_dir: &Path, key: &Path, mode: kael_backend::Mode) -> std::io::Result<bool> {
    session_db::leave_in(&mut session_db::open(state_dir)?, key, mode)
}

/// The mode the session under `key` was left in (see [`session_db::left_in`]).
pub fn left_in(key: &Path) -> Option<kael_backend::Mode> {
    let db = session_db::open(&session_db::state_of_key(key)?).ok()?;
    session_db::left_in(&db, key).ok().flatten()
}

/// Name the session stored under `key`: see [`session_db::name_in`].
pub fn name_in(state_dir: &Path, key: &Path, rename: impl FnOnce(&mut Sessions)) -> std::io::Result<bool> {
    session_db::name_in(&mut session_db::open(state_dir)?, key, rename)
}

/// Every stored session of the project, newest first.
fn project_rows(state_dir: &Path, project_dir: &Path) -> Result<Vec<session_db::Row>, ResumeError> {
    let db = session_db::open(state_dir).map_err(|e| db_error(&e))?;
    session_db::of_project(&db, &project_key(project_dir)).map_err(|e| db_error(&e))
}

/// The keys of every stored session of the project.
pub fn session_files(state_dir: &Path, project_dir: &Path) -> Vec<PathBuf> {
    session_db::open(state_dir).and_then(|db| session_db::keys_of_project(&db, &project_key(project_dir))).unwrap_or_default()
}

/// The most recently saved session of `project_dir` other than `current` (the one the
/// running session writes to). Sessions older than 14 days do not count. `NotFound` when
/// there is none.
pub fn load_latest(
    state_dir: &Path,
    project_dir: &Path,
    now_ms: u64,
    current: Option<&Path>,
) -> Result<(PathBuf, SavedSession), ResumeError> {
    let db = session_db::open(state_dir).map_err(|e| db_error(&e))?;
    session_db::latest_of_project(&db, &project_key(project_dir), current, |s| !s.expired(now_ms))
        .map_err(|e| db_error(&e))?
        .map(|r| (r.key, r.saved))
        .ok_or(ResumeError::NotFound)
}

/// Every usable saved session of `project_dir` other than `current`, newest first: the
/// list `/resume` offers, the same sessions the desktop chat lists (one history, any age).
/// Empty and archived sessions are left out.
pub fn list_sessions(state_dir: &Path, project_dir: &Path, _now_ms: u64, current: Option<&Path>) -> Vec<SessionEntry> {
    let marks = super::session_meta::load(state_dir);
    let mut found: Vec<SessionEntry> = project_rows(state_dir, project_dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|r| Some(r.key.as_path()) != current && !marks.is_archived(&r.key) && r.saved.sessions.turns() > 0)
        .map(|r| {
            let title = r.saved.sessions.title().unwrap_or_else(|| "(no message)".to_string());
            SessionEntry { info: r.saved.info(), title, path: r.key, app: None }
        })
        .collect();
    found.sort_by_key(|e| !marks.is_pinned(&e.path));
    found
}

/// The title of the session [`list_sessions`] would show first and when it was last saved,
/// without reading any session.
pub fn first_listed(state_dir: &Path, project_dir: &Path, current: Option<&Path>) -> Option<(String, u64)> {
    let first = session_db::open(state_dir).and_then(|db| session_db::first_of_project(&db, &project_key(project_dir), current));
    first.ok().flatten().map(|s| (s.title, s.saved_ms))
}

/// The marks kept in `state_dir`.
pub fn marks(state_dir: &Path) -> MetaStore {
    super::session_meta::load(state_dir)
}

/// The ids that providers' CLIs gave to conversations Kael had in the project (see
/// [`session_db::cli_threads`]).
pub fn cli_threads(state_dir: &Path, project_dir: &Path) -> std::collections::HashSet<String> {
    session_db::open(state_dir).and_then(|db| session_db::cli_threads(&db, &project_key(project_dir))).unwrap_or_default()
}

/// Load one session of the project, as chosen from [`list_sessions`]. One that is not for
/// `project_dir` is [`ResumeError::NotFound`].
pub fn load_path(project_dir: &Path, path: &Path) -> Result<SavedSession, ResumeError> {
    let saved = load_moved(path)?;
    if saved.project != project_key(project_dir) {
        return Err(ResumeError::NotFound);
    }
    Ok(saved)
}

/// The session stored under `path`, whichever project it was saved in.
pub fn load_moved(path: &Path) -> Result<SavedSession, ResumeError> {
    let state = session_db::state_of_key(path).ok_or(ResumeError::NotFound)?;
    let db = session_db::open(&state).map_err(|e| db_error(&e))?;
    let row = session_db::get(&db, path).map_err(|e| db_error(&e))?.ok_or(ResumeError::NotFound)?;
    Ok(row.saved)
}

/// The text of the session stored under `path`, for reading only its newest turns
/// ([`super::saved_session_wire::newest`]).
pub fn load_text(path: &Path) -> Result<session_db::Text, ResumeError> {
    let state = session_db::state_of_key(path).ok_or(ResumeError::NotFound)?;
    let db = session_db::open(&state).map_err(|e| db_error(&e))?;
    session_db::text(&db, path).map_err(|e| db_error(&e))?.ok_or(ResumeError::NotFound)
}

/// Every stored session of every project, newest first: `(key, session, size)`.
pub fn scan_all(state_dir: &Path) -> Vec<(PathBuf, SavedSession, u64)> {
    session_db::open(state_dir)
        .and_then(|db| session_db::all(&db))
        .map(|rows| rows.into_iter().map(|r| (r.key, r.saved, r.bytes)).collect())
        .unwrap_or_default()
}

/// Deletes the session stored under `key`; true when there was one.
pub fn delete(state_dir: &Path, key: &Path) -> bool {
    session_db::open(state_dir).and_then(|mut db| session_db::delete(&mut db, key)).unwrap_or(false)
}

/// Deletes every session in `keys`, all or none; how many there were.
pub fn delete_many(state_dir: &Path, keys: &[PathBuf]) -> std::io::Result<usize> {
    session_db::delete_many(&mut session_db::open(state_dir)?, keys)
}

/// The keys of the sessions whose text (title, prompts, replies, tools) matches every word
/// of `query`, best match first.
pub fn search(state_dir: &Path, query: &str) -> Vec<PathBuf> {
    session_db::open(state_dir).and_then(|db| session_db::search(&db, query)).unwrap_or_default()
}

/// The history a list shows, one page at a time: the pinned sessions (on the first page
/// only) and then up to `limit` others after `after`, newest first. Read from the summary
/// columns, never whole sessions.
pub fn history_page(state_dir: &Path, after: Option<&session_db::Cursor>, limit: usize) -> std::io::Result<(Vec<session_db::Summary>, Vec<session_db::Summary>)> {
    let db = session_db::open(state_dir)?;
    let pinned = if after.is_none() { session_db::pinned(&db)? } else { Vec::new() };
    Ok((pinned, session_db::page(&db, after, limit)?))
}

/// The archived sessions, newest first, at most `limit`.
pub fn archived_page(state_dir: &Path, limit: usize) -> std::io::Result<Vec<session_db::Summary>> {
    session_db::archived(&session_db::open(state_dir)?, limit)
}

/// One page of the sessions whose text matches `query`, best first.
pub fn search_page(state_dir: &Path, query: &str, offset: usize, limit: usize) -> std::io::Result<Vec<session_db::Summary>> {
    session_db::search_page(&session_db::open(state_dir)?, query, offset, limit)
}

/// Where in each of the sessions `keys` the words of `query` were said, in their order.
pub fn said_in(state_dir: &Path, keys: &[PathBuf], query: &str) -> std::io::Result<Vec<Option<Said>>> {
    let (db, sought) = (session_db::open(state_dir)?, Sought::of(query));
    Ok(keys.iter().map(|key| session_db::said_in(&db, key, &sought)).collect())
}

/// The list summary of the session stored under `key`.
pub fn summary(state_dir: &Path, key: &Path) -> Option<session_db::Summary> {
    session_db::open(state_dir).and_then(|db| session_db::summary(&db, key)).ok().flatten()
}

/// What there is to resume for `project_dir` in `state_dir` (its most recent session), if
/// anything usable.
pub fn saved_session_info_in(state_dir: &Path, project_dir: &Path, now_ms: u64) -> Option<SessionInfo> {
    load_latest(state_dir, project_dir, now_ms, None).ok().map(|(_, s)| s.info()).filter(|i| i.turns > 0)
}

/// [`saved_session_info_in`] for the default state directory and the real clock, for
/// the UI to offer resuming at startup.
pub fn saved_session_info(project_dir: &Path) -> Option<SessionInfo> {
    saved_session_info_in(&kael_shared::infrastructure::jsonl_log::state_dir()?, project_dir, kael_shared::infrastructure::jsonl_log::now_ms())
}

/// The saved sessions as the use cases see them: the session database.
pub struct DbSessions;

impl SessionStore for DbSessions {
    fn render_session(&self, saved: &SavedSession) -> String {
        crate::infrastructure::saved_session_wire::render(saved)
    }
    fn parse_session(&self, text: &str) -> Result<SavedSession, String> {
        crate::infrastructure::saved_session_wire::parse(text)
    }
    fn project_key(&self, dir: &Path) -> String {
        project_key(dir)
    }
    fn new_session_file(&self, state_dir: &Path, project_dir: &Path, now_ms: u64) -> PathBuf {
        new_session_file(state_dir, project_dir, now_ms)
    }
    fn save_session(&self, state_dir: &Path, key: &Path, saved: &SavedSession, base: Option<u64>) -> std::io::Result<SavedAt> {
        save(state_dir, key, saved, base)
    }
    fn leave_in(&self, state_dir: &Path, key: &Path, mode: kael_backend::Mode) -> std::io::Result<bool> {
        leave_in(state_dir, key, mode)
    }
    fn left_in(&self, key: &Path) -> Option<kael_backend::Mode> {
        left_in(key)
    }
    fn name_in(&self, state_dir: &Path, key: &Path, rename: &mut dyn FnMut(&mut Sessions)) -> std::io::Result<bool> {
        name_in(state_dir, key, rename)
    }
    fn revision(&self, key: &Path) -> Option<u64> {
        revision(key)
    }
    fn load_latest(&self, state_dir: &Path, project_dir: &Path, now_ms: u64, current: Option<&Path>) -> Result<(PathBuf, SavedSession), ResumeError> {
        load_latest(state_dir, project_dir, now_ms, current)
    }
    fn list_sessions(&self, state_dir: &Path, project_dir: &Path, now_ms: u64, current: Option<&Path>) -> Vec<SessionEntry> {
        list_sessions(state_dir, project_dir, now_ms, current)
    }
    fn first_listed(&self, state_dir: &Path, project_dir: &Path, current: Option<&Path>) -> Option<(String, u64)> {
        first_listed(state_dir, project_dir, current)
    }
    fn load_path(&self, project_dir: &Path, path: &Path) -> Result<SavedSession, ResumeError> {
        load_path(project_dir, path)
    }
    fn load_moved(&self, path: &Path) -> Result<SavedSession, ResumeError> {
        load_moved(path)
    }
    fn own_chat_now(&self, chat: &OwnChat, project_dir: &Path) -> Option<ChatNow> {
        super::session_import::chat_now(chat, project_dir)
    }
    fn note_thread(&self, state_dir: &Path, id: &str) -> std::io::Result<()> {
        session_db::note_thread(&session_db::open(state_dir)?, id)
    }
    fn scan_all(&self, state_dir: &Path) -> Vec<(PathBuf, SavedSession, u64)> {
        scan_all(state_dir)
    }
    fn delete_session(&self, state_dir: &Path, key: &Path) -> bool {
        delete(state_dir, key)
    }
    fn load_marks(&self, state_dir: &Path) -> MetaStore {
        super::session_meta::load(state_dir)
    }
    fn change_marks(&self, state_dir: &Path, sessions: &[PathBuf], change: &dyn Fn(&mut Meta)) -> std::io::Result<()> {
        session_db::change_marks(&mut session_db::open(state_dir)?, sessions, change)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::session::Sessions;
    use crate::domain::saved_session::SAVED_REPLY_CHARS;
    use crate::domain::turn_record::TurnRecord;
    use kael_shared::infrastructure::private_file::write_atomic;
    use kael_shared::ProviderId;


    fn rec(provider: ProviderId, prompt: &str, reply: &str, tools: &[&str], ok: bool) -> TurnRecord {
        TurnRecord {
            prompt: prompt.into(),
            provider,
            model: "m1".into(),
            reply: reply.into(),
            tools: tools.iter().map(|t| t.to_string()).collect(),
            ok,
            shown: Default::default(),
        }
    }

    struct TempState(PathBuf);

    impl TempState {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("jev-sessions-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }

    impl Drop for TempState {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const NOW: u64 = 1_760_000_000_000;
    const DAY: u64 = 24 * 60 * 60 * 1000;

    fn saved_for(dir: &Path, saved_ms: u64) -> SavedSession {
        let mut sessions = Sessions::new();
        sessions.set_session_id(ProviderId::Claude, "s1".into());
        sessions.record(rec(ProviderId::Claude, "hi", "hello", &[], true));
        SavedSession { project: project_key(dir), saved_ms, sessions, current: Some((ProviderId::Claude, "m1".into())), mode: None }
    }

    fn store(state: &Path, dir: &Path, saved: &SavedSession) -> PathBuf {
        let path = new_session_file(state, dir, saved.saved_ms);
        save(state, &path, saved, None).unwrap().key
    }

    #[test]
    fn a_saved_session_round_trips_through_the_database() {
        let (state, project) = (TempState::new("rt-state"), TempState::new("rt-proj"));
        let saved = saved_for(&project.0, NOW - 1000);
        let key = store(&state.0, &project.0, &saved);
        let (file, back) = load_latest(&state.0, &project.0, NOW, None).unwrap();
        assert_eq!(file, key);
        assert_eq!((back.saved_ms, back.project.as_str()), (NOW - 1000, saved.project.as_str()));
        assert_eq!(back.current, Some((ProviderId::Claude, "m1".into())));
        assert_eq!(back.sessions.session_id(ProviderId::Claude), Some("s1"));
        let info = saved_session_info_in(&state.0, &project.0, NOW).unwrap();
        assert_eq!(info, SessionInfo { turns: 1, last_used_ms: NOW - 1000, providers: vec![ProviderId::Claude], current: back.current });
        assert_eq!(load_path(&project.0, &key).unwrap().saved_ms, NOW - 1000);
        assert_eq!(revision(&key), Some(1));
        assert!(!key.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(state.0.join(session_db::DB_FILE)).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
    }

    #[test]
    fn another_project_s_session_is_not_ours() {
        let (state, project) = (TempState::new("bad-state"), TempState::new("bad-proj"));
        assert_eq!(load_latest(&state.0, &project.0, NOW, None).unwrap_err(), ResumeError::NotFound);
        let mut other = saved_for(&project.0, NOW);
        other.project = "/somewhere/else".into();
        let key = new_session_file(&state.0, &project.0, NOW);
        save(&state.0, &key, &other, None).unwrap();
        assert_eq!(load_latest(&state.0, &project.0, NOW, None).unwrap_err(), ResumeError::NotFound);
        assert_eq!(load_path(&project.0, &key).unwrap_err(), ResumeError::NotFound);
        assert_eq!(load_path(&project.0, Path::new("/nowhere/1-1.json")).unwrap_err(), ResumeError::NotFound);
    }

    #[test]
    fn sessions_older_than_fourteen_days_are_not_offered_at_start_but_are_listed() {
        let (state, project) = (TempState::new("age-state"), TempState::new("age-proj"));
        let key = store(&state.0, &project.0, &saved_for(&project.0, NOW - 13 * DAY));
        assert!(saved_session_info_in(&state.0, &project.0, NOW).is_some());
        save(&state.0, &key, &saved_for(&project.0, NOW - 15 * DAY), Some(1)).unwrap();
        assert_eq!(saved_session_info_in(&state.0, &project.0, NOW), None);
        assert_eq!(load_latest(&state.0, &project.0, NOW, None).unwrap_err(), ResumeError::NotFound);
        assert_eq!(list_sessions(&state.0, &project.0, NOW, None).len(), 1, "the history keeps it");
    }

    #[test]
    fn the_most_recent_session_other_than_the_current_one_is_found() {
        let (state, project) = (TempState::new("latest-state"), TempState::new("latest-proj"));
        let old = store(&state.0, &project.0, &saved_for(&project.0, NOW - 3 * DAY));
        let newer = store(&state.0, &project.0, &saved_for(&project.0, NOW - DAY));
        let expired = store(&state.0, &project.0, &saved_for(&project.0, NOW - 20 * DAY));
        assert_eq!(load_latest(&state.0, &project.0, NOW, None).unwrap().0, newer);
        assert_eq!(load_latest(&state.0, &project.0, NOW, Some(&newer)).unwrap().0, old, "the running session is skipped");
        assert!(delete(&state.0, &old));
        assert_eq!(load_latest(&state.0, &project.0, NOW, Some(&newer)).unwrap_err(), ResumeError::NotFound);
        assert!(session_files(&state.0, &project.0).contains(&expired), "an expired session is ignored, not deleted by a lookup");
    }

    #[test]
    fn old_files_are_taken_in_once_including_the_single_legacy_file() {
        let (state, project) = (TempState::new("legacy-state"), TempState::new("legacy-proj"));
        let legacy = legacy_session_file(&state.0, &project.0);
        let folder = project_sessions_dir(&state.0, &project.0);
        std::fs::create_dir_all(&folder).unwrap();
        let render = crate::infrastructure::saved_session_wire::render;
        write_atomic(&legacy, &render(&saved_for(&project.0, NOW - DAY))).unwrap();
        write_atomic(&folder.join("1-1.json"), "{ broken").unwrap();
        let file = folder.join(format!("{}-7.json", NOW - 2 * DAY));
        write_atomic(&file, &render(&saved_for(&project.0, NOW - 2 * DAY))).unwrap();
        assert_eq!(load_latest(&state.0, &project.0, NOW, None).unwrap().0, legacy);
        assert_eq!(load_latest(&state.0, &project.0, NOW, Some(&legacy)).unwrap().0, file);
        assert_eq!(session_files(&state.0, &project.0).len(), 2, "the damaged file is skipped");
        let newer = store(&state.0, &project.0, &saved_for(&project.0, NOW - 1000));
        assert_eq!(load_latest(&state.0, &project.0, NOW, None).unwrap().0, newer);
    }

    #[test]
    fn new_session_keys_never_collide() {
        let (state, project) = (TempState::new("collide-state"), TempState::new("collide-proj"));
        let first = store(&state.0, &project.0, &saved_for(&project.0, NOW));
        let second = new_session_file(&state.0, &project.0, NOW);
        assert_ne!(first, second, "a session started in the same millisecond must not take over the first one's key");
        assert_eq!(second.parent(), Some(project_sessions_dir(&state.0, &project.0).as_path()));
    }

    #[test]
    fn a_save_over_a_newer_revision_continues_under_a_new_key() {
        let (state, project) = (TempState::new("rev-state"), TempState::new("rev-proj"));
        let key = store(&state.0, &project.0, &saved_for(&project.0, NOW));
        assert_eq!(save(&state.0, &key, &saved_for(&project.0, NOW + 1), Some(1)).unwrap(), SavedAt { key: key.clone(), rev: 2 });
        let late = save(&state.0, &key, &saved_for(&project.0, NOW + 2), Some(1)).unwrap();
        assert_ne!(late.key, key);
        assert_eq!(late.rev, 1);
        assert_eq!(session_files(&state.0, &project.0).len(), 2);
    }

    #[test]
    fn the_first_listed_session_is_the_first_of_the_list() {
        let (state, project) = (TempState::new("first-state"), TempState::new("first-proj"));
        let first = |current: Option<&Path>| {
            let shown = first_listed(&state.0, &project.0, current);
            let listed = list_sessions(&state.0, &project.0, NOW, current).into_iter().next();
            assert_eq!(shown, listed.map(|e| (e.title, e.info.last_used_ms)));
            shown.map(|(_, saved_ms)| saved_ms)
        };
        assert_eq!(first(None), None);
        let keys: Vec<PathBuf> = (1..=4).map(|n| store(&state.0, &project.0, &saved_for(&project.0, NOW + n))).collect();
        let other = TempState::new("first-other");
        store(&state.0, &other.0, &saved_for(&other.0, NOW + 9));
        let mut empty = saved_for(&project.0, NOW + 10);
        empty.sessions = Sessions::new();
        store(&state.0, &project.0, &empty);
        assert_eq!(first(None), Some(NOW + 4));
        assert_eq!(first(Some(&keys[3])), Some(NOW + 3), "not the one that is running");
        let mark = |key: &Path, pinned: bool, archived: bool| {
            let db = session_db::open(&state.0).unwrap();
            let key = crate::domain::session_meta::key_of(key);
            db.execute("INSERT INTO marks (key, tags, pinned, archived) VALUES (?1, '[]', ?2, ?3)", rusqlite::params![key, pinned, archived]).unwrap();
        };
        mark(&keys[3], false, true);
        assert_eq!(first(None), Some(NOW + 3), "nor an archived one");
        mark(&keys[0], true, false);
        assert_eq!(first(None), Some(NOW + 1), "a pinned one leads the list");
    }

    #[test]
    fn each_project_has_its_own_sessions_and_the_name_is_stable() {
        let state = TempState::new("iso-state");
        let (a, b) = (TempState::new("iso-a"), TempState::new("iso-b"));
        assert_ne!(project_sessions_dir(&state.0, &a.0), project_sessions_dir(&state.0, &b.0));
        let roundabout = a.0.join("..").join(a.0.file_name().unwrap());
        assert_eq!(project_sessions_dir(&state.0, &a.0), project_sessions_dir(&state.0, &roundabout));
        store(&state.0, &a.0, &saved_for(&a.0, NOW));
        assert!(saved_session_info_in(&state.0, &a.0, NOW).is_some());
        assert_eq!(saved_session_info_in(&state.0, &b.0, NOW), None);
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn a_saved_session_without_turns_is_not_offered() {
        let (state, project) = (TempState::new("empty-state"), TempState::new("empty-proj"));
        let mut saved = saved_for(&project.0, NOW);
        saved.sessions = Sessions::new();
        store(&state.0, &project.0, &saved);
        assert_eq!(saved_session_info_in(&state.0, &project.0, NOW), None);
        assert!(list_sessions(&state.0, &project.0, NOW, None).is_empty());
    }

    #[test]
    fn search_reaches_what_a_stopped_turn_wrote_and_not_the_note_for_the_models() {
        let state = TempState::new("search-stopped");
        let mut sessions = Sessions::new();
        sessions.record_interrupted("go", ProviderId::Claude, "m", "half of it", vec![], Default::default());
        let saved = SavedSession { project: "/p".into(), saved_ms: 1, sessions, current: None, mode: None };
        save(&state.0, &new_session_file(&state.0, Path::new("/p"), 1), &saved, None).unwrap();
        assert_eq!((search(&state.0, "half").len(), search(&state.0, "interrupted").len()), (1, 0));
    }

    #[test]
    fn search_reaches_every_turn() {
        let (state, project) = (TempState::new("search-state"), TempState::new("search-proj"));
        let key = store(&state.0, &project.0, &saved_for(&project.0, NOW));
        assert_eq!(search(&state.0, "hello"), vec![key]);
        assert!(search(&state.0, "nothing").is_empty());
    }

    #[test]
    fn golden_saved_session() {
        let state = TempState::new("golden-state");
        let written = |name: &str, saved: &SavedSession| {
            let path = state.0.join(name);
            write_atomic(&path, &crate::infrastructure::saved_session_wire::render(saved)).unwrap();
            std::fs::read_to_string(&path).unwrap()
        };
        let mut typical = Sessions::new();
        typical.set_session_id(ProviderId::Claude, "sess-1".into());
        typical.record(rec(ProviderId::Claude, "add a retry", "done", &["Edit src/a.rs", "Bash cargo test"], true));
        let typical = SavedSession { project: "/work/app".into(), saved_ms: NOW, sessions: typical, current: Some((ProviderId::Claude, "m1".into())), mode: None };

        let mut odd = Sessions::new();
        odd.set_name(Some("  the \"big\"\n refactor  "));
        odd.set_session_id(ProviderId::Codex, "sess-2".into());
        odd.record(rec(ProviderId::Codex, "ask é ✓\ttab", &"x".repeat(SAVED_REPLY_CHARS + 10), &[], true));
        odd.record_failed(rec(ProviderId::Gemini, "again", "(no answer: login)", &["Read b.rs"], false));
        odd.record_interrupted("stop it", ProviderId::Claude, "m2", "", vec![], Default::default());
        let odd = SavedSession { project: "/work/app \\ \"x\"".into(), saved_ms: NOW + 1, sessions: odd, current: None, mode: None };

        let empty = SavedSession { project: "/work/empty".into(), saved_ms: 0, sessions: Sessions::new(), current: None, mode: None };
        let actual = format!(
            "## typical: one answered turn\n{}\n## unusual: named, cut reply, failed and interrupted turns, escapes\n{}\n## unusual: nothing yet\n{}\n",
            written("a.json", &typical),
            written("b.json", &odd),
            written("c.json", &empty),
        );
        let golden = golden!("session/saved_session.txt");
        assert_eq!(golden.split_once('\n').unwrap().1, actual);
    }
}
