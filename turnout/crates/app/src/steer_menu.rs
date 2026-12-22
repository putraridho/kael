//! The message box's one button and its menu: the four modes side by side at the top, the model
//! with each provider's models in a submenu, effort, helpers and attaching files. What moves
//! where is [`turnout_core::domain::steer_menu`]'s; this draws it, places it (see
//! [`crate::floating`]) and hands it the pointer and the keys.
//!
//! The message box keeps the keyboard all along. The keys the menu uses are taken from it before
//! it sees them, and any other key shuts the menu and types as usual, so nothing typed is lost.

use std::time::{Duration, Instant};

use gpui::{
    canvas, deferred, div, prelude::*, px, AnyElement, ClickEvent, Context, Div, ElementId,
    Focusable, Keystroke, Pixels, Point, ScrollHandle, SharedString, Stateful, Task, Window,
};
use turnout_core::domain::session::{Effort, Mode, Pick};
use turnout_core::domain::steer_menu::{
    in_list, on_row, rest_left_ms, tip, words, At, Key, Listed, Pressed, Spot, SteerMenu, Sub,
    AUTO_MODEL,
};
use turnout_core::infrastructure::engine::{now_ms, provider_name};

use crate::floating::{self, floating, Measured};
use crate::icon::{self, Icon};
use crate::steer_label::SteerLabel;
use crate::theme::{Palette, Radius, Type};
use crate::ui::{divider, enter, menu, rich, switch};
use crate::window::{Centre, Menu, Workspace};

/// The menu's width, whatever it holds, and the efforts'.
const WIDTH: f32 = 284.0;

/// The width of a provider's models, whose names run long.
const MODELS_WIDTH: f32 = 340.0;

/// A submenu's least width. Where the window leaves less than that beside the menu, it lies over
/// the menu's right part, which leaves the rows' names in sight.
const LEAST_WIDTH: f32 = 230.0;

/// A row's height.
const ROW: f32 = 26.0;

/// How many rows a submenu may always take. A longer one is as tall as the menu beside it, so
/// the two share both edges.
const SUB_ROWS: f32 = 8.0;

/// How long the pointer may stop on its way to the submenu before the row under it takes over.
const HEADING_MS: u64 = 300;

/// What drawing the menu and following the pointer over it needs, besides the [`SteerMenu`].
#[derive(Default)]
pub(crate) struct SteerView {
    /// Where the button, the menu, the submenu and the submenu's row were last drawn.
    button: Measured,
    menu: Measured,
    sub: Measured,
    row: Measured,
    rows_scroll: ScrollHandle,
    models_scroll: ScrollHandle,
    /// Where the pointer last was over the menu, so a redraw under a still one counts as no
    /// move and leaves the highlight where the keys put it.
    pointer: Point<Pixels>,
    /// Where it last was on the open submenu's row.
    left_row: Point<Pixels>,
    /// What it's over.
    over: Option<At>,
    /// The row it must rest on for its submenu to show.
    resting: Option<Resting>,
    /// The message when the menu opened: once it reads differently, something was typed.
    draft: String,
}

struct Resting {
    spot: Spot,
    since: Instant,
    _due: Task<()>,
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

/// How a row's fill stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lit {
    No,
    /// The highlight is in this row's submenu.
    Leads,
    /// The highlight.
    Yes,
}

/// What ends a row. In the menu itself every row's end takes the same room, a tick's and a
/// chevron's, so the ticks stand in one column and the words before them end in line.
enum End {
    Nothing,
    /// In a submenu: a tick's room, ticked when on.
    Tick(bool),
    /// A tick when on, and the submenu's chevron when it opens one.
    Choice {
        on: bool,
        opens: bool,
    },
    Switch(bool),
}

/// One row: an icon, a name, muted words at the right, and its end. Its fill follows the one
/// highlight, not the pointer.
struct Line {
    id: ElementId,
    lead: Option<AnyElement>,
    name: SharedString,
    hint: Option<SharedString>,
    /// The hint says what is on, rather than what the row does.
    hint_is_value: bool,
    end: End,
    dim: bool,
    lit: Lit,
}

impl Line {
    fn new(id: impl Into<ElementId>, name: impl Into<SharedString>, end: End) -> Self {
        Self {
            id: id.into(),
            lead: None,
            name: name.into(),
            hint: None,
            hint_is_value: false,
            end,
            dim: false,
            lit: Lit::No,
        }
    }

    fn lead(mut self, lead: impl IntoElement) -> Self {
        self.lead = Some(lead.into_any_element());
        self
    }

    fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.hint_is_value = true;
        self.hint(value)
    }

    fn lit(mut self, lit: Lit) -> Self {
        self.lit = lit;
        self
    }

    fn render(self, t: Type) -> Stateful<Div> {
        let slot = || div().flex_none().size(t.icon());
        let tick =
            |on: bool| slot().when(on, |d| d.child(Icon::Done.view(t.icon(), Palette::text())));
        let name = div().whitespace_nowrap().child(self.name);
        let row = div()
            .id(self.id)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(8.0))
            .h(t.len(ROW))
            .px(t.len(8.0))
            .rounded(Radius::ROW)
            .text_size(t.body())
            .text_color(if self.dim {
                Palette::muted()
            } else {
                Palette::text()
            })
            .cursor_pointer()
            .map(|d| match self.lit {
                Lit::No => d,
                Lit::Leads => d.bg(Palette::hover_quiet()),
                Lit::Yes => d.bg(Palette::hover()),
            })
            .children(self.lead);
        let row = match self.hint {
            // Long model names often differ only at their ends, so they lose their middles.
            None => row.child(
                name.flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis_middle(),
            ),
            Some(hint) => row.child(name.flex_none()).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .text_size(t.small())
                    .text_color(if self.hint_is_value {
                        Palette::text2()
                    } else {
                        Palette::muted()
                    })
                    .child(rich(&hint)),
            ),
        };
        let end = || {
            div()
                .flex()
                .flex_none()
                .justify_end()
                .w(t.icon() * 2.0 + t.len(4.0))
        };
        match self.end {
            End::Nothing => row,
            End::Tick(on) => row.child(tick(on)),
            End::Choice { on, opens } => row.child(end().gap(t.len(4.0)).child(tick(on)).child(
                slot().when(opens, |d| {
                    d.child(Icon::ChevronRight.view(t.icon(), Palette::muted()))
                }),
            )),
            End::Switch(on) => row.child(end().child(switch(on, t))),
        }
    }
}

/// A thin mark at the right of a list longer than its room, showing how far it's scrolled. It
/// is painted from where the list is in this very frame, so it never trails behind.
fn thumb(list: &ScrollHandle, t: Type) -> impl IntoElement {
    let list = list.clone();
    let (width, least) = (px(3.0), t.len(20.0));
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let (view, more) = (list.bounds(), list.max_offset().y);
            if more <= px(1.0) {
                return;
            }
            let (top, tall) = thumb_at(view.size.height, more, -list.offset().y, least);
            let mark = gpui::Bounds {
                origin: gpui::point(view.right() - px(1.0), view.top() + top),
                size: gpui::size(width, tall),
            };
            window.paint_quad(gpui::fill(mark, Palette::line_strong()).corner_radii(width / 2.0));
        },
    )
    .absolute()
    .size_full()
}

/// `list`, tracked by `at`, taking the room that is left in its panel, with its thumb over it.
fn scrolls(list: Stateful<Div>, at: &ScrollHandle, t: Type) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(list)
        .child(thumb(at, t))
}

/// How far down a list's `view` its thumb starts and how tall it is, with `more` to scroll and
/// `gone` of it scrolled.
fn thumb_at(view: Pixels, more: Pixels, gone: Pixels, least: Pixels) -> (Pixels, Pixels) {
    let tall = (view * (view / (view + more))).max(least).min(view);
    let share = (gone / more).clamp(0.0, 1.0);
    ((view - tall) * share, tall)
}

/// The place of `spot` among the children of the list under the modes, which has a hairline
/// before Effort and one before Attach files.
fn child_of(rows: &[Spot], spot: &Spot) -> Option<usize> {
    let lines = match spot {
        Spot::Effort | Spot::Helpers => 1,
        Spot::Attach => 2,
        _ => 0,
    };
    rows.iter().position(|r| r == spot).map(|i| i + lines)
}

impl Workspace {
    /// The open menu, while it's this one.
    fn steering(&self) -> Option<&SteerMenu> {
        match &self.menu {
            Some(Menu::Steer(menu)) => Some(menu),
            _ => None,
        }
    }

    /// Opens the menu as `menu` has it. The message box takes the keyboard, if it hadn't it.
    pub(crate) fn open_steer(
        &mut self,
        menu: SteerMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.commands(cx).is_some() {
            self.close_commands(cx);
        }
        self.steer_view.resting = None;
        self.steer_view.over = None;
        self.steer_view.rows_scroll = ScrollHandle::new();
        self.steer_view.pointer = window.mouse_position();
        self.steer_view.draft = self.composer.read(cx).text().to_owned();
        self.menu = Some(Menu::Steer(menu));
        self.sub_opened();
        self.reveal_lit();
        let composer = self.composer.read(cx).focus_handle(cx);
        window.focus(&composer, cx);
        cx.notify();
    }

    /// `/model`: the menu, on the model that is picked.
    pub(crate) fn open_model_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = match &self.session.pick {
            Pick::Auto => Spot::AutoModel,
            Pick::Provider(p) | Pick::Model { provider: p, .. } => Spot::Provider(p.clone()),
        };
        self.open_steer(SteerMenu::on(on), window, cx);
    }

    /// `/effort`: the menu with the efforts open, on the one that is on.
    pub(crate) fn open_effort_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.listed_in(&Sub::Efforts).1.unwrap_or(0);
        self.open_steer(SteerMenu::inside(Sub::Efforts, on), window, cx);
    }

    /// Shuts the menu, if it's this one that is open.
    pub(crate) fn shut_steer(&mut self, cx: &mut Context<Self>) {
        if self.steering().is_some() {
            self.menu = None;
            self.steer_view.resting = None;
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

    /// The rows under the modes: a provider shows once it's ready, or while it's picked.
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

    fn picked_provider(&self) -> Option<&str> {
        match &self.session.pick {
            Pick::Auto => None,
            Pick::Provider(p) | Pick::Model { provider: p, .. } => Some(p),
        }
    }

    /// Why the provider `id` can't run yet, when it can't.
    fn not_ready(&self, id: &str) -> Option<String> {
        self.providers
            .iter()
            .find(|p| p.id == id && !p.ready && !p.detail.is_empty())
            .map(|p| format!("Not ready: {}", p.detail))
    }

    fn models_of<'a>(&'a self, provider: &'a str) -> impl Iterator<Item = &'a str> {
        self.models
            .iter()
            .filter(move |(id, _)| id == provider)
            .map(|(_, model)| model.as_str())
    }

    /// How many rows `sub` has, and which is on. A provider's first row is "Any model".
    fn listed_in(&self, sub: &Sub) -> (usize, Option<usize>) {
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
        match at {
            At::Main(Spot::Mode(mode)) => self.session.mode = *mode,
            At::Main(Spot::AutoModel) => self.session.pick = Pick::Auto,
            At::Main(Spot::Helpers) => self.session.orchestrate = !self.session.orchestrate,
            At::Main(Spot::Attach) => {
                self.shut_steer(cx);
                self.attach(cx);
                return;
            }
            At::Main(Spot::Provider(_) | Spot::Effort) => return,
            At::Sub(i) => match self.steering().and_then(|m| m.sub.clone()) {
                Some(Sub::Efforts) => {
                    let Some(effort) = Effort::ALL.get(*i) else {
                        return;
                    };
                    self.session.effort = *effort;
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
                }
                None => return,
            },
        }
        self.keep_steer();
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
        self.steer_view.models_scroll = ScrollHandle::new();
        let Some(sub @ Sub::Models(_)) = self.steering().and_then(|m| m.sub.as_ref()) else {
            return;
        };
        if let Some(row) = self.listed_in(sub).1.and_then(|on| on.checked_sub(1)) {
            self.steer_view.models_scroll.scroll_to_item(row);
        }
    }

    /// Scrolls the highlighted row into view.
    fn reveal_lit(&self) {
        match self.steering() {
            Some(SteerMenu {
                at: Some(At::Sub(at)),
                sub: Some(Sub::Models(_)),
                ..
            }) => {
                if let Some(row) = at.checked_sub(1) {
                    self.steer_view.models_scroll.scroll_to_item(row);
                }
            }
            Some(SteerMenu {
                at: Some(At::Main(spot)),
                ..
            }) => {
                if let Some(child) = child_of(&self.steer_rows(), spot) {
                    self.steer_view.rows_scroll.scroll_to_item(child);
                }
            }
            _ => {}
        }
    }

    /// A key pressed anywhere in the window. True when the open menu took it.
    pub(crate) fn steer_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.steering().is_none() {
            return false;
        }
        let key = match heard(key) {
            Heard::Ours(key) => key,
            Heard::Nothing => return true,
            Heard::Passes => return false,
            Heard::Types => {
                self.shut_steer(cx);
                return false;
            }
        };
        if self.steer_view.resting.take().is_some() {
            // The pointer hadn't rested yet: its row still opens once it moves there again.
            self.steer_view.over = None;
        }
        // Worked out up front: the menu can't be changed while it's asked about.
        let rows = self.steer_rows();
        let mode = self.session.mode;
        let subs: Vec<(Sub, (usize, Option<usize>))> = rows
            .iter()
            .filter_map(Spot::opens)
            .map(|sub| {
                let listed = self.listed_in(&sub);
                (sub, listed)
            })
            .collect();
        let listed = Listed {
            mode,
            rows: &rows,
            sub: &|sub| {
                subs.iter()
                    .find(|(s, _)| s == sub)
                    .map_or((0, None), |(_, listed)| *listed)
            },
        };
        match self.change_steer(cx, |menu| menu.press(key, &listed)) {
            Some(Pressed::Pick(at)) => self.steer_pick(&at, cx),
            Some(Pressed::Shut) => self.shut_steer(cx),
            _ => {}
        }
        self.reveal_lit();
        true
    }

    /// The pointer moved over `at`. The highlight goes there at once; a submenu shows, is
    /// swapped or shuts once the pointer rests, so sweeping over the rows changes nothing else.
    fn steer_point(&mut self, at: At, to: Point<Pixels>, cx: &mut Context<Self>) {
        let view = &mut self.steer_view;
        if view.pointer == to {
            return;
        }
        view.pointer = to;
        let came = view.over.as_ref() != Some(&at);
        view.over = Some(at.clone());
        let At::Main(spot) = &at else {
            view.resting = None;
            self.change_steer(cx, |menu| menu.at = Some(at));
            return;
        };
        let Some(open) = self.steering().map(|m| m.sub.clone()) else {
            return;
        };
        if open.is_some() && open == spot.opens() {
            self.steer_view.left_row = to;
            self.steer_view.resting = None;
            self.change_steer(cx, |menu| menu.at = Some(at));
            return;
        }
        if open.is_some()
            && floating::heads_for(self.steer_view.left_row, to, self.steer_view.sub.get())
        {
            // On the way to the submenu: its row keeps the highlight meanwhile.
            self.rest_on(spot.clone(), Instant::now(), HEADING_MS, cx);
            return;
        }
        // A submenu shut with a click or a key stays shut until the pointer comes back to the
        // row.
        let since = match &self.steer_view.resting {
            Some(r) if r.spot == *spot => Some(r.since),
            _ => came.then(Instant::now),
        };
        match since {
            Some(since) if open != spot.opens() => {
                let on_row = u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX);
                self.rest_on(spot.clone(), since, rest_left_ms(on_row), cx);
            }
            _ => self.steer_view.resting = None,
        }
        self.change_steer(cx, |menu| menu.at = Some(at));
    }

    /// The pointer moved over a panel, but on none of its rows (a hairline, the line on the
    /// mode): the highlight stays where it was, and nothing opens for a row it left. The rows
    /// hear of a move first, so one they took is known here by its place.
    fn steer_between(&mut self, to: Point<Pixels>) {
        let view = &mut self.steer_view;
        if view.pointer != to {
            view.pointer = to;
            view.over = None;
            view.resting = None;
        }
    }

    /// `spot` takes over in `ms`, unless the pointer moves on before.
    fn rest_on(&mut self, spot: Spot, since: Instant, ms: u64, cx: &mut Context<Self>) {
        let row = spot.clone();
        let due = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.steer_view.resting = None;
                this.change_steer(cx, |menu| menu.rest(row, now_ms()));
            });
        });
        self.steer_view.resting = Some(Resting {
            spot,
            since,
            _due: due,
        });
    }

    /// The pointer left the menu or its submenu, and isn't on the other of the two.
    fn steer_leave(&mut self, window: &Window, cx: &mut Context<Self>) {
        let at = window.mouse_position();
        let view = &mut self.steer_view;
        if view.menu.get().contains(&at) || view.sub.get().contains(&at) {
            return;
        }
        view.over = None;
        view.resting = None;
        self.change_steer(cx, SteerMenu::leave);
    }

    /// A click on `at`.
    fn steer_click(&mut self, at: &At, cx: &mut Context<Self>) {
        self.steer_view.resting = None;
        self.steer_view.over = Some(at.clone());
        match at {
            At::Main(spot) if spot.opens().is_some() => {
                self.change_steer(cx, |menu| menu.click(spot.clone(), now_ms()));
            }
            _ => {
                self.change_steer(cx, |menu| {
                    if let At::Main(_) = at {
                        menu.sub = None;
                    }
                    menu.at = Some(at.clone());
                });
                self.steer_pick(at, cx);
            }
        }
    }

    /// The wheel moved a list under a still pointer: the highlight goes to the row that is under
    /// it now.
    fn steer_wheel(&mut self, main: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_next_frame(window, move |this, window, cx| {
            let view = &this.steer_view;
            let list = if main {
                &view.rows_scroll
            } else {
                &view.models_scroll
            };
            let pointer = window.mouse_position();
            if !list.bounds().contains(&pointer) {
                return;
            }
            let y = pointer.y - list.offset().y;
            let under = (0..)
                .map_while(|i| list.bounds_for_item(i))
                .position(|b| (b.top()..b.bottom()).contains(&y));
            let rows = this.steer_rows();
            let at = match under {
                Some(child) if main => rows
                    .into_iter()
                    .find(|s| child_of(&this.steer_rows(), s) == Some(child))
                    .map(At::Main),
                Some(child) => Some(At::Sub(child + 1)),
                None => None,
            };
            if let Some(at) = at {
                this.steer_view.over = Some(at.clone());
                this.change_steer(cx, |menu| {
                    if main {
                        menu.sub = None;
                    }
                    menu.at = Some(at);
                });
            }
        });
    }

    /// The one button: the model and the mode, always, and the effort when it isn't the model's
    /// own. Where room is short the model's name gives way first; what is beside the button
    /// never does.
    pub(crate) fn steer_button(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let session = &self.session;
        let amber = session.mode == Mode::Auto;
        let color = if amber {
            Palette::needs()
        } else {
            Palette::text2()
        };
        let lead = match self.picked_provider() {
            None => Icon::Auto.view(t.icon(), color).into_any_element(),
            Some(p) => icon::provider(p, t.icon(), color).into_any_element(),
        };
        let words = words(session.mode, &session.pick, session.effort, provider_name);
        let tail = Icon::ChevronDown.view(t.small(), if amber { color } else { Palette::muted() });
        let open = self.steering().is_some();
        let at = self.steer_view.button.clone();
        Self::trigger_box("steer", open, t)
            .flex_shrink(1.0)
            .min_w_0()
            .overflow_hidden()
            .text_color(color)
            .child(SteerLabel::new(lead, words, tail, t))
            .child(
                canvas(move |bounds, _, _| at.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
            .tooltip(crate::tooltip::text(tip(
                session.mode,
                &session.pick,
                session.effort,
                session.orchestrate,
                provider_name,
            )))
            .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                if this.steering().is_some() {
                    this.shut_steer(cx);
                } else if e.is_keyboard() {
                    let on = Spot::Mode(this.session.mode);
                    this.open_steer(SteerMenu::on(on), window, cx);
                } else {
                    this.open_steer(SteerMenu::default(), window, cx);
                }
            }))
    }

    /// The menu over the button and the submenu beside it, while open. Drawn over the whole
    /// window rather than in the message box, so neither clips the other.
    pub(crate) fn steer_menu_view(
        &self,
        t: Type,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let open = self
            .steering()
            .filter(|_| self.centre == Centre::Conversation && !self.welcome)?;
        let view = window.viewport_size();
        let button = self.steer_view.button.get();
        let width = t.len(WIDTH).min(view.width - floating::MARGIN * 2.0);
        // Over the button, or as much of it as the window has room for: the rows scroll then.
        let room = button.top() - floating::GAP - floating::MARGIN;
        let main = self
            .steer_main(open, t, cx)
            .w(width)
            .max_h(room.max(t.len(ROW * 5.0)));
        let main = {
            let button = self.steer_view.button.clone();
            floating(
                enter("steer-menu", div().child(main), 6.0),
                self.steer_view.menu.clone(),
                move |size, window| floating::above(button.get(), size, window.viewport_size()),
            )
        };
        let sub = open.sub.as_ref().map(|sub| {
            let left = floating::left_over(button, width, view);
            let width = floating::width_beside(
                (left, left + width),
                t.len(LEAST_WIDTH).min(width),
                t.len(match sub {
                    Sub::Models(_) => MODELS_WIDTH,
                    Sub::Efforts => WIDTH,
                }),
                view,
            );
            let tall = self.steer_view.menu.get().size.height;
            let panel = self.steer_sub(open, sub, t, cx).w(width).max_h(
                tall.max(t.len(ROW * SUB_ROWS))
                    .min(view.height - floating::MARGIN * 2.0),
            );
            let (row, menu) = (self.steer_view.row.clone(), self.steer_view.menu.clone());
            // The panel's border and padding above its first row.
            let inset = px(1.0) + t.len(4.0);
            floating(
                // One id for all of them: only the first fades in, swapping changes at once.
                enter("steer-sub", div().child(panel), 0.0),
                self.steer_view.sub.clone(),
                move |size, window| {
                    floating::beside(row.get(), menu.get(), size, inset, window.viewport_size())
                },
            )
        });
        if sub.is_none() {
            self.steer_view.sub.set(gpui::Bounds::default());
        }
        Some(deferred(div().absolute().child(main).children(sub)).with_priority(1))
    }

    /// A panel of the menu: a click outside both and the button shuts them.
    fn steer_panel(&self, id: &'static str, t: Type, cx: &mut Context<Self>) -> Stateful<Div> {
        menu(t)
            .id(id)
            .occlude()
            .overflow_hidden()
            .on_mouse_down_out(cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                let view = &this.steer_view;
                let inside = [&view.menu, &view.sub, &view.button]
                    .iter()
                    .any(|m| m.get().contains(&e.position));
                if !inside {
                    this.shut_steer(cx);
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, _| {
                this.steer_between(e.position);
            }))
            .on_hover(cx.listener(|this, over: &bool, window, cx| {
                if !over {
                    this.steer_leave(window, cx);
                }
            }))
    }

    /// `el`, which stands for `at`, following the pointer and clicks.
    fn steers(&self, el: Stateful<Div>, at: At, cx: &mut Context<Self>) -> Stateful<Div> {
        let over = at.clone();
        el.on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
            this.steer_point(over.clone(), e.position, cx);
        }))
        .on_click(cx.listener(move |this, _, _, cx| this.steer_click(&at, cx)))
    }

    /// The modes, side by side, and a line on what the pointed-at one does (else the one that is
    /// on), in room of its own.
    fn steer_modes(&self, open: &SteerMenu, t: Type, cx: &mut Context<Self>) -> Div {
        let mut told = self.session.mode;
        let mut bar = div()
            .flex()
            .flex_none()
            .p(px(1.0))
            .gap(px(2.0))
            .rounded(Radius::ROW)
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::well());
        for mode in Mode::ALL {
            let on = self.session.mode == mode;
            let spot = Spot::Mode(mode);
            let lit = open.lit(&spot);
            if lit {
                told = mode;
            }
            let amber = on && mode == Mode::Auto;
            let segment = div()
                .id(("steer-mode", mode as usize))
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .h(t.len(24.0))
                .rounded(Radius::KEY)
                .border_1()
                .border_color(if amber {
                    Palette::needs().into()
                } else if on && lit {
                    // Already filled: a brighter outline tells that the highlight is on it.
                    Palette::muted().into()
                } else if on {
                    Palette::line_strong().into()
                } else {
                    gpui::transparent_black()
                })
                .when(on, |d| {
                    d.bg(if amber {
                        Palette::needs_wash()
                    } else {
                        Palette::raised()
                    })
                })
                .when(lit, |d| {
                    d.bg(if amber {
                        gpui::Hsla::from(Palette::needs()).alpha(0.18)
                    } else {
                        Palette::hover().into()
                    })
                })
                .text_size(t.body())
                .text_color(if amber {
                    Palette::needs()
                } else if on || lit {
                    Palette::text()
                } else {
                    Palette::text2()
                })
                .whitespace_nowrap()
                .cursor_pointer()
                .child(mode.label());
            bar = bar.child(self.steers(segment, At::Main(spot), cx));
        }
        div().flex().flex_none().flex_col().child(bar).child(
            div()
                .flex()
                .items_center()
                .h(t.len(24.0))
                .px(t.len(8.0))
                .text_size(t.small())
                .text_color(Palette::muted())
                .child(div().min_w_0().truncate().child(told.meaning())),
        )
    }

    /// The menu itself.
    fn steer_main(&self, open: &SteerMenu, t: Type, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut list = div()
            .id("steer-rows")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.steer_view.rows_scroll)
            .on_scroll(cx.listener(|this, _, window, cx| this.steer_wheel(true, window, cx)));
        for spot in self.steer_rows() {
            if matches!(spot, Spot::Effort | Spot::Attach) {
                list = list.child(divider());
            }
            let lit = if open.lit(&spot) {
                Lit::Yes
            } else if open.leads_to(&spot) {
                Lit::Leads
            } else {
                Lit::No
            };
            let mut row = self.steer_line(&spot, t).lit(lit).render(t);
            if open.sub.is_some() && open.sub == spot.opens() {
                let at = self.steer_view.row.clone();
                row = row.child(
                    canvas(move |bounds, _, _| at.set(bounds), |_, _, _, _| {})
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                );
            }
            list = list.child(self.steers(row, At::Main(spot), cx));
        }
        self.steer_panel("steer-panel", t, cx)
            .child(self.steer_modes(open, t, cx))
            .child(divider())
            .child(scrolls(list, &self.steer_view.rows_scroll, t))
    }

    /// The row for `spot`, which isn't a mode.
    fn steer_line(&self, spot: &Spot, t: Type) -> Line {
        let lead = |icon: Icon| icon.view(t.icon(), Palette::text2());
        match spot {
            Spot::Mode(mode) => Line::new("steer-mode-row", mode.label(), End::Nothing),
            Spot::AutoModel => Line::new(
                "steer-auto",
                AUTO_MODEL,
                End::Choice {
                    on: self.session.pick == Pick::Auto,
                    opens: false,
                },
            )
            .lead(lead(Icon::Auto))
            .hint("Best for each turn"),
            Spot::Provider(id) => {
                let on = self.picked_provider() == Some(id);
                let known = self.providers.iter().find(|p| p.id == *id);
                let ready = known.is_some_and(|p| p.ready);
                let name = known.map_or_else(|| provider_name(id), |p| p.name.clone());
                let mark = if ready {
                    Palette::text2()
                } else {
                    Palette::faint()
                };
                let mut row = Line::new(
                    SharedString::from(format!("steer-provider-{id}")),
                    name,
                    End::Choice { on, opens: true },
                )
                .lead(icon::provider(id, t.icon(), mark));
                row.dim = !ready;
                match &self.session.pick {
                    // The reason is in the submenu, which has room for it.
                    _ if !ready => row.hint("Not ready"),
                    Pick::Model { model, .. } if on => row.value(on_row(id, model).to_owned()),
                    _ if on => row.value("Any model"),
                    _ => row,
                }
            }
            Spot::Effort => Line::new(
                "steer-effort",
                "Effort",
                End::Choice {
                    on: false,
                    opens: true,
                },
            )
            .lead(lead(Icon::Effort))
            .value(self.session.effort.label()),
            Spot::Helpers => Line::new(
                "steer-helpers",
                "Use helpers",
                End::Switch(self.session.orchestrate),
            )
            .lead(lead(Icon::Orchestrate))
            .hint("Split big work"),
            Spot::Attach => {
                Line::new("steer-attach", "Attach files", End::Nothing).lead(lead(Icon::Plus))
            }
        }
    }

    /// The submenu that shows: a provider's models, or the efforts.
    fn steer_sub(
        &self,
        open: &SteerMenu,
        sub: &Sub,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let on = self.listed_in(sub).1;
        let line = |i: usize, name: String| {
            Line::new(("steer-sub-row", i), name, End::Tick(on == Some(i))).lit(
                if open.at == Some(At::Sub(i)) {
                    Lit::Yes
                } else {
                    Lit::No
                },
            )
        };
        let panel = self.steer_panel("steer-sub-panel", t, cx);
        match sub {
            Sub::Efforts => panel.children(Effort::ALL.iter().enumerate().map(|(i, e)| {
                let row = line(i, e.label().to_owned()).hint(e.meaning()).render(t);
                self.steers(row, At::Sub(i), cx)
            })),
            Sub::Models(id) => {
                let any = line(0, "Any model".to_owned()).hint("Kael picks").render(t);
                let models = div()
                    .id("steer-models")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.steer_view.models_scroll)
                    .on_scroll(
                        cx.listener(|this, _, window, cx| this.steer_wheel(false, window, cx)),
                    )
                    .children(self.models_of(id).enumerate().map(|(i, model)| {
                        let row = line(i + 1, in_list(id, model).to_owned()).render(t);
                        self.steers(row, At::Sub(i + 1), cx)
                    }));
                panel
                    .child(self.steers(any, At::Sub(0), cx))
                    .child(scrolls(models, &self.steer_view.models_scroll, t))
                    .children(self.not_ready(id).map(|why| {
                        div().flex_none().child(divider()).child(
                            div()
                                .px(t.len(8.0))
                                .py(t.len(4.0))
                                .text_size(t.small())
                                .text_color(Palette::muted())
                                .child(rich(&why)),
                        )
                    }))
            }
        }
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
    fn the_thumb_spans_its_list() {
        let (view, more, least) = (px(200.0), px(600.0), px(20.0));
        assert_eq!(thumb_at(view, more, px(0.0), least), (px(0.0), px(50.0)));
        assert_eq!(thumb_at(view, more, more, least), (px(150.0), px(50.0)));
        assert_eq!(thumb_at(view, px(9000.0), px(0.0), least).1, least);
    }

    #[test]
    fn rows_count_the_hairlines_before_them() {
        let rows = [
            Spot::AutoModel,
            Spot::Provider("claude".into()),
            Spot::Effort,
            Spot::Helpers,
            Spot::Attach,
        ];
        let at: Vec<_> = rows.iter().map(|r| child_of(&rows, r)).collect();
        assert_eq!(at, [Some(0), Some(1), Some(3), Some(4), Some(6)]);
        assert_eq!(child_of(&rows, &Spot::Mode(Mode::Ask)), None);
    }
}
