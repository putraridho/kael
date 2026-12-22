//! Cmd-K: a field of its own over the window that finds any chat, by its names as they are typed
//! and a moment later by what was said in it, and the commands that can run now. What is found,
//! in what order and which row is picked is [`turnout_core::domain::palette`]'s; this hands it
//! the keys and the store's finds, and does what is picked. [`draw`] draws it.
//!
//! It only borrows the keyboard: shut with nothing picked, all is as it was. What is picked is
//! done in [`run`], and typing goes on in the message box.

mod draw;
mod looks;
mod run;

use std::time::Duration;

use gpui::{
    point, px, AppContext, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Keystroke,
    Modifiers, Pixels, Point, ScrollHandle, Subscription, Task, Window,
};
use turnout_core::domain::palette::{offered, why_not, Finder, Index, Pressed};

use crate::input::{FieldEvent, Height, TextArea};
use crate::window::Workspace;
use looks::Looks;

/// How long after the last letter the typing is over: only then does it get smaller, once, and a
/// store that still hasn't answered is said to be looking.
const OVER: Duration = Duration::from_millis(400);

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
    /// How tall the rows and the line under them were while the typing goes on: they get no
    /// smaller until it is over and the store has answered.
    held: Pixels,
    /// Why the command that the words are for can't run now, when nothing else answers.
    pub(crate) why_not: Option<&'static str>,
    /// Whether the typing is over, and what says so.
    over: bool,
    ends: Option<Task<()>>,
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

    /// Cmd-K opens it. Open, with words in it, it selects them, for others to be typed: what is
    /// typed next would else be a message. With none it shuts it. Once, however long it is held.
    /// True when `e` is that key. It is heard here rather than bound to an action, which isn't told whether the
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
        let Some(open) = &mut self.palette else {
            if !self.welcome {
                self.open_palette(window, cx);
            }
            return true;
        };
        if open.finder.text().trim().is_empty() {
            self.close_palette(window, cx);
        } else {
            open.finder.wait_no_more();
            open.field.update(cx, |field, cx| field.select_all(cx));
        }
        true
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A menu is about what it lies on; this isn't.
        self.shut_steer(cx);
        self.menu = None;
        self.panel.menu = None;
        self.selection_menu = None;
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
            finder: Finder::new(self.palette_index(), offered(&self.state_now(cx))),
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
            why_not: None,
            over: true,
            ends: None,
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
        if key.key != "enter" && !(key.key == "k" && m == Modifiers::secondary_key(cx)) {
            // Or it would open under the hands, and what is typed next would be a message.
            open.finder.wait_no_more();
        }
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
        let line = Self::t(cx).len(draw::FOOT);
        let Some(open) = &mut self.palette else {
            return;
        };
        let was = open.finder.text().to_owned();
        let (tall, late) = (open.tall(line), open.late());
        let look = open.finder.typed(text);
        if open.finder.text().split_whitespace().ne(was.split_whitespace()) {
            open.scroll.set_offset(Point::default());
        }
        if let Some(look) = look {
            open.look = look;
        }
        if text.trim().is_empty() {
            (open.held, open.looks, open.ends) = (px(0.0), Looks::Done, None);
        } else {
            open.held = open.held.max(tall);
            // Once it was said that the store looks, that stays until it has answered.
            open.over = late && open.finder.waiting();
            open.ends = (!open.over).then(|| {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(OVER).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(open) = &mut this.palette {
                            open.over = true;
                            open.let_go();
                            cx.notify();
                        }
                    });
                })
            });
            self.look_soon(looks::PAUSE, window, cx);
        }
        cx.notify();
    }

    /// What can run, and what can't and why, may have changed since the last frame.
    fn palette_offers(&mut self, cx: &gpui::App) {
        let Some(open) = &self.palette else {
            return;
        };
        let now = self.state_now(cx);
        if *open.finder.offered() != offered(&now) {
            self.palette_changed(cx);
        }
        if let Some(open) = self.palette.as_mut().filter(|open| !open.finder.old()) {
            let none = open.finder.rows().is_empty();
            open.why_not = none.then(|| why_not(open.finder.text(), &now)).flatten();
        }
    }

    /// The chats, or what can run, changed: the rows say so.
    pub(crate) fn palette_changed(&mut self, cx: &gpui::App) {
        if self.palette.is_none() {
            return;
        }
        let (index, offered) = (self.palette_index(), offered(&self.state_now(cx)));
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
}

impl Open {
    /// How tall the rows are, with the line under them, `line` tall, while there is one.
    pub(crate) fn tall(&self, line: Pixels) -> Pixels {
        let rows = self.scroll.bounds().size.height;
        if self.finder.rows().is_empty() { rows } else { rows + line }
    }

    /// Whether the store takes its time over what is typed.
    pub(crate) fn late(&self) -> bool {
        self.over && self.finder.waiting()
    }

    /// Gets as small as what shows, if nothing more is to come.
    fn let_go(&mut self) {
        if self.over && !self.finder.waiting() {
            self.held = px(0.0);
        }
    }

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
