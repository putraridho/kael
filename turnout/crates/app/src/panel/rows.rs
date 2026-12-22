//! A chat's row: its title, and at the end one slot that holds its age, or the mark of what it
//! is doing, or, under the pointer, its menu button, or its tick box. Whatever is in the slot,
//! nothing else in the row moves.

use std::ops::Range;

use gpui::{div, prelude::*, px, AnyElement, Context, Div, Hsla, Pixels, SharedString, Stateful,
    Window};
use turnout_core::domain::elsewhere::Place;
use turnout_core::domain::sidebar::find::{from_near, By};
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

/// What a chat's second line says after its folder.
struct Says {
    text: String,
    color: Hsla,
    /// Words of the chat, with the ones searched for in these places: it takes what room there
    /// is, and starts nearer to them when that is little.
    marks: Vec<Range<usize>>,
}

impl Says {
    fn plain(text: impl Into<String>, color: impl Into<Hsla>) -> Self {
        Self {
            text: text.into(),
            color: color.into(),
            marks: Vec::new(),
        }
    }

    /// The quote with the first mark within what `fits`.
    fn near(self, fits: impl Fn(&str) -> bool) -> Self {
        let Some(first) = self.marks.first().filter(|m| !fits(&self.text[..m.end])).cloned() else {
            return self;
        };
        let text = from_near(&self.text, &first, fits);
        let dots = '\u{2026}'.len_utf8();
        let cut = (self.text.len() + dots).saturating_sub(text.len());
        let kept = self.marks.iter().filter(|m| m.start >= cut);
        Self {
            marks: kept.map(|m| m.start - cut + dots..m.end - cut + dots).collect(),
            text,
            ..self
        }
    }

    fn view(self) -> AnyElement {
        if self.marks.is_empty() {
            return self.text.into_any_element();
        }
        let lit = gpui::HighlightStyle {
            color: Some(Palette::text().into()),
            ..Default::default()
        };
        gpui::StyledText::new(self.text)
            .with_highlights(self.marks.into_iter().map(|m| (m, lit)))
            .into_any_element()
    }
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
        // With a menu open nothing behind it answers the pointer.
        let calm = p.menu.is_some();
        // While some are picked, the open chat is only a chat that can be: the picked ones stand
        // out, not that one.
        let raised = open && !picking;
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
        // The quiet words of a row, which the open one's fill leaves less contrast.
        let quiet_text = if raised { Palette::text2() } else { Palette::muted() };
        // On the words, not on the whole row: the button at its end isn't about them.
        let tip = super::tip::of_chat(
            cx.entity().downgrade(),
            chat,
            room_for_title(chat, p.width, t),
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
                .child(self.titled(chat, view))
                .into_any_element(),
        };
        let slot = if picking {
            div().child(tick(picked, t))
        } else {
            let rest: AnyElement = match mark(doing, t) {
                Some(mark) => mark,
                None if chat.draft || chat.unsent => div().child("Draft").into_any_element(),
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
                        .text_color(quiet_text)
                        .whitespace_nowrap(),
                )
            });
        let (of_menu, of_click) = (id.clone(), id.clone());
        let row = div()
            .id(SharedString::from(format!("{going_id}:{name}")))
            .when(!calm, |d| d.group("line"))
            .flex()
            .flex_col()
            .justify_center()
            .size_full()
            .px(t.len(TEXT))
            .rounded(Radius::ROW)
            .when(raised, |d| d.bg(Palette::raised()))
            .when(!raised && (picked || menu_open || found_at || asked), |d| {
                d.bg(quiet())
            })
            .child(first)
            .when(tall, |d| {
                let line = self.second_line(chat, active, view, t, window);
                let line = line.id(SharedString::from(format!("under-{name}")));
                d.child(tipped(line).text_color(quiet_text))
            })
            .when(keyed, |d| d.map(ring));
        if going || renaming.is_some() {
            return row;
        }
        row.when(!open || picking, |d| d.cursor_pointer())
            .when(!raised && !calm, |d| {
                d.hover(|s| s.bg(quiet()))
                    .active(|s| s.bg(Palette::raised()))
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
            background_color: Some(Palette::line_strong().into()),
            ..Default::default()
        };
        gpui::StyledText::new(title)
            .with_highlights(marks.into_iter().map(|m| (m, lit)))
            .into_any_element()
    }

    /// The folder, and after it what the chat is doing, or why it was found. The folder gives way
    /// first, and all at once: a letter or two of it say nothing.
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
        let muted = Palette::muted();
        let says = if active {
            let now = chat.says.clone();
            Some(match chat.doing {
                Doing::NeedsYou => Says::plain(now, Palette::needs_text()),
                Doing::Failed => Says::plain(now, Palette::failed()),
                Doing::Running => Says::plain(now, muted),
                Doing::Stopped => Says::plain("Stopped", muted),
                Doing::Finished | Doing::Nothing => Says::plain("Finished", muted),
            })
        } else {
            self.found_by(chat, view)
        };
        let says = says.filter(|s| !s.text.trim().is_empty());
        let wide = |s: &str| super::tip::width_of(&s.to_owned().into(), t.small(), window);
        let room = px(self.panel.width) - t.len(2.0 * (BOX + TEXT)) - px(1.0);
        let gap = t.len(12.0);
        // A quote needs room for the words that were found in it, and for the dots that end it.
        let shown = |s: &Says| match s.marks.first() {
            Some(first) => (wide(&s.text[..first.end]) + wide("\u{2026}"), wide(&folder)),
            None => (wide(&s.text), wide(&folder).min(t.len(44.0))),
        };
        let named = says.as_ref().is_none_or(|says| {
            let (says, folder) = shown(says);
            says + folder + gap <= room
        });
        let quotes = says.as_ref().is_some_and(|s| !s.marks.is_empty());
        let says = says.map(|s| s.near(|text| wide(text) + wide("\u{2026}") <= room));
        div()
            .flex()
            .w_full()
            .h(t.len(18.0))
            .items_center()
            .text_size(t.small())
            .when(named, |d| {
                let folder = div().min_w_0().truncate().child(folder.clone());
                d.child(folder.when(quotes, |d| d.flex_none()))
            })
            .when(named && says.is_some(), |d| {
                d.child(div().flex_none().px(t.len(4.0)).child("\u{b7}"))
            })
            .when_some(says, |d, says| {
                // Quiet words are as quiet as the row's others, on its fill too.
                let own = (says.color != Hsla::from(muted)).then_some(says.color);
                d.child(
                    div()
                        .map(|d| match quotes {
                            true => d.flex_1().min_w_0(),
                            false => d.flex_shrink_0().max_w_full(),
                        })
                        .truncate()
                        .when_some(own, |d, color| d.text_color(color))
                        .child(says.view()),
                )
            })
    }

    /// Why the search found `chat`, when neither its title nor its folder says.
    fn found_by(&self, chat: &ChatLine, view: View) -> Option<Says> {
        let shows = view == View::Found || (view == View::Archived && self.panel.only_found);
        let hit = self.panel.hits.get(&chat.id).filter(|_| shows)?;
        let muted = Palette::muted();
        if let Some(tag) = &hit.tag {
            return Some(Says::plain(format!("#{tag}"), muted));
        }
        match &hit.said {
            Some(said) if hit.by == By::Said => Some(Says {
                marks: said.marks.clone(),
                ..Says::plain(said.text.clone(), muted)
            }),
            _ => (hit.by == By::Said).then(|| Says::plain("in the chat", muted)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_too_long_for_its_row_starts_nearer_to_the_words() {
        let text = "\u{2026}asked about the question number 1234 of them";
        let at = |word: &str| text.find(word).map_or(0..0, |i| i..i + word.len());
        let says = |n: usize| {
            let says = Says {
                marks: vec![at("1234"), at("them")],
                ..Says::plain(text, Palette::muted())
            };
            let near = says.near(|s| s.chars().count() <= n);
            let marks: Vec<String> = near.marks.iter().map(|m| near.text[m.clone()].to_owned()).collect();
            (near.text, marks)
        };
        let both = vec!["1234".to_owned(), "them".to_owned()];
        assert_eq!(says(80), (text.to_owned(), both.clone()));
        assert_eq!(says(13), ("\u{2026}number 1234 of them".to_owned(), both.clone()));
        assert_eq!(says(2), ("\u{2026}1234 of them".to_owned(), both));
    }
}
