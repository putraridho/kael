//! The boot screen: shown on a terminal while Kael asks the provider CLIs whether they are
//! ready (a cold start, which can take seconds), and erased the moment they have answered.
//!
//! ```text
//!   ●  ○  ●
//!   ●  ●  ○    K A E L   1.62.0
//!   ●  ○  ●    the right model for every turn
//!
//!   ●●●○○○○○○○  checking your AI accounts
//! ```
//!
//! The mark is the icon's 3×3 grid (`assets/icon`): the six dots that draw the K in ink, the
//! other three as faint rings. The rows ink in one after another, then the meter fills a dot
//! per [`LOOP_STEP`] and loops. Still under reduced motion or with colour off.

use std::time::Duration;

use super::look::{Look, Role};
use super::motion::{Motion, LOOP_STEP, ROW_STAGGER};

/// Which cells of the 3×3 grid draw the K (row by row): the rest are rings.
const MARK: [[bool; 3]; 3] = [[true, false, true], [true, true, false], [true, false, true]];
/// Dots in the meter.
const METER: usize = 10;
/// Space left of the mark.
const INDENT: &str = "  ";
/// Narrower than this, the screen is one line: the meter and the words.
pub const MIN_WIDTH: usize = 46;

/// The rows of the boot screen `since` it first showed, at `width` columns.
pub fn screen(look: &Look, motion: Motion, version: &str, since: Duration, width: usize) -> Vec<String> {
    let meter = format!("{INDENT}{}  {}", meter(look, motion, since), look.secondary("checking your AI accounts"));
    if width < MIN_WIDTH {
        return vec![meter];
    }
    let words = [String::new(), format!("{}   {}", look.strong("K A E L"), look.faint(version)), look.secondary("the right model for every turn")];
    let mut rows = vec![String::new()];
    for (i, (cells, words)) in MARK.iter().zip(words).enumerate() {
        let stagger = ROW_STAGGER * i as u32;
        let ink = motion.ink_in(since.saturating_sub(stagger), Role::Ink);
        let ring = motion.ink_in(since.saturating_sub(stagger), Role::Faint);
        let mark: Vec<String> = cells.iter().map(|&k| if k { look.paint(ink, "●") } else { look.paint(ring, "○") }).collect();
        let row = format!("{INDENT}{}", mark.join("  "));
        rows.push(if words.is_empty() { row } else { format!("{row}    {words}") });
    }
    rows.push(String::new());
    rows.push(meter);
    rows
}

/// `●●●○○○○○○○`: fills a dot per [`LOOP_STEP`], then empties and starts again. Still, it is
/// half full.
fn meter(look: &Look, motion: Motion, since: Duration) -> String {
    let filled = if motion.is_still() { METER / 2 } else { (since.as_millis() / LOOP_STEP.as_millis()) as usize % (METER + 1) };
    format!("{}{}", look.ink(&"●".repeat(filled)), look.empty(&"○".repeat(METER - filled)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::style::Style;

    fn plain() -> Look {
        Look::new(Style::off())
    }

    #[test]
    fn the_mark_draws_a_k_beside_the_name_and_the_meter_says_what_runs() {
        let rows = screen(&plain(), Motion::STILL, "1.62.0", Duration::ZERO, 80);
        assert_eq!(
            rows,
            vec![
                "",
                "  ●  ○  ●",
                "  ●  ●  ○    K A E L   1.62.0",
                "  ●  ○  ●    the right model for every turn",
                "",
                "  ●●●●●○○○○○  checking your AI accounts",
            ]
        );
    }

    #[test]
    fn a_narrow_terminal_gets_only_the_meter_line() {
        let rows = screen(&plain(), Motion::STILL, "1.62.0", Duration::ZERO, 30);
        assert_eq!(rows, vec!["  ●●●●●○○○○○  checking your AI accounts"]);
    }

    #[test]
    fn the_meter_fills_a_dot_a_step_and_loops() {
        let at = |steps: u32| meter(&plain(), Motion::MOVING, LOOP_STEP * steps);
        assert_eq!(at(0), "○○○○○○○○○○");
        assert_eq!(at(3), "●●●○○○○○○○");
        assert_eq!(at(10), "●●●●●●●●●●");
        assert_eq!(at(11), "○○○○○○○○○○", "after full it starts again");
    }
}
