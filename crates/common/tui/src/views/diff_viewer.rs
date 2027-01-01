//! `/diff` on the full screen: the files on the left (and the changes `BY TURN` under them),
//! the selected file's hunks on the right, read in place.
//!
//! ```text
//! CHANGES ── this session · 3 files · +54 -13 ───────────────────────────
//!
//! ▸ src/importer.rs   +18 -4 ┊ src/importer.rs · 1 of 3  ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
//!   tests/importer.rs    +24 ┊ @@ -40,6 +40,12 @@
//!                            ┊ 40   impl Importer {
//! [↑↓] scroll   [←→] file   [esc] close                              1 of 3
//! ```
//!
//! ↑↓ (or j k) scroll the diff, PgUp/PgDn a page, ←→ (or Tab, Shift-Tab) change file, Esc or
//! `q` closes. Under [`TWO_COLUMNS`] columns the file list steps aside and the diff has the room.

use kael_shared::domain::kbd::cap;
use std::cell::Cell;

use crossterm::event::{KeyCode, KeyEvent};
use kael_changes::domain::diff_parse::FileDiff;

use crate::render::diffview::{by_turn, changes_title, file_body, file_list, ChangesView, DiffOpts, Layout, TurnRow};
use crate::render::look::{dashed, keys, Look};
use crate::render::width::{pad_to_width, spread};
use crate::render::{display_width, truncate_to_width};
use crate::views::interactive::{is_cancel, position, Drawn, Interactive, Step};

/// The narrowest screen that shows the file list beside the diff.
pub const TWO_COLUMNS: usize = 72;
/// The column between the file list and the diff.
const DIVIDER: &str = " ┊ ";

/// The viewer: the changes, which file is shown and how far its diff is scrolled.
pub struct DiffViewer {
    scope: String,
    files: Vec<FileDiff>,
    turns: Vec<TurnRow>,
    layout: Layout,
    file: usize,
    scroll: usize,
    /// Rows of diff shown at the last draw, and how many the shown file has: how far a page
    /// goes and how far down the scroll may go.
    page: Cell<usize>,
    body_len: Cell<usize>,
}

impl DiffViewer {
    pub fn new(scope: &str, files: Vec<FileDiff>, turns: Vec<TurnRow>, layout: Layout) -> Self {
        Self { scope: scope.to_string(), files, turns, layout, file: 0, scroll: 0, page: Cell::new(10), body_len: Cell::new(usize::MAX) }
    }

    fn max_scroll(&self) -> usize {
        self.body_len.get().saturating_sub(self.page.get())
    }

    fn scroll_by(&mut self, by: isize) {
        let to = if by >= 0 { self.scroll.saturating_add(by.unsigned_abs()) } else { self.scroll.saturating_sub(by.unsigned_abs()) };
        self.scroll = to.min(self.max_scroll());
    }

    fn change_file(&mut self, forward: bool) {
        let n = self.files.len().max(1);
        self.file = if forward { (self.file + 1) % n } else { (self.file + n - 1) % n };
        self.scroll = 0;
        self.body_len.set(usize::MAX);
    }

    /// The left column: the files (the shown one marked) and the turns.
    fn left(&self, width: usize, lk: &Look) -> Vec<String> {
        let mut rows = file_list(&self.files, self.file, lk, width);
        if !self.turns.is_empty() {
            rows.push(String::new());
            rows.extend(by_turn(&self.turns, lk, width));
        }
        rows
    }

    /// The right column: the file's title over its scrolled hunks, `height` rows at most.
    fn right(&self, width: usize, height: usize, lk: &Look) -> Vec<String> {
        let Some(file) = self.files.get(self.file) else { return Vec::new() };
        let mut opts = DiffOpts::new(width);
        opts.layout = if self.layout == Layout::Split { Layout::Split } else { Layout::Unified };
        let body = file_body(file, &opts, lk.style);
        let page = height.saturating_sub(2).max(1);
        self.page.set(page);
        self.body_len.set(body.len());
        let scroll = self.scroll.min(body.len().saturating_sub(page));
        let head = format!("{} {}", lk.secondary(&crate::render::clean(&file.path)), lk.faint(&format!("· {}", position(self.file, self.files.len()))));
        let fill = width.saturating_sub(display_width(&head) + 1);
        let mut rows = vec![truncate_to_width(&format!("{head} {}", dashed(fill, lk)), width), String::new()];
        rows.extend(body.into_iter().skip(scroll).take(page));
        rows
    }
}

impl Interactive for DiffViewer {
    type Out = ();

    fn key(&mut self, k: &KeyEvent) -> Step<()> {
        let page = self.page.get().max(1) as isize;
        match k.code {
            _ if is_cancel(k) => return Step::Done(()),
            KeyCode::Char('q') => return Step::Done(()),
            KeyCode::Up | KeyCode::Char('k') => self.scroll_by(-1),
            KeyCode::Down | KeyCode::Char('j') => self.scroll_by(1),
            KeyCode::PageUp => self.scroll_by(-page),
            KeyCode::PageDown | KeyCode::Char(' ') => self.scroll_by(page),
            KeyCode::Home => self.scroll = 0,
            KeyCode::End => self.scroll = self.max_scroll(),
            KeyCode::Right | KeyCode::Tab => self.change_file(true),
            KeyCode::Left | KeyCode::BackTab => self.change_file(false),
            _ => {}
        }
        Step::Stay
    }

    fn draw(&self, width: usize, height: usize, lk: &Look) -> Drawn {
        let view = ChangesView { scope: &self.scope, files: &self.files, turns: &self.turns };
        let mut rows = vec![changes_title(&view, lk, width), String::new()];
        let body_h = height.saturating_sub(4).max(1);
        if width >= TWO_COLUMNS {
            let lw = (width / 3).clamp(24, 40);
            let rw = width.saturating_sub(lw + display_width(DIVIDER));
            let left = self.left(lw, lk);
            let right = self.right(rw, body_h, lk);
            for i in 0..body_h {
                let l = left.get(i).map_or(String::new(), |r| pad_to_width(&truncate_to_width(r, lw), lw));
                let r = right.get(i).cloned().unwrap_or_default();
                let l = if l.is_empty() { " ".repeat(lw) } else { l };
                rows.push(truncate_to_width(format!("{l}{}{r}", lk.rule_ink(DIVIDER)).trim_end(), width));
            }
        } else {
            let mut right = self.right(width, body_h, lk);
            right.resize(body_h, String::new());
            rows.extend(right);
        }
        rows.push(String::new());
        let hints = keys(&[(cap::UP_DOWN, "scroll"), (cap::LEFT_RIGHT, "file"), (cap::ESC, "close")], width, lk);
        rows.push(spread(&hints, &lk.faint(&position(self.file, self.files.len())), width));
        Drawn::rows(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{strip_ansi, Style};
    use crate::views::interactive::plain;
    use kael_changes::domain::diff_parse::parse;

    const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,3 +1,3 @@\n fn a() {\n-    old();\n+    new();\n }\ndiff --git a/b.md b/b.md\n--- a/b.md\n+++ b/b.md\n@@ -1,1 +1,2 @@\n title\n+more\n";

    fn viewer() -> DiffViewer {
        let turns = vec![TurnRow { number: 2, files: "a.rs".into(), added: 1, removed: 1 }];
        DiffViewer::new("this session", parse(DIFF), turns, Layout::Auto)
    }

    fn plain_look() -> Look {
        Look::with(Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK)
    }

    fn shown(v: &DiffViewer, width: usize, height: usize) -> Vec<String> {
        v.draw(width, height, &plain_look()).rows
    }

    #[test]
    fn the_viewer_shows_the_files_beside_the_first_files_diff() {
        let rows = shown(&viewer(), 90, 14);
        assert_eq!(rows.len(), 14);
        assert!(rows[0].starts_with("CHANGES ── this session · 2 files · +2 −1 ─"), "{rows:#?}");
        assert!(rows[2].starts_with("▸ src/a.rs  +1 −1") && rows[2].contains("┊ src/a.rs · 1 of 2 ┄"), "{rows:#?}");
        assert!(rows[3].starts_with("  b.md      +1") && rows[3].trim_end().ends_with('┊'), "{rows:#?}");
        assert!(rows[5].starts_with("BY TURN") && rows[6].contains("2  a.rs  +1 −1"), "{rows:#?}");
        assert!(rows.iter().any(|r| r.contains("@@ -1,3 +1,3 @@")) && rows.iter().any(|r| r.contains("new();")), "{rows:#?}");
        assert_eq!(rows[13], format!("[↑↓] scroll   [←→] file   [esc] close{}1 of 2", " ".repeat(90 - 37 - 6)));
        assert!(rows.iter().all(|r| display_width(r) <= 90));
    }

    #[test]
    fn arrows_change_file_and_scroll_and_esc_closes() {
        let mut v = viewer();
        assert_eq!(v.key(&plain(KeyCode::Right)), Step::Stay);
        let rows = shown(&v, 90, 14);
        assert!(rows[3].starts_with("▸ b.md") && rows.iter().any(|r| r.contains("more")), "{rows:#?}");
        v.key(&plain(KeyCode::Tab));
        assert!(shown(&v, 90, 14)[2].starts_with("▸ src/a.rs"), "Tab wraps round to the first file");
        v.key(&plain(KeyCode::Left));
        assert!(shown(&v, 90, 14)[3].starts_with("▸ b.md"), "← goes back");
        let mut tall = viewer();
        let before = shown(&tall, 90, 7);
        tall.key(&plain(KeyCode::Char('j')));
        let after = shown(&tall, 90, 7);
        assert_ne!(before[4], after[4], "j scrolls the diff a row: {before:#?} {after:#?}");
        tall.key(&plain(KeyCode::Char('k')));
        assert_eq!(shown(&tall, 90, 7), before);
        for _ in 0..50 {
            tall.key(&plain(KeyCode::Down));
        }
        assert!(tall.scroll <= tall.max_scroll(), "never past the end");
        assert_eq!(v.key(&plain(KeyCode::Esc)), Step::Done(()));
        assert_eq!(viewer().key(&plain(KeyCode::Char('q'))), Step::Done(()));
    }

    #[test]
    fn a_narrow_screen_gives_the_diff_all_the_room_and_colour_off_is_plain() {
        let rows = shown(&viewer(), 50, 12);
        assert!(rows[2].starts_with("src/a.rs · 1 of 2"), "{rows:#?}");
        assert!(rows.iter().all(|r| display_width(r) <= 50 && !r.contains('\x1b')));
        let lk = Look::with(Style::on(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK);
        let coloured = viewer().draw(90, 14, &lk).rows;
        assert_eq!(coloured.len(), 14);
        assert_eq!(strip_ansi(&coloured[2]), shown(&viewer(), 90, 14)[2], "colour changes no text");
    }
}
