//! What the one-line field and the text area share: the text, the selection, the text an input
//! method is composing, and every edit either makes. Offsets are UTF-8 byte offsets on grapheme
//! boundaries; the platform's UTF-16 offsets are turned into them here.
//!
//! The two differ only in what a line break becomes, which a [`Breaks`] policy decides:
//! [`ManyLines`] keeps it
//! ([`super::lines::Lines`]).

use std::borrow::Cow;
use std::fmt::Debug;
use std::marker::PhantomData;
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use super::undo::Snapshot;

/// What a line break in typed, pasted or set text becomes.
pub trait Breaks: Clone + Copy + Debug + Default + Eq {
    /// `text` as it goes in at the caret.
    fn clean(text: &str) -> Cow<'_, str>;

    /// `text` as it replaces everything.
    fn whole(text: &str) -> String {
        Self::clean(text).into_owned()
    }
}

/// Many lines: every line break (`\r\n`, `\r`, `\n`) becomes `\n`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ManyLines;

impl Breaks for ManyLines {
    fn clean(text: &str) -> Cow<'_, str> {
        if text.contains('\r') {
            Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
        } else {
            Cow::Borrowed(text)
        }
    }
}

/// Text being edited and where its caret is, its line breaks kept or not by `B`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Editor<B: Breaks> {
    text: String,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    breaks: PhantomData<B>,
}

impl<B: Breaks> Editor<B> {
    /// The text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The selection (empty: the caret).
    pub fn selected(&self) -> Range<usize> {
        self.selected.clone()
    }

    /// The selection runs from its end back to its start.
    pub fn reversed(&self) -> bool {
        self.reversed
    }

    /// The text an input method is composing.
    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// Where the caret is: the moving end of the selection.
    pub fn caret(&self) -> usize {
        if self.reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    /// Replaces everything with `text`, the caret at its end.
    pub fn set(&mut self, text: &str) {
        let text = B::whole(text);
        let end = text.len();
        *self = Self {
            text,
            selected: end..end,
            reversed: false,
            marked: None,
            breaks: PhantomData,
        };
    }

    /// The text and selection now, for undo.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            selected: self.selected.clone(),
            reversed: self.reversed,
        }
    }

    /// Puts back text and a selection from [`Self::snapshot`]; nothing stays composing.
    pub fn restore(&mut self, snapshot: Snapshot) {
        let len = snapshot.text.len();
        let clamp = |at: usize| at.min(len);
        self.selected = clamp(snapshot.selected.start)..clamp(snapshot.selected.end);
        self.reversed = snapshot.reversed;
        self.text = snapshot.text;
        self.marked = None;
    }

    /// Moves the caret to `offset`, dropping the selection.
    pub fn move_to(&mut self, offset: usize) {
        let offset = offset.min(self.text.len());
        self.selected = offset..offset;
        self.reversed = false;
    }

    /// Moves the caret to `offset`, keeping the other end of the selection.
    pub fn select_to(&mut self, offset: usize) {
        let offset = offset.min(self.text.len());
        if self.reversed {
            self.selected.start = offset;
        } else {
            self.selected.end = offset;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
    }

    /// Selects everything.
    pub fn select_all(&mut self) {
        self.selected = 0..self.text.len();
        self.reversed = false;
    }

    /// The grapheme boundary before `offset`.
    pub fn previous(&self, offset: usize) -> usize {
        previous_grapheme(&self.text, offset)
    }

    /// The grapheme boundary after `offset`.
    pub fn next(&self, offset: usize) -> usize {
        next_grapheme(&self.text, offset)
    }

    /// Left: to the selection's start, else one grapheme back.
    pub fn left(&mut self) {
        let to = if self.selected.is_empty() {
            self.previous(self.caret())
        } else {
            self.selected.start
        };
        self.move_to(to);
    }

    /// Right: to the selection's end, else one grapheme on.
    pub fn right(&mut self) {
        let to = if self.selected.is_empty() {
            self.next(self.caret())
        } else {
            self.selected.end
        };
        self.move_to(to);
    }

    /// Backspace: the selection, else the grapheme before the caret. False when nothing went.
    pub fn backspace(&mut self) -> bool {
        if self.selected.is_empty() {
            let before = self.previous(self.caret());
            if before == self.caret() {
                return false;
            }
            self.select_to(before);
        }
        self.replace(None, "");
        true
    }

    /// Delete: the selection, else the grapheme after the caret. False when nothing went.
    pub fn delete(&mut self) -> bool {
        if self.selected.is_empty() {
            let after = self.next(self.caret());
            if after == self.caret() {
                return false;
            }
            self.select_to(after);
        }
        self.replace(None, "");
        true
    }

    /// The selected text.
    pub fn selection_text(&self) -> &str {
        &self.text[self.selected.clone()]
    }

    /// Puts `new` in place of `range` (else what is being composed, else the selection), the
    /// caret after it, its line breaks as `B` decides.
    pub fn replace(&mut self, range: Option<Range<usize>>, new: &str) {
        let range = self.target(range);
        let new = B::clean(new);
        self.text.replace_range(range.clone(), &new);
        let end = range.start + new.len();
        self.selected = end..end;
        self.reversed = false;
        self.marked = None;
    }

    /// Puts `new` in place as composing text, selecting `selected` inside it (UTF-16 offsets
    /// relative to `new`).
    pub fn replace_and_mark(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        selected: Option<Range<usize>>,
    ) {
        let range = self.target(range);
        self.text.replace_range(range.clone(), new);
        self.marked = (!new.is_empty()).then(|| range.start..range.start + new.len());
        let start16 = self.to_utf16(range.start);
        let len16 = new.encode_utf16().count();
        self.selected = match selected {
            Some(s) => {
                self.range_from_utf16(&(start16 + s.start.min(len16)..start16 + s.end.min(len16)))
            }
            None => range.start + new.len()..range.start + new.len(),
        };
        self.reversed = false;
    }

    /// Ends composing, keeping the text.
    pub fn unmark(&mut self) {
        self.marked = None;
    }

    /// Selects a UTF-16 range.
    pub fn select_utf16(&mut self, range: &Range<usize>) {
        self.selected = self.range_from_utf16(range);
        self.reversed = false;
    }

    fn target(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selected.clone())
    }

    /// A UTF-8 offset as UTF-16.
    pub fn to_utf16(&self, offset: usize) -> usize {
        utf16_len(&self.text, offset)
    }

    /// A UTF-16 offset as UTF-8, on a character boundary.
    pub fn offset_from_utf16(&self, offset: usize) -> usize {
        offset_from_utf16(&self.text, offset)
    }

    /// A UTF-16 range as UTF-8.
    pub fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    /// A UTF-8 range as UTF-16.
    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.to_utf16(range.start)..self.to_utf16(range.end)
    }
}

/// The grapheme boundary in `text` before `offset` (0 at the start).
pub fn previous_grapheme(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    text[..offset]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(i, _)| i)
}

/// The grapheme boundary in `text` after `offset` (its length at the end).
pub fn next_grapheme(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    if !text.is_char_boundary(offset) {
        return text
            .grapheme_indices(true)
            .find_map(|(i, _)| (i > offset).then_some(i))
            .unwrap_or(text.len());
    }
    text[offset..]
        .graphemes(true)
        .next()
        .map_or(text.len(), |g| offset + g.len())
}

/// The UTF-16 length of `text` up to the UTF-8 `offset`.
pub fn utf16_len(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    text[..offset].encode_utf16().count()
}

/// The UTF-8 offset in `text` of the UTF-16 `offset`, on a character boundary.
pub fn offset_from_utf16(text: &str, offset: usize) -> usize {
    let mut utf16 = 0;
    for (i, ch) in text.char_indices() {
        if utf16 >= offset {
            return i;
        }
        utf16 += ch.len_utf16();
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphemes_step_whole_clusters() {
        let text = "e🙂👍🏽漢";
        assert_eq!(next_grapheme(text, 0), 1);
        assert_eq!(next_grapheme(text, 1), 5);
        assert_eq!(next_grapheme(text, 5), 13);
        assert_eq!(previous_grapheme(text, 13), 5);
        assert_eq!(previous_grapheme(text, 0), 0);
        assert_eq!(next_grapheme(text, text.len()), text.len());
        assert_eq!(next_grapheme(text, 2), 5);
    }

    #[test]
    fn breaks_follow_the_policy() {
        assert_eq!(ManyLines::clean("a\r\nb\rc"), "a\nb\nc");
        assert!(matches!(ManyLines::clean("a\nb"), Cow::Borrowed(_)));
    }

    #[test]
    fn utf16_offsets_round_trip() {
        let text = "e🙂漢";
        assert_eq!(utf16_len(text, 5), 3);
        assert_eq!(utf16_len(text, 3), 1);
        assert_eq!(offset_from_utf16(text, 3), 5);
        assert_eq!(offset_from_utf16(text, 99), text.len());
    }
}
