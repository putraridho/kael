use super::word_diff::Piece;
use kael_changes::domain::diff_parse::{FileDiff, LineKind};
use crate::render::highlight::{highlight_line, Lang, LineState};
use crate::render::look::Look;
use crate::render::width::{display_width, truncate_to_width};

/// Widest a diff line's tint runs (its text, after the number and the mark): past this the
/// band would stretch across a wide terminal and read as a filled row.
const TINT_COLS: usize = 80;

pub(super) fn lang_of(path: &str) -> Option<Lang> {
    path.rsplit_once('.')
        .and_then(|(_, ext)| Lang::from_info(ext))
}

/// The text of a cell. Unchanged lines are syntax-coloured when the language is known.
/// Changed lines are left plain for [`tinted`] to colour as their side, with the words that
/// differ from the paired line set in bold; the highlighter still reads them so the state
/// it carries (an open comment, a string) stays right for the lines after.
pub(super) fn paint_text(
    cell_text: &str,
    pieces: Option<&[Piece]>,
    kind: LineKind,
    lang: Option<Lang>,
    state: &mut LineState,
    lk: &Look,
) -> String {
    let style = lk.style;
    if !style.enabled {
        return cell_text.to_string();
    }
    let highlighted = lang.map(|l| highlight_line(l, cell_text, state, lk));
    if kind == LineKind::Context {
        return highlighted.unwrap_or_else(|| cell_text.to_string());
    }
    match pieces {
        Some(pieces) => pieces.iter().map(|p| if p.changed { style.bold(&p.text) } else { p.text.clone() }).collect(),
        None => cell_text.to_string(),
    }
}

/// A painted line's text cut to `cols`; a changed line on its side's tint (look's
/// `del_line`/`add_line`), the tint run to a common edge so a change reads as one band.
pub(super) fn tinted(text: &str, kind: LineKind, cols: usize, lk: &Look) -> String {
    let body = truncate_to_width(text, cols);
    let band = |s: &str| {
        let pad = " ".repeat(cols.min(TINT_COLS).saturating_sub(display_width(s)));
        format!("{s}{pad}")
    };
    match kind {
        _ if !lk.style.enabled => body,
        LineKind::Removed => lk.del_line(&band(&body)),
        LineKind::Added => lk.add_line(&band(&body)),
        _ => body,
    }
}

/// The `-`/`+` beside the number, faint: the tint carries the colour, the mark the meaning.
pub(super) fn marker(kind: LineKind, lk: &Look) -> String {
    match kind {
        LineKind::Added => lk.faint("+"),
        LineKind::Removed => lk.faint("-"),
        _ => " ".to_string(),
    }
}

pub(super) fn num(n: Option<u32>, w: usize, lk: &Look) -> String {
    lk.faint(&format!("{:>w$}", n.map_or(String::new(), |n| n.to_string())))
}

fn digits(n: u32) -> usize {
    n.max(1).to_string().len()
}

/// Width of the line-number column for a file: the widest number any hunk reaches.
pub(super) fn number_width(file: &FileDiff) -> usize {
    let top = file
        .hunks
        .iter()
        .map(|h| (h.old_start + h.lines.len() as u32).max(h.new_start + h.lines.len() as u32))
        .max()
        .unwrap_or(1);
    digits(top)
}
