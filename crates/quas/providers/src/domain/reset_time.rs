//! Remembering which providers hit their usage limit, so the router skips them
//! until they reset instead of paying a failed turn to rediscover it.
//!
//! Time is always passed in (`now_ms`), wall-clock text is resolved through an
//! injected [`Resolver`], zone names are checked through an injected [`ZoneExists`],
//! and the file path is always a parameter, so every rule here is testable without a
//! clock, `date`, the zone database, or the real state directory.

pub mod cooldowns;
mod duration;
pub mod resolver;
#[cfg(test)]
mod tests;
pub mod wall_clock;

use wall_clock::wall_clock_ms;

const SECOND_MS: u64 = 1000;
const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const DAY_MS: u64 = 24 * HOUR_MS;
/// Used when the CLI gave no reset time we can read. An hour is long enough not to
/// hammer a limited provider and short enough to recover the same day.
const DEFAULT_MS: u64 = HOUR_MS;
/// Never trust a parsed reset to be shorter than this (clock skew, "resets now").
const MIN_MS: u64 = MINUTE_MS;
/// Never wait longer than the longest plan window (weekly limits), so one bad
/// timestamp cannot disable a provider for months.
const MAX_MS: u64 = 8 * DAY_MS;
/// Epoch values at or above this are milliseconds; below it, seconds. 1e11 s is the
/// year 5138 and 1e11 ms is 1973, so real timestamps never straddle the line.
const MS_THRESHOLD: u64 = 100_000_000_000;
/// Reset text longer than this is not a reset time; it is never handed to `date`.
const MAX_TEXT_LEN: usize = 64;

/// Turns wall-clock text (and an optional IANA zone) into epoch seconds, or `None`.
/// Injected so the domain never runs `date`.
pub type Resolver<'a> = &'a dyn Fn(&str, Option<&str>) -> Option<u64>;

/// Whether a zone name is a real IANA zone. Injected so tests need no zone database;
/// production supplies the system zone database.
pub type ZoneExists<'a> = &'a dyn Fn(&str) -> bool;


/// Parse a reset time without accepting named zones, using an injected resolver.
#[cfg(any(test, feature = "testing"))]
pub fn cooldown_ms_with(resets_at: Option<&str>, now_ms: u64, resolve: Resolver) -> u64 {
    cooldown_ms_in(resets_at, now_ms, resolve, &|_| false)
}

/// Parse a reset time if readable, returning the clamped wait in ms; `None` if absent
/// or unreadable.
pub fn parsed_cooldown_ms_in(resets_at: Option<&str>, now_ms: u64, resolve: Resolver, zone_exists: ZoneExists) -> Option<u64> {
    let reset_ms = resets_at
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| reset_instant_ms(s, now_ms, resolve, zone_exists))?;
    Some(reset_ms.saturating_sub(now_ms).clamp(MIN_MS, MAX_MS))
}

/// A zone is accepted only if it is
/// exactly `UTC`/`GMT` or `zone_exists` says it is a real IANA zone. An abbreviation
/// such as `PST` is ambiguous (and `date` would silently read it as UTC), so it is as
/// unreadable as any other unknown zone.
///
/// A bare time of day that is not in the future means tomorrow. A date with no year
/// that is not in the future (said on Dec 31: "Jan 2 5pm") means next year, if that is
/// within the 8-day cap. Anything unreadable (or nothing) means [`DEFAULT_MS`]; any
/// result is clamped to [1 minute, 8 days].
pub fn cooldown_ms_in(resets_at: Option<&str>, now_ms: u64, resolve: Resolver, zone_exists: ZoneExists) -> u64 {
    parsed_cooldown_ms_in(resets_at, now_ms, resolve, zone_exists).unwrap_or(DEFAULT_MS)
}

/// The reset instant (epoch ms) the text names, by form: epoch, duration, wall clock.
fn reset_instant_ms(text: &str, now_ms: u64, resolve: Resolver, zone_exists: ZoneExists) -> Option<u64> {
    if text.bytes().all(|b| b.is_ascii_digit()) {
        let n: u64 = text.parse().ok()?;
        return Some(if n >= MS_THRESHOLD { n } else { n.saturating_mul(1000) });
    }
    if let Some(d) = duration::parse_duration_ms(text) {
        return Some(now_ms.saturating_add(d));
    }
    wall_clock_ms(text, now_ms, resolve, zone_exists)
}
