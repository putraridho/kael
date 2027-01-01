//! The quota fuel gauge and the other dot meters of the report sheets: how much of a plan
//! window is used, a score against its line, a window split into shades, and the nudge to
//! switch provider before the limit hits.
//!
//! Meters are dots (`docs/design/terminal.md`): filled dots in ink (or the role given), the
//! rest in the empty colour. With colour off the rest are `○`, so the meter still reads.

use kael_shared::domain::kbd::word;
use crate::render::look::{self, Look, Role};

/// How worried to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FuelLevel {
    Ok,
    /// 80% used or more.
    Low,
    /// 95% used or more.
    Critical,
}

/// A drawn gauge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gauge {
    pub bar: String,
    pub percent: u32,
    pub level: FuelLevel,
}

pub const LOW_AT: f64 = 0.8;
pub const CRITICAL_AT: f64 = 0.95;

/// `used` (0..1, clamped; NaN counts as 0) as a meter of `cells` dots: `●●●○○`.
pub fn fuel_gauge(used: f64, cells: usize) -> Gauge {
    let used = if used.is_nan() { 0.0 } else { used.clamp(0.0, 1.0) };
    let filled = ((used * cells as f64).round() as usize).min(cells);
    let level = if used >= CRITICAL_AT {
        FuelLevel::Critical
    } else if used >= LOW_AT {
        FuelLevel::Low
    } else {
        FuelLevel::Ok
    };
    Gauge { bar: format!("{}{}", FULL.repeat(filled), OPEN.repeat(cells - filled)), percent: (used * 100.0).round() as u32, level }
}

impl Gauge {
    /// The meter in colour: ink while there is room, amber from [`LOW_AT`] (time to decide
    /// where to switch), rust from [`CRITICAL_AT`].
    pub fn meter(&self, lk: &Look) -> String {
        let role = match self.level {
            FuelLevel::Ok => Role::Ink,
            FuelLevel::Low => Role::Decide,
            FuelLevel::Critical => Role::Alert,
        };
        let filled = self.bar.chars().filter(|c| c.to_string() == FULL).count();
        dots(filled, self.bar.chars().count(), role, lk)
    }
}

use look::{dots, FULL_DOT as FULL, OPEN_DOT as OPEN};

/// Dots for `share` (0..1, clamped; NaN counts as 0) of `cells`.
pub fn share_cells(share: f64, cells: usize) -> usize {
    let share = if share.is_nan() { 0.0 } else { share.clamp(0.0, 1.0) };
    ((share * cells as f64).round() as usize).min(cells)
}

/// A score (0..1) as `cells` dots with its line drawn in amber where the line falls:
/// `●●●●○○│○○○○`. The dots below the score are ink, the rest empty.
pub fn score_meter(score: f64, line: f64, cells: usize, lk: &Look) -> String {
    let filled = share_cells(score, cells);
    let at = share_cells(line, cells);
    let run = |from: usize, to: usize| dots(filled.clamp(from, to) - from, to - from, Role::Ink, lk);
    format!("{}{}{}", run(0, at), lk.decide("│"), run(at, cells))
}

/// The column under [`score_meter`]'s line, counted from the meter's first dot.
pub fn line_column(line: f64, cells: usize) -> usize {
    share_cells(line, cells)
}

/// A window of `total` as `cells` dots, split into shaded runs: each part takes dots in
/// proportion to its tokens (a part with any tokens gets at least one dot while there is
/// room), and the free rest is drawn in the rule colour (`○` with colour off).
pub fn shaded_bar(parts: &[(u64, Role)], total: u64, cells: usize, lk: &Look) -> String {
    let total = total.max(1);
    let used: u64 = parts.iter().map(|p| p.0).sum::<u64>().min(total);
    let used_cells = share_cells(used as f64 / total as f64, cells);
    let counts = apportion(&parts.iter().map(|p| p.0).collect::<Vec<_>>(), used_cells);
    let mut row = String::new();
    for ((_, role), n) in parts.iter().zip(counts) {
        row.push_str(&dots(n, n, *role, lk));
    }
    let free = cells - used_cells;
    row.push_str(&if lk.style.enabled { lk.rule_ink(&FULL.repeat(free)) } else { OPEN.repeat(free) });
    row
}

/// `cells` split over `weights` by largest remainder, every nonzero weight getting at least
/// one cell while cells last.
fn apportion(weights: &[u64], cells: usize) -> Vec<usize> {
    let sum: u64 = weights.iter().sum();
    if sum == 0 || cells == 0 {
        return vec![0; weights.len()];
    }
    let exact: Vec<f64> = weights.iter().map(|w| *w as f64 * cells as f64 / sum as f64).collect();
    let mut out: Vec<usize> = exact.iter().zip(weights).map(|(e, w)| if *w > 0 { (e.floor() as usize).max(1) } else { 0 }).collect();
    while out.iter().sum::<usize>() > cells {
        let i = (0..out.len()).filter(|i| out[*i] > 1).max_by(|a, b| out[*a].cmp(&out[*b])).unwrap_or(0);
        out[i] = out[i].saturating_sub(1);
    }
    let mut order: Vec<usize> = (0..weights.len()).filter(|i| weights[*i] > 0).collect();
    order.sort_by(|a, b| (exact[*b] - exact[*b].floor()).total_cmp(&(exact[*a] - exact[*a].floor())));
    let mut k = 0;
    while out.iter().sum::<usize>() < cells && !order.is_empty() {
        out[order[k % order.len()]] += 1;
        k += 1;
    }
    out
}

/// One provider's fuel, for choosing where to switch.
#[derive(Debug, Clone, PartialEq)]
pub struct Fuel {
    pub provider: String,
    pub used: f64,
    pub ready: bool,
}

/// The warning shown before a limit hits, with the roomiest other ready provider to switch
/// to: `claude is 92% used. Press Ctrl-O to switch to codex (31% used)`. `None` while the
/// current provider has room; when nothing else is ready the warning says so.
pub fn switch_suggestion(current: &Fuel, others: &[Fuel]) -> Option<String> {
    if current.used < LOW_AT {
        return None;
    }
    let pct = |f: f64| (f.clamp(0.0, 1.0) * 100.0).round() as u32;
    let best = others.iter().filter(|o| o.ready && o.provider != current.provider).min_by(|a, b| a.used.total_cmp(&b.used));
    Some(match best {
        Some(o) => format!("{} is {}% used. Press {ctrl_o} to switch to {} ({}% used)", current.provider, pct(current.used), o.provider, pct(o.used), ctrl_o = word::CTRL_O),
        None => format!("{} is {}% used and no other provider is ready", current.provider, pct(current.used)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gauge_table() {
        for (used, cells, bar, pct, level) in [
            (0.0, 5, "○○○○○", 0, FuelLevel::Ok),
            (0.6, 5, "●●●○○", 60, FuelLevel::Ok),
            (0.8, 5, "●●●●○", 80, FuelLevel::Low),
            (0.95, 5, "●●●●●", 95, FuelLevel::Critical),
            (1.0, 5, "●●●●●", 100, FuelLevel::Critical),
            (7.0, 4, "●●●●", 100, FuelLevel::Critical),
            (-1.0, 4, "○○○○", 0, FuelLevel::Ok),
            (f64::NAN, 2, "○○", 0, FuelLevel::Ok),
            (0.5, 0, "", 50, FuelLevel::Ok),
        ] {
            let g = fuel_gauge(used, cells);
            assert_eq!((g.bar.as_str(), g.percent, g.level), (bar, pct, level), "{used}");
        }
    }

    fn plain() -> Look {
        Look::with(crate::render::Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn gauge_meter_paints_by_level() {
        let lk = Look::with(crate::render::Style::on(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK);
        assert!(fuel_gauge(0.85, 5).meter(&lk).contains("38;2;226;174;76"), "amber when low");
        assert!(fuel_gauge(0.97, 5).meter(&lk).contains("38;2;239;125;97"), "rust when critical");
        assert_eq!(fuel_gauge(0.6, 5).meter(&plain()), "●●●○○");
    }

    #[test]
    fn score_meter_draws_the_line() {
        assert_eq!(score_meter(0.42, 0.6, 10, &plain()), "●●●●○○│○○○○");
        assert_eq!(score_meter(0.9, 0.6, 10, &plain()), "●●●●●●│●●●○");
        assert_eq!(line_column(0.6, 10), 6);
    }

    #[test]
    fn shaded_bar_splits_the_used_dots() {
        let parts = [(30, Role::Ink), (10, Role::Secondary), (1, Role::Faint), (0, Role::Empty)];
        let bar = shaded_bar(&parts, 100, 20, &plain());
        assert_eq!(bar, "●●●●●●●●○○○○○○○○○○○○");
        assert_eq!(apportion(&[30, 10, 1, 0], 8), vec![5, 2, 1, 0]);
        assert_eq!(apportion(&[1, 1, 1], 2).iter().sum::<usize>(), 2);
        assert_eq!(shaded_bar(&[], 0, 4, &plain()), "○○○○");
    }

    #[test]
    fn suggestion_picks_the_roomiest_ready_provider() {
        let f = |p: &str, used: f64, ready: bool| Fuel { provider: p.into(), used, ready };
        let cur = f("claude", 0.92, true);
        let others = [f("claude", 0.1, true), f("codex", 0.31, true), f("gemini", 0.05, false), f("grok", 0.5, true)];
        assert_eq!(switch_suggestion(&cur, &others).unwrap(), "claude is 92% used. Press Ctrl-O to switch to codex (31% used)");
        assert_eq!(switch_suggestion(&cur, &[]).unwrap(), "claude is 92% used and no other provider is ready");
        assert_eq!(switch_suggestion(&f("claude", 0.5, true), &others), None);
    }
}
