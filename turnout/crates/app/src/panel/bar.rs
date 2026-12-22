//! The foot of the panel, over the folder: what is picked and what can be done with it, the
//! question before a delete, and what was just done.

use gpui::{div, prelude::*, AnyElement, Context, Div, FontWeight, SharedString, Window};
use turnout_core::domain::sidebar::say;

use super::list::{BOX, TEXT};
use super::{Bar, View};
use crate::icon::Icon;
use crate::theme::{Palette, Type};
use crate::ui::{icon_button, Button, Kind};
use crate::window::Workspace;

/// What a button at the foot does.
type Press = fn(&mut Workspace, &mut Window, &mut Context<Workspace>);

impl Workspace {
    /// The foot, when it has something to say. A question comes before a selection.
    pub(super) fn panel_foot(&self, t: Type, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = &self.panel;
        // What was just done makes way for what is picked next.
        let bar = p.bar.as_ref();
        let bar = bar.filter(|b| p.picked.is_empty() || !matches!(b, Bar::Done { .. }));
        let (id, inside) = match bar {
            Some(Bar::Delete(asked)) => (
                "ask-delete",
                foot(t)
                    .child(words(asked.question(), asked.warning(), t))
                    .child(
                        two(t)
                            .child(
                                half(self.foot_button(
                                    Button::new("delete-chats", "Delete").kind(Kind::Danger),
                                    Self::delete_chats,
                                    t,
                                    cx,
                                ))
                                .track_focus(&p.go),
                            )
                            // Last, where the Delete… that asked was: a second press of it
                            // keeps them.
                            .child(
                                half(self.foot_button(
                                    Button::new("keep-chats", "Keep").kind(Kind::Secondary),
                                    Self::keep_chats,
                                    t,
                                    cx,
                                ))
                                .track_focus(&p.keep),
                            ),
                    ),
            ),
            Some(Bar::Done { text, undo }) => {
                let undo = undo.clone();
                (
                    "said",
                    foot(t).child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.len(8.0))
                            .child(line(text.clone(), t))
                            .when_some(undo, |d, undo| {
                                d.child(
                                    Button::new("undo-archive", "Undo")
                                        .kind(Kind::Secondary)
                                        .render(t)
                                        .track_focus(&p.undo)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.undo_archive(undo.clone(), cx);
                                            this.back_to_list(window, cx);
                                        })),
                                )
                            }),
                    ),
                )
            }
            Some(Bar::Problem(text)) => (
                "said",
                foot(t).child(
                    div()
                        .flex()
                        .items_start()
                        .gap(t.len(8.0))
                        .child(line(text.clone(), t))
                        .child(icon_button("shut-problem", Icon::Close, false, t).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.panel.bar = None;
                                this.back_to_list(window, cx);
                                cx.notify();
                            }),
                        )),
                ),
            ),
            None if !p.picked.is_empty() => ("picked", self.picked_foot(t, cx)),
            None => return None,
        };
        // Its place on screen is kept, to see whether the pointer is on it.
        let inside = div()
            .flex_none()
            .child(div().id("foot").track_scroll(&p.foot).child(inside));
        Some(crate::ui::enter(id, inside, 4.0).into_any_element())
    }

    fn picked_foot(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let first: (&'static str, &'static str, Press) = if self.panel.view == View::Archived {
            ("restore-picked", "Restore", |this, window, cx| {
                let keys = this.panel.picked.keys().to_vec();
                this.restore_chats(&keys, cx);
                this.back_to_list(window, cx);
            })
        } else {
            ("archive-picked", "Archive", |this, window, cx| {
                let keys = this.panel.picked.keys().to_vec();
                this.archive_chats(&keys, cx);
                this.back_to_list(window, cx);
            })
        };
        foot(t)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(t.control())
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::MEDIUM)
                            .child(say::picked(self.panel.picked.len())),
                    )
                    .child(
                        icon_button("let-go", Icon::Close, false, t)
                            .mr(-t.len(TEXT))
                            .tooltip(crate::tooltip::text("Done selecting  Esc"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.panel.picked.clear();
                                this.back_to_list(window, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                two(t)
                    .child(half(self.foot_button(
                        Button::new(first.0, first.1).kind(Kind::Secondary),
                        first.2,
                        t,
                        cx,
                    )))
                    .child(half(self.foot_button(
                        Button::new("delete-picked", "Delete\u{2026}").kind(Kind::Danger),
                        |this, window, cx| {
                            let keys = this.panel.picked.keys().to_vec();
                            this.ask_delete(&keys, window, cx);
                        },
                        t,
                        cx,
                    ))),
            )
    }

    fn foot_button(
        &self,
        button: Button,
        press: Press,
        t: Type,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        button
            .render(t)
            .on_click(cx.listener(move |this, _, window, cx| press(this, window, cx)))
    }
}

/// The box of the foot, with the panel's own left edge.
fn foot(t: Type) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(t.len(8.0))
        .px(t.len(BOX + TEXT))
        .py(t.len(8.0))
        .border_t_1()
        .border_color(Palette::line())
}

/// A question or an answer, on as many lines as it takes.
fn words(title: String, more: String, t: Type) -> Div {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .line_clamp(3)
                .child(SharedString::from(title)),
        )
        .child(
            div()
                .text_size(t.small())
                .text_color(Palette::muted())
                .child(SharedString::from(more)),
        )
}

fn line(text: String, t: Type) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .py(t.len(5.0))
        .text_size(t.small())
        .text_color(Palette::text2())
        .line_clamp(4)
        .child(SharedString::from(text))
}

/// Two buttons side by side, as wide as each other.
fn two(t: Type) -> Div {
    div().flex().gap(t.len(6.0))
}

fn half(button: gpui::Stateful<Div>) -> gpui::Stateful<Div> {
    button.flex_1().min_w_0().justify_center()
}
