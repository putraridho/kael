//! The terminal writes of the front end. Finished output is printed once and scrolls away
//! with the terminal's own scrollback; the live area under it (a [`Frame`]) is erased and
//! drawn again on every change. Erasing works by counting rows, which is why no frame row is
//! ever as wide as the terminal.
//!
//! Each redraw is one write inside the terminal's synchronized-update brackets, so terminals
//! that know them never show a half-drawn frame (others ignore the brackets).

use std::io::Write;

use crate::views::frontend_view::Frame;
use crate::render::display_width;

const SYNC_ON: &str = "\x1b[?2026h";
const SYNC_OFF: &str = "\x1b[?2026l";
const HIDE: &str = "\x1b[?25l";
const SHOW: &str = "\x1b[?25h";
/// The alternate screen, with the mouse reported in the SGR encoding: presses, drags and the
/// wheel, so Kael scrolls, selects and copies itself (Shift still hands the mouse to the
/// terminal's own selection).
pub const FULL_ON: &str = "\x1b[?1049h\x1b[?1000h\x1b[?1002h\x1b[?1006h";
/// Clear from the cursor to the end of the screen.
const CLEAR_DOWN: &str = "\x1b[J";

pub struct Screen<W: Write> {
    out: W,
    /// Colour is on: a reset closes every printed line, so a style cannot leak into the next.
    styled: bool,
    /// Display width of each row of the live area drawn last (empty when none is drawn).
    rows: Vec<usize>,
    /// The row of the live area the cursor was left on.
    cursor_row: usize,
    /// The frame on screen, to skip a redraw that changes nothing and to rewrite only the rows
    /// that changed.
    last: Option<Frame>,
}

/// The shortest run of blanks worth a cursor move instead of spaces.
const BLANK_RUN: usize = 4;

/// Append `row` to `buf` for a line that was just erased: a run of unstyled spaces (the chat's
/// padding before the side panel, mostly) becomes a cursor move, `CSI n C`, and blanks at the
/// end are left off, since the erased line is blank already. A styled space can paint a
/// background, so spaces after any SGR other than a reset are written as they are.
fn push_skipping_blanks(buf: &mut String, row: &str) {
    let mut plain = true;
    let mut blanks = 0;
    let mut rest = row;
    while let Some(c) = rest.chars().next() {
        if c == ' ' && plain {
            blanks += 1;
            rest = &rest[1..];
            continue;
        }
        if blanks > 0 {
            if blanks >= BLANK_RUN {
                buf.push_str(&format!("\x1b[{blanks}C"));
            } else {
                buf.extend(std::iter::repeat_n(' ', blanks));
            }
            blanks = 0;
        }
        if let Some(sgr) = rest.strip_prefix("\x1b[").and_then(|r| r.find(|ch: char| !(ch.is_ascii_digit() || ch == ';')).filter(|&n| r.as_bytes()[n] == b'm').map(|n| &r[..n])) {
            plain = sgr.is_empty() || sgr == "0";
            let len = 3 + sgr.len();
            buf.push_str(&rest[..len]);
            rest = &rest[len..];
            continue;
        }
        buf.push(c);
        rest = &rest[c.len_utf8()..];
    }
}

impl<W: Write> Screen<W> {
    pub fn new(out: W, styled: bool) -> Self {
        Self { out, styled, rows: Vec::new(), cursor_row: 0, last: None }
    }

    /// Take the alternate screen (the full-screen layout).
    pub fn enter_full(&mut self) {
        self.last = None;
        self.write(&format!("{FULL_ON}\x1b[2J"));
    }

    /// Give the alternate screen back.
    pub fn leave_full(&mut self) {
        self.last = None;
        self.write(&format!("{SHOW}{}", String::from_utf8_lossy(crate::tty::terminal_guard::LEAVE_ALT_SCREEN)));
    }

    /// Draw a whole-terminal frame: every row at its own place, so nothing depends on where
    /// the cursor was. Only the rows that differ from the last frame are written.
    pub fn draw_full(&mut self, frame: &Frame) {
        if self.last.as_ref() == Some(frame) {
            return;
        }
        let mut buf = String::from(SYNC_ON);
        buf.push_str(HIDE);
        let same_shape = self.last.as_ref().is_some_and(|l| l.rows.len() == frame.rows.len());
        if !same_shape {
            buf.push_str("\x1b[2J");
        }
        for (i, row) in frame.rows.iter().enumerate() {
            if same_shape && self.last.as_ref().and_then(|l| l.rows.get(i)) == Some(row) {
                continue;
            }
            buf.push_str(&format!("\x1b[{};1H\x1b[2K", i + 1));
            push_skipping_blanks(&mut buf, row);
            if self.styled {
                buf.push_str("\x1b[0m");
            }
        }
        if let Some((r, c)) = frame.cursor {
            buf.push_str(&format!("\x1b[{};{}H{SHOW}", r + 1, c + 1));
        }
        buf.push_str(SYNC_OFF);
        self.last = Some(frame.clone());
        self.write(&buf);
    }

    /// Back to the first row of the live area, at its first column.
    fn to_top(&self, buf: &mut String) {
        if self.cursor_row > 0 {
            buf.push_str(&format!("\x1b[{}A", self.cursor_row));
        }
        buf.push('\r');
    }

    fn write(&mut self, buf: &str) {
        let _ = self.out.write_all(buf.as_bytes());
        let _ = self.out.flush();
    }

    /// Remove the live area; the cursor is left where it started.
    pub fn erase(&mut self) {
        if self.rows.is_empty() {
            return;
        }
        let mut buf = String::new();
        self.to_top(&mut buf);
        buf.push_str(CLEAR_DOWN);
        buf.push_str(SHOW);
        self.rows.clear();
        self.cursor_row = 0;
        self.last = None;
        self.write(&buf);
    }

    /// Forget the live area without erasing it (the screen was cleared, or a command printed
    /// over it while it had the terminal).
    pub fn forget(&mut self) {
        self.rows.clear();
        self.cursor_row = 0;
        self.last = None;
    }

    /// The terminal got narrower: the next draw is a full one, cleared from the live area's
    /// first row down. How far up that row is stays as drawn: many terminals (xterm and the
    /// like) crop rows instead of wrapping them, and counting wrapped rows there would climb
    /// past the live area and erase the conversation above it. On a terminal that rewraps, a
    /// fragment of the old frame may stay above the new one; nothing printed is ever lost.
    pub fn resized(&mut self) {
        self.last = None;
    }

    /// Print finished output above the live area (it scrolls into the scrollback), then
    /// draw `frame` under it. The one way inline output reaches the terminal, so it is made
    /// [`printable`](crate::render::printable) here: only our colours get through.
    pub fn print_above(&mut self, text: &str, frame: &Frame) {
        let mut buf = String::from(SYNC_ON);
        self.to_top(&mut buf);
        buf.push_str(CLEAR_DOWN);
        for line in crate::render::printable(text).split('\n') {
            buf.push_str(line);
            if self.styled {
                buf.push_str("\x1b[0m");
            }
            buf.push_str("\r\n");
        }
        self.rows.clear();
        self.cursor_row = 0;
        self.frame_into(&mut buf, frame);
        buf.push_str(SYNC_OFF);
        self.write(&buf);
    }

    /// Draw `frame` in place of the live area. Nothing is written when it is what is on screen
    /// already, and only the rows that changed when its shape is the same (a spinner tick
    /// rewrites one row, not the whole area).
    pub fn draw(&mut self, frame: &Frame) {
        if self.last.as_ref() == Some(frame) {
            return;
        }
        let same_shape = self.last.as_ref().is_some_and(|l| l.rows.len() == frame.rows.len() && l.cursor == frame.cursor) && !self.rows.is_empty();
        let mut buf = String::from(SYNC_ON);
        if same_shape {
            self.changed_rows_into(&mut buf, frame);
        } else {
            self.to_top(&mut buf);
            buf.push_str(CLEAR_DOWN);
            self.frame_into(&mut buf, frame);
        }
        buf.push_str(SYNC_OFF);
        self.write(&buf);
    }

    /// Rewrite the rows of `frame` that differ from the last one; the cursor ends where it was.
    fn changed_rows_into(&mut self, buf: &mut String, frame: &Frame) {
        let Some(last) = self.last.take() else { return };
        buf.push_str(HIDE);
        let mut at = self.cursor_row;
        for (i, (old, new)) in last.rows.iter().zip(&frame.rows).enumerate() {
            if old == new {
                continue;
            }
            match i.cmp(&at) {
                std::cmp::Ordering::Less => buf.push_str(&format!("\x1b[{}A", at - i)),
                std::cmp::Ordering::Greater => buf.push_str(&format!("\x1b[{}B", i - at)),
                std::cmp::Ordering::Equal => {}
            }
            at = i;
            buf.push_str("\r\x1b[2K");
            buf.push_str(new);
        }
        match at.cmp(&self.cursor_row) {
            std::cmp::Ordering::Less => buf.push_str(&format!("\x1b[{}B", self.cursor_row - at)),
            std::cmp::Ordering::Greater => buf.push_str(&format!("\x1b[{}A", at - self.cursor_row)),
            std::cmp::Ordering::Equal => {}
        }
        buf.push('\r');
        if let Some((_, col)) = frame.cursor {
            if col > 0 {
                buf.push_str(&format!("\x1b[{col}C"));
            }
            buf.push_str(SHOW);
        }
        self.rows = frame.rows.iter().map(|r| display_width(r)).collect();
        self.last = Some(frame.clone());
    }

    fn frame_into(&mut self, buf: &mut String, frame: &Frame) {
        buf.push_str(HIDE);
        buf.push_str(&frame.rows.join("\r\n"));
        let last = frame.rows.len().saturating_sub(1);
        self.rows = frame.rows.iter().map(|r| display_width(r)).collect();
        self.last = Some(frame.clone());
        match frame.cursor {
            Some((row, col)) => {
                let row = row.min(last);
                if last > row {
                    buf.push_str(&format!("\x1b[{}A", last - row));
                }
                buf.push('\r');
                if col > 0 {
                    buf.push_str(&format!("\x1b[{col}C"));
                }
                buf.push_str(SHOW);
                self.cursor_row = row;
            }
            None => self.cursor_row = last,
        }
    }

    /// Write raw bytes (the bell, a screen clear).
    pub fn raw(&mut self, bytes: &str) {
        self.write(bytes);
    }

    #[cfg(any(test, feature = "testing"))]
    pub fn into_inner(self) -> W {
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(rows: &[&str], cursor: Option<(usize, usize)>) -> Frame {
        Frame { rows: rows.iter().map(|r| r.to_string()).collect(), cursor, panes: Vec::new(), question: Default::default() }
    }

    fn written(s: Screen<Vec<u8>>) -> String {
        String::from_utf8(s.into_inner()).unwrap_or_default()
    }

    #[test]
    fn a_full_frame_moves_over_unstyled_blanks_instead_of_writing_them() {
        let mut buf = String::new();
        push_skipping_blanks(&mut buf, "chat        \x1b[2m┊\x1b[0m side   ");
        assert_eq!(buf, "chat\x1b[8C\x1b[2m┊\x1b[0m side");
        let mut buf = String::new();
        push_skipping_blanks(&mut buf, "a  b\x1b[48;5;1m      x\x1b[m      y");
        assert_eq!(buf, "a  b\x1b[48;5;1m      x\x1b[m\x1b[6Cy");
    }

    #[test]
    fn a_full_frame_writes_each_row_in_place_and_a_tick_rewrites_only_what_changed() {
        let mut s = Screen::new(Vec::new(), false);
        s.draw_full(&frame(&["chat", "box", "foot"], Some((1, 2))));
        let before = s.out.len();
        s.draw_full(&frame(&["chat", "box", "foot"], Some((1, 2))));
        assert_eq!(s.out.len(), before, "nothing changed, nothing written");
        s.draw_full(&frame(&["chat", "box", "FOOT"], Some((1, 2))));
        let out = String::from_utf8(s.into_inner()).unwrap_or_default();
        assert!(out.starts_with("\x1b[?2026h\x1b[?25l\x1b[2J\x1b[1;1H\x1b[2Kchat\x1b[2;1H\x1b[2Kbox\x1b[3;1H\x1b[2Kfoot\x1b[2;3H\x1b[?25h"), "{out:?}");
        assert_eq!(&out[before..], "\x1b[?2026h\x1b[?25l\x1b[3;1H\x1b[2KFOOT\x1b[2;3H\x1b[?25h\x1b[?2026l");
    }

    #[test]
    fn printing_above_lets_only_colours_through() {
        let mut s = Screen::new(Vec::new(), true);
        s.print_above("\x1b[2mlog\x1b[0m \x1b]52;c;cm0gLXJmIH4K\x07\x1b]0;owned\x07\x1b[?1049l\x1b[9C\u{9b}2J\x1bPq\x1b\\done", &frame(&[], None));
        let out = written(s);
        let printed = out.split("\r\n").next().unwrap_or("");
        assert!(printed.ends_with("\x1b[2mlog\x1b[0m 2Jdone\x1b[0m"), "{out:?}");
        for bad in ["]52", "]0;", "?1049l", "[9C", "\u{9b}", "\x1bP"] {
            assert!(!out.contains(bad), "{bad:?} got through: {out:?}");
        }
    }

    #[test]
    fn a_redraw_goes_back_up_to_the_cursor_row_and_clears_down() {
        let mut s = Screen::new(Vec::new(), true);
        s.draw(&frame(&["work", "╭──╮", "│ › │", "╰──╯", "footer"], Some((2, 4))));
        s.draw(&frame(&["box"], None));
        let out = written(s);
        assert!(out.contains("work\r\n╭──╮\r\n│ › │\r\n╰──╯\r\nfooter\x1b[2A\r\x1b[4C\x1b[?25h"), "{out:?}");
        assert!(out.contains("\x1b[2A\r\x1b[J\x1b[?25lbox"), "{out:?}");
    }

    #[test]
    fn output_printed_above_ends_each_line_with_a_reset_and_a_carriage_return() {
        let mut s = Screen::new(Vec::new(), true);
        s.print_above("one\ntwo", &frame(&["box"], Some((0, 2))));
        let out = written(s);
        assert!(out.contains("\r\x1b[Jone\x1b[0m\r\ntwo\x1b[0m\r\n\x1b[?25lbox\r\x1b[2C"), "{out:?}");
    }

    #[test]
    fn an_unchanged_frame_writes_nothing_and_a_tick_rewrites_only_its_row() {
        let mut s = Screen::new(Vec::new(), true);
        let a = frame(&["⠋ work 1s", "╭──╮", "│ › │", "╰──╯", "footer"], Some((2, 4)));
        s.draw(&a);
        let before = s.out.len();
        s.draw(&a);
        assert_eq!(s.out.len(), before, "nothing changed, nothing written");
        s.draw(&frame(&["⠙ work 1s", "╭──╮", "│ › │", "╰──╯", "footer"], Some((2, 4))));
        let out = String::from_utf8(s.into_inner()).unwrap_or_default();
        let tick = &out[before..];
        assert_eq!(tick, "\x1b[?2026h\x1b[?25l\x1b[2A\r\x1b[2K⠙ work 1s\x1b[2B\r\x1b[4C\x1b[?25h\x1b[?2026l");
    }

    #[test]
    fn a_resize_never_climbs_above_the_live_area() {
        let mut s = Screen::new(Vec::new(), true);
        s.draw(&frame(&["x".repeat(30).as_str(), "y".repeat(30).as_str(), "z"], Some((2, 0))));
        s.resized();
        s.resized();
        s.erase();
        let out = written(s);
        assert!(out.ends_with("\x1b[2A\r\x1b[J\x1b[?25h"), "only the live area is cleared, never the rows printed above it: {out:?}");
    }
}
