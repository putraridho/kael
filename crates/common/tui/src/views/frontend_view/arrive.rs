//! How the team and the plans move when they change (see [`crate::render::motion`]): a new
//! worker's row flashes once and inks in, a row whose state changed inks in again, a worker ready
//! to review blinks its mark twice, a plan that hits its limit blinks three times, a plan meter
//! moves a dot at a time, a side-panel section draws its rule as it appears, the side panel
//! folds into its strips (or unfolds) as the terminal crosses its width, and the header's rules
//! draw in on the full screen's first frames. The painters
//! draw the final state; these only say how it shows a moment after the change.

use std::time::Instant;

use crate::app::screen_state::App;
use crate::render::look::Look;
use crate::render::motion::{mask_cells, mask_chars, Edge, Motion, BLOCK_TIME, FLASH, FOLD_TIME, LIMIT_BLINKS, REVIEW_BLINKS};
use crate::render::{display_width, strip_ansi};

/// Worker `id`'s painted `row` as it shows at `now`: in reverse video for a moment when the
/// worker just joined, then inking in; inking in again when its state changed.
pub(super) fn worker_row(app: &App, id: &str, row: &str, now: Instant, lk: &Look) -> String {
    let key = format!("worker:{id}");
    let Some(since) = app.moved(&key, now) else { return row.to_string() };
    let joined = app.moments.before(&key).is_empty();
    if joined && app.motion.flash(since) {
        return lk.style.reverse(&strip_ansi(row));
    }
    let since = if joined { since.saturating_sub(FLASH) } else { since };
    app.motion.ink_row(row, since, lk)
}

/// Whether worker `id`'s mark shows at `now`: it blinks twice as the worker becomes ready.
pub(super) fn review_mark_shown(app: &App, id: &str, now: Instant) -> bool {
    match app.ready_since.get(id) {
        Some(at) if !app.motion.is_still() => app.motion.blink(now.saturating_duration_since(*at), REVIEW_BLINKS),
        _ => true,
    }
}

/// `row` with its mark (the cell at column `at`) blanked while it blinks off.
pub(super) fn blink_mark(row: &str, at: usize, shown: bool) -> String {
    if shown {
        row.to_string()
    } else {
        mask_cells(row, |from, _| from != at)
    }
}

/// Whether plan `name`'s limit shows at `now`: it blinks three times as the plan hits it.
pub(super) fn limit_shown(app: &App, name: &str, now: Instant) -> bool {
    app.moved(&format!("limit:{name}"), now).is_none_or(|since| app.motion.blink(since, LIMIT_BLINKS))
}

/// How many of plan `name`'s meter dots show at `now`, on its way to `to`.
pub(super) fn plan_dots(app: &App, name: &str, to: usize, now: Instant) -> usize {
    let key = format!("plan:{name}");
    match app.moved(&key, now) {
        Some(since) => app.motion.fill(app.moments.before(&key).parse().unwrap_or(to), to, since),
        None => to,
    }
}

/// A side-panel section's `rows` as they show at `now`: as the section appears, its rule draws
/// out from the label and its rows ink in.
pub(super) fn section(app: &App, name: &str, rows: &mut [String], width: usize, now: Instant, lk: &Look) {
    app.reveal(&format!("section:{name}"), now).rows(rows, width, Edge::Left, lk);
}

/// The painted header `row` (`width` columns) as it shows at `now`: on the full screen's first
/// frames its rules draw in from the left a group of cells at a time; its words show at once.
pub(super) fn header(app: &App, row: String, width: usize, now: Instant) -> String {
    let Some(since) = app.moved("header", now) else { return row };
    let shown = app.motion.rule_cells(since, width);
    if shown >= width {
        return row;
    }
    let rule = crate::render::look::rule(1).chars().next().unwrap_or('─');
    mask_chars(&row, |c, _, end| c != rule || end <= shown)
}

/// The full-screen welcome block's `rows` (`width` columns) as they show at `now`: content
/// rows stagger ink-in top to bottom while the `TRY ────` section rule draws its `─` cells
/// left-to-right across the rule's own width without ever slicing `"TRY"` mid-word.
pub(super) fn welcome(app: &App, rows: &mut [String], width: usize, now: Instant, lk: &Look) {
    let Some(since) = app.moved("welcome", now) else { return };
    if since >= BLOCK_TIME {
        return;
    }
    let rule_char = crate::render::look::rule(1).chars().next().unwrap_or('─');
    let mut step_index = 0usize;
    for row in rows.iter_mut() {
        if row.is_empty() {
            continue;
        }
        let delay = Motion::stagger(step_index);
        step_index += 1;
        let plain = strip_ansi(row);
        if plain.trim_start().starts_with("TRY ") && plain.contains(rule_char) {
            let row_w = display_width(&plain).min(width);
            let rule_start = plain
                .char_indices()
                .find(|&(_, c)| c == rule_char)
                .map_or(0, |(idx, _)| display_width(&plain[..idx]));
            let rule_len = row_w.saturating_sub(rule_start);
            let rule_end = rule_start + app.motion.rule_cells(since, rule_len);
            let masked = if rule_end < row_w {
                mask_chars(row, |c, _, end| c != rule_char || end <= rule_end)
            } else {
                row.clone()
            };
            *row = app.motion.ink_row(&masked, since.saturating_sub(delay), lk);
            continue;
        }
        *row = match since.checked_sub(delay) {
            Some(elapsed) => app.motion.ink_row(row, elapsed, lk),
            None => String::new(),
        };
    }
}

/// The input underline `row` (`width` columns) as it shows at `now`: draws left-to-right on
/// the full screen's opening frames, matching [`header`].
pub(super) fn input_rule(app: &App, row: String, width: usize, now: Instant) -> String {
    let Some(since) = app.moved("input_rule", now) else { return row };
    app.motion.draw_rule(&row, width, since, Edge::Left)
}

/// How many of the side panel's `width` columns show at `now` while it folds into its strips
/// or unfolds; `None` once it has settled.
pub(super) fn panel_fold(app: &App, width: usize, now: Instant) -> Option<usize> {
    let since = app.moved("panel", now).filter(|since| *since < FOLD_TIME)?;
    Some(app.motion.fold_cols(since, width, folding(app)))
}

/// The panel's last change was a fold (wide to narrow), not an unfold.
fn folding(app: &App) -> bool {
    app.moments.before("panel") == "wide"
}

/// The narrow terminal's `strip` rows as they show at `now`: blank while the panel folds into
/// them (their rows kept, so the chat does not move), then inking in.
pub(super) fn strips(app: &App, strip: &mut [String], now: Instant, lk: &Look) {
    let Some(since) = app.moved("panel", now).filter(|_| folding(app)) else { return };
    match since.checked_sub(FOLD_TIME) {
        None => strip.iter_mut().for_each(String::clear),
        Some(since) => strip.iter_mut().for_each(|r| *r = app.motion.ink_row(r, since, lk)),
    }
}
