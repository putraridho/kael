//! The nested transcript of a delegate: a worker tree with its steps.

use super::{step_row, WorkerInfo};
use crate::render::look::Look;
use crate::render::{display_width, human_duration, strip_ansi, truncate_to_width, Style};
use crate::views::agent_render::{clamp_width, clean, fit, plural};

/// A worker's recorded steps, for the nested transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    pub worker: WorkerInfo,
    /// One line per tool call, oldest first.
    pub steps: Vec<String>,
    /// The workers this one spawned.
    pub children: Vec<Activity>,
}

/// The `⇉ task` hand-off row with its workers' activity under a faint tree gutter: one
/// summary line per worker (`▶ w1 codex running · 2 steps · 14s`) when collapsed, and its
/// tool calls as `→` rows when `expanded`.
pub fn nested_transcript(task: &str, group: &[Activity], expanded: bool, width: usize, style: Style) -> String {
    let width = clamp_width(width);
    let lk = Look::new(style);
    let mut out = vec![format!("  {} {}", lk.ink("⇉"), lk.ink(&fit(task, width.saturating_sub(4))))];
    for (i, a) in group.iter().enumerate() {
        tree_node(a, "    ", i + 1 == group.len(), expanded, width, &lk, &mut out);
    }
    out.join("\n")
}

fn tree_node(a: &Activity, prefix: &str, last: bool, expanded: bool, width: usize, lk: &Look, out: &mut Vec<String>) {
    let (branch, trunk) = if last { ("└─", "   ") } else { ("├─", "│  ") };
    let w = &a.worker;
    let who = w.who(lk);
    let mut tail = vec![w.state.word().to_string(), plural(a.steps.len(), "step", "steps"), human_duration(w.elapsed_ms)];
    if w.attempt > 1 {
        tail.push(w.retry());
    }
    let room = width.saturating_sub(display_width(prefix) + 2);
    let row = format!("{} {} {} {}", w.state.paint(lk, w.state.glyph()), lk.ink(&w.id), who, w.state.paint(lk, &tail.join(" · ")));
    let row = if display_width(&strip_ansi(&row)) > room { truncate_to_width(&strip_ansi(&row), room) } else { row };
    out.push(format!("{}{}{row}", lk.rule_ink(prefix), lk.faint(branch)));
    let inner = format!("{prefix}{trunk}");
    if expanded {
        for step in &a.steps {
            out.push(format!("{}{}", lk.faint(&inner), step_row(&clean(step), width.saturating_sub(display_width(&inner)), lk)));
        }
    }
    for (i, c) in a.children.iter().enumerate() {
        tree_node(c, &inner, i + 1 == a.children.len(), expanded, width, lk, out);
    }
}
