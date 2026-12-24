//! The desktop app's workers panel: the workers a conversation's planner started, read from
//! the worker registry (the open ones) and the orchestration log (every finished attempt), in
//! the desktop's own words, so the app needs nothing of orchestration's.

use std::path::Path;

use kael_orchestration::domain::worker_part::WorkerState as Registered;
use kael_orchestration::infrastructure::delegation_log::{recent_delegations, Delegation};
use kael_orchestration::infrastructure::worker_file::{open_workers, OpenWorker};
use kael_shared::infrastructure::jsonl_log as log;

/// The most log rows looked at, newest first.
const LOG_ROWS: usize = 200;

/// Where an open worker is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerState {
    /// Started; no tool call yet.
    Starting,
    Running,
    /// Finished; its work is merged, or waits for the planner to merge it.
    Done,
    /// Its attempt failed.
    Failed,
    /// It stopped when the turn did.
    Stopped,
}

/// The worker a retry took over from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TookOver {
    pub worker_id: String,
    pub provider: String,
}

/// A worker on record in the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamWorker {
    pub worker_id: String,
    pub provider: String,
    pub model: String,
    /// The part of the plan it carries; empty when it has no title.
    pub part: String,
    pub state: WorkerState,
    /// Its latest tool call (`Bash cargo test`).
    pub activity: Option<String>,
    /// How many of its files are merged.
    pub merged: usize,
    /// When it started, in ms since 1970.
    pub created_ms: u64,
    /// The worker it took the part over from, on a retry.
    pub took_over: Option<TookOver>,
}

/// One worker attempt the orchestration log records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamAttempt {
    pub worker_id: Option<String>,
    pub provider: String,
    pub model: String,
    /// The part of the plan it carried, when the log names it.
    pub part: Option<String>,
    pub ok: bool,
    /// What went wrong, else the kind of error, when it failed.
    pub error: Option<String>,
    pub wall_ms: u64,
    /// When it started, in ms since 1970.
    pub started_ms: u64,
    pub files_changed: Vec<String>,
}

/// The workers of one conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Team {
    /// The open workers, oldest first.
    pub open: Vec<TeamWorker>,
    /// Its attempts since the time asked for, oldest first.
    pub attempts: Vec<TeamAttempt>,
}

/// The workers the conversation keyed `conversation` started in `project`: the open ones from
/// the registry under `state_dir`, and the attempts that started at or after `since_ms` from
/// the orchestration log (`JEV_DELEGATE_LOG`, else in the state folder).
pub fn conversation_team(state_dir: &Path, project: &Path, conversation: &str, since_ms: u64) -> Team {
    let rows = log::path_from_env("JEV_DELEGATE_LOG", "orchestration.jsonl")
        .map(|path| recent_delegations(Path::new(&path), project, LOG_ROWS))
        .unwrap_or_default();
    Team {
        open: open_workers(state_dir, project, conversation).into_iter().map(worker).collect(),
        attempts: attempts(rows, conversation, since_ms),
    }
}

fn worker(w: OpenWorker) -> TeamWorker {
    TeamWorker {
        worker_id: w.worker_id,
        provider: w.provider,
        model: w.model,
        part: w.part.title,
        state: match w.state {
            Registered::Starting => WorkerState::Starting,
            Registered::Running => WorkerState::Running,
            Registered::Done => WorkerState::Done,
            Registered::Failed => WorkerState::Failed,
            Registered::Stopped => WorkerState::Stopped,
        },
        activity: w.activity,
        merged: w.merged,
        created_ms: w.created_ms,
        took_over: w.part.took_over.map(|t| TookOver { worker_id: t.worker_id, provider: t.provider }),
    }
}

/// The conversation's rows that started at or after `since_ms`, oldest first.
fn attempts(rows: Vec<Delegation>, conversation: &str, since_ms: u64) -> Vec<TeamAttempt> {
    let mut attempts: Vec<TeamAttempt> = rows
        .into_iter()
        .filter(|d| d.conversation.as_deref() == Some(conversation))
        .map(|d| TeamAttempt {
            worker_id: d.worker_id,
            provider: d.provider,
            model: d.model,
            part: d.part,
            ok: d.ok,
            error: d.error.or(d.error_kind),
            wall_ms: d.wall_ms,
            started_ms: d.started_at.unwrap_or(d.ts_ms),
            files_changed: d.files_changed,
        })
        .filter(|a| a.started_ms >= since_ms)
        .collect();
    attempts.sort_by_key(|a| a.started_ms);
    attempts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(conversation: &str, started_at: Option<u64>, ts_ms: u64) -> Delegation {
        serde_json::from_value(serde_json::json!({
            "ts_ms": ts_ms, "provider": "codex", "model": "gpt-5", "ok": false, "error_kind": "quota",
            "wall_ms": 7, "kind": "delegate", "worker_id": "w1", "part": "tests", "started_at": started_at,
            "conversation": conversation, "files_changed": ["a.rs"],
        }))
        .unwrap()
    }

    #[test]
    fn only_the_conversations_attempts_since_the_turn_began_oldest_first() {
        let rows = vec![row("c1", Some(30), 99), row("c2", Some(40), 99), row("c1", None, 20), row("c1", Some(5), 99)];
        let got = attempts(rows, "c1", 10);
        assert_eq!(got.iter().map(|a| a.started_ms).collect::<Vec<_>>(), [20, 30], "another conversation and an older attempt are left out");
        assert_eq!(got[0].error.as_deref(), Some("quota"), "the kind of error when no message was logged");
        assert_eq!((got[0].part.as_deref(), got[0].files_changed.as_slice()), (Some("tests"), ["a.rs".to_string()].as_slice()));
    }
}
