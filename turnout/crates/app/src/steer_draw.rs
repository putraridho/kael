//! Draws the message box's one button, its menu and the submenu beside it (see
//! [`crate::steer_menu`]), and places them (see [`crate::floating`]).

use std::cell::Cell;

use gpui::{
    deferred, div, font, prelude::*, px, AnyElement, ClickEvent, Context, Div, ElementId,
    FontWeight, MouseDownEvent, MouseMoveEvent, Pixels, Rgba, ScrollEvent, SharedString, Stateful,
    Window,
};
use turnout_core::domain::session::{Effort, Mode, Pick};
use turnout_core::domain::shorten::shortened;
use turnout_core::domain::steer_menu::{
    in_list, on_row, tip, words, At, Roll, Spot, SteerMenu, Sub, Words, AUTO_MODEL,
};
use turnout_core::infrastructure::engine::provider_name;

use crate::floating::{self, floating, noted};
use crate::icon::{self, Icon};
use crate::steer_label::SteerLabel;
use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{divider, enter, menu, rich, switch, DIVIDER};
use crate::window::{Centre, Workspace};

/// The menu's width, whatever it holds, and the efforts'.
const WIDTH: f32 = 284.0;

/// The width of a provider's models, whose names run long.
const MODELS_WIDTH: f32 = 420.0;

/// A submenu's least width. Where the window leaves less than that beside the menu, it lies over
/// the menu's right part, which leaves the rows' names in sight.
const LEAST_WIDTH: f32 = 230.0;

/// A row's height, at the default text size.
const ROW: f32 = 26.0;

/// The border of a panel, and of a row.
const BORDER: Pixels = px(1.0);

/// What a row keeps free at either end, its border included.
const ROW_PAD: f32 = 8.0;

/// Between the parts of a row.
const ROW_GAP: f32 = 8.0;

/// The height of a mode.
const MODE: f32 = 24.0;

/// How many rows a submenu may always take. A longer one is as tall as the menu beside it.
const SUB_ROWS: f32 = 10.0;

/// What ends a row. In the menu itself every row's end takes the same room, a tick's and a
/// chevron's, so the words before them end in line.
enum End {
    Nothing,
    /// In a submenu: a tick's room, ticked when on.
    Tick(bool),
    /// The submenu's chevron, and a tick before it when on.
    Opens(bool),
    /// A tick when on, where the others have their chevrons.
    Choice(bool),
    Switch(bool),
}

/// Words at the right of a row, and their colour.
type Hint = Option<(SharedString, Rgba)>;

/// One row: an icon, a name, a hint and its end.
fn line(
    id: impl Into<ElementId>,
    lead: Option<AnyElement>,
    name: impl Into<SharedString>,
    hint: Hint,
    end: End,
    t: Type,
) -> Stateful<Div> {
    let slot = |icon: Option<Icon>, color| {
        let icon = icon.map(|icon| icon.view(t.icon(), color));
        div().flex_none().size(t.icon()).children(icon)
    };
    let tick = |on: bool| slot(on.then_some(Icon::Done), Palette::text());
    // The marks are narrower than their squares: moved out by the rest, the last one ends where a
    // switch does.
    let last_tick = |on: bool| tick(on).mr(-t.len(3.0));
    let name = div().whitespace_nowrap().child(name.into());
    let row = div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.len(ROW_GAP))
        .h(row_height(t))
        // The highlight may outline the row; without it the outline is there, unseen.
        .border(BORDER)
        .border_color(gpui::transparent_black())
        .px(t.len(ROW_PAD) - BORDER)
        .rounded(Radius::ROW)
        .text_size(t.body())
        .cursor_pointer()
        .children(lead);
    let row = match hint {
        None => row.child(name.flex_1().min_w_0().overflow_hidden()),
        Some((hint, color)) => row.child(name.flex_none()).child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_right()
                .text_size(t.small())
                .text_color(color)
                .child(hint),
        ),
    };
    let ends = div()
        .flex()
        .flex_none()
        .justify_end()
        .gap(t.len(4.0))
        .w(t.icon() * 2.0 + t.len(4.0));
    match end {
        End::Nothing => row,
        End::Tick(on) => row.child(last_tick(on)),
        End::Opens(on) => {
            let chevron = slot(Some(Icon::ChevronRight), Palette::muted()).mr(-t.len(5.0));
            row.child(ends.child(tick(on)).child(chevron))
        }
        End::Choice(on) => row.child(ends.child(last_tick(on))),
        End::Switch(on) => row.child(ends.child(switch(on, t))),
    }
}

/// The height of a row, of a mode, and what a panel's border and padding take on one side: in
/// whole pixels, so that two panels side by side stay level down to their last pixel.
fn row_height(t: Type) -> Pixels {
    t.len(ROW).round()
}
fn mode_height(t: Type) -> Pixels {
    t.len(MODE).round()
}
fn edge(t: Type) -> Pixels {
    BORDER + t.len(4.0).round()
}

/// A row with the highlight on it: filled, as in Turnout's other menus. The row whose submenu
/// shows is filled as well, so an outline marks a highlight that is anywhere else meanwhile.
fn highlit(row: Stateful<Div>, open: &SteerMenu, at: &At) -> Stateful<Div> {
    let owner = open.sub.as_ref().map(|sub| At::Main(sub.row()));
    let apart = owner.is_some_and(|owner| owner != *at);
    row.bg(Palette::menu_row())
        .when(apart, |d| d.border_color(Palette::menu_row_line()))
}

/// `list`, the rows of `roll` that show in `tall`, with a thin mark in the panel's edge telling
/// how far it's turned when there are more.
fn rolled(list: Div, roll: Roll, tall: Pixels, t: Type) -> Div {
    list.relative()
        .flex()
        .flex_col()
        .flex_none()
        .children(roll.mark().map(|(turned, share)| {
            let mark = (tall * share).max(t.len(20.0)).min(tall);
            div()
                .absolute()
                .top((tall - mark) * turned)
                .right(px(-3.0))
                .w(px(2.0))
                .h(mark)
                .rounded_full()
                .bg(Palette::line_strong())
        }))
}

/// How many whole rows fit in `room`.
fn rows_in(room: Pixels, t: Type) -> usize {
    (room / row_height(t)).max(0.0) as usize
}

/// The height of all in the menu but its rows: the modes with their line, as tall as two rows,
/// and three hairlines. A submenu as tall as the menu has the same above its rows, one of them
/// and a hairline, so both start, and have their rows, at the same height.
fn over_rows(t: Type) -> Pixels {
    edge(t) * 2.0 + row_height(t) * 2.0 + px(DIVIDER) * 3.0
}

/// How far below the top of a provider's models each of `count` rows starts: "Any model", then
/// under a hairline the models.
fn model_tops(count: usize, t: Type) -> impl Iterator<Item = Pixels> {
    (0..count).map(move |i| {
        let line = if i > 0 { px(DIVIDER) } else { px(0.0) };
        edge(t) + row_height(t) * i as f32 + line
    })
}

/// A panel's width: it follows the text size only, since compact spacing makes no word shorter.
fn across(at_default: f32, t: Type) -> Pixels {
    t.icon() * (at_default / 16.0)
}

/// How wide `text` is in letters of `size`, one by one: that is a little more than it takes,
/// never less.
fn wide(text: &str, size: Pixels, window: &Window) -> Pixels {
    let system = window.text_system();
    let face = system.resolve_font(&font(face::SANS));
    text.chars()
        .map(|ch| system.layout_width(face, size, ch))
        .fold(px(0.0), |all, one| all + one)
}

impl Workspace {
    /// The words on the one button.
    pub(crate) fn steer_words(&self) -> Words {
        let session = &self.session;
        words(session.mode, &session.pick, session.effort, provider_name)
    }

    /// The one button: the model and the mode, and the effort when it isn't the model's own.
    pub(crate) fn steer_button(&self, t: Type, cx: &mut Context<Self>) -> Stateful<Div> {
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
        let tail = Icon::ChevronDown.view(t.small(), if amber { color } else { Palette::muted() });
        let open = self.steering().is_some();
        Self::trigger_box("steer", open, t)
            // On the message box the usual fill of an open button is fainter than the pointer's.
            .when(open, |d| d.bg(Palette::hover()))
            .max_w_full()
            .overflow_hidden()
            .text_color(color)
            .child(SteerLabel::new(lead, self.steer_words(), tail, t))
            .child(noted(&self.steer_view.button, px(0.0)))
            .tooltip(crate::tooltip::text_off(
                tip(
                    session.mode,
                    &session.pick,
                    session.effort,
                    session.orchestrate,
                    provider_name,
                ),
                &self.steer_view.button,
            ))
            .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                if e.click_count() > 1 {
                    // One press, whatever the hand does: hammering it can't make the menu flash.
                } else if this.steering().is_some() {
                    this.shut_steer(cx);
                } else if e.is_keyboard() {
                    let on = Spot::Mode(this.session.mode);
                    this.open_steer(|menu| menu.on(on), window, cx);
                } else {
                    this.open_steer(|menu| menu, window, cx);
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
        let width = across(WIDTH, t).min(view.width - floating::MARGIN * 2.0);

        // As many rows as the window has room for over the button; the rest roll.
        let room = button.top() - floating::GAP - floating::MARGIN - over_rows(t);
        let on = match (&open.at, &open.sub) {
            (Some(At::Main(spot)), _) => Some(spot.clone()),
            (_, sub) => sub.as_ref().map(Sub::row),
        };
        let see = on.and_then(|on| open.rows.iter().position(|r| *r == on));
        let shown = self.steer_fit(
            &self.steer_view.rows_roll,
            rows_in(room, t),
            open.rows.len(),
            see,
        );
        let tall = over_rows(t) + row_height(t) * shown as f32;

        let mut over = false;
        let sub = open.sub.as_ref().map(|sub| {
            let left = floating::left_over(button, width, view);
            let names = open
                .rows
                .iter()
                .map(|row| wide(&self.name_of(row), t.body(), window));
            let names = names.fold(px(0.0), Pixels::max);
            let lead = edge(t) + t.len(ROW_PAD + ROW_GAP) + t.icon();
            let most = match sub {
                Sub::Models(_) => MODELS_WIDTH,
                Sub::Efforts => WIDTH,
            };
            let sub_width;
            (sub_width, over) = floating::width_beside(
                (left, left + width),
                left + lead + names + t.len(ROW_GAP),
                across(LEAST_WIDTH, t).min(width),
                across(most, t),
                view,
            );
            // As tall as the menu, or a little taller than a short one if the window allows.
            let least = edge(t) * 2.0 + row_height(t) * SUB_ROWS + px(DIVIDER);
            let room = button.top() - floating::GAP - floating::MARGIN - row_height(t);
            let sized = (sub_width, tall, tall.max(least.min(room)));
            let (panel, tops) = self.steer_sub(open, sub, sized, t, window, cx);
            let (row, menu) = (self.steer_view.row.clone(), self.steer_view.menu.clone());
            floating(
                // One id for all of them: only the first fades in, swapping changes at once.
                enter("steer-sub", div().child(panel), 0.0),
                self.steer_view.sub.clone(),
                move |size, window| {
                    floating::beside(row.get(), menu.get(), size, &tops, window.viewport_size())
                },
            )
        });
        if sub.is_none() {
            self.steer_view.sub.set(gpui::Bounds::default());
        }
        let button = self.steer_view.button.clone();
        let main = self.steer_main(open, t, cx).w(width);
        let main = main.when(sub.is_some() && !over, |d| d.shadow(Vec::new()));
        let both = floating(
            enter("steer-menu", div().child(main), 6.0),
            self.steer_view.menu.clone(),
            move |size, window| floating::above(button.get(), size, window.viewport_size()),
        )
        .then(sub, over);
        Some(deferred(div().absolute().child(both)).with_priority(1))
    }

    /// Fits a list to its room, with row `see` in it when a key went there, and returns how many
    /// of its rows show.
    fn steer_fit(&self, roll: &Cell<Roll>, room: usize, count: usize, see: Option<usize>) -> usize {
        let mut fitted = roll.get();
        let held = self.steer_view.moved.is_some_and(|(_, held)| held);
        let see = see.filter(|_| !self.steer_view.pointed);
        fitted.fit(room, count, see, held);
        roll.set(fitted);
        fitted.shown
    }

    /// A panel of the menu: a click outside both and the button shuts them.
    fn steer_panel(&self, id: &'static str, t: Type, cx: &mut Context<Self>) -> Stateful<Div> {
        menu(t)
            .p(edge(t) - BORDER)
            .id(id)
            .occlude()
            .on_mouse_down_out(cx.listener(|this, e: &MouseDownEvent, _, cx| {
                let view = &this.steer_view;
                let inside = [&view.menu, &view.sub, &view.button]
                    .iter()
                    .any(|m| m.get().contains(&e.position));
                if !inside {
                    this.shut_steer(cx);
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, _| {
                this.steer_between(e.position);
            }))
            .on_hover(cx.listener(|this, over: &bool, window, cx| {
                if !over {
                    this.steer_leave(window, cx);
                }
            }))
    }

    /// `el`, which stands for `at`, following the pointer, clicks and the wheel.
    fn steers(&self, el: Stateful<Div>, at: At, t: Type, cx: &mut Context<Self>) -> Stateful<Div> {
        let (over, wheel) = (at.clone(), at.clone());
        el.on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
            this.steer_point(&over, e.position, cx);
        }))
        .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
            let row = row_height(t);
            this.steer_wheel(&wheel, -(e.delta.pixel_delta(row).y / row), cx);
        }))
        .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
            this.steer_click(&at, e.click_count(), cx);
        }))
    }

    /// The modes, side by side, and a line on what the pointed-at one does (else the one that is
    /// on), in room of its own. The one that is on is filled; the highlight is an outline, so
    /// neither can be taken for the other.
    fn steer_modes(&self, open: &SteerMenu, t: Type, cx: &mut Context<Self>) -> Div {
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
            let (fill, edge, text) = match (on, mode) {
                (false, _) => (Palette::well(), Palette::well(), Palette::text2()),
                (true, Mode::Auto) => (
                    Palette::needs_wash(),
                    Palette::needs_line(),
                    Palette::needs(),
                ),
                (true, _) => (Palette::on(), Palette::on_line(), Palette::text()),
            };
            let segment = div()
                .id(("steer-mode", mode as usize))
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .h(mode_height(t))
                .rounded(Radius::KEY)
                .border_1()
                .bg(fill)
                .border_color(match (open.lit(&spot), on && mode == Mode::Auto) {
                    (false, _) => edge,
                    (true, false) => Palette::faint(),
                    (true, true) => Palette::needs(),
                })
                .text_size(t.body())
                .text_color(text)
                .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                .whitespace_nowrap()
                .cursor_pointer()
                .child(mode.label());
            bar = bar.child(self.steers(segment, At::Main(spot), t, cx));
        }
        let told = open.told.unwrap_or(self.session.mode);
        div().flex().flex_none().flex_col().child(bar).child(
            div()
                .flex()
                .items_center()
                // With the modes, as tall as two rows.
                .h(row_height(t) * 2.0 - mode_height(t) - px(4.0))
                .px(t.len(ROW_PAD))
                .text_size(t.small())
                .text_color(Palette::muted())
                .child(div().min_w_0().truncate().child(told.meaning())),
        )
    }

    /// The menu itself.
    fn steer_main(&self, open: &SteerMenu, t: Type, cx: &mut Context<Self>) -> Stateful<Div> {
        let roll = self.steer_view.rows_roll.get();
        // The room of both hairlines, also when the rows they go with don't show, so the menu
        // is as tall wherever its list is.
        let tall = row_height(t) * roll.shown as f32;
        let mut list = div().h(tall + px(DIVIDER) * 2.0);
        for spot in open.rows.iter().skip(roll.top).take(roll.shown) {
            if matches!(spot, Spot::Effort | Spot::Attach) {
                list = list.child(divider());
            }
            let (leads, at) = (open.leads_to(spot), At::Main(spot.clone()));
            let row = self
                .steer_row(spot, t)
                .when(leads, |d| {
                    d.bg(Palette::menu_row())
                        .child(noted(&self.steer_view.row, BORDER))
                })
                .when(open.lit(spot), |d| highlit(d, open, &at));
            list = list.child(self.steers(row, at, t, cx));
        }
        self.steer_panel("steer-panel", t, cx)
            .child(self.steer_modes(open, t, cx))
            .child(divider())
            .child(rolled(list, roll, tall, t))
    }

    /// What the row for `spot` is called.
    fn name_of(&self, spot: &Spot) -> SharedString {
        match spot {
            Spot::AutoModel => AUTO_MODEL.into(),
            Spot::Provider(id) => {
                let known = self.providers.iter().find(|p| p.id == *id);
                known
                    .map_or_else(|| provider_name(id), |p| p.name.clone())
                    .into()
            }
            Spot::Effort => "Effort".into(),
            Spot::Helpers => "Use helpers".into(),
            Spot::Attach => "Attach files".into(),
            // The modes aren't rows: they have their own line at the top.
            Spot::Mode(mode) => mode.label().into(),
        }
    }

    /// The row for `spot`.
    fn steer_row(&self, spot: &Spot, t: Type) -> Stateful<Div> {
        let name = self.name_of(spot);
        let lead = |icon: Icon| Some(icon.view(t.icon(), Palette::text2()).into_any_element());
        // What a row does is quieter than what is on in it.
        let does = |hint: &'static str| Some((hint.into(), Palette::muted()));
        let value = |value: &str| Some((value.to_owned().into(), Palette::text2()));
        match spot {
            Spot::AutoModel => {
                let end = End::Choice(self.session.pick == Pick::Auto);
                let hint = does("Best for each turn");
                line("steer-auto", lead(Icon::Auto), name, hint, end, t)
            }
            Spot::Provider(id) => {
                let on = self.picked_provider() == Some(id);
                let ready = self.providers.iter().any(|p| p.id == *id && p.ready);
                let hint = match &self.session.pick {
                    // The reason is in the submenu, which has room for it.
                    _ if !ready => does("Not ready"),
                    Pick::Model { model, .. } if on => value(on_row(id, model)),
                    _ if on => value("Any model"),
                    _ => None,
                };
                let (mark, text) = if ready {
                    (Palette::text2(), Palette::text())
                } else {
                    (Palette::faint(), Palette::muted())
                };
                let mark = icon::provider(id, t.icon(), mark).into_any_element();
                let row_id = SharedString::from(format!("steer-provider-{id}"));
                line(row_id, Some(mark), name, hint, End::Opens(on), t).text_color(text)
            }
            Spot::Effort => {
                let hint = value(self.session.effort.label());
                let end = End::Opens(false);
                line("steer-effort", lead(Icon::Effort), name, hint, end, t)
            }
            Spot::Helpers => {
                let hint = does("Split big work");
                let end = End::Switch(self.session.orchestrate);
                line("steer-helpers", lead(Icon::Orchestrate), name, hint, end, t)
            }
            Spot::Attach | Spot::Mode(_) => {
                let end = End::Nothing;
                line("steer-attach", lead(Icon::Plus), name, None, end, t)
            }
        }
    }

    /// The submenu that shows, a provider's models or the efforts, and how far below its top its
    /// rows start. `sized` is its width, the menu's height, and the most it may have itself.
    fn steer_sub(
        &self,
        open: &SteerMenu,
        sub: &Sub,
        sized: (Pixels, Pixels, Pixels),
        t: Type,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, Vec<Pixels>) {
        let (width, tall, most) = sized;
        let (count, on) = self.listed_in(sub);
        let row = |i: usize, name: SharedString, hint: Option<&'static str>, cx: &mut _| {
            let end = match hint {
                // The hints of a list end in line, ticked or not.
                Some(_) => End::Tick(on == Some(i)),
                // A name has all the room there is.
                None if on == Some(i) => End::Tick(true),
                None => End::Nothing,
            };
            let hint = hint.map(|hint| (hint.into(), Palette::muted()));
            let row = line(("steer-sub-row", i), None, name, hint, end, t)
                .when(open.at == Some(At::Sub(i)), |d| {
                    highlit(d, open, &At::Sub(i))
                });
            self.steers(row, At::Sub(i), t, cx)
        };
        let id = match sub {
            Sub::Efforts => {
                let efforts = (0..).zip(Effort::ALL);
                let rows: Vec<_> = efforts
                    .map(|(i, e)| row(i, e.label().into(), Some(e.meaning()), cx))
                    .collect();
                let tops = (0..count).map(|i| edge(t) + row_height(t) * i as f32);
                let panel = self.steer_panel("steer-sub-panel", t, cx);
                return (panel.w(width).children(rows), tops.collect());
            }
            Sub::Models(id) => id,
        };
        // Why the provider can't run yet, under its models.
        let why = self
            .providers
            .iter()
            .find(|p| p.id == *id && !p.ready && !p.detail.is_empty())
            .map(|p| format!("Not ready: {}", p.detail));
        let free = width - (edge(t) + t.len(ROW_PAD)) * 2.0;
        let line = t.len(18.0).round();
        let under = why.as_ref().map_or(px(0.0), |why| {
            let lines = if wide(why, t.small(), window) <= free {
                1.0
            } else {
                2.0
            };
            px(DIVIDER) + t.len(4.0).round() * 2.0 + line * lines
        });
        let see = match open.at {
            Some(At::Sub(at)) => at.checked_sub(1),
            _ => None,
        };
        let roll = &self.steer_view.models_roll;
        let around = edge(t) * 2.0 + row_height(t) + px(DIVIDER) + under;
        let shown = self.steer_fit(roll, rows_in(most - around, t), count - 1, see);
        let roll = roll.get();
        let names: Vec<&str> = self.models_of(id).map(|m| in_list(id, m)).collect();
        let ticked = free - t.icon() - t.len(ROW_GAP);
        let names = shortened(&names, |i, text| {
            wide(text, t.body(), window) <= if on == Some(i + 1) { ticked } else { free }
        });
        // Where less than a row is missing, it's as tall as the menu. The rows stay level with
        // the menu's: as much of the next one as fits shows that the list goes on.
        let rows = row_height(t) * shown as f32;
        let short = Some(tall - around - rows);
        let short = short.filter(|short| *short > px(0.0) && *short < row_height(t));
        let rows = rows + short.unwrap_or_default();
        let models: Vec<_> = (1..)
            .zip(names)
            .skip(roll.top)
            .take(shown + usize::from(short.is_some() && roll.goes_on()))
            .map(|(i, name)| row(i, name.into(), None, cx))
            .collect();
        // The mark is beside what is cut off here, not in it.
        let list = div().flex().flex_col().h(rows).overflow_hidden();
        let list = rolled(div().child(list.children(models)), roll, rows, t);
        let any = row(0, "Any model".into(), Some("Kael picks"), cx);
        let panel = self
            .steer_panel("steer-sub-panel", t, cx)
            .w(width)
            .child(any)
            .when(count > 1, |d| d.child(divider()).child(list))
            .children(why.map(|why| {
                div().flex_none().child(divider()).child(
                    div()
                        .px(t.len(ROW_PAD))
                        .py(t.len(4.0).round())
                        .text_size(t.small())
                        .line_height(line)
                        .text_color(Palette::muted())
                        .line_clamp(2)
                        .child(rich(&why)),
                )
            }));
        (panel, model_tops(shown + 1, t).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::TextSize;
    use gpui::{point, size, Bounds};

    /// Every row that opens a submenu, at every text size: a row of the submenu is at the same
    /// height to the pixel, and one as tall as the menu starts and ends with it.
    #[test]
    fn a_submenu_has_its_rows_level_with_the_menus() {
        let window = size(px(1280.0), px(820.0));
        for (text, compact) in TextSize::ALL
            .into_iter()
            .flat_map(|s| [(s, false), (s, true)])
        {
            let t = Type {
                size: text,
                compact,
                ..Type::default()
            };
            let (rows, tall) = (8, over_rows(t) + row_height(t) * 8.0);
            let menu = Bounds {
                origin: point(px(305.0), px(756.0) - tall),
                size: size(across(WIDTH, t), tall),
            };
            for at in 1..rows - 2 {
                // The last of them is Effort, under a hairline.
                let line = if at == rows - 3 { DIVIDER } else { 0.0 };
                let over = edge(t) + row_height(t) * (2 + at) as f32 + px(DIVIDER + line);
                // As GPUI tells it: within the row's border.
                let inside = Bounds {
                    origin: menu.origin + point(edge(t) + BORDER, over + BORDER),
                    size: size(px(200.0), row_height(t) - BORDER * 2.0),
                };
                let row = inside.dilate(BORDER);
                assert_eq!(row.top(), menu.top() + over);
                for models in 1..=rows + 1 {
                    let tops: Vec<Pixels> = model_tops(models + 1, t).collect();
                    let last = tops.last().copied().unwrap_or_default();
                    let full = models == rows + 1;
                    let sub = if full {
                        tall
                    } else {
                        last + row_height(t) + edge(t)
                    };
                    let sub = size(px(380.0), sub);
                    let y = floating::beside(row, menu, sub, &tops, window).y;
                    let off = tops
                        .iter()
                        .map(|top| f32::from(y + *top - row.top()).abs())
                        .fold(f32::MAX, f32::min);
                    assert!(off < 0.01, "{text:?} {compact} {at} {models}: {off}");
                    assert!(y + sub.height <= menu.bottom() + px(0.5));
                    if full && line == 0.0 {
                        assert!(f32::from(y - menu.top()).abs() < 0.01, "{y} {menu:?}");
                    }
                }
            }
        }
    }
}
