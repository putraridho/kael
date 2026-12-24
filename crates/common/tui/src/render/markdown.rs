//! Assistant text with light markdown for a styled terminal.

use crate::render::highlight::{Lang, LineState};
use crate::render::look::Look;
use crate::render::style::Style;
use crate::render::width::{clamp_width, display_width, wrap_styled};
use crate::render::wrap::Span;

mod block;
mod inline;
mod table;
#[cfg(test)]
mod tests;

use block::{code_line, fence_of, heading_text, list_marker, sanitize_answer_line, Fence};
use inline::{draw_wrapped, parse_inline, to_words};
use table::render_table;

/// Assistant text with LIGHT markdown for a styled terminal: `#` headings and list numbers bold,
/// links and backticked file paths italic and underlined,
/// `**bold**`, inline `code` in ink on the raised colour, fenced code blocks secondary and
/// indented under their faint language, list items kept with a hanging indent, quotes, and prose word-wrapped to
/// `width`. URLs are never broken; long code lines and table cells wrap so nothing is cut
/// off, and any other word wider than the line is split by column. An unclosed fence treats
/// the rest as code. Escape sequences and control characters in the text are removed. With a
/// disabled style the markdown is left as written: on a terminal each line is cleaned (tabs
/// become spaces), and pipes and logs get the text UNCHANGED.
pub fn answer_text(text: &str, style: Style, width: usize) -> String {
    let mut layout = AnswerLayout::new(style, width);
    let mut out: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        layout.line(raw, &mut out);
    }
    layout.finish(&mut out);
    out.join("\n")
}

/// Prose rows in the palette's ink rather than the terminal's own foreground; the spans
/// inside (bold, code, a faint link) keep their own paint and the ink comes back after them.
fn prose(rows: Vec<String>, lk: &Look) -> impl Iterator<Item = String> + '_ {
    rows.into_iter().map(|r| if r.trim().is_empty() { r } else { lk.ink(&r) })
}

/// [`answer_text`] one source line at a time, for an answer that is still being written: the
/// rows of the lines already finished never change, so a caller keeps them and lays out only
/// what came after ([`AnswerLayout::open_tail`]). What a line carries to the next (an open code
/// fence and its highlighting state, the rows of a table not yet closed) lives here.
#[derive(Clone)]
pub struct AnswerLayout {
    style: Style,
    width: usize,
    lk: Look,
    fence: Option<Fence>,
    table: Vec<String>,
}

impl AnswerLayout {
    pub fn new(style: Style, width: usize) -> Self {
        Self { style, width: clamp_width(width), lk: Look::new(style), fence: None, table: Vec::new() }
    }

    /// Lay out one finished source line (without its `\n`), appending its rows to `out`. A
    /// table row is held back until the table ends, since its columns depend on every row.
    pub fn line(&mut self, raw: &str, out: &mut Vec<String>) {
        if !self.style.enabled {
            out.push(if self.style.terminal { sanitize_answer_line(raw) } else { raw.to_string() });
            return;
        }
        let line = sanitize_answer_line(raw);
        if let Some(open) = self.fence.as_mut() {
            match fence_of(&line) {
                Some((c, n, info)) if c == open.ch && n >= open.len && info.is_empty() => self.fence = None,
                _ if line.trim().is_empty() => out.push(String::new()),
                _ => out.extend(wrap_styled(&code_line(&line, open, &self.lk), self.width)),
            }
            return;
        }
        if line.contains('|') {
            self.table.push(line);
            return;
        }
        self.flush_table(out);
        self.render_block_line(&line, out);
    }

    /// Lay out the held-back table rows: as a table when they form one, otherwise as ordinary
    /// lines (a `|` in prose must not drop its inline styling).
    fn flush_table(&mut self, out: &mut Vec<String>) {
        let buffered = std::mem::take(&mut self.table);
        if buffered.is_empty() {
            return;
        }
        match render_table(&buffered, &self.lk, self.width) {
            Some(rows) => out.extend(rows.into_iter().flat_map(|row| wrap_styled(&row, self.width))),
            None => {
                for line in &buffered {
                    self.render_block_line(line, out);
                }
            }
        }
    }

    /// Lay out one line that is neither a table row nor inside a code fence: a fence opener, a
    /// blank line, a heading, a list item, or prose.
    fn render_block_line(&mut self, line: &str, out: &mut Vec<String>) {
        let (lk, width) = (&self.lk, self.width);
        if let Some((c, n, info)) = fence_of(line) {
            let lang = info.split_whitespace().next();
            self.fence = Some(Fence { ch: c, len: n, lang: lang.and_then(Lang::from_info), state: LineState::Normal });
            if let Some(lang) = lang {
                out.push(format!("  {}", lk.faint(lang)));
            }
            return;
        }
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            out.push(String::new());
        } else if let Some(h) = heading_text(trimmed) {
            let words = to_words(&parse_inline(h, Span::Bold));
            out.extend(prose(draw_wrapped(&words, width, "", "", lk), lk));
        } else if let Some((indent, marker, rest)) = list_marker(line) {
            let indent = if indent * 2 >= width { 0 } else { indent };
            let shown = if marker.starts_with(|c: char| c.is_ascii_digit()) { lk.style.bold(marker) } else { marker.to_string() };
            let first = format!("{}{shown} ", " ".repeat(indent));
            let hang = " ".repeat(display_width(&first));
            let words = to_words(&parse_inline(rest, Span::Plain));
            out.extend(prose(draw_wrapped(&words, width.saturating_sub(display_width(&first)), &first, &hang, lk), lk));
        } else {
            let lead = line.len() - trimmed.len();
            let indent = if lead * 2 >= width { 0 } else { lead };
            let pad = " ".repeat(indent);
            let words = to_words(&parse_inline(trimmed, Span::Plain));
            out.extend(prose(draw_wrapped(&words, width - indent, &pad, &pad, lk), lk));
        }
    }

    /// The end of the text: a table still open is laid out.
    pub fn finish(&mut self, out: &mut Vec<String>) {
        if self.style.enabled {
            self.flush_table(out);
        }
    }

    /// The rows the text after the finished lines adds, `tail` being the last, unfinished
    /// line: as if the text ended there. Leaves this layout as it was, so the next delta
    /// continues from the finished lines.
    pub fn open_tail(&self, tail: &str) -> Vec<String> {
        let mut rest = self.clone();
        let mut out = Vec::new();
        rest.line(tail, &mut out);
        rest.finish(&mut out);
        out
    }
}
