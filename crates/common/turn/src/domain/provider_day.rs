//! How each provider did over the last day, summed up from the attempts in the turn log.
//! Pure: the rows and the time now are passed in.

use std::collections::BTreeMap;

use kael_backend::ProviderId;

/// How far back the summary looks.
pub const WINDOW_MS: u64 = 24 * 60 * 60 * 1000;

/// One attempt as the turn log remembers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedAttempt {
    pub ts_ms: u64,
    pub provider: ProviderId,
    /// 1 for a turn's first attempt; higher means the turn failed over to this one.
    pub attempt: u32,
    pub ok: bool,
    /// The log's name for what went wrong (`quota`, `network`, `cancelled`, ...).
    pub error_kind: Option<String>,
    pub wall_ms: u64,
}

/// One provider's day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderDay {
    pub provider: ProviderId,
    pub attempts: usize,
    pub ok: usize,
    /// Attempts the user stopped: neither an answer nor the provider's failure.
    pub cancelled: usize,
    /// Failures by kind, most frequent first, then by name.
    pub failures: Vec<(String, usize)>,
    /// Median wall time of the attempts that answered.
    pub median_ms: Option<u64>,
}

impl ProviderDay {
    pub fn failed(&self) -> usize {
        self.failures.iter().map(|(_, n)| n).sum()
    }
}

/// Every provider's day.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DaySummary {
    /// First attempts: one per turn.
    pub turns: usize,
    /// Attempts after a turn's first.
    pub failovers: usize,
    /// Most attempts first.
    pub providers: Vec<ProviderDay>,
}

impl DaySummary {
    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }
}

/// The middle value of sorted numbers (the mean of the middle two for an even count).
pub fn median(sorted: &[u64]) -> Option<u64> {
    match sorted.len() {
        0 => None,
        n if n % 2 == 1 => Some(sorted[n / 2]),
        n => Some((sorted[n / 2 - 1] + sorted[n / 2]) / 2),
    }
}

/// A logged failure kind in the user's words: a quota is a "limit".
fn failure_word(kind: Option<&str>) -> String {
    match kind {
        Some("quota") => "limit".to_string(),
        Some(k) => k.replace('_', " "),
        None => "other".to_string(),
    }
}

/// Sum up the attempts of the [`WINDOW_MS`] before `now_ms`; older ones are ignored.
pub fn summarize(rows: &[LoggedAttempt], now_ms: u64) -> DaySummary {
    #[derive(Default)]
    struct Acc {
        attempts: usize,
        ok: usize,
        cancelled: usize,
        failures: BTreeMap<String, usize>,
        times: Vec<u64>,
    }
    let since = now_ms.saturating_sub(WINDOW_MS);
    let mut summary = DaySummary::default();
    let mut by_provider: BTreeMap<&str, (ProviderId, Acc)> = BTreeMap::new();
    for row in rows.iter().filter(|r| r.ts_ms >= since) {
        if row.attempt > 1 {
            summary.failovers += 1;
        } else {
            summary.turns += 1;
        }
        let (_, acc) = by_provider.entry(row.provider.as_str()).or_insert_with(|| (row.provider, Acc::default()));
        acc.attempts += 1;
        if row.ok {
            acc.ok += 1;
            acc.times.push(row.wall_ms);
        } else if row.error_kind.as_deref() == Some("cancelled") {
            acc.cancelled += 1;
        } else {
            *acc.failures.entry(failure_word(row.error_kind.as_deref())).or_default() += 1;
        }
    }
    summary.providers = by_provider
        .into_values()
        .map(|(provider, mut acc)| {
            acc.times.sort_unstable();
            let mut failures: Vec<(String, usize)> = acc.failures.into_iter().collect();
            failures.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            ProviderDay { provider, attempts: acc.attempts, ok: acc.ok, cancelled: acc.cancelled, failures, median_ms: median(&acc.times) }
        })
        .collect();
    summary.providers.sort_by_key(|p| std::cmp::Reverse(p.attempts));
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 10 * WINDOW_MS;

    fn row(provider: ProviderId, attempt: u32, error_kind: Option<&str>, wall_ms: u64) -> LoggedAttempt {
        LoggedAttempt { ts_ms: NOW - 1_000, provider, attempt, ok: error_kind.is_none(), error_kind: error_kind.map(String::from), wall_ms }
    }

    #[test]
    fn no_rows_is_an_empty_summary() {
        let s = summarize(&[], NOW);
        assert!(s.is_empty());
        assert_eq!(s, DaySummary::default());
    }

    #[test]
    fn providers_are_counted_apart_with_failovers_and_failure_kinds() {
        use ProviderId::{Claude, Codex};
        let rows = [
            row(Codex, 2, None, 5_000),
            row(Claude, 1, Some("quota"), 100),
            row(Claude, 1, Some("network"), 100),
            row(Claude, 1, Some("network"), 100),
            row(Claude, 1, Some("cancelled"), 100),
            row(Claude, 1, None, 9_000),
        ];
        let s = summarize(&rows, NOW);
        assert_eq!((s.turns, s.failovers), (5, 1));
        let claude = &s.providers[0];
        assert_eq!((claude.provider, claude.attempts, claude.ok, claude.cancelled, claude.failed()), (Claude, 5, 1, 1, 3));
        assert_eq!(claude.failures, [("network".to_string(), 2), ("limit".to_string(), 1)]);
        assert_eq!((s.providers[1].provider, s.providers[1].ok, s.providers[1].failed()), (Codex, 1, 0));
    }

    #[test]
    fn rows_older_than_a_day_are_ignored() {
        let mut old = row(ProviderId::Claude, 1, None, 1);
        old.ts_ms = NOW - WINDOW_MS - 1;
        let mut edge = row(ProviderId::Codex, 1, None, 1);
        edge.ts_ms = NOW - WINDOW_MS;
        let s = summarize(&[old, edge], NOW);
        assert_eq!(s.turns, 1);
        assert_eq!(s.providers[0].provider, ProviderId::Codex);
    }

    #[test]
    fn the_median_is_of_answered_attempts() {
        let mut rows: Vec<LoggedAttempt> = [9_000, 1_000, 4_000].map(|ms| row(ProviderId::Claude, 1, None, ms)).to_vec();
        rows.push(row(ProviderId::Claude, 1, Some("stalled"), 900_000));
        assert_eq!(summarize(&rows, NOW).providers[0].median_ms, Some(4_000));
        assert_eq!(median(&[1, 3]), Some(2));
        assert_eq!(median(&[]), None);
        assert_eq!(summarize(&[row(ProviderId::Grok, 1, Some("auth"), 1)], NOW).providers[0].median_ms, None);
    }
}
