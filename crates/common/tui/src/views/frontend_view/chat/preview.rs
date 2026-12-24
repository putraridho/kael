//! The answer being written, laid out for the chat pane a delta at a time.
//!
//! A frame comes with every delta, so laying out the whole answer each time would make a long
//! answer cost more on every frame (quadratic over the turn). The rows of the source lines
//! already finished (up to the last `\n`) never change at a given width, so they are kept, and
//! each frame lays out only the open last line and whatever a line carries into it (an open
//! code fence, a table not yet closed). A new width, style or speaker, or text that is not a
//! continuation of what was laid out, starts over.

use std::sync::Mutex;

use crate::render::look::{Look, GUTTER};
use crate::render::{answer_row, truncate_to_width, AnswerLayout, Style};

/// The kept rows of the answer being written. Lives in the app; the view fills it.
#[derive(Default)]
pub struct AnswerPreview(Mutex<Option<Laid>>);

/// What the finished lines were laid out for, and what they gave.
struct Laid {
    width: usize,
    style: Style,
    speaker: String,
    /// The source laid out so far: whole lines, each with its `\n`.
    done: String,
    layout: AnswerLayout,
    /// One chat row per laid-out line of `done`.
    rows: Vec<Row>,
}

struct Row {
    text: String,
    /// The laid-out line was empty: trailing ones are not shown.
    empty: bool,
}

impl Laid {
    fn new(width: usize, style: Style, speaker: &str) -> Self {
        Self { width, style, speaker: speaker.to_string(), done: String::new(), layout: AnswerLayout::new(style, crate::render::look::prose_width(width).saturating_sub(GUTTER)), rows: Vec::new() }
    }

    fn fits(&self, text: &str, width: usize, style: Style, speaker: &str) -> bool {
        self.width == width && self.style == style && self.speaker == speaker && text.starts_with(self.done.as_str())
    }

    /// The chat row of laid-out line `index`.
    fn row(&self, index: usize, line: &str, lk: &Look) -> Row {
        Row { text: truncate_to_width(&answer_row(index, line, &self.speaker, self.width, lk), self.width), empty: line.is_empty() }
    }

    /// Lay out the lines of `text` finished since the last frame.
    fn catch_up(&mut self, text: &str) {
        let end = text.rfind('\n').map_or(0, |i| i + 1);
        if end <= self.done.len() {
            return;
        }
        let lk = Look::new(self.style);
        let mut laid = Vec::new();
        for raw in text[self.done.len()..end - 1].split('\n') {
            self.layout.line(raw, &mut laid);
        }
        for line in laid {
            let row = self.row(self.rows.len(), &line, &lk);
            self.rows.push(row);
        }
        self.done.push_str(&text[self.done.len()..end]);
    }
}

impl AnswerPreview {
    /// The newest `height` rows of `text` as the chat pane shows it: what
    /// [`crate::render::answer_panel`] of [`crate::render::answer_text`] gives, each row cut
    /// to `width`, but laying out only what is new since the last call.
    pub(in crate::views::frontend_view) fn rows(&self, text: &str, speaker: &str, style: Style, width: usize, height: usize) -> Vec<String> {
        let mut kept = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !kept.as_ref().is_some_and(|l| l.fits(text, width, style, speaker)) {
            *kept = Some(Laid::new(width, style, speaker));
        }
        let Some(laid) = kept.as_mut() else { return Vec::new() };
        laid.catch_up(text);
        let lk = Look::new(style);
        let tail: Vec<Row> = laid.layout.open_tail(&text[laid.done.len()..]).iter().enumerate().map(|(i, l)| laid.row(laid.rows.len() + i, l, &lk)).collect();
        let n = laid.rows.len();
        let shown = match tail.iter().rposition(|r| !r.empty) {
            Some(i) => n + i + 1,
            None => laid.rows.iter().rposition(|r| !r.empty).map_or(1, |i| i + 1),
        };
        let total = shown + 1;
        let skip = total.saturating_sub(height);
        let mut out = Vec::with_capacity(total - skip);
        if skip == 0 {
            out.push(String::new());
        }
        let first = skip.saturating_sub(1);
        if first < n {
            out.extend(laid.rows[first..shown.min(n)].iter().map(|r| r.text.clone()));
        }
        let from = first.saturating_sub(n);
        out.extend(tail.into_iter().take(shown.saturating_sub(n)).skip(from).map(|r| r.text));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{answer_panel, answer_text};

    const ON: Style = Style { enabled: true, terminal: true };
    const OFF: Style = Style { enabled: false, terminal: true };

    /// What the pane showed before the rows were kept: the whole answer laid out again.
    fn from_scratch(text: &str, speaker: &str, style: Style, width: usize, height: usize) -> Vec<String> {
        let laid = answer_panel(&answer_text(text, style, crate::render::look::prose_width(width).saturating_sub(GUTTER)), speaker, style, width);
        let rows: Vec<String> = laid.split('\n').map(|l| truncate_to_width(l, width)).collect();
        rows[rows.len().saturating_sub(height)..].to_vec()
    }

    const ANSWER: &str = "# Plan\n\nThe parser keeps **trailing commas** and reports `span` for each token, \
        so a long sentence wraps over more than one row of the pane.\n\n- one item\n- two items that are long enough to wrap onto a second row of the pane\n\n\
        ```rust\nfn main() {\n    let s = \"/* not a comment\";\n\n    println!(\"{s}\");\n}\n```\n\n\
        | a | b |\n|---|--:|\n| 1 | 22 |\n| 333 | 4 |\n\nafter the table\n\n\n";

    #[test]
    fn a_stream_shows_what_laying_out_the_whole_answer_shows() {
        for style in [ON, OFF] {
            for width in [24, 60, 120] {
                for height in [1, 3, 8, 200] {
                    let preview = AnswerPreview::default();
                    let mut end = 0;
                    while end < ANSWER.len() {
                        end = (end + 3).min(ANSWER.len());
                        while !ANSWER.is_char_boundary(end) {
                            end += 1;
                        }
                        let text = &ANSWER[..end];
                        assert_eq!(preview.rows(text, "opus", style, width, height), from_scratch(text, "opus", style, width, height), "{width}x{height} at {end}: {text:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_new_width_or_a_new_answer_lays_out_again() {
        let preview = AnswerPreview::default();
        let first = &ANSWER[..120];
        preview.rows(first, "opus", ON, 60, 50);
        assert_eq!(preview.rows(first, "opus", ON, 30, 50), from_scratch(first, "opus", ON, 30, 50));
        assert_eq!(preview.rows(first, "codex", ON, 30, 50), from_scratch(first, "codex", ON, 30, 50));
        let other = "something else entirely\n\n```\nopen fence\n";
        assert_eq!(preview.rows(other, "codex", ON, 30, 50), from_scratch(other, "codex", ON, 30, 50));
    }
}
