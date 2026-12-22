//! Where typing goes. The composer keeps the keyboard while the conversation shows: a click on
//! the conversation, closing Settings, a new session or a menu shutting hand it back, so typing
//! never goes nowhere. Tab and Shift-Tab step through the composer and the buttons, as in any
//! window; a button reached with Tab keeps the keyboard until the mouse is used again, scrolls
//! into view if it was out of sight, and Esc gives the keyboard back to the composer. A stop
//! that stops being drawn (a card that went away) gives it back too.

use gpui::prelude::*;
use gpui::{
    canvas, App, Bounds, Context, Div, ElementId, FocusHandle, Focusable, KeyBinding, Pixels,
    ScrollHandle, Stateful, Window,
};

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

/// What is open when Esc is pressed, for [`esc_step`].
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct EscOpen {
    /// A button (reached with Tab, or clicked) had the keyboard and gave it back to the
    /// composer.
    pub button: bool,
    /// The title is being renamed.
    pub rename: bool,
    /// A picture preview shows.
    pub preview: bool,
    /// A menu shows.
    pub menu: bool,
    /// Settings or Changes shows in place of the conversation.
    pub page: bool,
}

/// What one Esc does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EscStep {
    /// Only gives the keyboard back to the composer (done already).
    ToBox,
    EndRename,
    ClosePreview,
    CloseMenu,
    /// Back to the conversation from Settings or Changes.
    ClosePage,
    StopTurn,
}

/// What Esc does: the innermost thing open shuts, so one press closes Settings (or its open
/// menu first) whatever has the keyboard. Only in the conversation does Esc on a button just
/// give the keyboard back to the composer, rather than stopping the turn.
pub(crate) fn esc_step(open: EscOpen) -> EscStep {
    if open.rename {
        EscStep::EndRename
    } else if open.preview {
        EscStep::ClosePreview
    } else if open.menu {
        EscStep::CloseMenu
    } else if open.page {
        EscStep::ClosePage
    } else if open.button {
        EscStep::ToBox
    } else {
        EscStep::StopTurn
    }
}

/// What a button can be scrolled into view in.
pub(crate) trait Scrolls: Clone + 'static {
    /// The box it shows in.
    fn view(&self) -> Bounds<Pixels>;
    /// How far its top is from the view's, less than nothing once it is scrolled down.
    fn offset(&self) -> Pixels {
        gpui::px(0.0)
    }
    /// Scrolls by `by`, up when it is more than nothing, as far as there is something.
    fn nudge(&self, by: Pixels);
}

impl Scrolls for ScrollHandle {
    fn view(&self) -> Bounds<Pixels> {
        self.bounds()
    }

    fn offset(&self) -> Pixels {
        ScrollHandle::offset(self).y
    }

    fn nudge(&self, by: Pixels) {
        let (now, most) = (ScrollHandle::offset(self), self.max_offset().y.max(gpui::px(0.0)));
        self.set_offset(gpui::point(now.x, (now.y + by).clamp(-most, gpui::px(0.0))));
    }
}

/// What is always in view, as in a header, has nothing to scroll.
#[derive(Clone)]
pub(crate) struct InView;

impl Scrolls for InView {
    fn view(&self) -> Bounds<Pixels> {
        Bounds::default()
    }

    fn nudge(&self, _: Pixels) {}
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
        if focused.as_ref().is_some_and(|f| self.panel.typing(f, cx)) {
            return;
        }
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

    /// What had the keyboard is no longer drawn: a card's row or button that went away with
    /// the card, or Next that can't be pressed until the question is answered. Typing goes
    /// back to the composer (to the window while Settings or Changes hide it) rather than
    /// nowhere.
    pub(crate) fn focus_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome {
            return;
        }
        let to = if self.centre == Centre::Conversation {
            self.composer.read(cx).focus_handle(cx)
        } else {
            self.focus_handle(cx)
        };
        window.focus(&to, cx);
    }

    /// The title field shuts once the keyboard has left it (Tab, a click on a button or the
    /// composer), keeping a changed title as Enter does. Switching to another window keeps
    /// it open: the field still has the window's keyboard.
    pub(crate) fn keep_title_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((field, _)) = &self.title_edit else {
            return;
        };
        let here = field.read(cx).focus_handle(cx);
        if window.focused(cx).is_some_and(|f| f != here) {
            self.finish_rename(false, window, cx);
        }
    }

    /// Tab: the next button, or the composer.
    pub(crate) fn focus_next(
        &mut self,
        _: &FocusNext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus_next(cx);
        self.reveal_focused(window, cx);
    }

    /// Shift-Tab: the button before, or the composer.
    pub(crate) fn focus_previous(
        &mut self,
        _: &FocusPrevious,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus_prev(cx);
        self.reveal_focused(window, cx);
    }

    /// Marks what Tab just reached to be scrolled into view when it's next drawn.
    pub(crate) fn reveal_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        *self.reveal_focus.borrow_mut() = window.focused(cx);
        cx.notify();
    }

    /// Esc with a button focused (reached with Tab): the composer takes the keyboard back, so
    /// typing goes there again. False when nothing but the composer or a field had it.
    pub(crate) fn leave_button(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let composer = self.composer.read(cx).focus_handle(cx);
        let Some(focused) = window.focused(cx) else {
            return false;
        };
        let field = self
            .title_edit
            .as_ref()
            .is_some_and(|(f, _)| f.read(cx).focus_handle(cx) == focused);
        if focused == composer || focused == self.focus_handle(cx) || field {
            return false;
        }
        window.focus(&composer, cx);
        cx.notify();
        true
    }

    /// `el` (a button or row, with `id`) as a tab stop that scrolls into view inside `scroll`
    /// when Tab or Shift-Tab reaches it, so the keyboard never lands on something out of sight.
    pub(crate) fn revealing(
        &self,
        el: Stateful<Div>,
        id: impl Into<ElementId>,
        scroll: &impl Scrolls,
        cx: &mut App,
    ) -> Stateful<Div> {
        let handle = self
            .tab_handles
            .borrow_mut()
            .entry(id.into())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        el.track_focus(&handle)
            .child(self.reveals(&handle, scroll, false))
    }

    /// Lies over a stop whose focus is `own`, unseen, and scrolls it into view in `scroll` when
    /// the keyboard reaches it: by as little as that takes, or to where it shows with as much as
    /// possible of what is over it (`from_top`).
    pub(crate) fn reveals(
        &self,
        own: &FocusHandle,
        scroll: &impl Scrolls,
        from_top: bool,
    ) -> impl IntoElement {
        let (reveal, scroll, own) = (self.reveal_focus.clone(), scroll.clone(), own.clone());
        canvas(
            move |bounds, window, _| {
                let due = reveal.borrow().as_ref() == Some(&own);
                if due && own.is_focused(window) {
                    reveal.borrow_mut().take();
                    scroll_into_view(&scroll, bounds, from_top, window);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
}

/// Scrolls `scroll` just far enough to show `item` (where it is now on screen), with a little
/// room around it, on the next frame: from where it is, or as if from the top.
fn scroll_into_view(
    scroll: &impl Scrolls,
    item: Bounds<Pixels>,
    from_top: bool,
    window: &mut Window,
) {
    let view = scroll.view();
    let up = if from_top { scroll.offset() } else { gpui::px(0.0) };
    let item = (item.top() - up, item.bottom() - up);
    let by = shift_into_view(item, (view.top(), view.bottom())) - up;
    if by != gpui::px(0.0) {
        let scroll = scroll.clone();
        window.on_next_frame(move |window, _| {
            scroll.nudge(by);
            window.refresh();
        });
    }
}

/// How far to scroll, up when it is more than nothing, to show an item spanning `item` (top,
/// bottom on screen) inside a view spanning `view`: only as far as needed, keeping a margin.
fn shift_into_view(item: (Pixels, Pixels), view: (Pixels, Pixels)) -> Pixels {
    let margin = gpui::px(12.0);
    if item.0 < view.0 + margin {
        view.0 + margin - item.0
    } else if item.1 > view.1 - margin {
        view.1 - margin - item.1
    } else {
        gpui::px(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    #[test]
    fn one_esc_closes_settings_whatever_has_the_keyboard() {
        let page = EscOpen {
            page: true,
            ..EscOpen::default()
        };
        assert_eq!(esc_step(page), EscStep::ClosePage);
        // Opened with a click on the gear, or after picking a code size: the button has it.
        let clicked = EscOpen {
            button: true,
            ..page
        };
        assert_eq!(esc_step(clicked), EscStep::ClosePage);
        // A menu open in it shuts first, Settings stays.
        let menu = EscOpen {
            menu: true,
            ..clicked
        };
        assert_eq!(esc_step(menu), EscStep::CloseMenu);
    }

    #[test]
    fn esc_on_a_button_in_the_conversation_only_returns_typing() {
        let button = EscOpen {
            button: true,
            ..EscOpen::default()
        };
        assert_eq!(esc_step(button), EscStep::ToBox);
        assert_eq!(esc_step(EscOpen::default()), EscStep::StopTurn);
        let rename = EscOpen {
            rename: true,
            ..button
        };
        assert_eq!(esc_step(rename), EscStep::EndRename);
    }

    #[test]
    fn an_item_out_of_sight_scrolls_just_into_view() {
        let view = (px(100.0), px(500.0));
        // Below the view: up by its overshoot and the margin.
        assert_eq!(shift_into_view((px(600.0), px(630.0)), view), px(-142.0));
        // Above it: back down.
        assert_eq!(shift_into_view((px(40.0), px(70.0)), view), px(72.0));
        // In view: stays.
        assert_eq!(shift_into_view((px(200.0), px(230.0)), view), px(0.0));
    }
}
