//! When something was, in the computer's own time zone: the time of day, with the day when that
//! isn't today.

use jiff::{tz::TimeZone, Timestamp, Zoned};

/// "4:38 PM" for a moment in ms since the epoch.
pub fn wall_clock(ms: u64) -> String {
    at(ms, &TimeZone::system()).map_or_else(String::new, |then| clock(&then))
}

/// "4:05 PM" for a moment today, "Nov 24, 4:05 PM" for one this year, and else with the year.
pub fn dated(ms: u64) -> String {
    let zone = TimeZone::system();
    let now = Timestamp::now().to_zoned(zone.clone());
    at(ms, &zone).map_or_else(String::new, |then| on_day(&then, &now))
}

fn at(ms: u64, zone: &TimeZone) -> Option<Zoned> {
    // Zero is a time the engine never kept (a turn saved before it did), not midnight in 1970.
    let ms = i64::try_from(ms).ok().filter(|&ms| ms != 0)?;
    let then = Timestamp::from_millisecond(ms).ok()?;
    Some(then.to_zoned(zone.clone()))
}

fn clock(then: &Zoned) -> String {
    then.strftime("%-I:%M %p").to_string()
}

fn on_day(then: &Zoned, now: &Zoned) -> String {
    let day = if then.date() == now.date() {
        return clock(then);
    } else if then.year() == now.year() {
        then.strftime("%b %-d")
    } else {
        then.strftime("%b %-d, %Y")
    };
    format!("{day}, {}", clock(then))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(then: &str) -> Option<String> {
        let now: Zoned = "2026-12-22T09:30[America/New_York]".parse().ok()?;
        let then: Zoned = format!("{then}[America/New_York]").parse().ok()?;
        Some(on_day(&then, &now))
    }

    #[test]
    fn a_day_that_is_not_today_is_named_and_the_year_when_it_is_another() {
        assert_eq!(said("2026-12-22T00:05").as_deref(), Some("12:05 AM"));
        assert_eq!(said("2026-12-21T23:55").as_deref(), Some("Dec 21, 11:55 PM"));
        assert_eq!(said("2026-11-04T16:05").as_deref(), Some("Nov 4, 4:05 PM"));
        assert_eq!(said("2025-12-22T16:05").as_deref(), Some("Dec 22, 2025, 4:05 PM"));
    }

    #[test]
    fn a_time_never_kept_says_nothing() {
        assert_eq!(wall_clock(0), "");
        assert_eq!(dated(0), "");
        assert!(at(1, &TimeZone::UTC).is_some());
    }
}
