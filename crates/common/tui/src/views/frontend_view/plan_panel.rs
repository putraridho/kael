//! The plan beside the chat, as rows above the box: its title and count, a row per step, and
//! how to start the build. On a low screen, or while a card asks something, one row says where
//! the plan is.

use kael_shared::domain::kbd::{cap, word};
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
        let keys = inside_keys(app, w, panel.plan.steps.len() > most, th);
        if !keys.is_empty() {
            rows.push(format!("  {keys}"));
        }
    } else {
        gone_rows(app, w, &lk, &mut rows);
        if panel.is_open() {
            if app.working.is_some() {
                if app.plan_auto {
                    let stop = th.keys(&[(cap::ALT_G, "stop")], w.saturating_sub(18));
                    let line = if stop.is_empty() {
                        format!("  {}", lk.decide("auto-building"))
                    } else {
                        format!("  {} · {stop}", lk.decide("auto-building"))
                    };
                    rows.push(truncate_to_width(&line, w));
                }
            } else {
                if app.plan_auto {
                    rows.push(truncate_to_width(&format!("  {}", lk.decide("auto-building")), w));
                }
                let auto_label = if app.plan_auto { "stop auto" } else { "keep going" };
                let keys = th.keys(&[(cap::CTRL_G, &build_words(app)), (cap::ALT_G, auto_label), (cap::CTRL_O, "change it")], w.saturating_sub(2));
                if !keys.is_empty() {
                    rows.push(format!("  {keys}"));
                }
            }
        }
    }
    (rows, cursor)
}

fn head(app: &App, w: usize, lk: &Look) -> String {
    let tally = app.plan_panel.plan.tally();
    let room = w.saturating_sub(display_width(&tally) + 14);
    let title = match app.plan_panel.plan.title.as_str() {
        "" => lk.faint("PLAN"),
        title => format!("{}  {}", lk.faint("PLAN"), lk.ink(&truncate_to_width(title, room))),
    };
    truncate_to_width(&format!("  {}", titled(&title, &lk.faint(&tally), Line::SECTION, w.saturating_sub(2), lk)), w)
}

fn one_row(app: &App, w: usize, lk: &Look) -> String {
    let plan = &app.plan_panel.plan;
    let what = match plan.current() {
        Some(step) => format!("{} {}", mark(step, lk), lk.secondary(&step.text)),
        None => format!("{} {}", lk.faint("✓"), lk.secondary(&plan.title)),
    };
    truncate_to_width(&format!("  {}  {}  {what}", lk.faint("PLAN"), lk.faint(&plan.tally())), w)
}

/// What starting the build does now.
fn build_words(app: &App) -> String {
    let plan = &app.plan_panel.plan;
    let begun = plan.steps.iter().any(|s| s.state != StepState::Todo);
    let to = app.plan_panel.build_mode(app.mode);
    if to == app.mode {
        if begun { "go on building" } else { "start building" }.to_string()
    } else {
        let start = if begun { "go on" } else { "build" };
        format!("{start} in {}", to.name())
    }
}

fn inside_keys(app: &App, w: usize, scrollable: bool, th: &Theme) -> String {
    if app.plan_panel.typing().is_some() {
        return th.keys(&[(cap::ENTER, "save"), (cap::ESC, "cancel")], w.saturating_sub(2));
    }
    let mut keys: Vec<(&str, &str)> = Vec::with_capacity(9);
    if scrollable {
        keys.push((cap::UP_DOWN, "scroll"));
    }
    keys.extend_from_slice(&[("e", "edit"), ("a", "add"), ("d", "remove"), (cap::SPACE, "done"), ("s", "skip"), ("J/K", "move"), (cap::CTRL_G, "build"), (cap::ESC, "back")]);
    th.keys(&keys, w.saturating_sub(2))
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
    let inside = panel.selected().is_some();
    let first = if let Some(id) = panel.selected() {
        let at = all.iter().position(|s| s.id == id).unwrap_or(0);
        at.saturating_sub(most / 2).min(all.len().saturating_sub(most))
    } else if all.len() <= most {
        0
    } else if let Some(unsettled) = all.iter().position(|s| !s.state.settled()) {
        unsettled.saturating_sub(1)
    } else {
        all.len().saturating_sub(most)
    };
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
    let with_hint = format!("… {rest} · {ctrl_o} to scroll", ctrl_o = word::CTRL_O);
    let overflow = if !inside && display_width(&with_hint) + 4 <= w { with_hint } else { format!("… {rest}") };
    rows.push(truncate_to_width(&format!("    {}", lk.faint(&overflow)), w));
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
