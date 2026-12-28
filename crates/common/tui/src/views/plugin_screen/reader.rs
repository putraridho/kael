//! A text on a page that the person has to have seen in full before they can say yes to it.

use std::cell::{Cell, RefCell};
use std::ops::Range;

use crossterm::event::{KeyCode, KeyEvent};

use crate::render::look::Look;
use crate::render::{display_width, truncate_to_width};

#[derive(Default)]
pub(super) struct Reader {
    pub scroll: Cell<usize>,
    /// The rows that weren't on the screen yet. The person can say yes once there is none, since what
    /// the plugin runs may stand in any of them.
    pub unread: RefCell<Vec<Range<usize>>>,
    /// The rows at this width, so that a long text is wrapped once.
    rows: RefCell<Option<(usize, Vec<String>)>>,
    /// How many rows there was room for.
    room: Cell<usize>,
    /// The person scrolled since the text, or what came of an answer, is on the screen.
    pub has_moved: Cell<bool>,
}

/// `3–12`, or `3` for a single row, counted from 1.
fn said(rows: &Range<usize>) -> String {
    if rows.len() == 1 { rows.end.to_string() } else { format!("{}–{}", rows.start + 1, rows.end) }
}

/// The first of `wordings` that fits, or as much of the last one as does.
fn fitting<const N: usize>(width: usize, wordings: [String; N]) -> String {
    wordings.iter().find(|text| display_width(text) <= width).cloned().unwrap_or_else(|| wordings.last().map(|text| truncate_to_width(text, width)).unwrap_or_default())
}

/// The rows that fit, what stands under them, and whether there are more.
pub(super) struct Shown {
    pub body: Vec<String>,
    pub under: String,
    pub is_cut: bool,
}

impl Reader {
    /// Another text is on the screen, or the same one with other rows.
    pub fn turned(&self) {
        self.scroll.set(0);
        self.rows.replace(None);
        self.has_moved.set(false);
    }

    /// Whether every row was on the screen.
    pub fn is_read(&self) -> bool {
        self.rows.borrow().is_some() && self.unread.borrow().is_empty()
    }

    /// The rows from `from` up to `to` are on the screen.
    fn saw(&self, from: usize, to: usize) {
        let left = |part: &Range<usize>| [part.start..part.end.min(from), part.start.max(to)..part.end];
        let mut unread = self.unread.borrow_mut();
        *unread = unread.iter().flat_map(left).filter(|part| !part.is_empty()).collect();
    }

    /// A page down shows the rows after the ones that were on the screen, and none is skipped. Where none
    /// was, the first key only makes room for them: see [`Told::beside`](super::draw::Told::beside).
    pub fn key(&self, k: &KeyEvent) {
        let (at, page) = (self.scroll.get(), self.room.get().clamp(1, 10));
        let to = match k.code {
            KeyCode::Up => at.saturating_sub(1),
            KeyCode::Down => at.saturating_add(1),
            KeyCode::PageUp => at.saturating_sub(page),
            KeyCode::PageDown => at.saturating_add(page),
            KeyCode::Home => 0,
            KeyCode::End => usize::MAX,
            _ => return,
        };
        let is_cut = self.rows.borrow().as_ref().is_some_and(|(_, rows)| rows.len() > self.room.get());
        self.has_moved.set(self.has_moved.get() || is_cut);
        if !is_cut || self.room.get() > 0 {
            self.scroll.set(to);
        }
    }

    /// The part of `rows` that fits in `room`. `yes`: what reading it all is for, when it is for
    /// something.
    pub fn shown(&self, rows: impl FnOnce() -> Vec<String>, width: usize, room: usize, yes: Option<&str>, lk: &Look) -> Shown {
        let mut kept = self.rows.borrow_mut();
        if kept.as_ref().is_none_or(|(wide, _)| *wide != width) {
            let rows = rows();
            self.unread.replace(std::iter::once(0..rows.len()).filter(|all| !all.is_empty()).collect());
            *kept = Some((width, rows));
        }
        let rows = kept.as_ref().map(|(_, rows)| rows.as_slice()).unwrap_or_default();
        let from = self.scroll.get().min(rows.len().saturating_sub(room.max(1)));
        self.scroll.set(from);
        self.room.set(room);
        let to = (from + room).min(rows.len());
        if from < to {
            self.saw(from, to);
        }
        let is_cut = rows.len() > room;
        let place = format!("{}–{to} of {}", from + 1, rows.len());
        let under = match yes {
            _ if room == 0 && !rows.is_empty() => lk.decide(&truncate_to_width("Make the window higher to read this", width)),
            _ if !is_cut => String::new(),
            Some(yes) => match self.unread.borrow().first() {
                Some(skipped) if skipped.start < from => {
                    let skipped = said(skipped);
                    lk.decide(&fitting(width, [format!("{place} · {skipped} unread: read it all to {yes}"), format!("{}–{to} · read {skipped} first to {yes}", from + 1), format!("read {skipped} first to {yes}")]))
                }
                Some(_) => lk.decide(&fitting(width, [format!("{place} · read it all to {yes}"), format!("read it all to {yes}")])),
                None => lk.faint(&place),
            },
            None => lk.faint(&place),
        };
        Shown { body: rows[from.min(to)..to].to_vec(), under, is_cut }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::style::Style;

    #[test]
    fn a_narrow_row_says_too_which_rows_are_unread_and_what_reading_them_is_for() {
        let reader = Reader::default();
        let rows = |of: usize| move || vec!["row".to_string(); of];
        let under = |of, width, yes| reader.shown(rows(of), width, 7, Some(yes), &Look::new(Style::off())).under;
        assert_eq!(under(135, 40, "update it"), "1–7 of 135 · read it all to update it");
        reader.scroll.set(usize::MAX);
        assert_eq!(under(135, 40, "update it"), "129–135 · read 8–128 first to update it");
        reader.turned();
        assert_eq!(under(135, 60, "add it"), "1–7 of 135 · read it all to add it");
        reader.scroll.set(usize::MAX);
        assert_eq!(under(135, 60, "add it"), "129–135 of 135 · 8–128 unread: read it all to add it");
        reader.turned();
        under(12_000, 40, "delete it");
        reader.scroll.set(usize::MAX);
        assert_eq!(under(12_000, 40, "delete it"), "read 8–11993 first to delete it");
        assert!(!reader.is_read());
    }
}
