//! Text selected with the mouse on the full screen: which cells it covers, the text it copies,
//! the rows drawn with it highlighted, and the word or link under a click. Pure, on the rows
//! of a drawn frame (styled text, one row per terminal row).
//!
//! Where the screen holds two things side by side (the chat and the side panel), each is a
//! [`Pane`], and a selection stays inside the pane it started in: dragging down the chat
//! neither highlights nor copies the rule and the panel to its right.

use crate::render::width::char_width;

/// A rectangle of the screen whose text belongs together: rows `[top, bottom)` and columns
/// `[left, right)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pane {
    pub top: usize,
    pub bottom: usize,
    pub left: usize,
    pub right: usize,
}

impl Pane {
    /// The cell of the pane nearest to `cell`: itself when it is inside.
    pub fn clamp(&self, (r, c): (usize, usize)) -> (usize, usize) {
        let last = |from: usize, to: usize| to.saturating_sub(1).max(from);
        (r.clamp(self.top, last(self.top, self.bottom)), c.clamp(self.left, last(self.left, self.right)))
    }
}

/// The pane a press at `cell` belongs to: the one that holds it, and for a press on the gap
/// between two panes the one to its left. `None` outside every pane's rows (the header, the
/// input box), where a selection runs the full width.
pub fn pane_at(panes: &[Pane], (r, c): (usize, usize)) -> Option<Pane> {
    panes.iter().copied().filter(|p| (p.top..p.bottom).contains(&r) && c >= p.left).max_by_key(|p| p.left)
}

/// A selection from where the button went down (`anchor`) to where the pointer is (`head`),
/// as (row, column) cells of the screen. It runs like text: from the earlier cell to the
/// later one, both included, whole rows in between. With a `pane` it covers only that
/// pane's columns and rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: (usize, usize),
    pub head: (usize, usize),
    pub pane: Option<Pane>,
}

impl Selection {
    pub fn at(cell: (usize, usize)) -> Self {
        Self { anchor: cell, head: cell, pane: None }
    }

    /// A selection that starts at `cell` and stays inside `pane`.
    pub fn within(pane: Option<Pane>, cell: (usize, usize)) -> Self {
        let cell = pane.map_or(cell, |p| p.clamp(cell));
        Self { anchor: cell, head: cell, pane }
    }

    /// Move the head to `cell`, or to the nearest cell of the selection's pane.
    pub fn drag_to(&mut self, cell: (usize, usize)) {
        self.head = self.pane.map_or(cell, |p| p.clamp(cell));
    }

    /// The first column a row of this selection can start at: its pane's left edge.
    fn left(&self) -> usize {
        self.pane.map_or(0, |p| p.left)
    }

    /// The earlier and the later cell.
    pub fn ordered(&self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    /// Nothing dragged yet: a click, not a selection.
    pub fn is_click(&self) -> bool {
        self.anchor == self.head
    }

    /// The columns of row `r` it covers, `[from, to)`; `None` when it does not reach the row.
    fn columns(&self, r: usize) -> Option<(usize, usize)> {
        let ((r0, c0), (r1, c1)) = self.ordered();
        if r < r0 || r > r1 {
            return None;
        }
        let from = if r == r0 { c0 } else { 0 };
        let to = if r == r1 { c1 + 1 } else { usize::MAX };
        match self.pane {
            Some(p) if !(p.top..p.bottom).contains(&r) => None,
            Some(p) => Some((from.max(p.left), to.min(p.right))),
            None => Some((from, to)),
        }
    }
}

/// One piece of a styled row: an escape sequence (no columns) or a character at a column.
enum Piece<'a> {
    Esc(&'a str),
    Ch(char, usize),
}

/// The pieces of `row`, each character with the column it starts at.
fn pieces(row: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut col = 0;
    let mut i = 0;
    let bytes = row.as_bytes();
    while i < row.len() {
        if bytes[i] == 0x1b {
            let end = escape_end(row, i);
            out.push(Piece::Esc(&row[i..end]));
            i = end;
            continue;
        }
        let c = row[i..].chars().next().unwrap_or(' ');
        out.push(Piece::Ch(c, col));
        col += char_width(c);
        i += c.len_utf8();
    }
    out
}

/// Where the escape sequence starting at byte `i` ends: CSI to its final byte, OSC to BEL or
/// ST, any other to the character after ESC.
fn escape_end(s: &str, i: usize) -> usize {
    let b = s.as_bytes();
    match b.get(i + 1) {
        Some(b'[') => (i + 2..b.len()).find(|&j| (0x40..=0x7e).contains(&b[j])).map_or(b.len(), |j| j + 1),
        Some(b']') => {
            let mut j = i + 2;
            while j < b.len() {
                if b[j] == 0x07 {
                    return j + 1;
                }
                if b[j] == 0x1b && b.get(j + 1) == Some(&b'\\') {
                    return j + 2;
                }
                j += 1;
            }
            b.len()
        }
        Some(_) => s[i + 1..].chars().next().map_or(b.len(), |c| i + 1 + c.len_utf8()),
        None => b.len(),
    }
}

/// The characters of `row` with their columns, without styling.
fn cells(row: &str) -> Vec<(char, usize)> {
    pieces(row)
        .into_iter()
        .filter_map(|p| match p {
            Piece::Ch(c, col) if !c.is_control() => Some((c, col)),
            _ => None,
        })
        .collect()
}

/// The text `sel` covers in `rows`: each row's part with trailing spaces trimmed, joined by
/// newlines, and the indent all its lines share removed (the chat's margin is not copied).
pub fn selected_text(rows: &[String], sel: &Selection) -> String {
    let ((r0, c0), (r1, _)) = sel.ordered();
    let mut lines: Vec<String> = Vec::new();
    for (r, row) in rows.iter().enumerate().take(r1 + 1).skip(r0) {
        let Some((from, to)) = sel.columns(r) else { continue };
        let line: String = cells(row).into_iter().filter(|(_, col)| *col >= from && *col < to).map(|(c, _)| c).collect();
        lines.push(line.trim_end().to_string());
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let mid_row = usize::from(c0 > sel.left());
    let indent = lines.iter().skip(mid_row).filter(|l| !l.is_empty()).map(|l| l.len() - l.trim_start_matches(' ').len()).min().unwrap_or(0);
    let mut out: Vec<&str> = lines.iter().enumerate().map(|(i, l)| if i < mid_row { l.trim_start() } else { l.get(indent..).unwrap_or("") }).collect();
    while out.first().is_some_and(|l| l.is_empty()) {
        out.remove(0);
    }
    out.join("\n")
}

/// `rows` with the cells `sel` covers in reverse video. The rows' own styling is kept; the
/// highlight is set again after any style change inside it.
pub fn highlight(rows: &mut [String], sel: &Selection) {
    for (r, row) in rows.iter_mut().enumerate() {
        let Some((from, to)) = sel.columns(r) else { continue };
        let mut out = String::with_capacity(row.len() + 16);
        let mut on = false;
        for p in pieces(row) {
            match p {
                Piece::Esc(e) => {
                    out.push_str(e);
                    if on {
                        out.push_str("\x1b[7m");
                    }
                }
                Piece::Ch(c, col) => {
                    let inside = col >= from && col < to;
                    if inside && !on {
                        out.push_str("\x1b[7m");
                        on = true;
                    } else if !inside && on {
                        out.push_str("\x1b[27m");
                        on = false;
                    }
                    out.push(c);
                }
            }
        }
        if on {
            out.push_str("\x1b[27m");
        }
        *row = out;
    }
}

/// The notice after a copy: `✓ copied 67 characters`, `✓ sent 67 characters to terminal`, or `✗ could not copy: …`.
pub fn copy_notice(copied: Result<(crate::app::host::clipboard::Copied, usize), String>) -> String {
    match copied {
        Ok((crate::app::host::clipboard::Copied::By(_), chars)) => format!("{COPIED_MARK} copied {chars} characters"),
        Ok((crate::app::host::clipboard::Copied::Terminal, chars)) => format!("{COPIED_MARK} sent {chars} characters to terminal"),
        Err(why) => format!("{FAILED_MARK} could not copy: {why}"),
    }
}

const COPIED_MARK: char = '✓';
const FAILED_MARK: char = '✗';

/// A copy notice painted: the confirmation in added, a failed copy in alert. `None` for any
/// other notice, which the caller paints as it does.
pub fn paint_copy_notice(text: &str, lk: &crate::render::look::Look) -> Option<String> {
    if text.starts_with(&format!("{COPIED_MARK} copied ")) || text.starts_with(&format!("{COPIED_MARK} sent ")) {
        Some(lk.added(text))
    } else if text.starts_with(&format!("{FAILED_MARK} could not copy")) {
        Some(lk.alert(text))
    } else {
        None
    }
}

/// Part of a word, path or link for a double-click.
fn wordish(c: char) -> bool {
    c.is_alphanumeric() || "_-./:~@#%+=?&$".contains(c)
}

/// The columns `[from, to)` of the word at column `col` of `row`, if a word is there.
pub fn word_at(row: &str, col: usize) -> Option<(usize, usize)> {
    let cells = cells(row);
    let i = cells.iter().rposition(|(_, c)| *c <= col)?;
    if !wordish(cells[i].0) {
        return None;
    }
    let mut a = i;
    while a > 0 && wordish(cells[a - 1].0) {
        a -= 1;
    }
    let mut b = i;
    while b + 1 < cells.len() && wordish(cells[b + 1].0) {
        b += 1;
    }
    Some((cells[a].1, cells[b].1 + char_width(cells[b].0)))
}

/// The text of the word at column `col` of `row`.
pub fn word_text(row: &str, col: usize) -> Option<String> {
    let (from, to) = word_at(row, col)?;
    Some(cells(row).into_iter().filter(|(_, c)| *c >= from && *c < to).map(|(ch, _)| ch).collect())
}

/// The text of `row` from column `from` up to, not including, column `to`.
pub fn text_between(row: &str, from: usize, to: usize) -> String {
    cells(row).into_iter().filter(|(_, c)| *c >= from && *c < to).map(|(ch, _)| ch).collect()
}

/// The text of the whitespace-free run at column `col` of `row`.
pub fn token_at(row: &str, col: usize) -> Option<String> {
    let cells = cells(row);
    let i = cells.iter().rposition(|(_, c)| *c <= col)?;
    if cells[i].0.is_whitespace() {
        return None;
    }
    let mut a = i;
    while a > 0 && !cells[a - 1].0.is_whitespace() {
        a -= 1;
    }
    let mut b = i;
    while b + 1 < cells.len() && !cells[b + 1].0.is_whitespace() {
        b += 1;
    }
    Some(cells[a..=b].iter().map(|(c, _)| *c).collect())
}

/// The web link under column `col` of `row`, without the punctuation around it.
pub fn url_at(row: &str, col: usize) -> Option<String> {
    let token = token_at(row, col)?;
    trim_url(&token)
}

/// The first web link in `text`, without the punctuation around it.
pub fn first_url(text: &str) -> Option<String> {
    let clean = crate::render::strip_ansi(text);
    clean.split_whitespace().find_map(trim_url)
}

/// Whether `url` is a safe `http://` or `https://` URL with a non-empty host and no control,
/// whitespace, quote, or shell-separator characters (`&` and `%` are permitted for query strings
/// and percent-encoding because openers spawn directly without a shell).
pub fn is_safe_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() {
        return false;
    }
    !url.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(c, '"' | '\'' | '`' | '|' | '<' | '>' | '^' | ';')
    })
}

fn trim_url(token: &str) -> Option<String> {
    let start = token.find("https://").or_else(|| token.find("http://"))?;
    let url = token[start..].trim_end_matches(|c: char| ".,;:!?)]}>'\"`".contains(c));
    is_safe_url(url).then(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_selection_runs_like_text_and_drops_the_margin() {
        let r = rows(&["  hello world   ", "  second line", "  third"]);
        let sel = Selection { anchor: (0, 8), head: (2, 4), pane: None };
        assert_eq!(selected_text(&r, &sel), "world\nsecond line\nthi");
        let back = Selection { anchor: (2, 4), head: (0, 8), pane: None };
        assert_eq!(selected_text(&r, &back), "world\nsecond line\nthi", "dragged upward");
        let whole = Selection { anchor: (0, 0), head: (1, 40), pane: None };
        assert_eq!(selected_text(&r, &whole), "hello world\nsecond line");
    }

    /// Two chat rows beside two panel rows, as the full screen lays them out: the chat in
    /// columns 0..12, the rule, and the panel from column 15.
    fn split() -> (Vec<String>, Pane, Pane) {
        let r = rows(&["header across the whole width", "  say hello  ┊ TEAM ──", "  and bye    ┊ codex 71%", "input box"]);
        (r, Pane { top: 1, bottom: 3, left: 0, right: 12 }, Pane { top: 1, bottom: 3, left: 15, right: usize::MAX })
    }

    #[test]
    fn a_selection_that_starts_in_the_chat_never_takes_the_rule_or_the_panel() {
        let (r, chat, panel) = split();
        assert_eq!(pane_at(&[chat, panel], (1, 4)), Some(chat));
        let mut sel = Selection::within(Some(chat), (1, 2));
        sel.drag_to((2, 40));
        assert_eq!(sel.head, (2, 11), "the head stops at the chat's last column");
        assert_eq!(selected_text(&r, &sel), "say hello\nand bye");
        let mut drawn = r.clone();
        highlight(&mut drawn, &sel);
        assert_eq!(drawn[1], "  \x1b[7msay hello \x1b[27m ┊ TEAM ──", "the rule and the panel stay as they were");
        assert_eq!(drawn[2], "\x1b[7m  and bye   \x1b[27m ┊ codex 71%");
        assert_eq!((drawn[0].as_str(), drawn[3].as_str()), (r[0].as_str(), r[3].as_str()));
    }

    #[test]
    fn a_drag_past_the_panes_rows_stops_at_its_edge() {
        let (r, chat, _) = split();
        let mut down = Selection::within(Some(chat), (1, 6));
        down.drag_to((3, 2));
        assert_eq!(down.head, (2, 2));
        let mut all = Selection::within(Some(chat), (2, 5));
        all.drag_to((0, 0));
        assert_eq!(all.head, (1, 0));
        assert_eq!(selected_text(&r, &all), "say hello\nand");
    }

    #[test]
    fn a_selection_that_starts_in_the_panel_stays_in_the_panel() {
        let (r, chat, panel) = split();
        assert_eq!(pane_at(&[chat, panel], (2, 18)), Some(panel));
        let mut sel = Selection::within(Some(panel), (1, 15));
        sel.drag_to((2, 3));
        assert_eq!(sel.head, (2, 15), "dragging left stops at the panel's first column");
        sel.drag_to((2, 60));
        assert_eq!(selected_text(&r, &sel), "TEAM ──\ncodex 71%");
    }

    #[test]
    fn a_press_on_the_rule_belongs_to_the_chat_and_one_outside_the_panes_to_none() {
        let (_, chat, panel) = split();
        let panes = [chat, panel];
        assert_eq!(pane_at(&panes, (1, 13)), Some(chat), "the gap is the chat's");
        assert_eq!(Selection::within(pane_at(&panes, (1, 13)), (1, 13)).anchor, (1, 11));
        assert_eq!(pane_at(&panes, (0, 4)), None, "the header");
        assert_eq!(pane_at(&panes, (3, 4)), None, "the input box");
        assert_eq!(pane_at(&[], (1, 4)), None, "one column of text has no panes");
        assert_eq!(Selection::within(None, (0, 4)), Selection::at((0, 4)));
    }

    #[test]
    fn styling_is_not_copied_and_wide_characters_count_two_columns() {
        let r = rows(&["\x1b[1mbold\x1b[0m 日本 x"]);
        assert_eq!(selected_text(&r, &Selection { anchor: (0, 0), head: (0, 3), pane: None }), "bold");
        assert_eq!(selected_text(&r, &Selection { anchor: (0, 5), head: (0, 8), pane: None }), "日本");
    }

    #[test]
    fn highlighting_wraps_the_cells_in_reverse_video_and_keeps_styles() {
        let mut r = rows(&["ab\x1b[31mcd\x1b[0mef", "gh"]);
        highlight(&mut r, &Selection { anchor: (0, 1), head: (0, 3), pane: None });
        assert_eq!(r[0], "a\x1b[7mb\x1b[31m\x1b[7mcd\x1b[0m\x1b[7m\x1b[27mef");
        assert_eq!(r[1], "gh");
        assert_eq!(crate::render::strip_ansi(&r[0]), "abcdef");
    }

    #[test]
    fn a_copy_is_confirmed_in_added_and_a_failure_in_alert() {
        use crate::app::host::clipboard::{ClipboardTool, Copied};
        use crate::render::look::Look;
        use crate::render::{ColorDepth, Style};
        let lk = Look::with(Style::on(), ColorDepth::TrueColor, crate::render::look::DARK);
        let done = copy_notice(Ok((Copied::By(ClipboardTool::Pbcopy), 67)));
        assert_eq!(done, "✓ copied 67 characters");
        assert_eq!(paint_copy_notice(&done, &lk), Some(lk.added("✓ copied 67 characters")));
        let osc = copy_notice(Ok((Copied::Terminal, 67)));
        assert_eq!(osc, "✓ sent 67 characters to terminal");
        assert_eq!(paint_copy_notice(&osc, &lk), Some(lk.added("✓ sent 67 characters to terminal")));
        let failed = copy_notice(Err("no clipboard tool".into()));
        assert_eq!(failed, "✗ could not copy: no clipboard tool");
        assert_eq!(paint_copy_notice(&failed, &lk), Some(lk.alert(&failed)));
        assert_eq!(paint_copy_notice("Press Ctrl-C again to exit", &lk), None);
        let plain = Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK);
        assert_eq!(paint_copy_notice(&done, &plain).as_deref(), Some("✓ copied 67 characters"));
        assert_eq!(paint_copy_notice(&osc, &plain).as_deref(), Some("✓ sent 67 characters to terminal"));
    }

    #[test]
    fn the_selection_stays_reverse_video_with_no_colour_of_its_own() {
        let mut r = rows(&["plain text"]);
        highlight(&mut r, &Selection { anchor: (0, 0), head: (0, 4), pane: None });
        assert_eq!(r[0], "\x1b[7mplain\x1b[27m text");
    }

    #[test]
    fn a_double_click_takes_a_word_or_a_path() {
        let row = "  see src/main.rs:12 now";
        assert_eq!(word_at(row, 8), Some((6, 20)));
        assert_eq!(word_at(row, 1), None);
    }

    #[test]
    fn a_link_is_found_without_its_punctuation() {
        let row = "docs at (https://example.com/a?b=1). ok";
        assert_eq!(url_at(row, 15).as_deref(), Some("https://example.com/a?b=1"));
        assert_eq!(url_at(row, 1), None);
        assert_eq!(url_at("\x1b[4mhttp://x.io\x1b[0m", 3).as_deref(), Some("http://x.io"));
        assert_eq!(first_url("see (https://example.com/a?b=1). and https://two.test").as_deref(), Some("https://example.com/a?b=1"));
        assert_eq!(first_url("no links here"), None);
        assert_eq!(first_url("open http://x now").as_deref(), Some("http://x"));
        assert_eq!(first_url("see https://x.com/s?a=1&b=2%20c ok").as_deref(), Some("https://x.com/s?a=1&b=2%20c"));
        assert_eq!(first_url("see https://x.com/a|calc"), None);
        assert_eq!(first_url("see file:///etc/passwd"), None);
        assert_eq!(first_url("see https://"), None);
        assert_eq!(first_url("see http:///etc/passwd"), None);
        assert!(is_safe_url("https://x.com/s?a=1&b=2%20c"));
        assert!(!is_safe_url("https://x.com/a|calc"));
        assert!(!is_safe_url("https://x.com/a;calc"));
        assert!(!is_safe_url("https://x.com/a\x07b"));
        assert!(!is_safe_url("https://x.com/a\nb"));
        assert!(!is_safe_url("file:///etc/passwd"));
        assert!(!is_safe_url("-flag"));
        assert!(is_safe_url("http://x"));
    }
}
