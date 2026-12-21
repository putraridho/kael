//! The multi-line text area (Chat's composer): it wraps its lines and grows with its text up to
//! a most rows, then scrolls. Up and Down move by the rows on screen, Shift-Enter starts a new
//! line, Enter submits; the clipboard and input methods work as in the one-line field.
//! The text and its edits live in [`Lines`]; the rows on screen in [`Rows`]; this is the view
//! and the platform glue. The caller sets the text size and line height on a parent, draws the
//! box around it and listens for [`FieldEvent`]s.

use std::ops::Range;

use gpui::px;
use gpui::{
    div, point, prelude::*, relative, App, AvailableSpace, Bounds, ClipboardItem, ContentMask,
    Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, GlobalElementId, Hsla, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, PaintQuad, Pixels, Point, ScrollEvent, SharedString, Size,
    Style, TextRun, UTF16Selection, Window, WrappedLine,
};

use super::ink::{Ink, Mode};
use super::lines::{Lines, Rows};
use super::{paint, FieldEvent};

#[allow(clippy::disallowed_types, missing_docs)]
mod keys {
    use gpui::actions;

    actions!(
        turnout_area,
        [
            Backspace,
            Delete,
            Left,
            Right,
            Up,
            Down,
            SelectLeft,
            SelectRight,
            SelectUp,
            SelectDown,
            SelectAll,
            Home,
            End,
            SelectHome,
            SelectEnd,
            Top,
            Bottom,
            Paste,
            Cut,
            Copy,
            Newline,
            Submit,
            Escape
        ]
    );
}
use keys::*;

/// The key context of a text area.
pub const CONTEXT: &str = "TurnoutArea";

/// Binds the text area's keys (⌘ on macOS, Ctrl elsewhere). [`super::bind_keys`] calls it.
pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("shift-backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new(crate::secondary!("a"), SelectAll, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("shift-home", SelectHome, c),
        KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new(crate::secondary!("home"), Top, c),
        KeyBinding::new(crate::secondary!("end"), Bottom, c),
        KeyBinding::new(crate::secondary!("up"), Top, c),
        KeyBinding::new(crate::secondary!("down"), Bottom, c),
        KeyBinding::new(crate::secondary!("v"), Paste, c),
        KeyBinding::new(crate::secondary!("x"), Cut, c),
        KeyBinding::new(crate::secondary!("c"), Copy, c),
        KeyBinding::new("shift-enter", Newline, c),
        KeyBinding::new("alt-enter", Newline, c),
        KeyBinding::new("enter", Submit, c),
        KeyBinding::new("escape", Escape, c),
    ]);
}

/// How tall a text area may be: at least `min`, at most `max_rows` rows, then it scrolls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Height {
    /// The least height, empty or not.
    pub min: Pixels,
    /// The most rows it grows to.
    pub max_rows: usize,
}

impl Default for Height {
    fn default() -> Self {
        Self {
            min: px(0.0),
            max_rows: 8,
        }
    }
}

impl Height {
    /// The height for `rows` rows of `line_height`.
    pub fn for_rows(self, rows: usize, line_height: Pixels) -> Pixels {
        (line_height * rows.clamp(1, self.max_rows.max(1)) as f32).max(self.min)
    }
}

/// A multi-line text area.
pub struct TextArea {
    focus: FocusHandle,
    lines: Lines,
    /// The text as shaped, shared with each frame without copying.
    shown: SharedString,
    placeholder: SharedString,
    mode: Option<Mode>,
    height: Height,
    disabled: bool,
    layout: Option<Layout>,
    scroll: Pixels,
    reveal: bool,
    goal_x: Option<Pixels>,
    selecting: bool,
    /// Stretches of the text drawn as inline code (mentions inserted from a menu).
    marks: Vec<Range<usize>>,
    /// Faint words after the text's end (the argument a command takes).
    ghost: Option<SharedString>,
}

impl EventEmitter<FieldEvent> for TextArea {}

impl Focusable for TextArea {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextArea {
    /// An empty area showing `placeholder`, in `mode` (else the window's).
    pub fn new(
        placeholder: impl Into<SharedString>,
        mode: Option<Mode>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            lines: Lines::default(),
            shown: SharedString::default(),
            placeholder: placeholder.into(),
            mode,
            height: Height::default(),
            disabled: false,
            layout: None,
            scroll: px(0.0),
            reveal: false,
            goal_x: None,
            selecting: false,
            marks: Vec::new(),
            ghost: None,
        }
    }

    /// The text.
    pub fn text(&self) -> &str {
        self.lines.text()
    }

    /// Takes the text out and empties the area (a message sent).
    pub fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) -> String {
        let text = self.lines.take();
        self.changed(window, cx);
        text
    }

    /// Replaces the text, the caret at its end (a command picked from a key).
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.lines.set(text);
        self.shown = SharedString::from(self.lines.text().to_owned());
        self.goal_x = None;
        self.reveal = true;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    /// The text shown while it is empty.
    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.into();
        if placeholder != self.placeholder {
            self.placeholder = placeholder;
            cx.notify();
        }
    }

    /// How tall it may grow.
    pub fn set_height(&mut self, height: Height, cx: &mut Context<Self>) {
        if height != self.height {
            self.height = height;
            cx.notify();
        }
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = SharedString::from(self.lines.text().to_owned());
        self.goal_x = None;
        self.reveal = true;
        window.notify_text_input_changed(&self.focus);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal = true;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Lines) -> bool,
    ) {
        if !self.disabled && edit(&mut self.lines) {
            self.changed(window, cx);
        }
    }

    fn step(&mut self, window: &mut Window, cx: &mut Context<Self>, step: impl FnOnce(&mut Lines)) {
        step(&mut self.lines);
        self.goal_x = None;
        self.moved(window, cx);
    }

    /// Up or Down a row on screen, keeping to the column it started in; past the first or
    /// last row, to the text's start or end.
    fn vertical(&mut self, down: bool, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let caret = match (select, self.lines.selected()) {
            (false, s) if !s.is_empty() => {
                if down {
                    s.end
                } else {
                    s.start
                }
            }
            _ => self.lines.caret(),
        };
        let (target, x) = match &self.layout {
            Some(layout) => {
                let row = layout.rows.row_of(caret);
                let x = self.goal_x.unwrap_or_else(|| layout.x_of(caret));
                let target = match (down, row) {
                    (false, 0) => 0,
                    (false, row) => layout.offset_in_row(row - 1, x, self.lines.text()),
                    (true, row) if row + 1 >= layout.rows.len() => self.lines.text().len(),
                    (true, row) => layout.offset_in_row(row + 1, x, self.lines.text()),
                };
                (target, Some(x))
            }
            None if down => (self.lines.line_end(caret), None),
            None => (self.lines.line_start(caret), None),
        };
        if select {
            self.lines.select_to(target);
        } else {
            self.lines.move_to(target);
        }
        self.goal_x = x;
        self.moved(window, cx);
    }

    /// Home or End: the start or end of the row on screen.
    fn row_end(&self, end: bool) -> usize {
        let caret = self.lines.caret();
        match &self.layout {
            Some(layout) => {
                let index = layout.rows.row_of(caret);
                match layout.rows.row(index) {
                    Some(row) if end => layout.rows.keep_on(index, row.end, self.lines.text()),
                    Some(row) => row.start,
                    None => 0,
                }
            }
            None if end => self.lines.line_end(caret),
            None => self.lines.line_start(caret),
        }
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        self.layout
            .as_ref()
            .map_or(0, |layout| layout.offset_at(position, self.lines.text()))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        self.selecting = true;
        window.focus(&self.focus, cx);
        let at = self.index_at(event.position);
        self.step(window, cx, |l| {
            if event.modifiers.shift {
                l.select_to(at)
            } else if event.click_count >= 2 {
                l.move_to(word_start(l.text(), at));
                l.select_to(word_end(l.text(), at));
            } else {
                l.move_to(at)
            }
        });
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            let at = self.index_at(event.position);
            self.step(window, cx, |l| l.select_to(at));
        }
    }

    fn scroll_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(layout) = &self.layout else { return };
        let most = layout.most_scroll();
        if most <= px(0.0) {
            return;
        }
        let delta = event.delta.pixel_delta(layout.line_height).y;
        self.scroll = (self.scroll - delta).clamp(px(0.0), most);
        cx.stop_propagation();
        cx.notify();
    }

    fn copy_selection(&self, cx: &mut App) -> bool {
        let selected = self.lines.selection_text();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
        }
        !selected.is_empty()
    }
}

/// Where the word around `offset` starts (letters, digits and `_`).
fn word_start(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())]
        .char_indices()
        .rev()
        .find(|(_, c)| !is_word(*c))
        .map_or(0, |(i, c)| i + c.len_utf8())
}

/// Where the word around `offset` ends.
fn word_end(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    text[offset..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(text.len(), |(i, _)| offset + i)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl EntityInputHandler for TextArea {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.lines.range_from_utf16(&range);
        actual.replace(self.lines.range_to_utf16(&range));
        Some(self.lines.text()[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.lines.range_to_utf16(&self.lines.selected()),
            reversed: self.lines.reversed(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step(window, cx, |l| l.select_utf16(&range));
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.lines.text().encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.lines
            .marked()
            .map(|range| self.lines.range_to_utf16(&range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.lines.unmark();
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|r| self.lines.range_from_utf16(&r));
        self.edit(window, cx, |l| {
            l.replace(range, new);
            true
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|r| self.lines.range_from_utf16(&r));
        self.edit(window, cx, |l| {
            l.replace_and_mark(range, new, selected);
            true
        });
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        if !layout.placeholder && layout.text != self.shown {
            return None;
        }
        let range = if layout.placeholder {
            0..0
        } else {
            self.lines.range_from_utf16(&range)
        };
        let (row, span) = layout.rows.spans(range).next()?;
        let start = layout.point_of(span.start);
        let end_x = layout.point_of(span.end).x;
        let top = layout.row_top(row);
        Some(Bounds::from_corners(
            point(start.x, top),
            point(end_x.max(start.x), top + layout.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        if layout.placeholder || layout.text != self.shown || !layout.bounds.contains(&at) {
            return None;
        }
        Some(self.lines.to_utf16(layout.offset_at(at, self.lines.text())))
    }
}

impl Render for TextArea {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area = div()
            .id("turnout-area")
            .key_context(CONTEXT)
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .cursor(if self.disabled {
                CursorStyle::Arrow
            } else {
                CursorStyle::IBeam
            });
        let area = if self.disabled {
            area
        } else {
            area.track_focus(&self.focus)
        };
        area.on_action(cx.listener(|a, _: &Backspace, w, cx| a.edit(w, cx, Lines::backspace)))
            .on_action(cx.listener(|a, _: &Delete, w, cx| a.edit(w, cx, Lines::delete)))
            .on_action(cx.listener(|a, _: &Left, w, cx| a.step(w, cx, Lines::left)))
            .on_action(cx.listener(|a, _: &Right, w, cx| a.step(w, cx, Lines::right)))
            .on_action(cx.listener(|a, _: &Up, w, cx| a.vertical(false, false, w, cx)))
            .on_action(cx.listener(|a, _: &Down, w, cx| a.vertical(true, false, w, cx)))
            .on_action(cx.listener(|a, _: &SelectUp, w, cx| a.vertical(false, true, w, cx)))
            .on_action(cx.listener(|a, _: &SelectDown, w, cx| a.vertical(true, true, w, cx)))
            .on_action(cx.listener(|a, _: &SelectLeft, w, cx| {
                a.step(w, cx, |l| l.select_to(l.previous(l.caret())))
            }))
            .on_action(cx.listener(|a, _: &SelectRight, w, cx| {
                a.step(w, cx, |l| l.select_to(l.next(l.caret())))
            }))
            .on_action(cx.listener(|a, _: &SelectAll, w, cx| a.step(w, cx, Lines::select_all)))
            .on_action(cx.listener(|a, _: &Home, w, cx| {
                let to = a.row_end(false);
                a.step(w, cx, |l| l.move_to(to));
            }))
            .on_action(cx.listener(|a, _: &End, w, cx| {
                let to = a.row_end(true);
                a.step(w, cx, |l| l.move_to(to));
            }))
            .on_action(cx.listener(|a, _: &SelectHome, w, cx| {
                let to = a.row_end(false);
                a.step(w, cx, |l| l.select_to(to));
            }))
            .on_action(cx.listener(|a, _: &SelectEnd, w, cx| {
                let to = a.row_end(true);
                a.step(w, cx, |l| l.select_to(to));
            }))
            .on_action(cx.listener(|a, _: &Top, w, cx| a.step(w, cx, |l| l.move_to(0))))
            .on_action(
                cx.listener(|a, _: &Bottom, w, cx| a.step(w, cx, |l| l.move_to(l.text().len()))),
            )
            .on_action(cx.listener(|a, _: &Copy, _, cx| {
                a.copy_selection(cx);
            }))
            .on_action(cx.listener(|a, _: &Cut, w, cx| {
                if a.copy_selection(cx) {
                    a.edit(w, cx, |l| {
                        l.replace(None, "");
                        true
                    });
                }
            }))
            .on_action(cx.listener(|a, _: &Paste, w, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    a.edit(w, cx, |l| {
                        l.replace(None, &text);
                        true
                    });
                }
            }))
            .on_action(cx.listener(|a, _: &Newline, w, cx| {
                a.edit(w, cx, |l| {
                    l.newline();
                    true
                })
            }))
            .on_action(cx.listener(|_, _: &Submit, _, cx| cx.emit(FieldEvent::Submit)))
            .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(FieldEvent::Escape)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|a, _, _, _| a.selecting = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|a, _, _, _| a.selecting = false),
            )
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_scroll(cx.listener(Self::scroll_wheel))
            .child(Body { area: cx.entity() })
    }
}

/// The rows on screen as last painted: where each is, so the caret, the mouse and the input
/// method can find offsets and points.
struct Layout {
    text: SharedString,
    /// It shows the placeholder: every offset is 0.
    placeholder: bool,
    lines: Vec<WrappedLine>,
    /// Where each line starts in the text.
    starts: Vec<usize>,
    rows: Rows,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
    scroll: Pixels,
}

impl Layout {
    /// The text's rows, wrapped at `width`.
    fn shape(
        text: &SharedString,
        runs: &[TextRun],
        font_size: Pixels,
        width: Option<Pixels>,
        window: &Window,
    ) -> (Vec<WrappedLine>, Vec<usize>, Rows) {
        let lines: Vec<WrappedLine> = window
            .text_system()
            .shape_text(text.clone(), font_size, runs, width, None)
            .map(|lines| lines.into_vec())
            .unwrap_or_default();
        let mut rows = Rows::new();
        let mut starts = Vec::with_capacity(lines.len());
        let mut start = 0;
        for line in &lines {
            let wraps = line.wrap_boundaries().iter().filter_map(|b| {
                line.runs()
                    .get(b.run_ix)?
                    .glyphs
                    .get(b.glyph_ix)
                    .map(|g| g.index)
            });
            rows.push_line(start, line.len(), wraps);
            starts.push(start);
            start += line.len() + 1;
        }
        if lines.is_empty() {
            rows.push_line(0, 0, []);
            starts.push(0);
        }
        (lines, starts, rows)
    }

    fn most_scroll(&self) -> Pixels {
        (self.line_height * self.rows.len() as f32 - self.bounds.size.height).max(px(0.0))
    }

    /// The top of row `index` on screen.
    fn row_top(&self, index: usize) -> Pixels {
        self.bounds.top() + self.line_height * index as f32 - self.scroll
    }

    /// `offset`'s x inside its row.
    fn x_of(&self, offset: usize) -> Pixels {
        let Some(row) = self.rows.row(self.rows.row_of(offset)) else {
            return px(0.0);
        };
        let (Some(line), Some(start)) = (self.lines.get(row.line), self.starts.get(row.line))
        else {
            return px(0.0);
        };
        let layout = &line.unwrapped_layout;
        layout.x_for_index(offset.saturating_sub(*start)) - layout.x_for_index(row.start - start)
    }

    /// Where the caret at `offset` is on screen (its row's top).
    fn point_of(&self, offset: usize) -> Point<Pixels> {
        point(
            self.bounds.left() + self.x_of(offset),
            self.row_top(self.rows.row_of(offset)),
        )
    }

    /// The offset nearest `x` on row `index`.
    fn offset_in_row(&self, index: usize, x: Pixels, text: &str) -> usize {
        let Some(row) = self.rows.row(index) else {
            return 0;
        };
        let (Some(line), Some(start)) = (self.lines.get(row.line), self.starts.get(row.line))
        else {
            return 0;
        };
        let layout = &line.unwrapped_layout;
        let local = layout.closest_index_for_x(x + layout.x_for_index(row.start - start));
        self.rows.keep_on(index, start + local, text)
    }

    /// The offset nearest the point `at` on screen.
    fn offset_at(&self, at: Point<Pixels>, text: &str) -> usize {
        let y = at.y - self.bounds.top() + self.scroll;
        if y < px(0.0) {
            return 0;
        }
        let index = (y / self.line_height).floor() as usize;
        if index >= self.rows.len() {
            return text.len();
        }
        self.offset_in_row(index, at.x - self.bounds.left(), text)
    }
}

/// The area's text, caret and selection: wrapped rows, clipped to its height.
struct Body {
    area: Entity<TextArea>,
}

/// What prepaint shaped for paint.
struct Shaped {
    layout: Option<Layout>,
    caret: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
}

impl Body {
    /// What the area shows (its text, else the placeholder) and in which colour.
    fn shown(area: &TextArea, t: &Ink) -> (SharedString, Hsla, Option<Range<usize>>) {
        if area.lines.text().is_empty() {
            (area.placeholder.clone(), t.faint, None)
        } else {
            (area.shown.clone(), t.ink, area.lines.marked())
        }
    }
}

impl Element for Body {
    type RequestLayoutState = ();
    type PrepaintState = Shaped;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let area = self.area.read(cx);
        let t = Ink::for_window(area.mode, window);
        let (text, color, _) = Self::shown(area, &t);
        let height = area.height;
        let (marks, chip) = (area.marks.clone(), t.chip);
        let style = window.text_style();
        let font = style.font();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let mut layout = Style::default();
        layout.size.width = relative(1.).into();
        let id = window.request_measured_layout(
            layout,
            move |known: Size<Option<Pixels>>, available: Size<AvailableSpace>, window, _| {
                let width = known.width.or(match available.width {
                    AvailableSpace::Definite(width) => Some(width),
                    _ => None,
                });
                let runs = if marks.is_empty() {
                    paint::runs(text.len(), None, color, font.clone())
                } else {
                    paint::marked_runs(
                        text.len(),
                        &marks,
                        color,
                        font.clone(),
                        gpui::font(super::ink::MONO),
                        chip,
                    )
                };
                let rows = window
                    .text_system()
                    .shape_text(text.clone(), font_size, &runs, width, None)
                    .map(|lines| {
                        lines
                            .iter()
                            .map(|line| line.wrap_boundaries().len() + 1)
                            .sum()
                    })
                    .unwrap_or(1);
                Size {
                    width: width.unwrap_or_default(),
                    height: height.for_rows(rows, line_height),
                }
            },
        );
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Shaped {
        let area = self.area.read(cx);
        let t = Ink::for_window(area.mode, window);
        let (text, color, marked) = Self::shown(area, &t);
        let empty = area.lines.text().is_empty();
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let marks = if empty { &[][..] } else { &area.marks[..] };
        let runs = if marked.is_none() && !marks.is_empty() {
            paint::marked_runs(
                text.len(),
                marks,
                color,
                style.font(),
                gpui::font(super::ink::MONO),
                t.chip,
            )
        } else {
            paint::runs(text.len(), marked.clone(), color, style.font())
        };
        let (lines, starts, rows) =
            Layout::shape(&text, &runs, font_size, Some(bounds.size.width), window);
        let mut layout = Layout {
            text,
            placeholder: empty,
            lines,
            starts,
            rows,
            bounds,
            line_height,
            scroll: area.scroll,
        };
        let selected = if empty { 0..0 } else { area.lines.selected() };
        let caret = if empty { 0 } else { area.lines.caret() };

        // Keep the caret in view after it moved; otherwise keep the scroll the wheel chose.
        let mut scroll = area.scroll;
        if area.reveal {
            let top = line_height * layout.rows.row_of(caret) as f32;
            if top < scroll {
                scroll = top;
            } else if top + line_height > scroll + bounds.size.height {
                scroll = top + line_height - bounds.size.height;
            }
        }
        layout.scroll = scroll.clamp(px(0.0), layout.most_scroll());

        let selection = if selected.is_empty() {
            Vec::new()
        } else {
            let gap = font_size * 0.3;
            layout
                .rows
                .spans(selected.clone())
                .filter_map(|(index, span)| {
                    let row = layout.rows.row(index)?;
                    let top = layout.row_top(index);
                    let left = layout.point_of(span.start).x;
                    let mut right = if span.end >= row.end && !row.last {
                        bounds.left() + layout.x_of_end(index)
                    } else {
                        layout.point_of(span.end).x
                    };
                    if row.last && selected.end > row.end {
                        right += gap;
                    }
                    Some(paint::selection(
                        Bounds::from_corners(point(left, top), point(right, top + line_height)),
                        &t,
                    ))
                })
                .collect()
        };
        let caret = selected
            .is_empty()
            .then(|| paint::caret(layout.point_of(caret), line_height, &t));
        let scroll = layout.scroll;
        self.area.update(cx, |area, _| {
            area.scroll = scroll;
            area.reveal = false;
        });
        Shaped {
            layout: Some(layout),
            caret,
            selection,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        shaped: &mut Shaped,
        window: &mut Window,
        cx: &mut App,
    ) {
        let area = self.area.read(cx);
        let focus = area.focus.clone();
        let disabled = area.disabled;
        let ghost = area.ghost.clone().filter(|_| !area.lines.text().is_empty());
        let faint = Ink::for_window(area.mode, window).faint;
        let Some(layout) = shaped.layout.take() else {
            return;
        };
        if !disabled {
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, self.area.clone()),
                cx,
            );
        }
        let focused = focus.is_focused(window);
        let line_height = layout.line_height;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for selection in shaped.selection.drain(..) {
                window.paint_quad(selection);
            }
            // The visible lines only, each at its first row's top.
            let mut first = 0;
            for line in &layout.lines {
                let rows = line.wrap_boundaries().len() + 1;
                let top = layout.row_top(first);
                first += rows;
                if top + line_height * rows as f32 <= bounds.top() {
                    continue;
                }
                if top >= bounds.bottom() {
                    break;
                }
                // Painting fails only when the glyph atlas is full; the next frame retries.
                line.paint(
                    point(bounds.left(), top),
                    line_height,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
            }
            if let Some(ghost) = ghost {
                let style = window.text_style();
                let run = gpui::TextRun {
                    len: ghost.len(),
                    font: style.font(),
                    color: faint,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped = window.text_system().shape_line(
                    ghost,
                    style.font_size.to_pixels(window.rem_size()),
                    &[run],
                    None,
                );
                let end = layout.point_of(layout.text.len());
                shaped
                    .paint(end, line_height, gpui::TextAlign::Left, None, window, cx)
                    .ok();
            }
            if focused {
                if let Some(caret) = shaped.caret.take() {
                    window.paint_quad(caret);
                }
            }
        });
        self.area.update(cx, |area, _| area.layout = Some(layout));
    }
}

impl Layout {
    /// The x where row `index` ends (before a wrap's trailing space).
    fn x_of_end(&self, index: usize) -> Pixels {
        let Some(row) = self.rows.row(index) else {
            return px(0.0);
        };
        let (Some(line), Some(start)) = (self.lines.get(row.line), self.starts.get(row.line))
        else {
            return px(0.0);
        };
        let layout = &line.unwrapped_layout;
        layout.x_for_index(row.end - start) - layout.x_for_index(row.start - start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_grows_then_stops() {
        let h = Height {
            min: px(52.0),
            max_rows: 3,
        };
        assert_eq!(h.for_rows(1, px(24.0)), px(52.0));
        assert_eq!(h.for_rows(3, px(24.0)), px(72.0));
        assert_eq!(h.for_rows(9, px(24.0)), px(72.0));
    }

    #[test]
    fn a_double_click_finds_the_word() {
        let text = "add a dark_mode toggle";
        assert_eq!((word_start(text, 9), word_end(text, 9)), (6, 15));
        assert_eq!((word_start(text, 0), word_end(text, 0)), (0, 3));
        assert_eq!((word_start(text, 22), word_end(text, 22)), (16, 22));
    }
}
