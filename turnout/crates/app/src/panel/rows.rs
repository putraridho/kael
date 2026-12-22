//! A chat's row: its title, and at the end one slot that holds its age, or the mark of what it
//! is doing, or, under the pointer, its menu button, or its tick box. Whatever is in the slot,
//! nothing else in the row moves.

use gpui::{div, prelude::*, px, AnyElement, Context, Div, Hsla, Pixels, SharedString, Stateful,
    Window};
use turnout_core::domain::elsewhere::Place;
use turnout_core::domain::sidebar::find::By;
use turnout_core::domain::sidebar::say::age;
use turnout_core::domain::sidebar::{ChatLine, Doing, LineId};
use turnout_core::infrastructure::engine::now_ms;

use super::list::{BOX, TEXT};
use super::{Bar, View};
use crate::icon::Icon;
use crate::sessions::tilde;
use crate::theme::{Palette, Radius, Type};
use crate::window::Workspace;

/// A chat to draw, and how.
pub(super) struct Row<'a> {
    pub(super) chat: &'a ChatLine,
    pub(super) tall: bool,
    /// The keyboard is on it.
    pub(super) keyed: bool,
    /// It is on its way out: it takes no clicks.
    pub(super) going: bool,
    pub(super) view: View,
}

/// The fill under the pointer: half of the open row's, so the open one always stands out.
pub(super) fn quiet() -> Hsla {
    Hsla::from(Palette::raised()).alpha(0.5)
}

/// How wide a chat's title can be in a panel `width` wide before it is cut.
pub(super) fn room_for_title(chat: &ChatLine, width: f32, t: Type) -> Pixels {
    let place = if chat.also_open.is_some() {
        t.small() + t.len(8.0)
    } else {
        px(0.0)
    };
    px(width) - t.len(2.0 * (BOX + TEXT) + 36.0) - place - px(1.0)
}

/// The ring on what the keyboard is on.
pub(super) fn ring(d: Stateful<Div>) -> Stateful<Div> {
    let mut d = d;
    let style = crate::ui::focus_ring(gpui::StyleRefinement::default());
    d.style().refine(&style);
    d
}

/// A button in the slot at the end of a line, there under the pointer, or while `shown`.
pub(super) fn slot_button(
    id: String,
    icon: Icon,
    shown: bool,
    lit: bool,
    t: Type,
) -> Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .absolute()
        .top(t.len(-1.0))
        // The glyph, not its box, ends where the ages end.
        .right(t.len(-4.0))
        .flex()
        .items_center()
        .justify_center()
        .size(t.len(22.0))
        .rounded(Radius::KEY)
        .cursor_pointer()
        .when(!shown && !lit, |d| {
            d.invisible().group_hover("line", |s| s.visible())
        })
        .when(lit, |d| d.bg(Palette::line_strong()))
        .hover(|s| s.bg(Palette::line_strong()))
        .active(crate::ui::pressed)
        .child(icon.view(t.icon(), Palette::text2()))
}

/// The box that shows whether a chat is picked.
fn tick(on: bool, t: Type) -> Div {
    let size = t.len(14.0);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(Radius::KEY)
        .border_1()
        .when(on, |d| {
            d.bg(Palette::text())
                .border_color(Palette::text())
                .child(Icon::Done.view(size - px(3.0), Palette::bg()))
        })
        .when(!on, |d| d.border_color(Palette::faint()))
}

/// The mark of what a chat is doing, for the slot; `None` when it does nothing.
fn mark(doing: Doing, t: Type) -> Option<AnyElement> {
    let (icon, color): (Icon, Hsla) = match doing {
        Doing::Nothing => return None,
        Doing::Running => (Icon::Running, Palette::text2().into()),
        Doing::NeedsYou => (Icon::NeedsYou, Palette::needs().into()),
        Doing::Failed => (Icon::Failed, Palette::failed().into()),
        Doing::Finished => (Icon::Done, Palette::text().into()),
        Doing::Stopped => (Icon::Stop, Palette::muted().into()),
    };
    Some(icon.view(t.len(14.0), color).into_any_element())
}

impl Workspace {
    pub(super) fn chat_row(
        &self,
        row: Row,
        t: Type,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Row {
            chat,
            tall,
            keyed,
            going,
            view,
        } = row;
        let p = &self.panel;
        // Pressed, it reads as open at once, while its turns are being read.
        let open = chat.open || (chat.key.is_some() && chat.key.as_deref() == self.opening_key());
        let id = chat.id.clone();
        let name = match &chat.id {
            LineId::Chat(key) => key.clone(),
            other => format!("{other:?}"),
        };
        let going_id = if going { "going" } else { "chat" };
        let picking = !p.picked.is_empty() && chat.key.is_some();
        let picked = chat.key.as_deref().is_some_and(|k| p.picked.has(k));
        let menu_open = self.menu_is_on(&id);
        let asked = matches!((&p.bar, &chat.key), (Some(Bar::Delete(a)), Some(k)) if a.ready.contains(k));
        let renaming = p.rename.as_ref().filter(|r| r.line == id);
        let found_at = view == View::Found && p.found.at.as_ref() == Some(&id) && self.panel.searching;
        let active = tall && view == View::Chats;
        // In its folder a chat that did nothing lately shows its age; one that ended is marked
        // only while it is in Active.
        let doing = match chat.doing {
            Doing::Finished | Doing::Failed | Doing::Stopped if !active => Doing::Nothing,
            other => other,
        };
        let title: AnyElement = match renaming {
            Some(rename) => div()
                .flex_1()
                .min_w_0()
                // The field's text stands where the title's stood.
                .mx(px(-5.0))
                .px(px(4.0))
                .rounded(Radius::KEY)
                .border_1()
                .border_color(Palette::line_strong())
                .bg(Palette::bg())
                .text_color(Palette::text())
                .child(rename.field.clone())
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(if open || active {
                    Palette::text()
                } else {
                    Palette::text2()
                })
                .child(self.titled(chat, view))
                .into_any_element(),
        };
        let slot = if picking {
            div().child(tick(picked, t))
        } else {
            let rest: AnyElement = match mark(doing, t) {
                Some(mark) => mark,
                None if chat.draft => div().child("Draft").into_any_element(),
                None if chat.when_ms == 0 => div().into_any_element(),
                None => div()
                    .child(age(now_ms().saturating_sub(chat.when_ms)))
                    .into_any_element(),
            };
            let has_menu = super::menu::has_menu(chat) && !going;
            let shown = (keyed || menu_open) && has_menu;
            div()
                .child(
                    div()
                        .when(has_menu, |d| d.group_hover("line", |s| s.invisible()))
                        .when(shown, |d| d.invisible())
                        .child(rest),
                )
                .when(has_menu, |d| {
                    let of = id.clone();
                    d.child(
                        slot_button(format!("more-{name}"), Icon::More, shown, menu_open, t)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.menu_under(&of, window, cx);
                            })),
                    )
                })
        };
        let first = div()
            .flex()
            .items_center()
            .w_full()
            .h(t.len(20.0))
            .gap(t.len(8.0))
            .child(title)
            .when(renaming.is_none(), |d| {
                d.when_some(chat.also_open.filter(|_| !picking), |d, place| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("place-{name}")))
                            .flex_none()
                            .tooltip(crate::tooltip::text(match chat.runs_in {
                                Some(there) => format!("A turn is running {}", there.phrase()),
                                None => format!("Also open {}", place.short()),
                            }))
                            .child(
                                match place {
                                    Place::Terminal => Icon::Terminal,
                                    Place::Turnout => Icon::Open,
                                }
                                .view(t.small(), Palette::muted()),
                            ),
                    )
                })
                .child(
                    slot.relative()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_end()
                        .w(t.len(28.0))
                        .h_full()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .whitespace_nowrap(),
                )
            });
        // How wide the title can be before it is cut.
        let room = room_for_title(chat, self.panel.width, t);
        let (of_menu, of_click) = (id.clone(), id.clone());
        let row = div()
            .id(SharedString::from(format!("{going_id}:{name}")))
            .group("line")
            .flex()
            .flex_col()
            .justify_center()
            .size_full()
            .px(t.len(TEXT))
            .rounded(Radius::ROW)
            .when(open, |d| d.bg(Palette::raised()))
            .when(!open && (picked || menu_open || found_at || asked), |d| {
                d.bg(quiet())
            })
            .child(first)
            .when(tall, |d| d.child(self.second_line(chat, active, view, t, window)))
            .when(keyed, |d| d.map(ring));
        if going || renaming.is_some() {
            return row;
        }
        row.when(!open || picking, |d| d.cursor_pointer())
            .when(!open, |d| {
                d.hover(|s| s.bg(quiet()))
                    .active(|s| s.bg(Palette::raised()))
            })
            .when(p.pressed.as_ref() != Some(&id), |d| {
                d.tooltip(super::tip::of_chat(
                    &chat.title,
                    &tilde(&chat.folder),
                    room,
                    chat.pinned && view == View::Chats && !active,
                ))
            })
            .on_hover(cx.listener(|this, over: &bool, _, _| this.left_line(*over)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    this.chat_menu(&of_menu, e.position, cx);
                }),
            )
            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                this.row_clicked(&of_click, e, window, cx);
            }))
    }

    /// The title, with the words searched for lit in it.
    fn titled(&self, chat: &ChatLine, view: View) -> AnyElement {
        // A title too long for its row starts nearer to the word that was found.
        let title = self.panel.starts.get(&chat.id).filter(|_| view == View::Found);
        let title = SharedString::from(title.unwrap_or(&chat.title).clone());
        let marks = if view == View::Found {
            self.panel.words.marks(&title)
        } else {
            Vec::new()
        };
        if marks.is_empty() {
            return title.into_any_element();
        }
        let lit = gpui::HighlightStyle {
            color: Some(Palette::text().into()),
            background_color: Some(Hsla::from(Palette::needs()).alpha(0.28)),
            ..Default::default()
        };
        gpui::StyledText::new(title)
            .with_highlights(marks.into_iter().map(|m| (m, lit)))
            .into_any_element()
    }

    /// The folder, and after it what the chat is doing. The folder gives way first, and all at
    /// once: a letter or two of it say nothing.
    fn second_line(
        &self,
        chat: &ChatLine,
        active: bool,
        view: View,
        t: Type,
        window: &Window,
    ) -> Div {
        let folder = self
            .panel
            .names
            .get(&chat.folder)
            .map(|l| l.full())
            .unwrap_or_else(|| crate::sessions::folder_name(&chat.folder).to_owned());
        let (says, color): (Option<String>, Hsla) = if active {
            match chat.doing {
                Doing::NeedsYou => (Some(chat.says.clone()), Palette::needs().into()),
                Doing::Failed => (Some(chat.says.clone()), Palette::failed().into()),
                Doing::Running => (Some(chat.says.clone()), Palette::muted().into()),
                Doing::Stopped => (Some("Stopped".into()), Palette::muted().into()),
                Doing::Finished | Doing::Nothing => {
                    (Some("Finished".into()), Palette::muted().into())
                }
            }
        } else if view == View::Found && self.panel.by.get(&chat.id) == Some(&By::Said) {
            (Some("in the chat".into()), Palette::muted().into())
        } else {
            (None, Palette::muted().into())
        };
        let says = says.filter(|s| !s.trim().is_empty());
        let wide = |s: &str| super::tip::width_of(&s.to_owned().into(), t.small(), window);
        let room = px(self.panel.width) - t.len(2.0 * (BOX + TEXT)) - px(1.0);
        let named = says.as_deref().is_none_or(|says| {
            wide(says) + wide(&folder).min(t.len(44.0)) + t.len(12.0) <= room
        });
        div()
            .flex()
            .w_full()
            .h(t.len(18.0))
            .items_center()
            .text_size(t.small())
            .text_color(Palette::muted())
            .when(named, |d| d.child(div().min_w_0().truncate().child(folder)))
            .when(named && says.is_some(), |d| {
                d.child(div().flex_none().px(t.len(4.0)).child("\u{b7}"))
            })
            .when_some(says, |d, says| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .max_w_full()
                        .truncate()
                        .text_color(color)
                        .child(says),
                )
            })
    }
}
