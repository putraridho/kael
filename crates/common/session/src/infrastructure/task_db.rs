//! Persisted task rows in the shared session database (`sessions.db`).

use std::path::Path;

use rusqlite::{params, OptionalExtension, Row};

use crate::infrastructure::session_db;

/// Not part of the database's layout number: an older program ignores the table.
pub(super) const TABLE: &str = "
CREATE TABLE IF NOT EXISTS tasks (
    key        TEXT PRIMARY KEY,
    dir        TEXT NOT NULL,
    title      TEXT NOT NULL,
    status     TEXT NOT NULL,
    grp        TEXT NOT NULL,
    updated_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS suggestions (
    key        TEXT PRIMARY KEY,
    dedup      TEXT NOT NULL UNIQUE,
    source     TEXT NOT NULL,
    prompt     TEXT NOT NULL,
    state      TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS task_modes (
    key  TEXT PRIMARY KEY,
    mode TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS schedule_marks (
    id   TEXT PRIMARY KEY,
    slot INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS task_reports (
    key  TEXT NOT NULL,
    told TEXT NOT NULL,
    due  TEXT,
    said TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (key, told)
);
CREATE TABLE IF NOT EXISTS task_messages (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    key  TEXT NOT NULL,
    text TEXT NOT NULL
);
";

/// A suggested task's row in `tasks` sits in this group until the person accepts or dismisses it.
pub const SUGGESTED: &str = "suggested";

/// A suggestion the watcher wants on the board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSuggestion {
    pub key: String,
    pub dir: String,
    pub title: String,
    /// Same value twice means the same suggestion: it is added once, ever.
    pub dedup: String,
    /// What made it, such as `schedule:<id>`.
    pub source: String,
    pub prompt: String,
    pub now_ms: u64,
}

/// What accepting a suggestion hands back to start its task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claimed {
    pub dir: String,
    pub title: String,
    pub prompt: String,
}

/// Why a suggestion could not be accepted or dismissed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotOpen {
    Accepted,
    Dismissed,
    NotASuggestion,
    Missing,
}

/// One task row stored in `tasks`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRow {
    pub key: String,
    pub dir: String,
    pub title: String,
    pub status: String,
    pub group: String,
    pub updated_ms: u64,
}

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn to_u64(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

fn row_of(r: &Row<'_>) -> rusqlite::Result<TaskRow> {
    Ok(TaskRow {
        key: r.get(0)?,
        dir: r.get(1)?,
        title: r.get(2)?,
        status: r.get(3)?,
        group: r.get(4)?,
        updated_ms: to_u64(r.get(5)?),
    })
}

/// Inserts or updates a task row keyed by `row.key`.
pub fn upsert(state_dir: &Path, row: &TaskRow) -> std::io::Result<()> {
    let conn = session_db::open(state_dir)?;
    conn.execute(
        "INSERT INTO tasks (key, dir, title, status, grp, updated_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (key) DO UPDATE SET
             dir = excluded.dir,
             title = excluded.title,
             status = excluded.status,
             grp = excluded.grp,
             updated_ms = excluded.updated_ms",
        params![row.key, row.dir, row.title, row.status, row.group, to_i64(row.updated_ms)],
    )
    .map(|_| ())
    .map_err(std::io::Error::other)
}

/// Returns the task row stored under `key`, if any.
pub fn get(state_dir: &Path, key: &str) -> std::io::Result<Option<TaskRow>> {
    let conn = session_db::open(state_dir)?;
    conn.query_row(
        "SELECT key, dir, title, status, grp, updated_ms FROM tasks WHERE key = ?1",
        params![key],
        row_of,
    )
    .optional()
    .map_err(std::io::Error::other)
}

/// The name of the mode that task `key` runs in, if it was saved.
pub fn mode(state_dir: &Path, key: &str) -> std::io::Result<Option<String>> {
    let conn = session_db::open(state_dir)?;
    conn.query_row("SELECT mode FROM task_modes WHERE key = ?1", params![key], |r| r.get(0)).optional().map_err(std::io::Error::other)
}

/// Saves the mode of task `key`, so it is the same after the daemon starts again.
pub fn set_mode(state_dir: &Path, key: &str, mode: &str) -> std::io::Result<()> {
    let conn = session_db::open(state_dir)?;
    conn.execute("INSERT INTO task_modes (key, mode) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET mode = excluded.mode", params![key, mode])
        .map(|_| ())
        .map_err(std::io::Error::other)
}

/// Lists all task rows ordered by `updated_ms DESC, key ASC`.
pub fn list(state_dir: &Path) -> std::io::Result<Vec<TaskRow>> {
    let conn = session_db::open(state_dir)?;
    let mut stmt = conn
        .prepare("SELECT key, dir, title, status, grp, updated_ms FROM tasks ORDER BY updated_ms DESC, key ASC")
        .map_err(std::io::Error::other)?;
    let rows = stmt
        .query_map([], row_of)
        .map_err(std::io::Error::other)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(std::io::Error::other)?;
    Ok(rows)
}

/// Keeps a message sent to task `key` until its turn is over. A conversation is saved only when a
/// turn ends, so this is what is left of the message if Kael is stopped before.
pub fn keep_message(state_dir: &Path, key: &str, text: &str) -> std::io::Result<i64> {
    let conn = session_db::open(state_dir)?;
    conn.execute("INSERT INTO task_messages (key, text) VALUES (?1, ?2)", params![key, text]).map_err(std::io::Error::other)?;
    Ok(conn.last_insert_rowid())
}

/// The turn of message `id` is over, or the message was part of a turn that is.
pub fn message_done(state_dir: &Path, id: i64) -> std::io::Result<()> {
    let conn = session_db::open(state_dir)?;
    conn.execute("DELETE FROM task_messages WHERE id = ?1", params![id]).map(|_| ()).map_err(std::io::Error::other)
}

/// The messages of task `key` whose turns never ended, in the order they were sent.
pub fn unfinished_messages(state_dir: &Path, key: &str) -> std::io::Result<Vec<(i64, String)>> {
    let conn = session_db::open(state_dir)?;
    let mut stmt = conn.prepare("SELECT id, text FROM task_messages WHERE key = ?1 ORDER BY id").map_err(std::io::Error::other)?;
    let rows = stmt.query_map(params![key], |r| Ok((r.get(0)?, r.get(1)?))).map_err(std::io::Error::other)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(std::io::Error::other)
}

/// How a task is going, to be told in the chat that started it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub key: String,
    pub title: String,
    pub status: String,
    pub said: String,
}

/// Chat `told` is told how task `key` goes until [`unwatch`], and so is whoever is told of `told` itself:
/// `Everything`, when it passed on what the task is for.
pub fn watch(state_dir: &Path, key: &str, told: &str) -> std::io::Result<()> {
    let conn = session_db::open(state_dir)?;
    conn.execute("INSERT OR REPLACE INTO task_reports (key, told) SELECT ?1, ?2 UNION SELECT ?1, told FROM task_reports WHERE key = ?2", params![key, told])
        .map(|_| ())
        .map_err(std::io::Error::other)
}

pub fn unwatch(state_dir: &Path, key: &str) -> std::io::Result<()> {
    let conn = session_db::open(state_dir)?;
    conn.execute("DELETE FROM task_reports WHERE key = ?1", params![key]).map(|_| ()).map_err(std::io::Error::other)
}

/// Whether any chat is told how task `key` goes.
pub fn watched(state_dir: &Path, key: &str) -> std::io::Result<bool> {
    let conn = session_db::open(state_dir)?;
    conn.query_row("SELECT EXISTS (SELECT 1 FROM task_reports WHERE key = ?1)", params![key], |r| r.get(0)).map_err(std::io::Error::other)
}

/// Chat `told` has seen how task `key` goes.
pub fn seen(state_dir: &Path, key: &str, told: &str) -> std::io::Result<()> {
    let conn = session_db::open(state_dir)?;
    conn.execute("UPDATE task_reports SET due = NULL WHERE key = ?1 AND told = ?2", params![key, told]).map(|_| ()).map_err(std::io::Error::other)
}

/// What is to be told of task `key` next; `None` takes it back.
pub fn set_due(state_dir: &Path, key: &str, status: Option<&str>, said: &str) -> std::io::Result<()> {
    let conn = session_db::open(state_dir)?;
    conn.execute("UPDATE task_reports SET due = ?2, said = ?3 WHERE key = ?1", params![key, status, said]).map(|_| ()).map_err(std::io::Error::other)
}

/// Takes what is to be told in chat `told`, in the order of the tasks' last changes, so that one process
/// tells it once. A task may go on by itself, and is told again then; a resolved one is not.
pub fn take_due(state_dir: &Path, told: &str) -> std::io::Result<Vec<Report>> {
    let mut conn = session_db::open(state_dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(std::io::Error::other)?;
    let due = {
        let mut stmt = tx
            .prepare(
                "SELECT r.key, t.title, r.due, r.said FROM task_reports r JOIN tasks t ON t.key = r.key
                 WHERE r.told = ?1 AND r.due IS NOT NULL AND t.grp != 'resolved' ORDER BY t.updated_ms, r.key",
            )
            .map_err(std::io::Error::other)?;
        let rows = stmt
            .query_map(params![told], |r| Ok(Report { key: r.get(0)?, title: r.get(1)?, status: r.get(2)?, said: r.get(3)? }))
            .map_err(std::io::Error::other)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(std::io::Error::other)?
    };
    tx.execute("UPDATE task_reports SET due = NULL WHERE told = ?1", params![told]).map_err(std::io::Error::other)?;
    tx.commit().map_err(std::io::Error::other)?;
    Ok(due)
}

/// Marks task `key` stopped if it still has `status`. `false` when it has another by now. An end that is
/// still to be told stays as it is.
pub fn mark_stopped(state_dir: &Path, key: &str, status: &str) -> std::io::Result<bool> {
    let mut conn = session_db::open(state_dir)?;
    let tx = conn.transaction().map_err(std::io::Error::other)?;
    let marked = tx.execute("UPDATE tasks SET status = 'stopped' WHERE key = ?1 AND status = ?2", params![key, status]).map_err(std::io::Error::other)? > 0;
    if marked {
        tx.execute("UPDATE task_reports SET due = 'stopped', said = '' WHERE key = ?1 AND (due IS NULL OR due = 'waiting for you')", params![key]).map_err(std::io::Error::other)?;
    }
    tx.commit().map_err(std::io::Error::other)?;
    Ok(marked)
}

/// Deletes what the other tables hold of task `key`.
fn delete_rest(tx: &rusqlite::Transaction<'_>, key: &str) -> std::io::Result<()> {
    for table in ["task_modes", "task_messages", "task_reports"] {
        tx.execute(&format!("DELETE FROM {table} WHERE key = ?1"), params![key]).map_err(std::io::Error::other)?;
    }
    tx.execute("DELETE FROM task_reports WHERE told = ?1", params![key]).map_err(std::io::Error::other)?;
    Ok(())
}

/// Deletes `key` and all that is kept with it inside an `Immediate` transaction,
/// returning `true` if a row was deleted from `tasks`.
pub fn delete(state_dir: &Path, key: &str) -> std::io::Result<bool> {
    let mut conn = session_db::open(state_dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(std::io::Error::other)?;
    let deleted = tx.execute("DELETE FROM tasks WHERE key = ?1", params![key]).map_err(std::io::Error::other)?;
    delete_rest(&tx, key)?;
    tx.commit().map_err(std::io::Error::other)?;
    Ok(deleted > 0)
}

/// Keys of resolved tasks whose `updated_ms` is strictly older than `older_than_ms`.
pub fn stale_resolved_keys(state_dir: &Path, older_than_ms: u64) -> std::io::Result<Vec<String>> {
    let conn = session_db::open(state_dir)?;
    let mut stmt = conn
        .prepare("SELECT key FROM tasks WHERE grp = 'resolved' AND updated_ms < ?1 ORDER BY key ASC")
        .map_err(std::io::Error::other)?;
    let rows = stmt
        .query_map(params![to_i64(older_than_ms)], |r| r.get::<_, String>(0))
        .map_err(std::io::Error::other)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(std::io::Error::other)?;
    Ok(rows)
}

/// Deletes `key` (and its `task_modes` row) inside an `Immediate` transaction only if it is
/// still resolved and older than `older_than_ms`. Returns `true` if deleted.
pub fn delete_if_resolved_before(state_dir: &Path, key: &str, older_than_ms: u64) -> std::io::Result<bool> {
    let mut conn = session_db::open(state_dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(std::io::Error::other)?;
    let removed = tx
        .execute(
            "DELETE FROM tasks WHERE key = ?1 AND grp = 'resolved' AND updated_ms < ?2",
            params![key, to_i64(older_than_ms)],
        )
        .map_err(std::io::Error::other)?;
    if removed > 0 {
        delete_rest(&tx, key)?;
    }
    tx.commit().map_err(std::io::Error::other)?;
    Ok(removed > 0)
}

/// Deletes resolved rows older than `older_than_ms` (excluding `keep_keys`) from `tasks`
/// and `task_modes` inside an `Immediate` transaction, returning the deleted keys.
pub fn prune_resolved(state_dir: &Path, older_than_ms: u64, keep_keys: &[&str]) -> std::io::Result<Vec<String>> {
    let mut conn = session_db::open(state_dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(std::io::Error::other)?;
    let keys: Vec<String> = {
        let mut stmt = tx
            .prepare("SELECT key FROM tasks WHERE grp = 'resolved' AND updated_ms < ?1 ORDER BY key ASC")
            .map_err(std::io::Error::other)?;
        let rows = stmt
            .query_map(params![to_i64(older_than_ms)], |r| r.get::<_, String>(0))
            .map_err(std::io::Error::other)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(std::io::Error::other)?;
        rows.into_iter().filter(|k| !keep_keys.contains(&k.as_str())).collect()
    };
    for key in &keys {
        tx.execute("DELETE FROM tasks WHERE key = ?1", params![key]).map_err(std::io::Error::other)?;
        delete_rest(&tx, key)?;
    }
    tx.commit().map_err(std::io::Error::other)?;
    Ok(keys)
}

/// Adds the suggestion and its board row in one transaction. `false` when one with the same
/// `dedup` was ever added, or `source` already has one waiting.
pub fn suggest(state_dir: &Path, s: &NewSuggestion) -> std::io::Result<bool> {
    let mut conn = session_db::open(state_dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(std::io::Error::other)?;
    let waiting: bool = tx
        .query_row("SELECT EXISTS (SELECT 1 FROM suggestions WHERE source = ?1 AND state = 'open')", params![s.source], |r| r.get(0))
        .map_err(std::io::Error::other)?;
    if waiting {
        return Ok(false);
    }
    let added = tx
        .execute(
            "INSERT OR IGNORE INTO suggestions (key, dedup, source, prompt, state, created_ms) VALUES (?1, ?2, ?3, ?4, 'open', ?5)",
            params![s.key, s.dedup, s.source, s.prompt, to_i64(s.now_ms)],
        )
        .map_err(std::io::Error::other)?;
    if added == 1 {
        tx.execute(
            "INSERT INTO tasks (key, dir, title, status, grp, updated_ms) VALUES (?1, ?2, ?3, ?4, ?4, ?5)",
            params![s.key, s.dir, s.title, SUGGESTED, to_i64(s.now_ms)],
        )
        .map_err(std::io::Error::other)?;
    }
    tx.commit().map_err(std::io::Error::other)?;
    Ok(added == 1)
}

fn not_open(tx: &rusqlite::Transaction<'_>, key: &str) -> std::io::Result<NotOpen> {
    let state: Option<String> = tx
        .query_row("SELECT state FROM suggestions WHERE key = ?1", params![key], |r| r.get(0))
        .optional()
        .map_err(std::io::Error::other)?;
    Ok(match state.as_deref() {
        Some("accepted") => NotOpen::Accepted,
        Some("dismissed") => NotOpen::Dismissed,
        Some(_) => NotOpen::NotASuggestion,
        None => {
            let task: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM tasks WHERE key = ?1)", params![key], |r| r.get(0)).map_err(std::io::Error::other)?;
            if task { NotOpen::NotASuggestion } else { NotOpen::Missing }
        }
    })
}

/// Accepts the waiting suggestion `key`: exactly one caller wins, and its row moves to
/// `important` and `working` in the same transaction.
pub fn claim(state_dir: &Path, key: &str, now_ms: u64) -> std::io::Result<Result<Claimed, NotOpen>> {
    let mut conn = session_db::open(state_dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(std::io::Error::other)?;
    let won = tx
        .execute("UPDATE suggestions SET state = 'accepted' WHERE key = ?1 AND state = 'open'", params![key])
        .map_err(std::io::Error::other)?;
    if won != 1 {
        return not_open(&tx, key).map(Err);
    }
    let prompt: String = tx.query_row("SELECT prompt FROM suggestions WHERE key = ?1", params![key], |r| r.get(0)).map_err(std::io::Error::other)?;
    let row: Option<(String, String)> = tx
        .query_row("SELECT dir, title FROM tasks WHERE key = ?1", params![key], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(std::io::Error::other)?;
    let Some((dir, title)) = row else {
        return Ok(Err(NotOpen::Missing));
    };
    tx.execute(
        "UPDATE tasks SET grp = 'important', status = 'working', updated_ms = ?2 WHERE key = ?1",
        params![key, to_i64(now_ms)],
    )
    .map_err(std::io::Error::other)?;
    tx.commit().map_err(std::io::Error::other)?;
    Ok(Ok(Claimed { dir, title, prompt }))
}

/// Dismisses the waiting suggestion `key` and takes its row off the board. It stays recorded,
/// so the same suggestion never comes back.
pub fn dismiss(state_dir: &Path, key: &str) -> std::io::Result<Result<(), NotOpen>> {
    let mut conn = session_db::open(state_dir)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(std::io::Error::other)?;
    let won = tx
        .execute("UPDATE suggestions SET state = 'dismissed' WHERE key = ?1 AND state = 'open'", params![key])
        .map_err(std::io::Error::other)?;
    if won != 1 {
        return not_open(&tx, key).map(Err);
    }
    tx.execute("DELETE FROM tasks WHERE key = ?1", params![key]).map_err(std::io::Error::other)?;
    tx.commit().map_err(std::io::Error::other)?;
    Ok(Ok(()))
}

/// The first messages of the suggestions still waiting, by task key.
pub fn open_prompts(state_dir: &Path) -> std::io::Result<std::collections::HashMap<String, String>> {
    let conn = session_db::open(state_dir)?;
    let mut stmt = conn.prepare("SELECT key, prompt FROM suggestions WHERE state = 'open'").map_err(std::io::Error::other)?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(std::io::Error::other)?
        .collect::<rusqlite::Result<_>>()
        .map_err(std::io::Error::other)?;
    Ok(rows)
}

/// The last slot (epoch seconds) handled for schedule `id`.
pub fn schedule_mark(state_dir: &Path, id: &str) -> std::io::Result<Option<u64>> {
    let conn = session_db::open(state_dir)?;
    conn.query_row("SELECT slot FROM schedule_marks WHERE id = ?1", params![id], |r| r.get::<_, i64>(0))
        .optional()
        .map(|slot| slot.map(to_u64))
        .map_err(std::io::Error::other)
}

/// Records `slot` as handled for schedule `id`; never moves the mark back.
pub fn set_schedule_mark(state_dir: &Path, id: &str, slot: u64) -> std::io::Result<()> {
    let conn = session_db::open(state_dir)?;
    conn.execute(
        "INSERT INTO schedule_marks (id, slot) VALUES (?1, ?2) ON CONFLICT (id) DO UPDATE SET slot = MAX(slot, excluded.slot)",
        params![id, to_i64(slot)],
    )
    .map(|_| ())
    .map_err(std::io::Error::other)
}

/// Derives a task title from the first line of `text`, trimmed and cut to 60 characters.
pub fn title_from(text: &str) -> String {
    text.lines().next().unwrap_or("").trim().chars().take(60).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::session_file;
    use kael_testkit::temp_folder::Dir;

    fn row(key: &str, updated_ms: u64) -> TaskRow {
        TaskRow {
            key: key.to_string(),
            dir: "/tmp/work".to_string(),
            title: format!("Title for {key}"),
            status: "running".to_string(),
            group: "party".to_string(),
            updated_ms,
        }
    }

    #[test]
    fn a_message_is_kept_until_its_turn_is_over_or_its_task_is_deleted() {
        let state = Dir::new();
        let first = keep_message(state.path(), "k1", "add dark mode").unwrap();
        keep_message(state.path(), "k1", "and a switch").unwrap();
        keep_message(state.path(), "k2", "another task").unwrap();
        let texts = |key: &str| unfinished_messages(state.path(), key).unwrap().into_iter().map(|(_, text)| text).collect::<Vec<_>>();
        assert_eq!(texts("k1"), ["add dark mode", "and a switch"]);
        message_done(state.path(), first).unwrap();
        assert_eq!(texts("k1"), ["and a switch"]);
        delete(state.path(), "k1").unwrap();
        assert!(texts("k1").is_empty());
        assert_eq!(texts("k2"), ["another task"]);
    }

    #[test]
    fn a_tasks_mode_is_the_one_saved_last() {
        let dir = Dir::new();
        assert_eq!(mode(dir.path(), "a").unwrap(), None);
        set_mode(dir.path(), "a", "ask").unwrap();
        set_mode(dir.path(), "a", "auto").unwrap();
        assert_eq!((mode(dir.path(), "a").unwrap().as_deref(), mode(dir.path(), "b").unwrap()), (Some("auto"), None));
    }

    #[test]
    fn upsert_get_and_list_round_trip() {
        let dir = Dir::new();
        let state = dir.path();

        assert_eq!(get(state, "missing").unwrap(), None);
        assert!(list(state).unwrap().is_empty());

        let a = row("b-key", 100);
        let b = row("a-key", 100);
        let c = row("c-key", 200);
        upsert(state, &a).unwrap();
        upsert(state, &b).unwrap();
        upsert(state, &c).unwrap();

        assert_eq!(get(state, "a-key").unwrap(), Some(b.clone()));
        assert_eq!(list(state).unwrap(), vec![c.clone(), b.clone(), a.clone()]);

        let updated = TaskRow { status: "done".to_string(), updated_ms: 300, ..b };
        upsert(state, &updated).unwrap();
        assert_eq!(get(state, "a-key").unwrap(), Some(updated.clone()));
        assert_eq!(list(state).unwrap(), vec![updated, c, a]);
    }

    fn suggestion(key: &str, dedup: &str, source: &str) -> NewSuggestion {
        NewSuggestion {
            key: key.into(),
            dir: "/tmp/work".into(),
            title: "Weekly deps".into(),
            dedup: dedup.into(),
            source: source.into(),
            prompt: "Update the dependencies.".into(),
            now_ms: 10,
        }
    }

    #[test]
    fn a_suggestion_is_added_once_with_its_row_and_one_per_source_waits() {
        let dir = Dir::new();
        let state = dir.path();
        assert!(suggest(state, &suggestion("s1", "schedule:deps:60", "schedule:deps")).unwrap());
        let row = get(state, "s1").unwrap().unwrap();
        assert_eq!((row.group.as_str(), row.status.as_str()), (SUGGESTED, SUGGESTED));
        assert!(!suggest(state, &suggestion("s2", "schedule:deps:60", "schedule:other")).unwrap(), "same dedup");
        assert!(!suggest(state, &suggestion("s3", "schedule:deps:120", "schedule:deps")).unwrap(), "one waits per source");
        assert_eq!(list(state).unwrap().len(), 1);
        assert_eq!(open_prompts(state).unwrap().get("s1").map(String::as_str), Some("Update the dependencies."));
    }

    #[test]
    fn only_the_first_claim_wins_and_moves_the_row() {
        let dir = Dir::new();
        let state = dir.path();
        suggest(state, &suggestion("s1", "d1", "schedule:deps")).unwrap();
        let won = claim(state, "s1", 50).unwrap().unwrap();
        assert_eq!(won.prompt, "Update the dependencies.");
        assert_eq!(claim(state, "s1", 51).unwrap(), Err(NotOpen::Accepted));
        assert_eq!(dismiss(state, "s1").unwrap(), Err(NotOpen::Accepted));
        let row = get(state, "s1").unwrap().unwrap();
        assert_eq!((row.group.as_str(), row.status.as_str(), row.updated_ms), ("important", "working", 50));
        assert!(open_prompts(state).unwrap().is_empty());
    }

    #[test]
    fn a_dismissed_suggestion_leaves_the_board_and_never_comes_back() {
        let dir = Dir::new();
        let state = dir.path();
        suggest(state, &suggestion("s1", "d1", "schedule:deps")).unwrap();
        dismiss(state, "s1").unwrap().unwrap();
        assert_eq!(get(state, "s1").unwrap(), None);
        assert_eq!(claim(state, "s1", 1).unwrap(), Err(NotOpen::Dismissed));
        assert!(!suggest(state, &suggestion("s9", "d1", "schedule:deps")).unwrap(), "dismissed stays dismissed");
        assert!(suggest(state, &suggestion("s2", "d2", "schedule:deps")).unwrap(), "the next slot may come");
        upsert(state, &row("plain", 1)).unwrap();
        assert_eq!(claim(state, "plain", 1).unwrap(), Err(NotOpen::NotASuggestion));
        assert_eq!(dismiss(state, "nope").unwrap(), Err(NotOpen::Missing));
    }

    #[test]
    fn a_schedule_mark_never_moves_back() {
        let dir = Dir::new();
        let state = dir.path();
        assert_eq!(schedule_mark(state, "deps").unwrap(), None);
        set_schedule_mark(state, "deps", 120).unwrap();
        set_schedule_mark(state, "deps", 60).unwrap();
        assert_eq!(schedule_mark(state, "deps").unwrap(), Some(120));
    }

    #[test]
    fn title_from_trims_first_line_and_truncates_to_60_chars() {
        assert_eq!(title_from(""), "");
        assert_eq!(title_from("   first line   \nsecond line"), "first line");

        let exact_60 = "a".repeat(60);
        assert_eq!(title_from(&exact_60), exact_60);

        let over_60 = format!("  {}  \nmore", "x".repeat(75));
        assert_eq!(title_from(&over_60), "x".repeat(60));
    }

    #[test]
    fn session_db_open_keeps_schema_version_and_history_page_works() {
        let dir = Dir::new();
        let state = dir.path();

        let conn = session_db::open(state).unwrap();
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(version, 2);
        drop(conn);

        upsert(state, &row("t1", 42)).unwrap();
        let (pinned, page) = session_file::history_page(state, None, 10).unwrap();
        assert!(pinned.is_empty());
        assert!(page.is_empty());
    }

    #[test]
    fn delete_removes_task_and_mode_and_reports_whether_row_existed() {
        let dir = Dir::new();
        let state = dir.path();

        assert!(!delete(state, "missing").unwrap());

        upsert(state, &row("t1", 100)).unwrap();
        set_mode(state, "t1", "auto").unwrap();
        upsert(state, &row("t2", 200)).unwrap();
        set_mode(state, "t2", "edit").unwrap();

        assert!(delete(state, "t1").unwrap());
        assert!(!delete(state, "t1").unwrap());
        assert_eq!(get(state, "t1").unwrap(), None);
        assert_eq!(mode(state, "t1").unwrap(), None);
        assert!(get(state, "t2").unwrap().is_some());
        assert_eq!(mode(state, "t2").unwrap().as_deref(), Some("edit"));
    }

    #[test]
    fn prune_resolved_removes_old_resolved_tasks_and_modes_while_respecting_keep_keys() {
        let dir = Dir::new();
        let state = dir.path();

        let resolved = |key: &str, updated_ms: u64| TaskRow {
            key: key.to_string(),
            dir: "/tmp/work".to_string(),
            title: format!("Title for {key}"),
            status: "resolved".to_string(),
            group: "resolved".to_string(),
            updated_ms,
        };

        upsert(state, &resolved("old-1", 100)).unwrap();
        set_mode(state, "old-1", "auto").unwrap();
        upsert(state, &resolved("old-2", 499)).unwrap();
        set_mode(state, "old-2", "plan").unwrap();
        upsert(state, &resolved("kept-old", 50)).unwrap();
        set_mode(state, "kept-old", "edit").unwrap();
        upsert(state, &resolved("fresh-boundary", 500)).unwrap();
        set_mode(state, "fresh-boundary", "ask").unwrap();
        upsert(state, &row("active-old", 10)).unwrap();
        set_mode(state, "active-old", "auto").unwrap();

        let pruned = prune_resolved(state, 500, &["kept-old"]).unwrap();
        assert_eq!(pruned, vec!["old-1".to_string(), "old-2".to_string()]);

        assert_eq!(get(state, "old-1").unwrap(), None);
        assert_eq!(mode(state, "old-1").unwrap(), None);
        assert_eq!(get(state, "old-2").unwrap(), None);
        assert_eq!(mode(state, "old-2").unwrap(), None);

        assert!(get(state, "kept-old").unwrap().is_some());
        assert_eq!(mode(state, "kept-old").unwrap().as_deref(), Some("edit"));
        assert!(get(state, "fresh-boundary").unwrap().is_some());
        assert_eq!(mode(state, "fresh-boundary").unwrap().as_deref(), Some("ask"));
        assert!(get(state, "active-old").unwrap().is_some());
        assert_eq!(mode(state, "active-old").unwrap().as_deref(), Some("auto"));
    }
}
