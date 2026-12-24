//! Pure renderers for the agent pillars: the workers panel, nested worker transcript,
//! result cards, timeline and conflict warnings ([`workers`]); the orchestration decision
//! card, plan, phase ribbon, review loop, savings meter and flow diagram ([`orch`]); and
//! the live task list ([`tasks`]).
//!
//! Same conventions as [`crate::render`]: plain facts in, a `String` out (no trailing
//! newline), a disabled [`crate::render::Style`] adds no escape bytes, and colour is never
//! the only cue (every state has a glyph AND a word). Text that came from a model or a
//! worker is cleaned to one plain line first.
//!
//! Only the workers panel and the task list are on a screen today. The orchestration cards
//! (decision, plan approval, review, result and conflict cards, flow diagram) wait for the
//! screens that will answer their keys; until then nothing draws them.


use crate::render::look::{gutter, Look, GUTTER};
use crate::render::{truncate_to_width, MIN_WIDTH};

/// A single plain line from untrusted text: escapes and control characters removed,
/// whitespace runs collapsed.
pub fn clean(s: &str) -> String {
    kael_shared::domain::text::one_line(s)
}

/// `s` cleaned and cut to `width` columns.
pub fn fit(s: &str, width: usize) -> String {
    truncate_to_width(&clean(s), width)
}

pub fn clamp_width(width: usize) -> usize {
    width.max(MIN_WIDTH)
}

/// How many of `cells` a progress meter fills for `done` of `total`: only a finished job
/// fills them all, and a started one fills at least one.
pub fn bar_cells(done: usize, total: usize, cells: usize) -> usize {
    if total == 0 || done == 0 {
        0
    } else if done >= total {
        cells
    } else {
        (done * cells / total).clamp(1, cells.saturating_sub(1))
    }
}

/// The width left for a block's body once it sits under the empty speaker column.
pub fn body_width(width: usize) -> usize {
    width.saturating_sub(GUTTER)
}

/// Painted rows set under an empty speaker column and joined: how the orchestration blocks
/// sit in the transcript, lined up with the speaker's text.
pub fn under_gutter(rows: &[String], width: usize, lk: &Look) -> String {
    let set = gutter("", rows, width, lk);
    rows.iter().zip(set).map(|(r, g)| if r.is_empty() { String::new() } else { g }).collect::<Vec<_>>().join("\n")
}

pub fn usd(v: f64) -> String {
    format!("${v:.2}")
}

pub use crate::render::text::plural;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_cells_show_progress_without_lying_at_the_ends() {
        assert_eq!(bar_cells(0, 5, 5), 0);
        assert_eq!(bar_cells(5, 5, 5), 5);
        assert_eq!(bar_cells(3, 5, 5), 3);
        assert_eq!(bar_cells(4, 5, 5), 4);
        assert_eq!(bar_cells(99, 100, 5), 4, "one short of done never shows full");
        assert_eq!(bar_cells(1, 100, 5), 1, "started shows at least one cell");
        assert_eq!(bar_cells(0, 0, 3), 0);
    }

    #[test]
    fn title_rule_fits_and_under_gutter_leaves_blank_rows_empty() {
        let lk = Look::with(crate::render::Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK);
        use crate::render::look::{caps, titled, Line};
        let t = titled(&lk.decide(&caps("plan")), "3 parts", Line::SECTION, 30, &lk);
        assert_eq!(t, format!("PLAN {} 3 parts", "─".repeat(17)));
        assert_eq!(under_gutter(&[t, String::new()], 37, &lk), format!("       PLAN {} 3 parts\n", "─".repeat(17)));
    }

    #[test]
    fn clean_strips_escapes_and_newlines() {
        assert_eq!(clean("a\x1b[31mb\x1b[0m\n\tc"), "ab c");
    }
}
