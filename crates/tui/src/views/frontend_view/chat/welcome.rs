//! The empty chat pane before the first message: a calm title, two lines on what jev does,
//! and a few things to try.

use crate::render::look::{self, Look, GUTTER};
use crate::render::wrap::wrap_to_width;
use crate::render::{truncate_to_width, Style};

const TITLE: &str = "What are we working on?";
const ABOUT: &str = "Each request goes to the model that fits it. Big ones get a planner and a team of cheaper workers.";
/// Things to try: what to type, and a faint note after it (empty for a plain request). The
/// `/resume` row names the folder's last session instead of its note when there is one.
const TRY: [(&str, &str); 3] =
    [("explain how this project is laid out", ""), ("add a test for the case nobody covers", ""), (RESUME, "pick up a saved session")];
const RESUME: &str = "/resume";
/// The widest the welcome's text runs, so it reads as a short block on a wide terminal.
const MAX_TEXT: usize = 60;
/// Blank rows above the title when the pane has them to spare.
const TOP: usize = 2;

/// The welcome's rows, indented to line up with the conversation's text column. `last` is the
/// folder's last saved session (title, age), shown on the `/resume` row: `fix flaky test · 2h ago`.
pub(super) fn welcome_rows(width: usize, last: Option<&(String, String)>, style: Style) -> Vec<String> {
    let lk = Look::new(style);
    let text_w = width.saturating_sub(GUTTER).clamp(1, MAX_TEXT);
    let mut rows = vec![lk.strong(TITLE), String::new()];
    rows.extend(wrap_to_width(ABOUT, text_w).iter().map(|l| lk.secondary(l)));
    rows.push(String::new());
    rows.push(look::section("try", "", text_w, &lk));
    for (what, note) in TRY {
        let last = last.filter(|_| what == RESUME).map(|(title, ago)| format!("{} · {ago}", kael_shared::domain::text::one_line(&crate::render::clean(title))));
        let note = last.as_deref().unwrap_or(note);
        let note = if note.is_empty() { String::new() } else { format!("   {}", lk.faint(note)) };
        rows.push(format!("{} {}{note}", lk.faint("›"), lk.ink(what)));
    }
    let pad = " ".repeat(GUTTER);
    rows.into_iter().map(|r| if r.is_empty() { r } else { truncate_to_width(&format!("{pad}{r}"), width) }).collect()
}

/// `rows` (the pane, its `used` newest rows at the bottom) with the welcome set into its top,
/// when it fits above them with a blank row between; otherwise `rows` as they were.
pub(super) fn over(mut rows: Vec<String>, used: usize, width: usize, last: Option<&(String, String)>, style: Style) -> Vec<String> {
    let block = welcome_rows(width, last, style);
    let free = rows.len().saturating_sub(used);
    if free < block.len() + 1 {
        return rows;
    }
    let top = TOP.min(free - block.len() - 1);
    for (i, row) in block.into_iter().enumerate() {
        rows[top + i] = row;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_resume_row_names_the_last_session_when_there_is_one() {
        let rows = welcome_rows(100, None, Style::off());
        assert!(rows.iter().any(|r| r.trim_start() == "› /resume   pick up a saved session"), "{rows:#?}");
        let last = ("fix flaky watch test".to_string(), "2h ago".to_string());
        let rows = welcome_rows(100, Some(&last), Style::off());
        assert!(rows.iter().any(|r| r.trim_start() == "› /resume   fix flaky watch test · 2h ago"), "{rows:#?}");
    }
}
