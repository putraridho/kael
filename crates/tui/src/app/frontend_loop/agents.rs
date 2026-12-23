//! What Agent View reads from disk while it is open: the saved sessions (once), the question
//! each asking worker waits on, and the selected worker's latest step.

use std::path::Path;

use crate::app::screen_state::App;
use crate::views::agent_view::{latest_step, Row};
use kael_orchestration::infrastructure::{worker_file, worker_pilot_file};
use kael_session::application::session_library as sessionlib;
use kael_session::infrastructure::session_file::DbSessions;
use kael_shared::infrastructure::jsonl_log::now_ms;

/// The most saved sessions the list holds: the newest, as `/sessions` lists them.
const SAVED_ROWS: usize = 60;

/// Read what the open Agent View shows; nothing happens while it is closed.
pub(super) fn read_agent_view(app: &mut App, state: Option<&Path>) {
    let (Some(state), Some(view)) = (state, app.agent_view.as_ref()) else { return };
    let (preview, selected) = (view.preview, view.selected.clone());
    if app.agent_saved.is_none() {
        app.agent_saved = Some(saved_rows(state));
    }
    let asking: Vec<String> = app.workers.iter().filter(|w| w.asks.is_some() && w.running).map(|w| w.id.clone()).collect();
    app.agent_questions.retain(|id, _| asking.contains(id));
    for id in asking {
        let answered = app.agent_answered.get(&id).copied();
        if let Some(q) = worker_pilot_file::question(state, &id).filter(|q| Some(q.number) != answered) {
            app.agent_questions.insert(id, q);
        }
    }
    app.agent_preview = selected.filter(|_| preview).filter(|id| app.workers.iter().any(|w| w.id == *id)).and_then(|id| {
        let text = latest_step(&worker_file::worker_steps(state, &id))?;
        Some((id, text))
    });
}

fn saved_rows(state: &Path) -> Vec<Row> {
    let now = now_ms();
    sessionlib::scan_all(&DbSessions, state)
        .into_iter()
        .filter(|e| !e.meta.archived)
        .take(SAVED_ROWS)
        .map(|e| {
            let place = e.saved.project.rsplit('/').next().unwrap_or_default().to_string();
            Row::saved(&e.path.to_string_lossy(), &e.title(), now.saturating_sub(e.saved.saved_ms), e.meta.pinned, &place, e.saved.sessions.turns_shown())
        })
        .collect()
}
