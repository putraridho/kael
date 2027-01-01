//! The plan checklist and the approve-plan card.

use kael_shared::domain::kbd::cap;
use crate::render::look::{caps, keys, titled, Line, Look};
use crate::render::{display_width, Style};
use crate::views::agent_render::{body_width, clamp_width, fit, plural, under_gutter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Pending,
    Running,
    Done,
    Failed,
    Skipped,
}

impl StepState {
    fn glyph(self) -> &'static str {
        match self {
            Self::Pending => "○",
            Self::Running => "▶",
            Self::Done => "✓",
            Self::Failed => "✗",
            Self::Skipped => "−",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanStep {
    pub title: String,
    /// Indexes of the steps this one waits for.
    pub after: Vec<usize>,
    pub state: StepState,
}

impl PlanStep {
    pub fn new(title: &str, after: &[usize], state: StepState) -> Self {
        Self { title: title.into(), after: after.to_vec(), state }
    }
}

/// The wave each step runs in: 0 with no dependencies, else one past its latest
/// dependency. Steps in one wave run in parallel. A dependency on a later or unknown step
/// is ignored, so a malformed plan still renders.
pub fn waves(steps: &[PlanStep]) -> Vec<usize> {
    let mut wave = vec![0usize; steps.len()];
    for i in 0..steps.len() {
        wave[i] = steps[i].after.iter().filter(|&&d| d < i).map(|&d| wave[d] + 1).max().unwrap_or(0);
    }
    wave
}

/// The steps grouped by wave, one row each: `▶ 2  lexer`, then `after 1, 2` in faint.
/// Settled steps are secondary, the running one strong, a failed one alert.
fn step_rows(steps: &[PlanStep], room: usize, lk: &Look) -> Vec<String> {
    let wave = waves(steps);
    let last = wave.iter().copied().max().unwrap_or(0);
    let mut out = Vec::new();
    for w in 0..=last {
        let in_wave: Vec<usize> = (0..steps.len()).filter(|&i| wave[i] == w).collect();
        if in_wave.len() > 1 {
            out.push(lk.faint(&format!("  in parallel · {}", in_wave.len())));
        }
        for i in in_wave {
            let s = &steps[i];
            let deps = if s.after.is_empty() { String::new() } else { format!("after {}", s.after.iter().map(|d| (d + 1).to_string()).collect::<Vec<_>>().join(", ")) };
            let skipped = if s.state == StepState::Skipped { "skipped" } else { "" };
            let tail = [deps.as_str(), skipped].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(" · ");
            let lead = format!("{} {:<2} ", s.state.glyph(), i + 1);
            let title = fit(&s.title, room.saturating_sub(display_width(&lead) + if tail.is_empty() { 0 } else { display_width(&tail) + 3 }));
            let head = format!("{lead}{title}");
            let head = match s.state {
                StepState::Done | StepState::Skipped => lk.secondary(&head),
                StepState::Failed => lk.alert(&head),
                StepState::Running => lk.strong(&head),
                StepState::Pending => lk.ink(&head),
            };
            out.push(if tail.is_empty() { head } else { format!("{head}   {}", lk.faint(&tail)) });
        }
    }
    out
}

/// The plan as a checklist grouped by wave under a `PLAN ──── 1 of 3 done` rule; collapses
/// to one line once every step is settled and `collapse_when_done` is set.
pub fn plan_view(steps: &[PlanStep], collapse_when_done: bool, width: usize, style: Style) -> String {
    let width = clamp_width(width);
    let lk = Look::new(style);
    let room = body_width(width);
    let settled = |s: &PlanStep| matches!(s.state, StepState::Done | StepState::Skipped);
    let done = steps.iter().filter(|s| settled(s)).count();
    if collapse_when_done && !steps.is_empty() && done == steps.len() {
        return under_gutter(&[lk.faint(&format!("✓ plan · {} done", plural(steps.len(), "step", "steps")))], width, &lk);
    }
    let mut out = vec![titled(&lk.faint(&caps("plan")), &lk.faint(&format!("{done} of {} done", steps.len())), Line::SECTION, room, &lk)];
    out.extend(step_rows(steps, room, &lk));
    under_gutter(&out, width, &lk)
}

/// The card that asks before the planner delegates: the plan under an amber `PLAN` rule
/// (the person decides), then the choices as keycaps.
pub fn approve_plan_card(steps: &[PlanStep], width: usize, style: Style) -> String {
    let width = clamp_width(width);
    let lk = Look::new(style);
    let room = body_width(width);
    let mut out = vec![titled(&lk.decide(&caps("plan")), &lk.faint(&plural(steps.len(), "part", "parts")), Line::SECTION, room, &lk)];
    out.extend(step_rows(steps, room, &lk));
    out.push(String::new());
    out.push(format!("{} {}", lk.decide("◆ waiting for you"), lk.faint("· approve this plan before workers start")));
    out.push(keys(&[(cap::ENTER, "start team"), ("e", "edit plan"), ("x", "skip a step"), (cap::ESC, "cancel")], room, &lk));
    under_gutter(&out, width, &lk)
}
