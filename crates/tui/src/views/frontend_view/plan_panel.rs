//! The plan beside the chat, as rows above the box: its title and count, a row per step, and
//! how to start the build. On a low screen, or while a card asks something, one row says where
//! the plan is.

use kael_session::domain::work_plan::{PlanStep, StepState};

use super::theme::Theme;
use crate::app::screen_state::App;
use crate::plan_command::glyph;
use crate::render::look::{titled, Line, Look, Role};
use crate::render::text::short_worker_id;
use crate::render::{display_width, truncate_to_width, wrap_to_width};

/// The most steps shown at once; the rest are counted.
const MOST_ROWS: usize = 8;
/// A screen with fewer rows than this gets the plan in one row.
const ROOM_FOR_STEPS: usize = 16;
/// Columns in front of a step's text: `▸ ● 12  `.
const BEFORE_TEXT: usize = 8;

/// The rows, and where the cursor is in them while a step is typed. Nothing without a plan.
pub(super) fn plan_rows(app: &App, w: usize, budget: usize, th: &Theme) -> (Vec<String>, Option<(usize, usize)>) {
    let panel = &app.plan_panel;
    let inside = panel.selected().is_some();
    if panel.plan.is_empty() && !inside {
        return (Vec::new(), None);
    }
    let lk = th.look();
    let all_done = panel.plan.count(StepState::Done) == panel.plan.steps.len() && app.working.is_none();
    if !inside && (all_done || budget < ROOM_FOR_STEPS || app.question_up() || app.confirm.is_some() || app.menu.is_some()) {
        return (vec![one_row(app, w, &lk)], None);
    }
    let mut rows = vec![head(app, w, &lk)];
    let most = if inside { MOST_ROWS.max(budget / 2).min(20) } else { MOST_ROWS }.min(budget / 3).max(3);
    let cursor = steps(app, w, most, &lk, &mut rows);
    if inside {
        rows.push(format!("  {}", inside_keys(app, w, th)));
    } else {
        gone_rows(app, w, &lk, &mut rows);
        if app.working.is_none() && panel.is_open() {
            rows.push(format!("  {}", th.keys(&[("Ctrl+G", &build_words(app)), ("Ctrl+O", "change it")], w.saturating_sub(2))));
        }
    }
    (rows, cursor)
}

fn title(app: &App) -> &str {
    Some(app.plan_panel.plan.title.as_str()).filter(|t| !t.is_empty()).unwrap_or("what to do")
}

fn head(app: &App, w: usize, lk: &Look) -> String {
    let tally = app.plan_panel.plan.tally();
    let room = w.saturating_sub(display_width(&tally) + 14);
    let title = format!("{}  {}", lk.faint("PLAN"), lk.ink(&truncate_to_width(title(app), room)));
    truncate_to_width(&format!("  {}", titled(&title, &lk.faint(&tally), Line::SECTION, w.saturating_sub(2), lk)), w)
}

fn one_row(app: &App, w: usize, lk: &Look) -> String {
    let plan = &app.plan_panel.plan;
    let what = match plan.current() {
        Some(step) => format!("{} {}", mark(step, lk), lk.secondary(&step.text)),
        None => format!("{} {}", lk.faint("✓"), lk.secondary(title(app))),
    };
    truncate_to_width(&format!("  {}  {}  {what}", lk.faint("PLAN"), lk.faint(&plan.tally())), w)
}

/// What starting the build does now.
fn build_words(app: &App) -> String {
    let plan = &app.plan_panel.plan;
    let begun = plan.steps.iter().any(|s| s.state != StepState::Todo);
    let start = if begun { "go on building" } else { "start building" };
    let to = app.plan_panel.build_mode(app.mode);
    if to == app.mode { start.to_string() } else { format!("{start} in {} mode", to.name()) }
}

fn inside_keys(app: &App, w: usize, th: &Theme) -> String {
    let keys: &[(&str, &str)] = if app.plan_panel.typing().is_some() {
        &[("Enter", "save"), ("Esc", "cancel")]
    } else {
        &[("e", "edit"), ("a", "add"), ("d", "remove"), ("space", "done"), ("s", "skip"), ("J/K", "move"), ("Ctrl+G", "build"), ("Esc", "back")]
    };
    th.keys(keys, w.saturating_sub(2))
}

fn mark(step: &PlanStep, lk: &Look) -> String {
    let role = match step.state {
        StepState::Doing => Role::Ink,
        StepState::Todo => Role::Secondary,
        StepState::Failed => Role::Alert,
        StepState::Done | StepState::Skipped => Role::Faint,
    };
    lk.paint(role, glyph(step.state))
}

/// The steps from `first` that fit in `most` rows around the one that matters, a line that
/// counts the others, and the line being typed. Returns the cursor's place.
fn steps(app: &App, w: usize, most: usize, lk: &Look, rows: &mut Vec<String>) -> Option<(usize, usize)> {
    let panel = &app.plan_panel;
    let all = &panel.plan.steps;
    let wanted = panel.selected().or(panel.plan.current().map(|s| s.id));
    let at = wanted.and_then(|id| all.iter().position(|s| s.id == id)).unwrap_or(0);
    let first = at.saturating_sub(most / 2).min(all.len().saturating_sub(most));
    let last = (first + most).min(all.len());
    let news = panel.news();
    let mut cursor = None;
    for (i, step) in all.iter().enumerate().take(last).skip(first) {
        let selected = panel.selected() == Some(step.id);
        if let Some(typing) = panel.typing().filter(|t| t.step == Some(step.id)) {
            cursor = typed(&format!("▸ {} {:>2}  ", mark(step, lk), i + 1), &typing.editor, w, lk, rows);
            continue;
        }
        let new = if news.added.contains(&step.id) { "new" } else if news.edited.contains(&step.id) { "changed" } else { "" };
        let tail = Some(work_on(app, step)).filter(|t| !t.is_empty()).unwrap_or_else(|| new.to_string());
        rows.extend(step_rows(step, i + 1, selected, &tail, w, lk));
        if let Some(typing) = panel.typing().filter(|t| t.step.is_none() && selected) {
            cursor = typed(&format!("▸ {} {:>2}  ", lk.faint("+"), ""), &typing.editor, w, lk, rows);
        }
    }
    if let Some(typing) = panel.typing().filter(|_| all.is_empty()) {
        cursor = typed(&format!("▸ {}  1  ", lk.faint("+")), &typing.editor, w, lk, rows);
    }
    let (above, below) = (first, all.len() - last);
    let rest = match (above, below) {
        (0, 0) => return cursor,
        (n, 0) => format!("{n} more above"),
        (0, n) => format!("{n} more"),
        (a, b) => format!("{a} more above, {b} below"),
    };
    rows.push(truncate_to_width(&format!("    {}", lk.faint(&format!("… {rest}"))), w));
    cursor
}

/// Who has a step, and where that stands; a step at work that nobody works on says so.
fn work_on(app: &App, step: &PlanStep) -> String {
    let Some(worker) = step.worker.as_ref().filter(|_| matches!(step.state, StepState::Doing | StepState::Done)) else {
        let left = step.state == StepState::Doing && app.working.is_none();
        return if left { "not finished".to_string() } else { String::new() };
    };
    let name = short_worker_id(&worker.id);
    if step.state == StepState::Done {
        return name;
    }
    match app.workers.iter().find(|w| w.id == worker.id) {
        _ if worker.ended => format!("{name} · to merge"),
        Some(chip) if chip.running => name,
        Some(_) => format!("{name} · ended"),
        None => format!("{name} · gone"),
    }
}

/// A step's row; the selected one shows all its text.
fn step_rows(step: &PlanStep, place: usize, selected: bool, tail: &str, w: usize, lk: &Look) -> Vec<String> {
    let tail_w = if tail.is_empty() { 0 } else { display_width(tail) + 3 };
    let text = match (&step.note, step.state) {
        (Some(note), StepState::Failed | StepState::Skipped) => format!("{} · {}: {note}", step.text, step.state.word()),
        (None, StepState::Failed | StepState::Skipped) => format!("{} · {}", step.text, step.state.word()),
        _ => step.text.clone(),
    };
    let room = w.saturating_sub(BEFORE_TEXT + tail_w).max(8);
    let role = match step.state {
        _ if selected => Role::Ink,
        StepState::Doing => Role::Ink,
        StepState::Failed => Role::Alert,
        StepState::Todo => Role::Secondary,
        StepState::Done | StepState::Skipped => Role::Faint,
    };
    let lines = if selected { wrap_to_width(&text, room) } else { vec![truncate_to_width(&text, room)] };
    let pointer = if selected { lk.ink("▸") } else { " ".to_string() };
    lines
        .iter()
        .enumerate()
        .map(|(n, line)| {
            let before = if n == 0 { format!("{pointer} {} {}  ", mark(step, lk), lk.faint(&format!("{place:>2}"))) } else { " ".repeat(BEFORE_TEXT) };
            let after = if n == 0 && !tail.is_empty() { format!("   {}", lk.faint(tail)) } else { String::new() };
            truncate_to_width(&format!("{before}{}{after}", lk.paint(role, line)), w)
        })
        .collect()
}

/// The line being typed, under `before`. Returns the cursor's place.
fn typed(before: &str, editor: &crate::input::editor::Editor, w: usize, lk: &Look, rows: &mut Vec<String>) -> Option<(usize, usize)> {
    let (lines, (row, col)) = editor.layout(w.saturating_sub(BEFORE_TEXT + 1).max(8));
    let top = rows.len();
    for (n, line) in lines.iter().enumerate() {
        let before = if n == 0 { before.to_string() } else { " ".repeat(BEFORE_TEXT) };
        rows.push(truncate_to_width(&format!("{before}{}", lk.ink(line)), w));
    }
    Some((top + row, BEFORE_TEXT + col))
}

/// The steps the agent took out since the person's last message.
fn gone_rows(app: &App, w: usize, lk: &Look, rows: &mut Vec<String>) {
    let gone = app.plan_panel.news().removed;
    if let [first, rest @ ..] = gone.as_slice() {
        let more = if rest.is_empty() { String::new() } else { format!(" and {} more", rest.len()) };
        let text = format!("  removed: {}{more}", truncate_to_width(first, w.saturating_sub(24 + more.len())));
        rows.push(truncate_to_width(&lk.faint(&text), w));
    }
}

#[cfg(test)]
mod tests;
