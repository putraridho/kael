//! A picker open over the full screen (`/model`, `/mode`, …) and the screen-wide shortcuts:
//! Ctrl-P opens the command menu, Ctrl-N starts a new session, Ctrl-T watches the worker that
//! needs the person (else the newest) and, from a worker's view, goes to the next one that
//! needs them or back. Choosing in a picker sends the line a person would type (`/model claude`), so it
//! runs exactly what typing it runs (`/agents` from `/settings` opens the list as typing it does). Inline the picker's sheet is printed instead.

use super::*;
use crate::input::picker::{Picked, PickerState};
use crate::render::picker::{PickAction, Picker};

impl App {
    /// A picker from a command: open over the full screen, else its sheet printed.
    pub(super) fn open_picker(&mut self, picker: Picker, text: String) -> Vec<Action> {
        if !self.fullscreen {
            return self.open_sheet(text);
        }
        self.sheet = None;
        self.picker = Some(PickerState::new(picker));
        Vec::new()
    }

    /// A key while a picker is open; `None` when none is, or when it closed and the key goes
    /// on to the box.
    pub(super) fn picker_key(&mut self, k: &KeyEvent) -> Option<Vec<Action>> {
        let picked = self.picker.as_mut()?.on_key(k);
        Some(match picked {
            Picked::Pass => {
                self.picker = None;
                return None;
            }
            Picked::Stay => Vec::new(),
            Picked::Close => {
                self.picker = None;
                Vec::new()
            }
            Picked::Act(PickAction::Run(line)) => {
                self.picker = None;
                if let Some(opened) = self.agents_command(&line) {
                    return Some(opened);
                }
                vec![Action::Submit(line)]
            }
            Picked::Act(PickAction::Type(text)) => {
                self.picker = None;
                self.editor.set(&text);
                self.edited();
                Vec::new()
            }
        })
    }

    /// Ctrl-P, Ctrl-N and Ctrl-T; `None` for any other key, and for one the person bound
    /// to something else.
    pub(super) fn shortcut_key(&mut self, k: &KeyEvent) -> Option<Vec<Action>> {
        if !ctrl(k) || alt(k) || self.keymap.action(k).is_some() {
            return None;
        }
        match k.code {
            KeyCode::Char('p') if self.editor.is_empty() => {
                self.editor.insert_char('/');
                self.edited();
                Some(Vec::new())
            }
            KeyCode::Char('n') => Some(vec![Action::Submit("/new".into())]),
            KeyCode::Char('t') if self.fullscreen => {
                if self.worker_view.is_none() {
                    self.watch_next_worker();
                    return Some(Vec::new());
                }
                match self.needs_you().first().map(|n| n.worker().id.clone()) {
                    Some(id) => self.open_worker(&id),
                    None => self.worker_view = None,
                }
                Some(Vec::new())
            }
            _ => None,
        }
    }
}
