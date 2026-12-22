//! The panel itself, drawn: its header, the search field, the list that shows, the line at its
//! foot and the folder. Only the rows in view are built.

use gpui::{div, prelude::*, px, AnyElement, Context, Div, FontWeight, SharedString, Window};
use turnout_core::domain::sidebar::say;
use turnout_core::domain::sidebar::{FolderLine, Line};

use super::rows::{quiet, slot_button, Row};
use super::{Pane, Spot, View};
use crate::icon::Icon;
use crate::sessions::tilde;
use crate::theme::{Palette, Radius, Type};
use crate::ui::{icon_button, shortcut};
use crate::window::Workspace;

/// From the panel's edge to the box of a row, and from there to its text: together the one left
/// edge that every title, heading and field in the panel starts at.
pub(super) const BOX: f32 = 8.0;
pub(super) const TEXT: f32 = 8.0;

/// Below this width the header leaves out how many chats run.
const ROOM_FOR_COUNT: f32 = 226.0;

impl Workspace {
    pub(crate) fn sessions_pane(
        &self,
        t: Type,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let archived = self.panel.view == View::Archived;
        let mut pane = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .h_full()
            .bg(Palette::chrome())
            .border_r_1()
            .border_color(Palette::line());
        if archived {
            pane = pane.child(self.archived_header(t, width, cx));
        } else {
            pane = pane
                .child(self.panel_header(t, width, cx))
                .child(self.search_field(t, cx));
        }
        pane.child(self.the_list(t, window, cx))
            .children(self.panel_foot(t, cx))
            .child(self.folder_box(t, cx))
    }

    fn panel_header(&self, t: Type, width: f32, cx: &mut Context<Self>) -> Div {
        let folder = crate::sessions::folder_name(&self.session.folder).to_owned();
        let new = self.session.untouched();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(t.len(44.0))
            .pl(t.len(BOX + TEXT))
            .pr(t.len(BOX))
            .gap(t.len(8.0))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Sessions"),
            )
            .child(self.header_count(t, width, cx))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(t.len(2.0))
                    .child(
                        // Lit while the empty chat it starts is on screen: that one has no row
                        // until something is sent.
                        icon_button("new-session", Icon::Plus, new, t)
                            .tooltip(crate::tooltip::text(format!(
                                "New chat in {folder}  {}",
                                shortcut("N")
                            )))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let folder = this.session.folder.clone();
                                this.new_chat_in(&folder, window, cx);
                            })),
                    )
                    .child(self.hide_button(t, cx)),
            )
    }

    /// How many chats behind the one on screen need the person, which goes to the first of them,
    /// or how many run. The row that says so may be scrolled away, or another list may show.
    pub(super) fn header_count(&self, t: Type, width: f32, cx: &mut Context<Self>) -> Div {
        let room = width >= ROOM_FOR_COUNT * f32::from(t.body()) / 13.0;
        let (waiting, first) = self.panel.waiting();
        let place = div().flex().flex_1().min_w_0().items_center();
        let Some(first) = first else {
            let count = say::running(self.panel.running()).filter(|_| room);
            return place.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .children(count),
            );
        };
        let says = say::need_you(waiting);
        let tip = format!("Go to \u{201c}{}\u{201d}", first.title);
        place.child(
            div()
                .id("needs-you")
                .flex()
                .flex_none()
                .items_center()
                .gap(t.len(5.0))
                .h(t.len(22.0))
                // Its words stand where "2 running" stands.
                .mx(t.len(-6.0))
                .px(t.len(6.0))
                .rounded(Radius::KEY)
                .text_size(t.small())
                .text_color(Palette::needs_text())
                .cursor_pointer()
                .hover(|s| s.bg(Palette::hover()))
                .active(crate::ui::pressed)
                .tab_index(0)
                .focus_visible(crate::ui::focus_ring)
                .tooltip(crate::tooltip::text(if room { tip } else { format!("{says}. {tip}") }))
                .on_click(cx.listener(|this, _, window, cx| this.go_to_waiting(window, cx)))
                .map(|d| match room {
                    true => d.child(says),
                    false => d.child(Icon::NeedsYou.view(t.len(14.0), Palette::needs())),
                }),
        )
    }

    /// Goes to the chat that has waited longest for the person, and to its row.
    pub(crate) fn go_to_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.panel.waiting().1.map(|c| c.id) {
            self.back_to_chats(cx);
            self.show_chat(id, cx);
            self.type_message(window, cx);
        }
    }

    pub(super) fn hide_button(&self, t: Type, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        icon_button("fold-sessions", Icon::ChevronsLeft, false, t)
            .tooltip(crate::tooltip::text("Hide the panel"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.left_open = false;
                this.left_narrow = false;
                cx.notify();
            }))
    }

    /// The list that shows, with a hairline over it once it is scrolled, and one under it while
    /// there is more below.
    fn the_list(&self, t: Type, window: &Window, cx: &mut Context<Self>) -> Div {
        let pane = self.panel.pane();
        let gone = -pane.scroll.offset().y;
        let view = pane.scroll.bounds().size.height;
        // What the foot says has an edge of its own.
        let more = view > px(0.0)
            && gone + view < px(pane.tall - 0.5)
            && self.panel.picked.is_empty()
            && self.panel.bar.is_none();
        let edge = |shows: bool| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .h(px(1.0))
                .when(shows, |d| d.bg(Palette::line()))
        };
        let list = div()
            .id(match self.panel.view {
                View::Chats => "chats",
                View::Found => "found-chats",
                View::Archived => "archived-chats",
            })
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&pane.scroll)
            .track_focus(&self.panel.list)
            .px(t.len(BOX))
            .on_hover(cx.listener(|this, over: &bool, _, cx| this.pointer_on_list(*over, cx)))
            .on_mouse_move(cx.listener(|this, _, _, cx| this.pointer_on_list(true, cx)))
            // A menu belongs to the row it hangs from, which the wheel takes away.
            .on_scroll(cx.listener(|this, _, _, cx| {
                if this.panel.menu.take().is_some() {
                    cx.notify();
                }
            }))
            .child(self.lines(pane, t, window, cx));
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .capture_any_mouse_down(cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                if this.meant_for_notice(e.position, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(list)
            .children(self.nothing_here(t))
            .child(edge(gone > px(0.5)).top_0())
            .child(edge(more).bottom_0())
    }

    /// The rows in view, each in its place.
    fn lines(&self, pane: &Pane, t: Type, window: &Window, cx: &mut Context<Self>) -> Div {
        let mut all = div().relative().w_full().h(px(pane.tall));
        let mut last = None;
        for spot in pane.spots.iter().filter(|s| pane.near(s)) {
            let keyed = self.panel.keyed && pane.at.as_ref() == Some(&spot.line.id());
            let line = self.line(spot, keyed, t, window, cx);
            // The one with the ring goes over its neighbours.
            if keyed {
                last = Some(line);
            } else {
                all = all.child(line);
            }
        }
        all.children(last)
    }

    fn line(
        &self,
        spot: &Spot,
        keyed: bool,
        t: Type,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let calm = self.panel.menu.is_some();
        let going = spot.step == turnout_core::domain::sidebar::moves::Step::Goes;
        let el: AnyElement = match &spot.line {
            Line::Heading(section) => heading(section.title(), t).into_any_element(),
            Line::Folder(folder) => self.folder_line(folder, keyed, t, cx).into_any_element(),
            Line::Chat { chat, tall } => {
                let row = Row {
                    chat,
                    tall: *tall,
                    keyed,
                    going,
                    view: self.panel.view,
                };
                self.chat_row(row, t, window, cx).into_any_element()
            }
            Line::More {
                folder,
                hidden,
                all,
            } => {
                let (path, all) = (folder.clone(), *all);
                plain_line(format!("more:{folder}"), keyed, calm, t)
                    .child(say::more(*hidden, all))
                    .on_click(cx.listener(move |this, _, _, cx| this.show_all(&path, !all, cx)))
                    .into_any_element()
            }
            Line::Archived => leads_on("archived-line", "Archived".into(), keyed, calm, t)
                .on_click(cx.listener(|this, _, _, cx| this.show_archived(false, cx)))
                .into_any_element(),
            Line::Matches(n) => leads_on("archived-matches", say::matches(*n), keyed, calm, t)
                .on_click(cx.listener(|this, _, _, cx| this.show_archived(true, cx)))
                .into_any_element(),
        };
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(spot.top))
            .h(px(spot.height))
            .when(spot.shows < 1.0, |d| d.overflow_hidden().opacity(spot.shows))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .h(px(spot.full))
                    // A hair between the fills of two rows, so they never run into one.
                    .py(px(1.0))
                    .child(el),
            )
    }

    /// A folder's own line: its name, whether it's open, and a + for a new chat in it.
    fn folder_line(
        &self,
        folder: &FolderLine,
        keyed: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let path = folder.path.clone();
        let open = folder.open;
        let id = turnout_core::domain::sidebar::LineId::Folder(path.clone());
        let menu_open = self.menu_is_on(&id);
        let pressed = self.panel.pressed.as_ref() == Some(&id);
        let (to_fold, to_menu, to_new) = (path.clone(), path.clone(), path.clone());
        let chevron = if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        let label = div()
            .flex()
            .min_w_0()
            .font_weight(FontWeight::MEDIUM)
            .when(!folder.label.above.is_empty(), |d| {
                d.child(
                    div()
                        .min_w(t.len(12.0))
                        .truncate()
                        .text_color(Palette::muted())
                        .child(folder.label.above.clone()),
                )
            })
            .child(
                div()
                    .min_w_0()
                    .flex_shrink_0()
                    .max_w_full()
                    .truncate()
                    // Brighter than the chats under it, or it is hard to find among them.
                    .text_color(Palette::text())
                    .child(folder.label.name.clone()),
            );
        let calm = self.panel.menu.is_some();
        let tip = super::tip::of_folder(cx.entity().downgrade(), &path);
        plain_line(format!("folder:{path}"), keyed, calm, t)
            .when(!calm, |d| d.group("line"))
            .when(menu_open, |d| d.bg(quiet()))
            .on_hover(cx.listener(|this, over: &bool, _, _| this.left_line(*over)))
            .on_click(cx.listener(move |this, _, _, cx| this.fold_folder(&to_fold, !open, cx)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    this.folder_menu(&to_menu, e.position, cx);
                }),
            )
            .child(
                div()
                    // Not on the whole line: the + at its end says what it does itself.
                    .id(gpui::ElementId::Name(format!("path:{path}").into()))
                    .when(!pressed, |d| d.tooltip(tip))
                    .flex()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .items_center()
                    .gap(t.len(4.0))
                    .child(label)
                    .child(chevron.view(t.small(), Palette::faint())),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .w(t.len(28.0))
                    .h(t.len(20.0))
                    .when(folder.hidden > 0, |d| {
                        d.child(
                            div()
                                .text_color(Palette::muted())
                                .group_hover("line", |s| s.invisible())
                                .when(keyed, |d| d.invisible())
                                .child(folder.hidden.to_string()),
                        )
                    })
                    .child(
                        slot_button(format!("new-in:{path}"), Icon::Plus, keyed, false, t)
                            .tooltip(crate::tooltip::text(format!(
                                "New chat in {}",
                                folder.label.full()
                            )))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.new_chat_in(&to_new, window, cx);
                            })),
                    ),
            )
    }

    /// The pointer came onto a line or left it: the tooltip of one just pressed may show again.
    pub(super) fn left_line(&mut self, over: bool) {
        if !over {
            self.panel.pressed = None;
        }
    }

    /// What the list says when it has no rows.
    fn nothing_here(&self, t: Type) -> Option<Div> {
        let p = &self.panel;
        if p.pane().lines.iter().any(|l| !matches!(l, Line::Matches(_))) {
            return None;
        }
        let (title, more): (SharedString, SharedString) = match p.view {
            View::Chats if !p.read => return None,
            View::Chats => (
                "No chats yet".into(),
                "What you send is kept here, by folder.".into(),
            ),
            View::Found => (
                "No chats match".into(),
                "Try fewer words, or part of one.".into(),
            ),
            View::Archived if p.only_found => (
                "No matches left".into(),
                "What matched is no longer archived.".into(),
            ),
            View::Archived => (
                "Nothing archived".into(),
                "Archived chats leave the list and wait here.".into(),
            ),
        };
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .px(t.len(BOX + TEXT))
                .pt(t.len(10.0))
                .flex()
                .flex_col()
                .gap(t.len(2.0))
                .child(div().text_color(Palette::text2()).child(title))
                .child(
                    div()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child(more),
                ),
        )
    }

    /// The folder the chat on screen works in, and the way to another.
    fn folder_box(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let folder = self.session.folder.clone();
        div()
            .id("folder")
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(8.0))
            .m(t.len(BOX))
            .px(t.len(TEXT))
            .py(t.len(8.0))
            .rounded(Radius::CONTROL)
            .border_1()
            .border_color(Palette::line())
            .cursor_pointer()
            .hover(|s| s.bg(quiet()))
            .active(|s| s.bg(Palette::raised()))
            .tab_index(0)
            .focus_visible(crate::ui::focus_ring)
            .tooltip(crate::tooltip::text(format!(
                "Open another folder. This one is {}",
                tilde(&folder)
            )))
            .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx)))
            .child(Icon::Folder.view(t.icon(), Palette::text2()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .child(crate::sessions::folder_name(&folder).to_owned()),
                    )
                    .child(
                        // What doesn't fit is left out at the start already; the end tells
                        // folders apart.
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .text_size(t.small())
                            .text_color(Palette::muted())
                            .child(self.panel.path.1.clone()),
                    ),
            )
            .child(Icon::ChevronsUpdown.view(t.icon(), Palette::muted()))
    }

    /// A new chat in `folder`, with the keyboard in its message box, whatever had it before.
    pub(crate) fn new_chat_in(
        &mut self,
        folder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_chat(folder.to_owned(), cx);
        self.type_message(window, cx);
    }

    /// A new chat in `folder`, whichever way it was asked for. It is in no list of archived
    /// chats or of finds, so every chat shows again.
    pub(crate) fn new_chat(&mut self, folder: String, cx: &mut Context<Self>) {
        self.back_to_chats(cx);
        self.open(folder, None, cx);
    }
}

/// A heading over the rows under it.
fn heading(title: &'static str, t: Type) -> Div {
    div()
        .flex()
        .items_center()
        .size_full()
        .px(t.len(TEXT))
        .text_size(t.small())
        .font_weight(FontWeight::MEDIUM)
        .text_color(Palette::muted())
        .child(title)
}

/// A quiet line that leads to another list.
fn leads_on(
    id: &str,
    says: String,
    keyed: bool,
    calm: bool,
    t: Type,
) -> gpui::Stateful<Div> {
    plain_line(id.to_owned(), keyed, calm, t)
        .child(div().flex_1().child(says))
        .child(
            div()
                .flex()
                .flex_none()
                .w(t.len(28.0))
                .justify_end()
                .child(Icon::ChevronRight.view(t.small(), Palette::faint())),
        )
}

/// A small, quiet line that does something when pressed. `calm`: it doesn't answer the pointer,
/// which is over a menu.
fn plain_line(id: String, keyed: bool, calm: bool, t: Type) -> gpui::Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex()
        .items_center()
        .size_full()
        .gap(t.len(6.0))
        .px(t.len(TEXT))
        .rounded(Radius::ROW)
        .text_size(t.small())
        .text_color(Palette::muted())
        .cursor_pointer()
        .when(!calm, |d| {
            d.hover(|s| s.bg(quiet()).text_color(Palette::text2()))
                .active(|s| s.bg(Palette::raised()))
        })
        .when(keyed, |d| d.map(super::rows::ring))
}
