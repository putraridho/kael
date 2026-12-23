//! The menu of a chat's row, and of a folder's: opened with "…", a right-click, or the
//! keyboard's menu key.

use gpui::{deferred, div, prelude::*, px, Context, Pixels, Point, Window};
use turnout_core::domain::live::ChatId;
use turnout_core::domain::sidebar::keys::folder_above;
use turnout_core::domain::sidebar::say::STOP_FIRST;
use turnout_core::domain::sidebar::{arrange, ChatLine, Line, LineId};

use super::{Bar, Named, Panel, RowMenu, View};
use crate::drafts::Slot;
use crate::icon::Icon;
use crate::theme::{Palette, Type};
use crate::ui::{divider, menu, MenuRow};
use crate::window::Workspace;

/// Whether the row of `chat` has a menu: all but the empty new chat's.
pub(super) fn has_menu(chat: &ChatLine) -> bool {
    chat.key.is_some() || chat.draft || chat.when_ms > 0
}

/// What a menu acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Of {
    /// One chat, or the picked ones when the row is one of them.
    Chats(Vec<String>),
    /// A folder.
    Folder(String),
    /// The unsent new chat of a folder.
    Draft(String),
    /// A chat of this window that has nothing saved yet: its first turn runs, or failed.
    Unsaved(ChatId),
}

/// What a row of a menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Rename,
    Pin(bool),
    Select,
    Archive,
    Restore,
    Delete,
    New,
    Fold(bool),
    SelectAll,
    Discard,
}

/// A row of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    act: Act,
    label: String,
    /// Why it can't be used now.
    why_not: Option<&'static str>,
    /// The key that does it without the menu.
    key: Option<&'static str>,
    /// A hairline goes over it.
    apart: bool,
}

impl Item {
    fn new(act: Act, label: impl Into<String>) -> Self {
        Self {
            act,
            label: label.into(),
            why_not: None,
            key: match act {
                Act::Rename => Some("F2"),
                Act::Delete if cfg!(target_os = "macos") => Some("\u{232b}"),
                Act::Delete => Some("Del"),
                _ => None,
            },
            apart: false,
        }
    }

    fn apart(mut self) -> Self {
        self.apart = true;
        self
    }

    fn unless(mut self, not: bool, why: &'static str) -> Self {
        self.why_not = not.then_some(why);
        self
    }

    fn icon(&self) -> Icon {
        match self.act {
            Act::Rename => Icon::Edit,
            Act::Pin(_) => Icon::Pin,
            Act::Select | Act::SelectAll => Icon::Select,
            Act::Archive => Icon::Archive,
            Act::Restore => Icon::Rewind,
            Act::Delete | Act::Discard => Icon::Trash,
            Act::New => Icon::Plus,
            Act::Fold(true) => Icon::ChevronDown,
            Act::Fold(false) => Icon::ChevronRight,
        }
    }
}

/// The rows for `chats`, of which `running` have a turn running.
fn chat_items(chats: &[&ChatLine], running: usize, archived: bool) -> Vec<Item> {
    let none_free = running == chats.len();
    let stop = STOP_FIRST;
    let delete = |label: String| {
        Item::new(Act::Delete, label)
            .unless(none_free, stop)
    };
    let n = chats.len();
    if archived {
        return match n {
            1 => vec![
                Item::new(Act::Restore, "Restore"),
                Item::new(Act::Select, "Select"),
                delete("Delete\u{2026}".into()).apart(),
            ],
            _ => vec![
                Item::new(Act::Restore, format!("Restore {n} chats")),
                delete(format!("Delete {n} chats\u{2026}")).apart(),
            ],
        };
    }
    let pinned = chats.iter().all(|c| c.pinned);
    let pin = if pinned { "Unpin" } else { "Pin" };
    match n {
        1 => vec![
            // The turn there saves over a name given meanwhile.
            Item::new(Act::Rename, "Rename")
                .unless(chats.iter().any(|c| c.runs_in.is_some()), "Once the turn ends"),
            Item::new(Act::Pin(!pinned), pin),
            Item::new(Act::Select, "Select"),
            Item::new(Act::Archive, "Archive")
                .unless(none_free, stop)
                .apart(),
            delete("Delete\u{2026}".into()),
        ],
        _ => vec![
            Item::new(Act::Pin(!pinned), format!("{pin} {n} chats")),
            Item::new(Act::Archive, format!("Archive {n} chats"))
                .unless(none_free, stop)
                .apart(),
            delete(format!("Delete {n} chats\u{2026}")),
        ],
    }
}

/// The rows for a chat that has nothing saved yet: while its first turn runs, the same ones in
/// the same places as once it is.
fn unsaved_items(running: bool) -> Vec<Item> {
    if !running {
        return vec![
            Item::new(Act::Rename, "Rename"),
            Item::new(Act::Discard, "Discard the chat").apart(),
        ];
    }
    let (stop, wait) = (STOP_FIRST, "Once the turn ends");
    vec![
        Item::new(Act::Rename, "Rename"),
        Item::new(Act::Pin(true), "Pin").unless(true, wait),
        Item::new(Act::Select, "Select").unless(true, wait),
        Item::new(Act::Archive, "Archive").unless(true, stop).apart(),
        Item::new(Act::Delete, "Delete\u{2026}").unless(true, stop),
    ]
}

/// The row of `labels` that a typed `letter` goes to: the next that starts with it, from the one
/// after `on`, and around.
fn typed_to(labels: &[&str], on: Option<usize>, letter: char) -> Option<usize> {
    let starts = |i: &usize| {
        let first = labels[*i].chars().next();
        first.is_some_and(|c| c.to_lowercase().eq(letter.to_lowercase()))
    };
    let n = labels.len();
    let from = on.map_or(0, |i| i + 1);
    (0..n).map(|i| (from + i) % n).find(starts)
}

/// The saved chats listed under `folder`. Its pinned ones and the ones in Active are elsewhere.
fn chats_in<'a>(lines: &'a [Line], folder: &'a str) -> impl Iterator<Item = &'a str> {
    lines
        .iter()
        .skip_while(move |l| !matches!(l, Line::Folder(f) if f.path == folder))
        .skip(1)
        .take_while(|l| matches!(l, Line::Chat { .. } | Line::More { .. }))
        .filter_map(|l| l.chat()?.key.as_deref())
}

fn folder_items(open: bool) -> Vec<Item> {
    vec![
        Item::new(Act::New, "New chat here"),
        if open {
            Item::new(Act::Fold(false), "Hide its chats")
        } else {
            Item::new(Act::Fold(true), "Show its chats")
        },
        Item::new(Act::SelectAll, "Select its chats"),
    ]
}

/// Where a menu `size` big goes so it stays `margin` inside the window: at `at`, or as far back
/// from it as it takes.
fn placed(at: Point<Pixels>, size: (Pixels, Pixels), window: (Pixels, Pixels)) -> Point<Pixels> {
    let margin = px(8.0);
    let fit = |at: Pixels, size: Pixels, room: Pixels| at.min(room - size - margin).max(margin);
    gpui::point(fit(at.x, size.0, window.0), fit(at.y, size.1, window.1))
}

impl Panel {
    /// A chat that was just saved for the first time has another line from now on: the menu or
    /// the field open on the old one goes along.
    pub(super) fn saved_now(&mut self) {
        let line = |all: &[ChatLine], id: ChatId| {
            let chat = all.iter().find(|c| c.live == Some(id))?;
            Some((chat.id.clone(), chat.key.clone()?))
        };
        if let Some(menu) = &mut self.menu {
            if let Of::Unsaved(id) = menu.of {
                if let Some((id, key)) = line(&self.all, id) {
                    (menu.line, menu.of) = (id, Of::Chats(vec![key]));
                }
            }
        }
        if let Some(rename) = &mut self.rename {
            if let Named::Loaded(id) = rename.of {
                if let Some((id, key)) = line(&self.all, id) {
                    (rename.line, rename.of) = (id, Named::Saved(key));
                }
            }
        }
    }
}

impl Workspace {
    /// Whether a menu is open on `line`.
    pub(super) fn menu_is_on(&self, line: &LineId) -> bool {
        self.panel.menu.as_ref().is_some_and(|m| m.line == *line)
    }

    /// Opens the menu of the chat on `line` at `at`: the picked chats' when it is one of them.
    pub(super) fn chat_menu(&mut self, line: &LineId, at: Point<Pixels>, cx: &mut Context<Self>) {
        let p = &mut self.panel;
        let LineId::Chat(key) = line else {
            let mut chats = p.pane().lines.iter().filter_map(Line::chat);
            let Some(chat) = chats.find(|c| c.id == *line).filter(|c| has_menu(c)) else {
                return;
            };
            let of = match chat.live {
                Some(id) if !chat.draft => Of::Unsaved(id),
                _ => Of::Draft(chat.folder.clone()),
            };
            p.pane_mut().at = Some(line.clone());
            p.menu = Some(RowMenu {
                of,
                at,
                line: line.clone(),
                on: None,
            });
            self.menu = None;
            cx.notify();
            return;
        };
        let keys = if p.picked.has(key) {
            p.picked.keys().to_vec()
        } else {
            vec![key.clone()]
        };
        p.pane_mut().at = Some(line.clone());
        p.menu = Some(RowMenu {
            of: Of::Chats(keys),
            at,
            line: line.clone(),
            on: None,
        });
        self.menu = None;
        cx.notify();
    }

    pub(super) fn folder_menu(&mut self, folder: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.panel.menu = Some(RowMenu {
            of: Of::Folder(folder.to_owned()),
            at,
            line: LineId::Folder(folder.to_owned()),
            on: None,
        });
        self.menu = None;
        cx.notify();
    }

    /// The "…" of a row, or the keyboard's menu key on it: the menu under the row, or shut if it
    /// is open there already.
    pub(super) fn menu_under(&mut self, line: &LineId, window: &Window, cx: &mut Context<Self>) {
        if self.menu_is_on(line) {
            self.panel.menu = None;
            cx.notify();
            return;
        }
        let t = Self::t(cx);
        let pane = self.panel.pane();
        let view = pane.scroll.bounds();
        let y = pane
            .spots
            .iter()
            .find(|s| s.line.id() == *line)
            .map_or(0.0, |s| s.top + s.height);
        let keyboard = window.last_input_was_keyboard();
        let x = if keyboard {
            view.left() + t.len(16.0)
        } else {
            view.right() - t.len(34.0)
        };
        let at = gpui::point(x, view.top() + pane.scroll.offset().y + px(y) + px(2.0));
        match line {
            LineId::Folder(folder) => {
                let folder = folder.clone();
                self.folder_menu(&folder, at, cx);
            }
            _ => self.chat_menu(line, at, cx),
        }
        if let Some(menu) = self.panel.menu.as_mut().filter(|_| keyboard) {
            menu.on = Some(0);
        }
    }

    fn items(&self) -> Vec<Item> {
        let p = &self.panel;
        match p.menu.as_ref().map(|m| &m.of) {
            Some(Of::Chats(keys)) => {
                let chats: Vec<ChatLine> = keys.iter().filter_map(|k| p.chat(k)).collect();
                let busy = chats
                    .iter()
                    .filter(|c| c.busy() || c.key.as_deref().is_some_and(|k| self.chat_busy(k)))
                    .count();
                let refs: Vec<&ChatLine> = chats.iter().collect();
                chat_items(&refs, busy, p.view == View::Archived)
            }
            Some(Of::Folder(folder)) => folder_items(!p.fold.closed.contains(folder)),
            Some(Of::Draft(_)) => vec![Item::new(Act::Discard, "Discard the draft")],
            Some(Of::Unsaved(id)) => match p.loaded(*id) {
                Some(chat) => unsaved_items(chat.busy()),
                None => Vec::new(),
            },
            None => Vec::new(),
        }
    }

    /// The open menu, over everything.
    pub(crate) fn panel_menu(
        &self,
        t: Type,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let open = self.panel.menu.as_ref()?;
        let items = self.items();
        if items.is_empty() {
            return None;
        }
        let lines = items.iter().filter(|i| i.apart).count();
        let height = t.len(26.0) * items.len() as f32 + px(9.0) * lines as f32 + t.len(8.0) + px(2.0);
        let width = if items.iter().any(|i| i.why_not.is_some()) {
            t.len(250.0)
        } else {
            t.len(190.0)
        };
        let vp = window.viewport_size();
        let at = placed(open.at, (width, height), (vp.width, vp.height));
        let mut list = menu(t).w(width);
        for (i, item) in items.into_iter().enumerate() {
            let red = matches!(item.act, Act::Delete | Act::Discard) && item.why_not.is_none();
            let mut row = MenuRow::new(("row-menu", i), item.label.clone())
                .lead(item.icon().view(
                    t.icon(),
                    match item.why_not {
                        _ if red => Palette::failed(),
                        Some(_) => Palette::muted(),
                        None => Palette::text2(),
                    },
                ))
                .off(item.why_not.is_some());
            if let Some(hint) = item.why_not.or(item.key) {
                row = row.hint(hint);
            }
            if item.apart {
                list = list.child(divider());
            }
            list = list.child(
                row.render(t)
                    .when(red, |d| d.text_color(Palette::failed()))
                    .when(open.on == Some(i), |d| d.bg(Palette::hover()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.press_menu(i, window, cx);
                    })),
            );
        }
        Some(
            deferred(
                div()
                    .absolute()
                    .left(at.x)
                    .top(at.y)
                    .occlude()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.panel.menu = None;
                        cx.notify();
                    }))
                    .child(crate::ui::enter("row-menu", list, -4.0)),
            )
            .with_priority(2),
        )
    }

    /// Up and Down in the open menu.
    pub(super) fn step_menu(&mut self, down: bool, cx: &mut Context<Self>) {
        let n = self.items().len();
        if let Some(menu) = self.panel.menu.as_mut().filter(|_| n > 0) {
            menu.on = Some(match (menu.on, down) {
                (None, true) => 0,
                (None, false) => n - 1,
                (Some(i), true) => (i + 1) % n,
                (Some(i), false) => (i + n - 1) % n,
            });
            cx.notify();
        }
    }

    /// A letter typed with the menu open goes to a row, never to the box behind it.
    pub(super) fn type_in_menu(&mut self, letter: char, cx: &mut Context<Self>) {
        let items = self.items();
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        if let Some(menu) = &mut self.panel.menu {
            menu.on = typed_to(&labels, menu.on, letter).or(menu.on);
            cx.notify();
        }
    }

    /// F2 or Delete with the menu open: what the row that names the key does.
    pub(super) fn key_of_menu(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let act = if key == "f2" { Act::Rename } else { Act::Delete };
        let row = self.items().iter().position(|i| i.act == act);
        if let Some(row) = row {
            self.press_menu(row, window, cx);
        }
    }

    /// Does what row `i` of the open menu says, or says why it can't be done, and shuts it.
    pub(super) fn press_menu(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.items().into_iter().nth(i);
        let (Some(item), Some(open)) = (item, self.panel.menu.take()) else {
            return;
        };
        cx.notify();
        if let Some(why) = item.why_not {
            let line = match item.act {
                Act::Rename => "You can rename it once the turn ends",
                Act::Pin(_) => "You can pin it once the turn ends",
                Act::Select => "You can select it once the turn ends",
                _ => why,
            };
            self.say(Bar::Problem(line.into()), cx);
            return;
        }
        match open.of {
            Of::Chats(keys) => match item.act {
                Act::Rename => self.start_row_rename(&open.line, window, cx),
                Act::Pin(on) => self.pin_chats(&keys, on, cx),
                Act::Select => {
                    if let Some(key) = keys.first() {
                        self.panel.picked.flip(key);
                    }
                }
                Act::Archive => self.archive_chats(&keys, cx),
                Act::Restore => self.restore_chats(&keys, cx),
                Act::Delete => self.ask_delete(&keys, window, cx),
                _ => {}
            },
            Of::Unsaved(id) => match item.act {
                Act::Rename => self.start_row_rename(&open.line, window, cx),
                Act::Discard => self.discard_unsaved(id, cx),
                _ => {}
            },
            Of::Draft(folder) => {
                self.drafts.take(&Slot::New(folder));
                self.panel.changed_by_hand();
            }
            Of::Folder(folder) => match item.act {
                Act::New => self.new_chat_in(&folder, window, cx),
                Act::Fold(open) => self.fold_folder(&folder, open, cx),
                Act::SelectAll => {
                    // All of them, so none is picked out of sight.
                    self.panel.fold.closed.remove(&folder);
                    self.panel.fold.all.insert(folder.clone());
                    self.panel.changed_by_hand();
                    let p = &mut self.panel;
                    let lines = arrange(&p.all, &p.live, &p.shelf, &p.recent, &p.fold);
                    p.picked.only(chats_in(&lines, &folder));
                }
                _ => {}
            },
        }
    }

    /// The folder line over the keyboard's place.
    pub(super) fn key_to_folder(&mut self) {
        let pane = &mut self.panel.chats;
        if let Some(over) = pane.at.as_ref().and_then(|at| folder_above(&pane.lines, at)) {
            pane.at = Some(over);
            pane.reveal.clone_from(&pane.at);
        }
    }

    /// The line the keyboard is on.
    pub(crate) fn keyed_line(&self) -> Option<Line> {
        let pane = self.panel.pane();
        let at = pane.at.as_ref()?;
        pane.lines.iter().find(|l| l.id() == *at).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use turnout_core::domain::session::SessionRow;

    fn chat(key: &str, pinned: bool) -> ChatLine {
        ChatLine::saved(&SessionRow {
            key: key.into(),
            title: key.into(),
            folder: "/w".into(),
            saved_ms: 1,
            turns: 1,
            pinned,
            tags: Vec::new(),
            also_open: None,
            runs_in: None,
        })
    }

    fn labels(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.label.as_str()).collect()
    }

    #[test]
    fn one_chat_has_its_actions_and_several_only_what_fits_them_all() {
        let (a, b) = (chat("a", true), chat("b", false));
        assert_eq!(
            labels(&chat_items(&[&a], 0, false)),
            ["Rename", "Unpin", "Select", "Archive", "Delete\u{2026}"]
        );
        assert_eq!(
            labels(&chat_items(&[&a, &b], 0, false)),
            ["Pin 2 chats", "Archive 2 chats", "Delete 2 chats\u{2026}"]
        );
        assert_eq!(
            labels(&chat_items(&[&a], 0, true)),
            ["Restore", "Select", "Delete\u{2026}"]
        );
    }

    #[test]
    fn a_running_chat_can_be_renamed_but_not_archived_or_deleted() {
        let a = chat("a", false);
        let items = chat_items(&[&a], 1, false);
        let stopped: Vec<&str> = items
            .iter()
            .filter(|i| i.why_not.is_some())
            .map(|i| i.label.as_str())
            .collect();
        assert_eq!(stopped, ["Archive", "Delete\u{2026}"]);
        let b = chat("b", false);
        let items = chat_items(&[&a, &b], 1, false);
        assert!(items.iter().all(|i| i.why_not.is_none()), "the other one can be");
    }

    #[test]
    fn a_chat_not_saved_yet_can_be_named_and_its_rows_stay_where_they_are_once_it_is() {
        let running = unsaved_items(true);
        let a = chat("a", false);
        assert_eq!(labels(&running), labels(&chat_items(&[&a], 1, false)));
        let free: Vec<&Item> = running.iter().filter(|i| i.why_not.is_none()).collect();
        assert_eq!(free.len(), 1);
        assert_eq!(free[0].act, Act::Rename);
        assert_eq!(labels(&unsaved_items(false)), ["Rename", "Discard the chat"]);
    }

    #[test]
    fn a_letter_goes_to_the_next_row_that_starts_with_it() {
        let rows = ["Rename", "Pin", "Select", "Archive", "Restore"];
        assert_eq!(typed_to(&rows, None, 'r'), Some(0));
        assert_eq!(typed_to(&rows, Some(0), 'R'), Some(4));
        assert_eq!(typed_to(&rows, Some(4), 'r'), Some(0));
        assert_eq!(typed_to(&rows, Some(2), 'x'), None);
        assert_eq!(typed_to(&[], None, 'x'), None);
    }

    #[test]
    fn a_menu_stays_in_the_window() {
        let window = (px(800.0), px(600.0));
        let size = (px(190.0), px(150.0));
        let at = |x, y| placed(gpui::point(px(x), px(y)), size, window);
        assert_eq!(at(100.0, 100.0), gpui::point(px(100.0), px(100.0)));
        assert_eq!(at(790.0, 590.0), gpui::point(px(602.0), px(442.0)));
        assert_eq!(at(-20.0, 0.0), gpui::point(px(8.0), px(8.0)));
    }
}
