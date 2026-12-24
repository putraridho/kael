//! How Turnout looks: the sizes of text and code, the theme, the spacing and what moves.

use gpui::{div, prelude::*, px, ClickEvent, Context, Div, FontWeight};
use turnout_core::domain::motion::Motion;

use super::held;
use crate::theme::{Palette, Radius, TextSize, Theme, Type};
use crate::ui::{chosen, cmd, kbd};
use crate::window::Workspace;

impl Workspace {
    pub(super) fn appearance(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let current = t.size;
        let mut picker = div()
            .flex()
            .p(t.len(4.0))
            .gap(t.len(4.0))
            .rounded(Radius::CARD)
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::well());
        for size in TextSize::ALL {
            let on = size == current;
            let sample = px(size.body() * 1.15);
            let button = div()
                .id(gpui::ElementId::Name(
                    format!("text-size-{}", size.label()).into(),
                ))
                .relative()
                .focus_visible(crate::ui::focus_ring);
            picker = picker.child(
                self.revealing(button, ("text-size-tab", size as usize), &self.page_scroll(t), cx)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(t.len(2.0))
                    .py(t.len(10.0))
                    .rounded(Radius::CONTROL)
                    .map(|d| chosen(d, on))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .justify_center()
                            .h(t.len(26.0))
                            .text_size(sample)
                            .line_height(sample)
                            .child("Aa"),
                    )
                    .child(
                        div()
                            .text_size(t.small())
                            .text_color(if on {
                                Palette::text()
                            } else {
                                Palette::muted()
                            })
                            .child(format!("{} \u{b7} {}", size.label(), size.body() as u32)),
                    )
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        if !e.is_keyboard() {
                            this.prefs.hold.hold(e.position().y);
                        }
                        this.set_text_size(size, cx);
                    })),
            );
        }
        let hint = div()
            .flex()
            .items_center()
            .gap(t.len(4.0))
            .text_size(t.small())
            .text_color(Palette::muted())
            .child("Also")
            .child(kbd(cmd(), t))
            .child(kbd("=", t))
            .child("and")
            .child(kbd(cmd(), t))
            .child(kbd("\u{2212}", t))
            .child("anywhere");
        let preview = crate::prose::inline(
            "Blank input now returns `ParseError::EmptyInput` instead of panicking.",
        );
        div()
            .flex()
            .flex_col()
            .gap(t.len(12.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .child(div().font_weight(FontWeight::MEDIUM).child("Text size"))
                    .child(hint),
            )
            .child(held::choice(picker, &self.prefs.hold))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(t.len(8.0))
                    .mt(t.len(8.0))
                    .p(t.len(16.0))
                    .rounded(Radius::CARD)
                    .border_1()
                    .border_color(Palette::line())
                    .bg(Palette::surface())
                    .child(
                        div()
                            .text_size(t.small())
                            .text_color(Palette::muted())
                            .child("Preview"),
                    )
                    .child(crate::conversation::styled(&preview)),
            )
            .child(div().my(t.len(8.0)).h(px(1.0)).bg(Palette::line()))
            .child(choice(
                "Code and command text",
                "Follows text size, or set it on its own",
                self.code_size(t, cx),
                t,
            ))
            .child(choice(
                "Theme",
                "Dark, light, or the same as your system",
                self.segments(
                    "theme",
                    Theme::ALL
                        .map(|theme| (theme.label(), Type { theme, ..t }))
                        .to_vec(),
                    t,
                    cx,
                ),
                t,
            ))
            .child(choice(
                "Spacing",
                "How tightly lists and the conversation pack",
                self.segments(
                    "spacing",
                    vec![
                        ("Compact", Type { compact: true, ..t }),
                        (
                            "Comfortable",
                            Type {
                                compact: false,
                                ..t
                            },
                        ),
                    ],
                    t,
                    cx,
                ),
                t,
            ))
            .child(choice(
                "Motion",
                "Reduced shows everything at once, with no fading. System does what this computer's own setting asks",
                self.segments(
                    "motion",
                    Motion::ALL
                        .map(|motion| (motion.label(), Type { motion, ..t }))
                        .to_vec(),
                    t,
                    cx,
                ),
                t,
            ))
    }

    /// A row of choices, the current one outlined. Each sets the whole look it carries.
    fn segments(
        &self,
        id: &'static str,
        options: Vec<(&'static str, Type)>,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut bar = div()
            .flex()
            .flex_none()
            .p(t.len(3.0))
            .gap(t.len(2.0))
            .rounded(Radius::CONTROL)
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::well());
        for (i, (label, look)) in options.into_iter().enumerate() {
            let on = look == t;
            let button = div().id((id, i)).relative().focus_visible(crate::ui::focus_ring);
            let tab = gpui::ElementId::Name(format!("{id}-tab-{i}").into());
            bar = bar.child(
                self.revealing(button, tab, &self.page_scroll(t), cx)
                    .flex()
                    .items_center()
                    .h(t.len(26.0))
                    .px(t.len(12.0))
                    .rounded(Radius::ROW)
                    .map(|d| chosen(d, on))
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_look(look, cx))),
            );
        }
        bar
    }
}

/// A setting: its name and a line under it, the control at the right.
fn choice(title: &'static str, body: &'static str, control: impl IntoElement, t: Type) -> Div {
    div()
        .flex()
        // In a narrow window the control goes under the words.
        .flex_wrap()
        .items_center()
        .gap_x(t.len(16.0))
        .gap_y(t.len(8.0))
        .py(t.len(8.0))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(t.len(200.0))
                .gap(t.len(4.0))
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .child(
                    div()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child(body),
                ),
        )
        .child(control)
}
