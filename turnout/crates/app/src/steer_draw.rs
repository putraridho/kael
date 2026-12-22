//! Draws the message box's one button, its menu and the submenu beside it (see
//! [`crate::steer_menu`]), and places them (see [`crate::floating`]).

use std::cell::Cell;

use gpui::{
    deferred, div, prelude::*, px, AnyElement, ClickEvent, Context, Div, ElementId, FontWeight,
    MouseDownEvent, MouseMoveEvent, Pixels, Rgba, ScrollEvent, SharedString, Stateful, Window,
};
use turnout_core::domain::session::{Effort, Mode, Pick};
use turnout_core::domain::steer_menu::{
    in_list, on_row, tip, words, At, Roll, Spot, SteerMenu, Sub, Words, AUTO_MODEL,
};
use turnout_core::infrastructure::engine::provider_name;

use crate::floating::{self, floating, noted};
use crate::icon::{self, Icon};
use crate::steer_label::SteerLabel;
use crate::theme::{Palette, Radius, Type};
use crate::ui::{divider, enter, menu, rich, switch, DIVIDER};
use crate::window::{Centre, Workspace};

/// The menu's width, whatever it holds, and the efforts'.
const WIDTH: f32 = 284.0;

/// The width of a provider's models, whose names run long.
const MODELS_WIDTH: f32 = 340.0;

/// A submenu's least width. Where the window leaves less than that beside the menu, it lies over
/// the menu's right part, which leaves the rows' names in sight.
const LEAST_WIDTH: f32 = 230.0;

/// A row's height.
const ROW: f32 = 26.0;

/// The height of a mode, and of the line on what it does.
const MODE: f32 = 24.0;

/// How many rows a submenu may always take. A longer one is as tall as the menu beside it.
const SUB_ROWS: f32 = 10.0;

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
    let slot = || div().flex_none().size(t.icon());
    let tick = |on: bool| slot().when(on, |d| d.child(Icon::Done.view(t.icon(), Palette::text())));
    let name = div().whitespace_nowrap().child(name.into());
    let row = div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.len(8.0))
        .h(t.len(ROW))
        // The highlight outlines the row; without it the outline is there, unseen.
        .border_1()
        .border_color(gpui::transparent_black())
        .px(t.len(8.0) - px(1.0))
        .rounded(Radius::ROW)
        .text_size(t.body())
        .cursor_pointer()
        .children(lead);
    let row = match hint {
        // Long model names often differ only at their ends, so they lose their middles.
        None => row.child(
            name.flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis_middle(),
        ),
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
        End::Tick(on) => row.child(tick(on)),
        // The chevron is thin within its square: moved out, it ends in line with a switch.
        End::Choice { on, opens } => row.child(ends.child(tick(on)).child(
            slot().mr(-t.len(4.0)).when(opens, |d| {
                d.child(Icon::ChevronRight.view(t.icon(), Palette::muted()))
            }),
        )),
        End::Switch(on) => row.child(ends.child(switch(on, t))),
    }
}

/// A row with the highlight on it.
fn highlit(row: Stateful<Div>) -> Stateful<Div> {
    row.bg(Palette::menu_row())
        .border_color(Palette::menu_row_line())
}

/// `list`, the rows of `roll` that show, with a thin mark at its right telling how far it's
/// turned when there are more.
fn rolled(list: Div, roll: Roll, t: Type) -> Div {
    let tall = t.len(ROW) * roll.shown as f32;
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
                .w(px(3.0))
                .h(mark)
                .rounded_full()
                .bg(Palette::line_strong())
        }))
}

/// How many whole rows fit in `room`.
fn rows_in(room: Pixels, t: Type) -> usize {
    (room / t.len(ROW)).max(0.0) as usize
}

/// The height of a panel's border and padding.
fn frame(t: Type) -> Pixels {
    px(2.0) + t.len(8.0)
}

/// The height of all in the menu but its rows: the modes with their line, and three hairlines.
fn over_rows(t: Type) -> Pixels {
    frame(t) + t.len(MODE) * 2.0 + px(4.0) + px(DIVIDER) * 3.0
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
        Self::trigger_box("steer", self.steering().is_some(), t)
            .max_w_full()
            .overflow_hidden()
            .text_color(color)
            .child(SteerLabel::new(lead, self.steer_words(), tail, t))
            .child(noted(&self.steer_view.button))
            .tooltip(crate::tooltip::text(tip(
                session.mode,
                &session.pick,
                session.effort,
                session.orchestrate,
                provider_name,
            )))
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
        let width = t.len(WIDTH).min(view.width - floating::MARGIN * 2.0);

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
        let tall = over_rows(t) + t.len(ROW) * shown as f32;
        let main = {
            let button = self.steer_view.button.clone();
            let main = self.steer_main(open, t, cx).w(width);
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
            let most = tall
                .max(frame(t) + t.len(ROW * SUB_ROWS))
                .min(view.height - floating::MARGIN * 2.0);
            let panel = self.steer_sub(open, sub, most, t, cx).w(width);
            let (row, menu) = (self.steer_view.row.clone(), self.steer_view.menu.clone());
            floating(
                // One id for all of them: only the first fades in, swapping changes at once.
                enter("steer-sub", div().child(panel), 0.0),
                self.steer_view.sub.clone(),
                move |size, window| {
                    let inset = frame(t) / 2.0;
                    floating::beside(row.get(), menu.get(), size, inset, window.viewport_size())
                },
            )
        });
        if sub.is_none() {
            self.steer_view.sub.set(gpui::Bounds::default());
        }
        Some(deferred(div().absolute().child(main).children(sub)).with_priority(1))
    }

    /// Fits a list to its room, and returns how many of its rows show.
    fn steer_fit(&self, roll: &Cell<Roll>, room: usize, count: usize, see: Option<usize>) -> usize {
        let mut fitted = roll.get();
        let held = self.steer_view.moved.is_some_and(|(_, held)| held);
        fitted.fit(room, count, see, held);
        roll.set(fitted);
        fitted.shown
    }

    /// A panel of the menu: a click outside both and the button shuts them.
    fn steer_panel(&self, id: &'static str, t: Type, cx: &mut Context<Self>) -> Stateful<Div> {
        menu(t)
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
            let row = t.len(ROW);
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
                .h(t.len(MODE))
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
                .h(t.len(MODE))
                .px(t.len(8.0))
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
        let mut list = div().h(t.len(ROW) * roll.shown as f32 + px(DIVIDER) * 2.0);
        for spot in open.rows.iter().skip(roll.top).take(roll.shown) {
            if matches!(spot, Spot::Effort | Spot::Attach) {
                list = list.child(divider());
            }
            let leads = open.leads_to(spot);
            let row = self
                .steer_row(spot, t)
                .when(leads, |d| {
                    d.bg(Palette::menu_row()).child(noted(&self.steer_view.row))
                })
                .when(open.lit(spot), highlit);
            list = list.child(self.steers(row, At::Main(spot.clone()), t, cx));
        }
        self.steer_panel("steer-panel", t, cx)
            .child(self.steer_modes(open, t, cx))
            .child(divider())
            .child(rolled(list, roll, t))
    }

    /// The row for `spot`.
    fn steer_row(&self, spot: &Spot, t: Type) -> Stateful<Div> {
        let lead = |icon: Icon| Some(icon.view(t.icon(), Palette::text2()).into_any_element());
        // What a row does is quieter than what is on in it.
        let does = |hint: &'static str| Some((hint.into(), Palette::muted()));
        let value = |value: &str| Some((value.to_owned().into(), Palette::text2()));
        let choice = |on, opens| End::Choice { on, opens };
        match spot {
            Spot::AutoModel => {
                let (hint, end) = (
                    does("Best for each turn"),
                    choice(self.session.pick == Pick::Auto, false),
                );
                line("steer-auto", lead(Icon::Auto), AUTO_MODEL, hint, end, t)
            }
            Spot::Provider(id) => {
                let on = self.picked_provider() == Some(id);
                let known = self.providers.iter().find(|p| p.id == *id);
                let ready = known.is_some_and(|p| p.ready);
                let name = known.map_or_else(|| provider_name(id), |p| p.name.clone());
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
                line(row_id, Some(mark), name, hint, choice(on, true), t).text_color(text)
            }
            Spot::Effort => {
                let (hint, end) = (value(self.session.effort.label()), choice(false, true));
                line("steer-effort", lead(Icon::Effort), "Effort", hint, end, t)
            }
            Spot::Helpers => {
                let (icon, end) = (
                    lead(Icon::Orchestrate),
                    End::Switch(self.session.orchestrate),
                );
                let hint = does("Split big work");
                line("steer-helpers", icon, "Use helpers", hint, end, t)
            }
            // The modes aren't rows: they have their own line at the top.
            Spot::Attach | Spot::Mode(_) => {
                let icon = lead(Icon::Plus);
                line("steer-attach", icon, "Attach files", None, End::Nothing, t)
            }
        }
    }

    /// The submenu that shows, no taller than `most`: a provider's models, or the efforts.
    fn steer_sub(
        &self,
        open: &SteerMenu,
        sub: &Sub,
        most: Pixels,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (count, on) = self.listed_in(sub);
        let mut row = |i: usize, name: &str, hint: Option<&'static str>| {
            let hint = hint.map(|hint| (hint.into(), Palette::muted()));
            let end = End::Tick(on == Some(i));
            let row = line(("steer-sub-row", i), None, name.to_owned(), hint, end, t)
                .when(open.at == Some(At::Sub(i)), highlit);
            self.steers(row, At::Sub(i), t, cx)
        };
        let rows: Vec<_> = match sub {
            Sub::Efforts => (0..)
                .zip(Effort::ALL)
                .map(|(i, e)| row(i, e.label(), Some(e.meaning())))
                .collect(),
            Sub::Models(id) => {
                // Why the provider can't run yet, under its models.
                let why = self
                    .providers
                    .iter()
                    .find(|p| p.id == *id && !p.ready && !p.detail.is_empty())
                    .map(|p| format!("Not ready: {}", p.detail));
                let under = why
                    .as_ref()
                    .map_or(px(0.0), |_| px(DIVIDER) + t.len(8.0) + t.small() * 3.0);
                let see = match open.at {
                    Some(At::Sub(at)) => at.checked_sub(1),
                    _ => None,
                };
                let roll = &self.steer_view.models_roll;
                let room = rows_in(most - frame(t) - t.len(ROW) - under, t);
                self.steer_fit(roll, room, count - 1, see);
                let roll = roll.get();
                let any = row(0, "Any model", Some("Kael picks"));
                let shown = (1..)
                    .zip(self.models_of(id))
                    .skip(roll.top)
                    .take(roll.shown)
                    .map(|(i, model)| row(i, in_list(id, model), None));
                let list = rolled(div().children(shown), roll, t).when(roll.top > 0, |d| {
                    // What rolled away went under "Any model", which stays.
                    d.border_t_1().border_color(Palette::line()).mt(px(-1.0))
                });
                return self
                    .steer_panel("steer-sub-panel", t, cx)
                    .child(any)
                    .child(list)
                    .children(why.map(|why| {
                        div().flex_none().child(divider()).child(
                            div()
                                .px(t.len(8.0))
                                .py(t.len(4.0))
                                .text_size(t.small())
                                .text_color(Palette::muted())
                                .line_clamp(2)
                                .child(rich(&why)),
                        )
                    }));
            }
        };
        self.steer_panel("steer-sub-panel", t, cx).children(rows)
    }
}
