//! The keyboard on the card that waits on the person (the AI's questions, a form, an
//! approval). Tab and Shift-Tab reach its choice rows and buttons like every other stop in the
//! window (see [`crate::focus`]); here, Up and Down move between the choices and the message
//! box, Space or Enter picks the one with the ring, and Alt-Left goes back to the question
//! before.

use gpui::{
    prelude::*, App, Context, Div, FocusHandle, Focusable, KeyDownEvent, Keystroke, Modifiers,
    Stateful, Window,
};
use turnout_core::domain::asks::ApprovalAnswer;

use crate::window::Workspace;

/// The key that goes back to the question before, as the Back button shows it.
pub fn back_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌥←"
    } else {
        "Alt←"
    }
}

/// The focus handles of the question card's choice rows, kept so Up and Down can move between
/// them. The card's buttons are stops of their own ([`crate::ui::Button`]).
pub(crate) struct CardRows {
    rows: Vec<FocusHandle>,
}

impl CardRows {
    pub(crate) fn new() -> Self {
        Self { rows: Vec::new() }
    }

    /// Makes room for `n` choice rows.
    pub(crate) fn fit(&mut self, n: usize, cx: &mut App) {
        while self.rows.len() < n {
            self.rows.push(cx.focus_handle().tab_stop(true));
        }
    }

    /// Row `i`'s handle.
    pub(crate) fn row(&self, i: usize) -> Option<&FocusHandle> {
        self.rows.get(i)
    }

    /// Whether `focus` is one of the rows.
    fn has(&self, focus: &FocusHandle) -> bool {
        self.rows.contains(focus)
    }

    /// Choice row `i` as a stop for Tab, ringed as every stop is when the keyboard put it
    /// there.
    fn stop(&self, el: Stateful<Div>, i: usize) -> Stateful<Div> {
        match self.row(i) {
            Some(focus) => el.track_focus(focus).focus_visible(crate::ui::focus_ring),
            None => el,
        }
    }
}

/// Where Up or Down goes from row `at` of `rows`, the message box being one below the last
/// row (`rows`); `None` when the key does nothing there.
pub(crate) fn row_step(rows: usize, at: usize, down: bool) -> Option<usize> {
    match down {
        true if at < rows => Some(at + 1),
        false if at > 0 => Some(at - 1),
        _ => None,
    }
}

/// What had the keyboard when the card turned to another question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// The message box, where a question's own answer is typed.
    MessageBox,
    /// The title, being renamed.
    Title,
    /// One of the card's choice rows.
    Row,
    /// Anything else: one of the card's buttons, or the window after a click on the card.
    Other,
}

/// Whether the message box takes the keyboard once the card shows another question: unless
/// it has it already (or the title being renamed has), so no row or button of the old question
/// keeps it.
pub(crate) fn to_box_after_turn(held: Option<Held>) -> bool {
    !matches!(held, Some(Held::MessageBox | Held::Title))
}

impl Workspace {
    /// Cmd-Enter (Ctrl-Enter), the yes to what the card asks: allows the command once, or takes
    /// the answer. One press says one yes. Held down, it would go on to allow the next command
    /// the moment it shows, unread. True when `e` is that key.
    ///
    /// It is heard here rather than bound to an action, which isn't told whether the key is held.
    pub(crate) fn yes_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if e.keystroke.key != "enter" || e.keystroke.modifiers != Modifiers::secondary_key(cx) {
            return false;
        }
        // The card is behind what is open then, or on another page: nobody says yes to what they
        // can't see.
        let behind = self.steering().is_some() || !self.card_on_screen();
        if behind || self.steer_view.repeats(e) {
            return true;
        }
        if self.session.approval.is_some() {
            self.approve(ApprovalAnswer::Once, cx);
        } else {
            self.next_question(cx);
        }
        true
    }

    /// How many rows the question on screen has: its choices, and the row for an answer of
    /// one's own when it takes one.
    pub(crate) fn rows_shown(&self) -> usize {
        self.session
            .questions
            .as_ref()
            .and_then(|qs| qs.questions.get(self.page))
            .map_or(0, |q| q.choices.len() + usize::from(q.other))
    }

    /// A key the card takes before the message box does: Alt-Left goes back a question, Up
    /// and Down move between its choices (from the box only while it holds one line). True
    /// when the card took it.
    pub(crate) fn card_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.session.questions.is_none() || !self.card_on_screen() {
            return false;
        }
        let m = key.modifiers;
        if key.key == "left" && m.alt && !(m.control || m.platform || m.shift) {
            if self.page == 0 {
                return false;
            }
            self.go_to_question(self.page - 1, cx);
            return true;
        }
        if m.modified() || !matches!(key.key.as_str(), "up" | "down") {
            return false;
        }
        let rows = self.rows_shown();
        if rows == 0 {
            return false;
        }
        let down = key.key == "down";
        let composer = self.composer.read(cx).focus_handle(cx);
        let focused = window.focused(cx);
        // From the box, or from the window itself after a click on the card's background.
        let in_box = |f: &FocusHandle| *f == composer || *f == self.focus_handle(cx);
        let at = match &focused {
            Some(f) if in_box(f) => {
                if self.composer.read(cx).text().contains('\n') {
                    return false;
                }
                rows
            }
            Some(f) => match (0..rows).find(|&i| self.card_rows.row(i) == Some(f)) {
                Some(i) => i,
                None => return false,
            },
            None => rows,
        };
        let Some(to) = row_step(rows, at, down) else {
            // Down in the box is the box's own; Up on the first row stays there.
            return at != rows;
        };
        let target = if to == rows {
            Some(composer)
        } else {
            self.card_rows.row(to).cloned()
        };
        if let Some(target) = target {
            window.focus(&target, cx);
        }
        self.reveal_focused(window, cx);
        true
    }

    /// Choice row `i` of the card, scrolled into view when the keyboard reaches it, with as much
    /// of the question over it as there's room for.
    pub(crate) fn card_row(&self, el: Stateful<Div>, i: usize) -> Stateful<Div> {
        let reveals = self
            .card_rows
            .row(i)
            .map(|own| self.reveals(own, &self.card_scroll.handle, true));
        self.card_rows.stop(el, i).children(reveals)
    }

    /// Shows question `to` again, its answer kept, when it was reached before.
    pub(crate) fn go_to_question(&mut self, to: usize, cx: &mut Context<Self>) {
        if to > self.reached || to == self.page || self.session.questions.is_none() {
            return;
        }
        self.page = to;
        self.show_typed(cx);
    }

    /// Once another question shows (Next, Skip, Back, Alt-Left), whatever on the card had the
    /// keyboard gives it to the message box, so the new question can be typed at once. A row
    /// or button keeps its place from one question to the next, so keeping the keyboard there
    /// would aim the next Enter at the new question's button in that place: Skip's place holds
    /// Decline on a needed field, which declines the whole form. (A row, button or card that
    /// is no longer drawn at all gives it back through [`Workspace::focus_lost`].)
    pub(crate) fn release_card_rows(&mut self, window: &mut Window, cx: &mut App) {
        if !std::mem::take(&mut self.card_moved) {
            return;
        }
        let composer = self.composer.read(cx).focus_handle(cx);
        let held = window.focused(cx).map(|f| {
            if f == composer {
                Held::MessageBox
            } else if self
                .title_edit
                .as_ref()
                .is_some_and(|(field, _)| field.read(cx).focus_handle(cx) == f)
            {
                Held::Title
            } else if self.card_rows.has(&f) {
                Held::Row
            } else {
                Held::Other
            }
        });
        if to_box_after_turn(held) {
            window.focus(&composer, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_card_gives_the_keyboard_to_the_message_box() {
        // Enter on Skip, Next or Back leaves that button with the keyboard; the button in its
        // place on the next question (Decline on a needed field) must not take the next Enter.
        assert!(to_box_after_turn(Some(Held::Other)));
        assert!(to_box_after_turn(Some(Held::Row)));
        assert!(to_box_after_turn(None));
        assert!(!to_box_after_turn(Some(Held::MessageBox)));
        assert!(!to_box_after_turn(Some(Held::Title)), "a rename keeps its field");
    }

    #[test]
    fn up_and_down_move_between_rows_and_the_box() {
        assert_eq!(row_step(3, 3, false), Some(2), "Up from the box is the last row");
        assert_eq!(row_step(3, 2, true), Some(3), "Down from the last row is the box");
        assert_eq!(row_step(3, 0, false), None);
        assert_eq!(row_step(3, 3, true), None, "Down in the box leaves it to the box");
        assert_eq!(row_step(3, 1, true), Some(2));
    }
}
