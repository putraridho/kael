//! The decision card: why a prompt was or was not orchestrated.

use kael_orchestration::domain::orchestration_gate::{Gate, TeamVerdict};
use crate::render::gauge::score_meter;
use crate::render::look::Look;
use crate::render::Style;
use crate::views::agent_render::{body_width, clamp_width, fit, under_gutter};

/// Why a prompt was or was not orchestrated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Orchestrated,
    BelowCutoff,
    Vetoed,
    SingleModelRoute,
    /// switched off in `/agents`.
    Off,
    /// Orchestration was wanted but no provider can carry the delegate tool.
    NoPlanner,
    /// The message asks for workers.
    Asked,
    /// The message asks for one model.
    Refused,
}

impl From<&Gate> for Decision {
    fn from(g: &Gate) -> Self {
        match g {
            Gate::Trigger => Self::Orchestrated,
            Gate::BelowCutoff => Self::BelowCutoff,
            Gate::Vetoed => Self::Vetoed,
            Gate::SingleModelRoute => Self::SingleModelRoute,
        }
    }
}

impl From<TeamVerdict> for Decision {
    fn from(v: TeamVerdict) -> Self {
        match v {
            TeamVerdict::Team => Self::Orchestrated,
            TeamVerdict::BelowCutoff => Self::BelowCutoff,
            TeamVerdict::Vetoed => Self::Vetoed,
            TeamVerdict::SingleModelRoute => Self::SingleModelRoute,
            TeamVerdict::Off => Self::Off,
            TeamVerdict::NoPlanner => Self::NoPlanner,
            TeamVerdict::Asked => Self::Asked,
            TeamVerdict::Refused => Self::Refused,
        }
    }
}

impl Decision {
    /// Why, in one clause: `it does not look like separate pieces, so one model does it`.
    pub fn reason(self) -> &'static str {
        match self {
            Self::Orchestrated => "it splits into independent pieces, so a planner hands them to cheaper workers",
            Self::BelowCutoff => "it does not look like separate pieces, so one model does it",
            Self::Vetoed => "its steps depend on each other, so parallel workers would gain nothing",
            Self::SingleModelRoute => "the normal route is not a top model, so one model is cheaper",
            Self::Off => "workers are off for this session (/agents on turns them on)",
            Self::NoPlanner => "no ready provider can have the delegate tool attached, so it runs as one turn",
            Self::Asked => "you asked for workers, so a planner hands them the work",
            Self::Refused => "you asked for no workers, so one model does it",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecisionFacts {
    pub decision: Decision,
    pub multi_part: f64,
    pub cutoff: f64,
    /// Whether the normal route would have been a top-tier model.
    pub would_use_opus: bool,
    /// The chosen planner, `provider model`.
    pub planner: Option<String>,
    /// The team is a swarm.
    pub swarm: bool,
}

/// The team score as ten dots with the cutoff set in as an amber `│`.
const SCORE_CELLS: usize = 10;

/// The decision card: three rows when orchestrated, ONE line when skipped (no extra noise).
///
/// ```text
/// → route    orchestration  ●●●●●●●│●●●  0.82 ≥ 0.70
/// → planner  claude opus · would have gone to opus anyway
///   why      it splits into independent pieces, …
/// ```
pub fn decision_card(d: &DecisionFacts, width: usize, style: Style) -> String {
    let width = clamp_width(width);
    let lk = Look::new(style);
    let room = body_width(width);
    let cmp = if d.multi_part >= d.cutoff { "≥" } else { "<" };
    let score = format!("{}  {} {}", score_meter(d.multi_part, d.cutoff, SCORE_CELLS, &lk), lk.ink(&format!("{:.2}", d.multi_part)), lk.faint(&format!("{cmp} {:.2}", d.cutoff)));
    if !matches!(d.decision, Decision::Orchestrated | Decision::Asked) {
        let why = lk.faint(&fit(&format!("· {}", d.decision.reason()), room));
        return under_gutter(&[format!("{}{}  {score} {why}", lk.secondary(&format!("{:<11}", "→ route")), lk.ink("solo"))], width, &lk);
    }
    let planner = d.planner.as_deref().unwrap_or("auto");
    let (mark, how) = if d.would_use_opus { ("→", "would have gone to opus anyway") } else { ("↑", "upgraded from a lighter route") };
    let rows = [
        format!("{}{}  {score}", lk.secondary(&format!("{:<11}", "→ route")), lk.ink(if d.swarm { "swarm" } else { "orchestration" })),
        format!("{}{} {}", lk.secondary(&format!("{:<11}", format!("{mark} planner"))), lk.ink(&fit(planner, room / 2)), lk.faint(&format!("· {how}"))),
        format!("{}{}", lk.faint(&format!("{:<11}", "  why")), lk.faint(&fit(d.decision.reason(), room.saturating_sub(11)))),
    ];
    under_gutter(&rows, width, &lk)
}

/// The decision card for a routed turn that was given a team, as the chat shows it under the
/// route row; `None` for a solo turn (its route row says enough, and `/why` has the rest).
pub fn team_route_card(f: &kael_turn::domain::route_facts::RouteFacts, style: Style, width: usize) -> Option<String> {
    let t = f.team.filter(|t| matches!(t.verdict, TeamVerdict::Team | TeamVerdict::Asked))?;
    let planner = if f.model.is_empty() { f.provider.clone() } else { format!("{} {}", f.provider, f.model) };
    Some(decision_card(&DecisionFacts { decision: t.verdict.into(), multi_part: t.multi_part, cutoff: t.cutoff, would_use_opus: !t.planner_moved, planner: Some(planner), swarm: t.swarm }, width, style))
}
