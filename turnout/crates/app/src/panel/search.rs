//! The search field: what is typed finds chats by title, folder and tag at once, and a moment
//! later by what was said in them, which the store looks up off the UI thread.

use std::time::Duration;

use gpui::{div, prelude::*, px, Context, Focusable, Window};
use turnout_core::domain::sidebar::find::Words;
use turnout_core::domain::sidebar::{keys, Line};

use super::list::{BOX, TEXT};
use super::{FindChats, View};
use crate::icon::Icon;
use crate::theme::{Palette, Radius, Type};
use crate::ui::shortcut;
use crate::window::{Centre, Workspace};

/// How long the typing pauses before the store is asked.
const PAUSE: Duration = Duration::from_millis(120);

/// Below this width the field leaves out its keys.
const ROOM_FOR_HINT: f32 = 172.0;

/// The most chats the store is asked for.
const MOST: usize = 60;

impl Workspace {
    pub(super) fn search_field(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.panel;
        let empty = p.search.text().is_empty();
        let typing = p.searching;
        let hint = p.width >= ROOM_FOR_HINT * f32::from(t.body()) / 13.0;
        div()
            .id("search-chats")
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(6.0))
            .h(t.len(30.0))
            .mx(t.len(BOX))
            .mb(t.len(4.0))
            // The border is part of the way to the text's left edge.
            .pl(t.len(TEXT) - px(1.0))
            .pr(t.len(4.0))
            .rounded(Radius::CONTROL)
            .border_1()
            .border_color(if typing {
                Palette::faint()
            } else {
                Palette::line()
            })
            .bg(Palette::bg())
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| {
                let field = this.panel.field.read(cx).focus_handle(cx);
                window.focus(&field, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(p.field.clone()),
            )
            .map(|d| {
                if empty && !hint {
                    d
                } else if empty {
                    d.child(
                        div()
                            .flex_none()
                            .pr(t.len(4.0) - px(1.0))
                            .text_size(t.small())
                            .text_color(Palette::faint())
                            .when(typing, |d| d.invisible())
                            .child(shortcut("F")),
                    )
                } else {
                    d.child(
                        div()
                            .id("clear-search")
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(t.len(20.0))
                            .rounded(Radius::KEY)
                            .cursor_pointer()
                            .hover(|s| s.bg(Palette::hover()))
                            .active(crate::ui::pressed)
                            .tooltip(crate::tooltip::text("Clear  Esc"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.clear_search(cx);
                                let field = this.panel.field.read(cx).focus_handle(cx);
                                window.focus(&field, cx);
                            }))
                            .child(Icon::Close.view(t.len(14.0), Palette::text2())),
                    )
                }
            })
    }

    /// Cmd-F: the keyboard goes to the search field, whatever hides it, with what was typed
    /// there before selected.
    pub(crate) fn find_chats(&mut self, _: &FindChats, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome {
            return;
        }
        if self.centre == Centre::Settings {
            self.centre = Centre::Conversation;
        }
        self.show_panel();
        self.panel.menu = None;
        if self.panel.view == View::Archived {
            self.leave_archived(cx);
        }
        self.panel.field.update(cx, |f, cx| f.select_all(cx));
        let field = self.panel.field.read(cx).focus_handle(cx);
        window.focus(&field, cx);
        cx.notify();
    }

    /// The search field's text changed.
    pub(super) fn searched(&mut self, cx: &mut Context<Self>) {
        let text = self.panel.field.read(cx).text().to_owned();
        let p = &mut self.panel;
        let look = p.search.typed(&text);
        p.words = Words::of(&text);
        let view = if p.search.on() {
            View::Found
        } else {
            View::Chats
        };
        if p.view != View::Archived && p.view != view {
            p.view = view;
            p.picked.clear();
            p.menu = None;
        }
        if look.is_some() || !p.search.on() {
            self.lay_found(true);
            self.panel.found.scroll.set_offset(gpui::Point::default());
        }
        if let Some(look) = look {
            self.look_into_chats(look, text, cx);
        } else if !self.panel.search.on() {
            self.panel.look = None;
        }
        cx.notify();
    }

    /// Asks the store for the chats where the words were said, once the typing pauses.
    fn look_into_chats(&mut self, look: u64, text: String, cx: &mut Context<Self>) {
        let history = self.history.clone();
        self.panel.look = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            if !this
                .update(cx, |this, _| this.panel.search.wants(look))
                .unwrap_or(false)
            {
                return;
            }
            let said = cx
                .background_executor()
                .spawn(async move { history.search(&text, MOST) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.panel.search.land(look, said) {
                    this.lay_found(false);
                    cx.notify();
                }
            });
        }));
    }

    /// Up, Down, Page Up and Page Down in the field move among the finds.
    pub(super) fn step_found(&mut self, go: keys::Go, cx: &mut Context<Self>) {
        let pane = &mut self.panel.found;
        pane.at = keys::step(&pane.lines, pane.at.as_ref(), go);
        pane.reveal.clone_from(&pane.at);
        cx.notify();
    }

    /// Enter in the field: opens the find it is on, and typing goes to the message box.
    pub(super) fn open_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = &self.panel.found;
        let Some(chat) = pane
            .lines
            .iter()
            .find(|l| pane.at.as_ref() == Some(&l.id()))
            .and_then(Line::chat)
            .cloned()
            .filter(|_| self.panel.search.on())
        else {
            return;
        };
        self.open_line(&chat, cx);
        self.type_message(window, cx);
    }

    pub(super) fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.panel.field.update(cx, |f, cx| f.set_text("", cx));
    }

    /// The keyboard goes to the message box.
    pub(super) fn type_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.read(cx).focus_handle(cx);
        window.focus(&composer, cx);
        cx.notify();
    }
}
