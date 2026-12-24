//! The live task list: what the agent plans to do, ticking as it goes.

use crate::render::look::{caps, dots, titled, Line, Look, Role};
use crate::render::Style;
use crate::views::agent_render::{bar_cells, body_width, clamp_width, fit, under_gutter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Pending,
    InProgress,
    Done,
}

impl TaskState {
    fn glyph(self) -> &'static str {
        match self {
            Self::Pending => "○",
            Self::InProgress => "●",
            Self::Done => "✓",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub title: String,
    pub state: TaskState,
}

impl Task {
    pub fn new(title: &str, state: TaskState) -> Self {
        Self { title: title.into(), state }
    }
}

/// The list under a `TASKS ──── ●●●○○○○○ 1 of 3` rule. Done items are secondary, the
/// active one strong, pending ones ink; the mark carries the state without colour. Empty
/// list: `None` (nothing to show).
pub fn task_list(tasks: &[Task], width: usize, style: Style) -> Option<String> {
    if tasks.is_empty() {
        return None;
    }
    let width = clamp_width(width);
    let lk = Look::new(style);
    let room = body_width(width);
    let done = tasks.iter().filter(|t| t.state == TaskState::Done).count();
    let progress = format!("{} {}", dots(bar_cells(done, tasks.len(), 8), 8, Role::Ink, &lk), lk.faint(&format!("{done} of {}", tasks.len())));
    let mut out = vec![titled(&lk.faint(&caps("tasks")), &progress, Line::SECTION, room, &lk)];
    for t in tasks {
        let line = format!("{} {}", t.state.glyph(), fit(&t.title, room.saturating_sub(2)));
        out.push(match t.state {
            TaskState::Done => lk.secondary(&line),
            TaskState::InProgress => lk.strong(&line),
            TaskState::Pending => lk.ink(&line),
        });
    }
    Some(under_gutter(&out, width, &lk))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{display_width, strip_ansi};

    #[test]
    fn list_shows_progress_and_a_glyph_per_state() {
        let ts = [Task::new("read code", TaskState::Done), Task::new("write fix", TaskState::InProgress), Task::new("run tests", TaskState::Pending)];
        let t = task_list(&ts, 60, Style::off()).unwrap_or_default();
        let rows: Vec<&str> = t.lines().collect();
        assert!(rows[0].contains("1 of 3"));
        assert!(rows[0].trim_start().starts_with("TASKS ─") && rows[0].ends_with("●●○○○○○○ 1 of 3"), "{t}");
        assert!(rows[1].ends_with("✓ read code") && rows[2].ends_with("● write fix") && rows[3].ends_with("○ run tests"), "{t}");
        assert!(!t.contains('\x1b'));
    }

    #[test]
    fn empty_list_shows_nothing_and_long_titles_fit() {
        assert_eq!(task_list(&[], 60, Style::off()), None);
        let long = Task::new(&"x".repeat(200), TaskState::Pending);
        for l in task_list(std::slice::from_ref(&long), 40, Style::off()).unwrap_or_default().lines() {
            assert!(display_width(l) <= 40);
        }
        let styled = task_list(std::slice::from_ref(&long), 40, Style::on()).unwrap_or_default();
        assert_eq!(strip_ansi(&styled), task_list(&[long], 40, Style::off()).unwrap_or_default());
    }
}
