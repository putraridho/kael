//! The `/agents` panel and the footer cue.

use super::{struck, WorkerInfo, WorkerState};
use crate::render::look::{section, Look, Role};
use crate::render::{display_width, human_count, human_duration, strip_ansi, truncate_to_width, Style};
use crate::views::agent_render::{clamp_width, fit, plural, usd};

/// Below this width the panel is one short line per worker.
const NARROW: usize = 70;

fn sorted(workers: &[WorkerInfo]) -> Vec<&WorkerInfo> {
    let mut v: Vec<&WorkerInfo> = workers.iter().collect();
    v.sort_by(|a, b| a.state.cmp(&b.state).then_with(|| a.id.cmp(&b.id)));
    v
}

/// The `/agents` panel: an `AGENTS ──── 1 OF 3 DONE` rule, then every worker, needing-you
/// first, each led by its mark (`◆ ▶ ○ ✗ ■ ✓`).
pub fn agents_panel(workers: &[WorkerInfo], width: usize, style: Style) -> String {
    let width = clamp_width(width);
    let lk = Look::new(style);
    if workers.is_empty() {
        let none = "No workers yet. Workers appear here when a planner hands pieces off (/orchestrate on).";
        return crate::render::wrap_to_width(none, width - 2).iter().map(|l| format!("  {}", lk.faint(l))).collect::<Vec<_>>().join("\n");
    }
    let done = workers.iter().filter(|w| w.state == WorkerState::Done).count();
    let mut out = vec![section("agents", &format!("{done} of {} done", workers.len()), width, &lk)];
    for w in sorted(workers) {
        if width < NARROW {
            out.push(narrow_row(w, width, &lk));
        } else {
            out.extend(wide_rows(w, width, &lk));
        }
    }
    out.join("\n")
}

fn narrow_row(w: &WorkerInfo, width: usize, lk: &Look) -> String {
    let who = w.who(lk);
    let lead = format!("  {} {} {} ", w.state.glyph(), w.id, strip_ansi(&who));
    let room = width.saturating_sub(display_width(&lead));
    truncate_to_width(&format!("  {} {} {} {}", w.state.paint(lk, w.state.glyph()), lk.ink(&w.id), who, lk.faint(&fit(&w.task, room))), width)
}

/// `▶ w1  codex gpt-x  running  14s · 1.2K tok  write the parser tests`, and under a live
/// worker with a last action `└ editing src/parser.rs`. A failed worker's lead is struck.
fn wide_rows(w: &WorkerInfo, width: usize, lk: &Look) -> Vec<String> {
    let indent = "  ".repeat(w.depth + 1);
    let mut parts = vec![human_duration(w.elapsed_ms)];
    if w.tokens > 0 {
        parts.push(format!("{} tok", human_count(w.tokens)));
    }
    if let Some(c) = w.cost_usd {
        parts.push(usd(c));
    }
    if !w.files.is_empty() {
        parts.push(plural(w.files.len(), "file", "files"));
    }
    let retry = w.retry();
    if !retry.is_empty() {
        parts.push(retry);
    }
    let meta = parts.join(" · ");
    let who = w.who(lk);
    let word = format!("{:<9}", w.state.word());
    let fixed = display_width(&indent) + 2 + display_width(&w.id) + 2 + display_width(&strip_ansi(&who)) + 2 + display_width(&word) + 1 + display_width(&meta) + 2;
    let task = fit(&w.task, width.saturating_sub(fixed));
    let lead = format!("{} {}", w.state.glyph(), w.id);
    let lead = if w.state == WorkerState::Failed { struck(lk, Role::Alert, &lead) } else { w.state.paint(lk, &lead) };
    let row = format!("{indent}{lead}  {who}  {} {}  {}", w.state.paint(lk, &word), lk.faint(&meta), lk.secondary(&task));
    let mut out = vec![truncate_to_width(&row, width)];
    if let Some(a) = w.last_action.as_deref().filter(|_| w.state.live()) {
        let pad = format!("{indent}  └ ");
        out.push(format!("{pad}{}", lk.faint(&fit(a, width.saturating_sub(display_width(&pad))))));
    }
    out
}

/// The quiet footer cue: `4 workers · 2 running`; nothing when no worker exists.
pub fn workers_footer(workers: &[WorkerInfo]) -> Option<String> {
    if workers.is_empty() {
        return None;
    }
    let count = |st: WorkerState| workers.iter().filter(|w| w.state == st).count();
    let mut s = plural(workers.len(), "worker", "workers");
    for (st, label) in [(WorkerState::Running, "running"), (WorkerState::WaitingApproval, "waiting"), (WorkerState::Failed, "failed")] {
        if count(st) > 0 {
            s.push_str(&format!(" · {} {label}", count(st)));
        }
    }
    Some(s)
}
