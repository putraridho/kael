//! The archived chats: a list of their own, each to look at, bring back or delete.

use gpui::{div, prelude::*, App, Context, Div, Focusable, FontWeight, Window};

use turnout_core::domain::sidebar::{say, ChatLine, Line};

use super::list::BOX;
use super::{Panel, View};
use crate::focus::EscOpen;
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
    pub(crate) fn leave_archived(&mut self, cx: &mut Context<Self>) {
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

    /// The list of every chat shows again, with no search over it and the open chat's row in
    /// view: for what puts a chat on screen that isn't among the ones that show.
    pub(crate) fn back_to_chats(&mut self, cx: &mut Context<Self>) {
        let archived = self.panel.view == View::Archived;
        let searched = !self.panel.search.text().is_empty();
        if archived {
            self.leave_archived(cx);
        }
        if searched {
            self.clear_search(cx);
        }
        if archived || searched {
            self.panel.open_at = None;
            self.panel.stale = true;
        }
    }

    /// [`Self::back_to_chats`], unless the chat that `it` holds for is among what was searched
    /// for: then the finds stay, the next one a click away.
    pub(crate) fn back_unless_found(
        &mut self,
        it: impl Fn(&ChatLine) -> bool,
        cx: &mut Context<Self>,
    ) {
        let p = &self.panel;
        let mut lines = p.found.lines.iter().filter_map(Line::chat);
        if p.view != View::Found || !lines.any(it) {
            self.back_to_chats(cx);
        }
    }
}

impl Panel {
    /// `open`, with what is open of the panel, for Esc. What a hidden panel shows doesn't count.
    pub(crate) fn esc_open(&self, open: EscOpen, window: &Window, cx: &App) -> EscOpen {
        let field = self.field.read(cx).focus_handle(cx);
        EscOpen {
            row_menu: self.menu.is_some(),
            row_rename: self.rename.is_some(),
            delete: self.shown && matches!(self.bar, Some(super::Bar::Delete(_))),
            picked: self.shown && !self.picked.is_empty(),
            in_panel: field.is_focused(window) || self.list.is_focused(window),
            archived: self.shown && self.view == View::Archived,
            search: self.shown && !self.search.text().is_empty(),
            ..open
        }
    }
}
