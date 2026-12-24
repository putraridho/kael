//! The cursor over a list, the page of it shown, and the typed filter that narrows it: the
//! navigation every list shares (the pickers, `/resume`, `/mcp`, `/skill`, the STOP menu).
//! Pure: callers say how long the list is and how many rows show.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// The selected row and the first row of the page shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ListCursor {
    pub selected: usize,
    pub offset: usize,
}

impl ListCursor {
    /// A cursor on row `selected`.
    pub fn at(selected: usize) -> Self {
        Self { selected, offset: 0 }
    }

    /// Move `by` rows (negative is up) over `len` rows, stopping at either end.
    pub fn step(&mut self, by: isize, len: usize) {
        self.selected = self.selected.saturating_add_signed(by).min(len.saturating_sub(1));
    }

    /// Move for a navigation key (↑↓, Ctrl-P/N, PgUp/PgDn, Home/End) over `len` rows of which
    /// `page` are shown. `true` when the key was a navigation key.
    pub fn key(&mut self, k: &KeyEvent, len: usize, page: usize) -> bool {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let page = page.max(1) as isize;
        match k.code {
            KeyCode::Up => self.step(-1, len),
            KeyCode::Char('p') if ctrl => self.step(-1, len),
            KeyCode::Down => self.step(1, len),
            KeyCode::Char('n') if ctrl => self.step(1, len),
            KeyCode::PageUp => self.step(-page, len),
            KeyCode::PageDown => self.step(page, len),
            KeyCode::Home => self.selected = 0,
            KeyCode::End => self.step(isize::MAX, len),
            _ => return false,
        }
        self.keep(len, page as usize);
        true
    }

    /// Back to the top (the list changed under the cursor).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Keep the cursor inside `len` rows and on the page of `page` rows.
    pub fn keep(&mut self, len: usize, page: usize) {
        let page = page.max(1);
        self.selected = self.selected.min(len.saturating_sub(1));
        if len <= page {
            self.offset = 0;
        } else if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + page {
            self.offset = self.selected + 1 - page;
        }
        self.offset = self.offset.min(len.saturating_sub(page));
    }

    /// The rows of the page, once the cursor is kept on it.
    pub fn window(&self, len: usize, page: usize) -> std::ops::Range<usize> {
        let mut c = *self;
        c.keep(len, page);
        c.offset..(c.offset + page.max(1)).min(len)
    }
}

/// A list narrowed by what was typed: changing the filter puts the cursor back on the first
/// match.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilteredCursor {
    pub filter: String,
    pub cursor: ListCursor,
}

impl FilteredCursor {
    pub fn push(&mut self, c: char) {
        self.filter.push(c);
        self.cursor.reset();
    }

    /// Take back the last letter; `false` when there was none.
    pub fn pop(&mut self) -> bool {
        let popped = self.filter.pop().is_some();
        if popped {
            self.cursor.reset();
        }
        popped
    }

    /// Clear the filter; `false` when it was already empty.
    pub fn clear(&mut self) -> bool {
        if self.filter.is_empty() {
            return false;
        }
        self.filter.clear();
        self.cursor.reset();
        true
    }

    pub fn selected(&self) -> usize {
        self.cursor.selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn the_list_cursor_moves_pages_and_stays_on_the_page() {
        let mut c = ListCursor::default();
        assert!(c.key(&plain(KeyCode::Down), 10, 3));
        assert!(c.key(&plain(KeyCode::Down), 10, 3));
        assert!(c.key(&plain(KeyCode::Down), 10, 3));
        assert_eq!((c.selected, c.offset), (3, 1));
        c.key(&plain(KeyCode::End), 10, 3);
        assert_eq!((c.selected, c.offset), (9, 7));
        assert_eq!(c.window(10, 3), 7..10);
        c.key(&plain(KeyCode::PageUp), 10, 3);
        assert_eq!((c.selected, c.offset), (6, 6));
        c.key(&plain(KeyCode::Home), 10, 3);
        assert_eq!((c.selected, c.offset), (0, 0));
        assert!(c.key(&KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL), 10, 3));
        assert_eq!(c.selected, 1, "Ctrl-N moves down");
        assert!(!c.key(&plain(KeyCode::Char('x')), 10, 3), "not a navigation key");
        c.key(&plain(KeyCode::Up), 0, 3);
        assert_eq!(c.window(0, 3), 0..0, "an empty list has no page");
    }

    #[test]
    fn changing_the_filter_puts_the_cursor_on_the_first_match() {
        let mut f = FilteredCursor { cursor: ListCursor::at(4), ..FilteredCursor::default() };
        f.push('a');
        assert_eq!((f.filter.as_str(), f.selected()), ("a", 0));
        f.cursor.step(2, 5);
        assert!(f.pop());
        assert_eq!(f.selected(), 0);
        assert!(!f.pop(), "nothing left to take back");
        assert!(!f.clear());
    }
}
