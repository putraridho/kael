//! `/health`: how each provider did in the last 24 hours, then what holds any back now.

use kael_turn::domain::provider_day::{DaySummary, ProviderDay};

use crate::render::look::Look;
use crate::render::text::{human_duration, plural};
use crate::render::width::{display_width, pad_to_width};

/// The header, a row per provider and, when `holds` names any, the `Now:` line. Each hold
/// reads as a whole (`claude cooling down for 2h 10m`).
pub fn health_text(day: &DaySummary, holds: &[String], lk: &Look) -> String {
    let mut lines = Vec::new();
    if day.is_empty() {
        lines.push(lk.secondary("No turns in the last 24 hours."));
    } else {
        lines.push(lk.ink(&format!(
            "Last 24 hours · {} · {}",
            plural(day.turns, "turn", "turns"),
            plural(day.failovers, "failover", "failovers")
        )));
        let name_w = day.providers.iter().map(|p| display_width(p.provider.as_str())).max().unwrap_or(0);
        let count_w = day.providers.iter().map(|p| p.attempts.to_string().len()).max().unwrap_or(0);
        lines.extend(day.providers.iter().map(|p| provider_row(p, name_w, count_w, lk)));
    }
    if !holds.is_empty() {
        lines.push(format!("{} {}", lk.faint("Now:"), lk.secondary(&holds.join(" · "))));
    }
    lines.join("\n")
}

fn provider_row(p: &ProviderDay, name_w: usize, count_w: usize, lk: &Look) -> String {
    let noun = if p.attempts == 1 { "attempt " } else { "attempts" };
    let mut row = format!(
        "  {}   {}",
        lk.ink(&pad_to_width(p.provider.as_str(), name_w)),
        lk.secondary(&format!("{:>count_w$} {noun}  {:>count_w$} ok", p.attempts, p.ok))
    );
    if p.failed() > 0 {
        let kinds: Vec<String> = p.failures.iter().map(|(kind, n)| format!("{kind} {n}")).collect();
        row.push_str(&format!("  {}", lk.alert(&format!("{} failed ({})", p.failed(), kinds.join(", ")))));
    }
    if p.cancelled > 0 {
        row.push_str(&format!("  {}", lk.faint(&format!("{} cancelled", p.cancelled))));
    }
    if let Some(ms) = p.median_ms {
        row.push_str(&format!("  {}", lk.faint(&format!("median {}", human_duration(ms)))));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::look::DARK;
    use crate::render::{ColorDepth, Style};
    use kael_backend::ProviderId;

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, DARK)
    }

    fn day(provider: ProviderId, attempts: usize, ok: usize, failures: &[(&str, usize)], median_ms: Option<u64>) -> ProviderDay {
        let failures = failures.iter().map(|(k, n)| (k.to_string(), *n)).collect();
        ProviderDay { provider, attempts, ok, cancelled: 0, failures, median_ms }
    }

    #[test]
    fn a_day_reads_as_aligned_plain_lines() {
        let summary = DaySummary {
            turns: 37,
            failovers: 4,
            providers: vec![
                day(ProviderId::Claude, 31, 29, &[("limit", 1), ("network", 1)], Some(18_000)),
                day(ProviderId::Codex, 8, 8, &[], None),
                day(ProviderId::Grok, 1, 0, &[("auth", 1)], None),
            ],
        };
        let holds = ["claude cooling down for 2h 10m".to_string(), "grok blocked: log in again".to_string()];
        let expected = "\
Last 24 hours · 37 turns · 4 failovers
  claude   31 attempts  29 ok  2 failed (limit 1, network 1)  median 18s
  codex     8 attempts   8 ok
  grok      1 attempt    0 ok  1 failed (auth 1)
Now: claude cooling down for 2h 10m · grok blocked: log in again";
        assert_eq!(health_text(&summary, &holds, &plain()), expected);
    }

    #[test]
    fn an_empty_day_says_so() {
        assert_eq!(health_text(&DaySummary::default(), &[], &plain()), "No turns in the last 24 hours.");
    }
}
