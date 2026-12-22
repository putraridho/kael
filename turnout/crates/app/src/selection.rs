//! Mouse text selection across the conversation: drag within or across blocks (user prompts,
//! prose, links, tables, reasoning, step outputs, error boxes, code blocks), double-click + drag
//! by word, triple-click + drag by block, Shift-click to extend, auto-scroll at viewport edges,
//! and copy with Cmd/Ctrl-C or right-click.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Point, TextLayout, Window,
};

use crate::motion::TextId;
use crate::transcript::Key;
use turnout_core::infrastructure::history::Sought;

/// One selectable piece of text, in visual order in its part.
struct Entry {
    id: TextId,
    text: String,
    layout: TextLayout,
    placed: Placed,
}

impl Entry {
    /// Its layout, once it has a place on screen. A text that was registered but never drawn
    /// has none, and asking [`TextLayout`] where it is would panic.
    fn layout(&self) -> Option<&TextLayout> {
        self.placed.0.get().then_some(&self.layout)
    }
}

/// Whether a registered text was given its place on screen: only then can it be asked where its
/// letters are.
#[derive(Clone, Default)]
pub(crate) struct Placed(Rc<Cell<bool>>);

impl Placed {
    /// `text`, which notes here that it was placed.
    pub(crate) fn note(self, text: impl IntoElement) -> Noted {
        Noted {
            text: text.into_any_element(),
            placed: self,
        }
    }
}

/// A text that notes when it is placed; in all else the text itself.
pub(crate) struct Noted {
    text: AnyElement,
    placed: Placed,
}

impl Element for Noted {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.text.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.text.prepaint(window, cx);
        self.placed.0.set(true);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.text.paint(window, cx);
    }
}

/// The texts of one part of a turn.
struct Part {
    key: Key,
    texts: Vec<Entry>,
}

/// A text by its place in the chat: the part it is in and which one it is there. Texts compare
/// as they follow each other, on screen or not.
type At = (Key, usize);

/// One endpoint of a selection: a place in a text, and what is around it there, so it can be
/// told after the text left the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pos {
    at: At,
    id: TextId,
    byte: usize,
    /// The word there.
    word: Range<usize>,
    /// How long the text is.
    len: usize,
}

impl Pos {
    fn new(at: At, entry: &Entry, byte: usize) -> Self {
        Self {
            at,
            id: entry.id,
            byte,
            word: word_bounds(&entry.text, byte),
            len: entry.text.len(),
        }
    }

    fn with(&self, byte: usize) -> Self {
        Self {
            byte,
            ..self.clone()
        }
    }

    fn order(&self) -> (At, usize) {
        (self.at, self.byte)
    }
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
    /// The parts on screen in the last completed frame, top to bottom.
    parts: Vec<Part>,
    /// The parts built since, in any order.
    pending: Vec<Part>,
    /// Initial anchor span (equal start/end for Char, word bounds for Word, full block for Block).
    anchor_start: Option<Pos>,
    anchor_end: Option<Pos>,
    head: Option<Pos>,
    granularity: Granularity,
    dragging: bool,
    /// True once the pointer moved to a different position during the current drag.
    dragged: bool,
}

/// The selected text on its way to the clipboard, put together part by part, whatever is selected
/// meanwhile.
pub(crate) struct Copied {
    start: Pos,
    end: Pos,
    out: String,
    prev: Option<TextId>,
}

impl Copied {
    /// The parts it starts and ends in.
    pub(crate) fn keys(&self) -> (Key, Key) {
        (self.start.at.0, self.end.at.0)
    }

    /// Adds the selected ones of the `texts` of part `key`, which follows the ones before. Texts
    /// on the same horizontal row (such as table cells) are joined with tabs; stacked ones with
    /// line ends.
    pub(crate) fn add(&mut self, key: Key, texts: Vec<(TextId, String)>) {
        for (nth, (id, text)) in texts.into_iter().enumerate() {
            let range = selected((key, nth), text.len(), &self.start, &self.end);
            let Some(slice) = range.and_then(|r| text.get(r)) else {
                continue;
            };
            if let Some(prev) = self.prev {
                let row = same_table_row(prev, id);
                self.out.push(if row { '\t' } else { '\n' });
            }
            self.out.push_str(slice);
            self.prev = Some(id);
        }
    }

    /// All of it.
    pub(crate) fn text(self) -> Option<String> {
        (!self.out.is_empty()).then_some(self.out)
    }
}

impl ChatSelection {
    /// Starts collecting the texts of a new frame.
    pub(crate) fn begin_frame(&mut self) {
        self.pending.clear();
    }

    /// What is registered from here on is in part `key`.
    pub(crate) fn begin_part(&mut self, key: Key) {
        self.pending.push(Part {
            key,
            texts: Vec::new(),
        });
    }

    /// The part whose texts are being registered.
    pub(crate) fn part_now(&self) -> Option<Key> {
        self.pending.last().map(|p| p.key)
    }

    /// How far down the window the first of `words` stands in the text of the part begun last
    /// that holds most of them, once that part has a place.
    pub(crate) fn first_of(&self, words: &Sought) -> Option<Pixels> {
        let texts = &self.pending.last()?.texts;
        let held = |e: &&Entry| words.held([e.text.as_str()]);
        let most = texts.iter().map(|e| held(&e)).max().filter(|(held, _)| *held > 0)?;
        let entry = texts.iter().find(|e| held(e) == most)?;
        let layout = entry.layout()?;
        let at = words.marks(&entry.text).first()?.start;
        let top = layout.position_for_index(at).map(|p| p.y);
        Some(top.unwrap_or(layout.bounds().top()))
    }

    /// Takes back the part begun last, which isn't shown: its texts, in order.
    pub(crate) fn take_part(&mut self) -> Vec<(TextId, String)> {
        let part = self.pending.pop();
        let texts = part.map(|p| p.texts).unwrap_or_default();
        texts.into_iter().map(|e| (e.id, e.text)).collect()
    }

    /// Registers one selectable text of the part begun last, in visual order. The text is drawn
    /// through what this returns: until it was, nothing under the pointer is looked for in it.
    #[must_use = "a text drawn without it can't be selected"]
    pub(crate) fn register(&mut self, id: TextId, text: String, layout: TextLayout) -> Placed {
        let placed = Placed::default();
        if let Some(part) = self.pending.last_mut() {
            part.texts.push(Entry {
                id,
                text,
                layout,
                placed: placed.clone(),
            });
        }
        placed
    }

    /// The frame shows the parts `shown`, of those begun.
    pub(crate) fn end_frame(&mut self, shown: &[Key]) {
        self.parts.clear();
        self.parts.append(&mut self.pending);
        self.parts.retain(|p| shown.contains(&p.key));
        self.parts.sort_by_key(|p| p.key);
        self.parts.dedup_by_key(|p| p.key);
        // A text may have another place in its part now (a step over it was opened).
        for pos in [&mut self.anchor_start, &mut self.anchor_end, &mut self.head] {
            let Some(pos) = pos else { continue };
            let part = self.parts.iter().find(|p| p.key == pos.at.0);
            if let Some(nth) = part.and_then(|p| p.texts.iter().position(|e| e.id == pos.id)) {
                pos.at.1 = nth;
            }
        }
    }

    /// The texts on screen, top to bottom.
    fn entries(&self) -> impl Iterator<Item = (At, &Entry)> {
        self.parts.iter().flat_map(|part| {
            let texts = part.texts.iter().enumerate();
            texts.map(|(nth, entry)| ((part.key, nth), entry))
        })
    }

    /// Whether a drag-selection is currently in progress.
    pub(crate) fn dragging(&self) -> bool {
        self.dragging
    }

    /// Whether a non-empty text range is currently selected.
    pub(crate) fn has_selection(&self) -> bool {
        self.ends().is_some_and(|(start, end)| start.order() != end.order())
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
        let (granularity, start, end) = if click_count >= 3 {
            (Granularity::Block, 0, target.len)
        } else if click_count == 2 {
            (Granularity::Word, target.word.start, target.word.end)
        } else {
            (Granularity::Char, target.byte, target.byte)
        };
        self.granularity = granularity;
        self.anchor_start = Some(target.with(start));
        self.anchor_end = Some(target.with(end));
        self.head.clone_from(&self.anchor_end);
        self.dragging = true;
        true
    }

    /// Extends an active drag selection to `pos`, snapping by character, word, or block.
    pub(crate) fn mouse_move(&mut self, pos: Point<Pixels>) -> bool {
        if !self.dragging {
            return false;
        }
        let Some(target) = self.hit_or_nearest(pos) else {
            return false;
        };
        let spot = Some((target.id, target.byte));
        let of = |pos: &Option<Pos>| pos.as_ref().map(|p| (p.id, p.byte));
        if of(&self.head) == spot {
            return false;
        }
        if of(&self.anchor_start) != spot || of(&self.anchor_end) != spot {
            self.dragged = true;
        }
        self.head = Some(target);
        true
    }

    /// Ends an active drag without clearing the highlighted text.
    pub(crate) fn mouse_up(&mut self) {
        self.dragging = false;
    }

    /// The selected bytes of `text`, which is about to be registered. It may be another text
    /// than when it was selected (one still coming in), so they are whole letters of this one.
    pub(crate) fn range_for(&self, text: &str) -> Option<Range<usize>> {
        let part = self.pending.last()?;
        let (start, end) = self.ends()?;
        let range = selected((part.key, part.texts.len()), text.len(), &start, &end)?;
        let range = letter(text, range.start)..letter(text, range.end);
        (!range.is_empty()).then_some(range)
    }

    /// The start of a copy of what is selected now; `None` when nothing is.
    pub(crate) fn copied(&self) -> Option<Copied> {
        let (start, end) = self.ends()?;
        (start.order() != end.order()).then(|| Copied {
            start,
            end,
            out: String::new(),
            prev: None,
        })
    }

    /// The texts of part `key`, when it is on screen.
    pub(crate) fn shown_texts(&self, key: Key) -> Option<Vec<(TextId, String)>> {
        let part = self.parts.iter().find(|p| p.key == key)?;
        Some(part.texts.iter().map(|e| (e.id, e.text.clone())).collect())
    }

    /// Whether a part of turn `turn` is on screen.
    pub(crate) fn shows_turn(&self, turn: usize) -> bool {
        self.parts.iter().any(|p| p.key.turn == turn)
    }

    /// Where the selection starts and ends, in the order of the chat, with the head's snapping to
    /// words or blocks.
    fn ends(&self) -> Option<(Pos, Pos)> {
        let (from, to, head) = (
            self.anchor_start.as_ref()?,
            self.anchor_end.as_ref()?,
            self.head.as_ref()?,
        );
        Some(if head.order() < from.order() {
            let byte = match self.granularity {
                Granularity::Char => head.byte,
                Granularity::Word => head.word.start,
                Granularity::Block => 0,
            };
            (head.with(byte), to.clone())
        } else if head.order() > to.order() {
            let byte = match self.granularity {
                Granularity::Char => head.byte,
                Granularity::Word => head.word.end,
                Granularity::Block => head.len,
            };
            (from.clone(), head.with(byte))
        } else {
            (from.clone(), to.clone())
        })
    }

    /// The place in a text at `pos`, or in the one nearest to it. Only texts that have a place
    /// on screen are looked at.
    fn hit_or_nearest(&self, pos: Point<Pixels>) -> Option<Pos> {
        let mut best: Option<((f32, f32), At, &Entry, usize)> = None;
        let placed = self.entries().filter_map(|(at, e)| Some((at, e, e.layout()?)));
        for (at, entry, layout) in placed {
            let b = layout.bounds();
            if b.contains(&pos) {
                return Some(Pos::new(at, entry, byte_at(layout, &entry.text, pos)));
            }
            let away = |at: Pixels, from: Pixels, to: Pixels| {
                f32::from((from - at).max(at - to)).max(0.0)
            };
            let dy = away(pos.y, b.top(), b.bottom());
            let dx = away(pos.x, b.left(), b.right());
            if best.is_some_and(|(d, ..)| (dy, dx) >= d) {
                continue;
            }
            let byte = if pos.y < b.top() {
                0
            } else if pos.y > b.bottom() {
                entry.text.len()
            } else {
                byte_at(layout, &entry.text, pos)
            };
            best = Some(((dy, dx), at, entry, byte));
        }
        best.map(|(_, at, entry, byte)| Pos::new(at, entry, byte))
    }
}

/// The bytes of the text at `at`, `len` long, that are between `start` and `end`.
fn selected(at: At, len: usize, start: &Pos, end: &Pos) -> Option<Range<usize>> {
    if at < start.at || at > end.at {
        return None;
    }
    let from = if at == start.at { start.byte.min(len) } else { 0 };
    let to = if at == end.at { end.byte.min(len) } else { len };
    (from < to).then_some(from..to)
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
    letter(text, raw)
}

/// `byte`, or the start of the letter it is inside of, or the end of `text`.
fn letter(text: &str, byte: usize) -> usize {
    let mut i = byte.min(text.len());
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
    let at = letter(text, byte.min(text.len().saturating_sub(1)));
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

    const TEXTS: [(usize, &str); 5] = [
        (1, "first block"),
        (2, "second block"),
        (3, "third"),
        (4, "fourth one"),
        (5, "fifth"),
    ];

    /// Two texts in part 0, two in part 1, one in the next turn.
    fn key_of(id: usize) -> Key {
        Key {
            turn: 7 + id / 5,
            part: usize::from(id > 2 && id < 5),
        }
    }

    /// Draws the texts `ids`, the last part first, as a scroll up lays them out.
    fn draw(sel: &mut ChatSelection, ids: &[usize]) {
        let mut keys: Vec<Key> = ids.iter().map(|id| key_of(*id)).collect();
        keys.dedup();
        sel.begin_frame();
        for key in keys.iter().rev() {
            sel.begin_part(*key);
            for (id, text) in TEXTS.iter().filter(|(id, _)| ids.contains(id) && key_of(*id) == *key) {
                let _ = sel.register(("prose", *id), (*text).into(), TextLayout::default());
            }
        }
        sel.end_frame(&keys);
    }

    fn pos(sel: &ChatSelection, id: usize, byte: usize) -> Option<Pos> {
        let mut entries = sel.entries();
        let (at, entry) = entries.find(|(_, e)| e.id.1 == id)?;
        Some(Pos::new(at, entry, byte))
    }

    fn select(sel: &mut ChatSelection, from: (usize, usize), to: (usize, usize)) {
        sel.anchor_start = pos(sel, from.0, from.1);
        sel.anchor_end.clone_from(&sel.anchor_start);
        sel.head = pos(sel, to.0, to.1);
    }

    fn copied(sel: &ChatSelection) -> Option<String> {
        let part = |ids: &[usize]| {
            let texts = TEXTS.iter().filter(|(id, _)| ids.contains(id));
            let texts = texts.map(|(id, text)| (("prose", *id), (*text).to_owned()));
            (key_of(ids[0]), texts.collect())
        };
        let mut copied = sel.copied()?;
        for (key, texts) in [part(&[1, 2]), part(&[3, 4]), part(&[5])] {
            copied.add(key, texts);
        }
        copied.text()
    }

    #[test]
    fn a_plain_click_leaves_nothing_to_clear() {
        let mut sel = ChatSelection::default();
        draw(&mut sel, &[1]);
        select(&mut sel, (1, 3), (1, 3));
        assert!(!sel.clear(), "Esc after a click goes on to stop the turn");
        assert_eq!(sel.head, None);
        select(&mut sel, (1, 3), (1, 7));
        assert!(sel.clear(), "Esc with text selected only lets go of it");
        assert!(!sel.clear());
    }

    #[test]
    fn a_selection_is_drawn_while_the_next_frame_is_built() {
        let mut sel = ChatSelection::default();
        draw(&mut sel, &[1, 2, 3]);
        select(&mut sel, (1, 6), (2, 6));
        sel.begin_frame();
        sel.begin_part(key_of(1));
        assert_eq!(sel.range_for("first block"), Some(6..11));
        let _ = sel.register(("prose", 1), "first block".into(), TextLayout::default());
        assert_eq!(sel.range_for("second block"), Some(0..6));
        let _ = sel.register(("prose", 2), "second block".into(), TextLayout::default());
        sel.begin_part(key_of(3));
        assert_eq!(sel.range_for("third"), None);
        sel.end_frame(&[key_of(1)]);
        assert_eq!(copied(&sel).as_deref(), Some("block\nsecond"));
    }

    #[test]
    fn a_selection_whose_ends_left_the_screen_is_still_whole() {
        let mut sel = ChatSelection::default();
        draw(&mut sel, &[1, 2]);
        select(&mut sel, (1, 6), (2, 6));
        // Dragged on over the edge: the start is out of view, then the end is too.
        draw(&mut sel, &[3, 4, 5]);
        sel.head = pos(&sel, 5, 3);
        assert_eq!(copied(&sel).as_deref(), Some("block\nsecond block\nthird\nfourth one\nfif"));
        draw(&mut sel, &[3, 4]);
        assert!(sel.has_selection());
        assert_eq!(sel.copied().map(|c| c.keys()), Some((key_of(1), key_of(5))));
        sel.begin_frame();
        sel.begin_part(key_of(3));
        assert_eq!(sel.range_for("third"), Some(0..5), "what is between is marked");
    }

    #[test]
    fn words_snap_at_an_end_out_of_view_and_backwards() {
        let mut sel = ChatSelection::default();
        draw(&mut sel, &[3, 4, 5]);
        sel.granularity = Granularity::Word;
        select(&mut sel, (5, 0), (5, 5));
        sel.anchor_end.clone_from(&sel.head);
        sel.head = pos(&sel, 4, 8);
        draw(&mut sel, &[1]);
        assert_eq!(copied(&sel).as_deref(), Some("one\nfifth"));
    }

    #[test]
    fn a_text_that_was_never_drawn_is_passed_over() {
        let mut sel = ChatSelection::default();
        draw(&mut sel, &[1, 2, 3]);
        let at = point(px(10.0), px(10.0));
        assert!(!sel.mouse_down(at, 1, false), "nothing there to select");
        sel.dragging = true;
        assert!(!sel.mouse_move(at));
    }

    #[test]
    fn a_text_that_changed_under_a_selection_is_marked_in_whole_letters() {
        let mut sel = ChatSelection::default();
        draw(&mut sel, &[1]);
        select(&mut sel, (1, 1), (1, 4));
        sel.begin_frame();
        sel.begin_part(key_of(1));
        assert_eq!(sel.range_for("\u{e9}\u{e9}\u{e9}"), Some(0..4));
        assert_eq!(sel.range_for("\u{1f600}"), Some(0..4));
        assert_eq!(sel.range_for(""), None);
    }
}
