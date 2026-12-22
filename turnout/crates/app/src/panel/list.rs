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
        let needing = self.panel.needing();
        let place = div().flex().flex_1().min_w_0().items_center();
        let Some(first) = needing.first() else {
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
        let (id, says) = (first.id, say::need_you(needing.len()));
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
                .text_color(Palette::needs())
                .cursor_pointer()
                .hover(|s| s.bg(Palette::hover()))
                .active(crate::ui::pressed)
                .tab_index(0)
                .focus_visible(crate::ui::focus_ring)
                .tooltip(crate::tooltip::text(if room { tip } else { format!("{says}. {tip}") }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.show_chat(id, cx);
                    this.type_message(window, cx);
                }))
                .map(|d| match room {
                    true => d.child(says),
                    false => d.child(Icon::NeedsYou.view(t.len(14.0), Palette::needs())),
                }),
        )
    }

    pub(super) fn hide_button(&self, t: Type, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        icon_button("fold-sessions", Icon::ChevronsLeft, false, t)
            .tooltip(crate::tooltip::text("Hide sessions"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.left_open = false;
                this.left_narrow = false;
                cx.notify();
            }))
    }

    /// The list that shows, with a hairline over it once it is scrolled.
    fn the_list(&self, t: Type, window: &Window, cx: &mut Context<Self>) -> Div {
        let pane = self.panel.pane();
        let scrolled = pane.scroll.offset().y < px(-0.5);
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
            .child(self.lines(pane, t, window, cx));
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list)
            .children(self.nothing_here(t))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(1.0))
                    .when(scrolled, |d| d.bg(Palette::line())),
            )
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
                plain_line(format!("more:{folder}"), keyed, t)
                    .child(say::more(*hidden, all))
                    .on_click(cx.listener(move |this, _, _, cx| this.show_all(&path, !all, cx)))
                    .into_any_element()
            }
            Line::Archived => plain_line("archived-line".to_owned(), keyed, t)
                .child(div().flex_1().child("Archived"))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .w(t.len(28.0))
                        .justify_end()
                        .child(Icon::ChevronRight.view(t.small(), Palette::faint())),
                )
                .on_click(cx.listener(|this, _, _, cx| this.show_archived(cx)))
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
                    .child(folder.label.name.clone()),
            );
        plain_line(format!("folder:{path}"), keyed, t)
            .group("line")
            .text_color(Palette::text2())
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
                    .when(!pressed, |d| d.tooltip(crate::tooltip::text(tilde(&path))))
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
        if !p.pane().lines.is_empty() {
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
        self.open(folder.to_owned(), None, cx);
        self.type_message(window, cx);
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

/// A small, quiet line that does something when pressed.
fn plain_line(id: String, keyed: bool, t: Type) -> gpui::Stateful<Div> {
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
        .hover(|s| s.bg(quiet()).text_color(Palette::text2()))
        .active(|s| s.bg(Palette::raised()))
        .when(keyed, |d| d.map(super::rows::ring))
}
