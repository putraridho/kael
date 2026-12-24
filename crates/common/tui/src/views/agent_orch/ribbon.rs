//! The phase ribbon and the role badges.

use crate::render::look::{Look, GUTTER};
use crate::render::{human_duration, Style};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Plan,
    Delegate,
    Review,
    Report,
}

impl Phase {
    pub const ALL: [Phase; 4] = [Phase::Plan, Phase::Delegate, Phase::Review, Phase::Report];

    fn name(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Delegate => "delegate",
            Self::Review => "review",
            Self::Report => "report",
        }
    }
}

/// `✓ plan 4s ── ● delegate 12s ── review ── report`, under the speaker column: finished
/// phases ticked with their time, the active one marked `●` in strong ink, the rest faint.
/// `elapsed_ms` is per phase, in order, for the phases that have started.
pub fn phase_ribbon(active: Phase, elapsed_ms: &[u64], style: Style) -> String {
    let lk = Look::new(style);
    let at = Phase::ALL.iter().position(|p| *p == active).unwrap_or(0);
    let parts: Vec<String> = Phase::ALL
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let time = elapsed_ms.get(i).filter(|_| i <= at).map(|ms| format!(" {}", human_duration(*ms))).unwrap_or_default();
            match i.cmp(&at) {
                std::cmp::Ordering::Less => lk.secondary(&format!("✓ {}{time}", p.name())),
                std::cmp::Ordering::Equal => lk.strong(&format!("● {}{time}", p.name())),
                std::cmp::Ordering::Greater => lk.faint(p.name()),
            }
        })
        .collect();
    format!("{}{}", " ".repeat(GUTTER), parts.join(&format!(" {} ", lk.rule_ink("──"))))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Planner,
    Worker,
    Reviewer,
}

/// `planner claude opus · top`: the role as a faint word, then the model in ink (providers
/// are named, never coloured) and its tier.
pub fn role_badge(role: Role, provider: &str, model: &str, tier: &str, style: Style) -> String {
    let lk = Look::new(style);
    let name = match role {
        Role::Planner => "planner",
        Role::Worker => "worker",
        Role::Reviewer => "reviewer",
    };
    format!("{} {} {}", lk.faint(name), lk.ink(&format!("{provider} {model}")), lk.faint(&format!("· {tier}")))
}
