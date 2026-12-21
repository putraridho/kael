//! What a panel is told: one JSON object on its stdin with every fact the built-in panel
//! shows, so a panel can show the same things its own way. Version 1; a field is only ever
//! added, and a change that would break a panel gets a new version.

use serde::Serialize;

use crate::app::screen_state::{App, Away, Need, WorkerChip};

/// The snapshot's version.
pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Snapshot {
    pub version: u32,
    /// The panel's columns: a longer line is cut.
    pub width: usize,
    /// The most lines that show; the rest are cut.
    pub height: usize,
    /// When it was taken, Unix ms.
    pub now_ms: u64,
    /// Whether colour shows (it does not under `NO_COLOR`).
    pub color: bool,
    /// How much the agent may do unasked: `ask`, `edit`, `plan` or `auto`.
    pub mode: String,
    pub needs_you: NeedsYou,
    /// The turn that is running, if one is.
    pub turn: Option<TurnNow>,
    /// The last finished turn.
    pub last_turn: Option<LastTurn>,
    /// This conversation's workers, as the TEAM lists them.
    pub workers: Vec<Worker>,
    /// Each subscription's plan window.
    pub plans: Vec<Plan>,
    pub context: Option<Context>,
}

/// What waits on the person: the same as the built-in NEEDS YOU card.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct NeedsYou {
    /// Workers waiting on an answer, the soonest to be refused first.
    pub asks: Vec<Ask>,
    /// Workers that ran on, or finished, while this conversation was not open here.
    pub away: Vec<AwayWorker>,
    /// Files more than one finished worker changed.
    pub shared_files: Vec<SharedFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ask {
    pub worker: String,
    /// The tool (`Bash`) and what it would do (`rm -rf target`).
    pub tool: String,
    pub detail: String,
    /// Seconds until its rules answer no if nobody opens the worker.
    pub refused_in_seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AwayWorker {
    pub worker: String,
    /// `kept_running` or `finished`.
    pub what: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SharedFile {
    pub path: String,
    pub workers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TurnNow {
    /// Who works on it, `claude · sonnet`, or `thinking` before that is known.
    pub label: String,
    /// What it does now (the last tool call).
    pub doing: Option<String>,
    pub seconds: u64,
    /// A question or approval on the screen waits for the person.
    pub waiting_for_you: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LastTurn {
    pub ok: bool,
    pub stopped: bool,
    pub provider: String,
    pub model: String,
    pub seconds: f64,
    pub tokens_in: u64,
    pub tokens_cached: u64,
    pub tokens_out: u64,
    pub files_changed: Option<usize>,
    pub lines_added: Option<u32>,
    pub lines_removed: Option<u32>,
    /// Why the router picked it (`/why` has the whole decision).
    pub why: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Worker {
    /// The short id the person types (`w2`).
    pub id: String,
    /// `starting`, `running`, `done`, `failed` or `stopped`.
    pub state: &'static str,
    pub provider: String,
    pub model: String,
    /// The part of the plan it carries.
    pub part: String,
    /// 2 and up: it took the part over after an earlier worker failed.
    pub attempt: u32,
    pub seconds: u64,
    pub tool_calls: usize,
    pub doing: Option<String>,
    pub failure: Option<String>,
    pub files: Vec<String>,
    pub asks: bool,
    /// `kept_running` or `finished` while the conversation was away.
    pub away: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub provider: String,
    /// Percent of the plan window used.
    pub used_percent: Option<u8>,
    /// The window it is from: `5h`, `week`.
    pub window: Option<String>,
    /// The other window the CLI reported.
    pub other: Option<OtherWindow>,
    /// How long it waits after a limit, when it does.
    pub cooling: Option<String>,
    /// The CLI behind it when its name does not say.
    pub via: Option<String>,
    /// Credit left, for a pay-per-token account.
    pub credit: Option<String>,
    /// The product this plan's allowance is shared with (`ChatGPT` for Codex on Plus, Pro and
    /// Business), so using it moves this meter too.
    pub shared_with: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OtherWindow {
    pub used_percent: u8,
    pub window: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Context {
    pub percent: Option<u8>,
    pub tokens: Option<u64>,
}

fn away_word(a: Away) -> &'static str {
    match a {
        Away::KeptRunning => "kept_running",
        Away::Finished => "finished",
    }
}

fn state_word(w: &WorkerChip) -> &'static str {
    use kael_orchestration::domain::worker_part::WorkerState;
    match w.status() {
        WorkerState::Starting => "starting",
        WorkerState::Running => "running",
        WorkerState::Done => "done",
        WorkerState::Failed => "failed",
        WorkerState::Stopped => "stopped",
    }
}

/// The facts of `app` for a panel `width` by `height`, at `now` (and `now_ms`).
pub fn snapshot(app: &App, width: usize, height: usize, now: std::time::Instant, now_ms: u64, color: bool) -> Snapshot {
    let mut needs_you = NeedsYou::default();
    for need in app.needs_you() {
        match need {
            Need::Asks(w, q) => needs_you.asks.push(Ask { worker: w.short_id(), tool: q.tool.clone(), detail: q.detail.clone(), refused_in_seconds: q.answers_in_ms.map(|ms| ms / 1000) }),
            Need::Away(w, a) => needs_you.away.push(AwayWorker { worker: w.short_id(), what: away_word(a) }),
        }
    }
    needs_you.shared_files = crate::views::team::shared_files(&app.workers).into_iter().map(|c| SharedFile { path: c.path, workers: c.workers }).collect();
    let turn = app.working.as_ref().map(|w| TurnNow {
        label: w.label.clone(),
        doing: w.activity.clone(),
        seconds: now.saturating_duration_since(w.started).as_secs(),
        waiting_for_you: app.waiting_since().is_some(),
    });
    let last_turn = app.last_turn.as_ref().map(|t| LastTurn {
        ok: t.ok,
        stopped: t.cancelled,
        provider: t.provider.clone(),
        model: t.model.clone(),
        seconds: (t.elapsed_ms as f64 / 100.0).round() / 10.0,
        tokens_in: t.in_tokens,
        tokens_cached: t.cached_tokens,
        tokens_out: t.out_tokens,
        files_changed: t.files_changed.map(|f| f.0),
        lines_added: t.files_changed.map(|f| f.1),
        lines_removed: t.files_changed.map(|f| f.2),
        why: app.last_route.as_ref().filter(|r| r.provider == t.provider).map(|r| r.reason.clone()).filter(|r| !r.is_empty()),
    });
    let workers = app
        .workers
        .iter()
        .map(|w| Worker {
            id: w.short_id(),
            state: state_word(w),
            provider: w.provider.clone(),
            model: w.model.clone(),
            part: w.part.title.clone(),
            attempt: w.part.attempt,
            seconds: w.age_ms / 1000,
            tool_calls: w.tools,
            doing: w.activity.clone(),
            failure: w.failure.clone(),
            files: w.files.clone(),
            asks: w.running && w.asks.is_some(),
            away: w.away.map(away_word),
        })
        .collect();
    let plans = app
        .providers
        .iter()
        .map(|p| Plan {
            provider: p.name.clone(),
            used_percent: p.used,
            window: p.window.clone(),
            other: p.other.as_ref().map(|(used, window)| OtherWindow { used_percent: *used, window: window.clone() }),
            cooling: p.cooling.clone(),
            via: p.via.clone(),
            credit: p.credit.clone(),
            shared_with: p.shared,
        })
        .collect();
    let context = (app.context.is_some() || app.context_tokens.is_some()).then_some(Context { percent: app.context, tokens: app.context_tokens });
    Snapshot { version: VERSION, width, height, now_ms, color, mode: app.mode.name().to_string(), needs_you, turn, last_turn, workers, plans, context }
}
