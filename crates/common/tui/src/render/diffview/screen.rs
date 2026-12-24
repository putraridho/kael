//! The `/diff` screen around the diff itself: the `CHANGES` header with the totals, the file
//! list, the changes grouped `BY TURN`, then the diff and the keys that act on it.

use super::{render_diff, DiffOpts};
use kael_changes::domain::diff_parse::FileDiff;
use crate::render::changes::line_counts;
use crate::render::look::{header, keys, list_row, section, Look};
use crate::render::style::Style;
use crate::render::width::{clamp_width, display_width, pad_to_width, truncate_to_width};

/// One turn's line in the `BY TURN` list: its number, the files it touched (already
/// worded, `a.rs, b.rs and 2 more`) and its line counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnRow {
    pub number: usize,
    pub files: String,
    pub added: usize,
    pub removed: usize,
}

/// What `/diff` shows: which changes (`last turn`, `turn 2`, `this session`), the files'
/// diffs, and the turns to list (newest first; empty for none).
#[derive(Debug, Clone, Copy)]
pub struct ChangesView<'a> {
    pub scope: &'a str,
    pub files: &'a [FileDiff],
    pub turns: &'a [TurnRow],
}

use crate::render::text::plural;

/// `CHANGES ── this session · 3 files · +54 −13 ─────`, the counts coloured.
pub fn changes_title(view: &ChangesView<'_>, lk: &Look, width: usize) -> String {
    let added: usize = view.files.iter().map(FileDiff::added).sum();
    let removed: usize = view.files.iter().map(FileDiff::removed).sum();
    let mut what = format!("{} · {}", view.scope, plural(view.files.len(), "file", "files"));
    let counts = line_counts(added, removed, lk);
    if !counts.is_empty() {
        what.push_str(" · ");
        what.push_str(&counts);
    }
    header("changes", &[&what], "", width, lk)
}

/// The files, the `selected` one marked `▸`, each with its counts aligned.
pub fn file_list(files: &[FileDiff], selected: usize, lk: &Look, width: usize) -> Vec<String> {
    let path_w = files.iter().map(|f| display_width(&f.path)).max().unwrap_or(0).min(width.saturating_sub(14).max(8));
    files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let path = pad_to_width(&truncate_to_width(&f.path, path_w), path_w);
            list_row(i == selected, &format!("{path}  {}", line_counts(f.added(), f.removed(), lk)), width, lk).trim_end().to_string()
        })
        .collect()
}

/// `BY TURN ───` and one row per turn: `3  importer.rs  +18 −4`.
pub fn by_turn(turns: &[TurnRow], lk: &Look, width: usize) -> Vec<String> {
    let num_w = turns.iter().map(|t| t.number.to_string().len()).max().unwrap_or(1);
    let mut rows = vec![section("by turn", "", width, lk)];
    rows.extend(turns.iter().map(|t| {
        let row = format!(
            "  {}  {}  {}",
            lk.secondary(&format!("{:<num_w$}", t.number)),
            lk.secondary(&t.files),
            line_counts(t.added, t.removed, lk)
        );
        truncate_to_width(row.trim_end(), width)
    }));
    rows
}

/// The whole `/diff` output: header, file list, `BY TURN` (when there are turns), the diff,
/// and the keys. Plain text with colour off; no row wider than `opts.width`.
pub fn render_changes(view: &ChangesView<'_>, opts: &DiffOpts, style: Style) -> String {
    let lk = Look::new(style);
    let width = clamp_width(opts.width);
    let mut rows = vec![changes_title(view, &lk, width), String::new()];
    rows.extend(file_list(view.files, 0, &lk, width));
    if !view.turns.is_empty() {
        rows.push(String::new());
        rows.extend(by_turn(view.turns, &lk, width));
    }
    rows.push(String::new());
    rows.push(render_diff(view.files, opts, style));
    rows.push(String::new());
    let layout = if opts.split() { ("/diff --unified", "one column") } else { ("/diff --split", "side by side") };
    rows.push(keys(&[layout, ("/diff --review", "review it"), ("/undo", "undo the last turn")], width, &lk));
    rows.join("\n")
}
