//! The multi-line text area (Chat's composer): it wraps its lines and grows with its text up to
//! a most rows, then scrolls. Up and Down move by the rows on screen, Shift-Enter starts a new
//! line, Enter submits; the clipboard and input methods work as in the one-line field.
//! The text and its edits live in [`Lines`]; the rows on screen in [`Rows`]; this is the view
//! and the platform glue. The caller sets the text size and line height on a parent, draws the
//! box around it and listens for [`FieldEvent`]s.

use std::ops::Range;
use std::path::PathBuf;

use gpui::px;
use gpui::{
    div, point, prelude::*, relative, App, AvailableSpace, Bounds, ClipboardEntry, ClipboardItem,
    ContentMask,
    Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, GlobalElementId, Hsla, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, PaintQuad, Pixels, Point, ScrollEvent, SharedString, Size,
    Style, TextRun, UTF16Selection, Window, WrappedLine,
};

use super::history::Recall;
use super::ink::{Ink, Mode};
use super::lines::{Lines, Rows};
use super::undo::{EditKind, Undo as Steps};
use super::{paint, FieldEvent};

#[allow(clippy::disallowed_types, missing_docs)]
mod keys {
    use gpui::actions;

    actions!(
        turnout_area,
        [
            Backspace,
            Delete,
            DeleteWordBack,
            DeleteWordForward,
            DeleteToLineStart,
            DeleteToLineEnd,
            Left,
            Right,
            WordLeft,
            WordRight,
            Up,
            Down,
            ParagraphUp,
            ParagraphDown,
            SelectLeft,
            SelectRight,
            SelectWordLeft,
            SelectWordRight,
            SelectUp,
            SelectDown,
            SelectParagraphUp,
            SelectParagraphDown,
            SelectAll,
            Home,
            End,
            SelectHome,
            SelectEnd,
            Top,
            Bottom,
            SelectTop,
            SelectBottom,
            Paste,
            Cut,
            Copy,
            Newline,
            Submit,
            Escape,
            Undo,
            Redo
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
        KeyBinding::new("alt-backspace", DeleteWordBack, c),
        KeyBinding::new("ctrl-backspace", DeleteWordBack, c),
        KeyBinding::new("alt-delete", DeleteWordForward, c),
        KeyBinding::new("ctrl-delete", DeleteWordForward, c),
        KeyBinding::new("cmd-backspace", DeleteToLineStart, c),
        KeyBinding::new("cmd-delete", DeleteToLineEnd, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("alt-left", WordLeft, c),
        KeyBinding::new("alt-right", WordRight, c),
        KeyBinding::new("ctrl-left", WordLeft, c),
        KeyBinding::new("ctrl-right", WordRight, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("alt-up", ParagraphUp, c),
        KeyBinding::new("alt-down", ParagraphDown, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("alt-shift-left", SelectWordLeft, c),
        KeyBinding::new("alt-shift-right", SelectWordRight, c),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, c),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new("alt-shift-up", SelectParagraphUp, c),
        KeyBinding::new("alt-shift-down", SelectParagraphDown, c),
        KeyBinding::new(crate::secondary!("a"), SelectAll, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("cmd-left", Home, c),
        KeyBinding::new("cmd-right", End, c),
        KeyBinding::new("shift-home", SelectHome, c),
        KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new("cmd-shift-left", SelectHome, c),
        KeyBinding::new("cmd-shift-right", SelectEnd, c),
        KeyBinding::new(crate::secondary!("home"), Top, c),
        KeyBinding::new(crate::secondary!("end"), Bottom, c),
        KeyBinding::new(crate::secondary!("up"), Top, c),
        KeyBinding::new(crate::secondary!("down"), Bottom, c),
        KeyBinding::new(crate::secondary!("shift-home"), SelectTop, c),
        KeyBinding::new(crate::secondary!("shift-end"), SelectBottom, c),
        KeyBinding::new(crate::secondary!("shift-up"), SelectTop, c),
        KeyBinding::new(crate::secondary!("shift-down"), SelectBottom, c),
        KeyBinding::new(crate::secondary!("v"), Paste, c),
        KeyBinding::new(crate::secondary!("x"), Cut, c),
        KeyBinding::new(crate::secondary!("c"), Copy, c),
        KeyBinding::new("shift-enter", Newline, c),
        KeyBinding::new("alt-enter", Newline, c),
        KeyBinding::new("enter", Submit, c),
        KeyBinding::new("escape", Escape, c),
        KeyBinding::new(crate::secondary!("z"), Undo, c),
        KeyBinding::new(crate::secondary!("shift-z"), Redo, c),
        KeyBinding::new(crate::secondary!("y"), Redo, c),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("ctrl-a", Home, c),
        KeyBinding::new("ctrl-e", End, c),
        KeyBinding::new("ctrl-shift-a", SelectHome, c),
        KeyBinding::new("ctrl-shift-e", SelectEnd, c),
        KeyBinding::new("ctrl-k", DeleteToLineEnd, c),
        KeyBinding::new("ctrl-u", DeleteToLineStart, c),
        KeyBinding::new("ctrl-w", DeleteWordBack, c),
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
    /// The placeholder is to be read, not only to say that the area is empty.
    plain_placeholder: bool,
    mode: Option<Mode>,
    height: Height,
    disabled: bool,
    layout: Option<Layout>,
    scroll: Pixels,
    /// One line that never wraps: it scrolls sideways to keep the caret in view, and line
    /// breaks typed or pasted become spaces (a title).
    single_line: bool,
    /// How far a one-line field is scrolled sideways.
    scroll_x: Pixels,
    reveal: bool,
    goal_x: Option<Pixels>,
    selecting: bool,
    /// Stretches of the text drawn as inline code (mentions inserted from a menu).
    marks: Vec<Range<usize>>,
    /// Faint words after the text's end (the argument a command takes).
    ghost: Option<SharedString>,
    /// Messages sent before: Up on the first row walks back through them, as in a terminal,
    /// and Down past the newest brings back what was being written.
    recall: Recall,
    /// Whether Up and Down walk through sent messages: off while the field takes an answer.
    history: bool,
    /// What Undo and Redo go back and forth through.
    steps: Steps,
    /// The draft's own undo steps, kept aside while Up shows sent messages: a walk through
    /// them is no step to undo, and the draft's steps come back with it.
    draft_steps: Option<Steps>,
    /// Text put aside while the field shows something else for a moment (the command menu's
    /// "/"), for the owner to bring back.
    aside: Option<String>,
    /// Whether pasted files (and images) are handed to the owner instead of pasted as text.
    takes_files: bool,
    /// Files pasted and not yet collected.
    files: Vec<PathBuf>,
}

impl EventEmitter<FieldEvent> for TextArea {}

/// The files on the clipboard: those copied in Finder, or an image (a screenshot) saved to a
/// temporary file so it can be attached like any other.
fn clipboard_files(item: &ClipboardItem) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in item.entries() {
        match entry {
            ClipboardEntry::ExternalPaths(paths) => files.extend(paths.paths().iter().cloned()),
            ClipboardEntry::Image(image) if files.is_empty() => {
                let ext = image.format.mime_type().rsplit('/').next().unwrap_or("png");
                let ext = ext.trim_end_matches("+xml");
                let dir = std::env::temp_dir().join("turnout-paste");
                let path = dir.join(format!("pasted-{:016x}.{ext}", image.id));
                if std::fs::create_dir_all(&dir).is_ok() && std::fs::write(&path, &image.bytes).is_ok()
                {
                    files.push(path);
                }
            }
            _ => {}
        }
    }
    files
}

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
            focus: cx.focus_handle().tab_stop(true),
            lines: Lines::default(),
            shown: SharedString::default(),
            placeholder: placeholder.into(),
            plain_placeholder: false,
            mode,
            height: Height::default(),
            disabled: false,
            layout: None,
            scroll: px(0.0),
            single_line: false,
            scroll_x: px(0.0),
            reveal: false,
            goal_x: None,
            selecting: false,
            marks: Vec::new(),
            ghost: None,
            recall: Recall::default(),
            history: true,
            steps: Steps::default(),
            draft_steps: None,
            aside: None,
            takes_files: false,
            files: Vec::new(),
        }
    }

    /// Has pasted files and images go to the owner (as [`FieldEvent::Files`]) instead of
    /// being pasted as their paths.
    pub fn take_pasted_files(&mut self) {
        self.takes_files = true;
    }

    /// The files pasted since the last call.
    pub fn take_files(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.files)
    }

    /// Notes a message that was sent, for Up to bring back.
    pub fn remember(&mut self, text: &str) {
        self.recall.remember(text);
    }

    /// Whether Up and Down bring back sent messages; off while the field takes an answer to a
    /// question, so they can't replace what's typed there.
    pub fn set_history(&mut self, on: bool) {
        self.history = on;
    }

    /// Up on the first row or Down on the last walks through sent messages. False when the
    /// key should just move the caret.
    fn recall(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.disabled || !self.history {
            return false;
        }
        let (first, last) = match &self.layout {
            Some(l) => {
                let row = l.rows.row_of(self.lines.caret());
                (row == 0, row + 1 >= l.rows.len())
            }
            None => (true, true),
        };
        let now = self.lines.text().to_owned();
        let was_walking = self.recall.walking();
        let text = match down {
            false if first => self.recall.back(&now),
            true if last => self.recall.forward(&now),
            _ => None,
        };
        let Some(text) = text else {
            // At the oldest message, Up stays put instead of moving the caret.
            return !down && first && self.recall.walking();
        };
        // Each message shown starts with nothing to undo; the draft gets its own steps back.
        if !was_walking {
            self.draft_steps = Some(std::mem::take(&mut self.steps));
        } else if self.recall.walking() {
            self.steps.clear();
        } else {
            self.steps = self.draft_steps.take().unwrap_or_default();
        }
        self.lines.set(&text);
        self.changed(window, cx);
        true
    }

    /// The text.
    pub fn text(&self) -> &str {
        self.lines.text()
    }

    /// Takes the text out and empties the area (a message sent).
    pub fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) -> String {
        let text = self.lines.take();
        self.recall.end();
        self.steps.clear();
        self.draft_steps = None;
        self.changed(window, cx);
        text
    }

    /// Replaces the text, the caret at its end (a command picked from a key). Undo brings back
    /// what it replaced.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if !self.lines.text().is_empty() && self.lines.text() != text {
            self.steps.before(self.lines.snapshot(), EditKind::Other);
        }
        self.recall.end();
        self.draft_steps = None;
        let text = self.fit(text);
        self.lines.set(&text);
        self.shown = SharedString::from(self.lines.text().to_owned());
        self.goal_x = None;
        self.reveal = true;
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    /// Draws the placeholder strong enough to read, for a field that says what it is only there.
    pub fn set_plain_placeholder(&mut self) {
        self.plain_placeholder = true;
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

    /// Selects all of the text, so what is typed next takes its place.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.lines.select_all();
        cx.notify();
    }

    /// Makes it one line that scrolls sideways instead of wrapping, so Home and End reach the
    /// whole text; line breaks become spaces.
    pub fn set_single_line(&mut self, cx: &mut Context<Self>) {
        self.single_line = true;
        cx.notify();
    }

    /// `text` as this field takes it: one line keeps no line breaks.
    fn fit<'a>(&self, text: &'a str) -> std::borrow::Cow<'a, str> {
        if self.single_line && text.contains(['\n', '\r']) {
            std::borrow::Cow::Owned(one_line(text))
        } else {
            std::borrow::Cow::Borrowed(text)
        }
    }

    /// How tall it may grow.
    pub fn set_height(&mut self, height: Height, cx: &mut Context<Self>) {
        if height != self.height {
            self.height = height;
            cx.notify();
        }
    }

    /// Shows `text` for a moment, putting what was written aside until [`Self::bring_back`].
    /// Text already aside stays: the first draft is the one to keep.
    pub fn set_aside(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.aside.is_none() && !self.lines.text().trim().is_empty() {
            self.aside = Some(self.lines.text().to_owned());
        }
        self.set_text(text, cx);
    }

    /// Puts the text set aside back, in place of what is shown. False with nothing aside.
    pub fn bring_back(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.aside.take() else {
            return false;
        };
        self.set_text(&text, cx);
        true
    }

    /// Swaps the draft for `text` (another session's, or nothing for a new one) and returns
    /// the draft it replaced, with any text set aside counted as the draft. Undo, the walk
    /// through sent messages and the text aside start over.
    pub fn swap_draft(&mut self, text: &str, cx: &mut Context<Self>) -> String {
        let draft = self
            .aside
            .take()
            .unwrap_or_else(|| self.lines.text().to_owned());
        self.recall.end();
        let text = self.fit(text).into_owned();
        self.lines.set(&text);
        self.steps.clear();
        self.draft_steps = None;
        self.shown = SharedString::from(self.lines.text().to_owned());
        self.goal_x = None;
        self.reveal = true;
        cx.emit(FieldEvent::Changed);
        cx.notify();
        draft
    }

    /// Forgets the text set aside: what is written now is the draft.
    pub fn drop_aside(&mut self) {
        self.aside = None;
    }

    /// Undo (`back`) or Redo: the text as it was before the last step, or after it again.
    fn undo(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let now = self.lines.snapshot();
        let to = if back {
            self.steps.undo(now)
        } else {
            self.steps.redo(now)
        };
        if let Some(to) = to {
            self.lines.restore(to);
            self.changed(window, cx);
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

    /// An edit of `kind` (any but typing and Backspace or Delete: [`Self::edit`]); noted for
    /// undo when it changed something.
    fn edit_as(
        &mut self,
        kind: EditKind,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Lines) -> bool,
    ) {
        self.edit_typing(kind, "", window, cx, edit);
    }

    /// [`Self::edit_as`] for an edit that typed `typed`: a pause before it, or a word started
    /// after a space, ends the run of typing it joins.
    fn edit_typing(
        &mut self,
        kind: EditKind,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Lines) -> bool,
    ) {
        if self.disabled {
            return;
        }
        let was = self.lines.snapshot();
        if edit(&mut self.lines) {
            self.steps
                .before_at(was, kind, typed, std::time::Instant::now());
            self.changed(window, cx);
        }
    }

    /// An edit that is a step of its own for undo (a paste, a cut, a word deleted).
    fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Lines) -> bool,
    ) {
        self.edit_as(EditKind::Other, window, cx, edit);
    }

    fn step(&mut self, window: &mut Window, cx: &mut Context<Self>, step: impl FnOnce(&mut Lines)) {
        self.steps.break_run();
        step(&mut self.lines);
        self.goal_x = None;
        self.moved(window, cx);
    }

    /// Up or Down a row on screen, keeping to the column it started in; past the first or
    /// last row, to the text's start or end.
    fn vertical(&mut self, down: bool, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !select && self.lines.selected().is_empty() && self.recall(down, window, cx) {
            return;
        }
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

    /// With nothing typed in the message box, Home and End are for the conversation.
    fn pass_on_empty(&self, cx: &mut Context<Self>) {
        if !self.single_line && self.lines.text().is_empty() {
            cx.propagate();
        }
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

/// `text` on one line: each line break (and a CR LF pair) becomes a space.
fn one_line(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\r', '\n'], " ")
}

/// The sideways scroll that keeps the caret at `x` inside `width`, moving from `scroll` only
/// as far as needed; `room` is kept after the caret.
fn sideways(scroll: Pixels, x: Pixels, room: Pixels, width: Pixels) -> Pixels {
    if x < scroll {
        x
    } else if x + room > scroll + width {
        x + room - width
    } else {
        scroll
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

/// The previous word boundary before `offset` (skips whitespace, then a word or punctuation run).
fn prev_word_boundary(text: &str, offset: usize) -> usize {
    let mut at = offset.min(text.len());
    while at > 0 {
        let Some(c) = text[..at].chars().next_back() else {
            break;
        };
        if !c.is_whitespace() {
            break;
        }
        at -= c.len_utf8();
    }
    if at == 0 {
        return 0;
    }
    let Some(first) = text[..at].chars().next_back() else {
        return 0;
    };
    let word = is_word(first);
    while at > 0 {
        let Some(c) = text[..at].chars().next_back() else {
            break;
        };
        if c.is_whitespace() || is_word(c) != word {
            break;
        }
        at -= c.len_utf8();
    }
    at
}

/// The next word boundary after `offset` (skips whitespace, then a word or punctuation run).
fn next_word_boundary(text: &str, offset: usize) -> usize {
    let len = text.len();
    let mut at = offset.min(len);
    while at < len {
        let Some(c) = text[at..].chars().next() else {
            break;
        };
        if !c.is_whitespace() {
            break;
        }
        at += c.len_utf8();
    }
    if at >= len {
        return len;
    }
    let Some(first) = text[at..].chars().next() else {
        return len;
    };
    let word = is_word(first);
    while at < len {
        let Some(c) = text[at..].chars().next() else {
            break;
        };
        if c.is_whitespace() || is_word(c) != word {
            break;
        }
        at += c.len_utf8();
    }
    at
}

/// Start of the current paragraph, or the previous paragraph's start if already at its start.
fn paragraph_up(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    if offset == 0 {
        return 0;
    }
    let start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
    if offset > start {
        start
    } else {
        text[..offset - 1].rfind('\n').map_or(0, |i| i + 1)
    }
}

/// End of the current paragraph, or the next paragraph's end if already at its end.
fn paragraph_down(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    if offset >= text.len() {
        return text.len();
    }
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |i| offset + i);
    if offset < end {
        end
    } else {
        let next = (offset + 1).min(text.len());
        text[next..].find('\n').map_or(text.len(), |i| next + i)
    }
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
        let new = self.fit(new).into_owned();
        // A line break typed through the input method (or a paste of several words) is a step
        // of its own; letters run together.
        let kind = if new.chars().count() == 1 && !new.contains('\n') {
            EditKind::Typing
        } else {
            EditKind::Other
        };
        self.edit_typing(kind, &new, window, cx, |l| {
            l.replace(range, &new);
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
        self.edit_typing(EditKind::Typing, new, window, cx, |l| {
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
        area.on_action(cx.listener(|a, _: &Backspace, w, cx| {
            a.edit_as(EditKind::Deleting, w, cx, Lines::backspace)
        }))
            .on_action(cx.listener(|a, _: &Delete, w, cx| {
                a.edit_as(EditKind::Deleting, w, cx, Lines::delete)
            }))
            .on_action(cx.listener(|a, _: &Undo, w, cx| a.undo(true, w, cx)))
            .on_action(cx.listener(|a, _: &Redo, w, cx| a.undo(false, w, cx)))
            .on_action(cx.listener(|a, _: &DeleteWordBack, w, cx| {
                a.edit(w, cx, |l| {
                    if !l.selected().is_empty() {
                        l.replace(None, "");
                        return true;
                    }
                    let caret = l.caret();
                    let target = prev_word_boundary(l.text(), caret);
                    if target == caret {
                        return false;
                    }
                    l.replace(Some(target..caret), "");
                    true
                })
            }))
            .on_action(cx.listener(|a, _: &DeleteWordForward, w, cx| {
                a.edit(w, cx, |l| {
                    if !l.selected().is_empty() {
                        l.replace(None, "");
                        return true;
                    }
                    let caret = l.caret();
                    let target = next_word_boundary(l.text(), caret);
                    if target == caret {
                        return false;
                    }
                    l.replace(Some(caret..target), "");
                    true
                })
            }))
            .on_action(cx.listener(|a, _: &DeleteToLineStart, w, cx| {
                let to = a.row_end(false);
                a.edit(w, cx, |l| {
                    if !l.selected().is_empty() {
                        l.replace(None, "");
                        return true;
                    }
                    let caret = l.caret();
                    if to >= caret {
                        return false;
                    }
                    l.replace(Some(to..caret), "");
                    true
                })
            }))
            .on_action(cx.listener(|a, _: &DeleteToLineEnd, w, cx| {
                let to = a.row_end(true);
                a.edit(w, cx, |l| {
                    if !l.selected().is_empty() {
                        l.replace(None, "");
                        return true;
                    }
                    let caret = l.caret();
                    if to <= caret {
                        return false;
                    }
                    l.replace(Some(caret..to), "");
                    true
                })
            }))
            .on_action(cx.listener(|a, _: &Left, w, cx| a.step(w, cx, Lines::left)))
            .on_action(cx.listener(|a, _: &Right, w, cx| a.step(w, cx, Lines::right)))
            .on_action(cx.listener(|a, _: &WordLeft, w, cx| {
                a.step(w, cx, |l| {
                    let from = if l.selected().is_empty() {
                        l.caret()
                    } else {
                        l.selected().start
                    };
                    let to = prev_word_boundary(l.text(), from);
                    l.move_to(to);
                })
            }))
            .on_action(cx.listener(|a, _: &WordRight, w, cx| {
                a.step(w, cx, |l| {
                    let from = if l.selected().is_empty() {
                        l.caret()
                    } else {
                        l.selected().end
                    };
                    let to = next_word_boundary(l.text(), from);
                    l.move_to(to);
                })
            }))
            .on_action(cx.listener(|a, _: &Up, w, cx| a.vertical(false, false, w, cx)))
            .on_action(cx.listener(|a, _: &Down, w, cx| a.vertical(true, false, w, cx)))
            .on_action(cx.listener(|a, _: &ParagraphUp, w, cx| {
                a.step(w, cx, |l| {
                    let to = paragraph_up(l.text(), l.caret());
                    l.move_to(to);
                })
            }))
            .on_action(cx.listener(|a, _: &ParagraphDown, w, cx| {
                a.step(w, cx, |l| {
                    let to = paragraph_down(l.text(), l.caret());
                    l.move_to(to);
                })
            }))
            .on_action(cx.listener(|a, _: &SelectUp, w, cx| a.vertical(false, true, w, cx)))
            .on_action(cx.listener(|a, _: &SelectDown, w, cx| a.vertical(true, true, w, cx)))
            .on_action(cx.listener(|a, _: &SelectParagraphUp, w, cx| {
                a.step(w, cx, |l| {
                    let to = paragraph_up(l.text(), l.caret());
                    l.select_to(to);
                })
            }))
            .on_action(cx.listener(|a, _: &SelectParagraphDown, w, cx| {
                a.step(w, cx, |l| {
                    let to = paragraph_down(l.text(), l.caret());
                    l.select_to(to);
                })
            }))
            .on_action(cx.listener(|a, _: &SelectLeft, w, cx| {
                a.step(w, cx, |l| l.select_to(l.previous(l.caret())))
            }))
            .on_action(cx.listener(|a, _: &SelectRight, w, cx| {
                a.step(w, cx, |l| l.select_to(l.next(l.caret())))
            }))
            .on_action(cx.listener(|a, _: &SelectWordLeft, w, cx| {
                a.step(w, cx, |l| {
                    let to = prev_word_boundary(l.text(), l.caret());
                    l.select_to(to);
                })
            }))
            .on_action(cx.listener(|a, _: &SelectWordRight, w, cx| {
                a.step(w, cx, |l| {
                    let to = next_word_boundary(l.text(), l.caret());
                    l.select_to(to);
                })
            }))
            .on_action(cx.listener(|a, _: &SelectAll, w, cx| a.step(w, cx, Lines::select_all)))
            .on_action(cx.listener(|a, _: &Home, w, cx| {
                a.pass_on_empty(cx);
                let to = a.row_end(false);
                a.step(w, cx, |l| l.move_to(to));
            }))
            .on_action(cx.listener(|a, _: &End, w, cx| {
                a.pass_on_empty(cx);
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
            .on_action(cx.listener(|a, _: &Top, w, cx| {
                a.pass_on_empty(cx);
                a.step(w, cx, |l| l.move_to(0));
            }))
            .on_action(cx.listener(|a, _: &Bottom, w, cx| {
                a.pass_on_empty(cx);
                a.step(w, cx, |l| l.move_to(l.text().len()));
            }))
            .on_action(cx.listener(|a, _: &SelectTop, w, cx| a.step(w, cx, |l| l.select_to(0))))
            .on_action(cx.listener(|a, _: &SelectBottom, w, cx| {
                a.step(w, cx, |l| l.select_to(l.text().len()))
            }))
            .on_action(cx.listener(|a, _: &Copy, _, cx| {
                if !a.copy_selection(cx) {
                    cx.propagate();
                }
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
                let item = cx.read_from_clipboard();
                if a.takes_files {
                    if let Some(item) = &item {
                        let files = clipboard_files(item);
                        if !files.is_empty() {
                            a.files.extend(files);
                            cx.emit(FieldEvent::Files);
                            return;
                        }
                    }
                }
                if let Some(text) = item.and_then(|item| item.text()) {
                    let text = a.fit(&text).into_owned();
                    a.edit(w, cx, |l| {
                        l.replace(None, &text);
                        true
                    });
                }
            }))
            .on_action(cx.listener(|a, _: &Newline, w, cx| {
                if a.single_line {
                    return;
                }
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
    /// How far a one-line field is scrolled sideways.
    scroll_x: Pixels,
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
            self.bounds.left() + self.x_of(offset) - self.scroll_x,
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
        self.offset_in_row(index, at.x - self.bounds.left() + self.scroll_x, text)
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
            let ink = if area.plain_placeholder { t.muted } else { t.faint };
            (area.placeholder.clone(), ink, None)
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
        let single_line = area.single_line;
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
                let wrap = if single_line { None } else { width };
                let rows = window
                    .text_system()
                    .shape_text(text.clone(), font_size, &runs, wrap, None)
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
        let wrap = (!area.single_line).then_some(bounds.size.width);
        let (lines, starts, rows) = Layout::shape(&text, &runs, font_size, wrap, window);
        let mut layout = Layout {
            text,
            placeholder: empty,
            lines,
            starts,
            rows,
            bounds,
            line_height,
            scroll: area.scroll,
            scroll_x: px(0.0),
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
        if area.single_line {
            // Sideways, the same: the caret stays in view, with room to show it at the end.
            let room = px(2.0);
            let width = layout
                .lines
                .first()
                .map_or(px(0.0), |l| l.unwrapped_layout.x_for_index(l.len()));
            let x = layout.x_of(caret);
            let mut scroll_x = area.scroll_x;
            if area.reveal {
                scroll_x = sideways(scroll_x, x, room, bounds.size.width);
            }
            let most = (width + room - bounds.size.width).max(px(0.0));
            layout.scroll_x = scroll_x.clamp(px(0.0), most);
        }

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
                        bounds.left() + layout.x_of_end(index) - layout.scroll_x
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
        let (scroll, scroll_x) = (layout.scroll, layout.scroll_x);
        self.area.update(cx, |area, _| {
            area.scroll = scroll;
            area.scroll_x = scroll_x;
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
                    point(bounds.left() - layout.scroll_x, top),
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
    fn a_one_line_field_keeps_no_breaks() {
        assert_eq!(one_line("a\r\nb\nc\rd"), "a b c d");
    }

    #[test]
    fn sideways_scroll_follows_the_caret() {
        let (room, width) = (px(2.0), px(100.0));
        // In view: stays.
        assert_eq!(sideways(px(0.0), px(50.0), room, width), px(0.0));
        // Past the right edge: just far enough to show it.
        assert_eq!(sideways(px(0.0), px(150.0), room, width), px(52.0));
        // Before the left edge (Home): back to it.
        assert_eq!(sideways(px(52.0), px(10.0), room, width), px(10.0));
    }

    #[test]
    fn a_double_click_finds_the_word() {
        let text = "add a dark_mode toggle";
        assert_eq!((word_start(text, 9), word_end(text, 9)), (6, 15));
        assert_eq!((word_start(text, 0), word_end(text, 0)), (0, 3));
        assert_eq!((word_start(text, 22), word_end(text, 22)), (16, 22));
    }

    #[test]
    fn word_and_paragraph_boundaries_step_cleanly() {
        let text = "hello   world_2, foo!";
        assert_eq!(next_word_boundary(text, 0), 5);
        assert_eq!(next_word_boundary(text, 5), 15);
        assert_eq!(next_word_boundary(text, 15), 16);
        assert_eq!(next_word_boundary(text, 16), 20);
        assert_eq!(next_word_boundary(text, 20), 21);

        assert_eq!(prev_word_boundary(text, 21), 20);
        assert_eq!(prev_word_boundary(text, 20), 17);
        assert_eq!(prev_word_boundary(text, 17), 15);
        assert_eq!(prev_word_boundary(text, 15), 8);
        assert_eq!(prev_word_boundary(text, 8), 0);

        let lines = "first line\nsecond line\nthird";
        assert_eq!(paragraph_up(lines, 16), 11);
        assert_eq!(paragraph_up(lines, 11), 0);
        assert_eq!(paragraph_down(lines, 3), 10);
        assert_eq!(paragraph_down(lines, 10), 22);
        assert_eq!(paragraph_down(lines, 22), lines.len());
    }

    #[test]
    fn keystroke_bindings_parse() {
        for spec in [
            "alt-left",
            "alt-right",
            "ctrl-left",
            "ctrl-right",
            "alt-shift-left",
            "alt-shift-right",
            "ctrl-shift-left",
            "ctrl-shift-right",
            "cmd-left",
            "cmd-right",
            "cmd-shift-left",
            "cmd-shift-right",
            "alt-up",
            "alt-down",
            "alt-shift-up",
            "alt-shift-down",
            crate::secondary!("shift-up"),
            crate::secondary!("shift-down"),
            crate::secondary!("shift-home"),
            crate::secondary!("shift-end"),
            "alt-backspace",
            "ctrl-backspace",
            "alt-delete",
            "ctrl-delete",
            "cmd-backspace",
            "cmd-delete",
        ] {
            assert!(
                gpui::Keystroke::parse(spec).is_ok(),
                "invalid keystroke spec: {spec}"
            );
        }
    }
}
