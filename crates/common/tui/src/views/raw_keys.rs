//! The terminal side of the pickers (`/resume`, `/mcp`): raw key input and a block of lines
//! redrawn in place. The pickers themselves are plain state; this is the only part that
//! touches the terminal.

use std::io::Write;

/// What one wait for keys gave.
pub enum Read {
    /// Bytes from the terminal: one escape sequence whole, or typed or pasted text.
    Bytes(Vec<u8>),
    /// Nothing arrived in time.
    Timeout,
    /// The terminal is gone (end of input or a read error).
    Closed,
}

/// The terminal in raw mode (no echo, no line buffering, no signal keys) while this lives,
/// with stdin locked away from the line editor. Dropping it puts everything back.
#[cfg(unix)]
pub struct RawKeys {
    saved: libc::termios,
    raw: libc::termios,
    _owner: std::sync::MutexGuard<'static, ()>,
}

/// How much one read takes, and all of them for one answer.
#[cfg(unix)]
const BUFFER: usize = 64;
#[cfg(unix)]
const MOST: usize = 64 * 1024;

#[cfg(unix)]
impl RawKeys {
    /// Raw mode on stdin, or `None` when stdin is not a terminal.
    pub fn enter() -> Option<Self> {
        let fd = libc::STDIN_FILENO;
        if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            return None;
        }
        let owner = crate::input::line_editor::approval::STDIN_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: termios is plain data; tcgetattr fills it or fails.
        let mut saved: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut saved) } != 0 {
            return None;
        }
        let mut raw = saved;
        raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG);
        raw.c_cc[libc::VMIN] = 1;
        raw.c_cc[libc::VTIME] = 0;
        // SAFETY: both calls only change the terminal's own state.
        unsafe {
            libc::tcflush(fd, libc::TCIFLUSH);
            libc::tcsetattr(fd, libc::TCSANOW, &raw);
        }
        Some(Self { saved, raw, _owner: owner })
    }

    /// Wait for keys, at most `timeout_ms` (`None`: as long as it takes). An Esc alone is a key
    /// and Esc followed by more is an arrow, so after an Esc at the end it waits a tenth of a
    /// second for the rest, and after a full buffer, which may have cut a key or a letter.
    pub fn read(&self, timeout_ms: Option<i32>) -> Read {
        let fd = libc::STDIN_FILENO;
        if let Some(ms) = timeout_ms {
            let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            // SAFETY: one live pollfd.
            match unsafe { libc::poll(&mut pfd, 1, ms) } {
                0 => return Read::Timeout,
                n if n < 0 => return if interrupted() { Read::Timeout } else { Read::Closed },
                _ => {}
            }
        }
        let mut buf = [0u8; BUFFER];
        // SAFETY: reads at most buf.len() bytes into a live local buffer.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n == 0 {
            return Read::Closed;
        }
        if n < 0 {
            return if interrupted() { Read::Timeout } else { Read::Closed };
        }
        let mut bytes = buf[..n as usize].to_vec();
        let cut = |last: usize, bytes: &[u8]| last == BUFFER || bytes.last() == Some(&0x1b);
        let mut last = n as usize;
        if cut(last, &bytes) {
            let mut quick = self.raw;
            quick.c_cc[libc::VMIN] = 0;
            quick.c_cc[libc::VTIME] = 1;
            // SAFETY: as above.
            unsafe { libc::tcsetattr(fd, libc::TCSANOW, &quick) };
            while cut(last, &bytes) && bytes.len() < MOST {
                // SAFETY: as above, and the read stays inside the buffer.
                let more = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                if more <= 0 {
                    break;
                }
                last = more as usize;
                bytes.extend_from_slice(&buf[..last]);
            }
            // SAFETY: as above.
            unsafe { libc::tcsetattr(fd, libc::TCSANOW, &self.raw) };
        }
        Read::Bytes(bytes)
    }
}

#[cfg(unix)]
impl Drop for RawKeys {
    fn drop(&mut self) {
        // SAFETY: puts back what tcgetattr read.
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.saved) };
    }
}

#[cfg(unix)]
fn interrupted() -> bool {
    std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
}

/// The Windows console, read as key events turned into bytes.
#[cfg(windows)]
pub struct RawKeys {
    _raw: crate::tty::key_bytes::console_keys::RawMode,
    _owner: std::sync::MutexGuard<'static, ()>,
}

#[cfg(windows)]
impl RawKeys {
    /// Raw mode on the console, or `None` when stdin is not a terminal.
    pub fn enter() -> Option<Self> {
        if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            return None;
        }
        let owner = crate::input::line_editor::approval::STDIN_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let raw = crate::tty::key_bytes::console_keys::RawMode::enter()?;
        crate::tty::key_bytes::console_keys::drain();
        Some(Self { _raw: raw, _owner: owner })
    }

    /// Wait for keys, at most `timeout_ms` (`None`: as long as it takes).
    pub fn read(&self, timeout_ms: Option<i32>) -> Read {
        use crate::tty::key_bytes::console_keys::{poll_bytes, Polled};
        use std::time::Duration;
        let slice = Duration::from_millis(timeout_ms.map_or(100, |ms| u64::try_from(ms).unwrap_or(0)));
        loop {
            match poll_bytes(slice) {
                Polled::Bytes(bytes) => return Read::Bytes(bytes),
                Polled::Closed => return Read::Closed,
                Polled::Timeout if timeout_ms.is_some() => return Read::Timeout,
                Polled::Timeout => {}
            }
        }
    }
}

/// Lines drawn below the cursor and redrawn in place; [`Block::clear`] takes them away.
#[derive(Default)]
pub struct Block {
    /// The width of each line that is on the screen.
    drawn: Vec<usize>,
    /// The line and column the cursor was left at; the line after them all when there is no text
    /// to type.
    at: (usize, usize),
}

impl Block {
    /// Replace what was drawn with `lines`.
    pub fn draw(&mut self, lines: &[String]) {
        self.draw_with(lines, None);
    }

    /// [`Block::draw`] with the cursor left at this line and column of them, where text is typed.
    pub fn draw_with(&mut self, lines: &[String], cursor: Option<(usize, usize)>) {
        let mut out = std::io::stdout().lock();
        self.erase(&mut out);
        for line in lines {
            let _ = writeln!(out, "{line}");
        }
        self.at = cursor.filter(|(line, _)| *line < lines.len()).unwrap_or((lines.len(), 0));
        if self.at.0 < lines.len() {
            let _ = write!(out, "\x1b[{}A\r", lines.len() - self.at.0);
        }
        if self.at.1 > 0 {
            let _ = write!(out, "\x1b[{}C", self.at.1);
        }
        let _ = out.flush();
        self.drawn = lines.iter().map(|line| crate::render::display_width(line)).collect();
    }

    /// Take the lines off the screen, leaving the cursor where they started.
    pub fn clear(&mut self) {
        let mut out = std::io::stdout().lock();
        self.erase(&mut out);
        let _ = out.flush();
        *self = Self::default();
    }

    /// Its first row by itself, and then the rest: where the whole screen is erased at once, tmux
    /// and others keep a copy to scroll back to, and a key may stand in it.
    fn erase(&self, out: &mut impl Write) {
        let up = self.above(crate::tty::terminal_guard::width());
        if up > 0 {
            let _ = write!(out, "\x1b[{up}A");
        }
        let _ = write!(out, "{}", if self.drawn.is_empty() { "\r\x1b[J" } else { "\r\x1b[K\x1b[B\x1b[J\x1b[A" });
    }

    /// The rows above the cursor on a screen this wide: a line that no longer fits since it was
    /// drawn takes several.
    fn above(&self, width: usize) -> usize {
        let width = width.max(1);
        self.drawn.iter().take(self.at.0).map(|line| line.div_ceil(width).max(1)).sum::<usize>() + self.at.1 / width
    }
}

#[cfg(test)]
mod tests {
    use super::Block;

    #[test]
    fn a_narrower_window_puts_more_rows_above_the_cursor() {
        let block = Block { drawn: vec![80, 0, 40, 80], at: (4, 0) };
        assert_eq!([block.above(100), block.above(80), block.above(79), block.above(20)], [4, 4, 6, 11]);
        assert_eq!(Block { at: (2, 30), ..block }.above(20), 6);
        assert_eq!(Block::default().above(0), 0);
    }
}
