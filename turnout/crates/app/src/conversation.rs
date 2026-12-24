//! The conversation: each turn with what was sent, where it went and why, its steps (folded
//! when there are many, failed ones kept in view), the answer as it streams, the files it
//! changed and how it ended.

use std::ops::Range;

use gpui::{
    div, prelude::*, px, Context, Div, FontWeight, HighlightStyle, Hsla, SharedString, StyledText,
};
use turnout_core::application::Provider;
use turnout_core::domain::transcript::{
    failed_models, fold_steps, is_switch_cost, no_route_words, plain_note, step_words, Failed,
    Step, StepState, Turn, TurnEnd,
};
use turnout_core::infrastructure::engine::{now_ms, provider_name};

use crate::answers::{shown_code, Cut};
use crate::file_facts::Fact;
use crate::icon::{self, Icon};
use crate::status::Tone;
use crate::motion::{rolled, unfold, First, Piece, TextId, Words};
use turnout_core::domain::motion::{Pace, REST_MS};
use crate::prose::{Block, Line, Mark};
use crate::sessions::folder_name;
use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{counts, enter, Button, Kind};
use crate::selection::Noted;
use crate::web_image::WebImage;
use crate::transcript::{Turns, TURN, WITHIN};
use crate::window::Workspace;

/// "0:42" or "12:05" for a span in ms.
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

impl Workspace {
    pub(crate) fn conversation(
        &self,
        t: Type,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(12.0))
            .px(t.len(32.0))
            .py(t.len(16.0))
            .border_b_1()
            .border_color(Palette::line())
            .bg(Palette::bg())
            .child({
                let title = div()
                    .flex_1()
                    .min_w_0()
                    .font_family(face::SERIF)
                    .text_size(t.headline())
                    .line_height(gpui::relative(1.2));
                match &self.title_edit {
                    Some((field, _)) => title
                        .px(t.len(6.0))
                        .mx(-t.len(6.0))
                        .rounded(Radius::ROW)
                        .border_1()
                        .border_color(Palette::line_strong())
                        .bg(Palette::well())
                        // A click anywhere else keeps a changed title, as Enter does; one on or
                        // beside Cmd-K, which lies over it, is none here.
                        .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                            if this.palette.is_none() {
                                this.finish_rename(false, window, cx);
                            }
                        }))
                        .child(field.clone())
                        .into_any_element(),
                    None => title
                        .id("session-title")
                        // The bar over it says all of it; more lines would leave a card in a
                        // small window no room to be read.
                        .when(narrow, |d| d.truncate())
                        .cursor_text()
                        .tooltip(crate::tooltip::text("Double-click to rename"))
                        .on_click(cx.listener(|this, e: &gpui::ClickEvent, window, cx| {
                            if e.click_count() == 2 {
                                this.start_rename(window, cx);
                            }
                        }))
                        .child(self.session.title.clone())
                        .into_any_element(),
                }
            })
            .children(self.tags().into_iter().map(|tag| {
                div()
                    .flex_none()
                    .px(t.len(6.0))
                    .rounded(Radius::ROW)
                    .border_1()
                    .border_color(Palette::line())
                    .text_size(t.small())
                    .text_color(Palette::text2())
                    .child(format!("#{tag}"))
            }))
            .child(
                div()
                    .flex_none()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(
                        match self
                            .session
                            .began_ms()
                            .map(crate::when::dated)
                            .filter(|when| !when.is_empty())
                        {
                            Some(when) => format!("Started {when}"),
                            None => folder_name(&self.session.folder).to_owned(),
                        },
                    ),
            )
            .child(self.session_actions(t, cx));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("conversation")
                            .flex_1()
                            .min_h_0()
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                    this.selection_menu = None;
                                    this.selection_pointer = Some(ev.position);
                                    this.composer.update(cx, |area, cx| area.unselect(cx));
                                    if this.selection.borrow_mut().mouse_down(
                                        ev.position,
                                        ev.click_count,
                                        ev.modifiers.shift,
                                    ) {
                                        cx.notify();
                                    }
                                }),
                            )
                            .on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                    if this.selection.borrow().has_selection() {
                                        this.selection_menu = Some(ev.position);
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(Turns {
                                chat: cx.entity(),
                                t,
                            }),
                    )
                    .children(self.jump_button(t, cx)),
            )
            .child(self.composer_dock(t, cx))
    }

    /// A round arrow over the conversation's lower edge, while the person is away from its end:
    /// a press goes back to the newest text.
    fn jump_button(&self, t: Type, cx: &mut Context<Self>) -> Option<Div> {
        let away = self.away_from_end();
        let shows = self
            .moving
            .borrow_mut()
            .buttons(("jump-to-end", 0), away, false, 0);
        if shows == 0.0 && !away {
            return None;
        }
        // While a turn runs it shows that more is coming, and the arrow once pointed at.
        let pointed = self.over.contains(&("jump-to-end", 0));
        let keyed = self.keyed == Some("jump-to-end".into());
        let runs = self.running_clock();
        let arrow = {
            let mut moving = self.moving.borrow_mut();
            let arrow = pointed || !self.session.busy();
            moving.buttons(("jump-arrow", 0), arrow, keyed, 0)
        };
        let round = crate::ui::round_button("jump-to-end", t)
            .children((arrow > 0.0).then(|| {
                let icon = Icon::ArrowDown.view(t.icon(), Palette::text2());
                div().absolute().opacity(arrow).child(icon)
            }))
            .children((arrow < 1.0).then(|| {
                let dots = crate::mark::more_coming(runs, t);
                dots.absolute().opacity(1.0 - arrow)
            }))
            .on_hover(Self::pointer_on(("jump-to-end", 0), cx))
            .border_1()
            .border_color(Palette::line_strong())
            .bg(Palette::surface())
            .shadow(crate::ui::elevation())
            .tooltip(crate::tooltip::text("Jump to the newest text"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.land();
                cx.notify();
            }));
        Some(
            div()
                .absolute()
                .bottom(t.len(10.0))
                .left_0()
                .w_full()
                .flex()
                .justify_center()
                .opacity(shows)
                .child(round),
        )
    }

    /// What follows the turns: a turn running in another program, that the session is open in
    /// two places, and the last notice, which `comes` in.
    pub(crate) fn after_turns(&self, comes: bool, t: Type) -> Vec<gpui::AnyElement> {
        let mut after = Vec::new();
        if let Some(there) = &self.session.elsewhere.turn {
            after.push(crate::elsewhere::running_there(there, t).into_any_element());
        }
        if let Some(place) = self.session.elsewhere.place() {
            after.push(crate::elsewhere::two_places(place, t).into_any_element());
        }
        if let Some(notice) = &self.notice {
            let line = div()
                .text_size(t.small())
                .text_color(Palette::text2())
                .child(notice.clone());
            after.push(if comes {
                enter(SharedString::from(notice.clone()), line, 4.0).into_any_element()
            } else {
                line.into_any_element()
            });
        }
        after
    }

    /// What the AI is doing now, or how the newest turn ended, on one line just above the
    /// message box, so it's in view however far up the person has scrolled (see
    /// `crate::status`). Nothing before the first turn.
    pub(crate) fn status_line(&self, t: Type) -> Option<gpui::Stateful<Div>> {
        use crate::status::{status, Waiting};
        let turn = self.session.turns.last()?;
        let waiting = if self.session.approval.is_some() {
            Waiting::Approval
        } else if self.session.questions.is_some() {
            Waiting::Question
        } else if turnout_core::domain::live::slow_start(&self.session, now_ms()) {
            Waiting::Engine
        } else {
            Waiting::Nothing
        };
        let st = status(turn, waiting, now_ms());
        // Once the newest turn finished cleanly, the turn itself already carries its Done state
        // and elapsed time; hide the bottom bar so idle sessions stay uncluttered.
        if st.tone == Tone::Done {
            return None;
        }
        let of_tone = |needs| match st.tone {
            Tone::Busy => Palette::text(),
            Tone::Needs => needs,
            Tone::Done | Tone::Stopped => Palette::muted(),
            Tone::Failed => Palette::failed(),
        };
        let color: Hsla = of_tone(Palette::needs_text()).into();
        let light = self.running_clock();
        let mark = self.status_mark(st.tone, of_tone(Palette::needs()).into(), light, t);
        let running = turn.end.is_none();
        let took = match turn.took_ms {
            Some(took) if !running => Some(took),
            _ if running && turn.asked_ms > 0 => Some(now_ms().saturating_sub(turn.asked_ms)),
            _ => None,
        };
        let words = Words {
            main: st.words.to_owned(),
            rest: st.detail.clone(),
        };
        // What ends the turn or waits on the person shows now; the rest may wait its turn.
        let at_once = st.tone != Tone::Busy;
        let line = self.moving.borrow_mut().line(
            Piece::Status,
            &words,
            at_once,
            t.small() * 1.5,
            |words, at| {
                let toned = words.main == st.words && matches!(st.tone, Tone::Needs | Tone::Failed);
                let main = if st.tone == Tone::Busy {
                    crate::mark::lit(&words.main, 0, light)
                } else {
                    // Words on their way out keep the colour they had while the turn ran.
                    let quiet = words.main != st.words;
                    div()
                        .text_color(match (toned, quiet) {
                            (true, _) => color,
                            (_, true) => Palette::text2().into(),
                            _ => Palette::text().into(),
                        })
                        .child(words.main.clone())
                };
                let main = main.flex_none().font_weight(FontWeight::MEDIUM);
                let detail = if words.main == "Working" {
                    let before = words.main.chars().count() + 1;
                    let verb = |verb: &str| match light {
                        Some(_) => crate::mark::lit(verb, before, light),
                        None => in_color(Palette::text2())(verb),
                    };
                    step_label(&self.session.folder, &words.rest, verb, t)
                } else {
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(Palette::muted())
                        .child(words.rest.clone())
                };
                div()
                    .flex()
                    .items_baseline()
                    .gap(t.len(8.0))
                    .min_w_0()
                    .child(rolled(main, at.main))
                    .when(!words.rest.is_empty(), |d| d.child(rolled(detail, at.rest)))
            },
        );
        Some(
            div()
                .id("turn-status")
                .flex()
                .items_center()
                .gap(t.len(8.0))
                .min_w_0()
                .h(t.len(28.0))
                .px(t.len(4.0))
                .text_size(t.small())
                .child(mark)
                .child(line.flex_1())
                .when_some(took, |d, took| {
                    d.child(
                        div()
                            .flex_none()
                            .font_family(face::MONO)
                            .text_size(t.mono())
                            .text_color(Palette::muted())
                            .child(clock(took)),
                    )
                }),
        )
    }

    /// The clock of what loops while the turn runs, for the light on what is running; `None` with
    /// motion reduced, and while the turn waits on the person, when nothing is running.
    fn running_clock(&self) -> Option<u64> {
        let runs = self.session.turns.last().is_some_and(Turn::running)
            && self.session.approval.is_none()
            && self.session.questions.is_none();
        runs.then(|| self.moving.borrow_mut().looping()).flatten()
    }

    /// The mark in front of the status words: the working mark while the turn runs, then how it
    /// ended, or a dot in `color`. One gives way to the next over half a second.
    fn status_mark(&self, tone: Tone, color: Hsla, light: Option<u64>, t: Type) -> Div {
        let first = self.first(self.session.turns.last_number().unwrap_or(0));
        let now = match tone {
            Tone::Busy => 0,
            Tone::Done => 1,
            Tone::Stopped => 2,
            Tone::Needs | Tone::Failed => 3,
        };
        let shows = [0, 1, 2, 3].map(|mark| {
            let to = if mark == now { 1.0 } else { 0.0 };
            let piece = Piece::Mark(mark);
            self.moving.borrow_mut().share(piece, to, first, Pace::MARK)
        });
        let place = |mark: gpui::AnyElement, shows: f32| {
            (shows > 0.0).then(|| {
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(shows)
                    .child(mark)
            })
        };
        let icon = |icon: Icon, color: gpui::Rgba| icon.view(t.icon(), color).into_any_element();
        div()
            .relative()
            .flex_none()
            .size(t.icon())
            .children((shows[0] > 0.0).then(|| crate::mark::working(shows[0], light, t)))
            .children(place(icon(Icon::Done, Palette::added()), shows[1]))
            .children(place(icon(Icon::Stop, Palette::muted()), shows[2]))
            .children(place(crate::ui::dot(Some(color)).into_any_element(), shows[3]))
    }

    pub(crate) fn first_run(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let now = now_ms();
        let mut list = div().flex().flex_col().min_w_0().gap(t.len(6.0));
        for p in &self.providers {
            list = list.child(
                div()
                    .flex()
                    .items_start()
                    .min_w_0()
                    .gap(t.len(8.0))
                    .child(
                        div()
                            .flex_none()
                            .mt(px(2.0))
                            .child(icon::provider(&p.id, t.icon(), Palette::text2())),
                    )
                    .child(div().flex_none().w(t.len(110.0)).child(p.name.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(t.small())
                            .text_color(state_color(p, now))
                            .child(crate::ui::rich(&state_words(p, now))),
                    )
                    .children(self.ai_help("new-chat", p, &self.scroll, t, cx)),
            );
        }
        // With one that is ready, the others can wait: Details has them all.
        if !self.providers.iter().any(|p| p.ready) {
            list = list.children(self.look_again_button("new-chat", &self.scroll, t, cx));
        }
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .overflow_hidden()
            .gap(t.len(12.0))
            .p(t.len(16.0))
            .rounded(Radius::PANEL)
            .border_1()
            .border_color(Palette::line())
            .text_color(Palette::text2())
            .child("Ask for anything in this folder. Turnout runs on Kael, so the terminal sees this chat too.")
            .when(!self.providers.is_empty(), |d| d.child(list))
    }

    /// Lines `nth` of `count` of a long message sent, which is drawn a stretch at a time: a box
    /// as wide as a message gets, with its corners at its ends only.
    pub(crate) fn sent_part(
        &self,
        index: usize,
        turn: &Turn,
        nth: usize,
        count: usize,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        let cuts = self.answers.borrow_mut().sent(index, &turn.prompt);
        let lines = cuts.get(nth).and_then(|cut| turn.prompt.get(cut.clone()));
        let (top, bottom) = (nth == 0, nth + 1 == count);
        let popped = self.sent_popped(index);
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap(t.len(6.0))
            .children(top.then(|| self.sent_over(index, turn, popped, t, cx)).into_iter().flatten())
            .child(
                div()
                    .relative()
                    .top(px(6.0 * (1.0 - popped)))
                    .opacity(popped)
                    .w(gpui::relative(0.8))
                    .cursor_text()
                    .px(t.len(14.0))
                    .bg(Palette::surface())
                    .when(top, |d| d.pt(t.len(8.0)).rounded_t(Radius::PANEL))
                    .when(bottom, |d| d.pb(t.len(8.0)).rounded_b(Radius::PANEL))
                    .child(self.selectable_text(("sent", index), lines.unwrap_or_default())),
            )
    }

    /// How far along its way in the message that started turn `index` is.
    fn sent_popped(&self, index: usize) -> f32 {
        let first = self.first(index);
        let mut moving = self.moving.borrow_mut();
        moving.share(Piece::Sent(index), 1.0, first, Pace::POP)
    }

    /// What is over a message sent: its files, and where it was typed.
    fn sent_over(
        &self,
        index: usize,
        turn: &Turn,
        popped: f32,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let mut over = Vec::new();
        if !turn.attachments.is_empty() {
            // Attachments come up with the message, as one piece.
            let files = self.sent_attachments(index, &turn.attachments, t, cx);
            let files = div().relative().top(px(6.0 * (1.0 - popped))).child(files);
            over.push(files.into_any_element());
        }
        if let Some(place) = turn.typed_in {
            over.push(crate::elsewhere::typed_label(place, turn.asked_ms, t).into_any_element());
        }
        over
    }

    /// The head of turn `index`: what was sent, who answers, what happened on the way and its
    /// steps. A long message is drawn `apart`, over it.
    pub(crate) fn turn_head(
        &self,
        index: usize,
        turn: &Turn,
        apart: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut col = div().flex().flex_col().min_w_0().gap(t.len(WITHIN));
        let last = self.session.turns.last_number() == Some(index);
        // What was sent.
        let mut sent = div().flex().flex_col().items_end().gap(t.len(6.0));
        let first = self.first(index);
        let gap = t.len(WITHIN);
        let popped = self.sent_popped(index);
        if !apart {
            sent = sent.children(self.sent_over(index, turn, popped, t, cx));
        } else {
            sent = sent.pt(t.len(6.0));
        }
        if !turn.prompt.is_empty() && !apart {
            let sid = ("sent", index);
            let prompt_text = self.selectable_text(sid, &turn.prompt);
            sent = sent.child(
                crate::motion::pop(
                    popped,
                    div()
                        .cursor_text()
                        .px(t.len(14.0))
                        .py(t.len(8.0))
                        .child(prompt_text),
                    || div().rounded(Radius::PANEL).bg(Palette::surface()),
                )
                .max_w(gpui::relative(0.8)),
            );
        }
        let sent_at = crate::when::dated(turn.asked_ms);
        if turn.typed_in.is_none()
            && !sent_at.is_empty()
            && (!turn.prompt.is_empty() || !turn.attachments.is_empty())
        {
            sent = sent.child(
                div()
                    .text_size(t.small())
                    .text_color(Palette::faint())
                    .child(sent_at),
            );
        }
        col = col.child(sent);

        // Who's answering: one calm header row leading the turn, with any short routing reason
        // inline and full routing / cache-handoff telemetry on hover (and in Details).
        let running = turn.running();
        let took = match turn.took_ms {
            Some(took) => Some(took),
            None if running && turn.asked_ms > 0 => Some(now_ms().saturating_sub(turn.asked_ms)),
            None => None,
        };
        // A `!command` is a turn of one step with no model behind it.
        let shell = turnout_core::domain::transcript::shell_command(&turn.prompt).is_some();
        let (state, state_color): (&str, Hsla) = match &turn.end {
            None if last
                && (self.session.approval.is_some() || self.session.questions.is_some()) =>
            {
                ("Needs you", Palette::needs_text().into())
            }
            None if shell => ("Running", Palette::text().into()),
            None => (turn.activity(), Palette::text().into()),
            Some(TurnEnd::Done) => ("Done", Palette::muted().into()),
            Some(TurnEnd::Stopped) => ("Stopped", Palette::muted().into()),
            Some(TurnEnd::Failed(_)) => ("Failed", Palette::failed().into()),
            Some(TurnEnd::NoRoute(_)) => ("No model", Palette::failed().into()),
        };
        let (who_id, who, short_reason) = match &turn.route {
            Some(r) => (
                r.provider.clone(),
                format!("{} · {}", provider_name(&r.provider), r.model),
                r.short_reason(),
            ),
            None if shell => (String::new(), "Shell".to_owned(), None),
            // The same words as the line under the message box and the chat's row.
            None => (
                String::new(),
                turnout_core::domain::live::before_a_model(&self.session, now_ms()).to_owned(),
                None,
            ),
        };
        let mut meta_tip: Vec<String> = Vec::new();
        if let Some(route) = &turn.route {
            if !route.reason.is_empty() {
                meta_tip.push(route.plain(&provider_name(&route.provider)));
            }
        }
        for n in &turn.notes {
            if is_switch_cost(n) {
                meta_tip.push(plain_note(n));
            }
        }
        let who_row = div()
            .id(("turn-who", index))
            .flex()
            .items_center()
            .gap(t.len(8.0))
            .min_w_0()
            .child(if who_id.is_empty() {
                Icon::Auto
                    .view(t.icon(), Palette::text())
                    .into_any_element()
            } else {
                icon::provider(&who_id, t.icon(), Palette::text()).into_any_element()
            })
            .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(who))
            .when_some(short_reason, |d, reason| {
                d.child(
                    div()
                        .min_w_0()
                        // It gives way long before the name does.
                        .flex_shrink(1000.0)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child(format!("· {reason}")),
                )
            })
            .when_some(took, |d, took| {
                d.child(
                    div()
                        .flex_none()
                        .font_family(face::MONO)
                        .text_size(t.mono())
                        .text_color(Palette::muted())
                        .child(clock(took)),
                )
            })
            // While the newest turn runs, the line above the message box says what it's doing.
            .when(turn.end.is_some() || !last, |d| {
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(t.len(6.0))
                        .text_size(t.small())
                        .text_color(state_color)
                        .child(crate::ui::dot(Some(state_color)))
                        .child(state),
                )
            })
            .when(!meta_tip.is_empty(), |d| {
                d.tooltip(crate::tooltip::text(meta_tip.join("\n")))
            });
        col = col.child(who_row);

        // Failover switches and actionable engine notes sit below the speaker header.
        let carded = matches!(&turn.end, Some(TurnEnd::Failed(_) | TurnEnd::NoRoute(_)));
        let no_route_card = matches!(&turn.end, Some(TurnEnd::NoRoute(_)))
            && turn.switches.last().is_some_and(|s| s.to.is_none());
        if !no_route_card {
            if let Some(block) = self.switch_block(index, turn, t, cx) {
                let shown = self.moving.borrow_mut().fold(Piece::Switch(index), true, first);
                col = col.children(shown.map(|s| unfold(s, gap, block)));
            }
        }
        for (k, n) in turn.notes.iter().enumerate() {
            if is_switch_cost(n) || (carded && n.starts_with("[error]")) {
                continue;
            }
            let shown = self.moving.borrow_mut().fold(Piece::Note(index, k), true, first);
            col = col.children(shown.map(|s| unfold(s, gap, note_line(None, plain_note(n), t))));
        }

        // Reasoning and steps grouped tightly so they read as one work area rather than loose lines.
        let has_reasoning = !turn.reasoning.trim().is_empty();
        let has_steps = !turn.steps.is_empty();
        if has_reasoning || has_steps {
            let work_gap = t.len(12.0);
            let mut work = div().flex().flex_col().min_w_0().gap(work_gap);
            if has_reasoning {
                let thinking = running && turn.answer.is_empty();
                let block = self.reasoning_block(index, turn, thinking, t, cx);
                let shown = self.moving.borrow_mut().fold(Piece::Reasoning(index), true, first);
                work = work.children(shown.map(|s| unfold(s, work_gap, block)));
            }
            if has_steps {
                let steps = self.steps_box(index, turn, t, cx);
                let shown = self.moving.borrow_mut().fold(Piece::Steps(index), true, first);
                work = work.children(shown.map(|s| unfold(s, work_gap, steps)));
            }
            col = col.child(work);
        }

        col
    }

    /// The foot of turn `index`: the files it changed and how it ended, with the space over
    /// each. `revealing` while some of its answer is still to show.
    pub(crate) fn turn_foot(
        &self,
        index: usize,
        turn: &Turn,
        revealing: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        let (first, running, gap) = (self.first(index), turn.running(), t.len(WITHIN));
        // The empty box at the top keeps the space over whatever comes first.
        let mut col = div().flex().flex_col().min_w_0().gap(gap).child(div().flex_none());
        // Files it changed.
        let files = turn.files();
        if !files.is_empty() && !running && !revealing {
            let mut chips = div().flex().flex_wrap().gap(t.len(6.0));
            for (k, f) in files.iter().take(chips_shown(files.len())).enumerate() {
                let path = f.path.clone();
                chips = chips.child(
                    file_chip(&f.path, f.added, f.removed, t)
                        .id(("file-chip", index * 1_000 + k))
                        .cursor_pointer()
                        .hover(|s| s.bg(Palette::hover()))
                        .tooltip(crate::tooltip::text("Show in Changes"))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.show_file_changes(&path, cx)),
                        ),
                );
            }
            let more = files.len() - chips_shown(files.len());
            if more > 0 {
                let and_more = if turn.changed_more > 0 { "and more".to_owned() } else { format!("and {more} more") };
                chips = chips.child(
                    div()
                        .id(("more-files", index))
                        .flex()
                        .items_center()
                        .h(t.control())
                        .px(t.len(10.0))
                        .rounded(Radius::CONTROL)
                        .text_size(t.small())
                        .text_color(Palette::text2())
                        .cursor_pointer()
                        .hover(|s| s.bg(Palette::hover()))
                        .tooltip(crate::tooltip::text("Show all in Changes"))
                        .on_click(cx.listener(|this, _, _, cx| this.show_changes(cx)))
                        .child(and_more),
                );
            }
            let shown = self.moving.borrow_mut().fold(Piece::Files(index), true, first);
            col = col.children(shown.map(|s| unfold(s, gap, chips)));
        }

        // How it ended, when that needs saying. Its files can be put back only while the
        // engine still keeps them (once, for a turn run in this window).
        let last = self.session.turns.last_number() == Some(index);
        let undo = turn.can_put_back() && self.session.undoable;
        match &turn.end {
            Some(TurnEnd::Failed(why)) => {
                col = col.child(
                    self.problem_box(index, "The turn stopped with an error", why, t)
                        .when(last, |d| d.child(self.problem_actions(false, undo, t, cx))),
                )
            }
            Some(TurnEnd::NoRoute(why)) => {
                let failed = failed_models(&turn.switches);
                // With none tried, what failed is the ones a usage limit keeps from it.
                let title = if turn.route.is_none() {
                    "No model could take this turn"
                } else {
                    "No model could finish this turn"
                };
                // The limits that kept every model away are in words already.
                let worded = turn.route.is_none() && !why.is_empty();
                let why = if failed.is_empty() || worded {
                    plain(why)
                } else {
                    let mut words = no_route_words(&failed, self.skipped(&failed).count());
                    if !files.is_empty() {
                        words.push_str(" Your changes so far are saved.");
                    }
                    words
                };
                col = col.child(
                    self.problem_box(index, title, &why, t)
                        .children(self.failed_list(&failed, last, t))
                        .when(last, |d| d.child(self.problem_actions(true, undo, t, cx))),
                )
            }
            Some(TurnEnd::Stopped) => {
                col = col.child(
                    div()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child("You stopped this turn."),
                )
            }
            // Under the answer once all of it shows (no unfold height-clipping so Copy never shifts layout).
            Some(TurnEnd::Done) if !revealing => {
                col = col.child(self.turn_footer(index, turn, last && undo, t, cx));
            }
            _ => {}
        }
        col
    }

    /// Under a finished turn: on the last turn, put its files back (always shown, flush left),
    /// followed by Copy its answer and Fork the chat there, shown while the pointer is on the turn
    /// or the keyboard on one of them (their room is always kept, so nothing shifts).
    fn turn_footer(
        &self,
        index: usize,
        turn: &Turn,
        undo: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        let text = turn.answer.clone();
        div()
            .flex()
            .items_center()
            .gap(t.len(4.0))
            .ml(-t.len(10.0))
            .when(undo, |d| {
                let put_back = Button::new("undo-done-turn", "Put files back to before this turn")
                    .icon(Icon::Rewind)
                    .kind(Kind::Quiet)
                    .disabled_for(self.session.busy().then_some("Stop the running turn before you undo."))
                    .tooltip("Puts the files this turn changed back to how they were. The chat stays.")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.put_files_back(cx);
                    }))
                    .render(t);
                d.child(self.revealing(put_back, "undo-done-turn-tab", &self.scroll, cx))
            })
            .when(!text.trim().is_empty(), |d| {
                let copy = Button::new(("copy-turn", index), "Copy")
                    .icon(Icon::Copy)
                    .kind(Kind::Quiet)
                    .render(t);
                let tab = gpui::ElementId::from(("copy-turn-tab", index));
                let fork_tab = gpui::ElementId::from(("fork-turn-tab", index));
                let shows = self.moving.borrow_mut().buttons(
                    (TURN, index),
                    self.over.contains(&(TURN, index)),
                    self.keyed.as_ref().is_some_and(|on| *on == tab || *on == fork_tab),
                    REST_MS,
                );
                let fork = self.can_fork_at(index).then(|| {
                    let fork = Button::new(("fork-turn", index), "Fork")
                        .icon(Icon::Branch)
                        .kind(Kind::Quiet)
                        .render(t);
                    self.revealing(fork, fork_tab, &self.scroll, cx)
                        .opacity(shows)
                        .tooltip(crate::tooltip::text(
                            "Goes on in a copy of the chat up to this answer. This chat and your files stay as they are.",
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| this.fork_at(index, cx)))
                });
                d.child(
                    self.revealing(copy, tab, &self.scroll, cx)
                        .opacity(shows)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
                            this.notice = Some("Copied the answer.".into());
                            cx.notify();
                        })),
                )
                .children(fork)
            })
    }

    /// The model's reasoning for turn `index`, as Claude's own app shows it: a row that says
    /// "Thinking" and the thought it's on while the model thinks, or "Thought for 12s" and where
    /// it started once it answered. A click opens the whole text, and another closes it. It
    /// starts open only when "Open the model's reasoning" is on for the session.
    fn reasoning_block(
        &self,
        index: usize,
        turn: &Turn,
        thinking: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        let reasoning = turn.reasoning.as_str();
        let open = self.session.reasoning != self.flipped_reasoning.contains(&index);
        let words = Words {
            main: match (thinking, turn.thought_ms) {
                (true, _) => "Thinking".to_owned(),
                (false, Some(ms)) => crate::reasoning::thought_for(ms),
                (false, None) => "Reasoning".to_owned(),
            },
            rest: if open {
                String::new()
            } else {
                crate::reasoning::gist(reasoning, thinking)
            },
        };
        let line = self.moving.borrow_mut().line(
            Piece::Reasoning(index),
            &words,
            false,
            t.small() * 1.5,
            |words, at| {
                let gist = div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(Palette::muted())
                    .child(words.rest.clone());
                div()
                    .flex()
                    .gap(t.len(6.0))
                    .min_w_0()
                    .child(rolled(div().flex_none().child(words.main.clone()), at.main))
                    .when(!words.rest.is_empty(), |d| d.child(rolled(gist, at.rest)))
            },
        );
        let head = div()
            .id(("reasoning", index))
            .flex()
            .items_center()
            .gap(t.len(6.0))
            .min_w_0()
            .cursor_pointer()
            .text_color(Palette::text2())
            .hover(|s| s.text_color(Palette::text()))
            .tooltip(crate::tooltip::text(if open {
                "Hide the reasoning"
            } else {
                "Show the reasoning"
            }))
            .child(
                if open { Icon::ChevronDown } else { Icon::ChevronRight }
                    .view(t.icon(), Palette::muted()),
            )
            .child(line.flex_1())
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.flipped_reasoning.remove(&index) {
                    this.flipped_reasoning.insert(index);
                }
                this.stay_on_opened();
                cx.notify();
            }));
        let block = div()
            .flex()
            .flex_col()
            .min_w_0()
            .text_size(t.small())
            .child(head);
        let piece = Piece::Thoughts(index);
        let Some(shown) = self.moving.borrow_mut().fold(piece, open, First::AtOnce) else {
            self.moving.borrow_mut().starts_closed(piece);
            return block;
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(t.len(8.0))
            .pt(t.len(6.0))
            .pl(t.icon() + t.len(6.0))
            .text_color(Palette::muted());
        for (pi, (title, text)) in crate::reasoning::paragraphs(reasoning).into_iter().enumerate() {
            let base = index.saturating_mul(10_000).saturating_add(pi * 2);
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .when_some(title, |d, title| {
                        d.child(
                            div()
                                .cursor_text()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Palette::text2())
                                .child(self.selectable_text(("reason", base), &title)),
                        )
                    })
                    .when(!text.is_empty(), |d| {
                        d.child(
                            div()
                                .cursor_text()
                                .child(self.selectable_text(("reason", base + 1), &text)),
                        )
                    }),
            );
        }
        block.child(unfold(shown, px(0.0), body))
    }

    fn steps_box(&self, index: usize, turn: &Turn, t: Type, cx: &mut Context<Self>) -> Div {
        let open = self.open_steps.contains(&index);
        let fold = fold_steps(&turn.steps, open);
        let total = turn.steps.len();
        let failed = turn.failed_steps();
        let mut head = div()
            .flex()
            .items_center()
            .gap(t.len(8.0))
            .px(t.len(8.0))
            .pt(t.len(2.0))
            .text_size(t.small())
            .text_color(Palette::text2())
            .child(self.steps_line(index, turn, t));
        if failed > 0 {
            let all_moved_past = turn
                .steps
                .iter()
                .enumerate()
                .all(|(i, s)| s.state != StepState::Failed || turn.moved_past(i));
            head = head.child(
                div()
                    .text_color(if all_moved_past {
                        Palette::muted()
                    } else {
                        Palette::failed()
                    })
                    .child(format!("{failed} failed")),
            );
        }
        head = head.child(div().flex_1());
        // One expand control at a time: the folded row opens the list, and only an open list
        // has a control up here, to fold it again.
        if open && total > turnout_core::domain::transcript::OPEN_STEPS + 1 {
            head = head.child(
                div()
                    .id(("toggle-steps", index))
                    .flex()
                    .items_center()
                    .gap(t.len(4.0))
                    .cursor_pointer()
                    .hover(|s| s.text_color(Palette::text()))
                    .child("Fold steps")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.open_steps.remove(&index) {
                            this.open_steps.insert(index);
                        }
                        cx.notify();
                    })),
            );
        }
        let first = self.first(index);
        let row_gap = t.len(4.0);
        let mut rows = div().flex().flex_col();
        // Rows carry the space between them, so it opens and closes with them.
        let spaced = |row: gpui::AnyElement| div().flex().flex_col().pt(row_gap).child(row);
        let shown = self.moving.borrow_mut().fold(
            Piece::FoldedSteps(index),
            fold.folded > 0,
            first,
        );
        if let Some(shown) = shown {
            let row = step_line(
                Icon::Done.view(t.icon(), Palette::muted()).into_any_element(),
                String::new(),
                div()
                    .text_color(Palette::muted())
                    .child(match fold_steps(&turn.steps, false).folded {
                        1 => "1 step done".to_owned(),
                        n => format!("{n} steps done"),
                    }),
                Some(
                    div()
                        .text_color(Palette::text2())
                        .hover(|s| s.text_color(Palette::text()))
                        .child("Show")
                        .into_any_element(),
                ),
                t,
            )
            .id(("folded-steps", index))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_steps.insert(index);
                let moving = this.moving.get_mut();
                for step in 0..total {
                    moving.starts_closed(Piece::Step(index, step));
                }
                this.stay_on_opened();
                cx.notify();
            }));
            rows = rows.child(unfold(shown, px(0.0), spaced(row.into_any_element())));
        }
        for (i, step) in turn.steps.iter().enumerate() {
            let listed = fold.shown.contains(&i);
            let shown = self
                .moving
                .borrow_mut()
                .fold(Piece::Step(index, i), listed, first);
            if let Some(shown) = shown {
                let row = self.step_view(index, i, turn, step, t, cx);
                rows = rows.child(unfold(shown, px(0.0), spaced(row.into_any_element())));
            }
        }
        div()
            .flex()
            .flex_col()
            .gap(t.len(8.0))
            .p(t.len(10.0))
            .rounded(Radius::CARD)
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::well())
            .when_some(turn.plan().filter(|p| p.1 > 0), |d, (done, all, _)| {
                // How far through its plan: done, the item it's on, and what's left.
                let part = |n: usize| n.min(all) as f32 / all as f32;
                let filled = self
                    .moving
                    .borrow_mut()
                    .share(Piece::PlanDone(index), part(done), first, Pace::OPEN);
                d.child(
                    div()
                        .flex()
                        .h(px(2.0))
                        .rounded_full()
                        .bg(Palette::line())
                        .child(div().w(gpui::relative(filled)).bg(Palette::text()))
                        .when(done < all && turn.end.is_none(), |d| {
                            d.child(div().w(gpui::relative(part(1))).bg(Palette::muted()))
                        }),
                )
            })
            .child(head)
            .child(rows)
    }

    /// The words at the top of the step list: how many steps there are, or the one running now
    /// (once it has run a moment) and, when the AI shared its plan, where it is in that.
    fn steps_line(&self, index: usize, turn: &Turn, t: Type) -> Div {
        let total = turn.steps.len();
        let running = turn
            .steps
            .iter()
            .rposition(|s| s.state == StepState::Running)
            .filter(|&i| self.step_settled(index, i));
        let plan = turn.plan().filter(|(_, all, _)| *all > 0);
        let words = match (running, &plan) {
            (Some(i), Some((done, all, _))) => Words {
                main: format!("Step {} of {all}", (done + 1).min(*all)),
                rest: turn.steps[i].label.clone(),
            },
            (Some(i), None) => Words {
                main: format!("Step {}", i + 1),
                rest: turn.steps[i].label.clone(),
            },
            (None, _) => Words {
                main: format!("{total} {}", if total == 1 { "step" } else { "steps" }),
                rest: String::new(),
            },
        };
        let now = plan.map(|(_, _, now)| now).filter(|now| !now.is_empty());
        self.moving.borrow_mut().line(
            Piece::StepsLine(index),
            &words,
            !turn.running(),
            t.small() * 1.5,
            |words, at| {
                let label = |color| step_label(&self.session.folder, &words.rest, in_color(color), t);
                let rest = div().flex().gap(t.len(6.0)).min_w_0().child("\u{b7}");
                let rest = match &now {
                    Some(now) => rest
                        .child(div().text_color(Palette::text()).child(now.clone()))
                        .child(label(Palette::muted())),
                    None => rest.child(label(Palette::text())),
                };
                div()
                    .flex()
                    .gap(t.len(6.0))
                    .min_w_0()
                    .child(rolled(div().flex_none().child(words.main.clone()), at.main))
                    .when(!words.rest.is_empty(), |d| d.child(rolled(rest, at.rest)))
            },
        )
    }

    /// Step `i` of turn `index` as a row. One with more to show opens on a click: an edit's file
    /// in Changes, or the step's own command and what came of it, under the row.
    fn step_view(
        &self,
        index: usize,
        i: usize,
        turn: &Turn,
        step: &Step,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        let moved_past = turn.moved_past(i);
        let open = self.open_outputs.contains(&(index, i));
        let shell = turnout_core::domain::transcript::shell_command(&turn.prompt).is_some();
        let opens = step_opens(step, moved_past, shell);
        let runs = step.state == StepState::Running;
        let light = runs.then(|| self.running_clock()).flatten();
        let row = step_row(&self.session.folder, i + 1, step, light, t);
        let id = ("step-row", index * 100_000 + i);
        let pressed = |row: Div, tip: &'static str| {
            row.id(id)
                .cursor_pointer()
                .rounded(px(6.0))
                .hover(|s| s.bg(Palette::hover()))
                .tooltip(crate::tooltip::text(tip))
        };
        let row = match &opens {
            StepOpens::Nothing => row.into_any_element(),
            StepOpens::Output => pressed(
                row,
                if open { "Show less" } else { "Show its command and output" },
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.open_outputs.remove(&(index, i)) {
                    this.open_outputs.insert((index, i));
                }
                this.stay_on_opened();
                cx.notify();
            }))
            .into_any_element(),
            StepOpens::File(path) => {
                let path = path.clone();
                pressed(row, "Show in Changes")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show_file_changes(&path, cx)
                    }))
                    .into_any_element()
            }
        };
        let view = div().flex().flex_col().child(row);
        let piece = Piece::Output(index, i);
        let open = open && opens == StepOpens::Output;
        let shown = self.moving.borrow_mut().fold(piece, open, First::AtOnce);
        if shown.is_none() && opens == StepOpens::Output {
            self.moving.borrow_mut().starts_closed(piece);
        }
        view.children(shown.map(|s| {
            unfold(s, px(0.0), self.step_rest((index, i), step, moved_past, shell, t))
        }))
        .children(self.step_tail((index, i), step, moved_past, shell, open, t))
    }

    /// Plain text registered for mouse selection across the conversation.
    fn selectable_text(&self, id: TextId, text: &str) -> Noted {
        self.selectable(id, text, &[])
    }

    /// What a search found in `text`, which is about to be drawn, while that is marked.
    fn found_here(&self, text: &str) -> Option<FoundIn> {
        let turn = self.selection.borrow().part_now()?.turn;
        self.found_in(turn, text)
    }

    /// [`Self::selectable_text`], with the stretches in `fading` still coming in.
    fn selectable(&self, id: TextId, text: &str, fading: &[(Range<usize>, f32)]) -> Noted {
        let found = self.found_here(text);
        let mut selection = self.selection.borrow_mut();
        let sel = selection.range_for(text);
        let styled = fading_text(text, fading, found.as_ref(), sel.as_ref());
        let placed = selection.register(id, text.to_owned(), styled.layout().clone());
        placed.note(styled)
    }

    /// What an opened step adds above its tail: the whole command when the row cuts it, then the
    /// output's earlier lines.
    fn step_rest(
        &self,
        (turn_index, step_index): (usize, usize),
        step: &Step,
        moved_past: bool,
        shell: bool,
        t: Type,
    ) -> Div {
        let (_, command) = step_words(&step.label);
        let mut lines = failure_lines(&step.output, usize::MAX);
        lines.truncate(lines.len().saturating_sub(tail_shown(step, moved_past, shell)));
        let base = (turn_index * 1_000 + step_index) * 1_000;
        under_step(t)
            .pb(t.len(4.0))
            .when(command.chars().count() > LONG_COMMAND, |d| {
                d.child(
                    div()
                        .min_w_0()
                        .cursor_text()
                        .pb(t.len(4.0))
                        .text_color(Palette::text2())
                        .child(self.selectable_text(("step-cmd", base), &command)),
                )
            })
            .children(lines.into_iter().enumerate().map(|(li, line)| {
                div().min_w_0().cursor_text().child(
                    self.selectable_text(("step-out", base + 1 + li), &line),
                )
            }))
    }

    /// The last lines of a failed step's output, always in view under its row, the last one in
    /// red until the turn moves past the step; nothing for any other step.
    fn step_tail(
        &self,
        (turn_index, step_index): (usize, usize),
        step: &Step,
        moved_past: bool,
        shell: bool,
        open: bool,
        t: Type,
    ) -> Option<Div> {
        let lines = failure_lines(&step.output, tail_shown(step, moved_past, shell));
        let last = lines.len().checked_sub(1)?;
        let base = (turn_index * 1_000 + step_index) * 16;
        Some(
            under_step(t)
                .pb(t.len(4.0))
                .children(lines.into_iter().enumerate().map(|(i, line)| {
                    div()
                        .min_w_0()
                        .cursor_text()
                        .when(!open, |d| d.truncate())
                        .when(i == last && !moved_past && !shell, |d| {
                            d.text_color(Palette::failed())
                        })
                        .child(self.selectable_text(("step-tail", base + i), &line))
                })),
        )
    }

    fn problem_box(&self, index: usize, title: &str, why: &str, t: Type) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(t.len(4.0))
            .p(t.len(14.0))
            .rounded(Radius::PANEL)
            .border_1()
            .border_color(Palette::failed_line())
            .bg(Palette::removed_wash())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.len(8.0))
                    .cursor_text()
                    .text_color(Palette::failed())
                    .font_weight(FontWeight::MEDIUM)
                    .child(Icon::Failed.view(t.icon(), Palette::failed()))
                    .child(self.selectable_text(("err-title", index), title)),
            )
            .when(!why.trim().is_empty(), |d| {
                d.child(
                    div()
                        .cursor_text()
                        .text_size(t.small())
                        .text_color(Palette::text2())
                        .child(self.selectable_text(("err-why", index), why)),
                )
            })
    }
}

/// The line above what came in while the person was in another session.
pub(crate) fn new_line(t: Type) -> Div {
    let rule = || div().flex_1().h(px(1.0)).bg(Palette::line());
    div()
        .flex()
        .items_center()
        .gap(t.len(10.0))
        .child(rule())
        .child(
            div()
                .text_size(t.small())
                .font_weight(FontWeight::MEDIUM)
                .text_color(Palette::text2())
                .child("New"),
        )
        .child(rule())
}

fn note_line(provider: Option<&str>, text: String, t: Type) -> Div {
    div()
        .flex()
        .items_start()
        .min_w_0()
        .gap(t.len(8.0))
        .text_size(t.small())
        .text_color(Palette::text2())
        .child(div().flex_none().mt(px(2.0)).child(match provider {
            Some(p) => icon::provider(p, t.icon(), Palette::muted()).into_any_element(),
            None => Icon::ArrowRight
                .view(t.icon(), Palette::muted())
                .into_any_element(),
        }))
        .child(div().flex_1().min_w_0().child(crate::ui::rich(&text)))
}

/// Words in one colour.
fn in_color(color: gpui::Rgba) -> impl Fn(&str) -> Div {
    move |words| div().text_color(color).child(words.to_owned())
}

/// A step's words, drawn by `verb_in`, with what it acted on in the mono face after them; paths
/// inside the session's `folder` read from it.
fn step_label(folder: &str, label: &str, verb_in: impl FnOnce(&str) -> Div, t: Type) -> Div {
    let (verb, arg) = step_words(&turnout_core::domain::paths::relative_label(folder, label));
    div()
        .flex()
        .items_baseline()
        .gap(t.len(6.0))
        .min_w_0()
        .overflow_hidden()
        .child(verb_in(&verb).flex_none())
        .when(!arg.is_empty(), |d| {
            d.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(face::MONO)
                    .text_size(t.mono())
                    .text_color(Palette::muted())
                    .child(arg),
            )
        })
}

/// One row of the step list: its mark, its number, what it did, and what sits at its right
/// end. Every row, the folded one included, uses these same columns, so they line up.
fn step_line(
    mark: gpui::AnyElement,
    number: String,
    body: impl IntoElement,
    trailing: Option<gpui::AnyElement>,
    t: Type,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(t.len(8.0))
        .min_h(t.len(30.0))
        .px(t.len(8.0))
        .py(t.len(4.0))
        .rounded(Radius::ROW)
        .child(
            div()
                .flex()
                .flex_none()
                .justify_center()
                .w(t.icon())
                .child(mark),
        )
        .when(!number.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .w(t.len(STEP_NUMBER_WIDTH))
                    .font_family(face::MONO)
                    .text_size(t.mono())
                    .text_color(Palette::faint())
                    .child(number),
            )
        })
        .child(div().flex_1().min_w_0().child(body))
        .children(trailing)
}

/// The number column's width, at the default text size.
const STEP_NUMBER_WIDTH: f32 = 24.0;

/// What a click on a step row shows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum StepOpens {
    /// Nothing more: the row says it all.
    Nothing,
    /// The step's whole command and what came of it, more of it than the row shows.
    Output,
    /// The file the step edited, in Changes.
    File(String),
}

/// A command longer than this many characters is cut by its row at most window widths.
const LONG_COMMAND: usize = 60;

/// How many of a step's last output lines its closed row shows: a failed step's last few, one
/// once the turn has moved past it, and none of a step that went well. What a `!command` printed
/// is the point of its turn, so all of it shows, running or not.
fn tail_shown(step: &Step, moved_past: bool, shell: bool) -> usize {
    if shell {
        return usize::MAX;
    }
    match (step.state, moved_past) {
        (StepState::Failed, true) => 1,
        (StepState::Failed, false) => 4,
        _ => 0,
    }
}

/// What a click on `step`'s row shows: the file an edit changed, else the step's command and
/// output when there is more of them than the row shows.
fn step_opens(step: &Step, moved_past: bool, shell: bool) -> StepOpens {
    let kept = failure_lines(&step.output, usize::MAX).len();
    let more = step.state != StepState::Running && kept > tail_shown(step, moved_past, shell);
    if step.state == StepState::Failed && more {
        return StepOpens::Output;
    }
    match step.changed() {
        Some(edit) => StepOpens::File(edit.path.clone()),
        None if more => StepOpens::Output,
        None => StepOpens::Nothing,
    }
}

/// One step: the same row for every state, with only the mark telling them apart (a diamond while
/// it runs, a check when done, a cross when it failed, a square when the person stopped the turn
/// while it ran).
/// A step's row; `light` is the clock of the light on one that runs.
fn step_row(folder: &str, number: usize, step: &Step, light: Option<u64>, t: Type) -> Div {
    let mark = match step.state {
        StepState::Running => Icon::Running
            .view(t.icon(), Palette::text())
            .into_any_element(),
        StepState::Done => Icon::Done
            .view(t.icon(), Palette::muted())
            .into_any_element(),
        StepState::Failed => Icon::Failed
            .view(t.icon(), Palette::failed())
            .into_any_element(),
        StepState::Stopped => Icon::Stop
            .view(t.icon(), Palette::muted())
            .into_any_element(),
    };
    let words = |words: &str| match step.state {
        StepState::Running => crate::mark::lit(words, 0, light),
        _ => in_color(Palette::text2())(words),
    };
    let counts = step
        .changed()
        .map(|edit| counts(edit.added, edit.removed, t).into_any_element());
    step_line(
        mark,
        number.to_string(),
        step_label(folder, &step.label, words, t),
        counts,
        t,
    )
}

/// The column under a step's words, in the same mono face.
fn under_step(t: Type) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(t.len(2.0))
        .ml(t.icon() + t.len(8.0) * 3.0 + t.len(STEP_NUMBER_WIDTH))
        .mr(t.len(8.0))
        .pt(t.len(2.0))
        .pb(t.len(4.0))
        .min_w_0()
        .font_family(face::MONO)
        .text_size(t.mono())
        .text_color(Palette::muted())
}

/// The last `n` lines of a failed step's output worth reading: blank lines and the runner's own
/// "Command exited with code 1." and "Command output:" headings left out.
fn failure_lines(output: &str, n: usize) -> Vec<String> {
    let kept: Vec<String> = output
        .lines()
        .map(str::trim_end)
        .filter(|l| {
            let l = l.trim();
            !l.is_empty() && l != "Command output:" && !l.starts_with("Command exited with code")
        })
        .map(str::to_owned)
        .collect();
    kept[kept.len().saturating_sub(n)..].to_vec()
}

impl Workspace {
    /// Under a failed last turn: try it again, see the models, or undo what it changed.
    /// Under "No model could finish": each model that failed and why, then the ones that
    /// were skipped because they aren't ready. Nothing when no model was tried.
    /// In the `last` turn a limit whose end wasn't told says when the AI is tried again.
    fn failed_list(&self, failed: &[Failed], last: bool, t: Type) -> Option<Div> {
        if failed.is_empty() {
            return None;
        }
        let row = |name: String, why: String, skipped: bool| {
            div()
                .flex()
                .items_center()
                .gap(t.len(10.0))
                .h(t.len(26.0))
                .child(if skipped {
                    div()
                        .w(t.icon())
                        .flex()
                        .justify_center()
                        .text_color(Palette::faint())
                        .child("-")
                } else {
                    div().child(Icon::Failed.view(t.icon(), Palette::failed()))
                })
                .child(
                    div()
                        .w(t.len(110.0))
                        .flex_none()
                        .text_color(if skipped {
                            Palette::muted()
                        } else {
                            Palette::text()
                        })
                        .child(name),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(if skipped {
                            Palette::faint()
                        } else {
                            Palette::text2()
                        })
                        .child(crate::ui::rich(&why)),
                )
        };
        let mut list = div()
            .flex()
            .flex_col()
            .mt(t.len(8.0))
            .px(t.len(14.0))
            .py(t.len(6.0))
            .rounded(Radius::CARD)
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::well())
            .text_size(t.small());
        for f in failed {
            let now = now_ms();
            // Only for a limit: a server error is over at no such time.
            let limit = f.back.is_none() && f.what.starts_with("Usage limit");
            let known = || {
                let p = self.providers.iter().find(|p| last && limit && p.name == f.name)?;
                p.limited(now).map(|back| back_words(p, back, now))
            };
            let why = match f.back.as_deref().and_then(|b| back_at(b, now)).or_else(known) {
                Some(back) => format!("{}, {back}", f.what),
                None => f.what.clone(),
            };
            list = list.child(row(f.name.clone(), why, false));
        }
        for p in self.skipped(failed) {
            list = list.child(row(p.name.clone(), skipped_words(p, now_ms()), true));
        }
        Some(list)
    }

    /// The AIs a turn didn't try: those that aren't ready, and those that are but that the
    /// engine left out (one whose connection failed before the turn, say). Every AI is then on
    /// the card, as failed or skipped.
    fn skipped<'a>(
        &'a self,
        failed: &'a [Failed],
    ) -> impl Iterator<Item = &'a Provider> + 'a {
        self.providers
            .iter()
            .filter(move |p| !failed.iter().any(|f| f.name == p.name))
    }

    fn problem_actions(
        &self,
        no_route: bool,
        changed: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .gap(t.len(8.0))
            .mt(t.len(10.0))
            .child(
                self.revealing(
                    Button::new("retry-turn", "Try again")
                        .kind(Kind::Primary)
                        .render(t),
                    "retry-turn-tab",
                    &self.scroll,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
            )
            .when(no_route, |d| {
                let check = Button::new("check-models", "Check models")
                    .kind(Kind::Secondary)
                    .on_click(cx.listener(|this, _, _, cx| this.check_models(cx)))
                    .render(t);
                d.child(self.revealing(check, "check-models-tab", &self.scroll, cx))
            })
            .when(changed, |d| {
                let undo = Button::new("undo-turn", "Undo this turn")
                    .kind(Kind::Quiet)
                    .render(t);
                d.child(
                    self.revealing(undo, "undo-turn-tab", &self.scroll, cx)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.put_files_back(cx);
                        })),
                )
            })
    }
}

/// When a provider that hit a limit can take turns again, from what its CLI said: "back at
/// 5:30 PM" for seconds since the epoch, "back at 5pm" or "back Nov 24" for its own words.
/// Nothing for a time already past.
fn back_at(said: &str, now_ms: u64) -> Option<String> {
    let said = said.trim();
    if said.is_empty() {
        return None;
    }
    if said.chars().all(|c| c.is_ascii_digit()) {
        let at_ms = said.parse::<u64>().ok()?.checked_mul(1000)?;
        return (at_ms > now_ms).then(|| back_when(at_ms, now_ms));
    }
    Some(if said.starts_with(|c: char| c.is_ascii_digit()) {
        format!("back at {said}")
    } else {
        format!("back {said}")
    })
}

/// "back at 5:30 PM", or "back Dec 28, 5:30 PM" for a time far off.
fn back_when(at_ms: u64, now_ms: u64) -> String {
    if at_ms.saturating_sub(now_ms) < 20 * 3_600_000 {
        format!("back at {}", crate::when::wall_clock(at_ms))
    } else {
        format!("back {}", crate::when::dated(at_ms))
    }
}

/// When `p`, past its limit until `back`, takes turns again, or is tried again where it didn't say.
fn back_words(p: &Provider, back: u64, now_ms: u64) -> String {
    match p.guess {
        true => format!("trying again at {}", crate::when::wall_clock(back)),
        false => back_when(back, now_ms),
    }
}

/// "Limit reached, back at 5:30 PM", while `p` is past its usage limit; one that didn't say when
/// it is back is tried again then.
pub(crate) fn limit_words(p: &Provider, now_ms: u64) -> Option<String> {
    let back = p.limited(now_ms)?;
    let when = back_words(p, back, now_ms);
    // Where the line is too long for its place, the time stays in one piece.
    let when = when.replace(" AM", "\u{a0}AM").replace(" PM", "\u{a0}PM");
    Some(format!("Limit reached, {when}"))
}

/// Whether `p` can take a turn now, and if not, why: "Ready", its limit, or what it needs first.
pub(crate) fn state_words(p: &Provider, now_ms: u64) -> String {
    match limit_words(p, now_ms) {
        _ if !p.ready => sentence(p.detail.trim().trim_end_matches('.')),
        Some(limit) => limit,
        None => "Ready".to_owned(),
    }
}

/// The colour of [`state_words`]: a limit is the one that stands out.
pub(crate) fn state_color(p: &Provider, now_ms: u64) -> gpui::Rgba {
    match p.limited(now_ms) {
        _ if !p.ready => Palette::faint(),
        Some(_) => Palette::needs_text(),
        None => Palette::muted(),
    }
}

/// Why an AI a turn didn't try was skipped: what it needs before it's ready, its usage limit, or
/// that it was ready but not tried.
fn skipped_words(p: &Provider, now_ms: u64) -> String {
    let why = state_words(p, now_ms);
    if why.is_empty() || p.ready && p.limited(now_ms).is_none() {
        "Skipped · Not tried for this turn".to_owned()
    } else {
        format!("Skipped · {why}")
    }
}

/// `words` with a capital first letter, as a hint starts.
fn sentence(words: &str) -> String {
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The engine's message without its "[error] " mark.
fn plain(why: &str) -> String {
    why.strip_prefix("[error] ").unwrap_or(why).to_owned()
}

/// How many of the `files` a turn changed are named under its answer: a formatter may change
/// hundreds, and one that would be left alone out is named too.
fn chips_shown(files: usize) -> usize {
    const MOST: usize = 12;
    if files <= MOST + 1 { files } else { MOST }
}

/// A file's chip: its icon, path and +/- counts; the whole path in a tooltip when cut.
pub fn file_chip(path: &str, added: u32, removed: u32, t: Type) -> Div {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
    div()
        .flex()
        .items_center()
        .gap(t.len(6.0))
        .h(t.control())
        .max_w(t.len(320.0))
        .px(t.len(10.0))
        .rounded(Radius::CONTROL)
        .border_1()
        .border_color(Palette::line())
        .child(Icon::FileText.view(t.icon(), Palette::text2()))
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(face::MONO)
                .text_size(t.mono())
                .child(name),
        )
        .child(counts(added, removed, t))
}

/// A line of the answer: code in the mono face on a chip, bold in the medium weight. No caret
/// block follows the words as they come in, since one hopping along a line many times a second
/// reads as flicker.
pub(crate) fn styled(line: &Line) -> StyledText {
    styled_link(line, &[], None, None, None)
}

/// The words a search found in a text, and how much of their mark shows.
type FoundIn = (Vec<Range<usize>>, f32);

/// The edges of what is `found`, for a text that is cut where its look changes.
fn found_edges(found: Option<&FoundIn>) -> impl Iterator<Item = usize> + '_ {
    let marks = found.into_iter().flat_map(|(marks, _)| marks);
    marks.flat_map(|r| [r.start, r.end])
}

/// Marks `piece` when it is `found`, over whatever fill it has.
fn mark_found(style: &mut HighlightStyle, piece: &Range<usize>, found: Option<&FoundIn>) -> bool {
    let within = |r: &Range<usize>| r.start <= piece.start && piece.end <= r.end;
    let Some((_, shows)) = found.filter(|(marks, _)| marks.iter().any(within)) else {
        return false;
    };
    let mark = Hsla::from(Palette::line_strong()).alpha(*shows);
    style.background_color = Some(match style.background_color {
        Some(under) => under.blend(mark),
        None => mark,
    });
    true
}

thread_local! {
    /// The answer link under the pointer: its text's id, and its place among that text's links.
    static HOVERED_LINK: std::cell::Cell<Option<(&'static str, usize, usize)>> =
        const { std::cell::Cell::new(None) };
}

/// Lets only `shows` (0 to 1) of a stretch's words, chip and lines through.
fn fade(style: &mut HighlightStyle, shows: f32) {
    style.fade_out = Some(1.0 - shows);
    if let Some(chip) = &mut style.background_color {
        chip.a *= shows;
    }
    let lines = [
        style.underline.as_mut().and_then(|u| u.color.as_mut()),
        style.strikethrough.as_mut().and_then(|s| s.color.as_mut()),
    ];
    for color in lines.into_iter().flatten() {
        color.a *= shows;
    }
}

/// Text that comes in without marks, as code or a sent prompt does, with optional fade-in and
/// selection highlight.
fn fading_text(
    text: &str,
    fading: &[(Range<usize>, f32)],
    found: Option<&FoundIn>,
    selected: Option<&Range<usize>>,
) -> StyledText {
    let mut edges: Vec<usize> = fading
        .iter()
        .flat_map(|(r, _)| [r.start, r.end])
        .chain(found_edges(found))
        .chain(selected.into_iter().flat_map(|r| [r.start, r.end]))
        .collect();
    edges.sort_unstable();
    edges.dedup();
    let mut highlights = Vec::new();
    for pair in edges.windows(2) {
        let piece = pair[0]..pair[1];
        let mut style = HighlightStyle::default();
        let mut covered = false;
        if let Some((_, shows)) = fading
            .iter()
            .find(|(r, _)| r.start <= piece.start && piece.end <= r.end)
        {
            fade(&mut style, *shows);
            covered = true;
        }
        covered |= mark_found(&mut style, &piece, found);
        if selected.is_some_and(|r| r.start <= piece.start && piece.end <= r.end) {
            style.background_color = Some(Palette::selection());
            covered = true;
        }
        if covered {
            highlights.push((piece, style));
        }
    }
    StyledText::new(SharedString::from(text.to_owned())).with_highlights(highlights)
}

/// [`styled`], with the stretches in `fading` showing as much as they say, the link at `hot`
/// underlined, what is `found` marked, and any selected range highlighted.
fn styled_link(
    line: &Line,
    fading: &[(Range<usize>, f32)],
    hot: Option<usize>,
    found: Option<&FoundIn>,
    selected: Option<&Range<usize>>,
) -> StyledText {
    let hot = hot.and_then(|i| line.links.get(i)).map(|(r, _)| r.clone());
    let text = line.text.clone();
    // Marks can overlap (a link inside bold), so cut the text at every mark edge and give each
    // piece the styles of all the marks that cover it.
    let mut edges: Vec<usize> = line
        .marks
        .iter()
        .flat_map(|(r, _)| [r.start, r.end])
        .chain(fading.iter().flat_map(|(r, _)| [r.start, r.end]))
        .chain(found_edges(found))
        .chain(selected.into_iter().flat_map(|r| [r.start, r.end]))
        .collect();
    edges.sort_unstable();
    edges.dedup();
    let mut highlights = Vec::new();
    for pair in edges.windows(2) {
        let piece = pair[0]..pair[1];
        let mut style = HighlightStyle::default();
        let mut covered = false;
        for (range, mark) in &line.marks {
            if range.start > piece.start || range.end < piece.end {
                continue;
            }
            covered = true;
            match mark {
                Mark::Code => {
                    style.background_color = Some(Palette::raised().into());
                    style.color = Some(Palette::text().into());
                }
                Mark::Bold => style.font_weight = Some(FontWeight::MEDIUM),
                Mark::Italic => style.font_style = Some(gpui::FontStyle::Italic),
                Mark::Strike => {
                    style.strikethrough = Some(gpui::StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(Palette::muted().into()),
                    });
                }
                Mark::Picture => {
                    style.background_color = Some(Palette::raised().into());
                    style.color = Some(Palette::text2().into());
                }
                Mark::Link => {
                    let lit = hot
                        .as_ref()
                        .is_some_and(|r| r.start <= piece.start && piece.end <= r.end);
                    style.color = Some(Palette::text().into());
                    style.underline = Some(gpui::UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(if lit { Palette::text() } else { Palette::muted() }.into()),
                        wavy: false,
                    });
                }
            }
        }
        if let Some((_, shows)) = fading
            .iter()
            .find(|(r, _)| r.start <= piece.start && piece.end <= r.end)
        {
            fade(&mut style, *shows);
            covered = true;
        }
        covered |= mark_found(&mut style, &piece, found);
        if selected.is_some_and(|r| r.start <= piece.start && piece.end <= r.end) {
            style.background_color = Some(Palette::selection());
            covered = true;
        }
        if covered {
            highlights.push((piece, style));
        }
    }
    let mono = line
        .marks
        .iter()
        .filter(|(_, mark)| matches!(mark, Mark::Code))
        .map(|(range, _)| (range.clone(), crate::theme::code_face()))
        .collect::<Vec<_>>();
    StyledText::new(SharedString::from(text))
        .with_highlights(highlights)
        .with_font_family_overrides(mono)
}

impl Workspace {
    /// A line of the answer as it is drawn: its marks, its links (opened by the system, their
    /// underline brighter under the pointer) and its pictures as chips. Pressing a picture's chip shows it under the line by the same rules as a
    /// picture on a line of its own; a picture is never handed to the system to open.
    fn prose_el(
        &self,
        id: (&'static str, usize),
        line: &Line,
        live: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let fading = if live {
            self.moving.borrow_mut().fading(id, &line.text)
        } else {
            Vec::new()
        };
        let sel = self.selection.borrow().range_for(&line.text);
        let found = self.found_here(&line.text);
        let register = |text: &StyledText| {
            let mut selection = self.selection.borrow_mut();
            selection.register(id, line.text.clone(), text.layout().clone())
        };
        if line.links.is_empty() && line.pictures.is_empty() {
            let text = styled_link(line, &fading, None, found.as_ref(), sel.as_ref());
            let text = register(&text).note(text);
            return div().min_w_0().cursor_text().child(text).into_any_element();
        }
        let hot = HOVERED_LINK
            .with(std::cell::Cell::get)
            .filter(|(name, at, _)| (*name, *at) == id)
            .map(|(_, _, link)| link);
        let text = styled_link(line, &fading, hot, found.as_ref(), sel.as_ref());
        let placed = register(&text);
        let spans: Vec<_> = line.links.iter().map(|(r, _)| r.clone()).collect();
        let ranges: Vec<_> = line
            .links
            .iter()
            .map(|(r, _)| r.clone())
            .chain(line.pictures.iter().map(|(r, _)| r.clone()))
            .collect();
        let urls: Vec<String> = line.links.iter().map(|(_, u)| u.clone()).collect();
        let me = cx.entity().downgrade();
        let text = gpui::InteractiveText::new(id, text)
            .on_click(ranges, move |ix, _, cx| {
                let dragged = me
                    .read_with(cx, |this, _| this.selection.borrow().just_dragged())
                    .unwrap_or(false);
                if dragged {
                    return;
                }
                match urls.get(ix) {
                    Some(url) => cx.open_url(url),
                    None => {
                        let key = (id.0, id.1, ix - urls.len());
                        let _ = me.update(cx, |this, cx| {
                            if !this.open_pictures.remove(&key) {
                                this.open_pictures.insert(key);
                            }
                            cx.notify();
                        });
                    }
                }
            })
            .on_hover(move |at, _, window, _| {
                // Only a link lights up under the pointer; a picture's chip has its own fill.
                let link = at.and_then(|at| spans.iter().position(|r| r.contains(&at)));
                let now = link.map(|link| (id.0, id.1, link));
                let was = HOVERED_LINK.with(std::cell::Cell::get);
                // Leaving this text clears only its own link, not one another text just lit.
                let next = match (now, was) {
                    (None, Some((name, at, _))) if (name, at) != id => was,
                    _ => now,
                };
                if next != was {
                    HOVERED_LINK.with(|h| h.set(next));
                    window.refresh();
                }
            });
        let text = placed.note(text);
        let open: Vec<_> = line
            .pictures
            .iter()
            .enumerate()
            .filter(|(k, _)| self.open_pictures.contains(&(id.0, id.1, *k)))
            .collect();
        if open.is_empty() {
            return text.into_any_element();
        }
        let mut col = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(t.len(6.0))
            .child(text);
        for (k, (_, pic)) in open {
            // Apart from the ids of pictures on lines of their own (a turn's blocks).
            let pid = (usize::MAX / 2).wrapping_add(id.1.wrapping_mul(64).wrapping_add(k));
            col = col.child(self.inline_image(pid, &pic.alt, &pic.src, t, cx));
        }
        col.into_any_element()
    }

    /// A picture in the answer. One on this computer shows once it's known to be a file there;
    /// one on the web shows its address and waits for the person to load it.
    fn inline_image(
        &self,
        id: usize,
        alt: &str,
        src: &str,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        if crate::web_image::is_web(src) {
            return match self.web_images.get(src) {
                Some(WebImage::Loaded(path)) => picture(path.clone(), alt, t),
                state => self.web_image_card(id, alt, src, state, t, cx),
            };
        }
        let p = std::path::PathBuf::from(src.strip_prefix("file://").unwrap_or(src));
        let resolved = if p.is_absolute() {
            p
        } else {
            std::path::PathBuf::from(&self.session.folder).join(p)
        };
        let shown = resolved.display().to_string();
        let label = if alt.is_empty() { "Picture" } else { alt };
        match self.files.fact(&shown) {
            Some(Fact::File(_)) => picture(resolved, alt, t),
            Some(Fact::Missing | Fact::Folder) => {
                with_note(image_card(label, t), format!("Picture not found: {shown}"), t)
            }
            // Not looked up yet: the card alone until it is.
            None => image_card(label, t),
        }
    }

    /// A picture from the web, not loaded: what it is, its address, and a button to load it
    /// (none for an address Turnout won't fetch from, which says why instead).
    fn web_image_card(
        &self,
        id: usize,
        alt: &str,
        src: &str,
        state: Option<&WebImage>,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        let allowed = crate::web_image::address(src);
        let note = match (&allowed, state) {
            (Err(refused), _) => Some(refused.words().to_owned()),
            (Ok(_), Some(WebImage::Loading)) => Some("Loading…".to_owned()),
            (Ok(_), Some(WebImage::Failed(why))) => Some(why.clone()),
            (Ok(_), _) => None,
        };
        let failed = matches!(state, Some(WebImage::Failed(_)));
        let can_load = allowed.is_ok() && !matches!(state, Some(WebImage::Loading));
        let url = src.to_owned();
        image_card(if alt.is_empty() { "Picture" } else { alt }, t)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(face::MONO)
                    .text_size(t.mono())
                    .text_color(Palette::faint())
                    .child(src.to_owned()),
            )
            .when(can_load, |d| {
                d.child(
                    Button::new(
                        ("load-picture", id),
                        if failed { "Try again" } else { "Load picture" },
                    )
                    .kind(Kind::Quiet)
                    .render(t)
                    .tooltip(crate::tooltip::text(
                        "Fetches it from the web. The site sees your address.",
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_web_image(url.clone(), cx);
                    })),
                )
            })
            .when_some(note, |d, note| {
                if failed || allowed.is_err() {
                    with_note(d, note, t)
                } else {
                    with_quiet_note(d, note, t)
                }
            })
    }

    /// Block `i` of the answer of turn `turn_index`, or `cut` of it when it can be long; `comes`
    /// while the answer is coming in.
    pub(crate) fn answer_block(
        &self,
        (turn_index, i): (usize, usize),
        block: &Block,
        cut: Option<&Cut>,
        comes: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        let live = self.first(turn_index) == First::Grow;
        let bid = turn_index.saturating_mul(BLOCK_IDS).saturating_add(i);
        let shows = if live {
            self.moving.borrow_mut().block(bid, i)
        } else {
            1.0
        };
        let nth = cut.map_or(0, |cut| cut.nth);
        let (top, bottom) = (nth == 0, cut.is_none_or(|cut| cut.last));
        // A box drawn a stretch at a time has its corners and its edges at its ends only.
        let boxed = |d: Div| {
            d.border_x_1()
                .border_color(Palette::line())
                .when(top, |d| d.border_t_1().rounded_t(Radius::CONTROL))
                .when(bottom, |d| d.border_b_1().rounded_b(Radius::CONTROL))
        };
        match block {
            Block::Para(line) => div().min_w_0().child(self.prose_el(("prose", bid), line, live, t, cx)),
            Block::Heading { level, line } => div()
                .min_w_0()
                .when(*level == 1, |d| d.mt(t.len(6.0)).text_size(t.body() * 1.35))
                .when(*level == 2, |d| d.mt(t.len(4.0)).text_size(t.body() * 1.18))
                .font_weight(FontWeight::MEDIUM)
                .child(self.prose_el(("prose", bid), line, live, t, cx)),
            Block::Quote(line) => div()
                .min_w_0()
                .opacity(shows)
                .pl(t.len(12.0))
                .border_l_2()
                .border_color(Palette::line())
                .text_color(Palette::text2())
                .child(self.prose_el(("prose", bid), line, live, t, cx)),
            Block::Rule => div().opacity(shows).h(px(1.0)).my(t.len(4.0)).bg(Palette::line()),
            Block::Item {
                depth,
                marker,
                line,
            } => div()
                .flex()
                .min_w_0()
                .gap(t.len(8.0))
                .pl(t.len(18.0 * *depth as f32))
                .child(
                    div()
                        .flex_none()
                        .min_w(t.len(12.0))
                        .opacity(shows)
                        .text_color(Palette::muted())
                        .child(marker.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.prose_el(("prose", bid), line, live, t, cx)),
                ),
            Block::Code(code) => {
                let whole = shown_code(code, comes);
                let code = cut.and_then(|cut| whole.get(cut.of.clone())).unwrap_or(whole);
                // A Copy button in the corner shows while the pointer is over the block.
                let on = ("code", bid * CUT_IDS + nth);
                let copy = top.then(|| {
                    let over = |id: &TextId| id.0 == "code" && id.1 / CUT_IDS == bid;
                    let over = self.over.iter().any(over);
                    let mut moving = self.moving.borrow_mut();
                    (moving.buttons(("code", bid), over, false, REST_MS), whole.to_owned())
                });
                let fading = if live {
                    self.moving.borrow_mut().fading(on, code)
                } else {
                    Vec::new()
                };
                let code_el = self.selectable(on, code, &fading);
                div().min_w_0().child(
                    boxed(div())
                        .id(on)
                        .on_hover(Self::pointer_on(on, cx))
                        .relative()
                        .min_w_0()
                        .cursor_text()
                        .opacity(shows)
                        .px(t.len(14.0))
                        .when(top, |d| d.pt(t.len(10.0)))
                        .when(bottom, |d| d.pb(t.len(10.0)))
                        .bg(Palette::well())
                        .font_family(face::MONO)
                        .text_size(t.mono())
                        .text_color(Palette::text2())
                        .child(code_el)
                        .children(copy.map(|(shows_copy, copy)| {
                            div()
                                .absolute()
                                .top(t.len(4.0))
                                .right(t.len(4.0))
                                .opacity(shows_copy)
                                .when(shows_copy == 0.0, |d| d.invisible())
                                .child(
                                    Button::new(("copy-code", bid), "Copy")
                                        .icon(Icon::Copy)
                                        .kind(Kind::Quiet)
                                        .render(t)
                                        .bg(Palette::well())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(
                                                gpui::ClipboardItem::new_string(copy.clone()),
                                            );
                                            this.notice = Some("Copied the code.".into());
                                            cx.notify();
                                        })),
                                )
                        })),
                )
            }
            Block::Table { headers, rows } => {
                let cols = headers
                    .len()
                    .max(rows.iter().map(Vec::len).max().unwrap_or(0))
                    .max(1);
                // Only the first piece has the head: a text made for one that isn't drawn would
                // be selected, and copied, with the rows it isn't over.
                let head = top.then(|| {
                    let cells = (0..cols).map(|c| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(t.len(10.0))
                            .py(t.len(6.0))
                            .text_size(t.small())
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::text())
                            .children(headers.get(c).map(|line| {
                                self.prose_el(("th", bid * 64 + c), line, live, t, cx)
                            }))
                    });
                    div()
                        .flex()
                        .min_w_0()
                        .bg(Palette::chrome())
                        .border_b_1()
                        .border_color(Palette::line())
                        .children(cells)
                });
                let mut table = boxed(div())
                    .flex()
                    .flex_col()
                    .opacity(shows)
                    .min_w_0()
                    .overflow_hidden()
                    .children(head);
                let last_row = rows.len().saturating_sub(1);
                let shown = cut.map_or(0..rows.len(), |cut| cut.of.clone());
                let from = shown.start;
                for (ri, r) in rows.get(shown).unwrap_or_default().iter().enumerate() {
                    let ri = from + ri;
                    let mut row_el = div().flex().min_w_0().when(ri < last_row, |d| {
                        d.border_b_1().border_color(Palette::line())
                    });
                    for c in 0..cols {
                        let cell = r.get(c);
                        row_el = row_el.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(t.len(10.0))
                                .py(t.len(6.0))
                                .text_size(t.small())
                                .text_color(Palette::text2())
                                .when_some(cell, |d, line| {
                                    d.child(self.prose_el(
                                        ("td", (bid * CUT_IDS + ri) * 32 + c),
                                        line,
                                        live,
                                        t,
                                        cx,
                                    ))
                                }),
                        );
                    }
                    table = table.child(row_el);
                }
                table
            }
            Block::Image { alt, src } => self.inline_image(bid, alt, src, t, cx),
        }
    }
}

/// How far apart the blocks of two turns are numbered.
const BLOCK_IDS: usize = 100_000;

/// How far apart the rows of two tables, and the stretches of two code blocks, are numbered.
const CUT_IDS: usize = 100_000;

/// A picture shown in the answer, with its words under it.
fn picture(path: std::path::PathBuf, alt: &str, t: Type) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(t.len(4.0))
        .child(
            gpui::img(path)
                .max_w_full()
                .max_h(t.len(360.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(Palette::line())
                .object_fit(gpui::ObjectFit::Contain),
        )
        .when(!alt.is_empty(), |d| {
            d.child(
                div()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(alt.to_owned()),
            )
        })
}

/// A picture's card with a line under its words saying why it isn't showing.
fn with_note(card: Div, note: String, t: Type) -> Div {
    card.flex_wrap().child(
        div()
            .w_full()
            .pl(t.icon() + t.len(8.0))
            .text_color(Palette::text2())
            .child(note),
    )
}

/// A picture's card with a quiet line under its words ("Loading…").
fn with_quiet_note(card: Div, note: String, t: Type) -> Div {
    card.flex_wrap().child(
        div()
            .w_full()
            .pl(t.icon() + t.len(8.0))
            .text_color(Palette::muted())
            .child(note),
    )
}

/// The stand-in for a picture that isn't showing: its mark and its words.
fn image_card(label: &str, t: Type) -> Div {
    div()
        .flex()
        .items_center()
        .min_w_0()
        .gap(t.len(8.0))
        .px(t.len(10.0))
        .py(t.len(6.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(Palette::line())
        .bg(Palette::well())
        .text_size(t.small())
        .text_color(Palette::muted())
        .child(div().flex_none().child(Icon::Image.view(t.icon(), Palette::muted())))
        .child(div().flex_none().max_w(t.len(240.0)).truncate().child(label.to_owned()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_turn_that_changed_many_files_names_the_first_ones() {
        assert_eq!([0, 3, 13, 14, 200].map(super::chips_shown), [0, 3, 13, 12, 12]);
    }

    #[test]
    fn a_failed_step_shows_its_last_lines_without_the_runner_headings() {
        let out = "Command exited with code 128.\n\nCommand output:\nfatal: Needed a single revision\n";
        assert_eq!(
            super::failure_lines(out, 4),
            vec!["fatal: Needed a single revision".to_owned()]
        );
        assert_eq!(super::failure_lines("a\nb\nc", 2), vec!["b".to_owned(), "c".to_owned()]);
        assert!(super::failure_lines("", 4).is_empty());
    }

    #[test]
    fn a_step_row_opens_only_when_it_has_more_to_show() {
        use super::{step_opens, StepOpens};
        use turnout_core::domain::transcript::{Edit, Step, StepState};
        let step = |state, output: &str, edit: Option<Edit>| Step {
            label: "Run cargo test".into(),
            state,
            output: output.into(),
            edit,
        };
        let long = "a\nb\nc\nd\ne\nf";
        let opens = |state, output, moved_past| step_opens(&step(state, output, None), moved_past, false);
        assert_eq!(opens(StepState::Done, "", false), StepOpens::Nothing);
        assert_eq!(opens(StepState::Failed, long, false), StepOpens::Output);
        assert_eq!(opens(StepState::Failed, "a\nb", false), StepOpens::Nothing);
        assert_eq!(opens(StepState::Failed, "a\nb", true), StepOpens::Output);
        assert_eq!(opens(StepState::Done, "a", false), StepOpens::Output);
        assert_eq!(opens(StepState::Running, "a", false), StepOpens::Nothing);
        let edit = Edit {
            path: "src/lib.rs".into(),
            added: 1,
            removed: 0,
        };
        assert_eq!(
            step_opens(&step(StepState::Done, "", Some(edit)), false, false),
            StepOpens::File("src/lib.rs".into())
        );
    }

    #[test]
    fn clocks_read_like_a_stopwatch() {
        assert_eq!(super::clock(42_000), "0:42");
        assert_eq!(super::clock(725_000), "12:05");
        assert_eq!(super::clock(3_725_000), "1:02:05");
    }

    #[test]
    fn a_limit_says_when_the_provider_is_back() {
        let now = 1_794_850_000_000;
        let soon = super::back_at("1794853451", now).unwrap_or_default();
        assert!(soon.starts_with("back at ") && soon.ends_with('M'), "{soon}");
        let far = super::back_at("1795250000", now).unwrap_or_default();
        assert!(far.starts_with("back Nov ") && far.ends_with('M'), "{far}");
        assert_eq!(super::back_at("1794000000", now), None, "already past");
        assert_eq!(super::back_at("5pm", now).as_deref(), Some("back at 5pm"));
        assert_eq!(super::back_at("Nov 24", now).as_deref(), Some("back Nov 24"));
        assert_eq!(super::back_at(" ", now), None);
    }

    #[test]
    fn an_ai_that_was_ready_but_not_tried_is_still_listed_as_skipped() {
        let p = |ready: bool, detail: &str| super::Provider {
            id: "deepseek".into(),
            name: "DeepSeek".into(),
            ready,
            detail: detail.into(),
            back_ms: None,
            guess: false,
            set_up: ready,
            off: false,
            sign_in: None,
        };
        assert_eq!(
            super::skipped_words(&p(true, "pay as you go"), 0),
            "Skipped · Not tried for this turn"
        );
        assert_eq!(
            super::skipped_words(&p(false, "set DEEPSEEK_API_KEY."), 0),
            "Skipped · Set DEEPSEEK_API_KEY"
        );
    }

    #[test]
    fn hints_start_with_a_capital_and_keep_the_rest() {
        assert_eq!(
            super::sentence("set DEEPSEEK_API_KEY (environment)"),
            "Set DEEPSEEK_API_KEY (environment)"
        );
        assert_eq!(super::sentence("`codex` not found"), "`codex` not found");
        assert_eq!(super::sentence(""), "");
    }
}
