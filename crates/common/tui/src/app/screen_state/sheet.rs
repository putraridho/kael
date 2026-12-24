//! A report or setting sheet (`/cost`, `/context`, `/why`, `/config`, `/status`, `/model`, …)
//! open over the full screen: drawn as a centred box over the dimmed screen until Esc or `q`
//! closes it, which puts the screen back as it was. The arrows and the page keys scroll a sheet
//! taller than the screen; any other key closes it and then does what it always does, so
//! nothing typed is lost. Inline, the sheet is printed into the scrollback instead.

use super::*;

/// The open sheet: its rows (each standing on its own, see
/// [`crate::render::ansi::split_styled_lines`]) and how far it is scrolled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSheet {
    pub rows: Vec<String>,
    /// The first row shown.
    pub scroll: usize,
    /// Rows of the sheet the screen showed at the last draw: how far a page scrolls and how far
    /// down the last row can come.
    pub page: usize,
}

impl OpenSheet {
    pub fn new(text: &str) -> Self {
        let mut rows = crate::render::ansi::split_styled_lines(text);
        while rows.last().is_some_and(|r| crate::render::strip_ansi(r).trim().is_empty()) {
            rows.pop();
        }
        Self { rows, scroll: 0, page: usize::MAX }
    }

    /// The furthest it scrolls: the last row at the bottom of the box.
    pub fn max_scroll(&self) -> usize {
        self.rows.len().saturating_sub(self.page.max(1))
    }

    /// Scroll by `by` rows (positive goes down the sheet), within the sheet.
    pub fn scroll_by(&mut self, by: isize) {
        let to = if by >= 0 { self.scroll.saturating_add(by.unsigned_abs()) } else { self.scroll.saturating_sub(by.unsigned_abs()) };
        self.scroll = to.min(self.max_scroll());
    }
}

impl App {
    /// A sheet from a command: over the screen in the full-screen layout, else printed (and a
    /// blank line after it, as all command output has).
    pub(super) fn open_sheet(&mut self, text: String) -> Vec<Action> {
        if self.fullscreen {
            self.sheet = Some(OpenSheet::new(&text));
            return Vec::new();
        }
        vec![Action::Print(text), Action::Print(String::new())]
    }

    /// A key while a sheet is open: `Some` when the sheet took it, `None` when it closed and the
    /// key goes on to the screen below.
    pub(super) fn sheet_key(&mut self, k: &KeyEvent) -> Option<Vec<Action>> {
        let sheet = self.sheet.as_mut()?;
        let page = sheet.page.clamp(1, sheet.rows.len().max(1)) as isize;
        match k.code {
            KeyCode::Esc => self.sheet = None,
            KeyCode::Char('q') if k.modifiers.difference(KeyModifiers::SHIFT).is_empty() => self.sheet = None,
            KeyCode::Char('c') if ctrl(k) => self.sheet = None,
            KeyCode::Up => sheet.scroll_by(-1),
            KeyCode::Down => sheet.scroll_by(1),
            KeyCode::PageUp => sheet.scroll_by(-page),
            KeyCode::PageDown => sheet.scroll_by(page),
            KeyCode::Home => sheet.scroll = 0,
            KeyCode::End => sheet.scroll = sheet.max_scroll(),
            _ => {
                self.sheet = None;
                return None;
            }
        }
        Some(Vec::new())
    }
}
