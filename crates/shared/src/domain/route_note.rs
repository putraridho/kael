//! Why a turn went to its model, as recorded beside the turn: which rule picked it, what
//! shaped the chain, the task and how sure the judgment was, and every provider's quota as the
//! router saw it at that moment. Without the quota a good rule and a lucky week look alike;
//! with it, a route can be judged against what was really available.
//!
//! Plain names and whole numbers only (no prompt, no path), so the line stays as shareable as
//! the rest of the audit log (see [`crate::domain::audit`]).

/// The route of a turn's last attempt and the quota it was decided against.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RouteNote {
    /// The rule that picked the model (`first_turn`, `switched`, `pinned_model`, …).
    pub rule: String,
    /// What changed the chain before the rule picked from it (`steered_off`, `learned`, …).
    pub shaped_by: Vec<String>,
    /// The task type the route was chosen for.
    pub task: String,
    /// The judgment's confidence in `task`, in hundredths; `None` when Jev did not judge it.
    pub confidence: Option<u8>,
    /// Each provider's quota as the router read it; a provider with no reading is left out.
    pub quota: Vec<QuotaSeen>,
}

/// One plan window of a provider, or a provider that is waiting out a limit, at decision time.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QuotaSeen {
    pub provider: String,
    /// The plan window (`five_hour`, `seven_day`); `None` when only a cooldown is known.
    pub window: Option<String>,
    /// How much of the window is used, in whole percent.
    pub used_pct: Option<u16>,
    /// When the window resets, in seconds since 1970, when the CLI said.
    pub resets_at_s: Option<u64>,
    /// Seconds left before a provider that hit its limit is tried again.
    pub cooldown_s: Option<u64>,
}

/// A judgment's confidence (0..1) in hundredths, as the `[route]` line rounds it.
pub fn hundredths(confidence: f64) -> u8 {
    (confidence.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// One plan window as read: the window's name, the used fraction and when it resets.
pub type WindowReading<'a> = (&'a str, f64, Option<u64>);

/// The rows for one provider: one per plan window read, the cooldown on the first; a provider
/// cooling down with no plan reading gets a row of its own; nothing known, no row.
pub fn quota_rows(provider: &str, windows: &[WindowReading<'_>], cooldown_ms: Option<u64>) -> Vec<QuotaSeen> {
    let cooldown_s = cooldown_ms.filter(|ms| *ms > 0).map(|ms| ms.div_ceil(1000));
    let mut rows: Vec<QuotaSeen> = windows
        .iter()
        .map(|(window, used, resets_at_s)| QuotaSeen {
            provider: provider.to_string(),
            window: Some((*window).to_string()),
            used_pct: Some((used.max(0.0) * 100.0).round().min(f64::from(u16::MAX)) as u16),
            resets_at_s: *resets_at_s,
            cooldown_s: None,
        })
        .collect();
    match rows.first_mut() {
        Some(first) => first.cooldown_s = cooldown_s,
        None if cooldown_s.is_some() => rows.push(QuotaSeen { provider: provider.to_string(), cooldown_s, ..QuotaSeen::default() }),
        None => {}
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_becomes_whole_percent_rows_with_the_cooldown_on_the_first() {
        let rows = quota_rows("codex", &[("five_hour", 0.914, Some(1_766_451_600)), ("seven_day", 0.6, None)], Some(1_500));
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].window.as_deref(), rows[0].used_pct, rows[0].resets_at_s, rows[0].cooldown_s), (Some("five_hour"), Some(91), Some(1_766_451_600), Some(2)));
        assert_eq!((rows[1].window.as_deref(), rows[1].used_pct, rows[1].cooldown_s), (Some("seven_day"), Some(60), None));
    }

    #[test]
    fn a_cooldown_alone_is_a_row_and_nothing_known_is_none() {
        let rows = quota_rows("gemini", &[], Some(60_000));
        assert_eq!(rows, vec![QuotaSeen { provider: "gemini".into(), cooldown_s: Some(60), ..QuotaSeen::default() }]);
        assert!(quota_rows("grok", &[], None).is_empty());
        assert!(quota_rows("grok", &[], Some(0)).is_empty(), "a cooldown that has run out is no cooldown");
    }

    #[test]
    fn confidence_is_kept_as_the_route_line_rounds_it() {
        assert_eq!((hundredths(0.644), hundredths(0.645), hundredths(1.3), hundredths(-1.0)), (64, 65, 100, 0));
    }
}
