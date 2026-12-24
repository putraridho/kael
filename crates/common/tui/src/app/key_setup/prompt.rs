//! The terminal side of asking for a key: raw mode, the rows that redraw in place under a card
//! (or a whole screen for the first start), reading keys and pastes, and the pulse while Jev
//! checks. Nothing typed is ever written to the screen; only dots and a count are.

use std::io::Write;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::card;
use crate::render::look::Look;
use crate::render::motion::Motion;

/// How often the pulse while Jev checks moves, and how often a still screen updates its count
/// of seconds.
const PULSE_TICK: Duration = Duration::from_millis(110);
const STILL_TICK: Duration = Duration::from_millis(1000);
/// How often keys are read while Jev checks, so Esc answers at once.
const KEY_POLL: Duration = Duration::from_millis(25);
/// The rows a screen keeps for what is under its card (a note, the input, its keys), so the
/// card does not move when a note comes or goes.
const ROOM_BELOW: usize = 6;

/// The terminal's width in columns, from the window when the system says.
pub fn columns() -> usize {
    crate::tty::terminal_guard::width()
}

/// Whether cursor movement can be used: not on `TERM=dumb`, which prints escapes as text.
pub fn can_redraw() -> bool {
    std::env::var("TERM").map_or(true, |t| t != "dumb")
}

/// Raw mode and bracketed paste for as long as it lives, so the terminal comes back even when
/// the prompt fails or panics. The cursor is shown again too.
pub struct Raw;

impl Raw {
    pub fn start() -> std::io::Result<Self> {
        crossterm::terminal::enable_raw_mode()?;
        let _ = crossterm::execute!(std::io::stderr(), crossterm::event::EnableBracketedPaste);
        Ok(Self)
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = crossterm::execute!(std::io::stderr(), crossterm::event::DisableBracketedPaste, crossterm::cursor::Show);
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// The rows that change, with the cursor's place in them when someone is typing.
pub struct Frame {
    pub rows: Vec<String>,
    pub cursor: Option<(usize, usize)>,
}

/// Where a frame is drawn.
pub trait Surface {
    /// The width cards are laid out to.
    fn width(&self) -> usize;
    /// Draw `frame`, replacing the one before.
    fn show(&mut self, frame: &Frame);
    /// The window changed size.
    fn resized(&mut self);
    /// Take the frame away, leaving the terminal as it was before it.
    fn clear(&mut self);
}

fn emit(text: &str) {
    let mut err = std::io::stderr();
    let _ = err.write_all(text.as_bytes());
    let _ = err.flush();
}

/// Rows under a card already printed, redrawn in place: the cursor goes back to the first of
/// them and everything below is cleared. On a terminal that cannot move the cursor, a frame is
/// printed again only when more than its typing row changed, and the typing row is rewritten
/// on its line.
pub struct Inline<'a> {
    width: usize,
    drawn: usize,
    cursor_row: usize,
    cursor_col: usize,
    widths: Vec<usize>,
    redraw: bool,
    last: Vec<String>,
    head: Option<Box<dyn Fn(usize) -> Vec<String> + 'a>>,
}

impl<'a> Inline<'a> {
    /// Rows under a card that was printed already.
    pub fn new(width: usize) -> Self {
        Self { width, drawn: 0, cursor_row: 0, cursor_col: 0, widths: Vec::new(), redraw: can_redraw(), last: Vec::new(), head: None }
    }

    /// The card itself redrawn with the rows under it, so the end can replace all of it with
    /// a short receipt. Only where the cursor can move and the window is tall enough to hold
    /// it all (a frame taller than the window cannot be reached to redraw); otherwise the card
    /// is printed once and `None` comes back, for [`Inline::new`].
    pub fn with_card(width: usize, card: impl Fn(usize) -> Vec<String> + 'a, below: usize) -> Option<Self> {
        let tall = crossterm::terminal::size().map(|(_, rows)| usize::from(rows)).unwrap_or(0);
        let needed = card(width).len() + below + 1;
        if !can_redraw() || tall < needed {
            print_rows(&card(width));
            return None;
        }
        Some(Self { head: Some(Box::new(card)), ..Self::new(width) })
    }

    /// Whether the card is part of what is redrawn (and so taken away by [`Surface::clear`]).
    pub fn holds_card(&self) -> bool {
        self.head.is_some()
    }

    /// The screen lines from the first row drawn down to the cursor, in a window `cols` wide.
    /// It is the row count until the window gets narrower than the rows: most terminals then
    /// rewrap each row over more lines, and the way back up has to count them.
    fn lines_up(&self, cols: usize) -> usize {
        lines_to_cursor(&self.widths, self.cursor_row, self.cursor_col, cols)
    }

    fn up(n: usize) -> String {
        if n == 0 {
            String::new()
        } else {
            format!("\x1b[{n}A")
        }
    }

    fn show_plain(&mut self, frame: &Frame) {
        let at = frame.cursor.map_or(frame.rows.len().saturating_sub(1), |(r, _)| r);
        let rows: Vec<String> = frame.rows.iter().take(at + 1).cloned().collect();
        let same_above = self.last.len() == rows.len() && self.last[..at] == rows[..at];
        let mut out = String::new();
        if same_above && self.drawn > 0 {
            let old = crate::render::display_width(&crate::render::strip_ansi(&self.last[at]));
            out.push('\r');
            out.push_str(&" ".repeat(old));
            out.push('\r');
            out.push_str(&rows[at]);
        } else {
            if self.drawn > 0 {
                out.push_str("\r\n");
            }
            out.push_str(&rows.join("\r\n"));
        }
        emit(&out);
        self.drawn = rows.len();
        self.last = rows;
    }
}

impl Surface for Inline<'_> {
    fn width(&self) -> usize {
        self.width
    }

    fn show(&mut self, frame: &Frame) {
        if !self.redraw {
            return self.show_plain(frame);
        }
        let framed;
        let frame = match &self.head {
            Some(head) => {
                let mut rows = head(self.width);
                let above = rows.len();
                rows.extend(frame.rows.iter().cloned());
                framed = Frame { rows, cursor: frame.cursor.map(|(r, c)| (r + above, c)) };
                &framed
            }
            None => frame,
        };
        let mut out = String::from("\x1b[?25l");
        if self.drawn > 0 {
            out.push('\r');
            out.push_str(&Self::up(self.lines_up(columns())));
            out.push_str("\x1b[J");
        }
        out.push_str(&frame.rows.join("\r\n"));
        self.drawn = frame.rows.len();
        self.widths = frame.rows.iter().map(|r| crate::render::display_width(&crate::render::strip_ansi(r))).collect();
        self.cursor_row = self.drawn.saturating_sub(1);
        self.cursor_col = self.widths.last().copied().unwrap_or(0);
        if let Some((row, col)) = frame.cursor {
            out.push_str(&Self::up(self.drawn.saturating_sub(1 + row)));
            out.push('\r');
            if col > 0 {
                out.push_str(&format!("\x1b[{col}C"));
            }
            out.push_str("\x1b[?25h");
            self.cursor_row = row;
            self.cursor_col = col;
        }
        emit(&out);
    }

    fn resized(&mut self) {
        self.width = columns().min(card::MAX_WIDTH);
    }

    fn clear(&mut self) {
        if self.drawn == 0 {
            return;
        }
        if self.redraw {
            emit(&format!("\r{}\x1b[J\x1b[?25h", Self::up(self.lines_up(columns()))));
        } else {
            emit("\r\n");
        }
        self.drawn = 0;
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.widths.clear();
        self.last.clear();
    }
}

/// The screen lines from the top of rows `widths` wide to a cursor at `col` of row `row`, once
/// a window `cols` wide has rewrapped them: each row above takes as many lines as it needs, and
/// the cursor sits on the line of its row that holds its column (a cursor just past a row that
/// fills its last line exactly stays on that line, as terminals keep it there).
fn lines_to_cursor(widths: &[usize], row: usize, col: usize, cols: usize) -> usize {
    let cols = cols.max(1);
    let above: usize = widths.iter().take(row).map(|w| w.div_ceil(cols).max(1)).sum();
    let width = widths.get(row).copied().unwrap_or(0);
    let within = if col < width { col / cols } else { col.saturating_sub(1) / cols };
    above + within
}

/// A whole screen of its own (the terminal's alternate screen), with Kael's header at the top
/// and the card in the middle; the screen the person had comes back when it ends.
pub struct Screen<'a> {
    head: Box<dyn Fn(usize) -> Vec<String> + 'a>,
    header: Box<dyn Fn(usize) -> String + 'a>,
    cols: usize,
    lines: usize,
    open: bool,
}

impl<'a> Screen<'a> {
    pub fn open(header: impl Fn(usize) -> String + 'a, head: impl Fn(usize) -> Vec<String> + 'a) -> Self {
        emit("\x1b[?1049h\x1b[H\x1b[2J");
        let (cols, lines) = Self::size();
        Self { head: Box::new(head), header: Box::new(header), cols, lines, open: true }
    }

    fn size() -> (usize, usize) {
        crossterm::terminal::size().map(|(c, r)| (usize::from(c).max(1), usize::from(r).max(1))).unwrap_or((columns(), 24))
    }
}

impl Surface for Screen<'_> {
    fn width(&self) -> usize {
        if self.cols < 28 {
            self.cols
        } else {
            (self.cols - 4).min(64)
        }
    }

    fn show(&mut self, frame: &Frame) {
        let width = self.width();
        let left = (self.cols - width) / 2;
        let mut rows = (self.head)(width);
        rows.push(String::new());
        let start = rows.len();
        rows.extend(frame.rows.iter().cloned());
        let tall = rows.len().max(start + ROOM_BELOW);
        let top = if self.lines > tall + 4 { (self.lines - tall) / 2 } else { 2 };
        let mut out = format!("\x1b[?25l\x1b[H\x1b[2J{}", (self.header)(self.cols));
        for (i, row) in rows.iter().enumerate().filter(|(i, _)| top + i < self.lines) {
            out.push_str(&format!("\x1b[{};{}H{row}", top + i + 1, left + 1));
        }
        if let Some((row, col)) = frame.cursor.filter(|(r, _)| top + start + r < self.lines) {
            out.push_str(&format!("\x1b[{};{}H\x1b[?25h", top + start + row + 1, left + col + 1));
        }
        emit(&out);
    }

    fn resized(&mut self) {
        (self.cols, self.lines) = Self::size();
    }

    fn clear(&mut self) {
        if std::mem::take(&mut self.open) {
            emit("\x1b[?25h\x1b[?1049l");
        }
    }
}

impl Drop for Screen<'_> {
    fn drop(&mut self) {
        self.clear();
    }
}

/// What the person did at the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    /// Enter, with what was typed (maybe nothing).
    Enter(String),
    /// Esc.
    Esc,
    /// Ctrl-C, or Ctrl-D on an empty input.
    Quit,
}

fn control(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
}

/// Read keys and pastes until Enter, Esc or Ctrl-C, redrawing through `draw` (given what has
/// been typed so far) after each change. Ctrl-U clears and Backspace takes off a character. A
/// paste keeps its line breaks (all but the last), so a paste of several lines is refused when
/// it is read rather than joined into one long key.
pub fn read_typed(surface: &mut dyn Surface, draw: &dyn Fn(&str, usize) -> Frame) -> std::io::Result<Typed> {
    let mut typed = String::new();
    loop {
        surface.show(&draw(&typed, surface.width()));
        match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Enter => return Ok(Typed::Enter(typed)),
                KeyCode::Esc => return Ok(Typed::Esc),
                KeyCode::Char('c') if control(&key) => return Ok(Typed::Quit),
                KeyCode::Char('d') if control(&key) && typed.is_empty() => return Ok(Typed::Quit),
                KeyCode::Char('u') if control(&key) => typed.clear(),
                KeyCode::Backspace => {
                    typed.pop();
                }
                KeyCode::Char(c) if !control(&key) => typed.push(c),
                _ => {}
            },
            Event::Paste(text) => typed.push_str(text.trim_end_matches(['\r', '\n'])),
            Event::Resize(..) => surface.resized(),
            _ => {}
        }
    }
}

/// Wait for `work`, redrawing `draw` (given how long it has taken) as the pulse moves. Esc or
/// Ctrl-C stops waiting: `None`. Keys are read every few milliseconds, apart from the redraw,
/// and once more when `work` ends, so a stop pressed just before the answer still counts and
/// never reaches the shell afterwards.
pub async fn wait_with_pulse<T>(surface: &mut dyn Surface, motion: Motion, work: impl std::future::Future<Output = T>, draw: &dyn Fn(Duration, usize) -> Frame) -> Option<T> {
    let started = Instant::now();
    let tick = if motion.is_still() { STILL_TICK } else { PULSE_TICK };
    let mut drawn: Option<Instant> = None;
    tokio::pin!(work);
    loop {
        if drawn.is_none_or(|at| at.elapsed() >= tick) {
            surface.show(&draw(started.elapsed(), surface.width()));
            drawn = Some(Instant::now());
        }
        let done = tokio::select! {
            done = &mut work => Some(done),
            _ = tokio::time::sleep(KEY_POLL) => None,
        };
        if stop_pressed(surface) {
            return None;
        }
        if done.is_some() {
            return done;
        }
    }
}

/// Read every key waiting: whether one of them was Esc or Ctrl-C. A resize is passed on.
fn stop_pressed(surface: &mut dyn Surface) -> bool {
    let mut stop = false;
    while event::poll(Duration::ZERO).unwrap_or(false) {
        match event::read() {
            Ok(Event::Key(key)) if key.kind != KeyEventKind::Release && (key.code == KeyCode::Esc || (control(&key) && key.code == KeyCode::Char('c'))) => stop = true,
            Ok(Event::Resize(..)) => surface.resized(),
            _ => {}
        }
    }
    stop
}

/// One key, for a yes or no: `true` for `y`, `false` for anything that means no (Enter alone
/// included, so no is what a stray Enter does).
pub fn read_yes(surface: &mut dyn Surface, draw: &dyn Fn(usize) -> Frame) -> std::io::Result<bool> {
    loop {
        surface.show(&draw(surface.width()));
        match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Char('y' | 'Y') if !control(&key) => return Ok(true),
                KeyCode::Char('n' | 'N') | KeyCode::Enter | KeyCode::Esc => return Ok(false),
                KeyCode::Char('c' | 'd') if control(&key) => return Ok(false),
                _ => {}
            },
            Event::Resize(..) => surface.resized(),
            _ => {}
        }
    }
}

/// Print rows to standard error, one per line.
pub fn print_rows(rows: &[String]) {
    let mut text = rows.join("\n");
    text.push('\n');
    emit(&text);
}

/// The look for standard error: colour as the environment and `--no-color` say.
pub fn err_look(no_color: bool) -> Look {
    Look::new(if no_color { crate::render::Style::off() } else { crate::render::Style::detect(crate::render::stderr_is_tty()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_back_up_is_the_row_count_while_the_rows_fit() {
        let widths = [72, 50, 72, 30];
        assert_eq!(lines_to_cursor(&widths, 2, 10, 100), 2);
        assert_eq!(lines_to_cursor(&widths, 3, 30, 72), 3, "a cursor just past the last character stays on its line");
        assert_eq!(lines_to_cursor(&[72], 0, 72, 72), 0, "a row that fills the line exactly keeps the cursor on it");
        assert_eq!(lines_to_cursor(&[], 0, 0, 80), 0);
    }

    #[test]
    fn a_narrower_window_counts_the_lines_each_row_was_rewrapped_over() {
        let widths = [72, 50, 0, 72, 30];
        assert_eq!(lines_to_cursor(&widths, 4, 5, 40), 2 + 2 + 1 + 2, "72 and 50 take two lines of 40, an empty row one");
        assert_eq!(lines_to_cursor(&widths, 3, 45, 40), 2 + 2 + 1 + 1, "the cursor is on the second line of its own row");
        assert_eq!(lines_to_cursor(&[80], 0, 80, 40), 1, "the end of a row that fills two lines exactly");
    }
}
