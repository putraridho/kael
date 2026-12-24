//! An edit as a small diff under its row.

use super::tool::plural;
use crate::render::width::clean;
use crate::render::look::{dashed, Look, GUTTER};
use crate::render::style::Style;
use crate::render::width::{clamp_width, display_width, truncate_to_width};

/// The most lines of an edit shown under it; the rest are counted.
pub const EDIT_PREVIEW_LINES: usize = 6;

/// The lines an edit takes out (`-`, rust on the removed tint) and puts in (`+`, green on
/// the added tint), at most [`EDIT_PREVIEW_LINES`], the rest counted; a whole new file says
/// how long it is.
pub fn edit_preview(removed: &[String], added: &[String], style: Style, width: usize) -> String {
    edit_preview_at(removed, added, None, style, width)
}

/// [`edit_preview`] with the line the change starts at: each row then carries its line number,
/// faint, before the tinted band, so the change reads as a diff at a glance. The `-`/`+` stay,
/// so it reads without colour too. Under the empty speaker gutter, after a head row with the
/// counts set into a dashed rule: `       +2 −1 ┄┄┄┄┄┄`.
pub fn edit_preview_at(removed: &[String], added: &[String], start: Option<usize>, style: Style, width: usize) -> String {
    edit_preview_in(removed, added, start, &Look::new(style), width)
}

pub(crate) fn edit_preview_in(removed: &[String], added: &[String], start: Option<usize>, lk: &Look, width: usize) -> String {
    let width = clamp_width(width);
    let indent = " ".repeat(GUTTER);
    let head = if removed.is_empty() {
        lk.faint(&format!("new file, {}", plural(added.len(), "line", "lines")))
    } else {
        format!("{} {}", lk.added(&format!("+{}", added.len())), lk.alert(&format!("−{}", removed.len())))
    };
    let fill = width.saturating_sub(GUTTER + display_width(&head) + 1);
    let mut rows = vec![truncate_to_width(&format!("{indent}{head} {}", dashed(fill, lk)), width)];
    let number_w = start.map_or(0, |s| (s + removed.len().max(added.len())).to_string().len());
    let numbered = |n: usize| if number_w == 0 { String::new() } else { format!("{} ", lk.faint(&format!("{n:>number_w$}"))) };
    let band_w = width.saturating_sub(GUTTER + if number_w == 0 { 0 } else { number_w + 1 });
    let shown: Vec<(bool, String, usize)> = removed
        .iter()
        .enumerate()
        .map(|(i, l)| (false, format!("- {}", clean(l)), i))
        .chain(added.iter().enumerate().map(|(i, l)| (true, format!("+ {}", clean(l)), i)))
        .collect();
    let total = shown.len();
    for (is_added, text, i) in shown.into_iter().take(EDIT_PREVIEW_LINES) {
        let n = numbered(start.unwrap_or(0) + i);
        let body = truncate_to_width(&text, band_w);
        let pad = if lk.style.enabled { " ".repeat(band_w.saturating_sub(display_width(&body))) } else { String::new() };
        let band = format!("{body}{pad}");
        let band = if is_added { lk.add_line(&band) } else { lk.del_line(&band) };
        rows.push(format!("{indent}{n}{band}"));
    }
    if total > EDIT_PREVIEW_LINES {
        rows.push(truncate_to_width(&format!("{indent}{}", lk.faint(&format!("… {} more lines · /diff after the turn", total - EDIT_PREVIEW_LINES))), width));
    }
    rows.join("\n")
}
