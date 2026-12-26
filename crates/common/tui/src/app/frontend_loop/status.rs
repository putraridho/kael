//! What the screen shows about the session: repository line, provider and worker chips, route.

use kael_shared::infrastructure::jsonl_log as log;
use crate::app::screen_state::{App, TeamSpan};
use crate::repl::session::Repl;
use crate::views::status_facts as views;

fn git_command(dir: &std::path::Path, args: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command.args(kael_shared::infrastructure::git_guard::no_repo_programs(dir)).args(args).current_dir(dir).stderr(std::process::Stdio::null());
    command
}

/// The branch and how many files differ from it, `main ±3`; `None` outside a repository.
fn git_line(dir: &std::path::Path) -> Option<String> {
    let git = |args: &[&str]| {
        git_command(dir, args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let branch = git(&["rev-parse", "--abbrev-ref", "HEAD"])?.trim().to_string();
    let changed = git(&["status", "--porcelain"]).map_or(0, |s| s.lines().count());
    Some(if changed > 0 { format!("{branch} ±{changed}") } else { branch })
}

#[cfg(test)]
mod tests;

/// What the router row shows: each subscription that can take a turn, with how much of its
/// plan window is used, and those cooling down after a limit.
pub(super) fn provider_chips(repl: &Repl) -> Vec<crate::app::screen_state::ProviderChip> {
    let rt = &repl.engine.runtime;
    views::providers::avail_rows(rt, log::now_ms())
        .into_iter()
        .filter(|r| r.status == crate::render::ProviderStatus::Ready)
        .map(|r| {
            let pid = r.provider.parse::<kael_backend::ProviderId>().ok();
            let plan_label = pid.and_then(|p| rt.plan_label(p));
            let usage = if plan_label.is_some() { None } else { pid.and_then(|p| rt.plan_usage(p)) };
            let pct = |u: f64| (u.clamp(0.0, 1.0) * 100.0).round() as u8;
            let used = usage.as_ref().map(|u| pct(u.utilization));
            let window = usage.as_ref().map(|u| crate::render::summary::window_name(&u.window));
            let other = usage.as_ref().and_then(|u| u.other.as_ref().map(|o| (pct(o.utilization), crate::render::summary::window_name(&o.window))));
            let credit = pid.and_then(|p| rt.credit_left(p)).or(plan_label);
            let shared = used.and(pid).and_then(|p| kael_providers::domain::shared_allowance::shared_with(p, r.plan.as_deref()));
            crate::app::screen_state::ProviderChip { shared, name: r.provider, used, window, other, cooling: r.cooldown, via: r.via, credit }
        })
        .collect()
}

/// While a turn runs the session is in the turn's task, so [`provider_chips`] cannot be asked.
/// A plan reading the turn takes is saved to the plan file as it arrives; this reads that file
/// into the chips the screen already has, so the PLANS meters move during the turn instead of
/// after it. A chip that shows a label or a credit instead of a meter is left alone.
pub(super) fn live_plans(app: &mut App) {
    let Some(path) = kael_providers::infrastructure::plan_store::default_path() else { return };
    let saved = kael_providers::infrastructure::plan_store::load(&path);
    let now_s = log::now_ms() / 1000;
    let pct = |u: f64| (u.clamp(0.0, 1.0) * 100.0).round() as u8;
    for chip in &mut app.providers {
        if chip.used.is_none() && chip.credit.is_some() {
            continue;
        }
        let Some(usage) = chip.name.parse::<kael_backend::ProviderId>().ok().and_then(|p| saved.get(&p)) else { continue };
        if !kael_providers::infrastructure::plan_store::is_current(usage, now_s) {
            continue;
        }
        chip.used = Some(pct(usage.utilization));
        chip.window = Some(crate::render::summary::window_name(&usage.window));
        chip.other = usage.other.as_ref().map(|o| (pct(o.utilization), crate::render::summary::window_name(&o.window)));
    }
}

/// Bring the screen's view of the session up to date (between lines).
pub(super) fn refresh(app: &mut App, repl: &Repl) {
    app.route = route_label(repl);
    app.ctx = views::providers::complete_ctx(&repl.engine, log::now_ms());
    app.git = git_line(repl.engine.dir());
    app.context = repl.context_percent();
    app.session_name = repl.engine.sessions.name().map(String::from);
    if !repl.engine.is_beside() {
        app.reading = repl.engine.sessions.reads_from();
    }
    app.providers = provider_chips(repl);
    app.workers_are(repl.engine.orchestrate(), std::time::Instant::now());
    app.team_rule = Some(repl.team_rule());
    app.panel_pick.clone_from(&repl.panel);
    app.last_turn.clone_from(&repl.last_summary);
    app.last_route = repl.console.last_route();
    app.context_tokens = repl.log.turns().iter().rev().find(|t| t.usage.is_some()).and_then(|t| t.usage?.context_tokens);
    use kael_session::domain::context_intelligence::AutoCompact;
    let auto = AutoCompact::parse(kael_shared::infrastructure::env_file::lookup("JEV_AUTOCOMPACT").as_deref());
    app.compact_at = match auto {
        AutoCompact::At(at) => Some(at),
        AutoCompact::Off => None,
    };
    app.compacts_next = auto.due(app.context, repl.log.turns().len());
}

/// The team's workers, for the rows above the box and the side panel: the open workers that
/// this conversation (keyed `conversation`) started in the project, from the registry, then the
/// attempts that failed since `since_ms` (the team's start) from the orchestration log, each
/// before the worker that took its part over. Another terminal's workers are not shown.
/// How long an orphaned failed worker stays visible in the live panel before aging out
/// (still accessible via `/agents` and `orchestration.jsonl`).
const FAILED_GRACE_MS: u64 = 60_000;

/// Keeps only failed attempts that either back a currently open retry worker or failed within
/// [`FAILED_GRACE_MS`].
fn live_failed_chips(
    open: &[crate::app::screen_state::WorkerChip],
    rows: Vec<kael_orchestration::infrastructure::delegation_log::Delegation>,
    now_ms: u64,
) -> Vec<crate::app::screen_state::WorkerChip> {
    let taken_over: std::collections::HashSet<&str> =
        open.iter().filter_map(|o| o.part.took_over.as_ref().map(|t| t.worker_id.as_str())).collect();
    let keep: Vec<_> = rows
        .into_iter()
        .filter(|d| !d.ok)
        .filter(|d| {
            let id_hit = d.worker_id.as_deref().is_some_and(|id| taken_over.contains(id));
            let ended_ms = d.ts_ms;
            id_hit || now_ms.saturating_sub(ended_ms) <= FAILED_GRACE_MS
        })
        .collect();
    failed_chips(keep)
}

pub(crate) fn worker_chips(state_dir: Option<&std::path::Path>, project: &std::path::Path, conversation: Option<&str>, since_ms: Option<u64>, taken_up: Option<&crate::app::screen_state::TakenUp>) -> (Vec<crate::app::screen_state::WorkerChip>, Vec<String>) {
    let now = log::now_ms();
    let mut open: Vec<_> = state_dir
        .zip(conversation)
        .map(|(s, conversation)| kael_orchestration::infrastructure::worker_file::open_workers(s, project, conversation))
        .unwrap_or_default()
        .into_iter()
        .map(|w| crate::app::screen_state::WorkerChip {
            away: taken_up.and_then(|t| away(w.running, w.created_ms, w.last_step_ms, t)),
            id: w.worker_id,
            provider: w.provider,
            model: w.model,
            running: w.state.live(),
            grilling: w.grilling,
            collected: false,
            age_ms: now.saturating_sub(w.created_ms),
            tools: w.tools,
            activity: w.activity,
            part: w.part,
            state: w.state,
            failure: None,
            files: Vec::new(),
            asks: None,
        })
        .collect();
    let collected = conversation.map(|c| collected_workers(project, c, &open)).unwrap_or_default();
    if let Some(state) = state_dir {
        for w in open.iter_mut().filter(|w| w.running) {
            w.asks = asked(state, &w.id);
        }
    }
    let since = since_ms.or_else(|| open.iter().map(|w| now.saturating_sub(w.age_ms)).min());
    let rows = since.zip(conversation).map(|(since, conversation)| delegations_since(project, conversation, since)).unwrap_or_default();
    for w in open.iter_mut().filter(|w| !w.running) {
        if let Some(d) = rows.iter().rev().find(|d| d.ok && d.worker_id.as_deref() == Some(w.id.as_str())) {
            w.files.clone_from(&d.files_changed);
        }
    }
    let failed = live_failed_chips(&open, rows, now);
    let team = crate::views::team::with_failures(open, failed);
    (team, collected)
}

/// The question running worker `id` (under `state`) waits on the person for, and how long
/// until its rules answer it if nobody opens the worker.
fn asked(state: &std::path::Path, id: &str) -> Option<crate::app::screen_state::Asked> {
    use kael_orchestration::infrastructure::worker_pilot_file::{answers_in, question};
    let q = question(state, id)?;
    let answers_in_ms = answers_in(state, id).map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    Some(crate::app::screen_state::Asked { tool: q.tool, detail: q.detail, answers_in_ms })
}

/// What a worker that started at `created_ms` did while its conversation was away (`taken`):
/// kept running, or finished after the person left (its last step came between).
pub(super) fn away(running: bool, created_ms: u64, last_step_ms: Option<u64>, taken: &crate::app::screen_state::TakenUp) -> Option<crate::app::screen_state::Away> {
    use crate::app::screen_state::Away;
    if created_ms >= taken.at_ms {
        return None;
    }
    if running {
        return Some(Away::KeptRunning);
    }
    let last = last_step_ms?;
    (last < taken.at_ms && taken.left_ms.is_none_or(|left| last >= left)).then_some(Away::Finished)
}

/// When `path` was last written (ms since the epoch); `None` when it is missing.
pub(super) fn modified_ms(path: &std::path::Path) -> Option<u64> {
    let at = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// The workers of this conversation (keyed `conversation`) in the project that the log shows
/// and that are no longer open: collected, merged or discarded.
fn collected_workers(project: &std::path::Path, conversation: &str, open: &[crate::app::screen_state::WorkerChip]) -> Vec<String> {
    let Some(path) = log::path_from_env("JEV_DELEGATE_LOG", "orchestration.jsonl") else { return Vec::new() };
    let mut ids: Vec<String> = kael_orchestration::infrastructure::delegation_log::recent_delegations(std::path::Path::new(&path), project, 200)
        .into_iter()
        .filter(|d| d.conversation.as_deref() == Some(conversation))
        .filter_map(|d| d.worker_id.filter(|id| !id.is_empty()))
        .filter(|id| !open.iter().any(|w| &w.id == id))
        .collect();
    ids.dedup();
    ids
}

/// The worker attempts this conversation (keyed `conversation`) made in the project that started at
/// `since_ms` or later, from the orchestration log, in the order they started.
fn delegations_since(project: &std::path::Path, conversation: &str, since_ms: u64) -> Vec<kael_orchestration::infrastructure::delegation_log::Delegation> {
    let Some(path) = log::path_from_env("JEV_DELEGATE_LOG", "orchestration.jsonl") else { return Vec::new() };
    let mut rows: Vec<_> = kael_orchestration::infrastructure::delegation_log::recent_delegations(std::path::Path::new(&path), project, 200)
        .into_iter()
        .filter(|d| d.started_at.unwrap_or(d.ts_ms) >= since_ms && d.conversation.as_deref() == Some(conversation))
        .collect();
    rows.sort_by_key(|d| d.started_at.unwrap_or(d.ts_ms));
    rows
}

/// The failed attempts among `rows`, as chips.
fn failed_chips(rows: Vec<kael_orchestration::infrastructure::delegation_log::Delegation>) -> Vec<crate::app::screen_state::WorkerChip> {
    use kael_orchestration::domain::worker_part::{Part, WorkerState};
    rows.into_iter()
        .filter(|d| !d.ok)
        .filter_map(|d| {
            let id = d.worker_id.filter(|id| !id.is_empty())?;
            Some(crate::app::screen_state::WorkerChip {
                id,
                provider: d.provider,
                model: d.model,
                running: false,
                grilling: false,
                collected: false,
                age_ms: d.wall_ms,
                tools: d.tool_calls.len(),
                activity: None,
                part: Part { title: d.part.unwrap_or_default(), attempt: d.attempt.unwrap_or(1), took_over: None, asked: Vec::new() },
                state: WorkerState::Failed,
                failure: d.error.or(d.error_kind).map(|e| e.lines().next().unwrap_or_default().to_string()),
                files: Vec::new(),
                asks: None,
                away: None,
            })
        })
        .collect()
}

/// `✓ TEAM DONE` for the `team` whose work is in, when workers ran in it: every attempt of
/// this conversation the orchestration log has since the team began, under the planner's
/// own row.
pub(super) fn team_done_text(app: &App, team: TeamSpan, project: &std::path::Path, width: usize, style: crate::render::Style) -> Option<String> {
    team_done(app, team, kael_shared::infrastructure::jsonl_log::now_ms(), delegations_since(project, app.conversation.as_deref()?, team.began_ms), width, style)
}

/// [`team_done_text`] from the team's `attempts`, oldest first; `None` when there were none.
fn team_done(app: &App, team: TeamSpan, now_ms: u64, attempts: Vec<kael_orchestration::infrastructure::delegation_log::Delegation>, width: usize, style: crate::render::Style) -> Option<String> {
    use crate::views::agent_orch::team_done::{team_done_view, DoneRow, TeamDone};
    if attempts.is_empty() {
        return None;
    }
    let turn = app.last_turn.as_ref()?;
    let planner = if turn.model.is_empty() { turn.provider.clone() } else { turn.model.clone() };
    let mut rows = vec![DoneRow { part: "plan".into(), who: planner, ms: team.plan_ms, retry: false, failed: false }];
    rows.extend(attempts.into_iter().map(|d| DoneRow {
        part: d.part.filter(|p| !p.is_empty()).unwrap_or_else(|| "a part".into()),
        who: format!("{} {}", d.worker_id.as_deref().map(crate::app::screen_state::short_worker_id).unwrap_or_default(), d.provider).trim().to_string(),
        ms: d.wall_ms,
        retry: d.attempt.unwrap_or(1) > 1,
        failed: !d.ok,
    }));
    Some(team_done_view(&TeamDone { rows, elapsed_ms: now_ms.saturating_sub(team.began_ms), files: turn.files_changed.filter(|_| !team.more_rounds) }, width, style))
}

/// The footer's routing word: the pin, `by tier`, or `auto`.
pub(super) fn route_label(repl: &Repl) -> String {
    views::prompt::prompt_label(repl.engine.pin(), repl.engine.enabled()).unwrap_or_else(|| "auto".to_string())
}
