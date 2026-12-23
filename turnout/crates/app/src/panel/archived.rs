//! The archived chats: a list of their own, each to look at, bring back or delete.

use gpui::{div, prelude::*, Context, Div, FontWeight, Window};

use super::list::BOX;
use super::{Panel, View};
use crate::focus::EscOpen;
use crate::icon::Icon;
use crate::theme::Type;
use crate::ui::icon_button;
use crate::window::Workspace;

impl Workspace {
    pub(super) fn archived_header(&self, t: Type, width: f32, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(t.len(44.0))
            .px(t.len(BOX))
            .gap(t.len(4.0))
            .child(
                icon_button("leave-archived", Icon::ArrowLeft, false, t)
                    .tooltip(crate::tooltip::text("Back to your chats  Esc"))
                    .on_click(cx.listener(|this, _, _, cx| this.leave_archived(cx))),
            )
            .child(
                div()
                    .flex_none()
                    .pr(t.len(4.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Archived"),
            )
            .child(self.header_count(t, width, cx))
            .child(self.hide_button(t, cx))
    }

    /// Opens the archived chats in place of the list.
    pub(crate) fn show_archived(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.panel;
        p.view = View::Archived;
        p.picked.clear();
        p.archived.at = None;
        p.stale = true;
        self.reload_saved(cx);
        cx.notify();
    }

    /// Opens the archived chats with the keyboard on them, and the panel for them if it is hidden.
    pub(crate) fn go_to_archived(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sessions(cx);
        self.show_archived(cx);
        window.focus(&self.panel.list, cx);
    }

    /// The keyboard goes to the list of every chat, which is shown if it is hidden: onto the open
    /// chat, or the first line.
    pub(crate) fn go_to_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sessions(cx);
        if self.panel.view == View::Archived {
            self.leave_archived(cx);
        }
        self.panel.chats.start();
        window.focus(&self.panel.list, cx);
        cx.notify();
    }

    /// Back to the list.
    pub(crate) fn leave_archived(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.panel;
        p.view = View::Chats;
        p.stale = true;
        p.picked.clear();
        if matches!(p.bar, Some(super::Bar::Delete(_))) {
            p.bar = None;
        }
        cx.notify();
    }

    /// The list of every chat shows again, with the open chat's row in view: for what puts a chat
    /// on screen that isn't among the archived ones.
    pub(crate) fn back_to_chats(&mut self, cx: &mut Context<Self>) {
        if self.panel.view == View::Archived {
            self.leave_archived(cx);
            self.panel.open_at = None;
        }
    }
}

impl Panel {
    /// Whether the chat saved under `key` is known to be archived.
    pub(crate) fn archived(&self, key: &str) -> bool {
        self.archived_rows.iter().any(|r| r.key == key)
    }

    /// `open`, with what is open of the panel, for Esc. What a hidden panel shows doesn't count.
    pub(crate) fn esc_open(&self, open: EscOpen, window: &Window) -> EscOpen {
        EscOpen {
            row_menu: self.menu.is_some(),
            row_rename: self.rename.is_some(),
            delete: self.shown && matches!(self.bar, Some(super::Bar::Delete(_))),
            picked: self.shown && !self.picked.is_empty(),
            in_panel: self.list.is_focused(window),
            archived: self.shown && self.view == View::Archived,
            ..open
        }
    }
}
