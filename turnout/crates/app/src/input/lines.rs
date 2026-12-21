//! A multi-line text buffer (the text area's): the edits are the one-line field's
//! ([`super::edit::Editor`]) with line breaks kept, plus what lines add — where a line starts
//! and ends, and the rows a wrapped text is shown in ([`Rows`]), so the caret can go up and down
//! and Home and End keep to the row on screen. Pure: the view measures, this counts.

use std::ops::Range;

use super::edit::{previous_grapheme, Editor, ManyLines};

/// The text of a text area and where its caret is.
pub type Lines = Editor<ManyLines>;

impl Lines {
    /// Where the line holding `offset` starts (after the line break before it).
    pub fn line_start(&self, offset: usize) -> usize {
        let offset = offset.min(self.text().len());
        self.text()[..offset].rfind('\n').map_or(0, |i| i + 1)
    }

    /// Where the line holding `offset` ends (at the line break after it, else the text's end).
    pub fn line_end(&self, offset: usize) -> usize {
        let offset = offset.min(self.text().len());
        self.text()[offset..]
            .find('\n')
            .map_or(self.text().len(), |i| offset + i)
    }

    /// A line break at the caret (Shift-Enter).
    pub fn newline(&mut self) {
        self.replace(None, "\n");
    }

    /// Takes the text out, leaving the buffer empty (a message sent).
    pub fn take(&mut self) -> String {
        let text = self.text().to_owned();
        self.set("");
        text
    }
}

/// One row on screen: a whole line, or the part of a wrapped line that fits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Row {
    /// Where it starts in the text.
    pub start: usize,
    /// Where it ends (the next row's start, or its line's end).
    pub end: usize,
    /// Which line it belongs to, from 0.
    pub line: usize,
    /// The last row of its line.
    pub last: bool,
}

/// The rows a text is shown in, top to bottom.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Rows {
    rows: Vec<Row>,
    lines: usize,
}

impl Rows {
    /// No rows yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the next line, starting at `start` in the text and `len` bytes long, wrapped where
    /// each of `wraps` (offsets inside the line, increasing) says.
    pub fn push_line(&mut self, start: usize, len: usize, wraps: impl IntoIterator<Item = usize>) {
        let line = self.lines;
        let mut from = start;
        for wrap in wraps {
            let at = start + wrap.min(len);
            if at > from && at < start + len {
                self.rows.push(Row {
                    start: from,
                    end: at,
                    line,
                    last: false,
                });
                from = at;
            }
        }
        self.rows.push(Row {
            start: from,
            end: start + len,
            line,
            last: true,
        });
        self.lines += 1;
    }

    /// How many rows.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// The row at `index`, clamped to the last.
    pub fn row(&self, index: usize) -> Option<Row> {
        self.rows
            .get(index.min(self.rows.len().saturating_sub(1)))
            .copied()
    }

    /// The row the caret at `offset` shows on: a wrap point belongs to the row it starts.
    pub fn row_of(&self, offset: usize) -> usize {
        self.rows
            .partition_point(|row| row.start <= offset)
            .saturating_sub(1)
    }

    /// The rows from `first` to `last` that `range` covers, with the part of each it covers.
    pub fn spans(&self, range: Range<usize>) -> impl Iterator<Item = (usize, Range<usize>)> + '_ {
        let first = self.row_of(range.start);
        let last = self.row_of(range.end);
        (first..=last).filter_map(move |ix| {
            let row = self.rows.get(ix)?;
            let span = range.start.max(row.start)..range.end.min(row.end);
            (span.start < span.end || range.is_empty()).then_some((ix, span))
        })
    }

    /// `offset` kept on row `index`: past a wrapped row's end it stays before the wrap, so the
    /// caret doesn't jump to the next row.
    pub fn keep_on(&self, index: usize, offset: usize, text: &str) -> usize {
        match self.row(index) {
            Some(row) if !row.last && offset >= row.end => {
                previous_grapheme(text, row.end).max(row.start)
            }
            Some(row) => offset.clamp(row.start, row.end),
            None => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_know_their_ends() {
        let mut l = Lines::default();
        l.set("ab\r\ncd\n");
        assert_eq!(l.text(), "ab\ncd\n");
        assert_eq!((l.line_start(4), l.line_end(4)), (3, 5));
        assert_eq!((l.line_start(0), l.line_end(0)), (0, 2));
        assert_eq!((l.line_start(6), l.line_end(6)), (6, 6));
        l.move_to(2);
        l.newline();
        assert_eq!((l.text(), l.caret()), ("ab\n\ncd\n", 3));
        assert_eq!(l.take(), "ab\n\ncd\n");
        l.replace(None, " \n\t");
    }

    #[test]
    fn pasted_breaks_are_kept() {
        let mut l = Lines::default();
        l.replace(None, "one\r\ntwo\rthree");
        assert_eq!(l.text(), "one\ntwo\nthree");
        assert!(l.backspace());
        l.move_to(4);
        assert!(l.backspace());
        assert_eq!(l.text(), "onetwo\nthre");
    }

    #[test]
    fn rows_follow_lines_and_wraps() {
        // "hello world" wrapped after "hello ", then "x", then an empty last line.
        let text = "hello world\nx\n";
        let mut rows = Rows::new();
        rows.push_line(0, 11, [6]);
        rows.push_line(12, 1, []);
        rows.push_line(14, 0, []);
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows.row(1),
            Some(Row {
                start: 6,
                end: 11,
                line: 0,
                last: true
            })
        );
        assert_eq!(rows.row_of(5), 0);
        assert_eq!(rows.row_of(6), 1);
        assert_eq!(rows.row_of(11), 1);
        assert_eq!(rows.row_of(12), 2);
        assert_eq!(rows.row_of(14), 3);
        assert_eq!(rows.row(9).map(|r| r.line), Some(2));
        assert_eq!(rows.keep_on(0, 6, text), 5);
        assert_eq!(rows.keep_on(1, 11, text), 11);
        assert_eq!(rows.keep_on(1, 2, text), 6);
        let spans: Vec<_> = rows.spans(3..13).collect();
        assert_eq!(spans, vec![(0, 3..6), (1, 6..11), (2, 12..13)]);
        assert_eq!(rows.spans(7..7).collect::<Vec<_>>(), vec![(1, 7..7)]);
    }

    #[test]
    fn a_wrap_at_the_end_adds_no_empty_row() {
        let mut rows = Rows::new();
        rows.push_line(0, 4, [0, 4]);
        assert_eq!(rows.len(), 1);
    }
}
