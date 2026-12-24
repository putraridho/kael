//! The message box's one button and its menu: the four modes side by side at the top, the model
//! with each provider's models in a submenu, effort, helpers and attaching files. What moves
//! where, and when, is [`turnout_core::domain::steer_menu`]'s; this hands it the pointer and the
//! keys and does what is picked. [`crate::steer_draw`] draws it.
//!
//! The message box keeps the keyboard all along. The keys the menu uses are taken from it before
//! it sees them, and any other key shuts the menu and types as usual, so nothing typed is lost.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui::{
    Context, FocusHandle, Focusable, KeyDownEvent, Keystroke, Pixels, Point, Task,
    WeakFocusHandle, Window,
};
use turnout_core::application::SteerPart;
use turnout_core::domain::session::{Effort, Mode, Pick};
use turnout_core::domain::steer_menu::{At, Key, Pressed, Roll, Spot, SteerMenu, Sub};
use turnout_core::infrastructure::engine::now_ms;

use crate::floating::{self, Measured};
use crate::window::{Menu, Workspace};

/// How long the pointer may stop on its way to the submenu before the row under it takes over.
const HEADING_MS: u64 = 300;

/// A held key moves the highlight at most this often, however fast the keyboard repeats.
const MOVES_EVERY: Duration = Duration::from_millis(30);

/// What drawing the menu and following the pointer and the keys over it needs, besides the
/// [`SteerMenu`].
#[derive(Default)]
pub(crate) struct SteerView {
    /// Where the button, the menu, the submenu and the submenu's row were last drawn.
    pub(crate) button: Measured,
    pub(crate) menu: Measured,
    pub(crate) sub: Measured,
    pub(crate) row: Measured,
    /// The models as they were when the menu opened, so none moves under the pointer.
    pub(crate) models: Vec<(String, String)>,
    /// Which of the rows under the modes show, and which of the open submenu's models.
    pub(crate) rows_roll: Cell<Roll>,
    pub(crate) models_roll: Cell<Roll>,
    /// Where the pointer last was over the menu, so a redraw under a still one counts as no
    /// move and leaves the highlight where the keys put it.
    pointer: Point<Pixels>,
    /// Where it last was on the open submenu's row.
    left_row: Point<Pixels>,
    over: Option<Over>,
    /// Shows the submenu a key asked for right after others came and went.
    due: Option<Task<()>>,
    /// The key that is down.
    down: Option<Down>,
    /// Whether the key heard last was down already, as far as this can tell.
    held: bool,
    /// When a key last moved the highlight, and whether by being held.
    pub(crate) moved: Option<(Instant, bool)>,
    /// The message when the menu opened: once it reads differently, something was typed.
    draft: String,
}

/// What the pointer is on (`None`: outside the menu).
struct Over {
    spot: Option<Spot>,
    since: Instant,
    /// Makes what shows follow it, once it has rested there.
    due: Option<Task<()>>,
}

/// A key that is down.
struct Down {
    key: String,
    /// The menu took it. It does nothing else then until it's let go, even once the menu shut:
    /// holding Esc a little long never stops the turn behind it.
    ours: bool,
    /// What had the keyboard when it went down.
    on: Option<WeakFocusHandle>,
    /// It went down in another chat, or something else had the keyboard then. What it does there
    /// it doesn't go on doing here: held on a row of the panel, Enter would send what waits in the
    /// message box of the chat it opens, and Esc would stop the turn there.
    elsewhere: bool,
    since: Instant,
    heard: Instant,
    /// Said to be let go, though the keyboard may only be repeating it.
    up: Option<Instant>,
}

impl SteerView {
    /// Notes that `key` came, and says whether it was down already: held, not pressed again.
    /// GPUI doesn't say so where the menu hears its keys, nor on X11 at all. There a repeat is
    /// a release and a press at the same moment, and with the computer busy the two are read
    /// one by one, a drawn frame between them.
    fn held(&mut self, key: &str, now: Instant) -> bool {
        /// Longer than any keyboard waits before it repeats. Another window may have had the
        /// news that the key was let go.
        const LET_GO: Duration = Duration::from_secs(2);
        /// Up to 28 ms were measured between a repeat's release and its press, with twice as
        /// many programs busy as there are cores. No finger is back this soon after a press
        /// longer than [`A_TAP`].
        const REPEATS_WITHIN: Duration = Duration::from_millis(80);
        let held = self.down.take().filter(|down| {
            down.key == key
                && match down.up {
                    Some(up) => now.duration_since(up) < REPEATS_WITHIN,
                    None => now.duration_since(down.heard) < LET_GO,
                }
        });
        let still = held.is_some();
        self.down = Some(Down {
            heard: now,
            up: None,
            ..held.unwrap_or_else(|| Down {
                key: key.to_owned(),
                ours: false,
                on: None,
                elsewhere: false,
                since: now,
                heard: now,
                up: None,
            })
        });
        still
    }

    /// Notes what has the keyboard as the key heard last comes. This is the one place that sees
    /// the keyboard handed on under a held key, to the message box or to anything else, whoever
    /// did it. Only the keys that move the keyboard about go on wherever they take it.
    fn heard_on(&mut self, focused: Option<FocusHandle>) {
        let focused = focused.map(|f| f.downgrade());
        let Some(down) = &mut self.down else {
            return;
        };
        if !self.held {
            down.on = focused;
        } else if down.on != focused && !moves_about(&down.key) {
            down.elsewhere = true;
        }
    }

    /// Whether `e`, the key just heard, is held down rather than pressed again. macOS tells no
    /// window that a key was let go while Cmd is down, so there two presses of Cmd-Enter would
    /// look like one; but there, unlike on X11, GPUI knows a held key.
    pub(crate) fn repeats(&self, e: &KeyDownEvent) -> bool {
        e.is_held || (self.held && !cfg!(target_os = "macos"))
    }

    /// Whether the key heard last is held down, as far as can be told.
    pub(crate) fn is_held(&self) -> bool {
        self.held
    }

    /// Another chat came on screen.
    pub(crate) fn chat_changed(&mut self) {
        if let Some(down) = &mut self.down {
            down.elsewhere = true;
        }
    }

    /// Whether `key`, heard while held, is to do nothing. Where two presses with Cmd can't be told
    /// from a held one (see [`Self::repeats`]), only [`Workspace::yes_key`] can say.
    fn is_spent(&self, key: &Keystroke) -> bool {
        let unsure = cfg!(target_os = "macos") && key.modifiers.platform;
        let down = self.down.as_ref().filter(|_| self.held);
        // One press of Esc shuts one thing, or stops the turn.
        down.is_some_and(|d| d.ours || d.key == "escape" || (d.elsewhere && !unsure))
    }

    /// `key` was let go, or the keyboard repeats it.
    pub(crate) fn let_go(&mut self, key: &str, now: Instant) {
        /// Keyboards wait longer than this before they repeat, unless set to less: 200 to 660 ms
        /// as they come. So the finger is off the key, and the second of two quick taps counts
        /// however soon it comes.
        const A_TAP: Duration = Duration::from_millis(200);
        if let Some(down) = self.down.as_mut().filter(|down| down.key == key) {
            down.up = Some(now);
            if now.duration_since(down.since) < A_TAP {
                self.down = None;
            }
        }
    }
}

/// Whether `key` steps from one thing to the next, so holding it is meant to go on.
fn moves_about(key: &str) -> bool {
    matches!(
        key,
        "tab" | "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown"
    )
}

/// What a key means to the open menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Heard {
    /// One of the menu's own.
    Ours(Key),
    /// Does nothing while the menu is open: it would act on what is behind it.
    Nothing,
    /// Shuts the menu, then goes where it always goes.
    Types,
    /// Goes where it always goes, the menu staying open.
    Passes,
}

/// What `key` means to the open menu. The arrows never move the caret behind it, whatever is
/// held with them.
fn heard(key: &Keystroke) -> Heard {
    let m = key.modifiers;
    let command = m.control || m.platform;
    match key.key.as_str() {
        "up" => Heard::Ours(Key::Up),
        "down" => Heard::Ours(Key::Down),
        "left" => Heard::Ours(Key::Left),
        "right" => Heard::Ours(Key::Right),
        "home" => Heard::Ours(Key::Home),
        "end" => Heard::Ours(Key::End),
        "pageup" => Heard::Ours(Key::PageUp),
        "pagedown" => Heard::Ours(Key::PageDown),
        "escape" => Heard::Ours(Key::Esc),
        // Tab stays in the menu rather than reaching a button behind it.
        "tab" if m.shift => Heard::Ours(Key::Up),
        "tab" => Heard::Ours(Key::Down),
        "enter" if !m.modified() => Heard::Ours(Key::Enter),
        // Would allow what a card behind the menu asks.
        "enter" if command => Heard::Nothing,
        "enter" | "backspace" | "delete" => Heard::Types,
        // The text size, to see the menu at it too.
        "=" | "+" | "-" if command => Heard::Passes,
        _ if command || key.key_char.is_some() => Heard::Types,
        // A modifier on its own, or a key that types nothing.
        _ => Heard::Passes,
    }
}

impl Workspace {
    /// The open menu, while it's this one.
    pub(crate) fn steering(&self) -> Option<&SteerMenu> {
        match &self.menu {
            Some(Menu::Steer(menu)) => Some(menu),
            _ => None,
        }
    }

    /// Opens the menu, as `at` has it. The message box takes the keyboard, if it hadn't it.
    pub(crate) fn open_steer(
        &mut self,
        at: impl FnOnce(SteerMenu) -> SteerMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.commands(cx).is_some() {
            self.close_commands(cx);
        }
        self.steer_view.pointer = window.mouse_position();
        self.steer_view.draft = self.composer.read(cx).text().to_owned();
        self.show_steer(at, cx);
        let composer = self.composer.read(cx).focus_handle(cx);
        window.focus(&composer, cx);
    }

    pub(crate) fn show_steer(
        &mut self,
        at: impl FnOnce(SteerMenu) -> SteerMenu,
        cx: &mut Context<Self>,
    ) {
        self.steer_view.over = None;
        self.steer_view.due = None;
        self.steer_view.moved = None;
        self.steer_view.rows_roll = Cell::default();
        self.steer_view.models.clone_from(&self.models);
        self.menu = Some(Menu::Steer(at(SteerMenu::new(Mode::offered(self.session.mode), self.steer_rows()))));
        self.sub_opened();
        cx.notify();
    }

    /// `/model`: the menu, on the model that is picked.
    pub(crate) fn open_model_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self
            .picked_provider()
            .map_or(Spot::AutoModel, |p| Spot::Provider(p.to_owned()));
        self.open_steer(|menu| menu.on(on), window, cx);
    }

    /// `/mode`: the menu on the mode that is on.
    pub(crate) fn open_mode_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = Spot::Mode(self.session.mode);
        self.open_steer(|menu| menu.on(on), window, cx);
    }

    /// `/effort`: the menu with the efforts open, on the one that is on.
    pub(crate) fn open_effort_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.listed_in(&Sub::Efforts).1.unwrap_or(0);
        self.open_steer(|menu| menu.inside(Sub::Efforts, on), window, cx);
    }

    /// Shuts the menu, if it's this one that is open.
    pub(crate) fn shut_steer(&mut self, cx: &mut Context<Self>) {
        if self.steering().is_some() {
            self.menu = None;
            self.steer_view.over = None;
            self.steer_view.due = None;
            cx.notify();
        }
    }

    /// The message changed: the menu shuts if that was typing. An input method types without a
    /// key [`Self::steer_key`] would see.
    pub(crate) fn steer_typed(&mut self, text: &str, cx: &mut Context<Self>) {
        if text != self.steer_view.draft {
            self.shut_steer(cx);
        }
    }

    /// The providers or their models came in for the first time. A menu that opened before
    /// there were any lists them now; after that its rows stay as they are until it shuts.
    pub(crate) fn steer_loaded(&mut self) {
        if self.chats.taking_in() {
            return;
        }
        let rows = self.steer_rows();
        if let Some(Menu::Steer(menu)) = &mut self.menu {
            menu.rows = rows;
            self.steer_view.models.clone_from(&self.models);
        }
    }

    /// The rows under the modes: a provider shows when it's ready, or while it's picked.
    fn steer_rows(&self) -> Vec<Spot> {
        let mut rows = vec![Spot::AutoModel];
        rows.extend(
            self.providers
                .iter()
                .filter(|p| p.ready || self.picked_provider() == Some(p.id.as_str()))
                .map(|p| Spot::Provider(p.id.clone())),
        );
        rows.extend([Spot::Effort, Spot::Helpers, Spot::Attach]);
        rows
    }

    pub(crate) fn picked_provider(&self) -> Option<&str> {
        match &self.session.pick {
            Pick::Auto => None,
            Pick::Provider(p) | Pick::Model { provider: p, .. } => Some(p),
        }
    }

    pub(crate) fn models_of<'a>(&'a self, provider: &'a str) -> impl Iterator<Item = &'a str> {
        self.steer_view
            .models
            .iter()
            .filter(move |(id, _)| id == provider)
            .map(|(_, model)| model.as_str())
    }

    /// How many rows `sub` has, and which is on. A provider's first row is "Any model".
    pub(crate) fn listed_in(&self, sub: &Sub) -> (usize, Option<usize>) {
        match sub {
            Sub::Efforts => (
                Effort::ALL.len(),
                Effort::ALL.iter().position(|e| *e == self.session.effort),
            ),
            Sub::Models(id) => {
                let on = match &self.session.pick {
                    Pick::Provider(p) if p == id => Some(0),
                    Pick::Model { provider, model } if provider == id => {
                        self.models_of(id).position(|m| m == model).map(|i| i + 1)
                    }
                    _ => None,
                };
                (self.models_of(id).count() + 1, on)
            }
        }
    }

    /// Picks what is at `at`. The menu stays open, showing it, so mode, model and effort can be
    /// set in one go; only attaching files shuts it.
    fn steer_pick(&mut self, at: &At, cx: &mut Context<Self>) {
        let choice = match at {
            At::Main(Spot::Mode(mode)) => return self.pick_mode(*mode, cx),
            At::Main(Spot::AutoModel) => {
                self.session.pick = Pick::Auto;
                SteerPart::Model
            }
            At::Main(Spot::Helpers) => {
                self.session.orchestrate = !self.session.orchestrate;
                SteerPart::Helpers
            }
            At::Main(Spot::Attach) => {
                self.shut_steer(cx);
                self.attach(cx);
                return;
            }
            At::Main(Spot::Provider(_) | Spot::Effort) => return,
            At::Sub(i) => match self.steering().and_then(SteerMenu::keys_in).cloned() {
                Some(Sub::Efforts) => {
                    let Some(effort) = Effort::ALL.get(*i) else {
                        return;
                    };
                    self.session.effort = *effort;
                    SteerPart::Effort
                }
                Some(Sub::Models(provider)) => {
                    self.session.pick = match i.checked_sub(1) {
                        None => Pick::Provider(provider),
                        Some(i) => {
                            let Some(model) = self.models_of(&provider).nth(i) else {
                                return;
                            };
                            Pick::Model {
                                model: model.to_owned(),
                                provider,
                            }
                        }
                    };
                    SteerPart::Model
                }
                None => return,
            },
        };
        self.keep_steer(choice, cx);
        cx.notify();
    }

    /// Changes the open menu, and gets a submenu that opened ready to show.
    fn change_steer<R>(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut SteerMenu) -> R,
    ) -> Option<R> {
        let Some(Menu::Steer(menu)) = &mut self.menu else {
            return None;
        };
        let was = menu.clone();
        let done = change(menu);
        let (changed, opened) = (*menu != was, menu.sub != was.sub);
        if opened {
            self.sub_opened();
        }
        if changed {
            cx.notify();
        }
        Some(done)
    }

    /// Another submenu shows: from its top, or where the model that is on can be seen.
    fn sub_opened(&mut self) {
        self.steer_view.left_row = self.steer_view.pointer;
        let on = self
            .steering()
            .and_then(|m| m.sub.as_ref())
            .and_then(|sub| self.listed_in(sub).1?.checked_sub(1));
        self.steer_view.models_roll = Cell::new(Roll::around(on.unwrap_or(0)));
    }

    /// A key pressed anywhere in the window, or held down. True when the menu took it, or it has
    /// done its one thing already.
    pub(crate) fn steer_key(
        &mut self,
        key: &Keystroke,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let held = self.steer_view.held(&key.key, Instant::now());
        self.steer_view.held = held;
        self.steer_view.heard_on(window.focused(cx));
        if self.steering().is_none() {
            return self.steer_view.is_spent(key);
        }
        let ours = match heard(key) {
            Heard::Ours(key) => {
                self.steer_press(key, held, cx);
                true
            }
            Heard::Nothing => true,
            Heard::Passes => false,
            Heard::Types => {
                self.shut_steer(cx);
                false
            }
        };
        if let Some(down) = &mut self.steer_view.down {
            down.ours = ours;
        }
        ours
    }

    /// One of the menu's own keys. One press of Enter or Esc does one thing, however long it's
    /// held; the others go on moving the highlight.
    fn steer_press(&mut self, key: Key, held: bool, cx: &mut Context<Self>) {
        let view = &mut self.steer_view;
        let soon = view.moved.is_some_and(|(at, _)| at.elapsed() < MOVES_EVERY);
        if held && (soon || matches!(key, Key::Enter | Key::Esc)) {
            return;
        }
        view.moved = Some((Instant::now(), held));
        // The pointer hadn't rested yet: its row still opens once it moves there again.
        view.over = view.over.take().filter(|over| over.due.is_none());
        let Some(mut menu) = self.steering().cloned() else {
            return;
        };
        let pressed = menu.press(key, self.session.mode, now_ms(), &|sub| self.listed_in(sub));
        self.steer_view.due = menu.due_in(now_ms()).map(|ms| {
            Self::steer_later(ms, cx, |this, cx| {
                this.change_steer(cx, |menu| menu.catch_up(now_ms()));
            })
        });
        self.change_steer(cx, |open| *open = menu);
        match pressed {
            Pressed::Pick(at) => self.steer_pick(&at, cx),
            Pressed::Shut => self.shut_steer(cx),
            Pressed::Done => {}
        }
    }

    /// The pointer moved over `at`. The highlight goes there at once; all else follows once the
    /// pointer rests, so sweeping over the rows changes nothing else.
    pub(crate) fn steer_point(&mut self, at: &At, to: Point<Pixels>, cx: &mut Context<Self>) {
        if self.steer_view.pointer == to {
            return;
        }
        self.steer_view.pointer = to;
        let Some(menu) = self.steering() else {
            return;
        };
        let mut heading = false;
        if let At::Main(spot) = at {
            let view = &self.steer_view;
            if menu.leads_to(spot) {
                self.steer_view.left_row = to;
            } else {
                // On the way to the submenu: its row keeps the highlight meanwhile.
                heading =
                    menu.sub.is_some() && floating::heads_for(view.left_row, to, view.sub.get());
            }
        }
        if !heading {
            self.change_steer(cx, |menu| menu.point(at.clone()));
        }
        match at {
            At::Main(spot) => self.steer_rest(Some(spot.clone()), heading, cx),
            At::Sub(_) => self.steer_view.over = None,
        }
    }

    /// The pointer moved over a panel, but on none of its rows (a hairline, the line on the
    /// mode): the highlight stays where it was, and nothing opens for a row it left. The rows
    /// hear of a move first, so one they took is known here by its place.
    pub(crate) fn steer_between(&mut self, to: Point<Pixels>) {
        if self.steer_view.pointer != to {
            self.steer_view.pointer = to;
            self.steer_view.over = None;
        }
    }

    /// The pointer is on `spot`: what shows follows once it has rested there. What a click or a
    /// key shut stays shut until the pointer comes back to its row.
    fn steer_rest(&mut self, spot: Option<Spot>, heading: bool, cx: &mut Context<Self>) {
        let was = self.steer_view.over.take().filter(|o| o.spot == spot);
        let waits =
            was.as_ref().is_none_or(|o| o.due.is_some()) || matches!(spot, Some(Spot::Mode(_)));
        let since = was.map_or_else(Instant::now, |o| o.since);
        let on_row = u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX);
        let due = self
            .steering()
            .filter(|_| waits)
            .and_then(|menu| menu.follows_in(spot.as_ref(), on_row, now_ms()))
            .map(|ms| if heading { ms.max(HEADING_MS) } else { ms })
            .map(|ms| Self::steer_follows(spot.clone(), ms, cx));
        self.steer_view.over = Some(Over { spot, since, due });
    }

    /// Makes what shows follow the pointer to `spot` in `ms`, unless dropped before.
    fn steer_follows(spot: Option<Spot>, ms: u64, cx: &mut Context<Self>) -> Task<()> {
        Self::steer_later(ms, cx, |this, cx| {
            this.change_steer(cx, |menu| menu.follow(spot, now_ms()));
            if let Some(over) = &mut this.steer_view.over {
                over.due = None;
            }
        })
    }

    /// Does `then` in `ms`, unless dropped before.
    fn steer_later(
        ms: u64,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(ms))
                .await;
            let _ = this.update(cx, then);
        })
    }

    /// The pointer left the menu or its submenu, and isn't on the other of the two.
    pub(crate) fn steer_leave(&mut self, window: &Window, cx: &mut Context<Self>) {
        let at = window.mouse_position();
        let view = &self.steer_view;
        if view.menu.get().contains(&at) || view.sub.get().contains(&at) {
            return;
        }
        self.change_steer(cx, SteerMenu::leave);
        self.steer_rest(None, false, cx);
    }

    /// A click on `at`. A second one right after the first is the same click on a row that
    /// opens a submenu, so a double click doesn't shut it again.
    pub(crate) fn steer_click(&mut self, at: &At, count: usize, cx: &mut Context<Self>) {
        match at {
            At::Main(spot) if spot.opens().is_some() => {
                if count > 1 {
                    return;
                }
                let wait = self.change_steer(cx, |menu| menu.click(spot.clone(), now_ms()));
                let spot = Some(spot.clone());
                self.steer_view.over = Some(Over {
                    due: wait
                        .flatten()
                        .map(|ms| Self::steer_follows(spot.clone(), ms, cx)),
                    spot,
                    since: Instant::now(),
                });
            }
            _ => {
                self.change_steer(cx, |menu| {
                    menu.point(at.clone());
                    if let At::Main(Spot::Mode(mode)) = at {
                        menu.told = Some(*mode);
                    }
                });
                if let At::Main(spot) = at {
                    self.steer_view.over = None;
                    self.steer_rest(Some(spot.clone()), false, cx);
                }
                self.steer_pick(at, cx);
            }
        }
    }

    /// The wheel turned over the row `at`: its list moves by whole rows, and the highlight goes
    /// to the row that is under the pointer then.
    pub(crate) fn steer_wheel(&mut self, at: &At, rows: f32, cx: &mut Context<Self>) {
        let view = &self.steer_view;
        let roll = match at {
            At::Main(_) => &view.rows_roll,
            At::Sub(_) => &view.models_roll,
        };
        let mut turned = roll.get();
        let by = turned.turn(rows);
        roll.set(turned);
        if by == 0 {
            return;
        }
        self.steer_view.over = None;
        self.change_steer(cx, |menu| match at {
            // "Any model" stays above the list.
            At::Sub(0) => menu.point(At::Sub(0)),
            At::Sub(i) => menu.point(At::Sub(i.saturating_add_signed(by))),
            At::Main(spot) => {
                let was = menu.rows.iter().position(|r| r == spot);
                let now = was.and_then(|i| menu.rows.get(i.saturating_add_signed(by)));
                menu.wheeled(now.unwrap_or(spot).clone(), now_ms());
            }
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &'static str) -> Heard {
        let mut stroke = Keystroke::parse(k).unwrap_or_default();
        // As the platform sends a key that types something.
        if stroke.key.chars().count() == 1 && !stroke.modifiers.control {
            stroke.key_char = Some(stroke.key.clone());
        }
        heard(&stroke)
    }

    #[test]
    fn the_menu_takes_its_own_keys_and_types_the_rest() {
        assert_eq!(key("down"), Heard::Ours(Key::Down));
        assert_eq!(
            key("shift-up"),
            Heard::Ours(Key::Up),
            "no text is selected behind it"
        );
        assert_eq!(key("tab"), Heard::Ours(Key::Down));
        assert_eq!(key("shift-tab"), Heard::Ours(Key::Up));
        assert_eq!(key("enter"), Heard::Ours(Key::Enter));
        assert_eq!(
            key("ctrl-enter"),
            Heard::Nothing,
            "never allows a card behind it"
        );
        assert_eq!(key("shift-enter"), Heard::Types);
        assert_eq!(key("a"), Heard::Types);
        assert_eq!(key("backspace"), Heard::Types);
        assert_eq!(key("ctrl-v"), Heard::Types);
        assert_eq!(key("ctrl-="), Heard::Passes);
        assert_eq!(key("f5"), Heard::Passes);
        assert_eq!(key("shift"), Heard::Passes);
    }

    #[test]
    fn a_key_is_held_until_it_is_let_go() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut view = SteerView::default();
        assert!(!view.held("escape", at(0)));
        assert!(view.held("escape", at(500)), "the keyboard repeats it");
        view.let_go("enter", at(510));
        assert!(view.held("escape", at(540)), "another key was let go");
        // As X11 repeats a key while the computer is busy.
        for ms in (600..9000).step_by(40) {
            view.let_go("escape", at(ms));
            assert!(view.held("escape", at(ms + 35)), "still the same press");
        }
        view.let_go("escape", at(9000));
        assert!(!view.held("escape", at(9100)), "pressed again");
        assert!(!view.held("enter", at(9110)) && !view.held("escape", at(9120)));
        assert!(!view.held("escape", at(20_000)), "let go in another window");
    }

    #[test]
    fn a_held_yes_key_answers_one_card() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let down = |is_held| KeyDownEvent {
            keystroke: Keystroke::parse("ctrl-enter").unwrap_or_default(),
            is_held,
            prefer_character_input: false,
        };
        let mut view = SteerView::default();
        let mut press = |ms| {
            view.held = view.held("enter", at(ms));
            view.repeats(&down(false))
        };
        assert!(!press(0), "the first card");
        if !cfg!(target_os = "macos") {
            assert!(press(500) && press(530), "the next one shows, the key still down");
        }
        assert!(!press(5000), "pressed again for it");
        assert!(view.repeats(&down(true)), "GPUI says it is held");
    }

    #[test]
    fn the_second_of_two_quick_taps_counts() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        for (down, up) in [(12, 20), (60, 40), (90, 60), (180, 30), (250, 90)] {
            let mut view = SteerView::default();
            assert!(!view.held("escape", at(0)));
            view.let_go("escape", at(down));
            assert!(!view.held("escape", at(down + up)), "{down} down, {up} up");
        }
    }
}
