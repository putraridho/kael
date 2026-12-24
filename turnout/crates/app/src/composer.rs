//! The composer and what sits on it: the AI's questions and the approval the turn waits on,
//! messages queued behind the running turn, attachments, the button that steers the next turn
//! (see [`crate::steer_menu`]), the context ring, and Stop beside Send.

use gpui::{deferred, div, prelude::*, px, Context, Div, Focusable, Pixels, SharedString};
use turnout_core::domain::asks::{ApprovalAnswer, MERGES_WORK};
use turnout_core::infrastructure::engine::provider_name;

use crate::card_body::{More, Rows};
use crate::floating::noted;
use crate::icon::Icon;
use crate::input::Height;
use crate::motion::{unfold, First, Piece};
use crate::steer_label::{Bar, Beside};
use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{enter, Action, AskCard, Button, Kind};
use crate::window::Workspace;

/// The height of a line in the message box.
const ROW: f32 = 20.0;

/// How tall the message box may get.
pub(crate) const MESSAGE: Height = Height {
    min: px(20.0),
    max_rows: 10,
};

/// How many rows a reply to a card may take in a window `height` high: as many as leave the card
/// a few lines to show, but two in the lowest one.
fn reply_rows(height: Pixels, t: Type) -> usize {
    /// What the window needs besides the reply's rows, with a little of the card's body.
    const REST: f32 = 425.0;
    let rows = (height - t.len(REST)) / t.len(ROW);
    (rows.max(2.0) as usize).min(MESSAGE.max_rows)
}

/// What the window needs besides the message, what is queued before it and the cards over it: the
/// title bar, the edges and buttons of the box, and a little of the chat.
const REST: f32 = 250.0;

/// How high a queued message is with the space over it, and the head of their list with its
/// edges.
const QUEUED: f32 = 38.0;
const QUEUE_HEAD: f32 = 58.0;

/// How high an attached file is, with the space under it.
const FILE: f32 = 58.0;

/// How many queued messages show before they scroll, with `room` for them and the message: half
/// of it, but one and the start of the next in any window.
fn queue_rows(room: Pixels, t: Type) -> f32 {
    ((room / 2.0 - t.len(QUEUE_HEAD)) / t.len(QUEUED)).clamp(1.5, 6.0)
}

/// How many rows a message may take with `room` for it, and two in any window.
fn message_rows(room: Pixels, t: Type) -> usize {
    ((room / t.len(ROW)).max(2.0) as usize).min(MESSAGE.max_rows)
}

impl Workspace {
    /// A long message scrolls sooner in a low window: a reply so that it leaves room for the card
    /// it's about, any other so that the box stays in the window with its buttons.
    pub(crate) fn fit_message_box(&self, window: Pixels, t: Type, cx: &mut Context<Self>) {
        let max_rows = if self.asking() {
            reply_rows(window, t)
        } else {
            let room = self.message_room(t);
            let queue = match self.session.queue.len() {
                0 => px(0.0),
                n => t.len(QUEUE_HEAD) + t.len(QUEUED) * queue_rows(room, t).min(n as f32),
            };
            message_rows(room - queue, t)
        };
        let height = Height {
            max_rows,
            ..MESSAGE
        };
        self.composer.update(cx, |a, cx| a.set_height(height, cx));
    }

    /// The height the message and the queue share, beside the chat and the heads of the cards
    /// over the box, whose rows give way to them.
    fn message_room(&self, t: Type) -> Pixels {
        let files = match self.attachments.len() {
            0 => 0.0,
            _ if self.files_in_a_row(t) => FILE,
            n => FILE * n as f32,
        };
        self.room_with_files(t) - t.len(files)
    }

    /// [`Self::message_room`], with the attached files.
    fn room_with_files(&self, t: Type) -> Pixels {
        self.window_height - t.len(REST) - self.plan_least(t) - self.workers_least(t)
    }

    /// Whether the attached files are in one row that scrolls sideways: many are, and a few that
    /// would leave the message too little of a low window, each in a line of its own as they are
    /// in a narrow chat.
    fn files_in_a_row(&self, t: Type) -> bool {
        /// The rows of the message that they leave.
        const LEFT: f32 = 5.0;
        let files = self.attachments.len();
        files > MANY || files > 1 && self.room_with_files(t) - t.len(FILE * files as f32) < t.len(ROW * LEFT)
    }

    /// Whether the plan and the workers show over the box: not in a window too low for them and a
    /// card that waits on the person, or what is queued and attached. They're back once that is
    /// gone.
    pub(crate) fn cards_fit(&self, t: Type) -> bool {
        /// The least height of a window with room for them.
        const ROOM: f32 = 580.0;
        /// What the chat can still give up of its own part of [`REST`].
        const SPARE: f32 = 60.0;
        let fits = if self.asking() {
            self.window_height >= t.len(ROOM)
        } else {
            let queue = if self.session.queue.is_empty() { 0.0 } else { QUEUE_HEAD + QUEUED * 1.5 };
            self.message_room(t) + t.len(SPARE) >= t.len(queue + ROW * 2.0)
        };
        fits || self.plan_edit.is_some()
    }

    pub(crate) fn composer_dock(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let dock = div()
            .flex()
            .flex_col()
            // In a low window a card gives way, not the message box under it.
            .min_h_0()
            .w_full()
            .px(t.len(32.0))
            .pb(t.len(20.0))
            .gap(t.len(8.0));
        let status = self.status_line(t).map(|line| line.flex_none());
        let cards = self.cards_fit(t);
        dock.children(status).child(
            div()
                .flex()
                .flex_col()
                .min_h_0()
                .children(self.command_menu(t, cx))
                .children(self.plan_card(t, cx).filter(|_| cards))
                .children(self.workers_panel(t, cx).filter(|_| cards))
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
        let mut rows = div()
            .id("queued-rows")
            .flex()
            .flex_col()
            .gap(gap)
            .max_h(t.len(QUEUED) * queue_rows(self.message_room(t), t))
            .overflow_y_scroll();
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
            rows = rows.children(shown.map(|s| unfold(s, gap, row)));
        }
        col.child(rows)
    }

    /// Whether a card waits on the person.
    pub(crate) fn asking(&self) -> bool {
        self.session.approval.is_some() || self.session.questions.is_some()
    }

    fn composer_box(&self, t: Type, cx: &mut Context<Self>) -> Div {
        self.moving.borrow_mut().queued(self.session.queue.len());
        let busy = self.session.busy();
        let asking = self.asking();
        let mut outer = div()
            .flex()
            .flex_col()
            // Whole, with its buttons, whatever is over it; a card in it gives way.
            .map(|d| if asking { d.min_h_0() } else { d.flex_none() })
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
        let mut boxed = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(t.len(8.0))
            .p(t.len(12.0));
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
            // doesn't grow; sooner in a low window.
            let many = self.files_in_a_row(t);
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
                .line_height(t.len(ROW))
                .child(self.composer.clone()),
        );

        // Stop fades in and out in its place beside Send; once the turn is over a press on it
        // does nothing.
        let stop = busy && !asking;
        let shows = self
            .moving
            .borrow_mut()
            .buttons(("stop", 0), stop, false, 0);
        let stop = (stop || shows > 0.0).then_some((stop, shows));
        let ring = self.session.context_percent().map(|pct| {
            move || {
                div()
                    .id("context")
                    .mr_auto()
                    .tooltip(crate::tooltip::text(format!(
                        "{pct}% of the context window used"
                    )))
                    .child(crate::ui::usage_ring(pct, t))
            }
        });
        // How much of Stop shows: its key too, its word, or only its mark.
        let stop_button = |less: usize| {
            let button = Button::new("stop", "Stop")
                .icon(Icon::Stop)
                .icon_only(less > 1);
            if less == 0 {
                button.key("Esc").render(t)
            } else {
                button.tooltip("Stop (Esc)").render(t)
            }
        };
        let row = |with_ring: bool| {
            let ring = ring.as_ref().filter(|_| with_ring).map(|ring| ring());
            let row = div().flex().w_full().items_center().justify_end();
            row.gap(t.len(6.0)).children(ring)
        };
        // What may stand beside the one button: with the context, without it, and then without
        // Send's word. For each, the room it takes at the least while a turn runs, and what
        // shows, in full and then with ever less of Stop and Send. The button and the context
        // keep that room free all the time, so neither moves when a turn starts or ends; only
        // Send gets wider as its word changes, with Stop beside it.
        let beside = [(true, false), (false, false), (false, true)]
            .into_iter()
            .filter(|(with_ring, _)| ring.is_some() || !with_ring)
            .map(|(with_ring, icon_only)| {
                let send = Button::new("send", "Queue").icon(Icon::Send);
                let least = row(with_ring)
                    .child(stop_button(2))
                    .child(send.icon_only(icon_only).render(t));
                let shown = (0..4)
                    .filter(|less| stop.is_some() || *less > 1)
                    .map(|less| {
                        row(with_ring)
                            .children(stop.map(|(works, shows)| {
                                stop_button(less).opacity(shows).when(works, |d| {
                                    d.on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                                })
                            }))
                            .child(self.send_button(t, less > 2, asking, busy, cx))
                            .into_any_element()
                    })
                    .collect();
                Beside {
                    least: least.into_any_element(),
                    shown,
                }
            })
            .collect();
        let name = self.steer_words().model;
        let bar = Bar::new(self.steer_button(t, cx), name, beside, t);
        outer.child(boxed.child(bar)).child(noted(&self.slash.message_box, px(1.0)))
    }

    /// Send, by the name of what it does now.
    fn send_button(
        &self,
        t: Type,
        icon_only: bool,
        asking: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let label = if self.session.questions.is_some() {
            "Reply"
        } else if asking {
            "Tell it"
        } else if busy || self.session.must_wait() {
            "Queue"
        } else {
            "Send"
        };
        Button::new("send", label)
            .icon(Icon::Send)
            .icon_only(icon_only)
            // While a card asks, its own yes is the one main action: Send steps back.
            .kind(if asking { Kind::Secondary } else { Kind::Primary })
            .render(t)
            .on_click(cx.listener(|this, _, w, cx| this.submit(w, cx)))
    }

    pub(crate) fn trigger(
        id: &'static str,
        lead: gpui::AnyElement,
        label: String,
        open: bool,
        t: Type,
    ) -> gpui::Stateful<Div> {
        Self::trigger_box(id, open, t).child(lead).child(label)
    }

    /// A menu's button without what it shows.
    pub(crate) fn trigger_box(id: &'static str, open: bool, t: Type) -> gpui::Stateful<Div> {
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
            MERGES_WORK => ("merge".to_string(), "Merge"),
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
        let whole: Vec<&str> = match a.asked.lines.as_slice() {
            [] => a.summary.lines().collect(),
            lines => lines.iter().map(String::as_str).collect(),
        };
        let marked = yes != "Run";
        let whole = whole.into_iter().map(|text| {
            let color = match text.as_bytes().first() {
                Some(b'+') if marked => Palette::added(),
                Some(b'-') if marked => Palette::failed(),
                _ => Palette::text(),
            };
            // An empty line is as tall as the others.
            let text = if text.is_empty() { " " } else { text };
            div().text_color(color).child(text.to_owned())
        });
        let left_out = (a.asked.left_out > 0).then(|| {
            let n = a.asked.left_out;
            format!("{n} more {} not shown here", if n == 1 { "line is" } else { "lines are" })
        });
        let small = 1 + a.asked.notes.len() + usize::from(left_out.is_some());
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
                    .child(div().flex().flex_col().flex_1().min_w_0().children(whole)),
            )
            .children(left_out.map(|left_out| {
                div()
                    .text_size(t.small())
                    .text_color(Palette::needs())
                    .child(left_out)
            }))
            .children(a.asked.notes.iter().map(|note| {
                div()
                    .text_size(t.small())
                    .text_color(Palette::text2())
                    .child(note.clone())
            }))
            .child(
                div()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(format!(
                        "in {}",
                        crate::sessions::tilde(&self.session.folder)
                    )),
            );
        // The small lines under it, the folder's the last, count as one more.
        let more = More {
            one: "line",
            pieces: vec![Rows {
                each: line(t.mono()),
                last: (t.len(4.0) + line(t.small())) * small as f32,
                under: t.len(8.0) + px(1.0),
            }],
        };
        let mut card = AskCard::new(title).body(command);
        if let Some(why) = &a.no_always {
            card = card.note(why.clone());
        }
        if let Some(always) = &a.always {
            // Plain words on the button; the exact rule it saves in the tooltip.
            let words = turnout_core::infrastructure::rules::always_words(always);
            card = card.action(Action::new(
                // It lasts, so all of what it allows can be read, however long that is.
                Button::new("allow-always", format!("Always allow {words} here"))
                    .wraps()
                    .tooltip(format!(
                        "Saves the rule {always} in this folder's settings, so it isn't asked again."
                    )),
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
        .render(&self.card_scroll, more, t)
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
        if let Some(note) = qs
            .note
            .as_ref()
            .filter(|n| !n.trim().is_empty() && **n != q.text)
        {
            card = card.body(
                div()
                    .text_size(t.small())
                    .text_color(Palette::text2())
                    .child(note.clone()),
            );
        }
        card = card.subject(one_line(&q.text)).body(
            div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap(t.len(8.0))
                // A long one wraps rather than run out of the card.
                .child(div().min_w_0().child(q.text.clone()))
                .child(
                    div()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child(q.hint()),
                ),
        );
        let (tall, gap) = (t.len(34.0), t.len(8.0));
        let mut panel = div().flex().flex_col().gap(gap);
        let chosen = picks.labels.get(qi).cloned().unwrap_or_default();
        let multi = q.multi;
        let rows = |row, i| self.card_row(row, i);
        for (ci, c) in q.choices.iter().enumerate() {
            let on = chosen.contains(&c.label);
            let label = c.label.clone();
            let row = div()
                .id(("choice", qi * 100 + ci))
                .flex()
                .items_center()
                .gap(t.len(10.0))
                .h(tall)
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
            panel = panel.child(rows(row, ci).on_click(cx.listener(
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
                .h(tall)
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
            panel = panel.child(rows(row, q.choices.len()).on_click(cx.listener(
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
        let mut more = More {
            one: "choice",
            pieces: vec![Rows::of(tall + gap)],
        };
        // One that is typed has lines to read: the note's, the question's with its hint, which may
        // be under it, and the answer's.
        if q.choices.is_empty() {
            more.one = "line";
            let question = Rows {
                last: gap + line(t.small()),
                ..Rows::of(line(t.body()))
            };
            let note = Rows::of(line(t.small()));
            more.pieces.splice(0..0, [note, question]);
        }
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
        .render(&self.card_scroll, more, t)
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

/// The height of a line of text of `size`.
fn line(size: Pixels) -> Pixels {
    size * 1.5
}

/// Attachments in the message box before they go to one sideways row.
const MANY: usize = 6;

/// `text` on one line: a newline would draw a second line outside a row of fixed height.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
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

#[cfg(test)]
mod queue_tests {
    use super::{message_rows, one_line, queue_rows, reply_rows};
    use crate::theme::{TextSize, Type};
    use gpui::px;

    #[test]
    fn a_long_reply_leaves_room_for_the_card_it_is_about() {
        let rows = |height: f32, size| {
            let t = Type {
                size,
                ..Type::default()
            };
            reply_rows(px(height), t)
        };
        assert_eq!(rows(820.0, TextSize::Default), 10);
        assert_eq!(rows(600.0, TextSize::Default), 8);
        assert_eq!(rows(600.0, TextSize::Larger), 2);
        assert_eq!(rows(300.0, TextSize::Larger), 2);
    }

    #[test]
    fn a_long_message_and_a_long_queue_leave_each_other_room() {
        let t = Type::default();
        let shares = |room: f32| (queue_rows(px(room), t), message_rows(px(room), t));
        assert_eq!(shares(1000.0), (6.0, 10));
        assert_eq!(shares(300.0), (92.0 / 38.0, 10));
        assert_eq!(shares(100.0), (1.5, 5));
        assert_eq!(shares(-50.0), (1.5, 2));
    }

    #[test]
    fn queued_text_collapses_to_one_line() {
        assert_eq!(one_line("a\n\nb  c\r\n d"), "a b c d");
        assert_eq!(one_line("  "), "");
    }
}
