//! The archived chats: a list of their own, each to look at, bring back or delete.

use gpui::{div, prelude::*, Context, Div, FontWeight, Window};

use turnout_core::domain::sidebar::say;

use super::list::BOX;
use super::View;
use crate::icon::Icon;
use crate::theme::{Palette, Type};
use crate::ui::icon_button;
use crate::window::Workspace;

impl Workspace {
    pub(super) fn archived_header(&self, t: Type, width: f32, cx: &mut Context<Self>) -> Div {
        let p = &self.panel;
        let matches = p.only_found.then(|| say::found(p.archived.lines.len()));
        let back = if p.search.on() {
            "Back to what was found  Esc"
        } else {
            "Back to your chats  Esc"
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(t.len(44.0))
            .px(t.len(BOX))
            .gap(t.len(4.0))
            .child(
                icon_button("leave-archived", Icon::ArrowLeft, false, t)
                    .tooltip(crate::tooltip::text(back))
                    .on_click(cx.listener(|this, _, _, cx| this.leave_archived(cx))),
            )
            .child(
                div()
                    .flex_none()
                    .pr(t.len(4.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Archived"),
            )
            .children(matches.map(|says| {
                div()
                    .flex_none()
                    .pr(t.len(4.0))
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(says)
            }))
            .child(self.header_count(t, width, cx))
            .child(self.hide_button(t, cx))
    }

    /// Opens the archived chats in place of the list, all of them or only the ones found.
    pub(super) fn show_archived(&mut self, only_found: bool, cx: &mut Context<Self>) {
        let p = &mut self.panel;
        p.only_found = only_found;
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
        p.only_found = false;
        p.stale = true;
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
