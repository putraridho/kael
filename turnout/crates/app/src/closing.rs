//! Closing the window. Ctrl-W and Ctrl-Q are a slip away from keys people use all day, so while
//! the AI works in any chat, or a message is being written, the window asks before it closes.
//! What was typed is kept either way: see [`crate::draft_file`].

use gpui::prelude::*;
use gpui::{deferred, div, px, App, Context, FontWeight, Keystroke, Modifiers, MouseDownEvent, Window};

use crate::theme::{Palette, Radius, Type};
use crate::ui::{Button, Kind};
use crate::window::{Centre, Workspace};

/// The question whether to close, while it shows: which of its two answers Enter gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Closing {
    yes: bool,
    /// What isn't sent couldn't be written down, and goes with the window.
    loses: bool,
}

/// What closing is asked with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum With {
    /// Ctrl-W, which deletes a word in a terminal.
    CtrlW,
    /// Ctrl-Q, the window's own close button, or the menu.
    Quit,
}

/// What the question says: its title, the line under it, and its answers.
#[derive(Debug, PartialEq)]
struct Words {
    title: String,
    line: String,
    no: &'static str,
    yes: &'static str,
}

/// Whether a key pressed with these goes over text, as Ctrl-Left does, and picks no answer.
fn of_text(held: Modifiers) -> bool {
    held.control || held.alt || held.platform || held.function
}

/// The question, with the AI at work in these chats (its title, and whether it waits for the
/// person), something not sent, and whether closing `loses` that.
fn words(at_work: &[(String, bool)], unsent: bool, loses: bool) -> Words {
    let kept = match (loses, unsent) {
        (true, true) => " What you haven't sent couldn't be saved, and will be lost.",
        (true, false) => " A message you sent may come back in its box, as the disk can't be written.",
        (false, true) => " What you haven't sent is kept.",
        (false, false) => "",
    };
    let title = match at_work {
        [] => "Close Turnout?".into(),
        [(one, _)] => format!("Stop \u{201c}{one}\u{201d} and close?"),
        more => format!("Stop {} chats and close?", more.len()),
    };
    let does = match at_work {
        [] if kept.is_empty() => "Nothing is running any more.",
        [] => "",
        [(_, true)] => "It is waiting for your answer. Files it changed stay changed, but its unfinished answer is lost.",
        chats if chats.iter().all(|(_, waits)| *waits) => {
            "They are waiting for your answers. Files they changed stay changed, but their unfinished answers are lost."
        }
        _ => "The AI is still working. Files it changed stay changed, but its unfinished answer is lost.",
    };
    let (no, yes) = match at_work {
        [] => ("Keep it open", "Close"),
        _ => ("Keep working", "Stop and close"),
    };
    Words {
        title,
        line: format!("{does}{kept}").trim_start().to_owned(),
        no,
        yes,
    }
}

impl Workspace {
    /// Closes the window, which quits, or asks first when that would stop something.
    pub(crate) fn ask_to_close(&mut self, with: With, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        let loses = !self.drafts_are_safe(cx);
        let writing = with == With::CtrlW && self.writing(cx);
        let asks = !self.at_work().is_empty() || writing || loses;
        if !asks {
            cx.quit();
            return;
        }
        self.close_palette(window, cx);
        self.shut_steer(cx);
        self.menu = None;
        self.selection_menu = None;
        // One asked to close from outside may be behind others.
        window.activate_window();
        self.closing = Some(Closing { yes: false, loses });
        cx.notify();
    }

    /// Whether the message box holds something not sent yet.
    fn writing(&self, cx: &App) -> bool {
        !self.composer.read(cx).text().trim().is_empty() || !self.attachments.is_empty()
    }

    fn answer_closing(&mut self, yes: bool, cx: &mut Context<Self>) {
        self.closing = None;
        if yes {
            cx.quit();
        }
        cx.notify();
    }

    /// A key while the question shows: it takes all of them, so none reaches what is behind it.
    /// Another Ctrl-W, or one that is held, is no answer.
    pub(crate) fn closing_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(closing) = &mut self.closing else {
            return false;
        };
        let yes = closing.yes;
        match key.key.as_str() {
            "escape" => self.answer_closing(false, cx),
            "enter" | "space" if !key.modifiers.modified() => self.answer_closing(yes, cx),
            "tab" | "left" | "right" if !of_text(key.modifiers) => {
                closing.yes = !yes;
                cx.notify();
            }
            _ => {}
        }
        true
    }

    pub(crate) fn closing_view(
        &self,
        t: Type,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let closing = self.closing?;
        let words = words(&self.at_work(), !self.unsent_messages(cx).is_empty(), closing.loses);
        let ring = window.last_input_was_keyboard();
        let answer = |id: &'static str, label, kind, yes: bool, cx: &mut Context<Self>| {
            Button::new(id, label)
                .kind(kind)
                .render(t)
                .when(ring && closing.yes == yes, crate::ui::ringed)
                .on_click(cx.listener(move |this, _, _, cx| this.answer_closing(yes, cx)))
        };
        let card = div()
            .flex()
            .flex_col()
            .w(t.len(400.0).min(window.viewport_size().width - px(32.0)))
            .gap(t.len(6.0))
            .p(t.len(20.0))
            .rounded(Radius::CARD)
            .border_1()
            .border_color(Palette::line_strong())
            .bg(Palette::surface())
            .shadow(crate::ui::elevation())
            .occlude()
            .child(div().font_weight(FontWeight::MEDIUM).child(words.title))
            .child(div().text_color(Palette::text2()).child(words.line))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(t.len(8.0))
                    .pt(t.len(12.0))
                    .child(answer("stay-open", words.no, Kind::Primary, false, cx))
                    .child(answer("close-now", words.yes, Kind::Danger, true, cx)),
            );
        Some(
            deferred(
                div()
                    .id("closing-around")
                    .absolute()
                    .size_full()
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(Palette::dim())
                    .on_any_mouse_down(cx.listener(|_, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                    }))
                    .child(crate::ui::enter("closing", card, -4.0)),
            )
            .with_priority(4),
        )
    }

    /// Whether the card that asks for the person's OK or answer can be seen: a key may answer it
    /// only then.
    pub(crate) fn card_on_screen(&self) -> bool {
        self.centre == Centre::Conversation
            && !self.welcome
            && self.preview.is_none()
            && self.palette.is_none()
            && self.closing.is_none()
    }

    /// Over a page that hides them, says which chat waits for the person, with the way to it. On
    /// the Changes page that is only its own: the list beside it shows the others.
    pub(crate) fn waiting_strip(&self, t: Type, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let mut waiting = self.waiting();
        if self.centre == Centre::Changes {
            waiting.retain(|(id, _)| self.chats.on_screen(*id));
        }
        let (id, title) = waiting.first().cloned()?;
        let says = match waiting.len() {
            1 => format!("\u{201c}{title}\u{201d} is waiting for your answer"),
            n => format!("\u{201c}{title}\u{201d} and {} more are waiting for your answer", n - 1),
        };
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(t.len(10.0))
                .px(t.len(14.0))
                .py(t.len(8.0))
                .rounded(Radius::CARD)
                .border_1()
                .border_color(Palette::needs_line())
                .bg(Palette::needs_wash())
                .child(crate::ui::dot(Some(Palette::needs().into())))
                .child(div().flex_1().min_w_0().child(says))
                .child(
                    Button::new("show-waiting", "Show it")
                        .kind(Kind::Needs)
                        .render(t)
                        .on_click(cx.listener(move |this, _, _, cx| this.show_waiting(id, cx))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_says_what_would_stop_and_what_is_kept() {
        let chat = |title: &str, waits| (title.to_owned(), waits);
        let one = words(&[chat("Fix the parser", false)], true, false);
        assert_eq!(one.title, "Stop \u{201c}Fix the parser\u{201d} and close?");
        let line = "The AI is still working. Files it changed stay changed, but its unfinished answer is lost. What you haven't sent is kept.";
        assert_eq!(one.line, line);
        let two = words(&[chat("A", true), chat("B", false)], false, false);
        assert_eq!(two.title, "Stop 2 chats and close?");
        assert!(words(&[chat("A", true)], false, false).line.starts_with("It is waiting for your answer."));
        let idle = words(&[], true, false);
        assert_eq!((idle.line.as_str(), idle.yes), ("What you haven't sent is kept.", "Close"));
        assert!(words(&[], true, true).line.contains("will be lost"));
    }
}
