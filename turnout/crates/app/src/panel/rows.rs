//! A chat's row: its title, and at the end one slot that holds its age, or the mark of what it
//! is doing, or, under the pointer, its menu button, or its tick box. Whatever is in the slot,
//! nothing else in the row moves.

use gpui::{
    div, prelude::*, px, radians, AnyElement, Context, Div, Hsla, Pixels, SharedString, Stateful,
    Transformation, Window,
};
use turnout_core::domain::elsewhere::Place;
use turnout_core::domain::loops;
use turnout_core::domain::sidebar::say::age;
use turnout_core::domain::sidebar::{ChatLine, Doing, LineId};
use turnout_core::infrastructure::engine::now_ms;

use super::list::{BOX, TEXT};
use super::{Bar, View};
use crate::icon::Icon;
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

/// How wide a chat's title can be in a panel `width` wide before it is cut; `ticks`: each row has
/// a tick box after its age.
fn room_for_title(chat: &ChatLine, ticks: bool, width: f32, t: Type) -> Pixels {
    let place = if chat.also_open.is_some() {
        t.small() + t.len(8.0)
    } else {
        px(0.0)
    };
    let ends = if ticks { 72.0 } else { 36.0 };
    px(width) - t.len(2.0 * (BOX + TEXT) + ends) - place - px(1.0)
}

/// The ring on what the keyboard is on.
fn ring(d: Stateful<Div>) -> Stateful<Div> {
    let mut d = d;
    let style = crate::ui::focus_ring(gpui::StyleRefinement::default());
    d.style().refine(&style);
    d
}

/// The fill of a line, a hair short of it at the top and the bottom so that the fills of two never
/// run into one, while the whole of the line takes the pointer. `lit` is the one it has anyway;
/// `answers`: it lights under the pointer, which is on the group "line".
pub(super) fn fill(lit: Option<Hsla>, answers: bool, keyed: bool) -> Stateful<Div> {
    div()
        .id("fill")
        .absolute()
        .left_0()
        .right_0()
        .top(px(1.0))
        .bottom(px(1.0))
        .rounded(Radius::ROW)
        .when_some(lit, |d, lit| d.bg(lit))
        .when(answers, |d| {
            d.group_hover("line", |s| s.bg(quiet()))
                .group_active("line", |s| s.bg(Palette::raised()))
        })
        .when(keyed, |d| d.map(ring))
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

/// The mark of what a chat is doing; `None` when it does nothing. `now` is the clock of what
/// loops, by which the mark of one that runs turns; `None` stands still.
pub(crate) fn mark(doing: Doing, now: Option<u64>, t: Type) -> Option<AnyElement> {
    let size = t.len(14.0);
    let (icon, color): (Icon, Hsla) = match doing {
        Doing::Nothing => return None,
        Doing::Running => {
            let turned = radians(now.map_or(0.0, loops::round) * std::f32::consts::TAU);
            let icon = Icon::Running.view(size, Palette::text2());
            return Some(icon.with_transformation(Transformation::rotate(turned)).into_any_element());
        }
        Doing::NeedsYou => (Icon::NeedsYou, Palette::needs().into()),
        Doing::Failed => (Icon::Failed, Palette::failed().into()),
        Doing::Finished => (Icon::Done, Palette::text().into()),
        Doing::Stopped => (Icon::Stop, Palette::muted().into()),
    };
    Some(icon.view(size, color).into_any_element())
}

/// How long ago `chat` was saved, for the end of its row.
pub(crate) fn age_of(chat: &ChatLine) -> String {
    match chat.when_ms {
        0 => String::new(),
        when => age(now_ms().saturating_sub(when)),
    }
}

impl Workspace {
    /// What the folder of `chat` is called, with as much of its path as tells it from others.
    pub(crate) fn folder_of(&self, chat: &ChatLine) -> String {
        let label = self.panel.names.get(&chat.folder).map(|l| l.full());
        label.unwrap_or_else(|| crate::sessions::folder_name(&chat.folder).to_owned())
    }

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
        let picking = !p.picked.is_empty();
        let picked = chat.key.as_deref().is_some_and(|k| p.picked.has(k));
        let menu_open = self.menu_is_on(&id);
        // With a menu open nothing behind it answers the pointer.
        let calm = p.menu.is_some();
        // While some are picked, the open chat is only a chat that can be: the picked ones stand
        // out, not that one.
        let raised = open && !picking;
        let asked = matches!((&p.bar, &chat.key), (Some(Bar::Delete(a)), Some(k)) if a.ready.contains(k));
        let renaming = p.rename.as_ref().filter(|r| r.line == id);
        let active = tall && view == View::Chats;
        // In its folder a chat that did nothing lately shows its age; one that ended is marked
        // only while it is in Active.
        let doing = match chat.doing {
            Doing::Finished | Doing::Failed | Doing::Stopped if !active => Doing::Nothing,
            other => other,
        };
        // The quiet words of a row, which the open one's fill leaves less contrast.
        let quiet_text = if raised { Palette::text2() } else { Palette::muted() };
        // On the words, not on the whole row: the button at its end isn't about them.
        let tip = super::tip::of_chat(
            cx.entity().downgrade(),
            chat,
            room_for_title(chat, picking, p.width, t),
            chat.pinned && view == View::Chats && !active,
        );
        let tips = !going && p.pressed.as_ref() != Some(&id);
        let tipped = |d: Stateful<Div>| d.when(tips, |d| d.tooltip(tip.clone()));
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
            None => tipped(div().id(SharedString::from(format!("title-{name}"))))
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(if open || active || picked {
                    Palette::text()
                } else {
                    Palette::text2()
                })
                .child(chat.title.clone())
                .into_any_element(),
        };
        let rest: AnyElement = match mark(doing, self.moving.borrow().loop_clock(), t) {
            Some(mark) => mark,
            None if chat.draft || chat.unsent => div().child("Draft").into_any_element(),
            None => div().child(age_of(chat)).into_any_element(),
        };
        // The end of the row, as wide as the longest age, whatever it holds.
        let end = |d: Div| {
            d.relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .w(t.len(28.0))
                .h_full()
                .text_size(t.small())
                .text_color(quiet_text)
                .whitespace_nowrap()
        };
        let slot = if picking {
            // The ages stay: they say what is old enough to go.
            div()
                .flex()
                .flex_none()
                .h_full()
                .gap(t.len(8.0))
                .child(end(div().child(rest)))
                .child(end(div().children(chat.key.is_some().then(|| tick(picked, t)))))
        } else {
            let has_menu = super::menu::has_menu(chat) && !going;
            let shown = (keyed || menu_open) && has_menu;
            end(div()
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
                }))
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
                .child(slot)
            });
        let held = picked || menu_open || asked;
        let lit = raised.then(|| Palette::raised().into()).or(held.then(quiet));
        let answers = !raised && !calm && !going && renaming.is_none();
        let (of_menu, of_click) = (id.clone(), id.clone());
        let row = div()
            .id(SharedString::from(format!("{going_id}:{name}")))
            .when(!calm, |d| d.group("line"))
            .flex()
            .flex_col()
            .justify_center()
            .size_full()
            .relative()
            .px(t.len(TEXT))
            .child(fill(lit, answers, keyed))
            .child(first)
            .when(tall, |d| {
                let line = self.second_line(chat, active, t, window);
                let line = line.id(SharedString::from(format!("under-{name}")));
                d.child(tipped(line).text_color(quiet_text))
            });
        if going || renaming.is_some() {
            return row;
        }
        row.when(!open || picking, |d| d.cursor_pointer())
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

    /// The folder, and in Active what the chat is doing after it. The folder gives way first, and
    /// all at once: a letter or two of it say nothing.
    fn second_line(&self, chat: &ChatLine, active: bool, t: Type, window: &Window) -> Div {
        let folder = self.folder_of(chat);
        let muted: Hsla = Palette::muted().into();
        let now = chat.says.clone();
        let says = active.then(|| match chat.doing {
            Doing::NeedsYou => (now, Palette::needs_text().into()),
            Doing::Failed => (now, Palette::failed().into()),
            Doing::Running => (now, muted),
            Doing::Stopped => ("Stopped".to_owned(), muted),
            Doing::Finished | Doing::Nothing => ("Finished".to_owned(), muted),
        });
        let says = says.filter(|(text, _)| !text.trim().is_empty());
        let wide = |s: &str| super::tip::width_of(&s.to_owned().into(), t.small(), window);
        let room = px(self.panel.width) - t.len(2.0 * (BOX + TEXT)) - px(1.0);
        let named = says.as_ref().is_none_or(|(says, _)| {
            wide(says) + wide(&folder).min(t.len(44.0)) + t.len(12.0) <= room
        });
        div()
            .flex()
            .w_full()
            .h(t.len(18.0))
            .items_center()
            .text_size(t.small())
            .when(named, |d| d.child(div().min_w_0().truncate().child(folder)))
            .when(named && says.is_some(), |d| {
                d.child(div().flex_none().px(t.len(4.0)).child("\u{b7}"))
            })
            .when_some(says, |d, (says, color): (String, Hsla)| {
                // Quiet words are as quiet as the row's others, on its fill too.
                let own = (color != muted).then_some(color);
                d.child(
                    div()
                        .flex_shrink_0()
                        .max_w_full()
                        .truncate()
                        .when_some(own, |d, color| d.text_color(color))
                        .child(says),
                )
            })
    }
}
