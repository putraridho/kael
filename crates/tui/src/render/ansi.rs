//! ANSI escape sequences: telling them from printable text, stripping them, and the
//! few cursor-control strings the status line needs.

/// The SGR reset.
pub(super) const RESET: &str = "\x1b[0m";

pub use kael_shared::domain::text::{segs, Seg};
pub use kael_shared::domain::text::strip_ansi;

/// Split painted text into rows, each standing on its own: a row that ends with colour still
/// open is closed with a reset, and the next row opens with the colour that was open. So a
/// row drawn alone (scrolled into view, padded beside the side panel) neither leaks its
/// colour into what follows nor loses its own.
pub fn split_styled_lines(text: &str) -> Vec<String> {
    let mut rows = Vec::new();
    let mut open: Vec<&str> = Vec::new();
    let mut row = String::new();
    for seg in segs(text) {
        match seg {
            Seg::Ch('\n') => {
                if !open.is_empty() {
                    row.push_str(RESET);
                }
                rows.push(std::mem::take(&mut row));
                row.extend(open.iter().copied());
            }
            Seg::Ch(c) => row.push(c),
            Seg::Esc(e) => {
                row.push_str(e);
                if let Some(params) = e.strip_prefix("\x1b[").and_then(|p| p.strip_suffix('m')) {
                    if params.is_empty() || params == "0" {
                        open.clear();
                    } else {
                        open.push(e);
                    }
                }
            }
        }
    }
    rows.push(row);
    rows
}

/// Erase the current line and return to column 0.
pub fn clear_line() -> &'static str {
    "\r\x1b[2K"
}

/// Move the cursor up one row, keeping its column.
pub fn up_row() -> &'static str {
    "\x1b[1A"
}

pub fn save_cursor() -> &'static str {
    "\x1b7"
}

pub fn restore_cursor() -> &'static str {
    "\x1b8"
}

pub fn hide_cursor() -> &'static str {
    "\x1b[?25l"
}

pub fn show_cursor() -> &'static str {
    "\x1b[?25h"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::display_width;

    #[test]
    fn cursor_escapes() {
        assert_eq!(clear_line(), "\r\x1b[2K");
        assert_eq!(save_cursor(), "\x1b7");
        assert_eq!(restore_cursor(), "\x1b8");
        assert_eq!(hide_cursor(), "\x1b[?25l");
        assert_eq!(show_cursor(), "\x1b[?25h");
        assert_eq!(display_width(&format!("{}x{}", save_cursor(), restore_cursor())), 1);
        assert_eq!(display_width(&format!("{}x{}", hide_cursor(), show_cursor())), 1);
    }

    #[test]
    fn painted_rows_close_their_colour_and_the_next_row_reopens_it() {
        let red = "\x1b[31m";
        let rows = split_styled_lines(&format!("{red}one\ntwo\nthree{RESET} after\nplain"));
        assert_eq!(rows, [format!("{red}one{RESET}"), format!("{red}two{RESET}"), format!("{red}three{RESET} after"), "plain".to_string()]);
        assert_eq!(split_styled_lines("a\nb"), ["a", "b"]);
        assert_eq!(split_styled_lines(""), [""]);
        let bold = "\x1b[1m";
        assert_eq!(split_styled_lines(&format!("{bold}{red}x\ny{RESET}"))[1], format!("{bold}{red}y{RESET}"));
    }
}
