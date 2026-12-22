//! Where typing goes. The composer keeps the keyboard while the conversation shows: a click on
//! the conversation, closing Settings, a new session or a menu shutting hand it back, so typing
//! never goes nowhere. Tab and Shift-Tab step through the composer and the buttons, as in any
//! window; a button reached with Tab keeps the keyboard until the mouse is used again.

use gpui::{App, Context, Focusable, KeyBinding, Window};

use crate::window::{Centre, Workspace};

#[allow(clippy::disallowed_types, missing_docs)]
mod keys {
    use gpui::actions;

    actions!(turnout_focus, [FocusNext, FocusPrevious]);
}
pub use keys::{FocusNext, FocusPrevious};

/// Binds Tab and Shift-Tab in the window.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, Some("Turnout")),
        KeyBinding::new("shift-tab", FocusPrevious, Some("Turnout")),
    ]);
}

impl Workspace {
    /// Gives the composer the keyboard when nothing that takes typing has it: nothing is
    /// focused, the window itself is (a click on the conversation), or a button is after a
    /// click. A button reached with Tab, and the title being renamed, keep it.
    /// While Settings or Changes hide the composer, the window itself keeps the keyboard, so
    /// its keys (Esc to go back) still reach it.
    pub(crate) fn keep_typing_target(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome {
            return;
        }
        let composer = self.composer.read(cx).focus_handle(cx);
        let focused = window.focused(cx);
        if self.centre != Centre::Conversation {
            if focused.is_none() || focused.as_ref() == Some(&composer) {
                window.focus(&self.focus_handle(cx), cx);
            }
            return;
        }
        match focused {
            Some(f) if f == composer => return,
            Some(f)
                if self
                    .title_edit
                    .as_ref()
                    .is_some_and(|(field, _)| field.read(cx).focus_handle(cx) == f) =>
            {
                return
            }
            Some(f) if f != self.focus_handle(cx) && window.last_input_was_keyboard() => return,
            _ => {}
        }
        window.focus(&composer, cx);
    }

    /// Tab: the next button, or the composer.
    pub(crate) fn focus_next(
        &mut self,
        _: &FocusNext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus_next(cx);
    }

    /// Shift-Tab: the button before, or the composer.
    pub(crate) fn focus_previous(
        &mut self,
        _: &FocusPrevious,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus_prev(cx);
    }
}
