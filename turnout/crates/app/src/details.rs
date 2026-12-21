//! The details pane, in folds: plan use per model, the workers, the changed files, the context
//! window and what the session spent. It folds away by itself when the window is narrow.

use gpui::{div, prelude::*, Context, Div, FontWeight};
use turnout_core::infrastructure::engine::now_ms;

use crate::commands::tokens;
use crate::conversation::clock;
use crate::icon::{self, Icon};
use crate::theme::{Palette, Type};
use crate::ui::{counts, icon_button, pane_header, usage_bar, Button, Kind};
use crate::window::Workspace;

fn fact(label: &str, value: String, t: Type) -> Div {
    div()
        .flex()
        .gap(t.len(8.0))
        .text_size(t.small())
        .child(
            div()
                .flex_none()
                .w(t.len(70.0))
                .text_color(Palette::muted())
                .child(label.to_owned()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(Palette::text2())
                .child(value),
        )
}

/// "3 turns".
fn turns(n: u32) -> String {
    if n == 1 {
        "1 turn".into()
    } else {
        format!("{n} turns")
    }
}

/// "resets in 3h" for a time in ms since the epoch.
pub fn resets(at_ms: u64, now: u64) -> String {
    let mins = at_ms.saturating_sub(now) / 60_000;
    match mins {
        0 => "resets now".into(),
        1..=59 => format!("resets in {mins}m"),
        60..=2879 => format!("resets in {}h", mins / 60),
        _ => format!("resets in {}d", mins / 1440),
    }
}

impl Workspace {
    /// A section of the pane that folds: its name, a few muted words at the right, and its
    /// body under it while open. `open` is how it starts; a click turns it over.
    fn fold(
        &self,
        name: &'static str,
        open: bool,
        note: String,
        body: Div,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = open != self.folds.contains(name);
        div()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(Palette::line())
            .child(
                div()
                    .id(name)
                    .flex()
                    .items_center()
                    .gap(t.len(8.0))
                    .h(t.len(40.0))
                    .px(t.len(12.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(Palette::hover()))
                    .child(
                        if open {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        }
                        .view(t.icon(), Palette::muted()),
                    )
                    .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(name))
                    .child(
                        div()
                            .text_size(t.small())
                            .text_color(Palette::muted())
                            .child(note),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.folds.remove(name) {
                            this.folds.insert(name);
                        }
                        cx.notify();
                    })),
            )
            .when(open, |d| {
                d.child(
                    body.flex()
                        .flex_col()
                        .gap(t.len(8.0))
                        .px(t.len(12.0))
                        .pb(t.len(12.0)),
                )
            })
    }

    pub(crate) fn details_pane(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_ms();
        let mut pane = div()
            .id("details")
            .flex()
            .flex_col()
            .flex_none()
            .w(t.len(300.0))
            .h_full()
            .overflow_y_scroll()
            .bg(Palette::chrome())
            .border_l_1()
            .border_color(Palette::line())
            .child(
                pane_header("Details", None, t).child(
                    icon_button("fold-details", Icon::ChevronsRight, false, t)
                        .tooltip(crate::tooltip::text("Hide details"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.right_open = false;
                            cx.notify();
                        })),
                ),
            );

        // Usage: every model's plan, and the ones that aren't ready yet.
        let mut usage = div();
        for p in &self.plans {
            let id = p.provider.to_lowercase();
            usage = usage.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(t.len(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.len(8.0))
                            .child(icon::provider(&id, t.icon(), Palette::text2()))
                            .child(div().flex_1().child(p.provider.clone()))
                            .when_some(p.resets_ms, |d, at| {
                                d.child(
                                    div()
                                        .text_size(t.small())
                                        .text_color(Palette::muted())
                                        .child(resets(at, now)),
                                )
                            })
                            .child(
                                div()
                                    .text_size(t.small())
                                    .text_color(if p.used >= 80 {
                                        Palette::needs()
                                    } else {
                                        Palette::text2()
                                    })
                                    .child(format!("{}%", p.used)),
                            ),
                    )
                    .child(usage_bar(p.used, t)),
            );
        }
        for p in self.providers.iter().filter(|p| !p.ready) {
            usage = usage.child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.len(8.0))
                    .text_color(Palette::muted())
                    .child(icon::provider(&p.id, t.icon(), Palette::faint()))
                    .child(div().flex_1().child(p.name.clone()))
                    .child(div().text_size(t.small()).child(p.detail.clone())),
            );
        }
        pane = pane.child(self.fold("Usage", true, String::new(), usage, t, cx));

        // Workers: the team on this turn, each with what it's doing.
        let mut workers = div();
        for w in &self.session.workers {
            workers = workers.child(
                div()
                    .flex()
                    .gap(t.len(8.0))
                    .text_size(t.small())
                    .child(div().flex_none().w(t.len(70.0)).child(w.role.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(match w.state {
                                turnout_core::domain::team::WorkerState::Failed => {
                                    Palette::failed()
                                }
                                _ => Palette::muted(),
                            })
                            .child(w.doing.clone()),
                    ),
            );
        }
        let n = self.session.workers.len();
        pane = pane.child(self.fold(
            "Workers",
            false,
            if n == 0 { "none".into() } else { n.to_string() },
            workers,
            t,
            cx,
        ));

        // Files: what the session changed; a click opens Changes.
        let files = self.changed_files();
        let mut list = div();
        for (i, f) in files.iter().enumerate() {
            list = list.child(
                div()
                    .id(("details-file", i))
                    .flex()
                    .items_center()
                    .gap(t.len(8.0))
                    .text_size(t.small())
                    .cursor_pointer()
                    .hover(|s| s.text_color(Palette::text()))
                    .child(Icon::File.view(t.icon(), Palette::muted()))
                    .child(div().flex_1().min_w_0().truncate().child(f.path.clone()))
                    .child(counts(f.added, f.removed, t))
                    .on_click(cx.listener(|this, _, _, cx| this.show_changes(cx))),
            );
        }
        pane = pane.child(self.fold(
            "Files",
            false,
            if files.is_empty() {
                "none".into()
            } else {
                format!("{} changed", files.len())
            },
            list,
            t,
            cx,
        ));

        if let Some((used, window)) = self.session.context {
            let pct = self.session.context_percent().unwrap_or(0);
            let body = div()
                .child(fact("Used", format!("{}k of {}k tokens", used / 1000, window / 1000), t))
                .child(usage_bar(pct, t))
                .child(
                    div().flex().child(
                        Button::new("compact", "Compact")
                            .icon(Icon::Layers)
                            .kind(Kind::Secondary)
                            .disabled(self.session.busy())
                            .render(t)
                            .tooltip(crate::tooltip::text(
                                "Summarizes the chat; your next message starts fresh from the summary",
                            ))
                            .on_click(cx.listener(|this, _, _, cx| this.compact(cx))),
                    ),
                );
            pane = pane.child(self.fold("Context", false, format!("{pct}% full"), body, t, cx));
        }

        let spent = self.session.spent;
        if spent.turns > 0 {
            let mut body = div()
                .child(fact(
                    "Tokens",
                    format!("{} in · {} out", tokens(spent.input), tokens(spent.output)),
                    t,
                ))
                .child(fact(
                    "Time",
                    format!("{} over {}", clock(spent.ms), turns(spent.turns)),
                    t,
                ));
            if spent.unreported > 0 {
                body = body.child(fact(
                    "Missing",
                    format!("{} reported no counts", turns(spent.unreported)),
                    t,
                ));
            }
            pane = pane.child(self.fold("Cost", false, clock(spent.ms), body, t, cx));
        }
        pane
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reset_times_read_short() {
        assert_eq!(super::resets(0, 10), "resets now");
        assert_eq!(super::resets(30 * 60_000, 0), "resets in 30m");
        assert_eq!(super::resets(3 * 3_600_000, 0), "resets in 3h");
    }
}
