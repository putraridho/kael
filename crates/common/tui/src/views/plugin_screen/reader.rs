//! A text on a page that the person has to have seen in full before they can say yes to it.

use std::cell::{Cell, RefCell};

use crossterm::event::{KeyCode, KeyEvent};

use crate::render::look::Look;
use crate::render::truncate_to_width;

#[derive(Default)]
pub(super) struct Reader {
    pub scroll: Cell<usize>,
    /// How many of the rows were on the screen, from the first one on. The person can say yes
    /// once all were, since what the plugin runs may stand in any of them.
    pub read: Cell<usize>,
    /// The rows at this width, so that a long text is wrapped once.
    rows: RefCell<Option<(usize, Vec<String>)>>,
    /// How many rows there was room for.
    room: Cell<usize>,
    /// The person scrolled since the text, or what came of an answer, is on the screen.
    pub has_moved: Cell<bool>,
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
        self.read.set(0);
        self.has_moved.set(false);
    }

    /// Whether every row was on the screen.
    pub fn is_read(&self) -> bool {
        self.rows.borrow().as_ref().is_some_and(|(_, rows)| self.read.get() >= rows.len())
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
            self.read.set(0);
            *kept = Some((width, rows()));
        }
        let rows = kept.as_ref().map(|(_, rows)| rows.as_slice()).unwrap_or_default();
        let from = self.scroll.get().min(rows.len().saturating_sub(room.max(1)));
        self.scroll.set(from);
        self.room.set(room);
        let to = (from + room).min(rows.len());
        if from <= self.read.get() {
            self.read.set(self.read.get().max(to));
        }
        let is_cut = rows.len() > room;
        let place = format!("{}–{to} of {}", from + 1, rows.len());
        let under = match yes {
            _ if room == 0 && !rows.is_empty() => lk.decide(&truncate_to_width("Make the window higher to read this", width)),
            _ if !is_cut => String::new(),
            Some(yes) if self.read.get() < rows.len() => lk.decide(&truncate_to_width(&format!("{place} · read it all to {yes}"), width)),
            _ => lk.faint(&place),
        };
        Shown { body: rows[from.min(to)..to].to_vec(), under, is_cut }
    }
}
