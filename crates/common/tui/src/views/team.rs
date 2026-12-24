//! The team as the screen lists it: open workers and failed attempts in one order, and the
//! mark and word each worker's state is drawn with.

use kael_orchestration::domain::worker_part::WorkerState;

use crate::app::screen_state::WorkerChip;
use crate::render::look::Look;

/// The mark of the worker the list of workers has selected (`←` on an empty box).
pub const SELECTED: &str = "›";

/// The open workers (oldest first) with the failed attempts set in: each failed one just
/// before the worker that took its part over, the rest after the open ones. A failed
/// attempt whose worker is still on record is left out (the record is newer).
pub fn with_failures(open: Vec<WorkerChip>, failed: Vec<WorkerChip>) -> Vec<WorkerChip> {
    let mut failed: Vec<WorkerChip> = failed.into_iter().filter(|f| !open.iter().any(|o| o.id == f.id)).collect();
    let mut out = Vec::with_capacity(open.len() + failed.len());
    for o in open {
        if let Some(from) = o.part.took_over.as_ref().map(|t| t.worker_id.clone()) {
            if let Some(at) = failed.iter().position(|f| f.id == from) {
                out.push(failed.remove(at));
            }
        }
        out.push(o);
    }
    out.extend(failed);
    out
}

/// A worker's mark: `◌` starting, `▶` running, `◆` done (waiting for the planner), `✗`
/// failed, `■` stopped.
pub fn mark(state: WorkerState, lk: &Look) -> String {
    match state {
        WorkerState::Starting => lk.faint("◌"),
        WorkerState::Running => lk.ink("▶"),
        WorkerState::Done => lk.decide("◆"),
        WorkerState::Failed => lk.alert("✗"),
        WorkerState::Stopped => lk.alert("■"),
    }
}

/// `w2 agy→sonnet`-style who: the short id and provider, with `try 2` on a retry.
pub fn who(wk: &WorkerChip) -> String {
    format!("{} {}", wk.short_id(), wk.provider)
}

/// What a worker's state says after its role: `starting`, `done`, `failed`, `stopped`, or
/// for a running worker nothing (its clock says enough).
pub fn state_word(wk: &WorkerChip) -> Option<&'static str> {
    match wk.status() {
        WorkerState::Running => None,
        s => Some(s.word()),
    }
}

/// The line under a worker that took a part over: `took over from w2 agy · limit`.
pub fn took_over_line(wk: &WorkerChip) -> Option<String> {
    let t = wk.part.took_over.as_ref()?;
    let why = if t.limit { " · it hit its limit" } else { "" };
    Some(format!("try {} · took over from {} {}{why}", wk.part.attempt, crate::app::screen_state::short_worker_id(&t.worker_id), t.provider))
}

/// The files two or more finished workers both changed: merging the second will conflict.
pub fn shared_files(workers: &[WorkerChip]) -> Vec<crate::views::agent_workers::conflicts::Conflict> {
    use crate::views::agent_workers::{conflicts::file_conflicts, WorkerInfo, WorkerState as InfoState};
    let done: Vec<WorkerInfo> = workers
        .iter()
        .filter(|w| !w.collected && w.status() == WorkerState::Done)
        .map(|w| WorkerInfo { files: w.files.clone(), ..WorkerInfo::new(&w.short_id(), &w.provider, &w.model, &w.part.title, InfoState::Done) })
        .collect();
    file_conflicts(&done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_orchestration::domain::worker_part::{Part, TakeOver};

    fn chip(id: &str, state: WorkerState) -> WorkerChip {
        WorkerChip { id: id.into(), provider: "codex".into(), running: state.live(), state, ..Default::default() }
    }

    #[test]
    fn a_failed_attempt_sits_before_the_worker_that_took_over() {
        let mut retry = chip("w1-3", WorkerState::Running);
        retry.part = Part { title: "docs".into(), attempt: 2, took_over: Some(TakeOver { worker_id: "w1-2".into(), provider: "gemini".into(), limit: true }), asked: Vec::new() };
        let open = vec![chip("w1-1", WorkerState::Running), retry];
        let failed = vec![chip("w1-2", WorkerState::Failed), chip("w1-0", WorkerState::Failed), chip("w1-1", WorkerState::Failed)];
        let ids: Vec<String> = with_failures(open, failed).into_iter().map(|w| w.id).collect();
        assert_eq!(ids, ["w1-1", "w1-2", "w1-3", "w1-0"]);
    }

    #[test]
    fn two_finished_workers_on_one_file_are_a_conflict() {
        let done = |id: &str, files: &[&str]| WorkerChip { id: id.into(), running: false, state: WorkerState::Done, files: files.iter().map(|f| f.to_string()).collect(), ..Default::default() };
        let mut running = done("w7-3", &["docs/a.md"]);
        running.running = true;
        running.state = WorkerState::Running;
        let found = shared_files(&[done("w7-1", &["docs/a.md", "src/x.rs"]), done("w7-2", &["docs/a.md"]), running]);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].path.as_str(), found[0].workers.clone()), ("docs/a.md", vec!["w1".to_string(), "w2".to_string()]));
    }

    #[test]
    fn the_retry_says_whom_it_took_over_from() {
        let mut retry = chip("w1-3", WorkerState::Running);
        assert_eq!(took_over_line(&retry), None);
        retry.part = Part { title: "docs".into(), attempt: 2, took_over: Some(TakeOver { worker_id: "w1-2".into(), provider: "gemini".into(), limit: true }), asked: Vec::new() };
        assert_eq!(took_over_line(&retry).as_deref(), Some("try 2 · took over from w2 gemini · it hit its limit"));
        assert_eq!(who(&retry), "w3 codex");
        assert_eq!(state_word(&retry), None);
        assert_eq!(state_word(&chip("x", WorkerState::Starting)), Some("starting"));
    }
}
