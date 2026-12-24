//! The details pane, in folds: plan use per model, why the last turn went where it did, the
//! workers, the changed files, the context window and what the session spent. When the window
//! is narrow it folds away by itself and opens over the conversation from the title bar.

use gpui::{div, prelude::*, Context, Div, FontWeight};
use turnout_core::infrastructure::engine::{now_ms, provider_name};

use crate::commands::tokens;
use crate::conversation::clock;
use crate::icon::{self, Icon};
use crate::theme::{Palette, Radius, Type};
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

/// What the Cost fold says while folded: the tokens spent ("48k tokens"), which is what a
/// plan counts; the time stays inside, where it is labelled. With no counts reported, the
/// turns.
fn cost_summary(spent: turnout_core::domain::session::Spent) -> String {
    match spent.input.saturating_add(spent.output) {
        0 => turns(spent.turns),
        n => format!("{} tokens", tokens(n)),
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
        let head = div()
            .id(name)
            .flex()
            .items_center()
            .gap(t.len(8.0))
            .h(t.len(40.0))
            .px(t.len(12.0))
            .cursor_pointer()
            .hover(|s| s.bg(Palette::hover()))
            .focus_visible(crate::ui::focus_ring);
        let tab = gpui::ElementId::Name(format!("fold-tab-{name}").into());
        let head = self.revealing(head, tab, &self.details_scroll, cx);
        div()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(Palette::line())
            .child(
                head
                    .child(
                        if open {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        }
                        .view(t.icon(), Palette::muted()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .child(name),
                    )
                    .child(
                        // One line of it: a note that a narrow pane has no room for goes to the
                        // next, unseen. The fold itself says it too.
                        div()
                            .flex()
                            .flex_1()
                            .flex_wrap()
                            .justify_end()
                            .min_w_0()
                            .h(t.len(18.0))
                            .overflow_hidden()
                            .text_size(t.small())
                            .line_height(t.len(18.0))
                            .text_color(Palette::muted())
                            .child(div().h_full())
                            .child(div().flex_none().child(note)),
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
                        .pt(t.len(6.0))
                        .pb(t.len(12.0)),
                )
            })
    }

    pub(crate) fn details_pane(
        &self,
        t: Type,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let now = now_ms();
        let mut pane = div()
            .id("details")
            .flex()
            .flex_col()
            .flex_none()
            .w(gpui::px(width))
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.details_scroll)
            .bg(Palette::chrome())
            .border_l_1()
            .border_color(Palette::line())
            .child(
                pane_header("Details", None, t).child(
                    icon_button("fold-details", Icon::ChevronsRight, false, t)
                        .tooltip(crate::tooltip::text("Hide details"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.right_open = false;
                            this.right_narrow = false;
                            cx.notify();
                        })),
                ),
            );

        // Usage: every active model's plan, with 5h and 7d windows when reported.
        // A reading whose window has reset since it came in is left out, as the engine does:
        // its share is from before the reset.
        let plans: Vec<_> = self.plans.iter().filter_map(|p| p.as_of(now)).collect();
        let mut usage = div();
        for p in &plans {
            let id = p.provider.to_lowercase();
            let mut windows: Vec<(&str, u8, Option<u64>)> =
                vec![(p.window.as_str(), p.used, p.resets_ms)];
            if let Some(o) = &p.other {
                windows.push((o.window.as_str(), o.used, o.resets_ms));
            }
            // Show shorter window first (e.g. 5h before 7d / 30d).
            windows.sort_by_key(|(w, _, _)| window_minutes(w));

            let mut block = div()
                .flex()
                .flex_col()
                .gap(t.len(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(t.len(8.0))
                        .child(icon::provider(&id, t.icon(), Palette::text2()))
                        .child(div().flex_1().child(p.provider.clone())),
                );
            for (win, used, resets_ms) in windows {
                block = block.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(t.len(4.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(t.len(8.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(t.small())
                                        .text_color(Palette::muted())
                                        .child(window_label(win)),
                                )
                                .when_some(resets_ms, |d, at| {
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
                                        .text_color(if used >= 80 {
                                            Palette::needs()
                                        } else {
                                            Palette::text2()
                                        })
                                        .child(format!("{used}%")),
                                ),
                        )
                        .child(usage_bar(used, t)),
                );
            }
            usage = usage.child(block);
        }
        if !plans.is_empty() {
            pane = pane.child(self.fold("Usage", true, String::new(), usage, t, cx));
        }

        // Why this model: the engine's own reason for the last turn's route, which the
        // conversation says in plain words.
        if let Some(route) = self
            .session
            .turns
            .iter()
            .rev()
            .find_map(|turn| turn.route.as_ref())
            .filter(|r| !r.reason.is_empty())
        {
            let name = provider_name(&route.provider);
            let body = div()
                .flex()
                .flex_col()
                .gap(t.len(6.0))
                .child(fact("Model", format!("{name} · {}", route.model), t))
                .child(fact("Reason", route.reason.clone(), t));
            pane = pane.child(self.fold("Why this model", false, name, body, t, cx));
        }

        if !self.session.workers.is_empty() {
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
            pane = pane.child(self.fold("Workers", false, n.to_string(), workers, t, cx));
        }

        // Files: what the session changed; a click opens Changes at that file's diff.
        let files = self.changed_files();
        if !files.is_empty() {
            let mut list = div();
            for (i, f) in files.iter().enumerate() {
                let path = relative_path(&self.session.folder, &f.path);
                let full = f.path.clone();
                let file = div()
                    .id(("details-file", i))
                    .flex()
                    .items_center()
                    .gap(t.len(8.0))
                    .mx(-t.len(6.0))
                    .px(t.len(6.0))
                    .py(t.len(3.0))
                    .rounded(Radius::ROW)
                    .text_size(t.small())
                    .text_color(Palette::text2())
                    .cursor_pointer()
                    .hover(|s| s.bg(Palette::hover()).text_color(Palette::text()))
                    .focus_visible(crate::ui::focus_ring);
                list = list.child(
                    self.revealing(file, ("details-file-tab", i), &self.details_scroll, cx)
                        .child(Icon::File.view(t.icon(), Palette::muted()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis_start()
                                .child(path),
                        )
                        .child(counts(f.added, f.removed, t))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_file_changes(&full, cx)
                        })),
                );
            }
            pane = pane.child(self.fold(
                "Files",
                false,
                format!("{} changed", files.len()),
                list,
                t,
                cx,
            ));
        }

        if let Some((used, window)) = self.session.context {
            let pct = self.session.context_percent().unwrap_or(0);
            let about = if self.session.context_estimated { "About " } else { "" };
            let mut body = div().child(fact(
                "Used",
                format!("{about}{} of {} tokens", tokens(used), tokens(window)),
                t,
            ));
            if self.session.context_estimated {
                body = body.child(fact("From", "an estimate of the saved chat".into(), t));
            }
            let body = body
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
                            .on_click(cx.listener(|this, _, _, cx| this.compact(None, cx))),
                    ),
                );
            let note = if self.session.context_estimated {
                format!("about {pct}% full")
            } else {
                format!("{pct}% full")
            };
            pane = pane.child(self.fold("Context", false, note, body, t, cx));
        } else if !self.session.turns.whole() {
            // Known in a moment, once the first turns of a long chat are read: its row is there
            // already, so nothing moves when it is filled in.
            let body = fact("Used", String::new(), t);
            pane = pane.child(self.fold("Context", false, String::new(), body, t, cx));
        }

        let spent = self.session.spent;
        if !self.session.turns.whole() {
            let body = div()
                .child(fact("Tokens", String::new(), t))
                .child(fact("Time", String::new(), t));
            pane = pane.child(self.fold("Cost", false, String::new(), body, t, cx));
        } else if spent.turns > 0 {
            let counted = spent.turns.saturating_sub(spent.unreported);
            let mut body = div()
                .child(fact(
                    "Tokens",
                    if counted == 0 {
                        "No counts".to_owned()
                    } else {
                        format!("{} in · {} out", tokens(spent.input), tokens(spent.output))
                    },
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
                    format!("{} with no token counts", turns(spent.unreported)),
                    t,
                ));
            }
            pane = pane.child(self.fold("Cost", false, cost_summary(spent), body, t, cx));
        }
        pane
    }
}

fn window_minutes(raw: &str) -> u64 {
    match raw.trim().to_ascii_lowercase().as_str() {
        "five_hour" | "5h" | "5-hour" | "5 hour" => 5 * 60,
        "seven_day" | "7d" | "7-day" | "week" | "weekly" => 7 * 24 * 60,
        s => {
            if let Some(m) = s.strip_suffix('m').and_then(|n| n.parse::<u64>().ok()) {
                m
            } else if let Some(h) = s.strip_suffix('h').and_then(|n| n.parse::<u64>().ok()) {
                h.saturating_mul(60)
            } else if let Some(d) = s.strip_suffix('d').and_then(|n| n.parse::<u64>().ok()) {
                d.saturating_mul(24 * 60)
            } else {
                u64::MAX
            }
        }
    }
}

fn window_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Plan".to_owned();
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "five_hour" | "5h" | "5-hour" | "5 hour" => "5h".to_owned(),
        "seven_day" | "7d" | "7-day" | "week" | "weekly" => "7d".to_owned(),
        s => {
            if let Some(m) = s.strip_suffix('m').and_then(|n| n.parse::<u64>().ok()) {
                if m > 0 && m % (24 * 60) == 0 {
                    format!("{}d", m / (24 * 60))
                } else if m > 0 && m % 60 == 0 {
                    format!("{}h", m / 60)
                } else {
                    format!("{m}m")
                }
            } else {
                trimmed.replace('_', " ")
            }
        }
    }
}

/// `path` relative to `folder` when inside it, else `~`-shortened or as-is.
pub(crate) fn relative_path(folder: &str, path: &str) -> String {
    let rel = turnout_core::domain::paths::relative(folder, path);
    if std::path::Path::new(&rel).is_absolute() {
        crate::sessions::tilde(&rel)
    } else {
        rel
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cost_reads_as_tokens_not_as_a_time() {
        use turnout_core::domain::session::Spent;
        let spent = Spent { turns: 1, input: 40_000, output: 8_000, unreported: 0, ms: 28_000 };
        assert_eq!(super::cost_summary(spent), "48k tokens");
        let none = Spent { turns: 2, input: 0, output: 0, unreported: 2, ms: 28_000 };
        assert_eq!(super::cost_summary(none), "2 turns");
    }

    #[test]
    fn reset_times_read_short() {
        assert_eq!(super::resets(0, 10), "resets now");
        assert_eq!(super::resets(30 * 60_000, 0), "resets in 30m");
        assert_eq!(super::resets(3 * 3_600_000, 0), "resets in 3h");
    }

    #[test]
    fn window_labels_read_short_and_sort_by_duration() {
        assert_eq!(super::window_label("five_hour"), "5h");
        assert_eq!(super::window_label("seven_day"), "7d");
        assert_eq!(super::window_label("43200m"), "30d");
        assert_eq!(super::window_label("10080m"), "7d");
        assert_eq!(super::window_label("300m"), "5h");
        assert!(super::window_minutes("five_hour") < super::window_minutes("seven_day"));
        assert!(super::window_minutes("seven_day") < super::window_minutes("43200m"));
    }

    #[test]
    fn relative_path_strips_session_folder() {
        assert_eq!(
            super::relative_path("/Users/a/proj", "/Users/a/proj/src/main.rs"),
            "src/main.rs"
        );
        assert_eq!(
            super::relative_path("/Users/a/proj", "src/main.rs"),
            "src/main.rs"
        );
        assert_eq!(
            super::relative_path("/Users/a/proj", "/other/dir/file.rs"),
            "/other/dir/file.rs"
        );
    }
}
