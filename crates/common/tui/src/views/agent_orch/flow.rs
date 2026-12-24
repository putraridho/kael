//! The flow diagram of a whole turn and its Markdown export.

use crate::render::look::{caps, titled, Line, Look};
use crate::render::{display_width, Style};
use crate::views::agent_render::{body_width, clamp_width, clean, fit, under_gutter};
use crate::views::agent_workers::{WorkerInfo, WorkerState};

/// The whole turn as a team strip under a `TEAM ──── 1 of 2 merged back` rule: the planner
/// first, one row per worker (mark, id, provider and model, state word, task), then where
/// the work goes next.
pub fn flow_diagram(planner: &str, workers: &[WorkerInfo], width: usize, style: Style) -> String {
    let width = clamp_width(width);
    let lk = Look::new(style);
    let room = body_width(width);
    let done = workers.iter().filter(|w| w.state == WorkerState::Done).count();
    let mut out = vec![titled(&lk.faint(&caps("team")), &lk.faint(&format!("{done} of {} merged back", workers.len())), Line::SECTION, room, &lk)];
    out.push(format!("{} {}", lk.ink("● planner"), lk.secondary(&fit(planner, room.saturating_sub(10)))));
    if workers.is_empty() {
        out.push(lk.faint("  no workers yet"));
    }
    let id_w = workers.iter().map(|w| display_width(&clean(&w.id))).max().unwrap_or(0);
    let who_w = workers.iter().map(|w| display_width(&clean(&format!("{} {}", w.provider, w.model)))).max().unwrap_or(0).min(room / 3);
    for w in workers {
        let who = fit(&format!("{} {}", w.provider, w.model), who_w);
        let head = format!("{} {}  {}  {:<9}", w.state.glyph(), pad(&fit(&w.id, id_w), id_w), pad(&who, who_w), w.state.word());
        let room_left = room.saturating_sub(display_width(&head) + 2);
        let task = if room_left > 3 { format!("  {}", lk.faint(&fit(&w.task, room_left))) } else { String::new() };
        let head = match w.state {
            WorkerState::Running => lk.ink(&head),
            WorkerState::Failed => lk.alert(&head),
            WorkerState::WaitingApproval => lk.decide(&head),
            _ => lk.secondary(&head),
        };
        out.push(format!("{head}{task}"));
    }
    out.push(lk.faint("  then merge → review → report"));
    under_gutter(&out, width, &lk)
}

/// `s` padded with spaces to `w` columns.
use crate::render::width::pad_to_width as pad;

/// The diagram as a Markdown section, for export.
pub fn flow_markdown(planner: &str, workers: &[WorkerInfo]) -> String {
    format!("## Orchestration\n\n```text\n{}\n```\n", flow_diagram(planner, workers, 100, Style::off()))
}
