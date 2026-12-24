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
    /// Text of the conversation is selected, or the menu of such a selection shows.
    pub selection: bool,
    /// The menu of a chat's or folder's row in the panel shows.
    pub row_menu: bool,
    /// A chat is being renamed in its row.
    pub row_rename: bool,
    /// The panel asks whether to delete.
    pub delete: bool,
    /// Chats are picked in the panel.
    pub picked: bool,
    /// The panel's list has the keyboard.
    pub in_panel: bool,
    /// The title is being renamed.
    pub rename: bool,
    /// A step of the plan is being written.
    pub step: bool,
    /// A picture preview shows.
    pub preview: bool,
    /// A menu shows.
    pub menu: bool,
    /// Settings or Changes shows in place of the conversation.
    pub page: bool,
    /// A button has the keyboard, reached with Tab or clicked.
    pub button: bool,
    /// The commands show over the message box.
    pub commands: bool,
    /// The panel shows the archived chats.
    pub archived: bool,
}

/// What one Esc does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EscStep {
    Unselect,
    CloseRowMenu,
    EndRowRename,
    /// Answers the panel's question with Keep.
    KeepChats,
    StopPicking,
    EndRename,
    /// Leaves the step of the plan as it was.
    EndStep,
    ClosePreview,
    CloseMenu,
    /// Back to the conversation from Settings or Changes.
    ClosePage,
    /// Only gives the keyboard back to the message box.
    ToBox,
    CloseCommands,
    /// Back to the list of chats.
    LeaveArchived,
    StopTurn,
}

/// What Esc does, wherever it is pressed: one press, one step, the innermost thing first.
///
/// 1. The commands over the message box: a click anywhere else shuts them, so nothing is over them.
/// 2. What lies over everything or waits for an answer: a selection, a row's menu, a rename in a
///    row, the question before a delete, picked chats.
/// 3. With the keyboard in the panel's list: Archived, or else the keyboard goes back to the
///    message box.
/// 4. What is open over the conversation or in its place: the title's rename, a step of the
///    plan being written, a preview, a menu,
///    a page. One press closes Settings, whatever has the keyboard in it.
/// 5. A button gives the keyboard back to the message box.
/// 6. From the message box, Archived in the panel; and only with none of these does it stop the
///    turn.
pub(crate) fn esc_step(open: EscOpen) -> EscStep {
    let in_panel = |step: bool| open.in_panel && step;
    let steps = [
        (open.commands, EscStep::CloseCommands),
        (open.selection, EscStep::Unselect),
        (open.row_menu, EscStep::CloseRowMenu),
        (open.row_rename, EscStep::EndRowRename),
        (open.delete, EscStep::KeepChats),
        (open.picked, EscStep::StopPicking),
        (in_panel(open.archived), EscStep::LeaveArchived),
        (in_panel(true), EscStep::ToBox),
        (open.rename, EscStep::EndRename),
        (open.step, EscStep::EndStep),
        (open.preview, EscStep::ClosePreview),
        (open.menu, EscStep::CloseMenu),
        (open.page, EscStep::ClosePage),
        (open.button, EscStep::ToBox),
        (open.archived, EscStep::LeaveArchived),
    ];
    let first = steps.into_iter().find(|(open, _)| *open);
    first.map_or(EscStep::StopTurn, |(_, step)| step)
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
    /// Gives the composer the keyboard unless something on screen that takes typing has it: the
    /// title being renamed, or a button reached with Tab. A click on a button leaves it none, and
    /// nothing in a hidden side pane keeps it. While Settings or Changes hide the composer the
    /// window itself has it, for its keys (Esc to go back). While Cmd-K is open its field does.
    pub(crate) fn keep_typing_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome {
            // Nothing there takes typing; the window hears its keys, until Tab goes to a button.
            let (composer, own) = (self.composer.read(cx).focus_handle(cx), self.focus_handle(cx));
            if window.focused(cx).is_none_or(|f| f == composer) {
                window.focus(&own, cx);
            }
            return;
        }
        if let Some(field) = self.palette_field(cx) {
            if !field.is_focused(window) {
                window.focus(&field, cx);
            }
            return;
        }
        let (composer, own) = (self.composer.read(cx).focus_handle(cx), self.focus_handle(cx));
        if self.closing.is_some() {
            // What an input method types, or a key that is held, is no message then.
            if !own.is_focused(window) {
                window.focus(&own, cx);
            }
            return;
        }
        let hidden = !self.sessions_shown() && self.panel.whole.contains_focused(window, cx)
            || !self.details_shown() && self.details_whole.contains_focused(window, cx);
        let focused = window.focused(cx).filter(|_| !hidden);
        self.given_back = self.given_back.take().filter(|f| focused.as_ref() == Some(f));
        if focused.as_ref().is_some_and(|f| self.panel.typing(f, cx)) {
            return;
        }
        if self.centre != Centre::Conversation || self.preview.is_some() {
            if focused.is_none_or(|f| f == composer) {
                window.focus(&own, cx);
            }
            return;
        }
        let title = self.title_edit.as_ref().map(|(field, _)| field.read(cx).focus_handle(cx));
        // Gone back to with a click beside Cmd-K, a button keeps the keyboard as it had it.
        let by_hand = window.last_input_was_keyboard() || self.given_back.is_some();
        let step = self.step_field(cx);
        let stays = |f: FocusHandle| f == composer || Some(&f) == step.as_ref() || Some(&f) == title.as_ref() || by_hand && f != own;
        if !focused.is_some_and(stays) {
            window.focus(&composer, cx);
        }
    }

    /// The keyboard goes to the message box.
    pub(crate) fn type_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.read(cx).focus_handle(cx);
        window.focus(&composer, cx);
        cx.notify();
    }

    /// What had the keyboard is no longer drawn: a card's row or button that went away with
    /// the card, or Next that can't be pressed until the question is answered. Typing goes
    /// back to the composer (to the window while Settings or Changes hide it) rather than
    /// nowhere.
    pub(crate) fn focus_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome || self.palette.is_some() {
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
    /// Cmd-K only borrows it.
    pub(crate) fn keep_title_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((field, _)) = self.title_edit.as_ref().filter(|_| self.palette.is_none()) else {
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
        self.step_focus(true, window, cx);
        self.reveal_focused(window, cx);
    }

    /// Shift-Tab: the button before, or the composer.
    pub(crate) fn focus_previous(
        &mut self,
        _: &FocusPrevious,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_focus(false, window, cx);
        self.reveal_focused(window, cx);
    }

    /// The next stop, or the one before; over an open picture only its own buttons, as the ones under
    /// it can't be seen.
    fn step_focus(&self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        /// More stops than a window has.
        const ROUND: usize = 500;
        for _ in 0..ROUND {
            if on {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            if self.preview.is_none() || self.preview_whole.contains_focused(window, cx) {
                return;
            }
        }
        window.focus(&self.focus_handle(cx), cx);
    }

    /// Marks what Tab just reached to be scrolled into view when it's next drawn.
    pub(crate) fn reveal_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        *self.reveal_focus.borrow_mut() = window.focused(cx);
        cx.notify();
    }

    /// Whether a button (or a row of a card) has the keyboard: neither the message box, the title
    /// being renamed nor the window itself.
    pub(crate) fn on_button(&self, window: &Window, cx: &App) -> bool {
        let Some(focused) = window.focused(cx) else {
            return false;
        };
        let title = self.title_edit.as_ref();
        focused != self.composer.read(cx).focus_handle(cx)
            && focused != self.focus_handle(cx)
            && title.is_none_or(|(f, _)| f.read(cx).focus_handle(cx) != focused)
            && self.step_field(cx).as_ref() != Some(&focused)
    }

    /// What is open now, for [`esc_step`].
    fn esc_open(&self, window: &Window, cx: &Context<Self>) -> EscOpen {
        let open = EscOpen {
            selection: self.selection_menu.is_some() || self.selection.borrow().has_selection(),
            rename: self.title_edit.is_some(),
            step: self.plan_edit.is_some(),
            preview: self.preview.is_some(),
            menu: self.menu.is_some(),
            page: self.centre != Centre::Conversation,
            button: self.on_button(window, cx),
            commands: self.commands(cx).is_some(),
            ..EscOpen::default()
        };
        if self.welcome || self.centre == Centre::Settings {
            return open;
        }
        self.panel.esc_open(open, window)
    }

    /// Esc: see [`esc_step`].
    pub(crate) fn press_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        match esc_step(self.esc_open(window, cx)) {
            EscStep::Unselect => self.leave_selection(),
            EscStep::CloseRowMenu => self.panel.menu = None,
            EscStep::EndRowRename => self.end_row_rename(false, window, cx),
            EscStep::KeepChats => self.keep_chats(window, cx),
            EscStep::StopPicking => self.panel.picked.clear(),
            EscStep::EndRename => self.end_rename(window, cx),
            EscStep::EndStep => self.end_step(false, true, window, cx),
            EscStep::ClosePreview => {
                self.preview = None;
                self.type_message(window, cx);
            }
            EscStep::CloseMenu => {
                // An open menu (Settings' code size, say) closes alone; the page under it stays.
                self.menu = None;
                self.type_message(window, cx);
            }
            // The results are over the page: they go first, wherever the keyboard is.
            EscStep::ClosePage if self.centre == Centre::Settings && self.prefs.finding() => {
                self.stop_finding(cx);
            }
            EscStep::ClosePage if self.centre == Centre::Settings && self.editing_key() => self.shut_key(window, cx),
            EscStep::ClosePage => {
                self.centre = Centre::Conversation;
                self.type_message(window, cx);
            }
            EscStep::ToBox => self.type_message(window, cx),
            EscStep::CloseCommands => self.commands_escaped(cx),
            EscStep::LeaveArchived => self.leave_archived(cx),
            // Also when a click shut the menu before: what is typed is a message from here on.
            EscStep::StopTurn if !self.session.busy() => self.commands_escaped(cx),
            EscStep::StopTurn => self.stop(cx),
        }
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
pub(crate) fn scroll_into_view(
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
    fn one_esc_after_the_other_goes_from_the_innermost_thing_to_the_turn() {
        // Everything at once, each step gone once it is taken.
        let mut open = EscOpen {
            selection: true,
            row_menu: true,
            row_rename: true,
            step: true,
            delete: true,
            picked: true,
            in_panel: false,
            rename: true,
            preview: true,
            menu: true,
            page: true,
            button: true,
            commands: true,
            archived: true,
        };
        let mut steps = Vec::new();
        while steps.last() != Some(&EscStep::StopTurn) && steps.len() < 20 {
            let step = esc_step(open);
            match step {
                EscStep::Unselect => open.selection = false,
                EscStep::CloseRowMenu => open.row_menu = false,
                EscStep::EndRowRename => open.row_rename = false,
                EscStep::KeepChats => open.delete = false,
                EscStep::StopPicking => open.picked = false,
                EscStep::EndRename => open.rename = false,
                EscStep::EndStep => open.step = false,
                EscStep::ClosePreview => open.preview = false,
                EscStep::CloseMenu => open.menu = false,
                EscStep::ClosePage => open.page = false,
                EscStep::ToBox => (open.button, open.in_panel) = (false, false),
                EscStep::CloseCommands => open.commands = false,
                EscStep::LeaveArchived => open.archived = false,
                EscStep::StopTurn => {}
            }
            steps.push(step);
        }
        use EscStep::*;
        let order = [
            CloseCommands, Unselect, CloseRowMenu, EndRowRename, KeepChats, StopPicking, EndRename, EndStep,
            ClosePreview, CloseMenu, ClosePage, ToBox, LeaveArchived, StopTurn,
        ];
        assert_eq!(steps, order);
    }

    #[test]
    fn esc_in_the_panel_goes_through_what_it_shows_before_what_is_beside_it() {
        let mut open = EscOpen {
            in_panel: true,
            archived: true,
            page: true,
            ..EscOpen::default()
        };
        assert_eq!(esc_step(open), EscStep::LeaveArchived);
        open.archived = false;
        assert_eq!(esc_step(open), EscStep::ToBox);
        open.in_panel = false;
        assert_eq!(esc_step(open), EscStep::ClosePage);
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
