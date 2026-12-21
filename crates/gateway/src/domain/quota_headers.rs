//! Claude's quota as Anthropic's response headers report it, read into the rows a turn's
//! route record keeps (see [`kael_shared::domain::route_note`]).
//!
//! A subscription login reports each window as `anthropic-ratelimit-unified-<window>-utilization`
//! (the used fraction) and `…-reset` (seconds since 1970). An API key reports
//! `anthropic-ratelimit-<kind>-limit` and `…-remaining` per kind (requests, tokens, …), from which
//! the used share is worked out; its reset is a date, which is not kept.

use kael_shared::domain::route_note::{quota_rows, QuotaSeen, WindowReading};

const PROVIDER: &str = "claude";
const PREFIX: &str = "anthropic-ratelimit-";
const UNIFIED: &str = "unified-";

/// A unified window's name as the rest of Kael spells it (`5h` is `five_hour`).
fn window_name(window: &str) -> &str {
    match window {
        "5h" => "five_hour",
        "7d" => "seven_day",
        other => other,
    }
}

/// The quota rows the headers of one response report; empty when they report none.
pub fn claude_quota<'a>(headers: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<QuotaSeen> {
    let headers: Vec<(&str, &str)> = headers.into_iter().filter_map(|(k, v)| Some((k.strip_prefix(PREFIX)?, v.trim()))).collect();
    let value = |name: String| headers.iter().find(|(k, _)| *k == name).map(|(_, v)| *v);
    let mut windows: Vec<(String, f64, Option<u64>)> = Vec::new();
    for (key, v) in &headers {
        if let Some(window) = key.strip_prefix(UNIFIED).and_then(|k| k.strip_suffix("-utilization")) {
            if let Ok(used) = v.parse::<f64>() {
                let resets = value(format!("{UNIFIED}{window}-reset")).and_then(|r| r.parse().ok());
                windows.push((window_name(window).to_string(), used, resets));
            }
        } else if let Some(kind) = key.strip_suffix("-limit").filter(|k| !k.starts_with(UNIFIED)) {
            let limit = v.parse::<f64>().ok().filter(|l| *l > 0.0);
            let remaining = value(format!("{kind}-remaining")).and_then(|r| r.parse::<f64>().ok());
            if let (Some(limit), Some(remaining)) = (limit, remaining) {
                windows.push((kind.to_string(), 1.0 - remaining / limit, None));
            }
        }
    }
    let readings: Vec<WindowReading<'_>> = windows.iter().map(|(w, u, r)| (w.as_str(), *u, *r)).collect();
    quota_rows(PROVIDER, &readings, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subscription_reports_each_window_used_and_when_it_resets() {
        let rows = claude_quota([
            ("anthropic-ratelimit-unified-status", "allowed"),
            ("anthropic-ratelimit-unified-5h-utilization", "0.42"),
            ("anthropic-ratelimit-unified-5h-reset", "1766451600"),
            ("anthropic-ratelimit-unified-7d-utilization", "0.913"),
            ("content-type", "text/event-stream"),
        ]);
        let seen: Vec<_> = rows.iter().map(|r| (r.provider.as_str(), r.window.as_deref(), r.used_pct, r.resets_at_s)).collect();
        assert_eq!(seen, vec![("claude", Some("five_hour"), Some(42), Some(1_766_451_600)), ("claude", Some("seven_day"), Some(91), None)]);
    }

    #[test]
    fn an_api_key_reports_the_used_share_of_each_limit() {
        let rows = claude_quota([
            ("anthropic-ratelimit-tokens-limit", "400000"),
            ("anthropic-ratelimit-tokens-remaining", "100000"),
            ("anthropic-ratelimit-tokens-reset", "2026-12-21T12:00:00Z"),
            ("anthropic-ratelimit-requests-limit", "0"),
            ("anthropic-ratelimit-requests-remaining", "0"),
        ]);
        let seen: Vec<_> = rows.iter().map(|r| (r.window.as_deref(), r.used_pct, r.resets_at_s)).collect();
        assert_eq!(seen, vec![(Some("tokens"), Some(75), None)], "a zero limit says nothing");
    }

    #[test]
    fn no_quota_headers_no_rows() {
        assert!(claude_quota([("retry-after", "30"), ("anthropic-ratelimit-unified-5h-utilization", "soon")]).is_empty());
    }
}
