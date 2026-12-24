use crossterm::event::{KeyCode, KeyEvent};

use super::Key;
use crate::views::interactive::ctrl;

impl Key {
    pub(super) fn of(key: &KeyEvent) -> Option<Self> {
        Some(match key.code {
            KeyCode::Char('c') if ctrl(key) => Self::Interrupt,
            KeyCode::Char('d') if ctrl(key) => Self::Cancel,
            KeyCode::Char('p') if ctrl(key) => Self::Up,
            KeyCode::Char('n') if ctrl(key) => Self::Down,
            KeyCode::Char(_) if ctrl(key) => return None,
            KeyCode::Char(c) => Self::Char(c),
            KeyCode::Up => Self::Up,
            KeyCode::Down => Self::Down,
            KeyCode::Left => Self::Left,
            KeyCode::Right => Self::Right,
            KeyCode::PageUp => Self::PageUp,
            KeyCode::PageDown => Self::PageDown,
            KeyCode::Enter => Self::Enter,
            KeyCode::Esc => Self::Cancel,
            KeyCode::Backspace => Self::Backspace,
            _ => return None,
        })
    }
}
