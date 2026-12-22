//! A model that failed mid-turn: one line saying who failed and who took over, and under
//! Details what happened, when, and why the engine picked the model that took over.

use gpui::{div, prelude::*, px, Context, Div};
use turnout_core::domain::transcript::{switch_summary, Turn};

use crate::conversation::clock;
use crate::icon::Icon;
use crate::motion::{unfold, First, Piece};
use crate::theme::{face, Palette, Radius, Type};
use crate::window::Workspace;

impl Workspace {
    /// The switch line and, while open, its details; nothing when no model failed.
    pub(crate) fn switch_block(
        &self,
        index: usize,
        turn: &Turn,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let last = turn.switches.last()?;
        let open = self.open_switches.contains(&index);
        let line = div()
            .id(("switch", index))
            .flex()
            .items_center()
            .gap(t.len(8.0))
            .py(t.len(10.0))
            .border_t_1()
            .border_b_1()
            .border_color(Palette::line())
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.open_switches.remove(&index) {
                    this.open_switches.insert(index);
                }
                this.stay_on_opened();
                cx.notify();
            }))
            .child(Icon::Failed.view(t.icon(), Palette::failed()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(Palette::text2())
                    .child(switch_summary(&turn.switches)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(t.len(4.0))
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(if open { "Hide" } else { "Details" })
                    .child(
                        if open {
                            Icon::ChevronUp
                        } else {
                            Icon::ChevronDown
                        }
                        .view(t.icon(), Palette::muted()),
                    ),
            );
        let col = div().flex().flex_col().child(line);
        let Some(shown) = self.moving.borrow_mut().fold(
            Piece::SwitchDetails(index),
            open,
            First::AtOnce,
        ) else {
            self.moving
                .borrow_mut()
                .starts_closed(Piece::SwitchDetails(index));
            return Some(col);
        };
        let label = |text: String| {
            div()
                .text_size(t.small())
                .text_color(Palette::muted())
                .child(text)
        };
        let row = |at: u64, who: String, body: Div| {
            div()
                .flex()
                .items_baseline()
                .gap(t.len(12.0))
                .child(
                    div()
                        .flex_none()
                        .w(t.len(40.0))
                        .font_family(face::MONO)
                        .text_size(t.mono())
                        .text_color(Palette::faint())
                        .child(clock(at)),
                )
                .child(div().flex_none().w(t.len(110.0)).child(who))
                .child(body.flex_1().min_w_0())
        };
        let mut happened = div()
            .flex()
            .flex_col()
            .gap(t.len(8.0))
            .child(label("What happened".into()));
        for s in &turn.switches {
            let mut body = div()
                .flex()
                .items_baseline()
                .gap(t.len(8.0))
                .child(div().flex_none().child(s.what.clone()));
            if !s.said.is_empty() {
                body = body.child(
                    div()
                        .truncate()
                        .font_family(face::MONO)
                        .text_size(t.mono())
                        .text_color(Palette::muted())
                        .child(s.said.clone()),
                );
            }
            happened = happened.child(row(s.at_ms, s.from.clone(), body));
        }
        if let Some(to) = &last.to {
            let dropped = turn.switches.iter().any(|s| s.dropped);
            let words = if dropped {
                format!(
                    "Took over. The text {} had written so far was dropped.",
                    last.from
                )
            } else {
                "Took over.".to_owned()
            };
            happened = happened.child(row(
                last.at_ms,
                to.provider.clone(),
                div().text_color(Palette::text2()).child(words),
            ));
        } else if !last.retry {
            happened = happened.child(row(
                last.at_ms,
                String::new(),
                div()
                    .text_color(Palette::text2())
                    .child("No other model could take over, so the turn ended."),
            ));
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(t.len(14.0))
            .p(t.len(16.0))
            .rounded(Radius::CARD)
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::well())
            .child(happened);
        if let Some(to) = last.to.as_ref().filter(|r| !r.reason.is_empty()) {
            panel = panel.child(div().h(px(1.0)).bg(Palette::line())).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(t.len(6.0))
                    .child(label(format!("Why {}", to.provider)))
                    .child(div().text_color(Palette::text2()).child(to.reason.clone())),
            );
        }
        Some(col.child(unfold(shown, px(0.0), div().pt(t.len(10.0)).child(panel))))
    }
}
