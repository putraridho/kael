//! The workers of a conversation, read from jev-code's worker registry and orchestration log.

use std::path::Path;

use kael_embed::team::{self as jev, Delegation, OpenWorker};

use crate::domain::team::{activity_words, with_failures, Worker, WorkerState};

/// The workers the conversation keyed `conversation` started in `project` since `since_ms`:
/// the open ones from the registry under `state_dir`, then the failed attempts from the log.
pub fn read(
    state_dir: &Path,
    project: &Path,
    conversation: &str,
    since_ms: u64,
    now_ms: u64,
) -> Vec<Worker> {
    let mut open: Vec<Worker> = jev::open_workers(state_dir, project, conversation)
        .into_iter()
        .map(|w| open_worker(w, now_ms))
        .collect();
    let rows = log_rows(project, conversation, since_ms);
    for w in open.iter_mut().filter(|w| w.state == WorkerState::Done) {
        if let Some(d) = rows
            .iter()
            .rev()
            .find(|d| d.ok && d.worker_id.as_deref() == Some(w.id.as_str()))
        {
            w.files.clone_from(&d.files_changed);
        }
    }
    let failed = rows
        .into_iter()
        .filter(|d| !d.ok)
        .filter_map(failed_worker)
        .collect();
    with_failures(open, failed)
}

fn open_worker(w: OpenWorker, now_ms: u64) -> Worker {
    let state = match w.state {
        jev::WorkerState::Starting => WorkerState::Starting,
        jev::WorkerState::Running => WorkerState::Running,
        jev::WorkerState::Done => WorkerState::Done,
        jev::WorkerState::Failed => WorkerState::Failed,
        jev::WorkerState::Stopped => WorkerState::Stopped,
    };
    let took_over = w.part.took_over.clone();
    let doing = match state {
        WorkerState::Starting => "Starting".to_owned(),
        WorkerState::Running => {
            let now = w
                .activity
                .as_deref()
                .map(activity_words)
                .unwrap_or_else(|| "Working".into());
            match &took_over {
                Some(t) => format!(
                    "Took over from {} · {}",
                    crate::infrastructure::engine::provider_name(&t.provider),
                    lower_first(&now)
                ),
                None => now,
            }
        }
        WorkerState::Done if w.merged > 0 => "Finished, merged into your files".to_owned(),
        WorkerState::Done => "Finished, waiting to be merged".to_owned(),
        WorkerState::Failed => "Didn't finish".to_owned(),
        WorkerState::Stopped => "Stopped when the turn did".to_owned(),
    };
    Worker {
        role: if w.part.title.is_empty() {
            w.model.clone()
        } else {
            w.part.title.clone()
        },
        id: w.worker_id,
        provider: w.provider,
        state,
        doing,
        age_ms: now_ms.saturating_sub(w.created_ms),
        took_over_from: took_over.map(|t| t.worker_id),
        files: Vec::new(),
    }
}

fn failed_worker(d: Delegation) -> Option<Worker> {
    let id = d.worker_id.filter(|id| !id.is_empty())?;
    let why = d
        .error
        .or(d.error_kind)
        .map(|e| e.lines().next().unwrap_or_default().to_owned())
        .unwrap_or_else(|| "Didn't finish".into());
    Some(Worker {
        id,
        role: d.part.unwrap_or(d.model),
        provider: d.provider,
        state: WorkerState::Failed,
        doing: why,
        age_ms: d.wall_ms,
        took_over_from: None,
        files: Vec::new(),
    })
}

fn log_rows(project: &Path, conversation: &str, since_ms: u64) -> Vec<Delegation> {
    let Some(path) = jev::path_from_env("JEV_DELEGATE_LOG", "orchestration.jsonl") else {
        return Vec::new();
    };
    let mut rows: Vec<Delegation> = jev::recent_delegations(Path::new(&path), project, 200)
        .into_iter()
        .filter(|d| {
            d.started_at.unwrap_or(d.ts_ms) >= since_ms
                && d.conversation.as_deref() == Some(conversation)
        })
        .collect();
    rows.sort_by_key(|d| d.started_at.unwrap_or(d.ts_ms));
    rows
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_lowercase().chain(c).collect())
        .unwrap_or_default()
}
