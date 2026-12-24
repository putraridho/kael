//! The Gantt timeline of the workers.

use crate::render::look::{section, Look};
use crate::render::{display_width, human_duration, truncate_to_width, Style};
use crate::views::agent_render::clamp_width;

/// One worker's time on the timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    /// The stretch inside the span spent waiting for an approval.
    pub waited: Option<(u64, u64)>,
}

/// Gantt lanes under a `TIMELINE ──── 0 … 20S` rule: `█` working in ink, `░` waiting for
/// approval in amber, blank idle; the worker that ends last is the critical path.
pub fn timeline(spans: &[Span], width: usize, style: Style) -> String {
    let width = clamp_width(width);
    let lk = Look::new(style);
    let Some(total) = spans.iter().map(|s| s.end_ms).max().filter(|t| *t > 0) else {
        return truncate_to_width(&format!("  {}", lk.faint("No timeline yet: no worker has run.")), width);
    };
    let label_w = spans.iter().map(|s| display_width(&s.id)).max().unwrap_or(0);
    let cells = width.saturating_sub(label_w + 28).clamp(8, 60);
    let cell_of = |ms: u64| ((ms as u128 * cells as u128) / total as u128) as usize;
    let mut out = vec![section("timeline", &format!("0 … {} · █ working  ░ waiting", human_duration(total)), width, &lk)];
    for s in spans {
        let from = cell_of(s.start_ms).min(cells - 1);
        let to = cell_of(s.end_ms).clamp(from + 1, cells);
        let lane: String = (0..cells)
            .map(|c| {
                let waiting = s.waited.is_some_and(|(ws, we)| c >= cell_of(ws) && c < cell_of(we).max(cell_of(ws) + 1));
                match (c >= from && c < to, waiting) {
                    (false, _) => " ".to_string(),
                    (true, true) => lk.decide("░"),
                    (true, false) => lk.ink("█"),
                }
            })
            .collect();
        let tag = if s.end_ms == total { format!("  {}", lk.secondary("◀ critical path")) } else { String::new() };
        let bar = lk.rule_ink("│");
        let row = format!("  {} {bar}{lane}{bar} {}{tag}", lk.faint(&format!("{:<label_w$}", s.id)), lk.secondary(&human_duration(s.end_ms.saturating_sub(s.start_ms))));
        out.push(truncate_to_width(&row, width));
    }
    out.join("\n")
}
