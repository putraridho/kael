//! What each part of a turn shows, and what is kept of the turns that are near the screen.

use std::time::{Duration, Instant};

use gpui::{div, prelude::*, px, AnyElement, Context, Window};
use turnout_core::domain::transcript::Turn;

use crate::answers::AnswerBlocks;
use crate::theme::Type;
use crate::window::Workspace;

use super::Key;

/// How many blocks of an answer make one part of it.
const BLOCKS: usize = 4;

/// The space between two turns, at the default text size.
const BETWEEN: f32 = 18.0;

/// The space over the first turn and under the last one.
const EDGE: f32 = 24.0;

/// The space between the pieces of a turn.
pub(crate) const WITHIN: f32 = 12.0;

/// How much of an answer is looked at to guess how many lines it has.
const SAMPLE: usize = 256;

/// How long a new notice may still be coming in.
const NOTICE_COMES: Duration = Duration::from_millis(300);

/// About how many lines `text` takes when `wide` letters fit on one.
fn lines(text: &str, wide: f64) -> f64 {
    if text.is_empty() {
        return 0.0;
    }
    let sample = &text.as_bytes()[..text.len().min(SAMPLE)];
    let ends = sample.iter().filter(|b| **b == b'\n').count() as f64;
    let long = text.len() as f64;
    (long / wide).max(1.0) + ends / sample.len() as f64 * long * 0.6
}

impl Workspace {
    /// Turn `number`'s answer as far as it shows, and whether more of it is still to show.
    fn answer_shown(&self, number: usize) -> (&str, bool) {
        let Some(turn) = self.session.turns.get(number) else {
            return ("", false);
        };
        match self.reveal {
            Some(r) if r.turn == number && r.shown < turn.answer.len() => {
                (turn.answer.get(..r.shown).unwrap_or(&turn.answer), true)
            }
            _ => (turn.answer.as_str(), false),
        }
    }

    /// The blocks of turn `number`'s answer that show, read once and kept while it is near.
    fn answer_blocks(&self, number: usize) -> AnswerBlocks {
        let (answer, more) = self.answer_shown(number);
        let comes = more || self.session.turns.get(number).is_some_and(Turn::running);
        self.answers.borrow_mut().blocks(number, answer, comes)
    }

    /// How many parts turn `number` has: its head, its answer a few blocks at a time, its foot.
    pub(super) fn part_count(&self, number: usize) -> usize {
        2 + self.answer_blocks(number).len().div_ceil(BLOCKS)
    }

    /// About how tall turn `number` is at this width: what it holds, by the letter.
    pub(super) fn turn_guess(&self, number: usize, width: f64, t: Type) -> f64 {
        let Some(turn) = self.session.turns.get(number) else {
            return 0.0;
        };
        let len = |at: f32| f64::from(f32::from(t.len(at)));
        let line = f64::from(f32::from(t.body())) * 1.5;
        let wide = ((width - len(64.0)) / (line * 0.32)).max(10.0);
        let steps = match turn.steps.len() {
            0 => 0.0,
            n => len(60.0) + len(34.0) * n.min(3) as f64,
        };
        let prompt = lines(&turn.prompt, wide * 0.8).max(1.0) * line;
        len(130.0) + prompt + lines(&turn.answer, wide) * line + steps
    }

    /// Whether turn `number` is over and all of its answer shows, so it stays as it is.
    pub(super) fn turn_rests(&self, number: usize) -> bool {
        let turn = self.session.turns.get(number);
        turn.is_some_and(|t| !t.running()) && !self.answer_shown(number).1
    }

    /// Part `key` of the chat, `t` the text sizes, with the space over it.
    pub(super) fn part_view(&mut self, key: Key, t: Type, cx: &mut Context<Self>) -> AnyElement {
        if key == Key::AFTER {
            return self.after_view(t, cx);
        }
        let (number, this) = (key.turn, &*self);
        let row = || {
            let row = div().flex().flex_col().w_full().min_w_0();
            row.px(t.len(32.0))
        };
        let Some(turn) = this.session.turns.get(number) else {
            return div().into_any_element();
        };
        if key.part == 0 {
            let first = this.session.turns.whole() && number == this.session.turns.first_number();
            return row()
                .pt(t.len(if first { EDGE } else { BETWEEN }))
                .gap(t.len(BETWEEN))
                .children((this.new_from == Some(number)).then(|| crate::conversation::new_line(t)))
                .child(this.turn_head(number, turn, t, cx))
                .into_any_element();
        }
        let blocks = this.answer_blocks(number);
        let from = (key.part - 1) * BLOCKS;
        if from >= blocks.len() {
            let more = this.answer_shown(number).1;
            let foot = this.turn_foot(number, turn, more, t, cx);
            return row().child(foot).into_any_element();
        }
        let comes = !this.turn_rests(number);
        row()
            .pt(t.len(if from == 0 { WITHIN } else { 10.0 }))
            .gap(t.len(10.0))
            .children(
                blocks
                    .from(from)
                    .take(BLOCKS)
                    .map(|(i, block)| this.answer_block(number, i, block, comes, t, cx)),
            )
            .into_any_element()
    }

    /// What follows the turns: what a chat with none says, a turn that runs in another program,
    /// the last notice, and the room under it all.
    fn after_view(&mut self, t: Type, _: &mut Context<Self>) -> AnyElement {
        if self.noted.as_ref().map(|n| &n.0) != self.notice.as_ref() {
            self.noted = self.notice.clone().map(|notice| (notice, Instant::now()));
        }
        let comes = self.noted.as_ref().is_some_and(|n| n.1.elapsed() < NOTICE_COMES);
        // The empty box at the top keeps the space over whatever comes first.
        let empty = self.session.turns.is_empty();
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .px(t.len(32.0))
            .pt(t.len(if empty { EDGE - BETWEEN } else { 0.0 }))
            .pb(t.len(EDGE) + px(self.room as f32))
            .gap(t.len(BETWEEN))
            .child(div().flex_none())
            .children(empty.then(|| self.first_run(t)))
            .children(self.after_turns(comes, t))
            .into_any_element()
    }

    /// The turns were laid out, those from the first to the last of `near` close to the screen,
    /// in `took`. What moves asks for its next frame, and what was only kept to draw turns
    /// further away goes.
    pub(super) fn turns_drawn(
        &mut self,
        near: Option<(usize, usize)>,
        took: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow.corrected(self.scroll.take_corrected());
        let moving = self.moving.get_mut();
        if moving.take_more() {
            window.request_animation_frame();
        }
        if moving.take_loops() {
            self.beat(cx);
        }
        crate::redraw::frame(took, self.answers.get_mut().take_read());
        let watched = self.watched.map(|w| w.0);
        if let Some(number) = watched {
            let blocks = self.answer_blocks(number).len();
            self.moving.get_mut().came(blocks);
        }
        let Some((from, to)) = near else { return };
        let kept = |turn: usize| (from..=to).contains(&turn) || watched == Some(turn);
        self.answers.get_mut().keep(kept);
        self.moving.get_mut().keep(kept);
    }

    /// The text selected in the chat, on screen or not, as it is copied.
    pub(crate) fn selected_text(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let t = Self::t(cx);
        let (start, end) = self.selection.borrow().parts()?;
        let last = self.session.turns.last_number()?;
        let mut parts = Vec::new();
        for turn in start.turn..=end.turn.min(last) {
            for part in 0..self.part_count(turn) {
                let key = Key { turn, part };
                if key < start || key > end {
                    continue;
                }
                self.selection.borrow_mut().begin_part(key);
                drop(self.part_view(key, t, cx));
                parts.push((key, self.selection.borrow_mut().take_part()));
            }
            // Only the turns near the screen are kept read.
            if (start.turn..end.turn).contains(&turn) {
                self.answers.get_mut().keep(|kept| kept != turn);
            }
        }
        self.selection.borrow().text_of(parts)
    }
}

#[cfg(test)]
mod tests {
    use super::lines;

    #[test]
    fn a_guess_of_lines_goes_by_length_and_line_ends() {
        assert_eq!(lines("", 80.0), 0.0);
        assert_eq!(lines("short", 80.0), 1.0);
        let long = "word ".repeat(400);
        assert_eq!(lines(&long, 80.0), 25.0);
        let listed = "- a point\n".repeat(200);
        let guess = lines(&listed, 80.0);
        assert!((120.0..220.0).contains(&guess), "{guess}");
    }
}
