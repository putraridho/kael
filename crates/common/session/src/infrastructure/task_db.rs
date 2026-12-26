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
";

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
}
