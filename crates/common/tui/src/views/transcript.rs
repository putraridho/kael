//! The conversation, kept by the app in the full-screen layout (inline, the terminal's own
//! scrollback keeps it). Lines are already styled and laid out for the chat pane; the pane
//! shows the newest ones, or an older stretch while the person scrolls back.

/// The most lines kept; the oldest go first.
const MAX_LINES: usize = 20_000;

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
enum Entry {
    Plain(Vec<String>),
    Fold { summary: String, body: Vec<String>, collapsed: bool },
}

fn entry_len(entry: &Entry) -> usize {
    match entry {
        Entry::Plain(lines) => lines.len(),
        Entry::Fold { collapsed: true, .. } => 1,
        Entry::Fold { body, collapsed: false, .. } => 1 + body.len(),
    }
}

fn push_rendered(entry: &Entry, out: &mut Vec<String>) {
    match entry {
        Entry::Plain(lines) => out.extend(lines.iter().cloned()),
        Entry::Fold { summary, body, collapsed: true } => {
            let noun = if body.len() == 1 { "line" } else { "lines" };
            out.push(format!("▸ {summary} ({} {noun})", body.len()));
        }
        Entry::Fold { summary, body, collapsed: false } => {
            out.push(format!("▾ {summary}"));
            out.extend(body.iter().cloned());
        }
    }
}

fn trim_entries(entries: &mut Vec<Entry>, mut drop: usize) {
    while drop > 0 && !entries.is_empty() {
        let len = entry_len(&entries[0]);
        if drop >= len {
            drop -= len;
            entries.remove(0);
            continue;
        }
        match &mut entries[0] {
            Entry::Plain(lines) => {
                lines.drain(..drop);
            }
            Entry::Fold { body, collapsed: false, .. } => {
                let remaining = body.split_off(drop - 1);
                entries[0] = Entry::Plain(remaining);
            }
            Entry::Fold { collapsed: true, .. } => {}
        }
        break;
    }
}

#[derive(Debug, Default)]
pub struct Transcript {
    entries: Vec<Entry>,
    lines: Vec<String>,
    /// How many lines the view is above the newest (0 follows the end).
    scroll: usize,
    /// Lines dropped off the top so far, so a line's number stays the same.
    dropped: usize,
    /// The latest pieces that arrived while the screen moves: the number of their first line
    /// and when, oldest first. Only the last few are kept; older ones have long inked in.
    arrivals: VecDeque<(usize, Option<Instant>)>,
    /// Every line wrapped to the width the pane was last drawn at, kept for the next frame.
    wrapped: Mutex<Wrapped>,
}

/// The lines laid out for one pane `width`: a line is stored as it arrived (laid out for the
/// width of that moment) and wrapped again here for the width the pane has now, so a font
/// made bigger, or a window made narrower, re-wraps the whole conversation instead of cutting
/// the tail off each row. A line never changes once it arrived, so only the lines that came
/// since the last frame are wrapped again; a new width starts over.
#[derive(Debug, Default)]
struct Wrapped {
    /// The width the rows are wrapped to (0: nothing wrapped yet).
    width: usize,
    /// How many lines the transcript had dropped when the rows were made: a different count
    /// means the lines are not the ones wrapped here.
    dropped: usize,
    /// How many of the transcript's lines are wrapped so far.
    done: usize,
    /// The first row of each wrapped line.
    starts: Vec<usize>,
    rows: Vec<String>,
}

impl Wrapped {
    /// The wrapped line that `row` belongs to.
    fn line_of(&self, row: usize) -> usize {
        self.starts.partition_point(|&s| s <= row).saturating_sub(1)
    }
}

/// How many recent arrivals are remembered for their ink-in.
const ARRIVALS: usize = 16;

/// The width used while the pane has not been drawn yet: nothing reaches it, so nothing wraps.
const UNBOUNDED: usize = u16::MAX as usize;

/// Bring `w` up to date with `lines` at `width` (0: no width yet). Only lines it has not
/// wrapped yet are wrapped; a new width or a different run of lines starts over.
fn fit(w: &mut Wrapped, lines: &[String], dropped: usize, width: usize) {
    let width = if width == 0 { UNBOUNDED } else { width };
    if w.width != width || w.dropped != dropped || w.done > lines.len() {
        *w = Wrapped { width, dropped, ..Wrapped::default() };
    }
    for line in &lines[w.done..] {
        w.starts.push(w.rows.len());
        w.rows.extend(crate::render::wrap_styled(line, width));
    }
    w.done = lines.len();
}

impl Transcript {
    /// Add finished output, each row closing its own colour. While scrolled back the view
    /// stays on what is being read.
    pub fn push_text(&mut self, text: &str) {
        self.push_text_at(text, None);
    }

    /// [`Transcript::push_text`], noting that the text arrived at `at` (when it is to ink in).
    /// Returns how many lines it added.
    pub fn push_text_at(&mut self, text: &str, at: Option<Instant>) -> usize {
        let new_lines = crate::render::ansi::split_styled_lines(text);
        let added = new_lines.len();
        if let Some(Entry::Plain(tail)) = self.entries.last_mut() {
            tail.extend(new_lines.iter().cloned());
        } else {
            self.entries.push(Entry::Plain(new_lines.clone()));
        }
        self.append_rendered(new_lines, at);
        added
    }

    /// Add a collapsible block with a `summary` header and `body` lines.
    pub fn push_collapsible_at(&mut self, summary: &str, body: &str, collapsed: bool, at: Option<Instant>) -> usize {
        let body_lines = if body.is_empty() { Vec::new() } else { crate::render::ansi::split_styled_lines(body) };
        let entry = Entry::Fold { summary: summary.to_string(), body: body_lines, collapsed };
        let mut rendered = Vec::new();
        push_rendered(&entry, &mut rendered);
        let added = rendered.len();
        self.entries.push(entry);
        self.append_rendered(rendered, at);
        added
    }

    fn append_rendered(&mut self, rendered: Vec<String>, at: Option<Instant>) {
        let w = self.wrapped.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
        let width = w.width;
        fit(w, &self.lines, self.dropped, width);
        let rows_before = w.rows.len();
        let before = self.lines.len();
        self.arrivals.push_back((self.dropped + before, at));
        if self.arrivals.len() > ARRIVALS {
            self.arrivals.pop_front();
        }
        self.lines.extend(rendered);
        fit(w, &self.lines, self.dropped, width);
        if self.scroll > 0 {
            self.scroll += w.rows.len() - rows_before;
        }
        if self.lines.len() > MAX_LINES {
            let drop = self.lines.len() - MAX_LINES;
            let gone = w.starts[drop];
            self.lines.drain(..drop);
            trim_entries(&mut self.entries, drop);
            self.dropped += drop;
            w.rows.drain(..gone);
            w.starts.drain(..drop);
            w.starts.iter_mut().for_each(|s| *s -= gone);
            w.done -= drop;
            w.dropped = self.dropped;
            self.scroll = self.scroll.saturating_sub(gone);
        }
    }

    fn rebuild_lines(&mut self) {
        let rows_before = self.wrapped.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).rows.len();
        self.arrivals.clear();
        self.lines.clear();
        for entry in &self.entries {
            push_rendered(entry, &mut self.lines);
        }
        if self.lines.len() > MAX_LINES {
            let drop = self.lines.len() - MAX_LINES;
            self.lines.drain(..drop);
            trim_entries(&mut self.entries, drop);
            self.dropped += drop;
        }
        let w = self.wrapped.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
        let width = w.width;
        *w = Wrapped { width, dropped: self.dropped, ..Wrapped::default() };
        fit(w, &self.lines, self.dropped, width);
        if self.scroll > 0 {
            self.scroll = (self.scroll + w.rows.len()).saturating_sub(rows_before);
        }
        self.scroll = self.scroll.min(w.rows.len());
    }

    /// Toggle the most recently added collapsible block; returns `true` if one existed.
    pub fn toggle_last_fold(&mut self) -> bool {
        let Some(Entry::Fold { collapsed, .. }) = self.entries.iter_mut().rev().find(|e| matches!(e, Entry::Fold { .. })) else {
            return false;
        };
        *collapsed = !*collapsed;
        self.rebuild_lines();
        true
    }

    /// Toggle the collapsible block whose header is at `visible_row` in a pane `height` rows tall.
    pub fn toggle_fold_at_row(&mut self, visible_row: usize, height: usize) -> bool {
        let line_idx = {
            let w = self.layout(0);
            let (start, end) = self.span(&w, height);
            let blank = height.saturating_sub(end - start);
            if visible_row < blank {
                return false;
            }
            let row_idx = start + (visible_row - blank);
            if row_idx >= end {
                return false;
            }
            w.line_of(row_idx)
        };
        let mut cursor = 0;
        for entry in &mut self.entries {
            let len = entry_len(entry);
            if let Entry::Fold { collapsed, .. } = entry {
                if line_idx == cursor {
                    *collapsed = !*collapsed;
                    self.rebuild_lines();
                    return true;
                }
            }
            cursor += len;
        }
        false
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.arrivals.clear();
        self.dropped += self.lines.len();
        self.lines.clear();
        self.scroll = 0;
        let w = self.wrapped.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
        *w = Wrapped { width: w.width, ..Wrapped::default() };
    }

    /// How many lines were added (not how many rows they take at the pane's width).
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Rows the view is above the end.
    pub fn scrolled(&self) -> usize {
        self.scroll
    }

    /// The rows for the pane's width as of the last frame (`width` 0), or for `width`.
    fn layout(&self, width: usize) -> std::sync::MutexGuard<'_, Wrapped> {
        let mut w = self.wrapped.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let width = if width == 0 { w.width } else { width };
        fit(&mut w, &self.lines, self.dropped, width);
        w
    }

    /// How many rows the lines take at the pane's width.
    fn rows_now(&mut self) -> usize {
        let w = self.wrapped.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
        let width = w.width;
        fit(w, &self.lines, self.dropped, width);
        w.rows.len()
    }

    /// Move the view `by` rows (positive goes back in time) in a pane `height` rows tall.
    pub fn scroll_by(&mut self, by: isize, height: usize) {
        let max = self.rows_now().saturating_sub(height);
        let next = if by >= 0 { self.scroll.saturating_add(by as usize) } else { self.scroll.saturating_sub(by.unsigned_abs()) };
        self.scroll = next.min(max);
    }

    pub fn to_end(&mut self) {
        self.scroll = 0;
    }

    pub fn to_start(&mut self, height: usize) {
        self.scroll = self.rows_now().saturating_sub(height);
    }

    /// Exactly `height` rows: the newest rows (or the stretch scrolled to), the rest blank
    /// above when the conversation is shorter than the pane.
    pub fn window(&self, height: usize) -> Vec<String> {
        let w = self.layout(0);
        let (start, end) = self.span(&w, height);
        let mut rows: Vec<String> = Vec::with_capacity(height);
        rows.resize(height.saturating_sub(end - start), String::new());
        rows.extend(w.rows[start..end].iter().cloned());
        rows
    }

    /// [`Transcript::window`] for a pane `width` columns wide. Lines that were laid out for a
    /// wider pane wrap again here, so a bigger font or a narrower window never cuts the end of
    /// a line off; [`crate::render::truncate_to_width`] only guards what cannot be split.
    pub fn window_cut(&self, height: usize, width: usize) -> Vec<String> {
        let w = self.layout(width.max(1));
        let (start, end) = self.span(&w, height);
        let mut rows: Vec<String> = Vec::with_capacity(height);
        rows.resize(height.saturating_sub(end - start), String::new());
        rows.extend(w.rows[start..end].iter().map(|row| crate::render::truncate_to_width(row, width)));
        rows
    }

    /// The rows [`Transcript::window`] shows, as `start..end`.
    fn span(&self, w: &Wrapped, height: usize) -> (usize, usize) {
        let total = w.rows.len();
        let end = total.saturating_sub(self.scroll.min(total.saturating_sub(height)));
        (end.saturating_sub(height), end)
    }

    /// For each row [`Transcript::window`] gives, how long it has been inking in at `now`: its
    /// piece arrived, then each row starts a short stagger after the one above it (a row whose
    /// turn has not come is at zero, still empty). `None` for a blank row, a row that arrived
    /// with no ink-in, or one that has long finished.
    pub fn ages(&self, height: usize, now: Instant) -> Vec<Option<Duration>> {
        let w = self.layout(0);
        let (start, end) = self.span(&w, height);
        let mut ages = vec![None; height.saturating_sub(end - start)];
        ages.extend((start..end).map(|row| {
            let n = self.dropped + w.line_of(row);
            let &(first, at) = self.arrivals.iter().rev().find(|(first, _)| *first <= n)?;
            let since = now.saturating_duration_since(at?);
            if since >= crate::render::motion::BLOCK_TIME {
                return None;
            }
            let first_row = first.checked_sub(self.dropped).and_then(|line| w.starts.get(line)).copied().unwrap_or(0);
            Some(since.saturating_sub(crate::render::motion::Motion::stagger(row - first_row)))
        }));
        ages
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(n: usize) -> Transcript {
        let mut t = Transcript::default();
        t.push_text(&(1..=n).map(|i| format!("l{i}")).collect::<Vec<_>>().join("\n"));
        t
    }

    #[test]
    fn a_short_conversation_sits_at_the_bottom_of_the_pane() {
        assert_eq!(lines(2).window(4), vec!["", "", "l1", "l2"]);
    }

    #[test]
    fn the_pane_follows_the_end_and_scrolls_back_and_clamps() {
        let mut t = lines(10);
        assert_eq!(t.window(3), vec!["l8", "l9", "l10"]);
        t.scroll_by(4, 3);
        assert_eq!(t.window(3), vec!["l4", "l5", "l6"]);
        t.scroll_by(100, 3);
        assert_eq!(t.window(3), vec!["l1", "l2", "l3"], "stops at the first line");
        t.scroll_by(-100, 3);
        assert_eq!(t.window(3), vec!["l8", "l9", "l10"]);
    }

    #[test]
    fn new_output_does_not_move_a_view_scrolled_back() {
        let mut t = lines(10);
        t.scroll_by(2, 3);
        assert_eq!(t.window(3), vec!["l6", "l7", "l8"]);
        t.push_text("a\nb");
        assert_eq!(t.window(3), vec!["l6", "l7", "l8"]);
        t.to_end();
        assert_eq!(t.window(3), vec!["l10", "a", "b"]);
    }

    #[test]
    fn a_painted_block_keeps_its_colour_on_every_row_and_leaks_none() {
        let mut t = Transcript::default();
        t.push_text("\x1b[31mfailed one\nfailed two\x1b[0m");
        assert_eq!(t.window(2), ["\x1b[31mfailed one\x1b[0m", "\x1b[31mfailed two\x1b[0m"]);
    }

    #[test]
    fn only_rows_that_just_arrived_ink_in_each_a_little_after_the_one_above() {
        use crate::render::motion::{Motion, BLOCK_TIME};
        let mut t = lines(2);
        let t0 = Instant::now();
        assert_eq!(t.push_text_at("a\nb", Some(t0)), 2);
        t.push_text_at("quiet", None);
        let ms = Duration::from_millis;
        assert_eq!(t.ages(6, t0 + ms(50)), [None, None, None, Some(ms(50)), Some(ms(50) - Motion::stagger(1)), None]);
        assert!(t.ages(6, t0 + BLOCK_TIME).iter().all(Option::is_none), "and then never again");
        t.clear();
        assert!(t.ages(3, t0).iter().all(Option::is_none));
    }

    fn plain(rows: &[String]) -> String {
        rows.iter().map(|r| r.trim()).filter(|r| !r.is_empty()).collect::<Vec<_>>().join(" ")
    }

    const SENTENCE: &str = "reading it fails with Operation not permitted and nothing else is lost";

    #[test]
    fn a_narrower_pane_wraps_a_line_instead_of_cutting_it_off() {
        let mut t = Transcript::default();
        t.push_text(SENTENCE);
        assert_eq!(t.window_cut(3, 80), ["", "", SENTENCE]);
        let rows = t.window_cut(8, 20);
        assert!(rows.iter().all(|r| crate::render::display_width(r) <= 20), "{rows:?}");
        assert!(rows.iter().all(|r| !r.contains('…')), "nothing is clipped: {rows:?}");
        assert_eq!(plain(&rows), SENTENCE, "every word is still there, in order");
    }

    #[test]
    fn a_wider_pane_joins_the_rows_back_into_one() {
        let mut t = Transcript::default();
        t.push_text(SENTENCE);
        assert!(t.window_cut(8, 20).iter().filter(|r| !r.is_empty()).count() > 2);
        assert_eq!(t.window_cut(3, 120), ["", "", SENTENCE]);
        assert_eq!(t.window_cut(3, 30).iter().filter(|r| !r.is_empty()).count(), 3);
    }

    #[test]
    fn a_wrapped_row_keeps_the_indent_and_the_colour_of_its_line() {
        let mut t = Transcript::default();
        t.push_text("  \x1b[31mred words that run on past the edge\x1b[0m");
        let rows: Vec<String> = t.window_cut(6, 18).into_iter().filter(|r| !r.is_empty()).collect();
        assert!(rows.len() > 1, "{rows:?}");
        for row in &rows {
            assert!(row.starts_with("  "), "indent kept: {row:?}");
            assert!(row.contains("\x1b[31m") && row.ends_with("\x1b[0m"), "own colour, closed: {row:?}");
        }
    }

    #[test]
    fn scrolling_counts_rows_at_the_current_width_and_clamps_when_it_changes() {
        let mut t = Transcript::default();
        t.push_text(&(1..=10).map(|i| format!("l{i} {SENTENCE}")).collect::<Vec<_>>().join("\n"));
        let narrow = t.window_cut(4, 24).len();
        assert_eq!(narrow, 4);
        t.scroll_by(1000, 4);
        let top = t.window_cut(4, 24);
        assert!(top[0].starts_with("l1 "), "the first line is reachable: {top:?}");
        assert!(t.scrolled() > 10, "rows, not lines: {}", t.scrolled());
        let wide = t.window_cut(4, 200);
        assert!(wide[0].starts_with("l1 ") && wide[3].starts_with("l4 "), "a wider pane clamps the view: {wide:?}");
        t.to_end();
        assert!(t.window_cut(1, 200)[0].starts_with("l10 "));
        t.to_start(4);
        assert!(t.window_cut(4, 200)[0].starts_with("l1 "));
    }

    #[test]
    fn output_arriving_while_scrolled_back_does_not_move_wrapped_rows() {
        let mut t = Transcript::default();
        t.push_text(&(1..=12).map(|i| format!("l{i} {SENTENCE}")).collect::<Vec<_>>().join("\n"));
        t.window_cut(4, 24);
        t.scroll_by(5, 4);
        let seen = t.window_cut(4, 24);
        t.push_text(&format!("new {SENTENCE}\nand more"));
        assert_eq!(t.window_cut(4, 24), seen);
        t.to_end();
        assert_eq!(plain(&t.window_cut(1, 24)), "and more");
    }

    #[test]
    fn rows_of_one_arrival_ink_in_one_after_the_other_even_when_they_wrap() {
        use crate::render::motion::Motion;
        let mut t = Transcript::default();
        let t0 = Instant::now();
        t.push_text_at(SENTENCE, Some(t0));
        t.window_cut(5, 24);
        let ms = Duration::from_millis;
        let ages = t.ages(5, t0 + ms(60));
        assert_eq!(ages[..2], [None, None]);
        assert_eq!(ages[2], Some(ms(60)));
        assert_eq!(ages[3], Some(ms(60).saturating_sub(Motion::stagger(1))));
        assert_eq!(ages[4], Some(ms(60).saturating_sub(Motion::stagger(2))));
    }

    #[test]
    fn dropping_the_oldest_and_clearing_keep_the_wrapped_rows_right() {
        let mut t = Transcript::default();
        t.push_text(SENTENCE);
        t.window_cut(5, 20);
        t.scroll_by(1, 2);
        t.push_text(&"x y z\n".repeat(MAX_LINES));
        assert_eq!(t.len(), MAX_LINES);
        assert_eq!(t.window_cut(2, 9), ["x y z", "x y z"], "the line being read was dropped: the view rests at the oldest");
        t.to_end();
        assert_eq!(t.window_cut(2, 9), ["x y z", ""], "the text ended with a newline");
        assert_eq!(t.scrolled(), 0);
        t.clear();
        assert_eq!(t.window_cut(2, 9), ["", ""]);
        t.push_text("after the clear");
        assert_eq!(plain(&t.window_cut(5, 9)), "after the clear");
    }

    #[test]
    fn the_oldest_lines_go_first_when_it_gets_long() {
        let mut t = Transcript::default();
        t.push_text(&"x\n".repeat(MAX_LINES + 50));
        assert_eq!(t.len(), MAX_LINES);
    }

    #[test]
    fn collapsible_blocks_toggle_by_key_and_by_header_row() {
        let mut t = Transcript::default();
        t.push_text("before");
        t.push_collapsible_at("tool output", "line 1\nline 2\nline 3", true, None);
        t.push_text("after");
        assert_eq!(t.window_cut(5, 40), vec!["", "", "before", "▸ tool output (3 lines)", "after"]);
        assert!(t.toggle_last_fold());
        assert_eq!(
            t.window_cut(7, 40),
            vec!["", "before", "▾ tool output", "line 1", "line 2", "line 3", "after"]
        );
        assert!(t.toggle_fold_at_row(2, 7));
        assert_eq!(t.window_cut(5, 40), vec!["", "", "before", "▸ tool output (3 lines)", "after"]);
        assert!(!t.toggle_fold_at_row(4, 5));
    }

    #[test]
    fn opening_a_fold_while_scrolled_up_keeps_its_header_where_it_was() {
        let mut t = Transcript::default();
        t.push_text("before");
        t.push_collapsible_at("tool output", "line 1\nline 2\nline 3", true, None);
        t.push_text(&"after\n".repeat(10));
        t.scroll_by(9, 3);
        let before = t.window_cut(3, 40);
        let at = before.iter().position(|r| r.starts_with("▸ tool output")).unwrap_or_else(|| panic!("header shown: {before:?}"));
        assert!(t.toggle_fold_at_row(at, 3));
        assert_eq!(t.window_cut(3, 40)[at], "▾ tool output", "the header stays put");
    }
}
