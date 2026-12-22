//! The archived chats: a list of their own, each to look at, bring back or delete.

use gpui::{div, prelude::*, Context, Div, FontWeight, Window};

use super::list::BOX;
use super::View;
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
    pub(super) fn show_archived(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.panel;
        p.view = View::Archived;
        p.picked.clear();
        p.archived.at = None;
        p.stale = true;
        self.reload_saved(cx);
        cx.notify();
    }

    /// Back to the list, or to what was searched.
    pub(super) fn leave_archived(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.panel;
        p.view = if p.search.on() {
            View::Found
        } else {
            View::Chats
        };
        p.picked.clear();
        if matches!(p.bar, Some(super::Bar::Delete(_))) {
            p.bar = None;
        }
        cx.notify();
    }

    /// Esc in the panel or with something of it open: the innermost thing shuts. False when
    /// there was nothing.
    pub(crate) fn panel_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use gpui::Focusable;
        if self.welcome || self.centre == crate::window::Centre::Settings {
            return false;
        }
        cx.notify();
        if self.panel.menu.take().is_some() {
            return true;
        }
        if self.panel.rename.is_some() {
            self.end_row_rename(false, window, cx);
            return true;
        }
        if matches!(self.panel.bar, Some(super::Bar::Delete(_))) {
            self.keep_chats(window, cx);
            return true;
        }
        if !self.panel.picked.is_empty() {
            self.panel.picked.clear();
            return true;
        }
        let field = self.panel.field.read(cx).focus_handle(cx);
        let in_field = field.is_focused(window);
        // From anywhere, unless Esc has a turn to stop.
        let archived = self.panel.view == View::Archived && !self.session.busy();
        if !in_field && !archived && !self.panel.list.is_focused(window) {
            return false;
        }
        if self.panel.view == View::Archived {
            self.leave_archived(cx);
        } else if !self.panel.search.text().is_empty() {
            self.clear_search(cx);
        } else {
            self.type_message(window, cx);
        }
        true
    }
}
