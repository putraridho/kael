//! The `/` menu above the input box, as a sheet: the title set into a bright rule with the
//! position on the right, the typed word as its `›` filter, the rows (grouped by purpose when
//! the list keeps the table's order), the selected command's arguments and description under
//! a dashed rule, and the keys.

use kael_shared::domain::kbd::{cap, text};
use super::squeeze::{tightest, Tight};
use super::theme::Theme;
use crate::input::menu::{Item, Menu, MENU_ROWS};
use crate::render::look::Look;
use crate::render::sheet::{grouped_rows, sheet, Sheet, SheetRow};
use crate::render::wrap::wrap_to_width;

/// The most rows the selected item's description takes under the dashed rule.
const DETAIL_ROWS: usize = 2;

const KEYS: [(&str, &str); 3] = [(cap::UP_DOWN, "move"), (cap::ENTER, "run"), (cap::ESC, "close")];

/// The widest a row's description runs: a few words, not the help sentence.
const SHORT: usize = 40;

/// A row: what a command does in a few words on the left and its name flush right; a bare
/// choice or a file is its name alone.
fn sheet_row(item: &Item, selected: bool) -> (Option<&'static str>, SheetRow) {
    let (text, right) = if item.detail.is_empty() { (item.label.clone(), String::new()) } else { (short(item), item.label.clone()) };
    (item.group, SheetRow::new(text, "", selected).right(right))
}

/// What an item does in a few words: a command's short text from the table, else its
/// description without backticks, cut to [`SHORT`] columns.
fn short(item: &Item) -> String {
    let table = item.group.and_then(|_| crate::command_table::COMMANDS.iter().find(|c| c.name == item.label)).map(|c| c.short.to_string());
    table.unwrap_or_else(|| crate::render::truncate_to_width(&unticked(&item.detail), SHORT))
}

/// `text` with its backticks taken out: a menu shows words, not markup.
fn unticked(text: &str) -> String {
    text.replace('`', "")
}

/// About the selected item: its name with the arguments it takes, then what it does.
fn detail(item: &Item, w: usize, lk: &Look) -> Vec<String> {
    if item.usage.is_empty() && item.detail.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![if item.usage.is_empty() { lk.ink(&item.label) } else { format!("{} {}", lk.ink(&item.label), lk.faint(&item.usage)) }];
    rows.extend(wrap_to_width(&unticked(&item.detail), w).iter().filter(|l| !l.is_empty()).take(DETAIL_ROWS).map(|l| lk.secondary(l)));
    rows
}

/// The menu within `budget` rows: a taller one shows fewer items around the selected one, then
/// less detail, then no keys, but always its title and the selected row.
pub(super) fn menu_rows(m: &Menu, w: usize, budget: usize, th: &Theme) -> Vec<String> {
    let lk = Look::new(th.0);
    tightest(budget, MENU_ROWS, |t| menu_rows_in(m, w, t, &lk), Vec::len)
}

fn menu_rows_in(m: &Menu, w: usize, t: Tight, lk: &Look) -> Vec<String> {
    let shown = MENU_ROWS.min(t.body).max(1);
    let first = m.selected.saturating_sub(shown - 1);
    let count = match m.items.len() {
        1 => "1 match".to_string(),
        n if m.title.eq_ignore_ascii_case("commands") => format!("{n} commands"),
        n => format!("{n} matches"),
    };
    let rows = m.items.iter().enumerate().skip(first).take(shown).map(|(i, item)| sheet_row(item, i == m.selected)).collect();
    let mut about = m.current().map(|i| detail(i, w, lk)).unwrap_or_default();
    if let Some(cap) = t.aside {
        about.truncate(cap);
    }
    let s = Sheet {
        title: &m.title,
        right: if m.title.eq_ignore_ascii_case("commands") { text!(cap::CTRL_P, " · or / in the box").to_string() } else { String::new() },
        groups: grouped_rows(rows),
        detail: about,
        keys: if t.keys { KEYS.to_vec() } else { Vec::new() },
        keys_right: if t.keys { &count } else { "" },
        ..Sheet::default()
    };
    sheet(&s, w, lk)
}
