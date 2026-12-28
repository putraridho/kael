//! The audit log and the usage history built from it: one typed JSON line per thing
//! `kael` did that is worth answering for later (a turn, an export, a profile change),
//! appended to `audit.jsonl` in the state folder (the file side is `turn::infrastructure::audit`).
//!
//! The log keeps only a short, redacted preview of each prompt (see [`crate::domain::redact`]), never
//! an answer, so it can be shared with a team lead or an auditor. Reading skips lines it does
//! not understand, so a newer version's entries never break an older one.

use std::collections::BTreeMap;

use crate::domain::acceptance::Quality;
use crate::domain::redact::redact;
use crate::domain::route_note::RouteNote;
use crate::domain::utc::utc_stamp;
use crate::domain::token_usage::Measurement;
use crate::domain::trial::TrialFacts;

/// How much of a prompt the log keeps, in characters.
pub const PREVIEW_CHARS: usize = 120;

/// How much of the reason a turn did not answer is kept.
pub const REASON_CHARS: usize = 300;

/// How a turn ended, as written in the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Answered,
    NoRoute,
    Failed,
    Cancelled,
}

/// Which front end ran a turn, as written in the log: the trial compares them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Surface {
    /// The terminal agent, `kael`. Every line written before this field existed came from it.
    #[default]
    Tui,
    /// `kael-acp`, inside an editor.
    Acp,
    /// `kael party`: a turn the daemon ran for a party task.
    Party,
}

/// What the project's tests said about a turn's changes, when they were run and decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Passed,
    Failed,
}

/// What happened. Nearly every entry is a turn, so the turn's size beside the two small
/// variants costs nothing worth a box.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum Event {
    Turn {
        model: String,
        outcome: Outcome,
        measurement: Measurement,
        elapsed_ms: u64,
        in_tokens: u64,
        out_tokens: u64,
        prompt: String,
        /// The cached share of `in_tokens`. Older lines and providers that do not say: 0.
        cached_tokens: u64,
        /// The size of the turn's last request, when the CLI reports it: 0 when it does not.
        context_tokens: u64,
        /// Tool calls of the attempt that ended the turn. Older lines: 0.
        tool_calls: u32,
        /// The tests' verdict on the turn's changes; `None` when they were not run or did not decide. Older lines: `None`.
        verdict: Option<Verdict>,
        /// Acceptance, rework, retries and spend of the turn. Older lines: the empty default.
        quality: Quality,
        /// Why a failed or no-route turn ended that way (what the user was told), redacted and
        /// cut to [`REASON_CHARS`]. `None` for other turns, and in older lines.
        why: Option<String>,
        /// The front end that ran the turn. Older lines: the terminal agent.
        surface: Surface,
        /// The routing trial's facts about the turn (see [`crate::domain::trial`]). Older lines: empty.
        trial: TrialFacts,
        /// Why the turn's last attempt went to its model and the quota it was decided against
        /// (see [`crate::domain::route_note`]). `None` when no model was started, and in older lines.
        route: Option<RouteNote>,
    },
    Export { path: String },
    Profile { name: String },
}

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub ts_ms: u64,
    pub project: String,
    pub event: Event,
}

/// The first line of a prompt, redacted and cut to [`PREVIEW_CHARS`].
pub fn preview(prompt: &str) -> String {
    cut(redact(prompt.lines().next().unwrap_or("").trim()), PREVIEW_CHARS)
}

/// `text` when it fits in `max` characters, else its first `max` and an ellipsis.
fn cut(text: String, max: usize) -> String {
    if text.chars().count() <= max {
        return text;
    }
    let kept: String = text.chars().take(max).collect();
    format!("{kept}…")
}

/// A turn's failure or no-route message for the log: redacted, on one line, cut to
/// [`REASON_CHARS`].
pub fn reason(message: &str) -> String {
    cut(redact(message).split_whitespace().collect::<Vec<_>>().join(" "), REASON_CHARS)
}

/// Tokens and turns of one UTC day.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Day {
    pub day: String,
    pub turns: u64,
    pub failed: u64,
    pub in_tokens: u64,
    pub out_tokens: u64,
    pub by_model: BTreeMap<String, u64>,
}

/// The turns grouped by UTC day, newest day first.
pub fn history(entries: &[Entry]) -> Vec<Day> {
    let mut days: BTreeMap<String, Day> = BTreeMap::new();
    for e in entries {
        let Event::Turn { model, outcome, in_tokens, out_tokens, .. } = &e.event else { continue };
        let day = utc_stamp(e.ts_ms).0[..10].to_string();
        let d = days.entry(day.clone()).or_insert_with(|| Day { day, ..Day::default() });
        d.turns += 1;
        d.failed += u64::from(matches!(outcome, Outcome::Failed | Outcome::NoRoute));
        d.in_tokens += in_tokens;
        d.out_tokens += out_tokens;
        if !model.is_empty() {
            *d.by_model.entry(model.clone()).or_default() += 1;
        }
    }
    days.into_values().rev().collect()
}

fn describe(e: &Entry) -> String {
    let when = utc_stamp(e.ts_ms).0;
    match &e.event {
        Event::Turn { model, outcome, elapsed_ms, prompt, route, .. } => {
            let who = if model.is_empty() { "-" } else { model.as_str() };
            let rule = route.as_ref().map(|r| format!(" · {}", r.rule.replace('_', " "))).unwrap_or_default();
            format!("{when}  turn    {outcome:?} · {who} · {:.1}s{rule}  {prompt}", *elapsed_ms as f64 / 1000.0)
        }
        Event::Export { path } => format!("{when}  export  {path}"),
        Event::Profile { name } => format!("{when}  profile {name}"),
    }
}

/// `/audit [n]`: the newest `n` entries, oldest of them first.
pub fn audit_text(entries: &[Entry], n: usize) -> String {
    if entries.is_empty() {
        return "  The audit log is empty: nothing has been recorded yet.".to_string();
    }
    let shown = &entries[entries.len().saturating_sub(n)..];
    let mut lines = vec![format!("  Audit log: the last {} of {} entries", shown.len(), entries.len())];
    lines.extend(shown.iter().map(|e| format!("  {}", describe(e))));
    lines.join("\n")
}

/// `/history`: turns and tokens per day.
pub fn history_text(days: &[Day]) -> String {
    if days.is_empty() {
        return "  No usage history yet: no turn has been recorded.".to_string();
    }
    let mut lines = vec!["  Usage history (UTC days, newest first)".to_string()];
    for d in days {
        let models: Vec<String> = d.by_model.iter().map(|(m, n)| format!("{m} x{n}")).collect();
        lines.push(format!("  {}  {} turns ({} failed)  {} in / {} out tokens  {}", d.day, d.turns, d.failed, d.in_tokens, d.out_tokens, models.join(", ")));
    }
    lines.join("\n")
}
