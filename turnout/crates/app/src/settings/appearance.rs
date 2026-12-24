//! The Appearance page: the sizes of text and code, the theme, the spacing and what moves.

use gpui::{div, prelude::*, px, ClickEvent, Context, Div};
use turnout_core::domain::motion::Motion;
use turnout_core::domain::settings::Setting;

use super::dropdown::Drop;
use super::parts::{card, choice, padded, row, says, small};
use super::held;
use crate::theme::{Palette, Radius, TextSize, Theme, Type};
use crate::ui::{chosen, cmd, kbd};
use crate::window::Workspace;

impl Workspace {
    pub(super) fn appearance_page(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let rows = [
            (Setting::TextSize, self.text_size_row(t, cx)),
            (Setting::CodeSize, self.code_size_row(t, cx)),
            (Setting::Theme, self.theme_row(t, cx)),
            (Setting::Spacing, self.spacing_row(t, cx)),
            (Setting::Motion, self.motion_row(t, cx)),
        ];
        let rows = rows.map(|(setting, row)| self.spot(setting, row, t));
        let reset = self.reset_button(
            t != Type::default(),
            |this, cx| {
                this.prefs.undo = Some(super::Undo::Look(Self::t(cx)));
                this.set_look(Type::default(), cx);
            },
            t,
            cx,
        );
        div().flex().flex_col().gap(t.len(20.0)).child(card(rows)).children(reset)
    }

    /// The sizes, each with a sample of it, and a line at the size that is picked.
    pub(super) fn text_size_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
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
                .id(gpui::ElementId::Name(format!("text-size-{}", size.label()).into()))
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
                    .py(t.len(8.0))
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
                            .text_color(if on { Palette::text() } else { Palette::muted() })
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
            .flex_none()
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
        let preview = crate::prose::inline("Blank input now returns `ParseError::EmptyInput` instead of panicking.");
        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .child(says(Setting::TextSize.title(), [], t).flex_none())
            .child(hint);
        padded(
            div()
                .flex()
                .flex_col()
                .gap(t.len(8.0))
                .child(title)
                .child(held::choice(picker, &self.prefs.hold))
                .child(small("For example:", t))
                .child(crate::conversation::styled(&preview)),
            t,
        )
        // As wide at each size, so that the next one is pressed where it was.
        .px(px(14.0))
    }

    pub(super) fn code_size_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let control = self.drop_down(Drop::Code, t, cx);
        row(Setting::CodeSize.title(), "Follows the text size, or has its own.", control, t)
    }

    pub(super) fn theme_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let looks = Theme::ALL.map(|theme| (theme.label(), Type { theme, ..t })).to_vec();
        let control = self.looks("theme", looks, t, cx);
        row(Setting::Theme.title(), "Dark, light, or the same as your system.", control, t)
    }

    pub(super) fn spacing_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let looks = vec![("Compact", Type { compact: true, ..t }), ("Comfortable", Type { compact: false, ..t })];
        let control = self.looks("spacing", looks, t, cx);
        row(Setting::Spacing.title(), "How much room there is between lines and in lists.", control, t)
    }

    pub(super) fn motion_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let looks = Motion::ALL.map(|motion| (motion.label(), Type { motion, ..t })).to_vec();
        let control = self.looks("motion", looks, t, cx);
        let about = "Reduced shows everything at once, with no fading. System does what this computer's own setting asks.";
        row(Setting::Motion.title(), about, control, t)
    }

    /// Choices that each set the whole look they carry.
    fn looks(&self, id: &'static str, looks: Vec<(&'static str, Type)>, t: Type, cx: &mut Context<Self>) -> Div {
        let bar = looks.iter().map(|(label, look)| choice(*label, *look == t)).collect();
        self.choices(id, bar, t, cx, move |this, i, _, cx| {
            if let Some((_, look)) = looks.get(i) {
                this.set_look(*look, cx);
            }
        })
    }
}
