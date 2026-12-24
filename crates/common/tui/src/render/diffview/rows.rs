use super::blocks::{blocks_of, Block, Cell};
use super::paint::{marker, num, paint_text, tinted};
use kael_changes::domain::diff_parse::{Hunk, LineKind};
use crate::render::highlight::{Lang, LineState};
use crate::render::look::Look;
use crate::render::width::{display_width, pad_to_width, truncate_to_width};

/// One diff row in the unified layout: `42 - text`. A removed line carries its old number,
/// every other line its new one; the text is tinted for a change.
fn unified_row(number: u32, kind: LineKind, text: &str, w: usize, lk: &Look, width: usize) -> String {
    let lead = format!("{} {} ", num(Some(number), w, lk), marker(kind, lk));
    let cols = width.saturating_sub(display_width(&lead));
    let line = format!("{lead}{}", tinted(text, kind, cols, lk));
    truncate_to_width(line.trim_end(), width)
}

/// The rows of one hunk, unified.
pub(super) fn unified_rows(hunk: &Hunk, lang: Option<Lang>, w: usize, lk: &Look, width: usize) -> Vec<String> {
    let mut state = LineState::default();
    let mut rows = Vec::new();
    for block in blocks_of(hunk) {
        match block {
            Block::Same { new, text, .. } => {
                let t = paint_text(&text, None, LineKind::Context, lang, &mut state, lk);
                rows.push(unified_row(new, LineKind::Context, &t, w, lk, width));
            }
            Block::Change { removed, added } => {
                for c in removed.iter().chain(&added) {
                    let t = paint_text(&c.text, c.pieces.as_deref(), c.kind, lang, &mut state, lk);
                    rows.push(unified_row(c.number, c.kind, &t, w, lk, width));
                }
            }
        }
    }
    rows
}

/// One half of a side-by-side row, exactly `half` columns wide.
fn half_cell(number: Option<u32>, kind: LineKind, text: &str, w: usize, half: usize, lk: &Look) -> String {
    let body = match number {
        None => String::new(),
        Some(_) => {
            let lead = format!("{} {} ", num(number, w, lk), marker(kind, lk));
            let cols = half.saturating_sub(display_width(&lead));
            format!("{lead}{}", tinted(text, kind, cols, lk))
        }
    };
    pad_to_width(&truncate_to_width(&body, half), half)
}

/// The rows of one hunk, side by side: old on the left, new on the right.
pub(super) fn split_rows(hunk: &Hunk, lang: Option<Lang>, w: usize, lk: &Look, width: usize) -> Vec<String> {
    let half = (width.saturating_sub(3) / 2).max(1);
    let sep = format!(" {} ", lk.rule_ink("│"));
    let mut state = LineState::default();
    let mut rows = Vec::new();
    let mut row = |l: String, r: String| rows.push(format!("{l}{sep}{r}").trim_end().to_string());
    for block in blocks_of(hunk) {
        match block {
            Block::Same { old, new, text } => {
                let t = paint_text(&text, None, LineKind::Context, lang, &mut state, lk);
                row(
                    half_cell(Some(old), LineKind::Context, &t, w, half, lk),
                    half_cell(Some(new), LineKind::Context, &t, w, half, lk),
                );
            }
            Block::Change { removed, added } => {
                for i in 0..removed.len().max(added.len()) {
                    let mut side = |c: Option<&Cell>| match c {
                        Some(c) => {
                            let t = paint_text(&c.text, c.pieces.as_deref(), c.kind, lang, &mut state, lk);
                            half_cell(Some(c.number), c.kind, &t, w, half, lk)
                        }
                        None => half_cell(None, LineKind::Context, "", w, half, lk),
                    };
                    let l = side(removed.get(i));
                    let r = side(added.get(i));
                    row(l, r);
                }
            }
        }
    }
    rows
}
