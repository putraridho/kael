//! Mouse text selection across the conversation: drag within or across blocks (user prompts,
//! prose, links, tables, reasoning, step outputs, error boxes, code blocks), double-click + drag
//! by word, triple-click + drag by block, Shift-click to extend, auto-scroll at viewport edges,
//! and copy with Cmd/Ctrl-C or right-click.

use std::ops::Range;

use gpui::{Bounds, Pixels, Point, TextLayout};

use crate::motion::TextId;

/// One selectable piece of text drawn on the last painted frame, in visual order.
struct Entry {
    id: TextId,
    text: String,
    layout: TextLayout,
}

/// One endpoint of a selection: which text block and byte offset within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pos {
    id: TextId,
    byte: usize,
}

/// How drag-selection snaps as the pointer moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Granularity {
    #[default]
    Char,
    Word,
    Block,
}

/// Active text selection in the conversation pane.
#[derive(Default)]
pub(crate) struct ChatSelection {
    /// Entries from the last completed frame (used for hit-testing, `range_for`, and copying).
    entries: Vec<Entry>,
    /// Entries being collected during the current render pass; swapped into `entries` at
    /// `end_frame()` so `range_for()` always sees the complete visual order across all blocks.
    pending: Vec<Entry>,
    /// Initial anchor span (equal start/end for Char, word bounds for Word, full block for Block).
    anchor_start: Option<Pos>,
    anchor_end: Option<Pos>,
    head: Option<Pos>,
    granularity: Granularity,
    dragging: bool,
    /// True once the pointer moved to a different position during the current drag.
    dragged: bool,
}

impl ChatSelection {
    /// Starts collecting selectable blocks for a new render pass without discarding the previous
    /// frame's complete block list yet.
    pub(crate) fn begin_frame(&mut self) {
        self.pending.clear();
    }

    /// Registers one selectable text piece in paint order for the current render pass.
    pub(crate) fn register(&mut self, id: TextId, text: String, layout: TextLayout) {
        self.pending.push(Entry { id, text, layout });
    }

    /// Commits the current render pass's registered blocks as the active layout list.
    pub(crate) fn end_frame(&mut self) {
        std::mem::swap(&mut self.entries, &mut self.pending);
        self.pending.clear();
    }

    /// Whether a drag-selection is currently in progress.
    pub(crate) fn dragging(&self) -> bool {
        self.dragging
    }

    /// Whether a non-empty text range is currently selected.
    pub(crate) fn has_selection(&self) -> bool {
        let Some((s_ix, s_byte, e_ix, e_byte)) = self.ordered_endpoints() else {
            return false;
        };
        s_ix != e_ix || s_byte != e_byte
    }

    /// Whether the most recent mouse interaction dragged across text (used to suppress link
    /// activation on mouse-up after a drag).
    pub(crate) fn just_dragged(&self) -> bool {
        self.dragged
    }

    /// Clears the selection. Returns whether any text was selected: a plain click leaves an
    /// anchor to extend from, but nothing to see.
    pub(crate) fn clear(&mut self) -> bool {
        let had = self.has_selection();
        self.anchor_start = None;
        self.anchor_end = None;
        self.head = None;
        self.granularity = Granularity::Char;
        self.dragging = false;
        self.dragged = false;
        had
    }

    /// Starts or extends a selection on left mouse down:
    /// - Shift-click extends the existing anchor to the clicked point.
    /// - Single click starts a character drag (even from empty margin next to a line).
    /// - Double click selects the word and lets you keep dragging word-by-word.
    /// - Triple click selects the block and lets you keep dragging block-by-block.
    pub(crate) fn mouse_down(
        &mut self,
        pos: Point<Pixels>,
        click_count: usize,
        shift: bool,
    ) -> bool {
        let Some(target) = self.hit_or_nearest(pos) else {
            return self.clear();
        };
        self.dragged = false;
        if shift && self.anchor_start.is_some() && self.anchor_end.is_some() {
            self.granularity = Granularity::Char;
            self.head = Some(target);
            self.dragging = true;
            self.dragged = true;
            return true;
        }
        let Some(entry) = self.entries.iter().find(|e| e.id == target.id) else {
            return self.clear();
        };
        let id = entry.id;
        if click_count >= 3 {
            self.granularity = Granularity::Block;
            self.anchor_start = Some(Pos { id, byte: 0 });
            self.anchor_end = Some(Pos {
                id,
                byte: entry.text.len(),
            });
            self.head = self.anchor_end;
            self.dragging = true;
        } else if click_count == 2 {
            let word = word_bounds(&entry.text, target.byte);
            self.granularity = Granularity::Word;
            self.anchor_start = Some(Pos {
                id,
                byte: word.start,
            });
            self.anchor_end = Some(Pos { id, byte: word.end });
            self.head = self.anchor_end;
            self.dragging = true;
        } else {
            self.granularity = Granularity::Char;
            self.anchor_start = Some(target);
            self.anchor_end = Some(target);
            self.head = Some(target);
            self.dragging = true;
        }
        true
    }

    /// Extends an active drag selection to `pos`, snapping by character, word, or block.
    pub(crate) fn mouse_move(&mut self, pos: Point<Pixels>) -> bool {
        if !self.dragging || self.entries.is_empty() {
            return false;
        }
        let Some(target) = self.hit_or_nearest(pos) else {
            return false;
        };
        if self.head != Some(target) {
            self.head = Some(target);
            if self.anchor_start != Some(target) || self.anchor_end != Some(target) {
                self.dragged = true;
            }
            true
        } else {
            false
        }
    }

    /// Ends an active drag without clearing the highlighted text.
    pub(crate) fn mouse_up(&mut self) {
        self.dragging = false;
    }

    /// The selected byte range within block `id`, if any.
    pub(crate) fn range_for(&self, id: TextId) -> Option<Range<usize>> {
        let (s_ix, s_byte, e_ix, e_byte) = self.ordered_endpoints()?;
        let my_ix = self.entries.iter().position(|e| e.id == id)?;
        if my_ix < s_ix || my_ix > e_ix {
            return None;
        }
        let len = self.entries[my_ix].text.len();
        let range = if s_ix == e_ix {
            s_byte.min(len)..e_byte.min(len)
        } else if my_ix == s_ix {
            s_byte.min(len)..len
        } else if my_ix == e_ix {
            0..e_byte.min(len)
        } else {
            0..len
        };
        (!range.is_empty()).then_some(range)
    }

    /// The full selected text across one or more blocks, ready for the clipboard.
    /// Blocks sitting on the same horizontal row (such as table cells) are joined with tabs;
    /// stacked blocks are joined with newlines.
    pub(crate) fn selected_text(&self) -> Option<String> {
        let (s_ix, s_byte, e_ix, e_byte) = self.ordered_endpoints()?;
        let mut out = String::new();
        let mut prev: Option<TextId> = None;
        for (ix, entry) in self.entries.iter().enumerate() {
            if ix < s_ix || ix > e_ix {
                continue;
            }
            let len = entry.text.len();
            let range = if s_ix == e_ix {
                s_byte.min(len)..e_byte.min(len)
            } else if ix == s_ix {
                s_byte.min(len)..len
            } else if ix == e_ix {
                0..e_byte.min(len)
            } else {
                0..len
            };
            let Some(slice) = entry.text.get(range) else {
                continue;
            };
            if slice.is_empty() {
                continue;
            }
            if let Some(prev_id) = prev {
                if same_table_row(prev_id, entry.id) {
                    out.push('\t');
                } else {
                    out.push('\n');
                }
            }
            out.push_str(slice);
            prev = Some(entry.id);
        }
        (!out.is_empty()).then_some(out)
    }

    /// Resolves `(anchor_start, anchor_end, head)` into ordered `(start_ix, start_byte, end_ix,
    /// end_byte)` with granularity snapping applied to `head`.
    fn ordered_endpoints(&self) -> Option<(usize, usize, usize, usize)> {
        let (a_start, a_end, head) = (self.anchor_start?, self.anchor_end?, self.head?);
        let a_ix = self.entries.iter().position(|e| e.id == a_start.id)?;
        let h_ix = self.entries.iter().position(|e| e.id == head.id)?;
        let h_entry = &self.entries[h_ix];

        let before = h_ix < a_ix || (h_ix == a_ix && head.byte < a_start.byte);
        let after = h_ix > a_ix || (h_ix == a_ix && head.byte > a_end.byte);

        if before {
            let start_byte = match self.granularity {
                Granularity::Char => head.byte,
                Granularity::Word => word_bounds(&h_entry.text, head.byte).start,
                Granularity::Block => 0,
            };
            Some((h_ix, start_byte, a_ix, a_end.byte))
        } else if after {
            let end_byte = match self.granularity {
                Granularity::Char => head.byte,
                Granularity::Word => word_bounds(&h_entry.text, head.byte).end,
                Granularity::Block => h_entry.text.len(),
            };
            Some((a_ix, a_start.byte, h_ix, end_byte))
        } else {
            Some((a_ix, a_start.byte, a_ix, a_end.byte))
        }
    }

    fn hit_or_nearest(&self, pos: Point<Pixels>) -> Option<Pos> {
        if let Some(entry) = self
            .entries
            .iter()
            .find(|e| e.layout.bounds().contains(&pos))
        {
            return Some(Pos {
                id: entry.id,
                byte: byte_at(&entry.layout, &entry.text, pos),
            });
        }
        let mut best: Option<((f32, f32), &Entry, usize)> = None;
        for entry in &self.entries {
            let b = entry.layout.bounds();
            let top = f32::from(b.origin.y);
            let bottom = f32::from(b.origin.y + b.size.height);
            let left = f32::from(b.origin.x);
            let right = f32::from(b.origin.x + b.size.width);
            let x = f32::from(pos.x);
            let y = f32::from(pos.y);

            let dy = if y < top {
                top - y
            } else if y > bottom {
                y - bottom
            } else {
                0.0
            };
            let dx = if x < left {
                left - x
            } else if x > right {
                x - right
            } else {
                0.0
            };
            let byte = if y < top {
                0
            } else if y > bottom {
                entry.text.len()
            } else {
                byte_at(&entry.layout, &entry.text, pos)
            };
            let key = (dy, dx);
            if best.is_none_or(|(d, _, _)| key < d) {
                best = Some((key, entry, byte));
            }
        }
        best.map(|(_, entry, byte)| Pos {
            id: entry.id,
            byte,
        })
    }
}

/// Whether two block IDs belong to the same markdown table row (joined with tabs when copied).
fn same_table_row(a: TextId, b: TextId) -> bool {
    match (a.0, b.0) {
        ("th", "th") => a.1 / 64 == b.1 / 64,
        ("td", "td") => a.1 / 32 == b.1 / 32,
        _ => false,
    }
}

/// Auto-scroll delta (in pixels, positive = scroll up, negative = scroll down) when dragging a
/// selection near or outside the top/bottom edges of the conversation viewport.
pub(crate) fn edge_scroll_delta(pos: Point<Pixels>, viewport: Bounds<Pixels>) -> f32 {
    let top = f32::from(viewport.origin.y);
    let bottom = f32::from(viewport.origin.y + viewport.size.height);
    let y = f32::from(pos.y);
    let zone = 28.0;
    if y < top + zone {
        let depth = (top + zone - y).clamp(0.0, 140.0);
        (4.0 + depth * 0.22).min(28.0)
    } else if y > bottom - zone {
        let depth = (y - (bottom - zone)).clamp(0.0, 140.0);
        -(4.0 + depth * 0.22).min(28.0)
    } else {
        0.0
    }
}

/// Converts a window coordinate into a valid UTF-8 byte boundary in `text`.
fn byte_at(layout: &TextLayout, text: &str, pos: Point<Pixels>) -> usize {
    let raw = match layout.index_for_position(pos) {
        Ok(i) | Err(i) => i,
    };
    let mut i = raw.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// The word surrounding `byte` (alphanumeric / `_` / `-` run, or the single character otherwise).
fn word_bounds(text: &str, byte: usize) -> Range<usize> {
    if text.is_empty() {
        return 0..0;
    }
    let mut at = byte.min(text.len().saturating_sub(1));
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    let ch = text[at..].chars().next().unwrap_or(' ');
    if !is_word(ch) {
        return at..at + ch.len_utf8();
    }
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(at, |(i, _)| i);
    let end = text[at..]
        .char_indices()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(at + ch.len_utf8(), |(i, c)| at + i + c.len_utf8());
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn word_bounds_finds_whole_words_and_identifiers() {
        let s = "hello foo_bar-baz world";
        assert_eq!(&s[word_bounds(s, 1)], "hello");
        assert_eq!(&s[word_bounds(s, 8)], "foo_bar-baz");
        assert_eq!(&s[word_bounds(s, 5)], " ");
        assert_eq!(&s[word_bounds(s, 20)], "world");
    }

    #[test]
    fn edge_scroll_accelerates_near_and_past_viewport_edges() {
        let vp = Bounds::new(point(px(0.0), px(100.0)), size(px(800.0), px(500.0)));
        assert_eq!(edge_scroll_delta(point(px(200.0), px(350.0)), vp), 0.0);
        assert!(edge_scroll_delta(point(px(200.0), px(110.0)), vp) > 0.0);
        assert!(
            edge_scroll_delta(point(px(200.0), px(60.0)), vp)
                > edge_scroll_delta(point(px(200.0), px(110.0)), vp)
        );
        assert!(edge_scroll_delta(point(px(200.0), px(590.0)), vp) < 0.0);
        assert!(
            edge_scroll_delta(point(px(200.0), px(650.0)), vp)
                < edge_scroll_delta(point(px(200.0), px(590.0)), vp)
        );
    }

    #[test]
    fn a_plain_click_leaves_nothing_to_clear() {
        let mut sel = ChatSelection::default();
        sel.register(("prose", 1), "first block".into(), TextLayout::default());
        sel.end_frame();
        let at = |byte| {
            Some(Pos {
                id: ("prose", 1),
                byte,
            })
        };
        (sel.anchor_start, sel.anchor_end, sel.head) = (at(3), at(3), at(3));
        assert!(!sel.clear(), "Esc after a click goes on to stop the turn");
        assert_eq!(sel.head, None);

        (sel.anchor_start, sel.anchor_end, sel.head) = (at(3), at(3), at(7));
        assert!(sel.clear(), "Esc with text selected only lets go of it");
        assert!(!sel.clear());
    }

    #[test]
    fn multi_block_selection_survives_render_pass_with_double_buffering() {
        let mut sel = ChatSelection::default();
        sel.begin_frame();
        sel.register(("prose", 1), "first block".into(), TextLayout::default());
        sel.register(("prose", 2), "second block".into(), TextLayout::default());
        sel.end_frame();

        sel.anchor_start = Some(Pos {
            id: ("prose", 1),
            byte: 6,
        });
        sel.anchor_end = sel.anchor_start;
        sel.head = Some(Pos {
            id: ("prose", 2),
            byte: 6,
        });

        // Simulate next frame starting: range_for must STILL work for both blocks!
        sel.begin_frame();
        assert_eq!(sel.range_for(("prose", 1)), Some(6..11));
        assert_eq!(sel.range_for(("prose", 2)), Some(0..6));
        sel.register(("prose", 1), "first block".into(), TextLayout::default());
        sel.register(("prose", 2), "second block".into(), TextLayout::default());
        sel.end_frame();

        assert_eq!(sel.selected_text().as_deref(), Some("block\nsecond"));
    }
}
