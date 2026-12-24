//! The Shortcuts page.

use gpui::{div, prelude::*, App, Div};

use super::{heading, note};
use crate::shortcuts::{ways, GROUPS};
use crate::theme::{Palette, Type};
use crate::ui::kbd;

pub(super) fn shortcuts(t: Type, cx: &App) -> impl IntoElement {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let mut page = div()
        .flex()
        .flex_col()
        .gap(t.len(24.0))
        .child(note("The commands you type are under Commands.", t));
    for group in GROUPS {
        let mut list = div().flex().flex_col();
        for shortcut in group.shortcuts {
            list = list.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_x(t.len(16.0))
                    .gap_y(t.len(4.0))
                    .py(t.len(8.0))
                    .border_b_1()
                    .border_color(Palette::line())
                    .child(div().min_w_0().child(shortcut.does))
                    .child(pressed_together(ways(shortcut, &keymap), t)),
            );
        }
        page = page.child(
            div()
                .flex()
                .flex_col()
                .gap(t.len(2.0))
                .child(heading(group.title))
                .children(group.when.map(|when| note(when, t)))
                .child(list),
        );
    }
    page
}

/// The caps of each way, "or" between one and the next.
fn pressed_together(ways: Vec<Vec<String>>, t: Type) -> Div {
    let mut row = div().flex().flex_wrap().items_center().gap(t.len(6.0));
    for (i, caps) in ways.into_iter().enumerate() {
        let mut way = div().flex().flex_none().items_center().gap(t.len(4.0));
        if i > 0 {
            way = way.child(
                div()
                    .pr(t.len(2.0))
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child("or"),
            );
        }
        row = row.child(way.children(caps.iter().map(|cap| kbd(cap, t))));
    }
    row
}
