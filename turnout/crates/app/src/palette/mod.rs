//! Cmd-K: a field of its own over the window that finds any chat, by its names as they are typed
//! and a moment later by what was said in it, and the commands that can run now. What is found,
//! in what order and which row is picked is [`turnout_core::domain::palette`]'s; this hands it
//! the keys and the store's finds, and does what is picked. [`draw`] draws it.
//!
//! It only borrows the keyboard: shut with nothing picked, all is as it was.

mod draw;

use std::time::Duration;

use gpui::{
    point, px, AppContext, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Keystroke,
    Modifiers, Pixels, Point, ScrollHandle, Subscription, Task, Window,
};
use turnout_core::domain::palette::find::Hit;
use turnout_core::domain::palette::rank::{Found, MOST};
use turnout_core::domain::palette::{offered, unavailable, Finder, Group, Index, Pressed, Row};

use crate::input::{FieldEvent, Height, TextArea};
use crate::transcript::goal::Goal;
use crate::window::{Centre, Workspace};

/// How long the typing pauses before the store is asked.
const PAUSE: Duration = Duration::from_millis(100);

/// How many rows Page Up and Page Down pass.
const PAGE: isize = 7;

/// Cmd-K, open.
pub(crate) struct Open {
    pub(crate) finder: Finder,
    field: Entity<TextArea>,
    _typed: Subscription,
    back: Back,
    /// The look into what was said that is wanted, and what does the looking, one at a time.
    look: u64,
    looks: Looks,
    pub(crate) scroll: ScrollHandle,
    /// How tall the list was before the typing: it gets no smaller until that pauses and the store
    /// has answered, so it doesn't shrink and grow again with each letter.
    held: Pixels,
    /// Where the pointer was last, so that rows moving under a still one pick nothing.
    pointer: Point<Pixels>,
}

/// What had the keyboard.
struct Back {
    to: Option<FocusHandle>,
    /// It is a button, perhaps one of a card's, and what that card asked.
    button: bool,
    card: Card,
}

/// Which card is up: its approval's number and its questions'.
type Card = (Option<u64>, Option<u64>);

/// Where the look into what was said is.
enum Looks {
    Done,
    /// It starts once the typing pauses; another letter starts the wait again.
    Soon(#[allow(dead_code)] Task<()>),
    /// The store looks. What is typed meanwhile waits for it, so that it never has two to do.
    Now(#[allow(dead_code)] Task<()>),
}

impl Workspace {
    /// Which card asks now.
    fn card_up(&self) -> Card {
        let approval = self.session.approval.as_ref().map(|a| a.id);
        (approval, self.session.questions.as_ref().map(|q| q.id))
    }

    /// The field, while it is open.
    pub(crate) fn palette_field(&self, cx: &gpui::App) -> Option<FocusHandle> {
        Some(self.palette.as_ref()?.field.read(cx).focus_handle(cx))
    }

    /// Cmd-K opens it, or shuts it when it is open: once, however long it is held. True when `e`
    /// is that key. It is heard here rather than bound to an action, which isn't told whether the
    /// key is held.
    pub(crate) fn palette_flips(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if e.keystroke.key != "k" || e.keystroke.modifiers != Modifiers::secondary_key(cx) {
            return false;
        }
        if self.steer_view.repeats(e) {
            return true;
        }
        if self.palette.is_some() {
            self.close_palette(window, cx);
        } else if !self.welcome {
            self.open_palette(window, cx);
        }
        true
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A menu is about what it lies on; this isn't.
        self.shut_steer(cx);
        self.menu = None;
        self.panel.menu = None;
        self.selection_menu = None;
        self.close_commands(cx);
        let field = cx.new(|cx| {
            let mut area = TextArea::new("Search chats and commands", None, cx);
            let height = Height {
                min: px(0.0),
                max_rows: 1,
            };
            area.set_height(height, cx);
            area.set_single_line(cx);
            area.set_history(false);
            area
        });
        let typed = cx.subscribe_in(&field, window, |this, field, event: &FieldEvent, window, cx| {
            if matches!(event, FieldEvent::Changed) {
                let text = field.read(cx).text().to_owned();
                this.palette_typed(&text, window, cx);
            }
        });
        let focus = field.read(cx).focus_handle(cx);
        self.palette = Some(Open {
            finder: Finder::new(self.palette_index(), offered(&self.state_now())),
            field,
            _typed: typed,
            back: Back {
                to: window.focused(cx),
                button: self.on_button(window, cx),
                card: self.card_up(),
            },
            look: 0,
            looks: Looks::Done,
            scroll: ScrollHandle::new(),
            held: px(0.0),
            pointer: window.mouse_position(),
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    fn palette_index(&self) -> Index {
        Index::new(self.panel.listed(), &self.panel.names)
    }

    /// Shuts it: the keyboard goes back to what had it. A button of a card that asks something
    /// else by now doesn't get it, or the next Enter would answer that unread.
    pub(crate) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.palette.take() else {
            return;
        };
        let stale = open.back.button && open.back.card != self.card_up();
        let to = open.back.to.filter(|_| !stale);
        let to = to.unwrap_or_else(|| self.composer.read(cx).focus_handle(cx));
        window.focus(&to, cx);
        self.given_back = Some(to);
        cx.notify();
    }

    /// A key while it is open: whether it took it. `None` while it is shut.
    pub(crate) fn palette_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let open = self.palette.as_mut()?;
        let m = key.modifiers;
        let by = match key.key.as_str() {
            _ if m.modified() => None,
            "up" => Some(-1),
            "down" => Some(1),
            "pageup" => Some(-PAGE),
            "pagedown" => Some(PAGE),
            _ => None,
        };
        if let Some(by) = by {
            open.finder.step(by);
            open.show_pick(by < 0, Self::t(cx).len(draw::EDGE));
            cx.notify();
            return Some(true);
        }
        match key.key.as_str() {
            "escape" => self.close_palette(window, cx),
            "enter" if !m.modified() => self.palette_enter(window, cx),
            // Neither a new line nor the yes to a card behind it, and Tab stays here.
            "enter" | "tab" => {}
            // They go somewhere else, and do so as they always do.
            "n" | "," if m.secondary(cx) => {
                self.close_palette(window, cx);
                return Some(false);
            }
            _ => return Some(false),
        }
        Some(true)
    }

    fn palette_typed(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.palette else {
            return;
        };
        let was = open.finder.text().to_owned();
        let look = open.finder.typed(text);
        if open.finder.text().split_whitespace().ne(was.split_whitespace()) {
            open.scroll.set_offset(Point::default());
        }
        if let Some(look) = look {
            open.look = look;
        }
        if text.trim().is_empty() {
            (open.held, open.looks) = (px(0.0), Looks::Done);
        } else {
            open.held = open.held.max(open.scroll.bounds().size.height);
            self.look_soon(PAUSE, window, cx);
        }
        cx.notify();
    }

    /// Asks the store for the chats where the words were said, `after` a while from the last
    /// letter, or once it has done the look it is at.
    fn look_soon(&mut self, after: Duration, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.palette else {
            return;
        };
        if matches!(open.looks, Looks::Now(_)) {
            return;
        }
        open.looks = Looks::Soon(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update_in(cx, |this, window, cx| this.look_now(window, cx));
        }));
    }

    fn look_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.palette else {
            return;
        };
        if !open.finder.waiting() {
            // One letter, which is in everything that was ever said.
            (open.held, open.looks) = (px(0.0), Looks::Done);
            cx.notify();
            return;
        }
        let (look, query, history) = (open.look, open.finder.text().to_owned(), self.history.clone());
        open.looks = Looks::Now(cx.spawn_in(window, async move |this, cx| {
            let looks = cx.background_executor();
            let said = looks.spawn(async move { history.search(&query, MOST) }).await;
            let _ = this.update_in(cx, |this, window, cx| this.looked(look, said, window, cx));
        }));
    }

    /// The store answered look number `look`: its finds go under what shows, and an Enter that
    /// waited for them opens the first. Words typed meanwhile are looked for next.
    fn looked(&mut self, look: u64, said: Vec<Hit>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.palette else {
            return;
        };
        open.looks = Looks::Done;
        let opens = open.finder.land(look, said);
        if open.finder.waiting() {
            self.look_soon(Duration::ZERO, window, cx);
        } else {
            open.held = px(0.0);
        }
        if let Some(row) = opens {
            self.run_row(row, window, cx);
        }
        cx.notify();
    }

    /// The chats, or what can run, changed: the rows say so.
    pub(crate) fn palette_changed(&mut self) {
        if self.palette.is_none() {
            return;
        }
        let (index, offered) = (self.palette_index(), offered(&self.state_now()));
        if let Some(open) = &mut self.palette {
            open.finder.changed(index, offered);
        }
    }

    fn palette_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pressed = self.palette.as_mut().map(|open| open.finder.enter());
        if let Some(Pressed::Run(row)) = pressed {
            self.run_row(*row, window, cx);
        }
    }

    /// The pointer moved over row `at`.
    fn palette_point(&mut self, at: usize, to: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(open) = self.palette.as_mut().filter(|open| open.pointer != to) {
            open.pointer = to;
            if open.finder.at() != Some(at) {
                open.finder.pick(at);
                cx.notify();
            }
        }
    }

    /// Shuts it and opens or runs `row`.
    fn run_row(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.palette.as_ref().map(|open| open.finder.text().to_owned());
        self.preview = None;
        match row {
            Row::Chat(found) => {
                self.close_palette(window, cx);
                self.open_found(&found, &query.unwrap_or_default(), cx);
                self.type_message(window, cx);
            }
            Row::Command(entry, _) if unavailable(entry.action, &self.state_now()).is_some() => {}
            Row::Command(entry, arg) => {
                self.close_palette(window, cx);
                if entry.group != Group::App {
                    // It is about the chat, or says something in it.
                    self.centre = Centre::Conversation;
                }
                self.run_command(entry.action, arg.unwrap_or_default(), window, cx);
            }
        }
    }

    /// Opens a chat found by `query`: where its words were said, when that is what found it.
    fn open_found(&mut self, found: &Found, query: &str, cx: &mut Context<Self>) {
        self.back_to_chats(cx);
        match (&found.said, &found.chat.key) {
            (Some(said), Some(key)) => {
                let goal = Goal::new(query, said);
                self.open_to(found.chat.folder.clone(), Some(key.clone()), Some(goal), cx);
            }
            _ => self.open_line(&found.chat, cx),
        }
    }
}

impl Open {
    /// Scrolls just far enough to show the picked row with `edge` beyond it, and, on the way up,
    /// the heading over it.
    fn show_pick(&self, up: bool, edge: Pixels) {
        let place = |at| draw::place_of(&self.finder, at, up || at == 0);
        let row = self.finder.at().and_then(|at| self.scroll.bounds_for_item(place(at)));
        let Some(row) = row else {
            return;
        };
        let (view, offset) = (self.scroll.bounds(), self.scroll.offset());
        let highest = view.bottom() - edge - row.bottom();
        let lowest = view.top() + edge - row.top();
        self.scroll.set_offset(point(offset.x, offset.y.min(highest).max(lowest).min(px(0.0))));
    }
}
