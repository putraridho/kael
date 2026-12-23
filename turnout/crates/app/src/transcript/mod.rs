//! The chat's turns, drawn. Only the parts of them in view are built and laid out each frame;
//! the ones a screen or two away are laid out once, a few a frame, so they are ready when they
//! scroll in; any further one is a guess of its height (see [`book`]). So a frame costs the
//! same however long the chat is, and nothing on screen moves when a guess was wrong.

mod book;
pub(crate) mod copying;
pub(crate) mod goal;
mod parts;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    point, px, relative, size, AnyElement, App, AvailableSpace, Bounds, ContentMask, Context,
    DispatchPhase, Element, ElementId, Entity, GlobalElementId, Hitbox, HitboxBehavior,
    InspectorElementId, LayoutId, MouseExitEvent, MouseMoveEvent, Pixels, ScrollEvent,
    Style, Window,
};

use book::{Book, Parts};
pub(crate) use book::Key;
pub(crate) use parts::WITHIN;

use crate::focus::Scrolls;
use crate::theme::Type;
use crate::window::Workspace;

/// How many views further up and down than what shows are kept ready.
const READY: f64 = 1.5;

/// What the pointer is on, for a turn: see [`Workspace::over`].
pub(crate) const TURN: &str = "turn";

/// How long one frame may spend on getting what is near ready.
const AHEAD: Duration = Duration::from_millis(4);

/// Where a chat is scrolled to, and the heights of its parts.
#[derive(Clone, Default)]
pub(crate) struct ChatScroll(Rc<RefCell<State>>);

#[derive(Default)]
struct State {
    book: Book,
    bounds: Bounds<Pixels>,
    /// The look the heights are for: the text sizes, and whether reasoning starts open.
    look: Option<(Type, bool)>,
}

impl ChatScroll {
    /// How far the chat is scrolled: 0 at the top, negative further down.
    pub(crate) fn y(&self) -> f64 {
        self.0.borrow().book.offset()
    }

    /// How far it can be scrolled.
    pub(crate) fn most(&self) -> f64 {
        self.0.borrow().book.most()
    }

    /// The box the chat shows in.
    pub(crate) fn bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().bounds
    }

    /// The height of that box.
    pub(crate) fn view(&self) -> f64 {
        self.0.borrow().book.view()
    }

    /// Scrolls by `by` pixels, up when it is more than nothing. False at that end of the chat.
    pub(crate) fn by(&self, by: f64) -> bool {
        self.0.borrow_mut().book.scroll(by)
    }

    /// Scrolls to `y`, as [`Self::y`] counts.
    pub(crate) fn to(&self, y: f64) {
        let by = y - self.y();
        self.by(by);
    }

    /// Shows the end, with `below` pixels of it still to come.
    pub(crate) fn to_end(&self, below: f64) {
        self.0.borrow_mut().book.show_end(below);
    }

    pub(crate) fn to_start(&self) {
        self.0.borrow_mut().book.show_start();
    }

    /// Shows `key` with its top `above` pixels over the view's top edge.
    pub(crate) fn to_part(&self, key: Key, above: f64) {
        self.0.borrow_mut().book.show_part(key, above);
    }

    /// What is at the top of the view and how far its top is over the view's edge.
    pub(crate) fn at_top(&self) -> Option<(Key, f64)> {
        self.0.borrow().book.at_top()
    }

    pub(crate) fn laid_out(&self) -> bool {
        self.0.borrow().book.laid_out()
    }

    /// Whether [`Self::y`] and [`Self::most`] say where the chat is: not before it is laid out
    /// at the place it was just sent to.
    pub(crate) fn knows_place(&self) -> bool {
        self.0.borrow().book.knows_place()
    }

    /// Turn `turn` and the ones after it may have changed out of view.
    pub(crate) fn doubt_from(&self, turn: usize) {
        self.0.borrow_mut().book.doubt_from(turn);
    }

    /// Something read in may change heights anywhere.
    pub(crate) fn look_again(&self) {
        self.0.borrow_mut().book.look_again();
    }

    /// How much [`Self::y`] changed since the last call with nothing on screen moving.
    pub(crate) fn take_corrected(&self) -> f64 {
        self.0.borrow_mut().book.take_corrected()
    }
}

impl Scrolls for ChatScroll {
    fn view(&self) -> Bounds<Pixels> {
        self.bounds()
    }

    fn nudge(&self, by: Pixels) {
        self.by(f64::from(f32::from(by)));
    }
}

/// The turns of the chat on screen, in the box they are given.
pub(crate) struct Turns {
    pub(crate) chat: Entity<Workspace>,
    pub(crate) t: Type,
}

/// A part laid out in view.
pub(crate) struct Shown {
    key: Key,
    top: Pixels,
    el: AnyElement,
    height: Pixels,
}

/// What a frame shows, between its layout and its painting.
pub(crate) struct Frame {
    shown: Vec<Shown>,
    hitbox: Hitbox,
    /// Each turn in view, by its number, and where it is.
    turns: Vec<(usize, Hitbox)>,
}

/// Lays parts out for the book.
struct Drawer<'a> {
    chat: &'a Entity<Workspace>,
    t: Type,
    width: Pixels,
    window: &'a mut Window,
    cx: &'a mut App,
    /// The ones laid out, kept while they may be shown.
    made: Option<Vec<(Key, AnyElement, Pixels)>>,
}

impl Parts for Drawer<'_> {
    fn count(&mut self, turn: usize) -> usize {
        self.chat.read(self.cx).part_count(turn)
    }

    fn guess(&mut self, turn: usize) -> f64 {
        let width = f64::from(f32::from(self.width));
        self.chat.read(self.cx).turn_guess(turn, width, self.t)
    }

    fn measure(&mut self, key: Key) -> f64 {
        let t = self.t;
        let shows = self.made.is_some();
        let mut el = self.chat.update(self.cx, |chat, cx| {
            chat.selection.borrow_mut().begin_part(key);
            let el = chat.part_view(key, t, cx);
            if !shows {
                chat.selection.borrow_mut().take_part();
            }
            el
        });
        let room = size(
            AvailableSpace::Definite(self.width),
            AvailableSpace::MinContent,
        );
        let height = el.layout_as_root(room, self.window, self.cx).height;
        if let Some(made) = &mut self.made {
            made.push((key, el, height));
        }
        f64::from(f32::from(height))
    }

    fn rests(&mut self, turn: usize) -> bool {
        self.chat.read(self.cx).turn_rests(turn)
    }
}

impl Element for Turns {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Frame {
        let started = Instant::now();
        let t = self.t;
        let height = f64::from(f32::from(bounds.size.height));
        self.chat.read(cx).selection.borrow_mut().begin_frame();
        goal::aim(&self.chat, (bounds.size.width, height), t, window, cx);
        let (scroll, first, next, follows, beyond, look) = {
            let chat = self.chat.read(cx);
            let turns = &chat.session.turns;
            // While Tab walks the buttons, the ones just out of view are there to go to.
            let beyond = if chat.keyed.is_some() { 1.0 } else { 0.0 };
            (
                chat.scroll.clone(),
                turns.first_number(),
                turns.next_number(),
                chat.follow.following(),
                beyond,
                (t, chat.session.reasoning),
            )
        };
        let scale = f64::from(window.scale_factor());
        let mut drawer = Drawer {
            chat: &self.chat,
            t,
            width: bounds.size.width,
            window: &mut *window,
            cx: &mut *cx,
            made: Some(Vec::new()),
        };
        // What draws below may ask where the chat is, so the state is let go of first.
        let (shown, near, more) = {
            let state = &mut *scroll.0.borrow_mut();
            let anew = state.look.is_some_and(|was| was != look)
                || (state.look.is_some() && state.bounds.size.width != bounds.size.width);
            if anew {
                state.book.doubt_all();
                if follows {
                    state.book.show_end(0.0);
                }
            }
            state.bounds = bounds;
            state.look = Some(look);
            state.book.fit(first, next, &mut drawer);
            let places = state.book.settle(height, height * beyond, &mut drawer);
            let made = drawer.made.take().unwrap_or_default();
            state.book.tail(height, follows, &mut drawer);
            // Then what is near, as long as there is time, but not while a drag changes the
            // width.
            let from = Instant::now();
            let mut any = false;
            let more = anew
                || state.book.ahead(height * READY, &mut drawer, || {
                    !std::mem::replace(&mut any, true) || from.elapsed() < AHEAD
                });
            let near = state.book.near(height * (READY + 1.0));
            (placed(places, made, bounds, scale), near, more)
        };
        if more {
            window.request_animation_frame();
        }
        let keys: Vec<Key> = shown.iter().map(|s| s.key).collect();
        self.chat.update(cx, |chat, _| {
            chat.selection.borrow_mut().end_frame(&keys);
        });
        let mut frame = Frame {
            turns: Vec::new(),
            shown,
            hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
        };
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (turn, top, bottom) in turns_in(&frame.shown) {
                let at = Bounds::new(point(bounds.left(), top), size(bounds.size.width, bottom - top));
                let hitbox = window.insert_hitbox(at, HitboxBehavior::Normal);
                frame.turns.push((turn, hitbox));
            }
            for part in &mut frame.shown {
                part.el.prepaint_at(point(bounds.left(), part.top), window, cx);
            }
        });
        let took = started.elapsed();
        self.chat.update(cx, |chat, cx| chat.turns_drawn(near, took, window, cx));
        frame
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        frame: &mut Frame,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.wheel(frame.hitbox.clone(), window, cx);
        self.hover(std::mem::take(&mut frame.turns), window, cx);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for part in &mut frame.shown {
                part.el.paint(window, cx);
            }
        });
    }
}

/// The parts `made`, each where `places` says, in the box `bounds`, on a whole pixel of the
/// screen (`scale` of them to one of ours) so that text is sharp and boxes in two parts have no
/// seam.
fn placed(
    places: Vec<(Key, f64)>,
    mut made: Vec<(Key, AnyElement, Pixels)>,
    bounds: Bounds<Pixels>,
    scale: f64,
) -> Vec<Shown> {
    let place = |(key, y): (Key, f64)| {
        let at = made.iter().position(|(k, ..)| *k == key)?;
        let (_, el, height) = made.swap_remove(at);
        Some(Shown {
            key,
            top: bounds.top() + px(((y * scale).round() / scale) as f32),
            el,
            height,
        })
    };
    places.into_iter().filter_map(place).collect()
}

/// The turns `shown` has parts of, each with its top and its lower edge.
fn turns_in(shown: &[Shown]) -> Vec<(usize, Pixels, Pixels)> {
    let mut turns: Vec<(usize, Pixels, Pixels)> = Vec::new();
    for part in shown.iter().filter(|p| p.key != Key::AFTER) {
        let bottom = part.top + part.height;
        match turns.last_mut() {
            Some(last) if last.0 == part.key.turn => last.2 = bottom,
            _ => turns.push((part.key.turn, part.top, bottom)),
        }
    }
    turns
}

impl Turns {
    /// Scrolls with the wheel or the touchpad.
    fn wheel(&self, hitbox: Hitbox, window: &mut Window, cx: &App) {
        let (scroll, line) = (self.chat.read(cx).scroll.clone(), window.line_height());
        let chat = self.chat.entity_id();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) {
                return;
            }
            let delta = event.delta.pixel_delta(line);
            let by = if delta.y == px(0.0) { delta.x } else { delta.y };
            if scroll.by(f64::from(f32::from(by))) {
                cx.notify(chat);
            }
        });
    }

    /// Notes which turn the pointer is on: the button under it shows only then.
    fn hover(&self, turns: Vec<(usize, Hitbox)>, window: &mut Window, cx: &mut App) {
        let on = move |window: &Window| {
            let on = turns.iter().find(|(_, at)| at.is_hovered(window));
            on.map(|(turn, _)| *turn)
        };
        // The chat can move under a pointer that rests.
        let now = on(window);
        if self.chat.read(cx).pointed_turn() != now {
            let chat = self.chat.downgrade();
            window.defer(cx, move |_, cx| {
                let _ = chat.update(cx, |chat, cx| chat.point_at_turn(now, cx));
            });
        }
        let chat = self.chat.downgrade();
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let on = on(window);
                let _ = chat.update(cx, |chat, cx| chat.point_at_turn(on, cx));
            }
        });
        let chat = self.chat.downgrade();
        window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                let _ = chat.update(cx, |chat, cx| chat.point_at_turn(None, cx));
            }
        });
    }
}

impl Workspace {
    /// The turn the pointer is on.
    fn pointed_turn(&self) -> Option<usize> {
        self.over.iter().find(|id| id.0 == TURN).map(|id| id.1)
    }

    fn point_at_turn(&mut self, on: Option<usize>, cx: &mut Context<Self>) {
        if self.pointed_turn() != on {
            self.over.retain(|id| id.0 != TURN);
            self.over.extend(on.map(|turn| (TURN, turn)));
            cx.notify();
        }
    }
}
