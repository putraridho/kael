//! The Shortcuts page: every key, and every command that is typed.

use gpui::{div, prelude::*, App, Context, Div};
use turnout_core::domain::settings::Setting;

use super::parts::{group as card_of, padded, small};
use crate::shortcuts::{ways, Shortcut, GROUPS};
use crate::theme::{face, Palette, Type};
use crate::ui::kbd;
use crate::window::Workspace;

impl Workspace {
    pub(super) fn shortcuts_page(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let keys = div().flex().flex_col().gap(t.len(20.0)).children(GROUPS.iter().map(|group| {
            let rows: Vec<Div> = group.shortcuts.iter().map(|shortcut| key_row(shortcut, t, cx)).collect();
            card_of(group.title, group.when.map(|when| small(when, t)), rows, t)
        }));
        div()
            .flex()
            .flex_col()
            .gap(t.len(20.0))
            .child(small("The commands you type are under the keys.", t))
            .child(keys)
            .child(self.spot_card(Setting::Commands, commands(t), t))
    }
}

/// The keys whose line has every word of `query`.
pub(super) fn found(query: &str) -> Vec<&'static Shortcut> {
    let query = query.to_lowercase();
    let has = |shortcut: &&Shortcut| {
        let does = shortcut.does.to_lowercase();
        query.split_whitespace().all(|word| does.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(word)))
    };
    GROUPS.iter().flat_map(|group| group.shortcuts).filter(has).collect()
}

/// What a key does, and its caps.
pub(super) fn key_row(shortcut: &Shortcut, t: Type, cx: &App) -> Div {
    let keymap = cx.key_bindings();
    let ways = ways(shortcut, &keymap.borrow());
    let row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x(t.len(16.0))
        .gap_y(t.len(4.0))
        .child(div().min_w_0().child(shortcut.does))
        .child(pressed_together(ways, t));
    padded(row, t).py(t.len(7.0))
}

/// Every command "/" has, with the words it takes.
fn commands(t: Type) -> Div {
    let rows = turnout_core::domain::palette::with_slash().map(|entry| {
        let names: Vec<String> = entry.names().map(|n| format!("/{n}")).collect();
        let takes = (!entry.takes.is_empty()).then(|| small(format!("Takes {}", entry.takes), t));
        let row = div()
            .flex()
            // In a narrow window what it does goes under the name.
            .flex_wrap()
            .items_start()
            .gap_x(t.len(16.0))
            .gap_y(t.len(2.0))
            .child(div().flex_none().w(t.len(190.0)).font_family(face::MONO).text_size(t.mono()).child(names.join(" ")))
            .child(div().flex().flex_col().flex_1().min_w(t.len(200.0)).child(entry.label).children(takes));
        padded(row, t).py(t.len(7.0))
    });
    let say = format!("Type / in the message box. {} runs these too, and finds your chats and settings.", crate::ui::shortcut("K"));
    card_of(Setting::Commands.title(), None, rows, t).child(small(say, t))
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
