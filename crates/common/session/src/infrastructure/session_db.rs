//! The session database, `<state dir>/sessions.db`: every saved session of every project and
//! their marks, in one SQLite file the terminal and the desktop app share. WAL mode lets both
//! read while one writes; writers take turns (a busy wait of a few seconds), so the two never
//! corrupt each other. Each session keeps the key it has always had (the path of its old file,
//! `<state>/sessions/<project hash>/<time>-<pid>.json`), so marks and callers carry over, and
//! a revision so a save can tell when someone else has written the session since it was read.
//!
//! The first open imports the JSON files and the marks file the store used to keep, then leaves
//! them where they are as a backup.

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kael_backend::Mode;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

use crate::domain::said::{Said, Sought};
use crate::domain::saved_session::SavedSession;
use crate::domain::session::Sessions;
use crate::domain::session_name::NameSource;
use crate::domain::session_meta::{Meta, MetaStore};
use crate::infrastructure::{plan_db, saved_session_wire, task_db};

/// The database file, in the state folder.
pub const DB_FILE: &str = "sessions.db";

/// The layout this build reads and writes (`PRAGMA user_version`). A newer database is left
/// alone rather than written by an older program. 1: sessions, marks, text index.
/// 2: a summary of each session (title, providers, mark key) beside it, so lists page
/// through small columns without reading whole sessions.
const SCHEMA: i64 = 2;

/// Layout 2, on top of layout 1: the sessions table rebuilt with a stable integer id (the
/// search text is keyed by it; a plain rowid may change on `VACUUM`) and the summary
/// columns, read by an index on time and key.
const SUMMARY: &str = "
CREATE TABLE sessions_v2 (
    id        INTEGER PRIMARY KEY,
    key       TEXT NOT NULL UNIQUE,
    project   TEXT NOT NULL,
    saved_ms  INTEGER NOT NULL,
    turns     INTEGER NOT NULL,
    rev       INTEGER NOT NULL,
    title     TEXT NOT NULL DEFAULT '',
    providers TEXT NOT NULL DEFAULT '',
    mark_key  TEXT NOT NULL DEFAULT '',
    body      TEXT NOT NULL
);
INSERT INTO sessions_v2 (key, project, saved_ms, turns, rev, body)
    SELECT key, project, saved_ms, turns, rev, body FROM sessions;
DROP TABLE sessions;
ALTER TABLE sessions_v2 RENAME TO sessions;
CREATE INDEX sessions_by_project ON sessions (project, saved_ms DESC);
CREATE INDEX sessions_by_time ON sessions (saved_ms DESC, key DESC);
";

/// How long a writer waits for the other program's write to finish.
const BUSY_WAIT: Duration = Duration::from_secs(5);

const CREATE: &str = "
CREATE TABLE IF NOT EXISTS sessions (
    key      TEXT PRIMARY KEY,
    project  TEXT NOT NULL,
    saved_ms INTEGER NOT NULL,
    turns    INTEGER NOT NULL,
    rev      INTEGER NOT NULL,
    body     TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS sessions_by_project ON sessions (project, saved_ms DESC);
CREATE INDEX IF NOT EXISTS sessions_by_time ON sessions (saved_ms DESC);
CREATE TABLE IF NOT EXISTS marks (
    key      TEXT PRIMARY KEY,
    tags     TEXT NOT NULL,
    pinned   INTEGER NOT NULL,
    archived INTEGER NOT NULL
);
CREATE VIRTUAL TABLE IF NOT EXISTS sessions_text USING fts5 (key UNINDEXED, text);
";

/// The sessions whose search text is older than their body, by id. A save only notes the
/// session here; the text is rebuilt when a search first needs it, so saving a long session
/// each turn does not re-index all of it each turn. Not part of the layout number: an older
/// program ignores the table (and does not know the index may lag).
const UNINDEXED: &str = "CREATE TABLE IF NOT EXISTS sessions_unindexed (id INTEGER PRIMARY KEY);";

/// The ids that providers' CLIs gave the conversations of saved sessions, also those a session no
/// longer goes on with: a chat of one of these is Kael's, not one started in the provider's app.
/// Not part of the layout number, like [`UNINDEXED`].
const CLI_THREADS: &str = "CREATE TABLE IF NOT EXISTS cli_threads (id TEXT PRIMARY KEY) WITHOUT ROWID;";

/// One stored session.
#[derive(Debug, Clone)]
pub struct Row {
    pub key: PathBuf,
    pub saved: SavedSession,
    /// Bumped by every save.
    pub rev: u64,
    /// Size of the stored session.
    pub bytes: u64,
}

/// Where a save went: the key it was written under (a new one when the session had been
/// written by someone else since it was read) and its new revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub key: PathBuf,
    pub rev: u64,
}

fn io(e: rusqlite::Error) -> std::io::Error {
    std::io::Error::other(e)
}

fn key_text(key: &Path) -> String {
    key.to_string_lossy().into_owned()
}

/// The state folder a session key belongs to: the parent of the `sessions` folder it names.
pub fn state_of_key(key: &Path) -> Option<PathBuf> {
    key.ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "sessions"))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

/// Opens (creating, and on first use importing the old files) the database in `state_dir`.
pub fn open(state_dir: &Path) -> std::io::Result<Connection> {
    create_private_dir(state_dir)?;
    let path = state_dir.join(DB_FILE);
    ensure_private_file(&path)?;
    for sidecar in sidecar_paths(&path) {
        ensure_existing_private_file(&sidecar)?;
    }
    let mut conn = Connection::open(&path).map_err(io)?;
    conn.busy_timeout(BUSY_WAIT).map_err(io)?;
    conn.pragma_update(None, "journal_mode", "WAL").map_err(io)?;
    conn.pragma_update(None, "synchronous", "NORMAL").map_err(io)?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(io)?;
    if version > SCHEMA {
        return Err(std::io::Error::other(format!(
            "{} was written by a newer version (layout {version}); update to use it",
            path.display()
        )));
    }
    conn.execute_batch(UNINDEXED)
        .and_then(|()| conn.execute_batch(CLI_THREADS))
        .and_then(|()| conn.execute_batch(plan_db::TABLE))
        .and_then(|()| conn.execute_batch(task_db::TABLE))
        .map_err(io)?;
    if version < SCHEMA {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(io)?;
        let again: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(io)?;
        if again < 1 {
            tx.execute_batch(CREATE).map_err(io)?;
        }
        if again < 2 {
            tx.execute_batch(SUMMARY).map_err(io)?;
            fill_summaries(&tx)?;
        }
        if again < 1 {
            import_files(&tx, state_dir)?;
        }
        if again < SCHEMA {
            tx.pragma_update(None, "user_version", SCHEMA).map_err(io)?;
        }
        tx.commit().map_err(io)?;
    }
    ensure_existing_private_file(&path)?;
    for sidecar in sidecar_paths(&path) {
        ensure_existing_private_file(&sidecar)?;
    }
    Ok(conn)
}

fn sidecar_paths(db_path: &Path) -> [PathBuf; 2] {
    let base = db_path.as_os_str();
    let mut wal = std::ffi::OsString::from(base);
    wal.push("-wal");
    let mut shm = std::ffi::OsString::from(base);
    shm.push("-shm");
    [PathBuf::from(wal), PathBuf::from(shm)]
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let clean: PathBuf = dir.components().collect();
    match std::fs::symlink_metadata(&clean) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("refusing non-directory or symlink state dir {}", clean.display()),
                ));
            }
            if meta.permissions().mode() & 0o077 != 0 {
                std::fs::set_permissions(&clean, std::fs::Permissions::from_mode(0o700))?;
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&clean)?;
            std::fs::set_permissions(&clean, std::fs::Permissions::from_mode(0o700))?;
            Ok(())
        }
        Err(e) => Err(e),
    }
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

#[cfg(unix)]
fn ensure_private_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => ensure_existing_private_file(path),
        Err(e) => Err(e),
    }
}

#[cfg(not(unix))]
fn ensure_private_file(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn ensure_existing_private_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let file = match std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("refusing symlink session database {}", path.display()),
            ));
        }
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing non-regular session database {}", path.display()),
        ));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn ensure_existing_private_file(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Every session file and the marks file of the old store, taken in as they are. A file
/// that can't be read is skipped (it stays on disk).
fn import_files(conn: &Connection, state_dir: &Path) -> std::io::Result<()> {
    let root = state_dir.join("sessions");
    let entries = std::fs::read_dir(&root).into_iter().flatten().filter_map(|e| e.ok().map(|e| e.path()));
    let files = entries.flat_map(|p| {
        if p.is_dir() {
            std::fs::read_dir(p).into_iter().flatten().filter_map(|e| e.ok().map(|e| e.path())).collect()
        } else {
            vec![p]
        }
    });
    for path in files.filter(|p| p.extension().is_some_and(|x| x == "json")) {
        let Some(saved) = std::fs::read_to_string(&path).ok().and_then(|t| saved_session_wire::parse(&t).ok()) else {
            continue;
        };
        insert(conn, &path, &saved, 1)?;
    }
    for (key, meta) in crate::infrastructure::session_meta::load_file(state_dir).entries() {
        put_mark(conn, key, meta)?;
    }
    Ok(())
}

/// Writes the summary columns of every session stored before they existed, and rebuilds
/// the search text keyed by the sessions' ids.
fn fill_summaries(conn: &Connection) -> std::io::Result<()> {
    conn.execute("DELETE FROM sessions_text", []).map_err(io)?;
    let rows: Vec<(String, String)> = {
        let mut stmt = conn.prepare("SELECT key, body FROM sessions").map_err(io)?;
        let found = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(io)?.filter_map(Result::ok).collect();
        found
    };
    for (key, body) in rows {
        if let Ok(saved) = saved_session_wire::parse(&body) {
            let (title, providers, mark_key) = summary_of(Path::new(&key), &saved);
            conn.execute(
                "UPDATE sessions SET title = ?2, providers = ?3, mark_key = ?4 WHERE key = ?1",
                params![key, title, providers, mark_key],
            )
            .map_err(io)?;
            index_text(conn, &key, &saved)?;
        }
    }
    Ok(())
}

/// What a list shows of a session: its title, the providers that answered (in order, as
/// `claude,codex`), and the key its marks are kept under.
fn summary_of(key: &Path, saved: &SavedSession) -> (String, String, String) {
    let title = saved.sessions.title().unwrap_or_else(|| "(no message)".to_string());
    let providers: Vec<&str> = saved.sessions.providers_used().iter().map(|p| p.as_str()).collect();
    (title, providers.join(","), crate::domain::session_meta::key_of(key))
}

/// Everything searchable about a session, one line per piece.
fn search_text(saved: &SavedSession) -> String {
    let log = saved.sessions.log();
    let size = log.iter().map(|t| t.prompt.len() + t.reply.len() + 2 + t.tools.iter().map(|x| x.len() + 1).sum::<usize>()).sum::<usize>();
    let mut text = String::with_capacity(size + 256);
    text.push_str(&saved.sessions.title().unwrap_or_default());
    for turn in log {
        let reply = turn.written().unwrap_or(&turn.reply);
        for line in [turn.prompt.as_str(), reply].into_iter().chain(turn.tools.iter().map(String::as_str)) {
            text.push('\n');
            text.push_str(line);
        }
    }
    text
}

fn insert(conn: &Connection, key: &Path, saved: &SavedSession, rev: u64) -> std::io::Result<()> {
    let (title, providers, mark_key) = summary_of(key, saved);
    let key = key_text(key);
    let body = saved_session_wire::render_full(saved);
    conn.prepare_cached(
        "INSERT INTO sessions (key, project, saved_ms, turns, rev, body, title, providers, mark_key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (key) DO UPDATE SET project = excluded.project, saved_ms = excluded.saved_ms,
             turns = excluded.turns, rev = excluded.rev, body = excluded.body, title = excluded.title,
             providers = excluded.providers, mark_key = excluded.mark_key",
    )
    .and_then(|mut stmt| stmt.execute(params![key, saved.project, to_i64(saved.saved_ms), to_i64(saved.sessions.turns() as u64), to_i64(rev), body, title, providers, mark_key]))
    .map_err(io)?;
    for id in saved.sessions.ids.values() {
        note_thread(conn, id)?;
    }
    conn.prepare_cached("INSERT OR IGNORE INTO sessions_unindexed (id) SELECT id FROM sessions WHERE key = ?1")
        .and_then(|mut stmt| stmt.execute(params![key]))
        .map_err(io)?;
    Ok(())
}

/// Rebuilds the search text of every session saved since it was last built, so a search sees
/// every save. Cheap (one lookup) when nothing is waiting.
fn refresh_index(conn: &Connection) -> std::io::Result<()> {
    let waiting = conn.query_row("SELECT 1 FROM sessions_unindexed LIMIT 1", [], |_| Ok(())).optional().map_err(io)?;
    if waiting.is_none() {
        return Ok(());
    }
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate).map_err(io)?;
    let rows: Vec<(String, String)> = {
        let mut stmt = tx.prepare("SELECT s.key, s.body FROM sessions_unindexed u JOIN sessions s ON s.id = u.id").map_err(io)?;
        let found = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(io)?.filter_map(Result::ok).collect();
        found
    };
    for (key, body) in rows {
        if let Ok(saved) = saved_session_wire::parse(&body) {
            index_text(&tx, &key, &saved)?;
        }
    }
    tx.execute("DELETE FROM sessions_unindexed", []).map_err(io)?;
    tx.commit().map_err(io)
}

/// (Re)writes the search text of the session under `key`. The text row shares the session
/// row's id, so replacing it is a lookup, not a scan of the index.
fn index_text(conn: &Connection, key: &str, saved: &SavedSession) -> std::io::Result<()> {
    let rowid: i64 = conn.query_row("SELECT id FROM sessions WHERE key = ?1", params![key], |r| r.get(0)).map_err(io)?;
    conn.execute("DELETE FROM sessions_text WHERE rowid = ?1", params![rowid]).map_err(io)?;
    conn.execute("INSERT INTO sessions_text (rowid, key, text) VALUES (?1, ?2, ?3)", params![rowid, key, search_text(saved)]).map_err(io)?;
    Ok(())
}

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn to_u64(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

/// Saves `saved` under `key`. `base` is the revision the caller read (`None` for a new
/// session). When the stored session has moved on since (another program saved it), the
/// save goes to `fork_key()` instead, so neither side's turns are lost. The mode the stored
/// session was left in stays: only [`leave_in`] changes it, for a program that has the session
/// open too may not have heard of it. So does its name, unless this program changed its own.
pub fn save(conn: &mut Connection, key: &Path, saved: &SavedSession, base: Option<u64>, fork_key: impl Fn(&Connection) -> PathBuf) -> std::io::Result<Written> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(io)?;
    let left = "SELECT rev, json_extract(body, '$.mode'), json_extract(body, '$.sessions.name'), json_extract(body, '$.sessions.name_source') FROM sessions WHERE key = ?1";
    let stored: Option<(i64, [Option<String>; 3])> =
        tx.query_row(left, params![key_text(key)], |r| Ok((r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?]))).optional().map_err(io)?;
    let written = match (stored.as_ref().map(|(rev, _)| to_u64(*rev)), base) {
        (None, _) => Written { key: key.to_path_buf(), rev: 1 },
        (Some(now), Some(read)) if now == read => Written { key: key.to_path_buf(), rev: now + 1 },
        _ => Written { key: fork_key(&tx), rev: 1 },
    };
    let mut saved = Cow::Borrowed(saved);
    if let Some((_, [mode, name, source])) = stored.filter(|_| written.key == key) {
        if let Some(mode) = mode.and_then(|m| m.parse().ok()).filter(|m| saved.mode != Some(*m)) {
            saved.to_mut().mode = Some(mode);
        }
        let (name, source) = (name.as_deref(), source.as_deref().and_then(NameSource::parse));
        if !saved.sessions.renamed && (saved.sessions.name(), saved.sessions.name_source()) != (name, source) {
            saved.to_mut().sessions.restore_name(name, source);
        }
    }
    insert(&tx, &written.key, &saved, written.rev)?;
    tx.commit().map_err(io)?;
    Ok(written)
}

fn row_of(key: String, body: String, rev: i64) -> Option<Row> {
    let saved = saved_session_wire::parse(&body).ok()?;
    Some(Row { key: PathBuf::from(key), bytes: body.len() as u64, saved, rev: to_u64(rev) })
}

/// The session stored under `key`.
pub fn get(conn: &Connection, key: &Path) -> std::io::Result<Option<Row>> {
    let found: Option<(String, String, i64)> = conn
        .query_row("SELECT key, body, rev FROM sessions WHERE key = ?1", params![key_text(key)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .map_err(io)?;
    Ok(found.and_then(|(k, b, r)| row_of(k, b, r)))
}

/// A session's text as it is stored, with what its row says of it.
pub struct Text {
    pub body: String,
    pub title: String,
    /// How many turns its log has.
    pub turns: u64,
}

/// The text of the session stored under `key`, not read any further.
pub fn text(conn: &Connection, key: &Path) -> std::io::Result<Option<Text>> {
    conn.query_row("SELECT body, title, turns FROM sessions WHERE key = ?1", params![key_text(key)], |r| {
        Ok(Text { body: r.get(0)?, title: r.get(1)?, turns: to_u64(r.get(2)?) })
    })
    .optional()
    .map_err(io)
}

/// The revision the session stored under `key` is at, read without its turns.
pub fn revision(conn: &Connection, key: &Path) -> std::io::Result<Option<u64>> {
    conn.query_row("SELECT rev FROM sessions WHERE key = ?1", params![key_text(key)], |r| r.get(0).map(to_u64)).optional().map_err(io)
}

/// Names the session stored under `key` as the person's own choice, one revision on, so a
/// program that holds it reads the name before it saves again. When it was last saved stays,
/// so it keeps its place in the lists. False when there is no such session.
pub fn rename(conn: &mut Connection, key: &Path, name: &str) -> std::io::Result<bool> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(io)?;
    let Some(mut row) = get(&tx, key)? else { return Ok(false) };
    row.saved.sessions.set_name(Some(name));
    insert(&tx, key, &row.saved, row.rev + 1)?;
    tx.commit().map_err(io)?;
    Ok(true)
}

/// Keeps `mode` as the one the session stored under `key` was left in. The revision stays, so a
/// turn that runs in it somewhere else still saves here and not in a second session.
pub fn leave_in(conn: &mut Connection, key: &Path, mode: Mode) -> std::io::Result<bool> {
    amend(conn, key, |saved| saved.mode.replace(mode) != Some(mode))
}

/// Has `rename` name the session stored under `key`, with the turns it has by now. The revision
/// stays, as in [`leave_in`].
pub fn name_in(conn: &mut Connection, key: &Path, rename: impl FnOnce(&mut Sessions)) -> std::io::Result<bool> {
    amend(conn, key, |saved| {
        let was = saved.sessions.full_name().cloned();
        rename(&mut saved.sessions);
        saved.sessions.full_name() != was.as_ref()
    })
}

/// Reads the session stored under `key` and writes it back as `change` leaves it (`false`: as it
/// was), with nobody writing in between and at the revision it has. `false` when there is none.
fn amend(conn: &mut Connection, key: &Path, change: impl FnOnce(&mut SavedSession) -> bool) -> std::io::Result<bool> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(io)?;
    let Some(mut row) = get(&tx, key)? else { return Ok(false) };
    if change(&mut row.saved) {
        insert(&tx, key, &row.saved, row.rev)?;
    }
    tx.commit().map_err(io)?;
    Ok(true)
}

/// The mode the session stored under `key` was left in, read without its turns; `None` for one
/// saved before that was kept, and where there is none.
pub fn left_in(conn: &Connection, key: &Path) -> std::io::Result<Option<Mode>> {
    let mode = conn
        .query_row("SELECT json_extract(body, '$.mode') FROM sessions WHERE key = ?1", params![key_text(key)], |r| r.get::<_, Option<String>>(0))
        .optional()
        .map_err(io)?;
    Ok(mode.flatten().and_then(|mode| mode.parse().ok()))
}

/// Whether a session is stored under `key`.
pub fn exists(conn: &Connection, key: &Path) -> bool {
    conn.query_row("SELECT 1 FROM sessions WHERE key = ?1", params![key_text(key)], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some()
}

fn rows(conn: &Connection, sql: &str, args: &[&dyn rusqlite::ToSql]) -> std::io::Result<Vec<Row>> {
    let mut stmt = conn.prepare(sql).map_err(io)?;
    let found = stmt
        .query_map(args, |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))
        .map_err(io)?
        .filter_map(Result::ok)
        .filter_map(|(k, b, r)| row_of(k, b, r))
        .collect();
    Ok(found)
}

/// Every session of the project keyed `project`, newest first.
pub fn of_project(conn: &Connection, project: &str) -> std::io::Result<Vec<Row>> {
    rows(conn, "SELECT key, body, rev FROM sessions WHERE project = ?1 ORDER BY saved_ms DESC, key DESC", &[&project])
}

/// The newest session of the project keyed `project` that is not under `skip` and that
/// `keep` accepts. Walks the keys newest first and reads whole sessions one at a time, so it
/// stops at the first match without reading the rest.
pub fn latest_of_project(conn: &Connection, project: &str, skip: Option<&Path>, keep: impl Fn(&SavedSession) -> bool) -> std::io::Result<Option<Row>> {
    let mut stmt = conn.prepare("SELECT key FROM sessions WHERE project = ?1 ORDER BY saved_ms DESC, key DESC").map_err(io)?;
    let mut keys = stmt.query(params![project]).map_err(io)?;
    while let Some(r) = keys.next().map_err(io)? {
        let key = PathBuf::from(r.get::<_, String>(0).map_err(io)?);
        if Some(key.as_path()) == skip {
            continue;
        }
        if let Some(row) = get(conn, &key)?.filter(|row| keep(&row.saved)) {
            return Ok(Some(row));
        }
    }
    Ok(None)
}

/// The keys of every session of the project keyed `project`, newest first, without reading
/// the sessions.
pub fn keys_of_project(conn: &Connection, project: &str) -> std::io::Result<Vec<PathBuf>> {
    let mut stmt = conn.prepare("SELECT key FROM sessions WHERE project = ?1 ORDER BY saved_ms DESC, key DESC").map_err(io)?;
    let keys = stmt
        .query_map(params![project], |r| r.get::<_, String>(0))
        .map_err(io)?
        .filter_map(Result::ok)
        .map(PathBuf::from)
        .collect();
    Ok(keys)
}

/// Every session, newest first.
pub fn all(conn: &Connection) -> std::io::Result<Vec<Row>> {
    rows(conn, "SELECT key, body, rev FROM sessions ORDER BY saved_ms DESC, key DESC", &[])
}

/// One session as a list shows it, read without the session itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub key: PathBuf,
    pub project: String,
    pub title: String,
    pub saved_ms: u64,
    pub turns: u64,
    /// Providers that answered, in the order they first did (`claude`, `codex`, …).
    pub providers: Vec<String>,
    pub pinned: bool,
    /// The session's tags (`/sessions tag`), sorted.
    pub tags: Vec<String>,
    /// Archived (`/sessions archive`): left out of the lists, shown by [`archived`].
    pub archived: bool,
}

/// Where a page of the list ends: the last session shown, by time then key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    pub saved_ms: u64,
    pub key: PathBuf,
}

const SUMMARY_COLUMNS: &str =
    "s.key, s.project, s.title, s.saved_ms, s.turns, s.providers, coalesce(m.pinned, 0), coalesce(m.tags, '[]'), coalesce(m.archived, 0)";
const WITH_MARKS: &str = "FROM sessions s LEFT JOIN marks m ON m.key = s.mark_key";

fn summary_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Summary> {
    let providers: String = r.get(5)?;
    Ok(Summary {
        key: PathBuf::from(r.get::<_, String>(0)?),
        project: r.get(1)?,
        title: r.get(2)?,
        saved_ms: to_u64(r.get(3)?),
        turns: to_u64(r.get(4)?),
        providers: providers.split(',').filter(|p| !p.is_empty()).map(String::from).collect(),
        pinned: r.get(6)?,
        tags: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
        archived: r.get(8)?,
    })
}

fn summaries_where(conn: &Connection, filter: &str, args: &[&dyn rusqlite::ToSql]) -> std::io::Result<Vec<Summary>> {
    let sql = format!("SELECT {SUMMARY_COLUMNS} {WITH_MARKS} WHERE s.turns > 0 AND coalesce(m.archived, 0) = 0 {filter}");
    let mut stmt = conn.prepare(&sql).map_err(io)?;
    let found = stmt.query_map(args, summary_row).map_err(io)?.filter_map(Result::ok).collect();
    Ok(found)
}

/// The pinned sessions (never archived, never empty), newest first. Lists show them above
/// the pages.
pub fn pinned(conn: &Connection) -> std::io::Result<Vec<Summary>> {
    summaries_where(conn, "AND m.pinned = 1 ORDER BY s.saved_ms DESC, s.key DESC", &[])
}

/// The first session a list of the project keyed `project` shows, leaving out the one under
/// `skip`: the newest pinned one, else the newest (never archived, never empty).
pub fn first_of_project(conn: &Connection, project: &str, skip: Option<&Path>) -> std::io::Result<Option<Summary>> {
    let skip = skip.map(key_text).unwrap_or_default();
    let filter = "AND s.project = ?1 AND s.key <> ?2 ORDER BY coalesce(m.pinned, 0) DESC, s.saved_ms DESC, s.key DESC LIMIT 1";
    Ok(summaries_where(conn, filter, &[&project, &skip])?.pop())
}

/// The archived sessions (never empty ones), newest first, at most `limit`.
pub fn archived(conn: &Connection, limit: usize) -> std::io::Result<Vec<Summary>> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let sql = format!("SELECT {SUMMARY_COLUMNS} {WITH_MARKS} WHERE s.turns > 0 AND m.archived = 1 ORDER BY s.saved_ms DESC, s.key DESC LIMIT ?1");
    let mut stmt = conn.prepare(&sql).map_err(io)?;
    let found = stmt.query_map(params![limit], summary_row).map_err(io)?.filter_map(Result::ok).collect();
    Ok(found)
}

/// One page of the other sessions, newest first: up to `limit` after `after` (from the
/// start when `None`). Read by time and key along an index, so a page costs the same however
/// long the history is.
pub fn page(conn: &Connection, after: Option<&Cursor>, limit: usize) -> std::io::Result<Vec<Summary>> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    match after {
        None => summaries_where(conn, "AND coalesce(m.pinned, 0) = 0 ORDER BY s.saved_ms DESC, s.key DESC LIMIT ?1", &[&limit]),
        Some(c) => summaries_where(
            conn,
            "AND coalesce(m.pinned, 0) = 0 AND (s.saved_ms, s.key) < (?1, ?2) ORDER BY s.saved_ms DESC, s.key DESC LIMIT ?3",
            &[&to_i64(c.saved_ms), &key_text(&c.key), &limit],
        ),
    }
}

/// The summary of the session stored under `key`, archived or not.
pub fn summary(conn: &Connection, key: &Path) -> std::io::Result<Option<Summary>> {
    let sql = format!("SELECT {SUMMARY_COLUMNS} {WITH_MARKS} WHERE s.key = ?1");
    conn.query_row(&sql, params![key_text(key)], summary_row).optional().map_err(io)
}

/// One page of the sessions whose text matches every word of `query`, best match first
/// (archived and empty ones left out): up to `limit`, skipping the first `offset`.
pub fn search_page(conn: &Connection, query: &str, offset: usize, limit: usize) -> std::io::Result<Vec<Summary>> {
    let Some(expr) = match_expression(query) else { return Ok(Vec::new()) };
    refresh_index(conn)?;
    let sql = format!(
        "SELECT {SUMMARY_COLUMNS} FROM sessions_text t JOIN sessions s ON s.id = t.rowid LEFT JOIN marks m ON m.key = s.mark_key
         WHERE sessions_text MATCH ?1 AND s.turns > 0 AND coalesce(m.archived, 0) = 0 ORDER BY t.rank LIMIT ?2 OFFSET ?3"
    );
    let mut stmt = conn.prepare(&sql).map_err(io)?;
    let found = stmt
        .query_map(params![expr, i64::try_from(limit).unwrap_or(i64::MAX), i64::try_from(offset).unwrap_or(i64::MAX)], summary_row)
        .map_err(io)?
        .filter_map(Result::ok)
        .collect();
    Ok(found)
}

/// Where in the session stored under `key` the words of `query` were said: the turn that holds
/// most of them, and what stands around them there. `None` when none does (only its title
/// answers), or it isn't stored.
pub fn said_in(conn: &Connection, key: &Path, query: &Sought) -> Option<Said> {
    let body: String = conn.query_row("SELECT body FROM sessions WHERE key = ?1", params![key_text(key)], |r| r.get(0)).ok()?;
    let newest = saved_session_wire::newest(&body, NEAR).ok()?;
    let log = newest.saved.sessions.log();
    if newest.older.is_none() || query.all_in(log) {
        return query.said_in(log);
    }
    query.said_in(saved_session_wire::parse(&body).ok()?.sessions.log())
}

/// How much of a session [`said_in`] looks through before all of it.
const NEAR: saved_session_wire::Reach = saved_session_wire::Reach { turns: 60, bytes: 256 * 1024, back_to: None, before: 0 };

/// Each word of `query` as a quoted prefix term, so punctuation typed is never syntax;
/// `None` when there are no words.
fn match_expression(query: &str) -> Option<String> {
    let terms: Vec<String> = query.split_whitespace().map(|w| format!("\"{}\"*", w.replace('"', "\"\""))).collect();
    (!terms.is_empty()).then(|| terms.join(" AND "))
}

/// The keys of the sessions whose text matches every word of `query`, best first.
pub fn search(conn: &Connection, query: &str) -> std::io::Result<Vec<PathBuf>> {
    let Some(expr) = match_expression(query) else { return Ok(Vec::new()) };
    refresh_index(conn)?;
    let mut stmt = conn
        .prepare("SELECT key FROM sessions_text WHERE sessions_text MATCH ?1 ORDER BY rank")
        .map_err(io)?;
    let keys = stmt
        .query_map(params![expr], |r| r.get::<_, String>(0))
        .map_err(io)?
        .filter_map(Result::ok)
        .map(PathBuf::from)
        .collect();
    Ok(keys)
}

/// Deletes the session stored under `key` (its marks and its plan with it), all or nothing. True when there
/// was one.
pub fn delete(conn: &mut Connection, key: &Path) -> std::io::Result<bool> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(io)?;
    let found = delete_in(&tx, key)?;
    tx.commit().map_err(io)?;
    Ok(found)
}

/// Deletes every session in `keys` (and their marks) in one transaction: all of them go, or
/// none. Returns how many there were.
pub fn delete_many(conn: &mut Connection, keys: &[PathBuf]) -> std::io::Result<usize> {
    if keys.is_empty() {
        return Ok(0);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(io)?;
    let mut found = 0;
    for key in keys {
        if delete_in(&tx, key)? {
            found += 1;
        }
    }
    tx.commit().map_err(io)?;
    Ok(found)
}

/// Keeps the id a provider's CLI gave one of Kael's conversations.
pub fn note_thread(conn: &Connection, id: &str) -> std::io::Result<()> {
    conn.prepare_cached("INSERT OR IGNORE INTO cli_threads (id) VALUES (?1)").and_then(|mut stmt| stmt.execute(params![id])).map_err(io)?;
    Ok(())
}

/// Every id a provider's CLI gave a conversation of `project`'s sessions, and of any session saved
/// since those ids are kept apart.
pub fn cli_threads(conn: &Connection, project: &str) -> std::io::Result<HashSet<String>> {
    let sql = "SELECT id FROM cli_threads UNION SELECT each.value FROM sessions, json_each(sessions.body, '$.sessions.ids') AS each WHERE project = ?1 AND each.type = 'text'";
    let mut stmt = conn.prepare(sql).map_err(io)?;
    let ids = stmt.query_map(params![project], |r| r.get(0)).map_err(io)?.filter_map(Result::ok).collect();
    Ok(ids)
}

/// The statements of one delete. The caller holds the transaction.
fn delete_in(conn: &Connection, key: &Path) -> std::io::Result<bool> {
    let text = key_text(key);
    let planned = plan_db::conversation_with_plan(conn, key);
    let rowid: Option<i64> = conn.query_row("SELECT id FROM sessions WHERE key = ?1", params![text], |r| r.get(0)).optional().map_err(io)?;
    if let Some(rowid) = rowid {
        conn.execute("DELETE FROM sessions_text WHERE rowid = ?1", params![rowid]).map_err(io)?;
        conn.execute("DELETE FROM sessions_unindexed WHERE id = ?1", params![rowid]).map_err(io)?;
    }
    let n = conn.execute("DELETE FROM sessions WHERE key = ?1", params![text]).map_err(io)?;
    conn.execute("DELETE FROM marks WHERE key = ?1", params![crate::domain::session_meta::key_of(key)]).map_err(io)?;
    if let Some(conversation) = planned {
        plan_db::delete_unless_used(conn, &conversation)?;
    }
    Ok(n > 0)
}

fn put_mark(conn: &Connection, key: &str, meta: &Meta) -> std::io::Result<()> {
    let tags = serde_json::to_string(&meta.tags).map_err(std::io::Error::other)?;
    conn.execute(
        "INSERT INTO marks (key, tags, pinned, archived) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (key) DO UPDATE SET tags = excluded.tags, pinned = excluded.pinned, archived = excluded.archived",
        params![key, tags, meta.pinned, meta.archived],
    )
    .map_err(io)?;
    Ok(())
}

/// Every session's marks.
pub fn marks(conn: &Connection) -> std::io::Result<MetaStore> {
    let mut stmt = conn.prepare("SELECT key, tags, pinned, archived FROM marks").map_err(io)?;
    let entries = stmt
        .query_map([], |r| {
            let tags: String = r.get(1)?;
            Ok((
                r.get::<_, String>(0)?,
                Meta { tags: serde_json::from_str(&tags).unwrap_or_default(), pinned: r.get(2)?, archived: r.get(3)? },
            ))
        })
        .map_err(io)?
        .filter_map(Result::ok)
        .collect();
    Ok(MetaStore::from_entries(entries))
}

/// Changes the marks of the sessions in `keys` as they are now, in one transaction: all of
/// them or none, with every other session's left as another program may have just set them.
/// A session with no marks left is forgotten.
pub fn change_marks(conn: &mut Connection, keys: &[PathBuf], change: &dyn Fn(&mut Meta)) -> std::io::Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(io)?;
    for session in keys {
        let key = crate::domain::session_meta::key_of(session);
        let was = tx
            .query_row("SELECT tags, pinned, archived FROM marks WHERE key = ?1", params![key], |r| {
                let tags: String = r.get(0)?;
                Ok(Meta { tags: serde_json::from_str(&tags).unwrap_or_default(), pinned: r.get(1)?, archived: r.get(2)? })
            })
            .optional()
            .map_err(io)?;
        let mut one = MetaStore::from_entries(was.map(|meta| (key.clone(), meta)).into_iter().collect());
        one.update(session, change);
        match one.entries().get(&key) {
            Some(meta) => put_mark(&tx, &key, meta)?,
            None => drop(tx.execute("DELETE FROM marks WHERE key = ?1", params![key]).map_err(io)?),
        }
    }
    tx.commit().map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::session::Sessions;
    use crate::domain::turn_record::TurnRecord;
    use kael_shared::ProviderId;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jev-sessdb-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn saved(project: &str, prompt: &str, reply: &str, at: u64) -> SavedSession {
        let mut sessions = Sessions::new();
        let tools = if prompt.contains("lexer") { vec!["Edit src/lexer.rs".to_string()] } else { Vec::new() };
        sessions.record(TurnRecord {
            prompt: prompt.into(),
            provider: ProviderId::Claude,
            model: "m".into(),
            reply: reply.into(),
            tools,
            ok: true,
            shown: Default::default(),
        });
        SavedSession { project: project.into(), saved_ms: at, sessions, current: None, mode: None }
    }

    #[test]
    fn a_session_round_trips_with_its_whole_reply() {
        let state = temp("roundtrip");
        let mut db = open(&state).unwrap();
        let key = state.join("sessions/abc/1-1.json");
        let long = "r".repeat(20_000);
        let w = save(&mut db, &key, &saved("/p", "hi", &long, 5), None, |_| unreachable!()).unwrap();
        assert_eq!(w, Written { key: key.clone(), rev: 1 });
        let row = get(&db, &key).unwrap().unwrap();
        assert_eq!(row.saved.sessions.log()[0].reply.len(), 20_000, "nothing cut off");
        assert_eq!(row.rev, 1);
        assert_eq!(state_of_key(&key), Some(state.clone()));
        assert_eq!(of_project(&db, "/p").unwrap().len(), 1);
        assert!(exists(&db, &key));
        assert!(delete(&mut db, &key).unwrap());
        assert!(get(&db, &key).unwrap().is_none());
    }

    #[test]
    fn the_conversations_kael_had_stay_known_after_their_session_is_gone() {
        let state = temp("threads");
        let mut db = open(&state).unwrap();
        let key = state.join("sessions/x/1-1.json");
        let mut one = saved("/p", "hi", "ok", 1);
        one.sessions.set_session_id(ProviderId::Codex, "first".into());
        let rev = save(&mut db, &key, &one, None, |_| unreachable!()).unwrap().rev;
        one.sessions.set_session_id(ProviderId::Codex, "second".into());
        save(&mut db, &key, &one, Some(rev), |_| unreachable!()).unwrap();
        delete(&mut db, &key).unwrap();
        assert_eq!(cli_threads(&db, "/p").unwrap(), HashSet::from(["first".to_string(), "second".to_string()]));
    }

    #[test]
    fn sessions_saved_before_their_conversations_were_kept_apart_count_too() {
        let state = temp("old-threads");
        let mut db = open(&state).unwrap();
        for project in ["/p", "/other"] {
            let mut one = saved(project, "hi", "ok", 1);
            one.sessions.set_session_id(ProviderId::Grok, format!("of {project}"));
            save(&mut db, &state.join(format!("sessions/{}/1-1.json", &project[1..])), &one, None, |_| unreachable!()).unwrap();
        }
        db.execute("DELETE FROM cli_threads", []).unwrap();
        assert_eq!(cli_threads(&db, "/p").unwrap(), HashSet::from(["of /p".to_string()]));
    }

    fn count(db: &Connection, table: &str) -> i64 {
        db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn delete_takes_the_search_text_and_marks_with_it() {
        let state = temp("delete");
        let mut db = open(&state).unwrap();
        let keys: Vec<PathBuf> = (1..=3u64)
            .map(|i| {
                let key = state.join(format!("sessions/x/{i}-1.json"));
                save(&mut db, &key, &saved("/p", &format!("task {i}"), "ok", i), None, |_| unreachable!()).unwrap();
                key
            })
            .collect();
        change_marks(&mut db, &keys, &|m| m.pinned = true).unwrap();
        refresh_index(&db).unwrap(); // saves index lazily: build the text the deletes must take

        assert!(delete(&mut db, &keys[0]).unwrap());
        assert_eq!((count(&db, "sessions"), count(&db, "sessions_text"), count(&db, "marks")), (2, 2, 2));
        assert!(search(&db, "task").unwrap().iter().all(|k| k != &keys[0]));
        assert!(!marks(&db).unwrap().is_pinned(&keys[0]));
        assert!(!delete(&mut db, &keys[0]).unwrap(), "already gone");

        assert_eq!(delete_many(&mut db, &keys).unwrap(), 2, "the missing one is not counted");
        assert_eq!((count(&db, "sessions"), count(&db, "sessions_text"), count(&db, "marks")), (0, 0, 0));
    }

    #[test]
    fn a_rename_is_the_person_s_name_and_moves_nothing_but_the_revision() {
        let dir = temp("rename");
        let mut db = open(&dir).unwrap();
        let key = dir.join("sessions/a/1-1.json");
        save(&mut db, &key, &saved("/p", "fix the parser", "done", 5), None, |_| unreachable!()).unwrap();
        assert!(rename(&mut db, &key, "Parser fixes").unwrap());
        let row = get(&db, &key).unwrap().unwrap();
        assert_eq!((row.saved.sessions.title().as_deref(), row.saved.saved_ms, row.rev), (Some("Parser fixes"), 5, 2));
        assert!(!row.saved.sessions.wants_generated_name(), "a name the person gave is never replaced");
        assert_eq!(revision(&db, &key).unwrap(), Some(2));
        assert_eq!(search(&db, "fixes").unwrap(), std::slice::from_ref(&key), "found by its new name");
        assert!(!rename(&mut db, &dir.join("sessions/a/none.json"), "x").unwrap());
    }

    #[test]
    fn the_mode_a_session_was_left_in_is_kept_and_a_turn_from_elsewhere_still_lands_in_it() {
        let dir = temp("leave-in");
        let mut db = open(&dir).unwrap();
        let key = dir.join("sessions/a/1-1.json");
        save(&mut db, &key, &saved("/p", "fix the parser", "done", 5), None, |_| unreachable!()).unwrap();
        assert!(leave_in(&mut db, &key, Mode::Plan).unwrap());
        let row = get(&db, &key).unwrap().unwrap();
        assert_eq!((row.saved.mode, row.saved.saved_ms, row.rev), (Some(Mode::Plan), 5, 1));
        assert_eq!(left_in(&db, &key).unwrap(), Some(Mode::Plan));
        assert_eq!(left_in(&db, &dir.join("sessions/a/none.json")).unwrap(), None);
        let next = save(&mut db, &key, &saved("/p", "fix the parser", "done", 9), Some(1), |_| unreachable!()).unwrap();
        assert_eq!((next.key.as_path(), next.rev), (key.as_path(), 2));
        let there = SavedSession { mode: Some(Mode::Auto), ..saved("/p", "fix the parser", "done", 9) };
        save(&mut db, &key, &there, Some(2), |_| unreachable!()).unwrap();
        assert_eq!(get(&db, &key).unwrap().unwrap().saved.mode, Some(Mode::Plan), "nobody picked auto since");
        assert!(!leave_in(&mut db, &dir.join("sessions/a/none.json"), Mode::Ask).unwrap());
    }

    #[test]
    fn a_session_named_from_elsewhere_keeps_its_turns_and_a_turn_from_elsewhere_still_lands_in_it() {
        let dir = temp("name-in");
        let mut db = open(&dir).unwrap();
        let key = dir.join("sessions/a/1-1.json");
        save(&mut db, &key, &saved("/p", "fix the parser", "done", 5), None, |_| unreachable!()).unwrap();
        let other = Connection::open(dir.join(DB_FILE)).unwrap();
        other.busy_timeout(Duration::ZERO).unwrap();
        let named = name_in(&mut db, &key, |s| {
            s.set_name(Some("Parser fix"));
            assert!(other.execute("UPDATE sessions SET rev = rev + 1", []).is_err(), "nobody saves a turn between the read and the write");
        });
        assert!(named.unwrap());
        let row = get(&db, &key).unwrap().unwrap();
        assert_eq!((row.saved.sessions.name(), row.saved.sessions.turns(), row.saved.saved_ms, row.rev), (Some("Parser fix"), 1, 5, 1));
        assert_eq!(summary(&db, &key).unwrap().unwrap().title, "Parser fix", "what the lists show");
        let next = save(&mut db, &key, &saved("/p", "fix the parser", "done", 9), Some(1), |_| unreachable!()).unwrap();
        assert_eq!((next.key.as_path(), next.rev), (key.as_path(), 2));
        assert!(!name_in(&mut db, &dir.join("sessions/a/none.json"), |s| s.set_name(Some("x"))).unwrap());
    }

    #[test]
    fn the_latest_of_a_project_skips_the_current_and_expired_ones() {
        const DAY: u64 = 24 * 60 * 60 * 1000;
        let now = 100 * DAY;
        let state = temp("latest");
        let mut db = open(&state).unwrap();
        let mut put = |name: &str, project: &str, at: u64| {
            let key = state.join(format!("sessions/x/{name}.json"));
            save(&mut db, &key, &saved(project, name, "ok", at), None, |_| unreachable!()).unwrap();
            key
        };
        let expired = put("expired", "/p", now - 20 * DAY);
        let older = put("older", "/p", now - 2 * DAY);
        let current = put("current", "/p", now - DAY);
        put("elsewhere", "/q", now);
        let fresh = |s: &SavedSession| !s.expired(now);
        let latest = |skip: Option<&Path>| latest_of_project(&db, "/p", skip, fresh).unwrap().map(|r| r.key);
        assert_eq!(latest(None), Some(current.clone()));
        assert_eq!(latest(Some(&current)), Some(older.clone()));
        assert_eq!(latest_of_project(&db, "/p", Some(&current), |s| s.expired(now)).unwrap().map(|r| r.key), Some(expired.clone()));
        assert!(latest_of_project(&db, "/none", None, fresh).unwrap().is_none());
        assert_eq!(keys_of_project(&db, "/p").unwrap(), vec![current.clone(), older.clone(), expired]);

        delete_many(&mut db, &[older]).unwrap();
        assert!(latest_of_project(&db, "/p", Some(&current), fresh).unwrap().is_none(), "only an expired one is left");
    }

    #[test]
    fn a_second_writer_with_an_old_revision_overwrites_nothing() {
        let state = temp("two-writers");
        let mut a = open(&state).unwrap();
        let mut b = open(&state).unwrap();
        let key = state.join("sessions/abc/1-1.json");
        let fork = state.join("sessions/abc/2-1.json");
        save(&mut a, &key, &saved("/p", "start", "x", 1), None, |_| unreachable!()).unwrap();
        let read_by_a = get(&a, &key).unwrap().unwrap().rev;
        let read_by_b = get(&b, &key).unwrap().unwrap().rev;
        assert_eq!(read_by_a, read_by_b);

        let from_a = save(&mut a, &key, &saved("/p", "from a", "x", 2), Some(read_by_a), |_| unreachable!()).unwrap();
        let from_b = save(&mut b, &key, &saved("/p", "from b", "x", 3), Some(read_by_b), |_| fork.clone()).unwrap();

        assert_eq!(from_a.key, key);
        assert_ne!(from_b.key, from_a.key);
        assert_eq!(from_b, Written { key: fork.clone(), rev: 1 });
        let kept = get(&b, &key).unwrap().unwrap();
        assert_eq!((kept.rev, kept.saved.sessions.log()[0].prompt.as_str()), (from_a.rev, "from a"));
        assert_eq!(get(&a, &fork).unwrap().unwrap().saved.sessions.log()[0].prompt, "from b");
    }

    #[test]
    fn two_writers_at_once_wait_for_each_other() {
        let state = temp("concurrent");
        let db = open(&state).unwrap();
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for writer in 0..2u64 {
                let (state, start) = (&state, &start);
                scope.spawn(move || {
                    let mut conn = open(state).unwrap();
                    start.wait();
                    for i in 0..20u64 {
                        let key = state.join(format!("sessions/x/{i}-{writer}.json"));
                        save(&mut conn, &key, &saved("/p", &format!("writer {writer} save {i}"), "ok", i), None, |_| unreachable!()).unwrap();
                    }
                });
            }
        });
        refresh_index(&db).unwrap(); // saves index lazily: the first search builds the text
        assert_eq!((count(&db, "sessions"), count(&db, "sessions_text")), (40, 40));
        let matched: i64 = db
            .query_row("SELECT count(*) FROM sessions s JOIN sessions_text t ON t.rowid = s.id AND t.key = s.key", [], |r| r.get(0))
            .unwrap();
        assert_eq!(matched, 40, "every session has its own text row");
    }

    #[test]
    fn a_save_over_someone_else_s_write_goes_to_a_new_key() {
        let state = temp("conflict");
        let mut a = open(&state).unwrap();
        let mut b = open(&state).unwrap();
        let key = state.join("sessions/abc/1-1.json");
        let fork = state.join("sessions/abc/2-1.json");
        save(&mut a, &key, &saved("/p", "one", "x", 1), None, |_| unreachable!()).unwrap();
        let w = save(&mut b, &key, &saved("/p", "one + b", "x", 2), Some(1), |_| unreachable!()).unwrap();
        assert_eq!(w.rev, 2);
        let w = save(&mut a, &key, &saved("/p", "one + a", "x", 3), Some(1), |_| fork.clone()).unwrap();
        assert_eq!(w, Written { key: fork.clone(), rev: 1 });
        assert_eq!(get(&a, &key).unwrap().unwrap().saved.sessions.log()[0].prompt, "one + b");
        assert_eq!(get(&a, &fork).unwrap().unwrap().saved.sessions.log()[0].prompt, "one + a");
    }

    #[test]
    fn the_first_open_takes_in_the_old_files_and_marks_and_leaves_them() {
        let state = temp("import");
        let dir = state.join("sessions/abc");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("10-1.json");
        std::fs::write(&file, saved_session_wire::render(&saved("/p", "fix the lexer", "done", 10))).unwrap();
        std::fs::write(dir.join("11-1.json"), "{ broken").unwrap();
        let legacy = state.join("sessions/def.json");
        std::fs::write(&legacy, saved_session_wire::render(&saved("/q", "old one", "ok", 9))).unwrap();
        std::fs::write(
            state.join("session-meta.json"),
            "{\"10-1\": {\"tags\": [\"x\"], \"pinned\": true}}",
        )
        .unwrap();
        let db = open(&state).unwrap();
        let everything = all(&db).unwrap();
        assert_eq!(everything.len(), 2, "the broken file is skipped");
        assert_eq!(everything[0].key, file);
        assert!(marks(&db).unwrap().is_pinned(&file));
        assert!(file.exists() && legacy.exists(), "the files stay as a backup");
        std::fs::write(dir.join("12-1.json"), saved_session_wire::render(&saved("/p", "late", "x", 12))).unwrap();
        drop(db);
        assert_eq!(all(&open(&state).unwrap()).unwrap().len(), 2);
    }

    #[test]
    fn search_finds_words_in_any_turn() {
        let state = temp("search");
        let mut db = open(&state).unwrap();
        let (a, b) = (state.join("sessions/x/1-1.json"), state.join("sessions/x/2-1.json"));
        save(&mut db, &a, &saved("/p", "fix the lexer", "Done, lexer fixed.", 1), None, |_| unreachable!()).unwrap();
        save(&mut db, &b, &saved("/p", "write docs", "Docs about the parser.", 2), None, |_| unreachable!()).unwrap();
        assert_eq!(search(&db, "lex").unwrap(), vec![a.clone()]);
        assert_eq!(search(&db, "parser docs").unwrap(), vec![b.clone()]);
        assert!(search(&db, "\"quoted\" (odd) *").unwrap().is_empty(), "punctuation is not syntax");
        assert_eq!(search(&db, "lexer.rs").unwrap(), vec![a], "tools are searched too");
    }

    #[test]
    fn a_mark_changes_only_its_sessions_and_an_empty_one_is_dropped() {
        let state = temp("marks");
        let mut db = open(&state).unwrap();
        let key = |i: u64| state.join(format!("sessions/x/{i}-1.json"));
        change_marks(&mut db, &[key(1)], &|m| m.tags = vec!["b".into(), "a".into(), "b".into()]).unwrap();
        change_marks(&mut db, &[key(1), key(2)], &|m| m.archived = true).unwrap();
        let now = marks(&db).unwrap();
        assert_eq!(now.get(&key(1)), Meta { tags: vec!["a".into(), "b".into()], pinned: false, archived: true });
        change_marks(&mut db, &[key(2)], &|m| m.archived = false).unwrap();
        let now = marks(&db).unwrap();
        assert!(now.is_archived(&key(1)) && now.entries().len() == 1, "the other one stays, the empty one goes");
    }

    #[test]
    fn programs_that_mark_at_the_same_time_keep_each_others_marks() {
        let state = temp("marks-race");
        drop(open(&state).unwrap());
        let mark = |from: u64, on: fn(&mut Meta)| {
            let state = state.clone();
            std::thread::spawn(move || {
                let mut db = open(&state).unwrap();
                for i in from..from + 25 {
                    change_marks(&mut db, &[state.join(format!("sessions/x/{i}-1.json"))], &on).unwrap();
                }
            })
        };
        let all = [mark(0, |m| m.archived = true), mark(100, |m| m.pinned = true), mark(0, |m| m.pinned = true)];
        all.into_iter().for_each(|t| t.join().unwrap());
        let now = marks(&open(&state).unwrap()).unwrap();
        assert_eq!(now.entries().len(), 50);
        assert_eq!(now.entries().values().filter(|m| m.pinned && m.archived).count(), 25);
    }

    #[test]
    fn the_list_pages_by_time_with_pinned_and_archived_apart() {
        let state = temp("pages");
        let mut db = open(&state).unwrap();
        let keys: Vec<PathBuf> = (0..7u64)
            .map(|i| {
                let key = state.join(format!("sessions/x/{i}-1.json"));
                save(&mut db, &key, &saved("/p", &format!("task {i}"), "ok", 100 + i), None, |_| unreachable!()).unwrap();
                key
            })
            .collect();
        change_marks(&mut db, &keys[6..], &|m| m.pinned = true).unwrap();
        change_marks(&mut db, &keys[5..6], &|m| m.archived = true).unwrap();

        let pins = pinned(&db).unwrap();
        assert_eq!(pins.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["task 6"]);
        assert!(pins[0].pinned);
        let first = page(&db, None, 2).unwrap();
        assert_eq!(first.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["task 4", "task 3"], "pinned and archived are not in the pages");
        assert_eq!(first[0].providers, ["claude"]);
        let last = first.last().unwrap();
        let next = page(&db, Some(&Cursor { saved_ms: last.saved_ms, key: last.key.clone() }), 10).unwrap();
        assert_eq!(next.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["task 2", "task 1", "task 0"]);
        assert_eq!(summary(&db, &keys[5]).unwrap().unwrap().title, "task 5", "an archived one can still be looked up");
        let shelved = archived(&db, 10).unwrap();
        assert_eq!(shelved.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["task 5"]);
        assert!(shelved[0].archived && !shelved[0].pinned);
        change_marks(&mut db, &keys[4..5], &|m| m.tags = vec!["parser".into()]).unwrap();
        assert_eq!(summary(&db, &keys[4]).unwrap().unwrap().tags, ["parser"], "a summary carries the tags");
    }

    #[test]
    fn a_page_is_read_along_the_time_index() {
        let state = temp("plan");
        let db = open(&state).unwrap();
        let plan: Vec<String> = {
            let sql = format!("EXPLAIN QUERY PLAN SELECT {SUMMARY_COLUMNS} {WITH_MARKS} WHERE s.turns > 0 AND coalesce(m.archived, 0) = 0 AND coalesce(m.pinned, 0) = 0 AND (s.saved_ms, s.key) < (1, 'k') ORDER BY s.saved_ms DESC, s.key DESC LIMIT 50");
            let mut stmt = db.prepare(&sql).unwrap();
            let rows = stmt.query_map([], |r| r.get::<_, String>(3)).unwrap().filter_map(Result::ok).collect();
            rows
        };
        assert!(plan.iter().any(|step| step.contains("sessions_by_time")), "{plan:?}");
        assert!(!plan.iter().any(|step| step.contains("TEMP B-TREE")), "no sort of the whole table: {plan:?}");
    }

    #[test]
    fn search_pages_rank_matches_and_skip_archived() {
        let state = temp("search-pages");
        let mut db = open(&state).unwrap();
        for i in 0..5u64 {
            let key = state.join(format!("sessions/x/{i}-1.json"));
            save(&mut db, &key, &saved("/p", &format!("lexer pass {i}"), "ok", i), None, |_| unreachable!()).unwrap();
        }
        change_marks(&mut db, &[state.join("sessions/x/0-1.json")], &|m| m.archived = true).unwrap();
        let one = search_page(&db, "lexer", 0, 2).unwrap();
        let two = search_page(&db, "lexer", 2, 10).unwrap();
        assert_eq!((one.len(), two.len()), (2, 2), "four, the archived one left out");
        assert!(one.iter().chain(&two).all(|s| s.title.starts_with("lexer pass")));
        assert!(search_page(&db, "  ", 0, 10).unwrap().is_empty());
    }

    #[test]
    fn a_long_session_is_looked_through_whole_when_its_newest_turns_dont_say_it_all() {
        let state = temp("said-far");
        let mut db = open(&state).unwrap();
        let key = state.join("sessions/x/1-1.json");
        let mut long = saved("/p", "zebra question", "ok", 1);
        for i in 0..200u64 {
            let turn = saved("/p", &format!("question {i}"), "zebras", 1).sessions.log()[0].clone();
            long.sessions.record(turn);
        }
        save(&mut db, &key, &long, None, |_| unreachable!()).unwrap();
        let said = |query: &str| said_in(&db, &key, &Sought::of(query)).map(|s| (s.text, s.from_end));
        assert_eq!(said("question"), Some(("question 199".into(), 1)), "the newest of equals");
        assert_eq!(said("question 7"), Some(("question 7".into(), 193)), "past the newest turns");
        assert_eq!(said("zebra question"), Some(("zebra question".into(), 201)), "a whole word before a longer one");
        assert_eq!(said("nowhere"), None);
    }

    /// The index's tokenizer and [`Sought`] must take the same words for a match, or a session is
    /// found whose turn can't be.
    #[test]
    fn the_words_said_are_found_by_the_rule_of_the_index() {
        let state = temp("said-rule");
        let mut db = open(&state).unwrap();
        let texts = [
            "Fix the parser, please.", "don\u{2019}t un-parse", "un CAF\u{c9} noir", "cafe\u{301} au lait", "src/main.rs:42", "C++ and C#",
            "snake_case and kebab-case", "\u{89e3}\u{6790}\u{5668}\u{7684}\u{7a7a}\u{884c}", "version 1.51.1", "\u{1e00}\u{1e96} \u{17e}lut\u{fd} k\u{16f}\u{148}", "\u{391}\u{3a3} \u{3bb}\u{3cc}\u{3b3}\u{3bf}\u{3c2}", "emoji \u{1f600} here", "",
        ];
        let queries = [
            "pars", "Parser fix", "don't", "don t", "parse un", "cafe", "caf\u{e9} noir", "main.rs", "rs:4", "c++", "c", "case_and", "snake_case", "case snake",
            "\u{89e3}\u{6790}", "\u{6790}\u{5668}", "1.51", "51.1", "a\u{331}", "zluty kun", "\u{3b1}\u{3c3}", "\u{3bb}\u{3cc}\u{3b3}\u{3bf}\u{3c3}", "\u{3bb}\u{3bf}\u{3b3}", "emoji here", "smile", "please fix parser",
        ];
        let key = |i: usize| state.join(format!("sessions/x/{i}-1.json"));
        for (i, text) in texts.iter().enumerate() {
            save(&mut db, &key(i), &saved("/p", "\u{2014}", text, i as u64), None, |_| unreachable!()).unwrap();
        }
        for query in queries {
            let by_index = search(&db, query).unwrap();
            let sought = Sought::of(query);
            let count = query.split_whitespace().count();
            for (i, text) in texts.iter().enumerate() {
                let here = sought.held([*text]).0 == count;
                assert_eq!(here, by_index.contains(&key(i)), "{query:?} in {text:?}");
                assert_eq!(said_in(&db, &key(i), &sought).is_some(), sought.held([*text]).0 > 0, "{query:?} in {text:?}");
            }
        }
    }

    #[test]
    fn a_layout_one_database_gains_its_summaries() {
        let state = temp("upgrade");
        let path = state.join(DB_FILE);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(CREATE).unwrap();
            let body = saved_session_wire::render_full(&saved("/p", "from layout one", "ok", 7));
            conn.execute(
                "INSERT INTO sessions (key, project, saved_ms, turns, rev, body) VALUES ('/s/sessions/x/7-1.json', '/p', 7, 1, 1, ?1)",
                params![body],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
        }
        let db = open(&state).unwrap();
        let rows = page(&db, None, 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "from layout one");
        assert_eq!(rows[0].providers, ["claude"]);
    }

    #[test]
    fn a_newer_layout_is_left_alone() {
        let state = temp("newer");
        let db = open(&state).unwrap();
        db.pragma_update(None, "user_version", SCHEMA + 1).unwrap();
        drop(db);
        let err = open(&state).unwrap_err().to_string();
        assert!(err.contains("newer version"), "{err}");
    }


    #[test]
    fn a_lazy_index_finds_the_same_sessions_as_one_built_on_every_save() {
        let state = temp("lazy");
        let mut db = open(&state).unwrap();
        let key = |n: u32| state.join(format!("sessions/x/{n}-1.json"));
        let mut revs = Vec::new();
        for (n, (prompt, reply)) in [("fix the lexer", "lexer fixed"), ("write docs", "docs about the parser"), ("tidy", "nothing"), ("gone", "deleted soon")].into_iter().enumerate() {
            revs.push(save(&mut db, &key(n as u32), &saved("/p", prompt, reply, n as u64 + 1), None, |_| unreachable!()).unwrap().rev);
        }
        assert_eq!(search(&db, "lexer").unwrap(), vec![key(0)]);
        save(&mut db, &key(0), &saved("/p", "fix the tokenizer", "tokenizer fixed", 9), Some(revs[0]), |_| unreachable!()).unwrap();
        delete(&mut db, &key(3)).unwrap();
        let queries = ["lexer", "tokenizer", "parser docs", "gone", "deleted", "tidy", "fix", "nothing"];
        let lazy: Vec<Vec<PathBuf>> = queries.iter().map(|q| search(&db, q).unwrap()).collect();
        db.execute("DELETE FROM sessions_text", []).unwrap();
        for row in all(&db).unwrap() {
            index_text(&db, &key_text(&row.key), &row.saved).unwrap();
        }
        let eager: Vec<Vec<PathBuf>> = queries.iter().map(|q| search(&db, q).unwrap()).collect();
        assert_eq!(lazy, eager);
        assert_eq!(lazy[0], Vec::<PathBuf>::new(), "the old words are gone");
        assert_eq!(lazy[1], vec![key(0)]);
        assert!(lazy[3].is_empty() && lazy[4].is_empty(), "a deleted session is not found");
    }

    #[test]
    fn a_database_from_before_the_lazy_index_keeps_its_text() {
        let state = temp("legacy-index");
        let a = state.join("sessions/x/1-1.json");
        {
            let mut db = open(&state).unwrap();
            save(&mut db, &a, &saved("/p", "fix the lexer", "done", 1), None, |_| unreachable!()).unwrap();
            assert_eq!(search(&db, "lexer").unwrap(), vec![a.clone()]);
            db.execute("DROP TABLE sessions_unindexed", []).unwrap();
        }
        let db = open(&state).unwrap();
        assert_eq!(search(&db, "lexer").unwrap(), vec![a]);
    }

    #[cfg(unix)]
    #[test]
    fn session_db_is_created_with_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let base = temp("perms");
        let state = base.join("nested/state");
        let _db = open(&state).unwrap();
        let dir_mode = std::fs::symlink_metadata(&state).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        let db_path = state.join(DB_FILE);
        let mode = std::fs::symlink_metadata(&db_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        for sidecar in sidecar_paths(&db_path) {
            if sidecar.exists() {
                let sidecar_mode = std::fs::symlink_metadata(&sidecar).unwrap().permissions().mode() & 0o777;
                assert_eq!(sidecar_mode, 0o600, "{}", sidecar.display());
            }
        }
        drop(_db);
        let wal = sidecar_paths(&db_path)[0].clone();
        let _ = std::fs::remove_file(&wal);
        std::os::unix::fs::symlink(base.join("elsewhere"), &wal).unwrap();
        let err = open(&state).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        let _ = std::fs::remove_file(&wal);
        let c_wal = std::ffi::CString::new(wal.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_wal.as_ptr(), 0o600) }, 0);
        let fifo_err = open(&state).unwrap_err();
        assert_eq!(fifo_err.kind(), std::io::ErrorKind::InvalidInput);
        let _ = std::fs::remove_file(&wal);

        let target_dir = base.join("real_target");
        std::fs::create_dir_all(&target_dir).unwrap();
        let link_dir = base.join("state_link");
        std::os::unix::fs::symlink(&target_dir, &link_dir).unwrap();
        let trailing = PathBuf::from(format!("{}/", link_dir.display()));
        let link_err = open(&trailing).unwrap_err();
        assert_eq!(link_err.kind(), std::io::ErrorKind::InvalidInput);
    }
}
