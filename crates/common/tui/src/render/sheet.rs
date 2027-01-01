//! The one sheet in the jev look: the `/` menu, the setting sheets (`/model`, `/mode`,
//! `/effort`, …) and the card a confirm-then-run command opens with (`/project check`)
//! are all a [`Sheet`].
//!
//! ```text
//! ━━ COMMANDS ───────────────────────── 1/62
//! › /mo
//! ────────────────────────────────────────────
//! MODEL
//! ▸ Pin or toggle a model              /model
//!   Set how hard the model thinks     /effort
//! ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
//! /model [target]
//! [↑↓] move   [tab] complete   [enter] run   [esc] close
//! ```
//!
//! Top to bottom: the title set into one bright rule, an optional `›` filter, a secondary
//! line about the work, a body behind a dashed left rule, the rows in groups (labels in faint
//! capitals), notes, free blocks, a detail under a dashed rule, and the keys. Nothing
//! is filled: the selected row gets `▸` and ink, the rest stay secondary. Every row is cut to
//! the width; plain text with colour off.

use crate::render::look::{self, Look};
use crate::render::width::pad_to_width;
use crate::render::wrap::wrap_to_width;
use crate::render::{display_width, truncate_to_width};

/// The widest a sheet is drawn, however wide the terminal.
pub const SHEET_MAX: usize = 80;

/// The width a sheet is drawn at in a terminal `width` wide.
pub fn sheet_width(width: usize) -> usize {
    width.clamp(20, SHEET_MAX)
}

/// The dashed left rule a card's body sits behind.
const BODY_RULE: &str = "┊ ";

/// How a row reads besides selected or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    /// Ink when selected, secondary otherwise.
    #[default]
    Plain,
    /// Amber: a choice where nothing asks the person first (`auto` mode).
    Decide,
    /// Faint: there, but not usable now (no login, above the repo's limit).
    Off,
}

/// One row: its name, what it does in a column lined up across the sheet (may carry painted
/// pieces such as a meter), a command or shortcut flush right, and how it reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SheetRow {
    pub name: String,
    pub about: String,
    pub right: String,
    pub selected: bool,
    pub tone: Tone,
}

impl SheetRow {
    pub fn new(name: impl Into<String>, about: impl Into<String>, selected: bool) -> Self {
        Self { name: name.into(), about: about.into(), selected, ..Self::default() }
    }
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
    pub fn right(mut self, right: impl Into<String>) -> Self {
        self.right = right.into();
        self
    }
}

/// A run of rows under an optional faint label (`CLAUDE · PLAN`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Group {
    pub label: Option<String>,
    pub rows: Vec<SheetRow>,
}

/// What a sheet shows, top to bottom; every part but the title may be empty.
#[derive(Debug, Clone, Default)]
pub struct Sheet<'a> {
    /// Set into the bright top rule, in capitals.
    pub title: &'a str,
    /// Faint, flush right on the top rule (`1/62`, `now opus`).
    pub right: String,
    /// Blank rows between the parts: the setting sheets breathe, menus and cards do not.
    pub airy: bool,
    /// What was typed to filter; the placeholder shows while it is empty.
    pub filter: &'a str,
    pub placeholder: &'a str,
    /// One secondary line under the title: how the work is done.
    pub about: Option<String>,
    /// In ink behind the dashed left rule; each entry is wrapped to fit.
    pub body: Vec<String>,
    pub groups: Vec<Group>,
    /// Faint lines right under the rows, at the column of their descriptions.
    pub note: Vec<String>,
    /// Already-drawn blocks after the rows (titled with [`look::section`]).
    pub blocks: Vec<String>,
    /// Painted rows below a dashed rule; none leaves the rule off.
    pub detail: Vec<String>,
    /// Keycap hints on the last row; only keys the screen answers to.
    pub keys: Vec<(&'a str, &'a str)>,
    /// Faint, flush right on the keys row (`62 commands`).
    pub keys_right: &'a str,
}

/// Rows that each name their group, as labelled groups when every group's rows sit
/// together, else as one unlabelled group (a label would read wrong).
pub fn grouped_rows(rows: Vec<(Option<&str>, SheetRow)>) -> Vec<Group> {
    let mut seen: Vec<&str> = Vec::new();
    let contiguous = rows.iter().all(|(g, _)| match g {
        None => false,
        Some(g) if seen.last() == Some(g) => true,
        Some(g) if seen.contains(g) => false,
        Some(g) => {
            seen.push(g);
            true
        }
    });
    if !contiguous {
        return vec![Group { label: None, rows: rows.into_iter().map(|(_, r)| r).collect() }];
    }
    let mut groups: Vec<Group> = Vec::new();
    for (g, r) in rows {
        let label = g.map(look::caps);
        match groups.last_mut() {
            Some(last) if last.label == label => last.rows.push(r),
            _ => groups.push(Group { label, rows: vec![r] }),
        }
    }
    groups
}

/// `left` with `right` flush right in a line of `width` (cut to leave room), or `left` alone
/// when `right` is empty or does not fit.
fn with_right(left: &str, right: &str, width: usize) -> String {
    let rw = display_width(right);
    if right.is_empty() || rw + 2 > width {
        return left.to_string();
    }
    let left = truncate_to_width(left, width - rw - 2);
    format!("{left}{}{right}", " ".repeat(width - rw - display_width(&left)))
}

/// A list row: `text` on the left (cut to leave room), `right` flush right, painted by
/// [`look::list_row`].
pub fn row(selected: bool, text: &str, right: &str, width: usize, lk: &Look) -> String {
    paint_row(&SheetRow { name: text.into(), right: right.into(), selected, ..SheetRow::default() }, 0, width, lk)
}

/// One row, marked and painted by its tone; `name_w` lines up the descriptions (0: none).
fn paint_row(r: &SheetRow, name_w: usize, width: usize, lk: &Look) -> String {
    let text = if name_w == 0 { r.name.clone() } else { format!("{}{}", pad_to_width(&r.name, name_w), r.about).trim_end().to_string() };
    let line = with_right(&text, &r.right, width.saturating_sub(display_width(look::marker(r.selected))));
    match r.tone {
        Tone::Plain => look::list_row(r.selected, &line, width, lk),
        Tone::Decide => truncate_to_width(&lk.decide(&format!("{}{line}", look::marker(r.selected))), width),
        Tone::Off => truncate_to_width(&lk.faint(&format!("{}{line}", look::marker(r.selected))), width),
    }
}

/// The sheet's rows, each cut to `width`.
pub fn sheet(s: &Sheet, width: usize, lk: &Look) -> Vec<String> {
    let gap = |out: &mut Vec<String>| {
        if s.airy {
            out.push(String::new());
        }
    };
    let mut out = vec![look::menu_top(s.title, &s.right, width, lk)];
    gap(&mut out);
    if !(s.filter.is_empty() && s.placeholder.is_empty()) {
        out.extend(look::input_line("›", s.filter, s.placeholder, width, false, lk));
    }
    if let Some(about) = &s.about {
        out.push(truncate_to_width(&lk.secondary(about), width));
    }
    let inner = width.saturating_sub(display_width(BODY_RULE)).max(1);
    for para in &s.body {
        let lines = if para.is_empty() { vec![String::new()] } else { wrap_to_width(para, inner) };
        out.extend(lines.iter().map(|l| truncate_to_width(&format!("{}{}", lk.rule_ink(BODY_RULE), lk.ink(l)), width)));
    }
    let rows = s.groups.iter().flat_map(|g| &g.rows);
    let name_w = if rows.clone().any(|r| !r.about.is_empty()) { rows.map(|r| display_width(&r.name)).max().unwrap_or(0) + 2 } else { 0 };
    for (i, g) in s.groups.iter().enumerate() {
        if i > 0 {
            gap(&mut out);
        }
        if let Some(label) = &g.label {
            out.push(truncate_to_width(&lk.faint(&look::caps(label)), width));
        }
        out.extend(g.rows.iter().map(|r| paint_row(r, name_w, width, lk)));
    }
    let indent = " ".repeat(display_width(look::marker(false)) + name_w);
    out.extend(s.note.iter().map(|n| truncate_to_width(&format!("{indent}{}", lk.faint(n)), width)));
    for block in &s.blocks {
        gap(&mut out);
        out.extend(block.lines().map(|l| truncate_to_width(l, width)));
    }
    if !s.detail.is_empty() {
        out.push(look::dashed(width, lk));
        out.extend(s.detail.iter().map(|d| truncate_to_width(d, width)));
    }
    if !s.keys.is_empty() || !s.keys_right.is_empty() {
        gap(&mut out);
        let rw = if s.keys_right.is_empty() { 0 } else { display_width(s.keys_right) + 2 };
        let keys = look::keys(&s.keys, width.saturating_sub(rw), lk);
        out.push(if rw == 0 { keys } else { truncate_to_width(&with_right(&keys, &lk.faint(s.keys_right), width), width) });
    }
    out
}

/// The sheet as one block of text at [`sheet_width`] for a terminal `width` wide.
pub fn page(s: &Sheet, width: usize, lk: &Look) -> String {
    sheet(s, sheet_width(width), lk).join("\n")
}

/// Whether printed `text` is a sheet: its first row is the bright rule a sheet opens under
/// (`━━ COST THIS SESSION ───`). The full screen shows such text over the chat, as a box Esc
/// closes, rather than in the conversation.
pub fn opens_sheet(text: &str) -> bool {
    let first = text.lines().next().unwrap_or_default();
    crate::render::strip_ansi(first).starts_with(look::MENU_EDGE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{strip_ansi, ColorDepth, Style};

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK)
    }

    fn r(group: Option<&'static str>, text: &str, right: &str, selected: bool) -> (Option<&'static str>, SheetRow) {
        (group, SheetRow::new(text, "", selected).right(right))
    }

    #[test]
    fn a_sheet_is_told_by_its_bright_top_rule() {
        let lk = Look::new(Style::on());
        assert!(opens_sheet(&format!("{}\nbody", look::menu_top("cost", "", 40, &lk))));
        assert!(opens_sheet(&page(&Sheet { title: "model", ..Sheet::default() }, 40, &plain())));
        assert!(!opens_sheet(&look::section("doctor", "", 40, &plain())));
        assert!(!opens_sheet("✓ new session"));
        assert!(!opens_sheet(""));
    }

    #[test]
    fn rows_put_the_command_flush_right_and_mark_the_selection() {
        assert_eq!(row(true, "New session", "ctrl n", 30, &plain()), format!("▸ New session{}ctrl n", " ".repeat(11)));
        assert_eq!(row(false, "Resume a session", "/resume", 30, &plain()), format!("  Resume a session{}/resume", " ".repeat(5)));
        assert_eq!(display_width(&row(false, &"long ".repeat(20), "/x", 30, &plain())), 30, "the text is cut, the command kept");
        assert!(row(false, &"long ".repeat(20), "/x", 30, &plain()).ends_with("  /x"));
    }

    #[test]
    fn a_sheet_opens_under_its_title_and_ends_with_keys() {
        let s = Sheet {
            title: "commands",
            right: "1/3".into(),
            filter: "",
            placeholder: "type to filter",
            groups: grouped_rows(vec![r(Some("session"), "New session", "/new", true), r(Some("session"), "Resume", "/resume", false), r(Some("model"), "Pin a model", "/model", false)]),
            detail: vec!["/new".into()],
            keys: vec![("↑↓", "move"), ("esc", "close")],
            keys_right: "3 commands",
            ..Sheet::default()
        };
        let rows = sheet(&s, 40, &plain());
        assert_eq!(rows[0], format!("━━ COMMANDS {} 1/3", "─".repeat(24)));
        assert_eq!(rows[1], "› type to filter");
        assert_eq!(rows[2], "─".repeat(40));
        assert_eq!(rows[3], "SESSION");
        assert!(rows[4].starts_with("▸ New session") && rows[4].ends_with("/new"));
        assert_eq!(rows[6], "MODEL");
        assert_eq!(rows[8], "┄".repeat(40));
        assert_eq!(rows[9], "/new");
        assert_eq!(rows[10], format!("[↑↓] move   [esc] close{}3 commands", " ".repeat(7)));
        assert!(rows.iter().all(|x| display_width(x) <= 40), "{rows:#?}");
    }

    #[test]
    fn scattered_groups_drop_their_labels_and_colour_never_fills_a_row() {
        let rows = vec![r(Some("a"), "one", "", true), r(Some("b"), "two", "", false), r(Some("a"), "three", "", false)];
        let s = Sheet { title: "t", groups: grouped_rows(rows), ..Default::default() };
        let out = sheet(&s, 30, &plain());
        assert!(!out.iter().any(|x| x == "A" || x == "B"), "{out:#?}");
        let lk = Look::with(Style::on(), ColorDepth::TrueColor, crate::render::look::DARK);
        let on = sheet(&s, 30, &lk);
        assert!(on.iter().all(|x| !x.contains("\x1b[48;")), "nothing is filled: {on:#?}");
        assert_eq!(strip_ansi(&on[1]), "▸ one", "with no filter the rows follow the title");
    }
}

#[cfg(test)]
mod card_tests {
    use super::*;
    use crate::render::{ColorDepth, Style};

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn a_cards_shape_in_plain_text() {
        let card = Sheet {
            title: "check",
            right: "test".into(),
            about: Some("runs the project's own command".into()),
            body: vec!["cargo build".into(), String::new(), "cargo test".into()],
            keys: vec![("enter", "run"), ("esc", "cancel")],
            ..Sheet::default()
        };
        let rows = sheet(&card, 44, &plain());
        assert_eq!(
            rows,
            [
                "━━ CHECK ────────────────────────────── test",
                "runs the project's own command",
                "┊ cargo build",
                "┊ ",
                "┊ cargo test",
                "[enter] run   [esc] cancel",
            ]
        );
    }

    #[test]
    fn every_card_row_fits_and_colour_leaves_no_bytes_when_off() {
        let card = Sheet { title: "check", right: "a-very-long-check-name".repeat(2), about: Some("x".repeat(90)), body: vec!["word ".repeat(40)], ..Sheet::default() };
        for row in sheet(&card, 30, &plain()) {
            assert!(display_width(&row) <= 30, "{row}");
            assert!(!row.contains('\x1b'));
        }
        assert_eq!(sheet_width(200), SHEET_MAX);
    }
}
