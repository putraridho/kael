//! The planner's workers, in a card over the message box while a team works, as wide as the
//! box: each worker's part, its model, what it's doing and for how long.

use gpui::{div, prelude::*, Context, Div, Pixels};
use turnout_core::domain::team::{summary, Worker, WorkerState};
use turnout_core::infrastructure::engine::provider_name;

use crate::conversation::clock;
use crate::icon::{self, Icon};
use crate::theme::{face, Palette, Radius, Type};
use crate::window::Workspace;

/// The most rows shown before the panel scrolls, in a window with room for them.
const ROWS: f32 = 5.0;

/// How high a row is, and the card with its rows folded away, its edges and the space under it
/// with it.
const ROW: f32 = 36.0;
const HEAD: f32 = 50.0;

/// How many rows show in a window `height` high before they scroll, so that the conversation and
/// the message box keep their room: half of what is left when the plan's steps show too.
fn most_rows(height: Pixels, with_plan: bool, asking: bool, t: Type) -> f32 {
    let room = (height - t.len(crate::plan_panel::REST) - t.len(HEAD)) / t.len(ROW);
    let room = if with_plan { room / 2.0 } else { room };
    room.clamp(1.0, if asking { 2.0 } else { ROWS })
}

impl Workspace {
    /// How high the card of workers is, with the space under it.
    pub(crate) fn workers_height(&self, t: Type) -> Pixels {
        match self.session.workers.len() {
            0 => gpui::px(0.0),
            _ if !self.workers_open => t.len(HEAD),
            n => t.len(HEAD) + t.len(ROW) * self.worker_rows(t).min(n as f32) + t.len(8.0),
        }
    }

    /// The least height of that card, with the space under it.
    pub(crate) fn workers_least(&self, t: Type) -> Pixels {
        if self.session.workers.is_empty() { gpui::px(0.0) } else { t.len(HEAD) }
    }

    fn worker_rows(&self, t: Type) -> f32 {
        most_rows(self.window_height, self.plan_shows(), self.asking(), t)
    }

    /// The workers panel, when the turn's planner has started any.
    pub(crate) fn workers_panel(&self, t: Type, cx: &mut Context<Self>) -> Option<Div> {
        let workers = &self.session.workers;
        if workers.is_empty() {
            return None;
        }
        let open = self.workers_open;
        let head = div()
            .id("workers-head")
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(10.0))
            .h(t.len(40.0))
            .px(t.len(14.0))
            .cursor_pointer()
            .child(Icon::Workers.view(t.icon(), Palette::text2()))
            .child(div().font_weight(gpui::FontWeight::MEDIUM).child("Workers"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(summary(workers)),
            )
            .child(
                (if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronUp
                })
                .view(t.icon(), Palette::muted()),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.workers_open = !this.workers_open;
                cx.notify();
            }));
        // Its own card, never shrunk by the conversation above; its rows give way before the
        // message box under it does.
        let mut panel = div()
            .flex()
            .flex_col()
            .min_h(t.len(HEAD - 8.0))
            .mb(t.len(8.0))
            .rounded(Radius::CARD)
            .overflow_hidden()
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::surface())
            .child(head);
        if open {
            let mut rows = div()
                .id("workers-rows")
                .flex()
                .flex_col()
                .min_h_0()
                .max_h(t.len(ROW) * self.worker_rows(t) + t.len(8.0))
                .overflow_y_scroll()
                .border_t_1()
                .border_color(Palette::line())
                .py(t.len(4.0));
            for w in workers {
                rows = rows.child(row(w, workers, t));
            }
            panel = panel.child(rows);
        }
        Some(panel)
    }
}

fn row(w: &Worker, all: &[Worker], t: Type) -> Div {
    let replaced = w.state == WorkerState::Failed
        && all
            .iter()
            .any(|o| o.took_over_from.as_deref() == Some(w.id.as_str()));
    let strike = |d: Div| {
        if replaced {
            d.text_color(Palette::muted()).line_through()
        } else {
            d
        }
    };
    let mark = match w.state {
        WorkerState::Done => Icon::Done
            .view(t.icon(), Palette::muted())
            .into_any_element(),
        WorkerState::Failed | WorkerState::Stopped => dot(Palette::failed(), t),
        WorkerState::Starting => dot(Palette::faint(), t),
        WorkerState::Running => dot(Palette::text(), t),
    };
    let doing_color = match w.state {
        WorkerState::Failed | WorkerState::Stopped => Palette::failed(),
        WorkerState::Done => Palette::text2(),
        _ => Palette::text(),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.len(12.0))
        .h(t.len(ROW))
        .px(t.len(14.0))
        .child(
            div()
                .flex()
                .flex_none()
                .w(t.len(14.0))
                .justify_center()
                .child(mark),
        )
        .child(strike(
            div()
                .flex_none()
                .w(t.len(88.0))
                .truncate()
                .child(w.role.clone()),
        ))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(t.len(6.0))
                .w(t.len(124.0))
                .child(icon::provider(
                    &w.provider,
                    t.icon(),
                    if replaced {
                        Palette::faint()
                    } else {
                        Palette::text2()
                    },
                ))
                .child(strike(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(Palette::text2())
                        .child(provider_name(&w.provider)),
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(doing_color)
                .child(w.doing.clone()),
        )
        .when(!w.files.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(format!(
                        "{} file{}",
                        w.files.len(),
                        if w.files.len() == 1 { "" } else { "s" }
                    )),
            )
        })
        .child(
            div()
                .flex_none()
                .font_family(face::MONO)
                .text_size(t.mono())
                .text_color(Palette::muted())
                .child(clock(w.age_ms)),
        )
}

fn dot(color: gpui::Rgba, t: Type) -> gpui::AnyElement {
    div()
        .size(t.len(6.0))
        .rounded_full()
        .bg(color)
        .into_any_element()
}
