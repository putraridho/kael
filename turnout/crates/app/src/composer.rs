//! The composer and what sits on it: the AI's questions and the approval the turn waits on,
//! messages queued behind the running turn, attachments, the mode picker, the model, effort
//! and orchestration menus, the context ring, and Stop beside Send.

use gpui::{deferred, div, prelude::*, px, Context, Div, Focusable, SharedString};
use turnout_core::domain::asks::ApprovalAnswer;
use turnout_core::domain::session::{Effort, Mode, Pick};
use turnout_core::infrastructure::engine::provider_name;

use crate::icon::{self, Icon};
use crate::motion::{unfold, First, Piece};
use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{divider, enter, menu, menu_label, Action, AskCard, Button, Kind, MenuRow};
use crate::window::{Menu, Workspace};

fn effort_label(e: Effort) -> &'static str {
    match e {
        Effort::Default => "Default",
        Effort::Low => "Low",
        Effort::Medium => "Medium",
        Effort::High => "High",
    }
}

impl Workspace {
    pub(crate) fn composer_dock(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let dock = div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .px(t.len(32.0))
            .pb(t.len(20.0))
            .gap(t.len(8.0));
        dock.children(self.status_line(t)).child(
            div()
                .flex()
                .flex_col()
                .children(self.command_menu(t, cx))
                .children(self.workers_panel(t, cx))
                .child(self.composer_box(t, cx)),
        )
    }

    /// Messages queued behind the running turn, in a well at the top of the composer.
    fn queue_view(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let gap = t.len(4.0);
        let mut col = div()
            .flex()
            .flex_col()
            .gap(gap)
            .p(t.len(10.0))
            .rounded(Radius::CARD)
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::well());
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap(t.len(6.0))
                .px(t.len(8.0))
                .h(t.len(24.0))
                .text_size(t.small())
                .child(
                    div()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(Palette::text2())
                        .child("Queued"),
                )
                .child(
                    div()
                        .font_family(face::MONO)
                        .text_size(t.mono())
                        .text_color(Palette::faint())
                        .child(format!("{}", self.session.queue.len())),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .text_color(Palette::muted())
                        .child("Runs next in order"),
                ),
        );
        for (i, item) in self.session.queue.iter().enumerate() {
            let shown = self
                .moving
                .borrow_mut()
                .fold(Piece::Queued(i), true, First::Grow);
            let label = one_line(&item.text);
            let count = item.attachments.len();
            let all_images = count > 0
                && item.attachments.iter().all(|p| {
                    turnout_core::domain::attachment::kind_of(p)
                        == turnout_core::domain::attachment::Kind::Image
                });
            let attachment_label = if count == 1 {
                if all_images {
                    "1 image".to_owned()
                } else {
                    "1 attachment".to_owned()
                }
            } else if all_images {
                format!("{count} images")
            } else {
                format!("{count} attachments")
            };
            let attachment_tip = item
                .attachments
                .iter()
                .map(|p| crate::details::relative_path(&self.session.folder, p))
                .collect::<Vec<_>>()
                .join("\n");
            let row = div()
                .id(("queued", i))
                .group(SharedString::from(format!("queued-row-{i}")))
                .flex()
                .items_center()
                .gap(t.len(10.0))
                .min_h(t.len(34.0))
                .px(t.len(8.0))
                .py(t.len(4.0))
                .rounded(Radius::ROW)
                .when(i == 0, |d| d.bg(Palette::raised()))
                .hover(|s| s.bg(Palette::raised()))
                .child(
                    div()
                        .flex_none()
                        .font_family(face::MONO)
                        .text_size(t.mono())
                        .text_color(Palette::faint())
                        .child(format!("{}", i + 1)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(if label.is_empty() {
                            Palette::muted()
                        } else if i == 0 {
                            Palette::text()
                        } else {
                            Palette::text2()
                        })
                        .child(if label.is_empty() {
                            attachment_label.clone()
                        } else {
                            label
                        }),
                )
                .when(count > 0, |d| {
                    let icon = if all_images { Icon::Image } else { Icon::Attach };
                    d.child(
                        div()
                            .id(("queued-files", i))
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(t.len(4.0))
                            .px(t.len(6.0))
                            .h(t.len(22.0))
                            .rounded(Radius::ROW)
                            .border_1()
                            .border_color(Palette::line())
                            .bg(Palette::surface())
                            .text_size(t.small())
                            .text_color(Palette::muted())
                            .tooltip(crate::tooltip::text(attachment_tip))
                            .child(icon.view(t.small(), Palette::muted()))
                            .child(format!("{count}")),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(t.len(4.0))
                        .when(i > 0, |d| {
                            d.invisible().group_hover(
                                SharedString::from(format!("queued-row-{i}")),
                                |s| s.visible(),
                            )
                        })
                        .child(
                            crate::ui::icon_button(("requeue", i), Icon::Edit, false, t)
                                .tooltip(crate::tooltip::text("Edit this message"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.edit_queued(i, window, cx)
                                })),
                        )
                        .child(
                            crate::ui::icon_button(("unqueue", i), Icon::Close, false, t)
                                .tooltip(crate::tooltip::text("Remove from the queue"))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.unqueue(i, cx)),
                                ),
                        ),
                );
            col = col.children(shown.map(|s| unfold(s, gap, row)));
        }
        col
    }

    fn composer_box(&self, t: Type, cx: &mut Context<Self>) -> Div {
        self.moving.borrow_mut().queued(self.session.queue.len());
        let busy = self.session.busy();
        let asking = self.session.approval.is_some() || self.session.questions.is_some();
        let mut outer = div()
            .flex()
            .flex_col()
            .rounded(Radius::PANEL)
            .overflow_hidden()
            .border_1()
            .border_color(if asking {
                Palette::needs()
            } else {
                Palette::line_strong()
            })
            .bg(Palette::surface());
        if self.session.approval.is_some() {
            outer = outer.child(enter("approval", self.approval_bar(t, cx), 6.0));
        } else if self.session.questions.is_some() {
            outer = outer.child(enter("question", self.question_panel(t, cx), 6.0));
        }
        let mut boxed = div().flex().flex_col().gap(t.len(8.0)).p(t.len(12.0));
        if !self.session.queue.is_empty()
            && self.session.approval.is_none()
            && self.session.questions.is_none()
        {
            let shown = self
                .moving
                .borrow_mut()
                .fold(Piece::Queue, true, First::Grow);
            let queue = self.queue_view(t, cx);
            boxed = boxed.children(shown.map(|s| unfold(s, t.len(8.0), queue)));
        }
        if !self.attachments.is_empty() {
            // Past six, chips go to one line each in one row that scrolls sideways, so the box
            // doesn't grow.
            let many = self.attachments.len() > MANY;
            let mut cards = if many {
                div()
                    .id("attachments")
                    .flex()
                    .gap(t.len(6.0))
                    .pb(t.len(6.0))
                    .overflow_x_scroll()
            } else {
                div().id("attachments").flex().flex_wrap().gap(t.len(8.0))
            };
            for (i, path) in self.attachments.iter().enumerate() {
                let detach = div()
                    .id(("detach", i))
                    .flex_none()
                    .cursor_pointer()
                    .child(Icon::Close.view(t.icon(), Palette::muted()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if i < this.attachments.len() {
                            this.attachments.remove(i);
                        }
                        cx.notify();
                    }));
                let card = if many {
                    crate::attachments::chip(
                        path,
                        turnout_core::domain::attachment::kind_of(path),
                        &self.session.folder,
                        self.files.size(path),
                        t,
                    )
                } else {
                    attachment_card(path, &self.session.folder, self.files.size(path), t)
                };
                cards = cards.child(
                    card.id(("attachment", i))
                        .tooltip(crate::tooltip::text(path.clone()))
                        .child(detach),
                );
            }
            if many {
                let bytes: u64 = self
                    .attachments
                    .iter()
                    .filter_map(|p| self.files.size(p))
                    .sum();
                boxed = boxed.child(
                    div()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child(format!(
                            "{} attachments · {}",
                            self.attachments.len(),
                            turnout_core::domain::attachment::size_label(bytes)
                        )),
                );
            }
            boxed = boxed.child(cards);
        }
        let placeholder = match &self.session.approval {
            Some(a) => format!(
                "Or tell {} what to do instead…",
                self.approval_words(&a.tool).0
            ),
            None if self.session.questions.is_some() => "Or reply in your own words…".to_string(),
            None if busy
                && self.session.workers.iter().any(|w| {
                    matches!(
                        w.state,
                        turnout_core::domain::team::WorkerState::Running
                            | turnout_core::domain::team::WorkerState::Starting
                    )
                }) =>
            {
                "Queue a message for when the team finishes…".to_string()
            }
            None if busy => format!(
                "Queue a message for when {} finishes this turn…",
                self.asker().replace("The AI", "the AI")
            ),
            None if !busy && self.session.elsewhere.turn.is_some() => format!(
                "Queue a message for when the turn {} finishes…",
                self.session
                    .elsewhere
                    .turn
                    .as_ref()
                    .map_or("elsewhere", |r| r.place.phrase())
            ),
            None if matches!(
                self.session.status(),
                turnout_core::domain::session::Status::Failed
            ) =>
            {
                "Tell the AI what to do next…".to_string()
            }
            None => match self.session.elsewhere.place() {
                Some(place) => format!("Ask anything. It also shows {}.", place.phrase()),
                None => "Ask anything…".to_string(),
            },
        };
        self.composer.update(cx, |a, cx| {
            a.set_placeholder(placeholder, cx);
            // Up and Down don't swap an answer being typed for an old message.
            a.set_history(!asking);
        });
        boxed = boxed.child(
            div()
                .px(t.len(2.0))
                .text_size(t.body())
                .line_height(t.len(20.0))
                .child(self.composer.clone()),
        );

        // The toolbar: keep context anchored on the left beside the model trigger so Stop
        // appearing next to Send/Queue never shifts it horizontally.
        let mut bar = div().flex().items_center().gap(t.len(6.0));
        bar = bar.child(self.model_trigger(t, cx));
        if let Some(pct) = self.session.context_percent() {
            bar = bar.child(
                div()
                    .id("context")
                    .tooltip(crate::tooltip::text(format!(
                        "{pct}% of the context window used"
                    )))
                    .child(crate::ui::usage_ring(pct, t)),
            );
        }
        bar = bar.child(div().flex_1());
        // Stop fades in and out in its place beside Send; once the turn is over a press on it
        // does nothing.
        let stop = busy && !asking;
        let shows = self
            .moving
            .borrow_mut()
            .buttons(("stop", 0), stop, false, 0);
        if stop || shows > 0.0 {
            bar = bar.child(
                Button::new("stop", "Stop")
                    .icon(Icon::Stop)
                    .key("Esc")
                    .render(t)
                    .opacity(shows)
                    .when(stop, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                    }),
            );
        }
        bar = bar.child(
            Button::new(
                "send",
                if self.session.questions.is_some() {
                    "Reply"
                } else if asking {
                    "Tell it"
                } else if busy || self.session.must_wait() {
                    "Queue"
                } else {
                    "Send"
                },
            )
            .icon(Icon::Send)
            // While a card asks, its own yes is the one main action: Send steps back.
            .kind(if asking { Kind::Secondary } else { Kind::Primary })
            .render(t)
            .on_click(cx.listener(|this, _, w, cx| this.submit(w, cx))),
        );
        outer.child(boxed.child(bar))
    }

    pub(crate) fn trigger(
        id: &'static str,
        lead: gpui::AnyElement,
        label: String,
        open: bool,
        t: Type,
    ) -> gpui::Stateful<Div> {
        div()
            .id(id)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(6.0))
            .h(t.control())
            .px(t.len(8.0))
            .rounded(Radius::CONTROL)
            .text_size(t.small())
            .text_color(Palette::text2())
            .when(open, |d| d.bg(Palette::raised()))
            .cursor_pointer()
            .hover(|s| s.bg(Palette::hover()))
            .tab_index(0)
            .focus_visible(crate::ui::focus_ring)
            .child(lead)
            .child(label)
    }

    fn model_trigger(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let icon_color = if self.session.mode == Mode::Auto {
            Palette::needs()
        } else {
            Palette::text2()
        };
        let lead = match &self.session.pick {
            Pick::Auto => Icon::Auto.view(t.icon(), icon_color).into_any_element(),
            Pick::Provider(p) => icon::provider(p, t.icon(), icon_color).into_any_element(),
            Pick::Model { provider, .. } => {
                icon::provider(provider, t.icon(), icon_color).into_any_element()
            }
        };
        let label = composer_trigger_label(
            self.session.mode,
            &self.session.pick,
            self.session.effort,
        );
        let model_name = match &self.session.pick {
            Pick::Auto => "Auto".to_owned(),
            Pick::Provider(p) => provider_name(p),
            Pick::Model { model, .. } => model.clone(),
        };
        let tip = format!(
            "Mode: {} \u{b7} Model: {model_name} \u{b7} Effort: {} \u{b7} Helpers: {}",
            self.session.mode.label(),
            effort_label(self.session.effort),
            if self.session.orchestrate { "on" } else { "off" }
        );
        let open = matches!(
            self.menu,
            Some(Menu::Model | Menu::Models(_) | Menu::Mode | Menu::Effort)
        );
        let mut el = Self::trigger("model", lead, label, open, t)
            .when(self.session.mode == Mode::Auto, |d| {
                d.text_color(Palette::needs())
            })
            .tooltip(crate::tooltip::text(tip))
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = if matches!(
                    this.menu,
                    Some(Menu::Model | Menu::Models(_) | Menu::Mode | Menu::Effort)
                ) {
                    None
                } else {
                    Some(Menu::Model)
                };
                cx.notify();
            }));
        if open {
            el = el.child(self.popover(self.model_menu(t, cx), t, cx));
        }
        el
    }

    fn model_menu(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let pick = self.session.pick.clone();
        let mode_row = MenuRow::new("mode-row", "Mode")
            .lead(Icon::Plan.view(t.icon(), Palette::text2()))
            .hint(self.session.mode.label())
            .submenu(true)
            .render(t)
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = Some(Menu::Mode);
                cx.notify();
            }));
        let mut m = menu(t)
            .child(
                MenuRow::new("attach-files", "Attach files")
                    .lead(Icon::Plus.view(t.icon(), Palette::text2()))
                    .render(t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        this.attach(cx);
                    })),
            )
            .child(mode_row)
            .child(divider())
            .child(
                MenuRow::new("pick-auto", "Auto")
                    .lead(Icon::Auto.view(t.icon(), Palette::text2()))
                    .hint("Best model for each turn")
                    .checked(pick == Pick::Auto)
                    .render(t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.session.pick = Pick::Auto;
                        this.keep_steer();
                        this.menu = None;
                        cx.notify();
                    })),
            );
        let mut visible_providers: Vec<&str> = Vec::new();
        for (i, p) in self.providers.iter().enumerate() {
            let id = p.id.clone();
            let chosen = matches!(&pick, Pick::Provider(x) if *x == id)
                || matches!(&pick, Pick::Model { provider, .. } if *provider == id);
            if !p.ready && !chosen {
                continue;
            }
            visible_providers.push(&p.id);
            let mut row = MenuRow::new(("pick-provider", i), p.name.clone())
                .lead(icon::provider(
                    &p.id,
                    t.icon(),
                    if p.ready {
                        Palette::text2()
                    } else {
                        Palette::faint()
                    },
                ))
                .checked(chosen && !matches!(&pick, Pick::Model { .. }))
                .dim(!p.ready)
                .submenu(true);
            if !p.ready {
                row = row.hint(p.detail.clone());
            } else if let Pick::Model { provider, model } = &pick {
                if *provider == id {
                    row = row.hint(model.clone());
                }
            }
            let el = row.render(t).on_click(cx.listener(move |this, _, _, cx| {
                this.menu = Some(Menu::Models(id.clone()));
                cx.notify();
            }));
            m = m.child(el);
        }
        let effort = MenuRow::new("effort-row", "Effort")
            .lead(Icon::Effort.view(t.icon(), Palette::text2()))
            .hint(effort_label(self.session.effort))
            .submenu(true)
            .render(t)
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = Some(Menu::Effort);
                cx.notify();
            }));
        let m = m.child(divider()).child(effort).child(
            MenuRow::new("orchestrate", "Use helpers")
                .lead(Icon::Orchestrate.view(t.icon(), Palette::text2()))
                .toggle(self.session.orchestrate)
                .render(t)
                .tooltip(crate::tooltip::text("Split big work across models"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.session.orchestrate = !this.session.orchestrate;
                    this.keep_steer();
                    cx.notify();
                })),
        );
        let (align_top, offset, sub) = match &self.menu {
            Some(Menu::Mode) => (true, t.len(26.0), Some(self.mode_menu(t, cx))),
            Some(Menu::Models(id)) => {
                let idx = visible_providers
                    .iter()
                    .position(|x| *x == id.as_str())
                    .unwrap_or(0);
                // Bottom-aligned: Use helpers (26) + Effort (26) + divider (9) + rows below this provider.
                let rows_below = visible_providers.len().saturating_sub(1 + idx);
                let bottom = t.len(61.0 + (rows_below as f32) * 26.0);
                (false, bottom, Some(self.models_menu(id, t, cx)))
            }
            Some(Menu::Effort) => (false, t.len(26.0), Some(self.effort_menu(t, cx))),
            _ => (false, px(0.0), None),
        };
        div()
            .flex()
            .when(align_top, |d| d.items_start())
            .when(!align_top, |d| d.items_end())
            .gap(px(6.0))
            .child(m)
            .when_some(sub, |d, panel| {
                d.child(
                    div()
                        .when(align_top, |w| w.mt(offset))
                        .when(!align_top, |w| w.mb(offset))
                        .child(enter("submenu", panel, 0.0)),
                )
            })
    }

    fn models_menu(&self, provider: &str, t: Type, cx: &mut Context<Self>) -> Div {
        let pick = self.session.pick.clone();
        let p = provider.to_owned();
        let mut list = div()
            .id("models-list")
            .flex()
            .flex_col()
            .max_h(t.len(280.0))
            .overflow_y_scroll();
        for (i, (_, model)) in self
            .models
            .iter()
            .filter(|(id, _)| id == provider)
            .enumerate()
        {
            let chosen = matches!(&pick, Pick::Model { model: m, .. } if m == model);
            let (provider, model) = (provider.to_owned(), model.clone());
            list = list.child(
                MenuRow::new(("model", i), model.clone())
                    .checked(chosen)
                    .render(t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.session.pick = Pick::Model {
                            provider: provider.clone(),
                            model: model.clone(),
                        };
                        this.keep_steer();
                        this.menu = None;
                        cx.notify();
                    })),
            );
        }
        menu(t)
            .child(menu_label(provider_name(provider), t))
            .child(
                MenuRow::new("any-model", "Any model")
                    .hint("kael picks")
                    .checked(pick == Pick::Provider(p.clone()))
                    .render(t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.session.pick = Pick::Provider(p.clone());
                        this.keep_steer();
                        this.menu = None;
                        cx.notify();
                    })),
            )
            .child(list)
    }

    fn mode_menu(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let mut m = menu(t).child(menu_label("Mode", t));
        for mode in Mode::ALL {
            m = m.child(
                MenuRow::new(("mode", mode as usize), mode.label())
                    .hint(mode.meaning())
                    .checked(self.session.mode == mode)
                    .render(t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.session.mode = mode;
                        this.keep_steer();
                        this.menu = None;
                        cx.notify();
                    })),
            );
        }
        m
    }

    fn effort_menu(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let mut m = menu(t).child(menu_label("Effort", t));
        for e in [Effort::Default, Effort::Low, Effort::Medium, Effort::High] {
            m = m.child(
                MenuRow::new(("effort", e as usize), effort_label(e))
                    .hint(match e {
                        Effort::Default => "Each model's own",
                        Effort::Low => "Quick edits",
                        Effort::Medium => "Most work",
                        Effort::High => "Hard bugs, reviews",
                    })
                    .checked(self.session.effort == e)
                    .render(t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.session.effort = e;
                        this.keep_steer();
                        this.menu = None;
                        cx.notify();
                    })),
            );
        }
        m
    }

    /// A menu that opens upward from its trigger and closes on a click elsewhere.
    pub(crate) fn popover(
        &self,
        content: Div,
        t: Type,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.popover_on(content, false, t, cx)
    }

    /// A popover that shares its trigger's right edge, for a trigger at the right of the
    /// window, so the menu opens leftwards instead of past the window's edge.
    pub(crate) fn popover_end(
        &self,
        content: Div,
        t: Type,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.popover_on(content, true, t, cx)
    }

    fn popover_on(
        &self,
        content: Div,
        end: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // Absolute against the trigger (which is `relative`), so the menu sits right above it
        // and shares its left (or right) edge instead of floating wherever the anchor landed.
        deferred(
            div()
                .absolute()
                .bottom(t.control() + px(6.0))
                .when(end, |d| d.right_0())
                .when(!end, |d| d.left_0())
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }))
                .child(enter("popover", content, 6.0)),
        )
        .with_priority(1)
    }

    /// Who is asking and what for: "Codex wants to run", and the label of the yes button.
    fn approval_words(&self, tool: &str) -> (String, String, &'static str) {
        let who = self.asker();
        let (verb, yes) = match tool {
            "Bash" | "Shell" | "run_command" | "exec" => ("run".to_string(), "Run"),
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "apply_patch" => {
                ("change".to_string(), "Allow")
            }
            other => (format!("use {other} for"), "Allow"),
        };
        (who, verb, yes)
    }

    /// The approval the turn waits on, as a card across the top of the composer: what the AI
    /// wants to do, the command and where it runs, then Always allow, Not now and the yes.
    fn approval_bar(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let Some(a) = &self.session.approval else {
            return div();
        };
        let (who, verb, yes) = self.approval_words(&a.tool);
        let title = div()
            .flex()
            .items_center()
            .gap(t.len(5.0))
            .child(div().flex_none().child(format!("{who} wants to {verb}")))
            .child(
                // One line: the body below shows the whole of it.
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(face::MONO)
                    .text_size(t.mono())
                    .child(a.headline()),
            );
        let command = div()
            .flex()
            .flex_col()
            .gap(t.len(4.0))
            .px(t.len(12.0))
            .py(t.len(8.0))
            .rounded(Radius::CONTROL)
            .bg(Palette::well())
            .border_1()
            .border_color(Palette::line())
            .child(
                div()
                    .flex()
                    .gap(t.len(8.0))
                    .font_family(face::MONO)
                    .text_size(t.mono())
                    .child(div().text_color(Palette::faint()).child(if yes == "Run" {
                        "$"
                    } else {
                        "›"
                    }))
                    .child(div().min_w_0().child(a.summary.clone())),
            )
            .child(
                div()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(format!(
                        "in {}",
                        crate::sessions::tilde(&self.session.folder)
                    )),
            );
        let mut card = AskCard::new(title).body(command);
        if let Some(why) = &a.no_always {
            card = card.note(why.clone());
        }
        if let Some(always) = &a.always {
            // Plain words on the button; the exact rule it saves in the tooltip.
            let words = turnout_core::infrastructure::rules::always_words(always);
            card = card.action(Action::new(
                Button::new("allow-always", format!("Always allow {words} here")).tooltip(
                    format!(
                        "Saves the rule {always} in this folder's settings, so it isn't asked again."
                    ),
                ),
                cx.listener(|this, _, _, cx| this.approve(ApprovalAnswer::Always, cx)),
            ));
        }
        card.action(Action::new(
            Button::new("not-now", "Not now")
                .kind(Kind::Quiet)
                .tooltip("Say no. Type in the box below to tell it what to do instead."),
            cx.listener(|this, _, w, cx| this.refuse(w, cx)),
        ))
        .main(Action::new(
            Button::new("allow-once", yes).key(crate::ui::cmd_enter()),
            cx.listener(|this, _, _, cx| this.approve(ApprovalAnswer::Once, cx)),
        ))
        .render(t)
    }

    /// The AI's questions, one at a time, as a panel across the top of the composer: the
    /// question, its choices, Back, Skip, and Next (Answer on the last one). The dashes at the
    /// top show the questions; one already reached shows again on a click. The choice rows are
    /// stops for Tab like the buttons, and Up and Down move between them.
    fn question_panel(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let (Some(qs), Some(picks)) = (&self.session.questions, &self.picks) else {
            return div();
        };
        let total = qs.questions.len();
        let qi = self.page.min(total.saturating_sub(1));
        let Some(q) = qs.questions.get(qi) else {
            return div();
        };
        let title = match &qs.from {
            Some(server) => format!("{server} needs your answer"),
            None => format!("{} has a question", self.asker()),
        };
        let mut card = AskCard::new(title);
        if total > 1 {
            let mut pager = div().flex().items_center().gap(t.len(3.0));
            for i in 0..total {
                let dash = div()
                    .w(t.len(10.0))
                    .h(px(2.0))
                    .rounded(Radius::MARK)
                    .bg(if i == qi {
                        Palette::text2()
                    } else if i <= self.reached {
                        Palette::muted()
                    } else {
                        Palette::line_strong()
                    });
                // A taller strip than the dash, so it is easy to hit.
                let mut hit = div()
                    .id(("question-page", i))
                    .flex()
                    .items_center()
                    .h(t.len(14.0))
                    .child(dash);
                if i != qi && i <= self.reached {
                    hit = hit
                        .cursor_pointer()
                        .tooltip(crate::tooltip::text(format!("Question {}", i + 1)))
                        .on_click(cx.listener(move |this, _, _, cx| this.go_to_question(i, cx)));
                }
                pager = pager.child(hit);
            }
            card = card.aside(
                div()
                    .flex()
                    .items_center()
                    .gap(t.len(10.0))
                    .child(pager)
                    .child(
                        div()
                            .text_size(t.small())
                            .text_color(Palette::muted())
                            .child(format!("{} of {total}", qi + 1)),
                    ),
            );
        }
        let mut panel = div().flex().flex_col().gap(t.len(8.0));
        if let Some(note) = qs
            .note
            .as_ref()
            .filter(|n| !n.trim().is_empty() && **n != q.text)
        {
            panel = panel.child(
                div()
                    .text_size(t.small())
                    .text_color(Palette::text2())
                    .child(note.clone()),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap(t.len(8.0))
                .child(q.text.clone())
                .child(
                    div()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child(q.hint()),
                ),
        );
        let chosen = picks.labels.get(qi).cloned().unwrap_or_default();
        let multi = q.multi;
        let rows = &self.card_rows;
        for (ci, c) in q.choices.iter().enumerate() {
            let on = chosen.contains(&c.label);
            let label = c.label.clone();
            let row = div()
                .id(("choice", qi * 100 + ci))
                .flex()
                .items_center()
                .gap(t.len(10.0))
                .h(t.len(34.0))
                .px(t.len(12.0))
                .rounded(Radius::CONTROL)
                .border_1()
                .border_color(if on {
                    Palette::text2()
                } else {
                    Palette::line()
                })
                .when(on, |d| d.bg(Palette::raised()))
                .cursor_pointer()
                .hover(|s| s.bg(Palette::hover()))
                .child(tick(on, q.multi, t))
                .child(div().flex_none().child(c.label.clone()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_right()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child(c.description.clone()),
                );
            panel = panel.child(rows.stop(row, ci).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let (Some(qs), Some(picks)) = (&this.session.questions, &mut this.picks) {
                        picks.pick(qs, qi, &label);
                    }
                    // One choice is the whole answer: the typed one goes, from the box too.
                    if !multi {
                        this.composer.update(cx, |a, cx| a.set_text("", cx));
                    }
                    cx.notify();
                },
            )));
        }
        // A closed list takes no answer of one's own, so it offers no row for one.
        if q.other {
            let typed = picks.other.get(qi).is_some_and(|o| !o.trim().is_empty());
            let typed_only = q.typed();
            let row = div()
                .id("choice-other")
                .flex()
                .items_center()
                .gap(t.len(10.0))
                .h(t.len(34.0))
                .px(t.len(12.0))
                .rounded(Radius::CONTROL)
                .border_1()
                .border_dashed()
                .border_color(Palette::line())
                .text_color(if typed {
                    Palette::text()
                } else {
                    Palette::muted()
                })
                .cursor_pointer()
                .child(tick(typed, q.multi, t))
                .child(div().min_w_0().truncate().child(if typed {
                    picks.other[qi].clone()
                } else if typed_only {
                    "Your answer, type it below…".to_string()
                } else {
                    "Something else, type it below…".to_string()
                }));
            panel = panel.child(rows.stop(row, q.choices.len()).on_click(cx.listener(
                move |this, _, w, cx| {
                    if let (Some(qs), Some(picks)) = (&this.session.questions, &mut this.picks) {
                        if !qs.questions.get(qi).is_some_and(|q| q.multi) {
                            if let Some(l) = picks.labels.get_mut(qi) {
                                l.clear();
                            }
                        }
                    }
                    let focus = this.composer.read(cx).focus_handle(cx);
                    w.focus(&focus, cx);
                    cx.notify();
                },
            )));
        }
        let answered = picks.answered(qi);
        let last = qi + 1 >= total;
        let needed = qs.needed(qi);
        let (skip, skip_hint) = if needed {
            ("Decline", "Never answered for you. The form needs this one.")
        } else if q.field.is_some() {
            ("Skip", "Never answered for you. Skip leaves this one empty.")
        } else {
            ("Skip", "Never answered for you. Skip leaves just this one out.")
        };
        // What is wrong with this answer stands where the hint was, so nothing above moves.
        let note = match picks.error(qi) {
            Some(error) => div()
                .id("question-error")
                .text_color(Palette::failed())
                .child(error.to_owned()),
            None => div().id("question-hint").child(skip_hint),
        };
        let mut card = card.body(panel).note(note);
        if qi > 0 {
            card = card.action(Action::new(
                Button::new("question-back", "Back")
                    .kind(Kind::Quiet)
                    .key(crate::card_keys::back_key())
                    .tooltip("The question before. Answers are kept."),
                cx.listener(move |this, _, _, cx| this.go_to_question(qi - 1, cx)),
            ));
        }
        card.action(Action::new(
            Button::new("skip-questions", skip).kind(Kind::Quiet),
            cx.listener(|this, _, _, cx| this.skip_question(cx)),
        ))
        .main(Action::new(
            Button::new("answer", if last { "Answer" } else { "Next" })
                .key(crate::ui::cmd_enter())
                .disabled(!answered),
            cx.listener(|this, _, _, cx| this.next_question(cx)),
        ))
        .render(t)
    }

    /// Who is asking: the provider the running turn is on.
    pub(crate) fn asker(&self) -> String {
        self.session
            .turns
            .last()
            .and_then(|t| t.route.as_ref())
            .map_or_else(
                || "The AI".to_string(),
                |r| provider_name(&r.provider).to_string(),
            )
    }
}

/// Attachments in the message box before they go to one sideways row.
const MANY: usize = 6;

/// A queued message on one line: a newline would draw a second line outside the row's fixed height.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod queue_tests {
    use super::one_line;

    #[test]
    fn queued_text_collapses_to_one_line() {
        assert_eq!(one_line("a\n\nb  c\r\n d"), "a b c d");
        assert_eq!(one_line("  "), "");
    }
}

const IMAGES: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// An attachment waiting in the composer: a preview or a type mark, its name, and what it is.
/// `size` is the file's size once known (see [`crate::file_facts`]): drawing never reads it.
fn attachment_card(path: &str, folder: &str, size: Option<u64>, t: Type) -> Div {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let image = IMAGES.contains(&ext.as_str());
    let size = size.map(turnout_core::domain::attachment::size_label);
    let in_folder = !folder.is_empty() && path.starts_with(folder);
    let kind = if image {
        "Image".to_string()
    } else if in_folder {
        "File in this folder".to_string()
    } else {
        "Sent as a path".to_string()
    };
    let line = match size {
        Some(size) if !in_folder || image => format!("{kind} · {size}"),
        _ => kind,
    };
    let tile = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(t.len(34.0))
        .rounded(Radius::ROW)
        .overflow_hidden()
        .bg(Palette::raised());
    let tile = if image {
        tile.child(
            gpui::img(std::path::PathBuf::from(path))
                .size_full()
                .object_fit(gpui::ObjectFit::Cover),
        )
    } else {
        let mark = match ext.as_str() {
            "log" | "txt" => Icon::Log,
            "mp4" | "mov" | "webm" => Icon::Video,
            "md" => Icon::FileText,
            _ => Icon::File,
        };
        tile.child(mark.view(t.icon(), Palette::text2()))
    };
    div()
        .flex()
        .items_center()
        .gap(t.len(10.0))
        .h(t.len(48.0))
        .max_w(t.len(300.0))
        .pl(t.len(6.0))
        .pr(t.len(10.0))
        .rounded(Radius::CARD)
        .border_1()
        .border_color(Palette::line())
        .bg(Palette::surface())
        .child(tile)
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .when(!image, |d| d.font_family(face::MONO).text_size(t.mono()))
                        .child(name),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child(line),
                ),
        )
}

/// A choice's box: a square for pick-any, a round one for pick-one, filled when chosen.
pub(crate) fn tick(on: bool, multi: bool, t: Type) -> Div {
    let size = t.len(14.0);
    let d = div()
        .flex_none()
        .size(size)
        .flex()
        .items_center()
        .justify_center();
    let d = if multi {
        d.rounded(Radius::KEY)
    } else {
        d.rounded_full()
    };
    if on {
        d.bg(Palette::text()).child(
            div()
                .size(t.len(6.0))
                .when(multi, |d| d.rounded(Radius::MARK))
                .when(!multi, |d| d.rounded_full())
                .bg(Palette::bg()),
        )
    } else {
        d.border_1().border_color(Palette::line_strong())
    }
}

fn composer_trigger_label(mode: Mode, pick: &Pick, effort: Effort) -> String {
    let mut parts = vec![match mode {
        Mode::Auto => "Full auto".to_owned(),
        _ => mode.label().to_owned(),
    }];
    match pick {
        Pick::Auto => {}
        Pick::Provider(p) => parts.push(provider_name(p)),
        Pick::Model { model, .. } => parts.push(model.clone()),
    }
    if effort != Effort::Default {
        parts.push(effort_label(effort).to_owned());
    }
    parts.join(" \u{b7} ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_label_stays_compact_and_avoids_duplicate_auto() {
        assert_eq!(
            composer_trigger_label(Mode::Auto, &Pick::Auto, Effort::Default),
            "Full auto"
        );
        assert_eq!(
            composer_trigger_label(Mode::Ask, &Pick::Auto, Effort::Default),
            "Ask"
        );
        assert_eq!(
            composer_trigger_label(Mode::Plan, &Pick::Provider("claude".into()), Effort::High),
            "Plan \u{b7} Claude \u{b7} High"
        );
    }
}
