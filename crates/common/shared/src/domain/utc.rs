//! UTC timestamps from epoch milliseconds and back, with no clock or locale involved.

/// `2026-11-17 10:04:05` UTC for an instant in ms since 1970, and the same with no
/// separators (`20261117-100405`) for file names.
pub fn utc_stamp(ms: u64) -> (String, String) {
    let secs = ms / 1000;
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    let (h, mi, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02}:{s:02} UTC"), format!("{y:04}{m:02}{d:02}-{h:02}{mi:02}{s:02}"))
}

/// `YYYY-MM-DDTHH:MM:SS[.fraction]` with `Z` or an offset (`+07:00`) as seconds since the epoch.
pub fn parse_utc(text: &str) -> Option<u64> {
    let (date, time) = text.split_once('T')?;
    let (time, ahead) = match (time.strip_suffix('Z'), time.rfind(['+', '-'])) {
        (Some(time), _) => (time, 0),
        (None, Some(at)) => {
            let (hours, minutes) = time[at + 1..].split_once(':')?;
            let ahead = hours.parse::<i64>().ok().filter(|h| (0..24).contains(h))? * 3600 + minutes.parse::<i64>().ok().filter(|m| (0..60).contains(m))? * 60;
            (&time[..at], if time[at..].starts_with('-') { -ahead } else { ahead })
        }
        (None, None) => return None,
    };
    let time = time.split_once('.').map_or(time, |(whole, _)| whole);
    let numbers = |s: &str, sep: char| -> Option<[u64; 3]> {
        let parts: Vec<u64> = s.split(sep).map(|p| p.parse().ok().filter(|_| p.len() <= 4)).collect::<Option<_>>()?;
        parts.try_into().ok()
    };
    let [year, month, day] = numbers(date, '-')?;
    let [hour, minute, second] = numbers(time, ':')?;
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = (y % 400) * 365 + (y % 400) / 4 - (y % 400) / 100 + day_of_year;
    let days = ((y / 400) * 146_097 + day_of_era).checked_sub(719_468)?;
    (days * 86_400 + hour * 3600 + minute * 60 + second).checked_add_signed(-ahead)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_stamps() {
        assert_eq!(utc_stamp(0), ("1970-01-01 00:00:00 UTC".to_string(), "19700101-000000".to_string()));
        assert_eq!(utc_stamp(1_794_909_845_000).0, "2026-11-17 10:04:05 UTC");
        assert_eq!(utc_stamp(951_782_400_000).0, "2000-02-29 00:00:00 UTC");
    }

    #[test]
    fn utc_timestamps_read_as_epoch_seconds() {
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc("2026-11-21T00:12:09.000Z"), Some(1_795_219_929));
        assert_eq!(parse_utc("2026-11-21T07:12:09.5+07:00"), Some(1_795_219_929));
        assert_eq!(parse_utc("2026-11-20T18:42:09-05:30"), Some(1_795_219_929));
        assert_eq!(parse_utc("1970-01-01T00:00:00+01:00"), None);
        assert_eq!(parse_utc("2026-11-21T00:12:09"), None, "no zone");
        assert_eq!(parse_utc("2026-13-01T00:00:00Z"), None);
    }
}
