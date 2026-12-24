//! The design's motions as pure functions of elapsed time (see `docs/design/terminal.md` and
//! the motion study it follows): whole cells only, about a third of a second at most, only on
//! change. A row inks in (empty → faint → secondary → its own colour), a rule is drawn a group
//! of cells at a time, a sheet opens over a screen that dims in two steps, a review mark blinks
//! twice and a limit mark three times, a plan meter fills a dot at a time, the mode word is
//! erased and typed again, the working meter fills in a loop while a turn runs, and the side
//! panel folds in four steps as the terminal narrows past its width (and unfolds as it widens).
//!
//! Every motion has a final state, and a [`Motion`] that is still (reduced motion, or colour
//! off: a pipe, `-p`, `--no-color`, `NO_COLOR`) answers with it at once, so a still screen is
//! the moving one's last frame. Time only ever moves a motion towards that state: a late frame
//! skips ahead, it never lags.

use std::time::Duration;

use crate::render::look::{Look, Role};
use crate::render::{char_width, strip_ansi, Style};

/// The fastest the screen redraws while something moves: 30 frames a second.
pub const FRAME: Duration = Duration::from_millis(33);
/// How long each colour step of an ink-in lasts; the row reaches its own colour after three.
pub const INK_STEP: Duration = Duration::from_millis(40);
/// A whole ink-in, empty to final.
pub const INK_TIME: Duration = Duration::from_millis(120);
/// How long a rule takes to draw across, whatever its length.
pub const RULE_DRAW: Duration = Duration::from_millis(180);
/// A rule is drawn in this many steps, a group of cells each.
pub const RULE_STEPS: usize = 12;
/// One half of a blink: the mark off, or back on.
pub const BLINK_HALF: Duration = Duration::from_millis(110);
/// The review mark blinks twice when a worker becomes ready to review.
pub const REVIEW_BLINKS: u32 = 2;
/// The limit mark blinks three times when a plan hits its limit.
pub const LIMIT_BLINKS: u32 = 3;
/// How long the loop meter holds each fill.
pub const LOOP_STEP: Duration = Duration::from_millis(90);
/// The running step's mark swaps between ink and faint this often.
pub const PULSE: Duration = Duration::from_millis(110);
/// A new team row shows in reverse video this long, so the eye finds it.
pub const FLASH: Duration = Duration::from_millis(70);
/// Rows of a block that arrives at once ink in this far apart, top to bottom...
pub const ROW_STAGGER: Duration = Duration::from_millis(18);
/// ...but the last one starts no later than this, so a long block still lands in time.
pub const STAGGER_MAX: Duration = Duration::from_millis(130);
/// The screen behind a sheet dims in two steps of this long before the sheet's rule draws.
pub const SCRIM_STEP: Duration = Duration::from_millis(40);
/// A plan meter gains or loses one dot this often when its usage changes.
pub const DOT_STEP: Duration = Duration::from_millis(45);
/// The mode word is erased a character this often, right to left...
pub const ERASE_CHAR: Duration = Duration::from_millis(8);
/// ...and the new one typed a character this often.
pub const TYPE_CHAR: Duration = Duration::from_millis(10);
/// The side panel folds (or unfolds) in this many steps as the terminal crosses its width...
pub const FOLD_STEPS: u32 = 4;
/// ...each this long.
pub const FOLD_STEP: Duration = Duration::from_millis(40);
/// A whole fold, the panel to nothing (or back).
pub const FOLD_TIME: Duration = Duration::from_millis(FOLD_STEP.as_millis() as u64 * FOLD_STEPS as u64);

/// A block of rows (a chat block, a card, a section) is fully in after this long.
pub const BLOCK_TIME: Duration = Duration::from_millis(STAGGER_MAX.as_millis() as u64 + INK_TIME.as_millis() as u64);
/// A sheet, picker or menu over the full screen is fully open after this long.
pub const OPEN_TIME: Duration = Duration::from_millis(2 * SCRIM_STEP.as_millis() as u64 + BLOCK_TIME.as_millis() as u64);
/// A panel folding into its strips: the fold, then the strips ink in.
pub const FOLD_INTO_STRIP: Duration = Duration::from_millis(FOLD_TIME.as_millis() as u64 + INK_TIME.as_millis() as u64);
/// A new worker row: its flash, then its ink-in.
pub const ARRIVE_TIME: Duration = Duration::from_millis(FLASH.as_millis() as u64 + INK_TIME.as_millis() as u64);

/// How long `n` blinks take, off and on each.
pub const fn blink_time(n: u32) -> Duration {
    Duration::from_millis(BLINK_HALF.as_millis() as u64 * 2 * n as u64)
}

/// How long a meter takes to move `dots` dots.
pub const fn fill_time(dots: usize) -> Duration {
    Duration::from_millis(DOT_STEP.as_millis() as u64 * dots as u64)
}

/// How long the mode word takes to change from `old` to `new` letters long.
pub const fn swap_time(old: usize, new: usize) -> Duration {
    Duration::from_millis(ERASE_CHAR.as_millis() as u64 * old as u64 + TYPE_CHAR.as_millis() as u64 * new as u64)
}

/// Whether the screen moves. Cheap to copy; build one per frame with [`Motion::for_style`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Motion {
    still: bool,
}

/// Where a rule starts drawing: from its left end (a card, a section, out from its label) or
/// out from its centre (a sheet or menu's bright top).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Centre,
}

impl Motion {
    /// The screen keeps still: every motion is at its final state.
    pub const STILL: Motion = Motion { still: true };
    /// The screen moves.
    pub const MOVING: Motion = Motion { still: false };

    /// Still under reduced motion (`JEV_REDUCED_MOTION`, `REDUCE_MOTION`) or with colour off.
    pub fn for_style(style: Style) -> Self {
        Self { still: !style.enabled || crate::tty::accessibility::reduced_motion() }
    }

    pub fn is_still(self) -> bool {
        self.still
    }

    /// The colour of a row that appeared `since` ago and settles on `last`: empty, faint,
    /// secondary, then `last`, one [`INK_STEP`] each. A step never goes brighter than `last`
    /// (a faint row stops at faint).
    pub fn ink_in(self, since: Duration, last: Role) -> Role {
        if self.still {
            return last;
        }
        let step = match since.as_millis() / INK_STEP.as_millis() {
            0 => Role::Empty,
            1 => Role::Faint,
            2 => Role::Secondary,
            _ => return last,
        };
        if brightness(step) >= brightness(last) {
            last
        } else {
            step
        }
    }

    /// `row` (already painted) as it shows `since` it appeared: in one step colour while it
    /// inks in, then exactly as painted.
    pub fn ink_row(self, row: &str, since: Duration, lk: &Look) -> String {
        match self.ink_in(since, Role::Ink) {
            Role::Ink => row.to_string(),
            step => lk.paint(step, &strip_ansi(row)),
        }
    }

    /// When the `i`th row of a block that arrived at once starts inking in.
    pub fn stagger(i: usize) -> Duration {
        (ROW_STAGGER * u32::try_from(i).unwrap_or(u32::MAX)).min(STAGGER_MAX)
    }

    /// How many of a rule's `total` cells are drawn `since` it started: a group at a time in
    /// [`RULE_STEPS`] steps, all of them after [`RULE_DRAW`].
    pub fn rule_cells(self, since: Duration, total: usize) -> usize {
        if self.still || since >= RULE_DRAW {
            return total;
        }
        let group = total.div_ceil(RULE_STEPS).max(1);
        let steps = (RULE_STEPS as u128 * since.as_millis()).div_ceil(RULE_DRAW.as_millis()) as usize;
        (steps * group).min(total)
    }

    /// `row` (a painted rule, `width` columns) drawn `since` it started: only its drawn cells
    /// show, from `edge`; the rest are blank. Its own colours are kept.
    pub fn draw_rule(self, row: &str, width: usize, since: Duration, edge: Edge) -> String {
        let shown = self.rule_cells(since, width);
        if shown >= width {
            return row.to_string();
        }
        let (from, to) = match edge {
            Edge::Left => (0, shown),
            Edge::Centre => {
                let from = (width - shown) / 2;
                (from, from + shown)
            }
        };
        mask_columns(row, from, to)
    }

    /// How many of a side panel's `width` columns show `since` it started to fold (`folding`)
    /// or unfold: a quarter fewer (or more) each [`FOLD_STEP`], so it shrinks in four steps
    /// from whole to nothing, or grows from nothing to whole, by [`FOLD_TIME`].
    pub fn fold_cols(self, since: Duration, width: usize, folding: bool) -> usize {
        let steps = if self.still { FOLD_STEPS } else { (since.as_millis() / FOLD_STEP.as_millis()).min(u128::from(FOLD_STEPS)) as u32 };
        let quarters = if folding { FOLD_STEPS - steps } else { steps };
        (width * quarters as usize).div_ceil(FOLD_STEPS as usize)
    }

    /// Whether a mark that started blinking `since` ago shows: off, on, `n` times, then on.
    pub fn blink(self, since: Duration, n: u32) -> bool {
        if self.still {
            return true;
        }
        let half = since.as_millis() / BLINK_HALF.as_millis();
        half >= u128::from(n) * 2 || half % 2 == 1
    }

    /// Whether a new row still shows in reverse video, `since` it appeared.
    pub fn flash(self, since: Duration) -> bool {
        !self.still && since < FLASH
    }

    /// How many of a loop meter's `total` dots are filled at `elapsed`: one more each
    /// [`LOOP_STEP`], from one to all, then none, and again. Still, a steady meter about half full.
    pub fn loop_fill(self, elapsed: Duration, total: usize) -> usize {
        if total == 0 {
            return 0;
        }
        if self.still {
            return total.div_ceil(2);
        }
        (1 + (elapsed.as_millis() / LOOP_STEP.as_millis()) as usize) % (total + 1)
    }

    /// The colour of a running step's mark at `elapsed`: ink and faint in turn. Still, ink.
    pub fn pulse(self, elapsed: Duration) -> Role {
        if self.still || (elapsed.as_millis() / PULSE.as_millis()).is_multiple_of(2) {
            Role::Ink
        } else {
            Role::Faint
        }
    }

    /// How many dots a meter that went from `from` to `to` dots shows `since` it changed: one
    /// dot each [`DOT_STEP`], up or down, so you can see how much moved.
    pub fn fill(self, from: usize, to: usize, since: Duration) -> usize {
        if self.still {
            return to;
        }
        let moved = (since.as_millis() / DOT_STEP.as_millis()) as usize;
        if from <= to {
            (from + moved).min(to)
        } else {
            from.saturating_sub(moved).max(to)
        }
    }

    /// The word shown while `old` changes to `new`, `since` the change: `old` erased right to
    /// left a character each [`ERASE_CHAR`], then `new` typed a character each [`TYPE_CHAR`].
    pub fn swap(self, old: &str, new: &str, since: Duration) -> String {
        if self.still || old == new {
            return new.to_string();
        }
        let old_n = old.chars().count();
        let erased = (since.as_millis() / ERASE_CHAR.as_millis()) as usize;
        if erased < old_n {
            return old.chars().take(old_n - erased).collect();
        }
        let typing = since.saturating_sub(ERASE_CHAR * u32::try_from(old_n).unwrap_or(u32::MAX));
        let typed = (typing.as_millis() / TYPE_CHAR.as_millis()) as usize;
        new.chars().take(typed).collect()
    }
}

/// A block (a card, a sheet's box, a side-panel section) as it opens: its top rule draws while
/// its rows ink in a little apart, after `delay` (a sheet waits for the screen behind it to dim).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reveal {
    pub motion: Motion,
    /// How long ago the block appeared.
    pub since: Duration,
    /// How long the block waits before it starts to draw.
    pub delay: Duration,
}

impl Reveal {
    /// Already open: everything at its final state.
    pub const OPEN: Reveal = Reveal { motion: Motion::STILL, since: Duration::MAX, delay: Duration::ZERO };

    /// A card or section that appeared `since` ago: it draws at once.
    pub fn block(motion: Motion, since: Duration) -> Self {
        Self { motion, since, delay: Duration::ZERO }
    }

    /// A sheet, picker or view over the full screen that opened `since` ago: the screen behind
    /// it dims first.
    pub fn sheet(motion: Motion, since: Duration) -> Self {
        Self { motion, since, delay: SCRIM_STEP * 2 }
    }

    /// The colour of the screen behind an opening sheet: secondary, faint, then empty.
    pub fn scrim(&self) -> Role {
        if self.motion.is_still() || self.since >= SCRIM_STEP * 2 {
            Role::Empty
        } else if self.since >= SCRIM_STEP {
            Role::Faint
        } else {
            Role::Secondary
        }
    }

    /// Whether everything is at its final state.
    pub fn done(&self) -> bool {
        self.motion.is_still() || self.since >= self.delay + BLOCK_TIME.max(RULE_DRAW)
    }

    /// `rows` (painted, at most `width` columns) as they show now: the first, the block's top
    /// rule, drawn from `edge`; every other row inked in, each a little after the one above.
    pub fn rows(&self, rows: &mut [String], width: usize, edge: Edge, lk: &Look) {
        if self.done() {
            return;
        }
        let t = self.since.saturating_sub(self.delay);
        let waiting = self.since < self.delay;
        for (i, row) in rows.iter_mut().enumerate() {
            if waiting {
                *row = String::new();
            } else if i == 0 {
                *row = self.motion.draw_rule(row, width, t, edge);
            } else {
                *row = match t.checked_sub(Motion::stagger(i - 1)) {
                    Some(since) => self.motion.ink_row(row, since, lk),
                    None => String::new(),
                };
            }
        }
    }
}

/// `row` with only the columns `from..to` showing: every escape is kept (so colours and
/// backgrounds still open and close), every other character becomes as many spaces as it is wide.
pub fn mask_columns(row: &str, from: usize, to: usize) -> String {
    mask_cells(row, |start, end| start >= from && end <= to)
}

/// `row` with only the characters `keep` wants showing (given the columns each one starts and
/// ends at); escapes are all kept, the rest become spaces as wide as they were.
pub fn mask_cells(row: &str, keep: impl Fn(usize, usize) -> bool) -> String {
    mask_chars(row, |_, from, to| keep(from, to))
}

/// `row` with only the characters `keep` wants showing (given each character and the columns
/// it starts and ends at); escapes are all kept, the rest become spaces as wide as they were.
pub fn mask_chars(row: &str, keep: impl Fn(char, usize, usize) -> bool) -> String {
    let mut out = String::with_capacity(row.len());
    let mut at = 0;
    let mut chars = row.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            out.push(c);
            match chars.next() {
                Some('[') => {
                    out.push('[');
                    for c in chars.by_ref() {
                        out.push(c);
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    out.push(']');
                    while let Some(c) = chars.next() {
                        out.push(c);
                        if c == '\x07' || (c == '\x1b' && chars.peek() == Some(&'\\')) {
                            if c == '\x1b' {
                                out.extend(chars.next());
                            }
                            break;
                        }
                    }
                }
                Some(other) => out.push(other),
                None => {}
            }
            continue;
        }
        let w = char_width(c);
        if keep(c, at, at + w) {
            out.push(c);
        } else {
            out.extend(std::iter::repeat_n(' ', w));
        }
        at += w;
    }
    out
}

/// How far a role stands from the background, for the ink-in order. Every colour that means
/// something (ink, alert, decide, added) is a final colour, as bright as ink.
fn brightness(role: Role) -> u8 {
    match role {
        Role::Empty | Role::Rule => 0,
        Role::Faint => 1,
        Role::Secondary => 2,
        Role::Ink | Role::Alert | Role::Decide | Role::Added => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::ColorDepth;

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn lk() -> Look {
        Look::with(Style::on(), ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn a_row_inks_in_through_the_steps_in_about_120ms() {
        let m = Motion::MOVING;
        let steps: Vec<Role> = [0, 39, 40, 80, 119, 120, 5000].iter().map(|t| m.ink_in(ms(*t), Role::Ink)).collect();
        assert_eq!(steps, [Role::Empty, Role::Empty, Role::Faint, Role::Secondary, Role::Secondary, Role::Ink, Role::Ink]);
        assert_eq!(m.ink_in(ms(90), Role::Decide), Role::Secondary);
        assert_eq!(m.ink_in(ms(130), Role::Decide), Role::Decide);
        assert_eq!(INK_STEP * 3, INK_TIME);
    }

    #[test]
    fn an_ink_in_never_overshoots_a_dim_final_colour() {
        let m = Motion::MOVING;
        assert_eq!(m.ink_in(ms(0), Role::Faint), Role::Empty);
        assert_eq!(m.ink_in(ms(50), Role::Faint), Role::Faint);
        assert_eq!(m.ink_in(ms(90), Role::Faint), Role::Faint);
        assert_eq!(m.ink_in(ms(90), Role::Secondary), Role::Secondary);
    }

    #[test]
    fn a_painted_row_inks_in_as_plain_steps_then_keeps_its_own_colours() {
        let lk = lk();
        let row = format!("{} {}", lk.decide("◆"), lk.ink("w1 codex"));
        let m = Motion::MOVING;
        assert_eq!(m.ink_row(&row, ms(0), &lk), lk.empty("◆ w1 codex"));
        assert_eq!(m.ink_row(&row, ms(50), &lk), lk.faint("◆ w1 codex"));
        assert_eq!(m.ink_row(&row, ms(90), &lk), lk.secondary("◆ w1 codex"));
        assert_eq!(m.ink_row(&row, INK_TIME, &lk), row);
        assert_eq!(Motion::STILL.ink_row(&row, ms(0), &lk), row);
    }

    #[test]
    fn rows_of_a_block_start_a_little_apart_and_all_land_in_a_third_of_a_second() {
        assert_eq!(Motion::stagger(0), Duration::ZERO);
        assert_eq!(Motion::stagger(2), ms(36));
        assert_eq!(Motion::stagger(500), STAGGER_MAX);
        assert!(BLOCK_TIME <= ms(333) && OPEN_TIME <= ms(333), "{BLOCK_TIME:?} {OPEN_TIME:?}");
        assert!(RULE_DRAW <= BLOCK_TIME && ARRIVE_TIME <= ms(333));
    }

    #[test]
    fn a_rule_draws_a_group_of_cells_at_a_time_and_ends_whole() {
        let m = Motion::MOVING;
        assert_eq!(m.rule_cells(ms(0), 36), 0);
        let mut last = 0;
        let mut seen = std::collections::BTreeSet::new();
        for t in (0..=180).step_by(5) {
            let n = m.rule_cells(ms(t), 36);
            assert!(n >= last && (n.is_multiple_of(3) || n == 36), "{n} at {t}ms");
            seen.insert(n);
            last = n;
        }
        assert_eq!(seen.len(), RULE_STEPS + 1, "twelve steps and the blank start: {seen:?}");
        assert_eq!(m.rule_cells(ms(90), 36), 18);
        assert_eq!(m.rule_cells(RULE_DRAW, 30), 30);
        assert_eq!(m.rule_cells(ms(1), 3), 1, "a short rule still draws a cell at a time");
        assert_eq!(m.rule_cells(ms(50), 0), 0);
    }

    #[test]
    fn a_drawn_rule_shows_from_its_edge_and_keeps_its_colours() {
        let m = Motion::MOVING;
        let lk = lk();
        let row = lk.ink(&"━".repeat(12));
        let half = m.draw_rule(&row, 12, ms(90), Edge::Centre);
        assert_eq!(strip_ansi(&half), format!("   {}   ", "━".repeat(6)));
        assert!(half.starts_with("\x1b["), "the colour still opens: {half:?}");
        assert_eq!(strip_ansi(&m.draw_rule(&row, 12, ms(90), Edge::Left)), format!("{}      ", "━".repeat(6)));
        assert_eq!(m.draw_rule(&row, 12, RULE_DRAW, Edge::Centre), row);
        assert_eq!(Motion::STILL.draw_rule(&row, 12, ms(0), Edge::Centre), row);
    }

    #[test]
    fn the_panel_folds_in_four_steps_and_unfolds_the_same_way() {
        let m = Motion::MOVING;
        let fold: Vec<usize> = (0..6).map(|s| m.fold_cols(FOLD_STEP * s, 34, true)).collect();
        assert_eq!(fold, [34, 26, 17, 9, 0, 0], "whole, three quarters, half, a quarter, gone");
        let unfold: Vec<usize> = (0..6).map(|s| m.fold_cols(FOLD_STEP * s, 34, false)).collect();
        assert_eq!(unfold, [0, 9, 17, 26, 34, 34]);
        assert_eq!(m.fold_cols(FOLD_TIME, 34, true), 0, "it ends folded");
        assert_eq!(FOLD_TIME, ms(160), "as designed");
        assert!(FOLD_INTO_STRIP <= ms(333), "{FOLD_INTO_STRIP:?}");
        assert_eq!(Motion::STILL.fold_cols(ms(0), 34, true), 0);
        assert_eq!(Motion::STILL.fold_cols(ms(0), 34, false), 34);
    }

    #[test]
    fn masking_keeps_escapes_and_widths() {
        assert_eq!(mask_chars("a─b─", |c, from, _| c != '─' || from < 2), "a─b ");
        assert_eq!(mask_columns("a日b", 1, 3), " 日 ");
        assert_eq!(mask_columns("\x1b[1mab\x1b[0m", 1, 2), "\x1b[1m b\x1b[0m");
        assert_eq!(mask_cells("a日bc", |from, _| from != 1), "a  bc");
        assert_eq!(mask_columns("\x1b]8;;u\x1b\\ab\x1b]8;;\x1b\\", 0, 1), "\x1b]8;;u\x1b\\a \x1b]8;;\x1b\\");
    }

    #[test]
    fn a_blink_goes_off_and_on_n_times_then_stays_on() {
        let m = Motion::MOVING;
        let seen: Vec<bool> = (0..6).map(|h| m.blink(BLINK_HALF * h, REVIEW_BLINKS)).collect();
        assert_eq!(seen, [false, true, false, true, true, true]);
        assert!(!m.blink(BLINK_HALF * 4, LIMIT_BLINKS) && m.blink(BLINK_HALF * 6, LIMIT_BLINKS));
        assert!(m.blink(ms(0), 0));
        assert_eq!(blink_time(REVIEW_BLINKS), ms(440), "the review blink, as designed");
        assert_eq!(blink_time(LIMIT_BLINKS), ms(660), "the limit blink, as designed");
        assert!(m.blink(blink_time(LIMIT_BLINKS), LIMIT_BLINKS), "it ends on");
    }

    #[test]
    fn a_new_row_flashes_once() {
        assert!(Motion::MOVING.flash(ms(0)) && Motion::MOVING.flash(ms(69)));
        assert!(!Motion::MOVING.flash(FLASH) && !Motion::STILL.flash(ms(0)));
    }

    #[test]
    fn the_loop_meter_fills_one_dot_a_step_then_empties_and_starts_again() {
        let m = Motion::MOVING;
        let fills: Vec<usize> = (0..8).map(|s| m.loop_fill(LOOP_STEP * s, 5)).collect();
        assert_eq!(fills, [1, 2, 3, 4, 5, 0, 1, 2]);
        assert_eq!(m.loop_fill(ms(10), 0), 0);
    }

    #[test]
    fn a_running_step_pulses_between_ink_and_faint() {
        let m = Motion::MOVING;
        assert_eq!(m.pulse(ms(0)), Role::Ink);
        assert_eq!(m.pulse(PULSE), Role::Faint);
        assert_eq!(m.pulse(PULSE * 2), Role::Ink);
        assert_eq!(Motion::STILL.pulse(PULSE), Role::Ink);
    }

    #[test]
    fn a_meter_moves_a_dot_at_a_time_to_its_new_value() {
        let m = Motion::MOVING;
        let up: Vec<usize> = (0..6).map(|s| m.fill(2, 6, DOT_STEP * s)).collect();
        assert_eq!(up, [2, 3, 4, 5, 6, 6]);
        assert_eq!(m.fill(6, 4, DOT_STEP), 5);
        assert_eq!(m.fill(6, 4, fill_time(9)), 4);
        assert_eq!(Motion::STILL.fill(0, 9, ms(0)), 9);
    }

    #[test]
    fn the_mode_word_is_erased_then_typed() {
        let m = Motion::MOVING;
        let seen: Vec<String> = [0, 8, 24, 32, 42, 62, 72].iter().map(|t| m.swap("EDIT", "PLAN", ms(*t))).collect();
        assert_eq!(seen, ["EDIT", "EDI", "E", "", "P", "PLA", "PLAN"]);
        assert_eq!(swap_time(4, 4), ms(72));
        assert_eq!(Motion::STILL.swap("EDIT", "PLAN", ms(0)), "PLAN");
    }

    #[test]
    fn a_sheet_opens_over_a_screen_dimming_in_two_steps() {
        let lk = lk();
        let r = |t| Reveal::sheet(Motion::MOVING, ms(t));
        assert_eq!([r(0).scrim(), r(40).scrim(), r(80).scrim()], [Role::Secondary, Role::Faint, Role::Empty]);
        let body = || vec![lk.ink(&"━".repeat(24)), lk.ink("row one"), lk.ink("row two")];
        let mut rows = body();
        r(20).rows(&mut rows, 24, Edge::Centre, &lk);
        assert!(rows.iter().all(String::is_empty), "nothing draws while the screen dims: {rows:?}");
        let mut rows = body();
        r(80 + 90).rows(&mut rows, 24, Edge::Centre, &lk);
        assert_eq!(strip_ansi(&rows[0]).trim(), "━".repeat(12), "the rule is half drawn, from the centre");
        assert_eq!(rows[1], lk.secondary("row one"));
        let mut rows = body();
        r(OPEN_TIME.as_millis() as u64).rows(&mut rows, 24, Edge::Centre, &lk);
        assert_eq!(rows, body(), "open: as painted");
        assert!(r(OPEN_TIME.as_millis() as u64).done() && !r(100).done());
    }

    #[test]
    fn a_still_screen_shows_every_final_state_at_once() {
        let m = Motion::STILL;
        assert!(m.is_still());
        assert_eq!(m.ink_in(ms(0), Role::Ink), Role::Ink);
        assert_eq!(m.ink_in(ms(0), Role::Faint), Role::Faint);
        assert_eq!(m.rule_cells(ms(0), 30), 30);
        assert!(m.blink(ms(0), REVIEW_BLINKS));
        assert_eq!(m.loop_fill(ms(0), 5), 3);
        assert_eq!(m.loop_fill(ms(999), 5), 3, "a still meter does not move");
        assert_eq!(Motion::for_style(Style::off()), Motion::STILL, "no colour, no motion");
        let lk = lk();
        let mut rows = vec![lk.ink("━━━━"), lk.ink("a")];
        let before = rows.clone();
        let still = Reveal::sheet(Motion::STILL, ms(0));
        assert!(still.done() && still.scrim() == Role::Empty);
        still.rows(&mut rows, 4, Edge::Centre, &lk);
        assert_eq!(rows, before);
    }
}
