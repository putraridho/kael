//! The chats the command menu finds: by title, folder and tag as they are typed, and a moment
//! later by what was said in them, which the store looks up off the UI thread.

use std::time::Duration;

use gpui::{div, prelude::*, Context, Focusable, HighlightStyle, Pixels, ScrollHandle, Stateful};
use gpui::{Div, StyledText, Task, Window};
use turnout_core::domain::palette::Action;
use turnout_core::domain::sidebar::find::{found, newest, By, Found, Said, Search, Words};
use turnout_core::domain::sidebar::{ChatLine, Doing, LineId};

use crate::panel::rows::{age_of, mark};
use crate::theme::{Palette, Radius, Type};
use crate::transcript::goal::Goal;
use crate::window::Workspace;

/// How long the typing pauses before the store is asked.
const PAUSE: Duration = Duration::from_millis(120);

/// The most chats the store is asked for, and the most that show.
const MOST: usize = 40;

/// How many chats show before anything is typed.
const NEWEST: usize = 5;

/// A row of the command menu, whatever comes and goes around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RowId {
    Command(Action),
    Chat(LineId),
}

/// What the command menu finds, and where the person is in it.
#[derive(Default)]
pub(crate) struct Finding {
    /// The menu was opened with its key: what is typed is never a message then.
    pub(crate) by_key: bool,
    pub(crate) search: Search,
    look: Option<Task<()>>,
    /// What was typed when the store last answered: the words its finds are for.
    sought: String,
    pub(crate) chats: Vec<Found>,
    /// The row picked with the arrow keys.
    pub(crate) picked: Option<RowId>,
    /// Enter was pressed before the store had answered.
    opens: bool,
    /// The store had nothing for the words before either, and no row shows since.
    pub(crate) none: bool,
    pub(crate) scroll: ScrollHandle,
    /// How tall the window is.
    pub(crate) window: Pixels,
}

impl Finding {
    /// The menu is shut: nothing is looked for any more.
    pub(crate) fn stop(&mut self) {
        *self = Self {
            scroll: self.scroll.clone(),
            window: self.window,
            ..Self::default()
        };
    }
}

impl Workspace {
    /// Looks for what is typed in the menu, while it shows.
    pub(crate) fn find_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.commands(cx).is_none() {
            self.finding.stop();
            return;
        }
        let text = self.composer.read(cx).text().trim_start_matches('/').to_owned();
        let f = &mut self.finding;
        f.picked = None;
        let look = f.search.typed(&text);
        if look.is_some() || !f.search.on() {
            f.opens = false;
            f.look = None;
            f.scroll.set_offset(gpui::Point::default());
        }
        self.lay_finds();
        self.finding.none &= self.menu_empty(cx);
        if let Some(look) = look {
            self.look_into_chats(look, text, window, cx);
        }
        cx.notify();
    }

    /// Asks the store for the chats where the words were said, once the typing pauses.
    fn look_into_chats(
        &mut self,
        look: u64,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let history = self.history.clone();
        self.finding.look = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let query = text.clone();
            let said = cx
                .background_executor()
                .spawn(async move { history.search(&query, MOST) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.finding.search.land(look, said) {
                    this.finding.sought = text;
                    this.finds_landed(window, cx);
                }
            });
        }));
    }

    /// The store has answered: its finds show, and an Enter that waited for them opens the one
    /// it was pressed on, or the first; none when the one picked is gone.
    fn finds_landed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.lay_finds();
        self.finding.none = self.menu_empty(cx);
        let f = &mut self.finding;
        if let Some(RowId::Chat(id)) = &f.picked {
            if !f.chats.iter().any(|c| c.chat.id == *id) {
                (f.picked, f.opens) = (None, false);
            }
        }
        let typing = self.composer.read(cx).focus_handle(cx).is_focused(window);
        if std::mem::take(&mut self.finding.opens) && typing {
            self.run_highlighted(window, cx);
        }
        cx.notify();
    }

    fn lay_finds(&mut self) {
        let words = Words::of(self.finding.search.text());
        let listed = self.panel.listed();
        let mut chats = if words.is_empty() {
            newest(listed, NEWEST)
        } else {
            found(&words, listed, &self.panel.names, self.finding.search.said())
        };
        chats.truncate(MOST);
        self.finding.chats = chats;
    }

    /// The chats changed while the menu is open: its rows say so, each where it is.
    pub(crate) fn finds_changed(&mut self) {
        let listed = self.panel.listed();
        for found in &mut self.finding.chats {
            let was = &found.chat;
            let same = |c: &&&ChatLine| c.id == was.id || (c.live.is_some() && c.live == was.live);
            if let Some(now) = listed.iter().find(same) {
                found.chat = (*now).clone();
            }
        }
    }

    /// Enter on `found`: opens it, where its words were said when that is what found it. Until
    /// the store has looked for the words typed now, one found by the words before waits.
    pub(crate) fn press_found(&mut self, found: &Found, window: &mut Window, cx: &mut Context<Self>) {
        if found.by == By::Said && self.finding.search.waiting() {
            self.finding.opens = true;
        } else {
            self.open_found(found, window, cx);
        }
    }

    /// Enter with nothing highlighted while the store still looks: the first find opens.
    pub(crate) fn open_when_found(&mut self) {
        self.finding.opens = self.finding.search.waiting();
    }

    fn open_found(&mut self, found: &Found, window: &mut Window, cx: &mut Context<Self>) {
        let said = found.said.as_ref();
        let goal = said.map(|said| Goal::new(&self.finding.sought, said));
        self.composer.update(cx, |a, cx| {
            a.take(window, cx);
        });
        self.leave_commands(cx);
        self.back_to_chats(cx);
        match (goal, &found.chat.key) {
            (Some(goal), Some(key)) => {
                self.open_to(found.chat.folder.clone(), Some(key.clone()), Some(goal), cx);
            }
            _ => self.open_line(&found.chat, cx),
        }
    }

    /// A chat's row in the menu.
    pub(crate) fn found_row(
        &self,
        i: usize,
        found: &Found,
        lit: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let chat = &found.chat;
        let small = || div().flex_none().text_size(t.small()).text_color(Palette::muted());
        let runs = (chat.doing == Doing::Running).then(|| self.moving.borrow_mut().looping());
        let state = Some(chat.doing).filter(|d| matches!(d, Doing::Running | Doing::NeedsYou));
        let tag = found.tag.as_ref().map(|tag| small().child(format!("#{tag}")));
        let title = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_baseline()
            .gap(t.len(8.0))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(t.body())
                    .text_color(Palette::text())
                    .child(chat.title.clone()),
            )
            .children(tag);
        let line = div()
            .flex()
            .w_full()
            .items_center()
            .gap(t.len(8.0))
            .h(t.len(20.0))
            .child(title)
            .children(state.and_then(|doing| mark(doing, runs.flatten(), t)))
            .child(small().max_w(t.len(180.0)).truncate().child(self.folder_of(chat)))
            .child(small().w(t.len(28.0)).text_right().child(age_of(chat)));
        let open = found.clone();
        div()
            .id(("command-chat", i))
            .flex()
            .flex_col()
            .flex_none()
            .justify_center()
            .h(t.len(if found.said.is_some() { 48.0 } else { 30.0 }))
            .px(t.len(8.0))
            .rounded(Radius::ROW)
            .cursor_pointer()
            .when(lit, |d| d.bg(Palette::hover()))
            .hover(|d| d.bg(Palette::hover()))
            .on_click(cx.listener(move |this, _, window, cx| this.open_found(&open, window, cx)))
            .child(line)
            .children(found.said.as_ref().map(|said| quote(said, t)))
    }
}

/// What was said around the words, which stand out in it.
fn quote(said: &Said, t: Type) -> Div {
    let lit = HighlightStyle {
        color: Some(Palette::text().into()),
        ..HighlightStyle::default()
    };
    let marks = said.marks.iter().map(|m| (m.clone(), lit));
    div()
        .h(t.len(18.0))
        .truncate()
        .text_size(t.small())
        .text_color(Palette::muted())
        .child(StyledText::new(said.text.clone()).with_highlights(marks))
}
