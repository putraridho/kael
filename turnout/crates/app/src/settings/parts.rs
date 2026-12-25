//! What the pages are made of: cards of rows, and the controls at the right of a row.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{canvas, div, prelude::*, px, Context, Div, ElementId, Entity, Focusable, FontWeight, Pixels, SharedString, Stateful, Window};
use turnout_core::domain::settings::Setting;

use crate::icon::Icon;
use crate::input::{Height, TextArea};
use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{chosen, rich, switch, Button, Kind};
use crate::window::Workspace;

/// Muted words of one line or more, under something.
pub(super) fn small(text: impl Into<SharedString>, t: Type) -> Div {
    div().text_size(t.small()).text_color(Palette::text2()).child(text.into())
}

/// [`small`] words with their `backticked` parts as code.
pub(super) fn marked(text: &str, t: Type) -> Div {
    div().text_size(t.small()).text_color(Palette::text2()).child(rich(text))
}

/// What went wrong.
pub(super) fn failure(why: impl Into<SharedString>, t: Type) -> Div {
    div().text_size(t.small()).text_color(Palette::failed()).child(why.into())
}

/// The space inside a row.
pub(super) fn padded(row: Div, t: Type) -> Div {
    row.px(t.len(14.0)).py(t.len(10.0))
}

/// What a row says: its name, and what is under it.
pub(super) fn says(title: impl IntoElement, under: impl IntoIterator<Item = Div>, t: Type) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(t.len(2.0))
        .child(div().font_weight(FontWeight::MEDIUM).child(title))
        .children(under)
}

/// A setting: its name and a line about it, its control at the right.
pub(super) fn row(title: impl Into<SharedString>, about: impl Into<SharedString>, control: impl IntoElement, t: Type) -> Div {
    let about = about.into();
    let about = (!about.is_empty()).then(|| small(about, t));
    let row = div()
        .flex()
        // In a narrow window the control goes under the words.
        .flex_wrap()
        .items_center()
        .gap_x(t.len(16.0))
        .gap_y(t.len(8.0))
        .child(says(title.into(), about, t).min_w(t.len(220.0)))
        .child(control);
    padded(row, t)
}

/// `rows` in one card, a line between each two.
pub(super) fn card(rows: impl IntoIterator<Item = Div>) -> Div {
    let mut card = div()
        .flex()
        .flex_col()
        .rounded(Radius::CARD)
        .border_1()
        .border_color(Palette::line())
        .bg(Palette::surface());
    for (i, row) in rows.into_iter().enumerate() {
        card = card.child(row.when(i > 0, |d| d.border_t_1().border_color(Palette::line())));
    }
    card
}

/// A card under its name, with something at the right end of that.
pub(super) fn group(name: impl Into<SharedString>, aside: Option<Div>, rows: impl IntoIterator<Item = Div>, t: Type) -> Div {
    let name = small(name, t).font_weight(FontWeight::MEDIUM);
    div()
        .flex()
        .flex_col()
        .gap(t.len(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(t.len(12.0))
                .min_h(t.control())
                .child(name)
                .children(aside),
        )
        .child(card(rows))
}

/// Buttons side by side.
pub(super) fn buttons(t: Type) -> Div {
    div().flex().flex_none().flex_wrap().items_center().gap(t.len(8.0))
}

/// One of a few choices in a row.
pub(super) struct Choice {
    pub label: SharedString,
    pub on: bool,
}

pub(super) fn choice(label: impl Into<SharedString>, on: bool) -> Choice {
    Choice { label: label.into(), on }
}

/// A field of one line that shows `placeholder` while it is empty.
pub(super) fn one_line(placeholder: &'static str, cx: &mut Context<Workspace>) -> Entity<TextArea> {
    cx.new(|cx| {
        let mut area = TextArea::new(placeholder, None, cx);
        area.set_height(Height { min: px(0.0), max_rows: 1 }, cx);
        area.set_single_line(cx);
        area.set_history(false);
        area
    })
}

/// Where Settings was asked to go to, until it is there, and what it marks since.
#[derive(Default)]
pub(crate) struct Goal {
    to: Rc<Cell<Option<Setting>>>,
    marked: Option<Setting>,
}

impl Goal {
    pub(super) fn set(&mut self, setting: Option<Setting>) {
        self.to.set(setting);
        self.marked = setting;
    }

    pub(super) fn marked(&self) -> Option<Setting> {
        self.marked
    }
}

impl Workspace {
    /// `el`, a row in a card: the page scrolls to it when Settings was asked for `setting`, and it
    /// stays marked.
    pub(super) fn spot(&self, setting: Setting, el: Div, t: Type) -> Div {
        self.spot_at(setting, el, px(0.0), t)
    }

    /// The same for a card with its name, which the mark goes around.
    pub(super) fn spot_card(&self, setting: Setting, el: Div, t: Type) -> Div {
        self.spot_at(setting, el, px(10.0), t)
    }

    fn spot_at(&self, setting: Setting, el: Div, around: Pixels, t: Type) -> Div {
        let marked = self.prefs.goal.marked() == Some(setting) && !self.prefs.finding();
        if !marked {
            return el;
        }
        let (to, scroll, reading) = (self.prefs.goal.to.clone(), self.page_scroll(t), self.prefs.reading());
        el.relative().child(
            canvas(
                move |bounds, window: &mut Window, _| {
                    if to.get() == Some(setting) {
                        crate::focus::scroll_into_view(&scroll, bounds, true, window);
                        // What is still read may push it down, so it is gone to again then.
                        if !reading {
                            to.set(None);
                        }
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .top(-around)
                .left(-around)
                .right(-around)
                .bottom(-around)
                .rounded(Radius::CARD)
                .border_1()
                .border_color(Palette::chosen_line()),
        )
    }

    /// Choices side by side, the one that is on outlined.
    pub(super) fn choices(
        &self,
        id: &'static str,
        choices: Vec<Choice>,
        t: Type,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + 'static,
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
        let pick = Rc::new(pick);
        for (i, Choice { label, on }) in choices.into_iter().enumerate() {
            let button = div().id((id, i)).relative().focus_visible(crate::ui::focus_ring);
            let tab = ElementId::Name(format!("{id}-tab-{i}").into());
            let pick = pick.clone();
            bar = bar.child(
                self.revealing(button, tab, &self.page_scroll(t), cx)
                    .flex()
                    .items_center()
                    .h(t.len(26.0))
                    .px(t.len(12.0))
                    .rounded(Radius::ROW)
                    .map(|d| chosen(d, on))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| pick(this, i, window, cx))),
            );
        }
        bar
    }

    /// A switch that is a button: `flip` hears what it is to be.
    pub(super) fn flip(
        &self,
        id: impl Into<SharedString>,
        on: bool,
        t: Type,
        cx: &mut Context<Self>,
        flip: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let id = id.into();
        let button = div().id(id.clone()).relative().flex_none().rounded_full().focus_visible(crate::ui::focus_ring);
        self.revealing(button, SharedString::from(format!("{id}-tab")), &self.page_scroll(t), cx)
            .cursor_pointer()
            .child(switch(on, t))
            .on_click(cx.listener(move |this, _, _, cx| {
                flip(this, !on, cx);
                cx.notify();
            }))
    }

    /// A button on a page.
    pub(super) fn press(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        kind: Kind,
        t: Type,
        cx: &mut Context<Self>,
        press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let id = id.into();
        let button = Button::new(id.clone(), label).kind(kind).render(t).relative();
        self.revealing(button, SharedString::from(format!("{id}-tab")), &self.page_scroll(t), cx)
            .on_click(cx.listener(move |this, _, window, cx| {
                press(this, window, cx);
                cx.notify();
            }))
    }

    /// The box around `field`, lit while it has the keyboard.
    pub(super) fn field(&self, field: &Entity<TextArea>, lead: Option<Icon>, t: Type, cx: &Context<Self>) -> Div {
        let typing = self.prefs.keyboard.as_ref() == Some(&field.read(cx).focus_handle(cx));
        div()
            .flex()
            .items_center()
            .gap(t.len(6.0))
            .h(t.control())
            .px(t.len(8.0))
            .rounded(Radius::CONTROL)
            .border_1()
            .border_color(if typing { Palette::muted() } else { Palette::line_strong() })
            .bg(Palette::well())
            .children(lead.map(|icon| icon.view(t.icon(), Palette::muted())))
            .child(div().flex().flex_1().min_w_0().child(field.clone()))
    }

    /// That, for something of a computer's: a command or a key.
    pub(super) fn code_field(&self, field: &Entity<TextArea>, t: Type, cx: &Context<Self>) -> Div {
        self.field(field, None, t, cx).font_family(face::MONO).text_size(t.mono())
    }

    /// A row that leads to `setting` on its page.
    pub(super) fn leads_to(&self, setting: Setting, about: impl Into<SharedString>, t: Type, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = SharedString::from(format!("to-{}", setting.title()));
        let el = row(setting.title(), about, Icon::ChevronRight.view(t.icon(), Palette::muted()), t);
        let el = el.id(id.clone()).relative().flex_nowrap().rounded(Radius::CARD).focus_visible(crate::ui::focus_ring);
        self.revealing(el, SharedString::from(format!("{id}-tab")), &self.page_scroll(t), cx)
            .cursor_pointer()
            .hover(|s| s.bg(Palette::hover()))
            .on_click(cx.listener(move |this, _, window, cx| this.show_setting(setting, window, cx)))
    }
}
