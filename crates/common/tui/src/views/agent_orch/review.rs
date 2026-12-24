//! The review round and the savings meter.

use crate::render::look::{caps, keys, section, titled, Line, Look, GUTTER};
use crate::render::Style;
use crate::views::agent_render::{body_width, clamp_width, fit, under_gutter, usd};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub passed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRound {
    pub round: usize,
    pub of: usize,
    pub checks: Vec<Check>,
    /// Follow-up steps the planner sent back out.
    pub followups: Vec<String>,
}

/// The planner's review round under a `REVIEW ──── round 2 of 3` rule: what the planner
/// says (its verdict, then each follow-up it sent back, in amber), the checks with `✓` or
/// `✗`, and the review keys.
pub fn review_view(r: &ReviewRound, width: usize, style: Style) -> String {
    let width = clamp_width(width);
    let lk = Look::new(style);
    let room = body_width(width);
    let failed = r.checks.iter().filter(|c| !c.passed).count();
    let mut out = vec![titled(&lk.strong(&caps("review")), &lk.faint(&format!("round {} of {}", r.round, r.of)), Line::SECTION, room, &lk), String::new()];
    out.push(section("planner says", "", room, &lk));
    out.push(if failed > 0 {
        lk.alert(&format!("✗ {failed} failed"))
    } else if r.followups.is_empty() {
        lk.ink("looks right · all checks pass")
    } else {
        lk.ink(&format!("all checks pass · {} sent back", r.followups.len()))
    });
    for f in &r.followups {
        out.push(lk.decide(&fit(&format!("↳ {f}"), room)));
    }
    if !r.checks.is_empty() {
        out.push(String::new());
        out.push(section("checks", "", room, &lk));
    }
    for c in &r.checks {
        let name = fit(&c.name, room.saturating_sub(2));
        out.push(if c.passed { format!("{} {}", lk.added("✓"), lk.ink(&name)) } else { lk.alert(&format!("✗ {name}")) });
    }
    out.push(String::new());
    out.push(keys(&[("a", "accept"), ("c", "ask for changes"), ("v", "open diff")], room, &lk));
    under_gutter(&out, width, &lk)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spend {
    pub planner_usd: f64,
    pub workers_usd: f64,
    /// What the same work would have cost on one top model.
    pub solo_usd: f64,
}

impl Spend {
    pub fn total(&self) -> f64 {
        self.planner_usd + self.workers_usd
    }

    /// Whole percent saved against the solo estimate; negative when it cost more;
    /// `None` without a baseline.
    pub fn saved_pct(&self) -> Option<i64> {
        (self.solo_usd > 0.0).then(|| ((self.solo_usd - self.total()) / self.solo_usd * 100.0).round() as i64)
    }
}

/// `$0.80 planner $0.50 · workers $0.30 · saved 43% against $1.40 on opus alone`, set
/// under the speaker column. A saving is green; a loss is said in words, not coloured.
pub fn savings_meter(s: &Spend, style: Style) -> String {
    let lk = Look::new(style);
    let verdict = match s.saved_pct() {
        None => lk.faint("no solo estimate"),
        Some(p) if p >= 0 => format!("{} {}", lk.added(&format!("saved {p}%")), lk.faint(&format!("against {} on opus alone", usd(s.solo_usd)))),
        Some(p) => format!("{} {}", lk.ink(&format!("cost {}% more", -p)), lk.faint(&format!("than {} on opus alone", usd(s.solo_usd)))),
    };
    format!(
        "{}{} {} {} {verdict}",
        " ".repeat(GUTTER),
        lk.ink(&usd(s.total())),
        lk.faint(&format!("planner {} · workers {}", usd(s.planner_usd), usd(s.workers_usd))),
        lk.faint("·"),
    )
}
