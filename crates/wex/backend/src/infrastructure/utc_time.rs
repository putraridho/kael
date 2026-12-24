//! UTC timestamps as providers write them, read without a date library.

/// `YYYY-MM-DDTHH:MM:SS[.fraction]Z` as seconds since the epoch.
pub(crate) fn parse_utc(text: &str) -> Option<u64> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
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
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_timestamps_read_as_epoch_seconds() {
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc("2026-11-21T00:12:09.000Z"), Some(1_795_219_929));
        assert_eq!(parse_utc("2026-11-21T00:12:09"), None, "no zone");
        assert_eq!(parse_utc("2026-13-01T00:00:00Z"), None);
    }
}
