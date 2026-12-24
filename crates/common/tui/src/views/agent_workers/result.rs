//! The card shown when a worker finishes.

use super::{WorkerInfo, WorkerState};
use crate::render::look::{keys, Look};
use crate::render::{human_count, human_duration, truncate_to_width, Style};
use crate::views::agent_render::{clamp_width, fit, usd};

/// What a finished worker leaves for the result card.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultFacts {
    pub worker: WorkerInfo,
    pub summary: String,
    pub tests: Option<String>,
    /// Why it failed, when it did.
    pub error: Option<String>,
}

/// The card shown when a worker finishes: `✓ done  w1  codex gpt-x  14s`, the summary, a
/// failure's reason in alert, files, tests and cost under faint labels, and the actions as
/// keycaps.
pub fn result_card(r: &ResultFacts, width: usize, style: Style) -> String {
    let width = clamp_width(width);
    let w = &r.worker;
    let lk = Look::new(style);
    let retry = w.retry();
    let mut head = format!(
        "  {}  {}  {}  {}",
        w.state.paint(&lk, &format!("{} {}", w.state.glyph(), w.state.word())),
        lk.strong(&w.id),
        w.who(&lk),
        lk.faint(&human_duration(w.elapsed_ms))
    );
    if !retry.is_empty() {
        head.push_str(&format!("  {}", lk.faint(&retry)));
    }
    let mut out = vec![truncate_to_width(&head, width)];
    let pad = "    ";
    let room = width.saturating_sub(pad.len());
    let labelled = |label: &str, value: &str| format!("{pad}{} {}", lk.faint(label), fit(value, room.saturating_sub(label.len() + 1)));
    if !r.summary.is_empty() {
        out.push(format!("{pad}{}", lk.ink(&fit(&r.summary, room))));
    }
    if let Some(e) = &r.error {
        out.push(format!("{pad}{}", lk.alert(&fit(&format!("reason: {e}"), room))));
    }
    match w.files.len() {
        0 => out.push(format!("{pad}{}", lk.faint("files: none"))),
        n => out.push(labelled(&format!("files ({n}):"), &w.files.join(", "))),
    }
    if let Some(t) = &r.tests {
        out.push(labelled("tests:", t));
    }
    let spend = [(w.tokens > 0).then(|| format!("{} tok", human_count(w.tokens))), w.cost_usd.map(usd)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    if !spend.is_empty() {
        out.push(labelled("cost:", &spend));
    }
    if w.state == WorkerState::Done {
        out.push(format!("{pad}{}", keys(&[("r", "review"), ("a", "accept"), ("d", "discard")], room, &lk)));
    } else {
        out.push(format!("{pad}{}", keys(&[("t", "retry"), ("d", "discard")], room, &lk)));
        out.push(format!("{pad}{}", lk.faint(&fit(&format!("next: read the reason, then retry {} or do the piece yourself", w.id), room))));
    }
    out.join("\n")
}
