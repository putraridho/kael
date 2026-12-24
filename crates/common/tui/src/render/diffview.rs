//! A diff for reading: line numbers, intra-line (word) highlighting, syntax colour in
//! the hunks, folding of long files, and a side-by-side layout on wide terminals.
//!
//! Input is the parsed diff ([`kael_changes::domain::diff_parse`]); output is plain strings with no
//! trailing newline. A disabled [`Style`] produces zero escape bytes, and no line is
//! wider than the width asked for.

mod blocks;
pub(in crate::render) mod edit_lines;
mod paint;
mod rows;
mod screen;
#[cfg(test)]
mod tests;
pub mod word_diff;

pub use screen::{by_turn, changes_title, file_list, render_changes, ChangesView, TurnRow};

use kael_changes::domain::diff_parse::{FileDiff, Hunk};
use crate::render::changes::line_counts;
use crate::render::look::{dashed, Look};
use crate::render::style::Style;
use crate::render::width::{clamp_width, display_width, truncate_to_width};
use paint::{lang_of, number_width};
use rows::{split_rows, unified_rows};

/// Terminals at least this wide get the side-by-side layout when the layout is `Auto`.
pub const SPLIT_MIN_WIDTH: usize = 110;

/// Body lines of one file shown before the rest is folded, unless told otherwise.
pub const FOLD_AFTER: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Side by side when the width allows it, else unified.
    Auto,
    Unified,
    Split,
}

/// How much of each file to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    /// Everything.
    Open,
    /// This many body lines per file, then a `⋯ N more lines` row.
    After(usize),
    /// Only the file rows: every diff collapsed.
    Collapsed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffOpts {
    pub width: usize,
    pub layout: Layout,
    pub fold: Fold,
}

impl DiffOpts {
    pub fn new(width: usize) -> Self {
        Self {
            width,
            layout: Layout::Auto,
            fold: Fold::After(FOLD_AFTER),
        }
    }

    fn split(&self) -> bool {
        match self.layout {
            Layout::Unified => false,
            Layout::Split => true,
            Layout::Auto => clamp_width(self.width) >= SPLIT_MIN_WIDTH,
        }
    }
}

/// A file's title over its diff: `src/a.rs  +2 −1 ┄┄┄┄┄┄`, the path secondary, the counts
/// coloured, a dashed rule to the edge. `note` (may be empty) follows the path, faint.
fn file_title(path: &str, note: &str, counts: &str, lk: &Look, width: usize) -> String {
    let mut head = lk.secondary(&kael_shared::domain::text::one_line(path));
    if !note.is_empty() {
        head.push_str(&lk.faint(&format!(" · {note}")));
    }
    if !counts.is_empty() {
        head.push_str("  ");
        head.push_str(counts);
    }
    let fill = width.saturating_sub(display_width(&head) + 1);
    if fill >= 3 {
        head.push(' ');
        head.push_str(&dashed(fill, lk));
    }
    truncate_to_width(&head, width)
}

fn file_row(file: &FileDiff, lk: &Look, width: usize) -> String {
    file_title(&file.path, "", &line_counts(file.added(), file.removed(), lk), lk, width)
}

fn fold_row(hidden: usize, lk: &Look, width: usize) -> String {
    let noun = if hidden == 1 { "line" } else { "lines" };
    truncate_to_width(&lk.faint(&format!("  ⋯ {hidden} more {noun} folded (/diff --full to show)")), width)
}

/// Rows for one hunk header: faint, cut to the width.
fn hunk_row(hunk: &Hunk, lk: &Look, width: usize) -> String {
    truncate_to_width(&lk.faint(&hunk.header), width)
}

fn hunk_rows(file: &FileDiff, hunk: &Hunk, opts: &DiffOpts, lk: &Look) -> Vec<String> {
    let width = clamp_width(opts.width);
    let (lang, w) = (lang_of(&file.path), number_width(file));
    let mut rows = vec![hunk_row(hunk, lk, width)];
    rows.extend(if opts.split() {
        split_rows(hunk, lang, w, lk, width)
    } else {
        unified_rows(hunk, lang, w, lk, width)
    });
    rows
}

/// One file: its row, then its hunks, folded as `opts.fold` says.
fn render_file(file: &FileDiff, opts: &DiffOpts, lk: &Look) -> Vec<String> {
    let width = clamp_width(opts.width);
    let mut out = vec![file_row(file, lk, width)];
    if file.hunks.is_empty() {
        out.push(truncate_to_width(&lk.faint("  (no text changes: binary file, rename or mode change)"), width));
        return out;
    }
    let all: Vec<Vec<String>> = file
        .hunks
        .iter()
        .map(|h| hunk_rows(file, h, opts, lk))
        .collect();
    let total: usize = all.iter().map(Vec::len).sum();
    let limit = match opts.fold {
        Fold::Open => total,
        Fold::After(n) => n,
        Fold::Collapsed => 0,
    };
    if limit == 0 {
        out.push(fold_row(total, lk, width));
        return out;
    }
    let mut shown = 0;
    for rows in all {
        for row in rows {
            if shown == limit {
                break;
            }
            out.push(row);
            shown += 1;
        }
    }
    if shown < total {
        out.push(fold_row(total - shown, lk, width));
    }
    out
}

/// A whole diff, one block per file separated by a blank row.
pub fn render_diff(files: &[FileDiff], opts: &DiffOpts, style: Style) -> String {
    let lk = Look::new(style);
    files
        .iter()
        .map(|f| render_file(f, opts, &lk).join("\n"))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// One file's hunks in full, without its title row: what the full-screen viewer scrolls.
pub fn file_body(file: &FileDiff, opts: &DiffOpts, style: Style) -> Vec<String> {
    let open = DiffOpts { fold: Fold::Open, ..*opts };
    render_file(file, &open, &Look::new(style)).split_off(1)
}

/// One hunk of one file, with its file row: what a per-hunk review shows.
pub fn render_hunk(file: &FileDiff, index: usize, opts: &DiffOpts, style: Style) -> Option<String> {
    let hunk = file.hunks.get(index)?;
    let lk = Look::new(style);
    let note = format!("hunk {} of {}", index + 1, file.hunks.len());
    let mut rows = vec![file_title(&file.path, &note, "", &lk, clamp_width(opts.width))];
    rows.extend(hunk_rows(file, hunk, opts, &lk));
    Some(rows.join("\n"))
}
