//! The screen emulator: a tiny terminal that knows what is ON SCREEN, which a plain escape
//! stripper cannot, because it has no width.

/// Marks the second cell of a wide character (an empty cell that prints nothing).
pub(crate) const CONT: char = '\0';

/// A tiny terminal emulator. Printable characters auto-wrap at the terminal width (xterm style:
/// writing in the last column only arms the wrap, the next printable character performs it),
/// `\r`, `\n`, erase-line (`ESC[K`, `ESC[1K`, `ESC[2K`), erase-below (`ESC[J`), cursor moves, and
/// cursor show/hide are applied; SGR and every other sequence are ignored. Rows never scroll
/// away, so a leftover fragment stays visible for the assertions. A resize crops rows, like a
/// terminal that does not reflow.
pub(crate) struct Vt {
    pub cols: usize,
    pub rows: Vec<Vec<char>>,
    row: usize,
    col: usize,
    pending_wrap: bool,
    pub cursor_visible: bool,
    decoder: Utf8Decoder,
    tail: Vec<char>,
}

/// An incremental UTF-8 decoder that replaces invalid bytes, keeping a character split across
/// two reads for the next one.
#[derive(Default)]
struct Utf8Decoder {
    pending: Vec<u8>,
}

impl Utf8Decoder {
    fn decode(&mut self, data: &[u8]) -> String {
        self.pending.extend_from_slice(data);
        let mut out = String::new();
        let mut rest: &[u8] = &self.pending;
        loop {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    rest = &[];
                    break;
                }
                Err(e) => {
                    let (good, bad) = rest.split_at(e.valid_up_to());
                    out.push_str(std::str::from_utf8(good).unwrap_or(""));
                    match e.error_len() {
                        Some(n) => {
                            out.push('\u{fffd}');
                            rest = &bad[n..];
                        }
                        None => {
                            rest = bad;
                            break;
                        }
                    }
                }
            }
        }
        self.pending = rest.to_vec();
        out
    }
}

/// A CSI sequence at `i` (`ESC [ params intermediates final`): its parameters, its intermediate
/// and final characters, and where it ends.
fn csi_at(text: &[char], i: usize) -> Option<(String, String, usize)> {
    if text.get(i + 1) != Some(&'[') {
        return None;
    }
    let mut j = i + 2;
    let start = j;
    while j < text.len() && (text[j].is_ascii_digit() || matches!(text[j], ';' | '?' | '<' | '>' | '=')) {
        j += 1;
    }
    let params: String = text[start..j].iter().collect();
    let tail = j;
    while j < text.len() && (' '..='/').contains(&text[j]) {
        j += 1;
    }
    if j < text.len() && ('@'..='~').contains(&text[j]) {
        let last: String = text[tail..=j].iter().collect();
        return Some((params, last, j + 1));
    }
    None
}

/// An OSC sequence at `i` (`ESC ] text` ended by BEL or `ESC \`): where it ends.
fn osc_at(text: &[char], i: usize) -> Option<usize> {
    if text.get(i + 1) != Some(&']') {
        return None;
    }
    let mut j = i + 2;
    while j < text.len() && text[j] != '\x07' && text[j] != '\x1b' {
        j += 1;
    }
    match text.get(j) {
        Some('\x07') => Some(j + 1),
        Some('\x1b') if text.get(j + 1) == Some(&'\\') => Some(j + 2),
        _ => None,
    }
}

impl Vt {
    pub(crate) fn new(cols: usize) -> Vt {
        Vt { cols, rows: vec![Vec::new()], row: 0, col: 0, pending_wrap: false, cursor_visible: true, decoder: Utf8Decoder::default(), tail: Vec::new() }
    }

    pub(crate) fn feed(&mut self, data: &[u8]) {
        let decoded = self.decoder.decode(data);
        let mut text: Vec<char> = std::mem::take(&mut self.tail);
        text.extend(decoded.chars());
        let mut i = 0;
        while i < text.len() {
            let c = text[i];
            if c == '\x1b' {
                if let Some((params, last, end)) = csi_at(&text, i) {
                    self.csi(&params, &last);
                    i = end;
                    continue;
                }
                if let Some(end) = osc_at(&text, i) {
                    i = end;
                    continue;
                }
                if i + 1 >= text.len() || matches!(text[i + 1], '[' | ']') {
                    self.tail = text[i..].to_vec();
                    return;
                }
                i += 2;
                continue;
            }
            i += 1;
            match c {
                '\r' => {
                    self.col = 0;
                    self.pending_wrap = false;
                }
                '\n' => self.line_feed(),
                '\x08' => {
                    self.col = self.col.saturating_sub(1);
                    self.pending_wrap = false;
                }
                c if (c as u32) < 0x20 => {}
                c => self.put(c),
            }
        }
    }

    /// How many cells `c` takes: 0 for a combining mark, 2 for a wide or fullwidth character.
    pub(crate) fn width_of(c: char) -> usize {
        let u = c as u32;
        if is_combining(u) {
            0
        } else if is_wide(u) {
            2
        } else {
            1
        }
    }

    fn put(&mut self, c: char) {
        let w = Vt::width_of(c);
        if w == 0 {
            return;
        }
        if self.pending_wrap || self.col + w > self.cols {
            self.line_feed();
            self.col = 0;
        }
        let col = self.col;
        let line = &mut self.rows[self.row];
        while line.len() < col {
            line.push(' ');
        }
        let end = (col + w).min(line.len());
        line.drain(col..end);
        let mut cells = vec![c];
        cells.extend(std::iter::repeat_n(CONT, w - 1));
        line.splice(col..col, cells);
        self.col += w;
        if self.col >= self.cols {
            self.col = self.cols - 1;
            self.pending_wrap = true;
        }
    }

    fn line_feed(&mut self) {
        self.pending_wrap = false;
        self.row += 1;
        while self.rows.len() <= self.row {
            self.rows.push(Vec::new());
        }
    }

    fn csi(&mut self, params: &str, last: &str) {
        let nums: Vec<usize> = if params.is_empty() {
            Vec::new()
        } else {
            params.trim_start_matches(['?', '<', '>', '=']).split(';').map(|p| if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) { p.parse().unwrap_or(0) } else { 0 }).collect()
        };
        if params.starts_with(['<', '>', '=']) {
            return;
        }
        let n = match nums.first() {
            Some(&v) if v != 0 => v,
            _ => 1,
        };
        let col = self.col;
        if params.starts_with('?') {
            if last == "l" && nums.contains(&25) {
                self.cursor_visible = false;
            } else if last == "h" && nums.contains(&25) {
                self.cursor_visible = true;
            }
            return;
        }
        match last {
            "K" => {
                let mode = nums.first().copied().unwrap_or(0);
                let line = &mut self.rows[self.row];
                match mode {
                    0 => line.truncate(col),
                    1 => {
                        let count = (col + 1).min(line.len());
                        line.splice(..count.min(col + 1), std::iter::repeat_n(' ', count));
                    }
                    _ => line.clear(),
                }
                self.pending_wrap = false;
            }
            "J" => {
                let mode = nums.first().copied().unwrap_or(0);
                if mode == 0 {
                    self.rows[self.row].truncate(col);
                    self.rows.truncate(self.row + 1);
                } else if mode == 2 || mode == 3 {
                    self.rows = vec![Vec::new()];
                    self.row = 0;
                    self.col = 0;
                }
                self.pending_wrap = false;
            }
            "C" => {
                self.col = (self.cols - 1).min(self.col + n);
                self.pending_wrap = false;
            }
            "D" => {
                self.col = self.col.saturating_sub(n);
                self.pending_wrap = false;
            }
            "G" => {
                self.col = (self.cols - 1).min(n - 1);
                self.pending_wrap = false;
            }
            "A" => {
                self.row = self.row.saturating_sub(n);
                self.pending_wrap = false;
            }
            "B" => {
                const MAX_ROWS: usize = 4096;
                self.row = self.row.saturating_add(n).min(MAX_ROWS - 1);
                while self.rows.len() <= self.row {
                    self.rows.push(Vec::new());
                }
                self.pending_wrap = false;
            }
            "H" | "f" => {
                const MAX_ROWS: usize = 4096;
                let r = (nums.first().copied().filter(|&v| v > 0).unwrap_or(1) - 1).min(MAX_ROWS - 1);
                let c = nums.get(1).copied().filter(|&v| v > 0).unwrap_or(1) - 1;
                self.row = r;
                while self.rows.len() <= self.row {
                    self.rows.push(Vec::new());
                }
                self.col = c.min(self.cols.saturating_sub(1));
                self.pending_wrap = false;
            }
            _ => {}
        }
    }

    pub(crate) fn resize(&mut self, cols: usize) {
        self.cols = cols;
        for line in &mut self.rows {
            line.truncate(cols);
        }
        self.col = self.col.min(cols - 1);
        self.pending_wrap = false;
    }

    /// The text of one row of cells (a wide character's second cell prints nothing).
    pub(crate) fn text_of(line: &[char]) -> String {
        line.iter().filter(|&&c| c != CONT).collect()
    }

    /// What is on screen: every row since the start, trailing blanks dropped.
    pub(crate) fn screen(&self) -> Vec<String> {
        self.rows.iter().map(|line| Vt::text_of(line).trim_end().to_string()).collect()
    }
}

/// The ranges of characters with a non-zero canonical combining class that a terminal draws over
/// the one before.
fn is_combining(u: u32) -> bool {
    const RANGES: &[(u32, u32)] = &[
        (0x0300, 0x0314),
        (0x0316, 0x0319),
        (0x031c, 0x0320),
        (0x0323, 0x0326),
        (0x0329, 0x0333),
        (0x033d, 0x0344),
        (0x0346, 0x0346),
        (0x034a, 0x034c),
        (0x0350, 0x0352),
        (0x0357, 0x0357),
        (0x035b, 0x035b),
        (0x0363, 0x036f),
        (0x0483, 0x0487),
        (0x0591, 0x05bd),
        (0x05bf, 0x05bf),
        (0x05c1, 0x05c2),
        (0x05c4, 0x05c5),
        (0x05c7, 0x05c7),
        (0x064b, 0x065f),
        (0x0670, 0x0670),
        (0x06d6, 0x06dc),
        (0x06df, 0x06e4),
        (0x06e7, 0x06e8),
        (0x06ea, 0x06ed),
        (0x093c, 0x093c),
        (0x094d, 0x094d),
        (0x0e38, 0x0e3a),
        (0x0e48, 0x0e4b),
        (0x1ab0, 0x1abd),
        (0x1dc0, 0x1dff),
        (0x20d0, 0x20dc),
        (0x20e1, 0x20e1),
        (0x20e5, 0x20f0),
        (0x302a, 0x302f),
        (0x3099, 0x309a),
        (0xfe20, 0xfe2f),
    ];
    RANGES.iter().any(|&(lo, hi)| (lo..=hi).contains(&u))
}

/// The ranges Unicode gives an East Asian width of Wide or Fullwidth.
fn is_wide(u: u32) -> bool {
    const RANGES: &[(u32, u32)] = &[
        (0x1100, 0x115f),
        (0x231a, 0x231b),
        (0x2329, 0x232a),
        (0x23e9, 0x23ec),
        (0x23f0, 0x23f0),
        (0x23f3, 0x23f3),
        (0x25fd, 0x25fe),
        (0x2614, 0x2615),
        (0x2648, 0x2653),
        (0x267f, 0x267f),
        (0x2693, 0x2693),
        (0x26a1, 0x26a1),
        (0x26aa, 0x26ab),
        (0x26bd, 0x26be),
        (0x26c4, 0x26c5),
        (0x26ce, 0x26ce),
        (0x26d4, 0x26d4),
        (0x26ea, 0x26ea),
        (0x26f2, 0x26f3),
        (0x26f5, 0x26f5),
        (0x26fa, 0x26fa),
        (0x26fd, 0x26fd),
        (0x2705, 0x2705),
        (0x270a, 0x270b),
        (0x2728, 0x2728),
        (0x274c, 0x274c),
        (0x274e, 0x274e),
        (0x2753, 0x2755),
        (0x2757, 0x2757),
        (0x2795, 0x2797),
        (0x27b0, 0x27b0),
        (0x27bf, 0x27bf),
        (0x2b1b, 0x2b1c),
        (0x2b50, 0x2b50),
        (0x2b55, 0x2b55),
        (0x2e80, 0x303e),
        (0x3041, 0x33ff),
        (0x3400, 0x4dbf),
        (0x4e00, 0xa4cf),
        (0xa960, 0xa97f),
        (0xac00, 0xd7a3),
        (0xf900, 0xfaff),
        (0xfe10, 0xfe19),
        (0xfe30, 0xfe6f),
        (0xff00, 0xff60),
        (0xffe0, 0xffe6),
        (0x1f004, 0x1f004),
        (0x1f0cf, 0x1f0cf),
        (0x1f18e, 0x1f18e),
        (0x1f191, 0x1f19a),
        (0x1f200, 0x1f320),
        (0x1f32d, 0x1f335),
        (0x1f337, 0x1f37c),
        (0x1f37e, 0x1f393),
        (0x1f3a0, 0x1f3ca),
        (0x1f3cf, 0x1f3d3),
        (0x1f3e0, 0x1f3f0),
        (0x1f3f4, 0x1f3f4),
        (0x1f3f8, 0x1f43e),
        (0x1f440, 0x1f440),
        (0x1f442, 0x1f4fc),
        (0x1f4ff, 0x1f53d),
        (0x1f54b, 0x1f54e),
        (0x1f550, 0x1f567),
        (0x1f57a, 0x1f57a),
        (0x1f595, 0x1f596),
        (0x1f5a4, 0x1f5a4),
        (0x1f5fb, 0x1f64f),
        (0x1f680, 0x1f6c5),
        (0x1f6cc, 0x1f6cc),
        (0x1f6d0, 0x1f6d2),
        (0x1f6d5, 0x1f6d7),
        (0x1f6dc, 0x1f6df),
        (0x1f6eb, 0x1f6ec),
        (0x1f6f4, 0x1f6fc),
        (0x1f7e0, 0x1f7eb),
        (0x1f90c, 0x1f93a),
        (0x1f93c, 0x1f945),
        (0x1f947, 0x1f9ff),
        (0x1fa70, 0x1faff),
        (0x20000, 0x3fffd),
    ];
    RANGES.iter().any(|&(lo, hi)| (lo..=hi).contains(&u))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(vt: &Vt) -> Vec<String> {
        vt.screen()
    }

    #[test]
    fn text_wraps_at_the_width_and_arms_the_wrap_in_the_last_column() {
        let mut vt = Vt::new(5);
        vt.feed(b"abcde");
        assert_eq!(rows(&vt), vec!["abcde"]);
        vt.feed(b"f");
        assert_eq!(rows(&vt), vec!["abcde", "f"]);
    }

    #[test]
    fn carriage_return_and_erase_line_redraw_a_row() {
        let mut vt = Vt::new(20);
        vt.feed(b"first\r\x1b[2Ksecond\x1b[31m!\x1b[0m");
        assert_eq!(rows(&vt), vec!["second!"]);
        vt.feed(b"\r\x1b[Kx");
        assert_eq!(rows(&vt), vec!["x"]);
    }

    #[test]
    fn erase_below_and_cursor_moves_apply() {
        let mut vt = Vt::new(20);
        vt.feed(b"one\r\ntwo\r\nthree");
        vt.feed(b"\x1b[2A\x1b[J");
        assert_eq!(rows(&vt), vec!["one"]);
        vt.feed(b"\x1b[3C>");
        assert_eq!(rows(&vt), vec!["one     >"]);
    }

    #[test]
    fn a_sequence_split_across_two_reads_is_joined_and_osc_is_dropped() {
        let mut vt = Vt::new(20);
        vt.feed(b"a\x1b[3");
        vt.feed(b"1mb\x1b]52;c;QQ==\x07c");
        assert_eq!(rows(&vt), vec!["abc"]);
    }

    #[test]
    fn wide_characters_take_two_cells_and_the_cursor_can_hide() {
        let mut vt = Vt::new(4);
        vt.feed("\u{4e2d}\u{6587}x".as_bytes());
        assert_eq!(rows(&vt), vec!["\u{4e2d}\u{6587}", "x"]);
        vt.feed(b"\x1b[?25l");
        assert!(!vt.cursor_visible);
        vt.feed(b"\x1b[?25h");
        assert!(vt.cursor_visible);
    }

    #[test]
    fn a_resize_crops_rows() {
        let mut vt = Vt::new(10);
        vt.feed(b"abcdefghij");
        vt.resize(4);
        assert_eq!(rows(&vt), vec!["abcd"]);
    }

    #[test]
    fn invalid_utf8_is_replaced_and_a_split_character_is_kept() {
        let mut vt = Vt::new(10);
        let bytes = "\u{25cf}".as_bytes();
        vt.feed(&bytes[..1]);
        vt.feed(&bytes[1..]);
        vt.feed(b"\xffz");
        assert_eq!(rows(&vt), vec!["\u{25cf}\u{fffd}z"]);
    }

    #[test]
    fn cursor_position_places_rows_and_columns() {
        let mut vt = Vt::new(20);
        vt.feed(b"\x1b[2J\x1b[2;1H\x1b[2Ksecond\x1b[1;1H\x1b[2Kfirst\x1b[2;4H!");
        assert_eq!(rows(&vt), vec!["first", "sec!nd"]);
    }
}
