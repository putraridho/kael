//! The plan beside the chat, in a card over the message box: each step with where it stands. The
//! AI changes it as it works; the person ticks, rewrites, moves, adds and takes out steps in
//! place, also while a turn runs, and starts the build from it.

use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    KeyDownEvent, Pixels, Point, SharedString, Stateful, Subscription, Window,
};
use turnout_core::application::Command;
use turnout_core::domain::asks::click_counts;
use turnout_core::domain::plan::{Mark, Plan, PlanChange, PlanStep, StepState};
use turnout_core::domain::session::{Mode, Submitted};
use turnout_core::infrastructure::engine::{now_ms, provider_name, BUILD_PLAN};

use crate::icon::Icon;
use crate::input::{FieldEvent, Height, TextArea};
use crate::theme::{Palette, Radius, Type};
use crate::ui::{icon_button, Button, Kind};
use crate::window::{Centre, Workspace};

/// The height of a step of one line.
const ROW: f32 = 34.0;

/// The most rows' worth of steps in view before they scroll, in a window with room for them.
const ROWS: f32 = 8.0;

/// How high the plan's card is with its steps folded away, its edges with it.
const HEAD: f32 = 46.0;

/// What the window needs besides the cards over the message box.
pub(crate) const REST: f32 = 420.0;

/// A step being written in its place.
pub(crate) struct PlanEdit {
    /// The step it rewrites; `None` for a new one at the end.
    step: Option<u32>,
    /// What it said before; empty for a new one.
    was: String,
    field: Entity<TextArea>,
    _events: Subscription,
}

/// What the pointer's presses on the steps are judged by: the rows move under it.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Presses {
    /// When the AI's change last moved the rows.
    pub moved_ms: u64,
    /// When the person last changed the plan: what moves right after that was moved by them.
    pub own_ms: u64,
    /// The step moved last.
    last_move: Option<Moved>,
}

#[derive(Debug, Clone, Copy)]
struct Moved {
    step: u32,
    up: bool,
    /// Where the pointer was, and when.
    at: Point<Pixels>,
    ms: u64,
}

/// How long after the person's change the plan's answer to it counts as theirs.
const OWN_MS: u64 = 400;

/// How long after a move the next press in the same place goes on with the same step.
const MOVE_AGAIN_MS: u64 = 2_000;

/// What the height of a step's row and its place depend on.
fn layout(plan: &Plan) -> Vec<(u32, &str, Option<&str>)> {
    let removed = plan.removed.iter().map(|text| (0, text.as_str(), None));
    plan.steps.iter().map(|s| (s.id, s.text.as_str(), s.note.as_deref())).chain(removed).collect()
}

/// Whether the steps show, as the person last had it: a plan with work left shows them until
/// they fold it, a finished one folds until they open it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Folded {
    pub while_open: bool,
    pub shown_finished: bool,
}

impl Folded {
    fn shows(self, finished: bool) -> bool {
        if finished { self.shown_finished } else { !self.while_open }
    }

    fn flip(&mut self, finished: bool) {
        let side = if finished { &mut self.shown_finished } else { &mut self.while_open };
        *side = !*side;
    }
}

/// How high the steps may get in a window `height` high: they leave the conversation, or the
/// card that waits on the person, most of a low one, and `beside` to the card under theirs.
fn most_height(height: Pixels, asking: bool, beside: Pixels, t: Type) -> Pixels {
    let rows = (height - t.len(REST) - beside) / t.len(ROW);
    let most = if asking { 3.0 } else { ROWS };
    t.len(ROW) * rows.clamp(2.0, most)
}

impl Workspace {
    /// The plan's card, when the chat has a plan.
    pub(crate) fn plan_card(&self, t: Type, cx: &mut Context<Self>) -> Option<Div> {
        let plan = &self.session.plan;
        if plan.is_empty() && self.plan_edit.is_none() {
            return None;
        }
        let shows = self.plan_shows();
        let mut card = div()
            .flex()
            .flex_col()
            // Its steps give way before the message box does; its head stays, and the step
            // being written.
            .min_h(self.plan_least(t) - t.len(8.0))
            .mb(t.len(8.0))
            .rounded(Radius::CARD)
            .overflow_hidden()
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::surface())
            .child(self.plan_head(plan, shows, t, cx));
        if shows {
            card = card.child(self.plan_steps(plan, t, cx));
        }
        Some(card)
    }

    /// The least height of the plan's card, with the space under it; none without one.
    pub(crate) fn plan_least(&self, t: Type) -> Pixels {
        match self.plan_edit {
            Some(_) => t.len(HEAD + ROW + 8.0),
            None if self.session.plan.is_empty() => gpui::px(0.0),
            None => t.len(HEAD + 8.0),
        }
    }

    /// Whether the plan's steps are in view.
    pub(crate) fn plan_shows(&self) -> bool {
        let plan = &self.session.plan;
        self.plan_edit.is_some() || !plan.is_empty() && self.plan_folded.shows(plan.finished())
    }

    fn plan_head(&self, plan: &Plan, shows: bool, t: Type, cx: &mut Context<Self>) -> Div {
        let title = if plan.title.is_empty() { "Plan".to_owned() } else { plan.title.clone() };
        // Folded, it still says which step it is at.
        let at = plan.current().filter(|_| !shows).and_then(|at| plan.steps.get(at));
        let tally = match at {
            Some(step) => format!("{} · {}", plan.tally(), step.text),
            None => plan.tally(),
        };
        let fold = div()
            .id("plan-head")
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(t.len(10.0))
            .h_full()
            .cursor_pointer()
            .child(Icon::Plan.view(t.icon(), Palette::text2()))
            .child(
                div()
                    .min_w_0()
                    .max_w(gpui::relative(0.5))
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(tally),
            )
            .on_click(cx.listener(|this, _, window, cx| this.fold_plan(window, cx)));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(6.0))
            .h(t.len(44.0))
            .pl(t.len(14.0))
            .pr(t.len(8.0))
            .child(fold)
            .children(self.build_button(plan, t, cx))
            .child(
                icon_button("plan-add", Icon::Plus, false, t)
                    .tooltip(crate::tooltip::text("Add a step"))
                    .on_click(cx.listener(|this, _, window, cx| this.write_step(None, window, cx))),
            )
            .child(
                icon_button("plan-fold", if shows { Icon::ChevronDown } else { Icon::ChevronUp }, false, t)
                    .tooltip(crate::tooltip::text(if shows { "Hide the steps" } else { "Show the steps" }))
                    .on_click(cx.listener(|this, _, window, cx| this.fold_plan(window, cx))),
            )
    }

    /// The mode a build runs in, as far as the project allows it.
    fn mode_to_build(&self) -> Mode {
        self.session.held(self.session.modes.to_build(self.session.mode))
    }

    /// What starts the build, while a step is left and nothing runs.
    fn build_button(&self, plan: &Plan, t: Type, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if plan.finished() || self.session.must_wait() {
            return None;
        }
        let planning = self.session.mode == Mode::Plan;
        let mode = self.mode_to_build();
        let (label, tip) = match (plan.begun(), planning) {
            (false, true) => ("Start building", format!("Leaves Plan and builds the steps in {}", mode.label())),
            (false, false) => ("Start building", format!("Builds the steps in {}", mode.label())),
            (true, true) => ("Go on building", format!("Leaves Plan and builds what is left in {}", mode.label())),
            (true, false) => ("Go on building", format!("Builds what is left in {}", mode.label())),
        };
        // A project can allow no more than Plan, where nothing can be built.
        if mode == Mode::Plan {
            let why = self.session.limit.as_ref().map(|l| l.why()).unwrap_or_default();
            return Some(Button::new("plan-build", label).kind(Kind::Secondary).disabled(true).tooltip(why).render(t));
        }
        let kind = if planning { Kind::Primary } else { Kind::Secondary };
        let button = Button::new("plan-build", label).kind(kind).tooltip(tip).render(t);
        Some(button.on_click(cx.listener(|this, _, window, cx| this.build_plan(window, cx))))
    }

    fn plan_steps(&self, plan: &Plan, t: Type, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut rows = div()
            .id("plan-steps")
            .flex()
            .flex_col()
            .min_h_0()
            .max_h(most_height(self.window_height, self.asking(), self.workers_height(t), t))
            .overflow_y_scroll()
            .track_scroll(&self.plan_scroll)
            .border_t_1()
            .border_color(Palette::line())
            .py(t.len(4.0));
        let writing = self.plan_edit.as_ref();
        for (at, step) in plan.steps.iter().enumerate() {
            let field = writing.filter(|w| w.step == Some(step.id)).map(|w| &w.field);
            rows = rows.child(self.plan_row(at, step, plan.steps.len(), field, t, cx));
        }
        if let Some(new) = writing.filter(|w| w.step.is_none()) {
            let row = plain_row(t).child(place(plan.steps.len(), t)).child(mark(StepState::Todo, t));
            rows = rows.child(row.child(writes(&new.field, t)));
        }
        for text in &plan.removed {
            rows = rows.child(
                plain_row(t)
                    .text_color(Palette::muted())
                    // As far in as the steps' words.
                    .child(div().flex_none().w(t.len(46.0)))
                    .child(div().flex_1().min_w_0().line_through().child(text.clone()))
                    .child(tag("Removed", Palette::muted(), t)),
            );
        }
        rows
    }

    fn plan_row(
        &self,
        at: usize,
        step: &PlanStep,
        of: usize,
        field: Option<&Entity<TextArea>>,
        t: Type,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, n) = (step.id, step.id as usize);
        let group = SharedString::from(format!("plan-row-{id}"));
        let pressed = step.pressed();
        let tick = div()
            .id(("plan-tick", n))
            .rounded(Radius::KEY)
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(crate::ui::focus_ring)
            .hover(|s| s.bg(Palette::hover()))
            .child(mark(step.state, t))
            .on_click(cx.listener(changes(PlanChange::Set { id, state: pressed })));
        let row = plain_row(t).group(group.clone()).hover(|s| s.bg(Palette::raised()));
        let row = row.child(place(at, t)).child(tick);
        if let Some(field) = field {
            return row.child(writes(field, t)).into_any_element();
        }
        let button = |name: &'static str, icon, tip: &'static str| {
            icon_button((name, n), icon, false, t)
                .size(t.len(24.0))
                .tooltip(crate::tooltip::text(tip))
        };
        // Over the row's end rather than beside the words, so a row reads the same with the
        // pointer on it.
        let buttons = div()
            .absolute()
            .right(t.len(8.0))
            .top(t.len((ROW - 26.0) / 2.0))
            .flex()
            .rounded(Radius::ROW)
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::raised())
            .invisible()
            .group_hover(group, |s| s.visible())
            .when(at > 0, |d| {
                d.child(
                    button("plan-up", Icon::ChevronUp, "Move up")
                        .on_click(cx.listener(changes(PlanChange::Move { id, up: true }))),
                )
            })
            .when(at + 1 < of, |d| {
                d.child(
                    button("plan-down", Icon::ChevronDown, "Move down")
                        .on_click(cx.listener(changes(PlanChange::Move { id, up: false }))),
                )
            })
            .child(
                button("plan-edit", Icon::Edit, "Rewrite this step").on_click(cx.listener(
                    move |this, e: &ClickEvent, window, cx| {
                        if this.press_counts(e) {
                            this.write_step(Some(id), window, cx);
                        }
                    },
                )),
            )
            .child(
                button("plan-remove", Icon::Close, "Take this step out")
                    .on_click(cx.listener(changes(PlanChange::Remove(id)))),
            );
        let over = matches!(step.state, StepState::Done | StepState::Skipped);
        let color = if over { Palette::muted() } else { Palette::text() };
        let words = div()
            .id(("plan-text", n))
            // The line the field has under it, so nothing moves when one opens.
            .border_b_1()
            .border_color(gpui::transparent_black())
            .cursor_text()
            .tab_index(0)
            .focus_visible(crate::ui::focus_ring)
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                this.step_key(id, e, window, cx);
            }))
            .text_color(color)
            .when(step.state == StepState::Skipped, |d| d.line_through())
            .when(step.state == StepState::Doing, |d| d.font_weight(FontWeight::MEDIUM))
            .child(step.text.clone())
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if this.press_counts(e) {
                    this.write_step(Some(id), window, cx);
                }
            }));
        row.relative()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(words)
                    .children(self.plan_note(step, t)),
            )
            .children(step.mark.map(|m| match m {
                Mark::New => tag("New", Palette::added(), t),
                Mark::Changed => tag("Changed", Palette::text2(), t),
            }))
            .child(buttons)
            .into_any_element()
    }

    /// The line under a step: why it failed or was skipped, or who has it.
    fn plan_note(&self, step: &PlanStep, t: Type) -> Option<Div> {
        let (color, words) = match (step.state, &step.note, &step.worker) {
            (StepState::Failed, note, _) => (
                Palette::failed(),
                note.as_ref().map_or("Failed".to_owned(), |why| format!("Failed: {why}")),
            ),
            (StepState::Skipped, note, _) => (
                Palette::muted(),
                note.as_ref().map_or("Skipped".to_owned(), |why| format!("Skipped: {why}")),
            ),
            (_, _, Some(worker)) => {
                let known = self.session.workers.iter().find(|w| w.id == worker.id);
                let who = known.map_or("A worker".to_owned(), |w| provider_name(&w.provider));
                let how = if worker.ended {
                    "finished; its work isn't merged yet"
                } else {
                    "is on it"
                };
                (Palette::muted(), format!("{who} {how}"))
            }
            (_, Some(note), _) => (Palette::muted(), note.clone()),
            _ => return None,
        };
        Some(div().text_size(t.small()).text_color(color).child(words))
    }

    fn fold_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_step(true, false, window, cx);
        self.plan_folded.flip(self.session.plan.finished());
        self.plan_seen = None;
        cx.notify();
    }

    /// Takes in the plan as it is now. What is being written stays: a step the AI took out
    /// meanwhile becomes a new one.
    pub(crate) fn take_plan(&mut self, plan: Plan) {
        let old = std::mem::replace(&mut self.session.plan, plan);
        let plan = &self.session.plan;
        if plan.is_empty() {
            self.plan_folded = Folded::default();
        }
        // The field and the pointer are in the chat on screen, which this may not be about.
        if self.chats.taking_in() {
            return;
        }
        let now = now_ms();
        if now.saturating_sub(self.plan_presses.own_ms) > OWN_MS && layout(&old) != layout(plan) {
            self.plan_presses.moved_ms = now;
            self.plan_presses.last_move = None;
        }
        if let Some(edit) = &mut self.plan_edit {
            edit.step = edit.step.filter(|id| plan.step(*id).is_some());
        }
    }

    /// Scrolls to the step at work when that became another one.
    pub(crate) fn follow_plan(&mut self) {
        let plan = &self.session.plan;
        // Not while a step is written: it would go out of view.
        let Some(at) = plan.current().filter(|_| self.plan_edit.is_none()) else { return };
        let id = plan.steps.get(at).map(|s| s.id);
        if self.plan_seen != id {
            self.plan_seen = id;
            self.plan_scroll.scroll_to_item(at);
        }
    }

    /// Whether a press was meant for the row it landed on: not when the AI moved the rows just
    /// before.
    fn press_counts(&self, e: &ClickEvent) -> bool {
        e.is_keyboard() || click_counts(self.plan_presses.moved_ms, now_ms())
    }

    /// A key on a step's words: takes the step out, or moves it with Alt.
    fn step_key(&mut self, id: u32, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &e.keystroke;
        let change = match (keys.key.as_str(), keys.modifiers.alt) {
            ("up", true) => PlanChange::Move { id, up: true },
            ("down", true) => PlanChange::Move { id, up: false },
            ("delete" | "backspace", false) => {
                self.type_message(window, cx);
                PlanChange::Remove(id)
            }
            _ => return,
        };
        cx.stop_propagation();
        self.change_plan(change, cx);
    }

    pub(crate) fn change_plan(&mut self, change: PlanChange, cx: &mut Context<Self>) {
        // The words show at once: the engine may still be starting.
        if let PlanChange::Edit { id, text } = &change {
            if let Some(step) = self.session.plan.steps.iter_mut().find(|s| s.id == *id) {
                step.text.clone_from(text);
            }
        }
        self.plan_presses.own_ms = now_ms();
        self.host.send(Command::Plan(change));
        cx.notify();
    }

    /// Leaves Plan, unless another mode is on, and has the AI build what is left.
    pub(crate) fn build_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_step(true, true, window, cx);
        let plan = &self.session.plan;
        if plan.is_empty() || plan.finished() || self.session.must_wait() {
            return;
        }
        let mode = self.mode_to_build();
        if mode != self.session.mode {
            self.pick_mode(mode, cx);
        }
        if let Submitted::Started(text) = self.session.submit(BUILD_PLAN, Vec::new(), now_ms()) {
            self.unarchive_sent(cx);
            let command = self.start_command(text, Vec::new());
            self.host.send(command);
            self.start_tick(cx);
        }
        self.notice = None;
        self.centre = Centre::Conversation;
        self.land();
        cx.notify();
    }

    /// Turns `step` into a field, or opens one for a new step at the end.
    pub(crate) fn write_step(&mut self, step: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.end_step(true, false, window, cx);
        let text = match step {
            Some(id) => match self.session.plan.step(id) {
                Some(step) => step.text.clone(),
                None => return,
            },
            None => String::new(),
        };
        let field = cx.new(|cx| {
            let mut area = TextArea::new("What is to be done", None, cx);
            let height = Height { min: px(0.0), max_rows: 1 };
            area.set_height(height, cx);
            area.set_single_line(cx);
            area.set_history(false);
            area.set_text(&text, cx);
            area
        });
        let events = cx.subscribe_in(
            &field,
            window,
            |this, _, event: &FieldEvent, window, cx| match event {
                FieldEvent::Submit => this.step_written(window, cx),
                FieldEvent::Escape => this.end_step(false, true, window, cx),
                FieldEvent::Changed | FieldEvent::Files => {}
            },
        );
        window.focus(&field.read(cx).focus_handle(cx), cx);
        let at = step.and_then(|id| self.session.plan.steps.iter().position(|s| s.id == id));
        self.plan_scroll.scroll_to_item(at.unwrap_or(self.session.plan.steps.len()));
        self.plan_edit = Some(PlanEdit { step, was: text, field, _events: events });
        cx.notify();
    }

    /// Enter: keeps what was written. After a new step the next can be written at once; a step
    /// with nothing left in it goes.
    fn step_written(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.plan_edit else { return };
        let empty = edit.field.read(cx).text().trim().is_empty();
        match (edit.step, empty) {
            (Some(id), true) => {
                self.change_plan(PlanChange::Remove(id), cx);
                self.end_step(false, true, window, cx);
            }
            (None, false) => self.write_step(None, window, cx),
            _ => self.end_step(true, true, window, cx),
        }
    }

    /// Shuts the field, keeping what was written when `keep`; one left empty changes nothing.
    /// The keyboard goes to the message box when `to_box`.
    pub(crate) fn end_step(
        &mut self,
        keep: bool,
        to_box: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plan_edit.is_none() {
            return;
        }
        if to_box {
            self.type_message(window, cx);
        }
        self.keep_step(keep, cx);
    }

    /// The same where there is no keyboard to give away: the chat is being left.
    pub(crate) fn keep_step(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Some(edit) = self.plan_edit.take() else { return };
        cx.notify();
        let text = edit.field.read(cx).text().trim().to_owned();
        // Unchanged words of a step the AI took out stay out.
        if !keep || text.is_empty() || text == edit.was {
            return;
        }
        match edit.step {
            Some(id) => self.change_plan(PlanChange::Edit { id, text }, cx),
            None => self.change_plan(PlanChange::Add(text), cx),
        }
    }

    /// The field's keyboard, while a step is being written.
    pub(crate) fn step_field(&self, cx: &App) -> Option<FocusHandle> {
        self.plan_edit.as_ref().map(|e| e.field.read(cx).focus_handle(cx))
    }

    /// The field shuts once the keyboard has left it, keeping what was written; Cmd-K only
    /// borrows it.
    pub(crate) fn keep_plan_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(here) = self.step_field(cx).filter(|_| self.palette.is_none()) else {
            return;
        };
        if window.focused(cx).is_some_and(|f| f != here) {
            self.end_step(true, false, window, cx);
        }
    }
}

/// A press that makes `change`. Pressed again in one place, "Move up" and "Move down" go on with
/// the step they moved, though its neighbour is under the pointer now.
fn changes(
    change: PlanChange,
) -> impl Fn(&mut Workspace, &ClickEvent, &mut Window, &mut Context<Workspace>) {
    move |this, e, _, cx| {
        if !this.press_counts(e) {
            return;
        }
        let mut change = change.clone();
        let last = this.plan_presses.last_move.take();
        if let PlanChange::Move { id, up } = &mut change {
            let (at, ms) = (e.position(), now_ms());
            let again = last.filter(|m| m.up == *up && m.at == at && ms - m.ms.min(ms) < MOVE_AGAIN_MS);
            if let Some(moved) = again.filter(|_| !e.is_keyboard()) {
                *id = moved.step;
            }
            this.plan_presses.last_move = Some(Moved { step: *id, up: *up, at, ms });
        }
        this.change_plan(change, cx);
    }
}

fn plain_row(t: Type) -> Div {
    div()
        .flex()
        .flex_none()
        .items_start()
        .gap(t.len(8.0))
        .min_h(t.len(ROW))
        .px(t.len(14.0))
        .pt(t.len((ROW - 20.0) / 2.0))
        // One less for the line under the words.
        .pb(t.len((ROW - 22.0) / 2.0))
        .line_height(t.len(20.0))
}

/// A step's place in the list, which is what the person calls it by.
fn place(at: usize, t: Type) -> Div {
    div()
        .flex_none()
        .w(t.len(18.0))
        .font_family(crate::theme::face::MONO)
        .text_size(t.mono())
        .text_color(Palette::faint())
        .child(format!("{}", at + 1))
}

/// Where a step stands. Each state has a shape of its own, not only a colour.
fn mark(state: StepState, t: Type) -> Div {
    let ring = |color| {
        div().size(t.len(12.0)).rounded_full().border_1().border_color(color)
    };
    let shape = match state {
        StepState::Todo => ring(Palette::muted()).into_any_element(),
        StepState::Doing => ring(Palette::text())
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(t.len(6.0)).rounded_full().bg(Palette::text()))
            .into_any_element(),
        StepState::Done => Icon::Done.view(t.icon(), Palette::added()).into_any_element(),
        StepState::Failed => Icon::Failed.view(t.icon(), Palette::failed()).into_any_element(),
        StepState::Skipped => Icon::Minus.view(t.icon(), Palette::muted()).into_any_element(),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(t.len(20.0))
        .child(shape)
}

fn writes(field: &Entity<TextArea>, t: Type) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .border_b_1()
        .border_color(Palette::line_strong())
        .text_size(t.body())
        .line_height(t.len(20.0))
        .child(field.clone())
}

fn tag(words: &'static str, color: gpui::Rgba, t: Type) -> Div {
    div().flex_none().text_size(t.small()).text_color(color).child(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_plan_folds_by_itself_and_opens_when_asked() {
        let mut folded = Folded::default();
        assert_eq!((folded.shows(false), folded.shows(true)), (true, false));
        folded.flip(true);
        assert_eq!((folded.shows(false), folded.shows(true)), (true, true));
        folded.flip(false);
        assert!(!folded.shows(false));
    }

    #[test]
    fn the_steps_leave_a_low_window_its_room() {
        let t = Type::default();
        let rows = |height: f32, asking| (most_height(px(height), asking, px(0.0), t) / t.len(ROW)).round();
        assert_eq!((rows(600.0, false), rows(1200.0, false)), (5.0, 8.0));
        assert_eq!((rows(400.0, false), rows(1200.0, true)), (2.0, 3.0));
    }
}
