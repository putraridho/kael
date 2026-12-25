//! What `/agents` reads from disk while it is open: the conversation's earlier work (once), and
//! the selected worker's steps and the question it waits on.

use std::path::Path;
use std::time::Duration;

use crate::app::screen_state::{App, WorkerChip, WorkerView};
use crate::views::agent_view::{At, Earlier};
use crate::views::status_facts::startup::human_ago;
use kael_orchestration::infrastructure::{delegation_log::recent_delegations, worker_file, worker_pilot_file};
use kael_shared::infrastructure::jsonl_log as log;

/// How much earlier work is listed: the newest.
const EARLIER_ROWS: usize = 20;

/// With no key for this long the person has walked away from the open list, and the workers' rules
/// answer again.
pub(super) const AWAY_AFTER: Duration = Duration::from_secs(5 * 60);

/// Read what the open list shows; nothing happens while it is closed. `here` says that the person
/// pressed something lately.
pub(super) fn read_agent_view(app: &mut App, state: Option<&Path>, project: &Path, here: bool) {
    if !app.agents_listed() {
        return;
    }
    let conversation = app.conversation.clone();
    let Some(view) = app.agent_view.as_mut() else { return };
    if view.earlier.is_none() || view.open.iter().any(|id| !app.workers.iter().any(|w| w.id == *id)) {
        view.earlier = Some(earlier(project, conversation.as_deref()));
    }
    view.open = app.workers.iter().map(|w| w.id.clone()).collect();
    let rows = view.listed(&app.workers);
    view.settle(&rows);
    if view.stop_asked.take_if(|(id, _)| !rows.iter().any(|r| r.id == *id && r.running)).is_some() {
        app.notice = None;
    }
    if let Some(state) = state.filter(|_| here) {
        keep_asking(&app.workers, &view.at, state);
    }
    let At::Worker(id) = view.at.clone() else {
        view.peek = None;
        return;
    };
    let Some(state) = state else { return };
    let answered = app.agent_answered.get(&id);
    let asks = app.workers.iter().any(|w| w.id == id && w.running);
    let question = asks.then(|| worker_pilot_file::question(state, &id)).flatten().filter(|q| Some(q) != answered);
    let scroll = view.peek.as_ref().filter(|p| p.id == id).map_or(0, |p| p.scroll);
    view.peek = Some(WorkerView { steps: worker_file::worker_steps(state, &id), id, scroll, question, stop_asked: None });
}

/// Somebody is here to answer: what the workers already ask keeps waiting for them, and the worker
/// they look at may ask, as when it is opened.
fn keep_asking(workers: &[WorkerChip], at: &At, state: &Path) {
    for w in workers.iter().filter(|w| w.running && (w.asks.is_some() || *at == At::Worker(w.id.clone()))) {
        worker_pilot_file::watching(state, &w.id);
    }
}

/// Read again at once when the cursor went to another worker, so its details never lag behind.
pub(super) fn catch_up(app: &mut App, state: Option<&Path>, project: &Path) {
    let behind = app.agent_view.as_ref().is_some_and(|v| match &v.at {
        At::Switch | At::Nothing => v.peek.is_some() || v.earlier.is_none(),
        At::Worker(id) => v.peek.as_ref().is_none_or(|p| p.id != *id),
    });
    if behind {
        read_agent_view(app, state, project, true);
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
