//! Owns the facts of a finished turn: the changed files, the one-line summary and the exit code.
//! Must not print.

use kael_changes::domain::change_set::ChangeSummary;
use kael_changes::domain::file_change::ChangeStatus;
use kael_providers::application::provider_registry::Runtime;
use kael_turn::application::turn_report::TurnReport;
use kael_session::domain::turn_status::TurnStatus;
use crate::render::summary::window_name;
use crate::render::{FileChange, SummaryFacts};

fn change_letter(s: ChangeStatus) -> char {
    match s {
        ChangeStatus::Added => 'A',
        ChangeStatus::Modified => 'M',
        ChangeStatus::Deleted => 'D',
        ChangeStatus::Renamed => 'R',
        ChangeStatus::ModifiedUntracked => 'U',
    }
}

/// The changed files as the formatter wants them.
pub fn file_changes(summary: &ChangeSummary) -> Vec<FileChange> {
    summary
        .files
        .iter()
        .map(|f| FileChange { status: change_letter(f.status), path: f.path.clone(), added: f.added, removed: f.removed })
        .collect()
}

/// The facts of the one-line summary after a turn. `elapsed_ms` is the wall time the
/// caller measured; the plan percentage is the last one the answering provider reported.
pub fn summary_facts(report: &TurnReport, elapsed_ms: u64, rt: &Runtime) -> SummaryFacts {
    let usage = report.usage.unwrap_or_default();
    SummaryFacts {
        ok: report.status == TurnStatus::Answered,
        cancelled: report.status == TurnStatus::Cancelled,
        provider: report.provider.map(|p| p.to_string()).unwrap_or_default(),
        model: report.model.clone().unwrap_or_default(),
        requested_model: report.requested_model.clone(),
        elapsed_ms,
        in_tokens: usage.input_tokens,
        cached_tokens: usage.cached_input_tokens,
        out_tokens: usage.output_tokens,
        plan: report.provider.and_then(|p| rt.plan_usage(p).map(|u| (p.to_string(), window_name(&u.window), u.utilization))),
        plan_added: None,
        files_changed: report.changes.as_ref().map(|c| {
            let (added, removed) = c.totals();
            (c.files.len(), added, removed)
        }),
        thoughts: 0,
        folded_tools: 0,
    }
}

/// Every provider's plan window as read now: what a turn's share is measured from.
pub fn plan_readings(rt: &Runtime) -> Vec<(kael_backend::ProviderId, f64)> {
    kael_shared::ALL_PROVIDERS.iter().filter_map(|p| Some((*p, rt.plan_utilization(*p)?))).collect()
}

/// How much of the answering provider's plan window the turn used, from the reading
/// `before` it, and the window's short name; `None` when either reading is missing.
pub fn plan_added(report: &TurnReport, rt: &Runtime, before: &[(kael_backend::ProviderId, f64)]) -> Option<(f64, String)> {
    let p = report.provider?;
    let was = before.iter().find(|(q, _)| *q == p)?.1;
    let now = rt.plan_usage(p)?;
    Some(((now.utilization - was).max(0.0), window_name(&now.window)))
}

/// The process exit code of a one-shot turn: 0 answered, 130 stopped (the shell's
/// convention for Ctrl-C), 1 for anything else.
pub fn exit_code(status: TurnStatus) -> i32 {
    match status {
        TurnStatus::Answered => 0,
        TurnStatus::Cancelled => 130,
        TurnStatus::NoRoute | TurnStatus::Failed => 1,
    }
}
