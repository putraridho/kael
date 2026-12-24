//! What `/agents` reads from disk while it is open: the conversation's earlier work (once), and
//! the selected worker's steps and the question it waits on.

use std::path::Path;

use crate::app::screen_state::{App, WorkerChip, WorkerView};
use crate::views::agent_view::{At, Earlier};
use crate::views::status_facts::startup::human_ago;
use kael_orchestration::infrastructure::{delegation_log::recent_delegations, worker_file, worker_pilot_file};
use kael_shared::infrastructure::jsonl_log as log;

/// How much earlier work is listed: the newest.
const EARLIER_ROWS: usize = 20;

/// Read what the open list shows; nothing happens while it is closed.
pub(super) fn read_agent_view(app: &mut App, state: Option<&Path>, project: &Path) {
    if !app.agents_listed() {
        return;
    }
    let conversation = app.conversation.clone();
    let Some(view) = app.agent_view.as_mut() else { return };
    if view.earlier.is_none() {
        view.earlier = Some(earlier(project, conversation.as_deref()));
    }
    let rows = view.listed(&app.workers);
    view.settle(&rows);
    if let Some(state) = state {
        keep_asking(&app.workers, state);
    }
    let At::Worker(id) = view.at.clone() else {
        view.peek = None;
        return;
    };
    let Some(state) = state else { return };
    let answered = app.agent_answered.get(&id).copied();
    let asks = app.workers.iter().any(|w| w.id == id && w.running);
    let question = asks.then(|| worker_pilot_file::question(state, &id)).flatten().filter(|q| Some(q.number) != answered);
    let scroll = view.peek.as_ref().filter(|p| p.id == id).map_or(0, |p| p.scroll);
    view.peek = Some(WorkerView { steps: worker_file::worker_steps(state, &id), id, scroll, question, answered, stop_asked: None });
}

/// Somebody is here to answer, so what the workers already ask keeps waiting for them.
fn keep_asking(workers: &[WorkerChip], state: &Path) {
    for w in workers.iter().filter(|w| w.running && w.asks.is_some()) {
        worker_pilot_file::watching(state, &w.id);
    }
}

/// Read again at once when the cursor went to another worker, so its details never lag behind.
pub(super) fn catch_up(app: &mut App, state: Option<&Path>, project: &Path) {
    let behind = app.agent_view.as_ref().is_some_and(|v| match &v.at {
        At::Switch => v.peek.is_some() || v.earlier.is_none(),
        At::Worker(id) => v.peek.as_ref().is_none_or(|p| p.id != *id),
    });
    if behind {
        read_agent_view(app, state, project);
    }
}

/// The work of the conversation keyed `conversation` that the log has, newest first: one row a
/// worker, its last attempt.
pub(crate) fn earlier(project: &Path, conversation: Option<&str>) -> Vec<Earlier> {
    let (Some(conversation), Some(path)) = (conversation, log::path_from_env("JEV_DELEGATE_LOG", "orchestration.jsonl")) else { return Vec::new() };
    let now = log::now_ms();
    let mut out: Vec<Earlier> = Vec::new();
    for d in recent_delegations(Path::new(&path), project, 200).into_iter().rev().filter(|d| d.conversation.as_deref() == Some(conversation)) {
        let Some(id) = d.worker_id.filter(|id| !id.is_empty() && !out.iter().any(|e| e.id == *id)) else { continue };
        out.push(Earlier {
            id,
            provider: d.provider,
            model: d.model,
            part: d.part.unwrap_or_default(),
            ok: d.ok,
            why: d.error_kind,
            wall_ms: d.wall_ms,
            files: d.files_changed.len(),
            ago: human_ago(now.saturating_sub(d.ts_ms)),
        });
        if out.len() == EARLIER_ROWS {
            break;
        }
    }
    out
}
