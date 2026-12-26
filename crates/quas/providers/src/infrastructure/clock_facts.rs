//! System clock and zone database adapters for reset-time parsing.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::domain::reset_time::resolver::{is_safe_zone, zone_is_known};
use crate::domain::reset_time::wall_clock::is_safe_text;

pub fn system_zone_exists(zone: &str) -> bool {
    zone_in_dir(Path::new("/usr/share/zoneinfo"), zone)
}

pub fn zone_in_dir(root: &Path, zone: &str) -> bool {
    if !is_safe_zone(zone) {
        return false;
    }
    let (Ok(root), Ok(file)) = (root.canonicalize(), root.join(zone).canonicalize()) else { return false };
    let mut magic = [0u8; 4];
    file.starts_with(&root)
        && std::fs::File::open(&file).and_then(|mut file| file.read_exact(&mut magic)).is_ok()
        && &magic == b"TZif"
}

pub fn system_date(text: &str, zone: Option<&str>) -> Option<u64> {
    if !is_safe_text(text) || text.contains(['(', ')']) || !zone.is_none_or(|zone| is_safe_zone(zone) && zone_is_known(zone, &system_zone_exists)) {
        return None;
    }
    if let Some(secs) = parse_iso8601_with_offset(text) {
        return Some(secs);
    }
    if let Some(secs) = gnu_date(text, zone) {
        return Some(secs);
    }
    structured_wall_clock_resolve(text, zone)
}

fn date_cmd(args: &[&str], zone: Option<&str>) -> Option<String> {
    let mut cmd = Command::new("date");
    cmd.args(args).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null());
    if let Some(zone) = zone {
        cmd.env("TZ", zone);
    }
    let out = cmd.output().ok().filter(|output| output.status.success())?;
    String::from_utf8(out.stdout).ok().map(|s| s.trim().to_string())
}

fn gnu_date(text: &str, zone: Option<&str>) -> Option<u64> {
    date_cmd(&["-d", text, "+%s"], zone)?.parse().ok()
}

fn bsd_date(formatted: &str, zone: Option<&str>) -> Option<u64> {
    date_cmd(&["-j", "-f", "%Y-%m-%d %H:%M:%S", formatted, "+%s"], zone)?.parse().ok()
}

fn structured_wall_clock_resolve(text: &str, zone: Option<&str>) -> Option<u64> {
    let (year, month, day, hour, minute, second) = parse_wall_clock(text, zone)?;
    if matches!(zone, Some("UTC" | "GMT")) {
        return utc_epoch_secs(year, month, day, hour, minute, second);
    }
    let formatted = format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}");
    gnu_date(&formatted, zone).or_else(|| bsd_date(&formatted, zone))
}

fn today_in_zone(zone: Option<&str>) -> Option<(i32, u32, u32)> {
    if matches!(zone, Some("UTC" | "GMT")) {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        return Some(civil_from_days((secs / 86_400) as i64));
    }
    let ymd = date_cmd(&["+%Y-%m-%d"], zone)?;
    parse_ymd(&ymd)
}

fn parse_wall_clock(text: &str, zone: Option<&str>) -> Option<(i32, u32, u32, u32, u32, u32)> {
    let text = text.trim();
    if let Some((date_part, time_part)) = text.split_once(['T', 't']).or_else(|| {
        let (d, t) = text.split_once(' ')?;
        parse_ymd(d).map(|_| (d, t))
    }) {
        if let Some((y, m, d)) = parse_ymd(date_part) {
            let (hh, mm, ss) = parse_time_of_day(time_part)?;
            return valid_ymdhms(y, m, d, hh, mm, ss);
        }
    }
    if let Some((y, m, d)) = parse_ymd(text) {
        return valid_ymdhms(y, m, d, 0, 0, 0);
    }
    if let Some((hh, mm, ss)) = parse_time_of_day(text) {
        let (y, m, d) = today_in_zone(zone)?;
        return valid_ymdhms(y, m, d, hh, mm, ss);
    }
    parse_month_day_time(text, zone)
}

fn parse_month_day_time(text: &str, zone: Option<&str>) -> Option<(i32, u32, u32, u32, u32, u32)> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.len() < 2 {
        return None;
    }
    let (month, day) = match (parse_month(tokens[0]), parse_day(tokens[1])) {
        (Some(m), Some(d)) => (m, d),
        _ => match (parse_day(tokens[0]), parse_month(tokens[1])) {
            (Some(d), Some(m)) => (m, d),
            _ => return None,
        },
    };
    let rest = &tokens[2..];
    let (year, time_tokens) = if let Some(y) = rest.first().and_then(|t| parse_year(t)) {
        (Some(y), &rest[1..])
    } else if let Some(y) = rest.last().and_then(|t| parse_year(t)) {
        (Some(y), &rest[..rest.len() - 1])
    } else {
        (None, rest)
    };
    let (hh, mm, ss) = if time_tokens.is_empty() {
        (0, 0, 0)
    } else {
        parse_time_of_day(&time_tokens.join(" "))?
    };
    let year = match year {
        Some(y) => y,
        None => today_in_zone(zone)?.0,
    };
    valid_ymdhms(year, month, day, hh, mm, ss)
}

fn is_ascii_digits(s: &str, range: std::ops::RangeInclusive<usize>) -> bool {
    range.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

fn parse_ymd(s: &str) -> Option<(i32, u32, u32)> {
    let mut parts = s.split('-');
    let ys = parts.next()?;
    let ms = parts.next()?;
    let ds = parts.next()?;
    if parts.next().is_some() || !is_ascii_digits(ys, 4..=4) || !is_ascii_digits(ms, 1..=2) || !is_ascii_digits(ds, 1..=2) {
        return None;
    }
    let y: i32 = ys.parse().ok()?;
    let m: u32 = ms.parse().ok()?;
    let d: u32 = ds.parse().ok()?;
    (1970..=9999).contains(&y).then_some((y, m, d))
}

fn parse_month(s: &str) -> Option<u32> {
    match s.trim_end_matches('.').to_ascii_lowercase().as_str() {
        "jan" | "january" => Some(1),
        "feb" | "february" => Some(2),
        "mar" | "march" => Some(3),
        "apr" | "april" => Some(4),
        "may" => Some(5),
        "jun" | "june" => Some(6),
        "jul" | "july" => Some(7),
        "aug" | "august" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "oct" | "october" => Some(10),
        "nov" | "november" => Some(11),
        "dec" | "december" => Some(12),
        _ => None,
    }
}

fn parse_day(s: &str) -> Option<u32> {
    let lower = s.to_ascii_lowercase();
    let digits = ["st", "nd", "rd", "th"].iter().find_map(|suf| lower.strip_suffix(suf)).unwrap_or(&lower);
    if !is_ascii_digits(digits, 1..=2) {
        return None;
    }
    digits.parse().ok().filter(|d| (1..=31).contains(d))
}

fn parse_year(s: &str) -> Option<i32> {
    is_ascii_digits(s, 4..=4).then(|| s.parse().ok()).flatten().filter(|y| (1970..=9999).contains(y))
}

fn parse_time_of_day(s: &str) -> Option<(u32, u32, u32)> {
    let lower = s.trim().to_ascii_lowercase();
    let (clock, pm) = if let Some(c) = lower.strip_suffix("am") {
        (c.trim_end(), Some(false))
    } else if let Some(c) = lower.strip_suffix("pm") {
        (c.trim_end(), Some(true))
    } else {
        (lower.as_str(), None)
    };
    let mut parts = clock.split(':');
    let hs = parts.next()?;
    if !is_ascii_digits(hs, 1..=2) {
        return None;
    }
    let mut hour: u32 = hs.parse().ok()?;
    let minute: u32 = match parts.next() {
        Some(ms) => {
            if !is_ascii_digits(ms, 1..=2) {
                return None;
            }
            ms.parse().ok()?
        }
        None => 0,
    };
    let second: u32 = match parts.next() {
        Some(ss) => {
            if !is_ascii_digits(ss, 1..=2) {
                return None;
            }
            ss.parse().ok()?
        }
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    match pm {
        Some(is_pm) => {
            if !(1..=12).contains(&hour) {
                return None;
            }
            hour = match (hour, is_pm) {
                (12, false) => 0,
                (12, true) => 12,
                (h, true) => h + 12,
                (h, false) => h,
            };
        }
        None if !clock.contains(':') => return None,
        None => {}
    }
    (hour <= 23 && minute <= 59 && second <= 59).then_some((hour, minute, second))
}

fn valid_ymdhms(y: i32, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> Option<(i32, u32, u32, u32, u32, u32)> {
    let max_d = days_in_month(y, m)?;
    (d >= 1 && d <= max_d && hh <= 23 && mm <= 59 && ss <= 59).then_some((y, m, d, hh, mm, ss))
}

fn days_in_month(y: i32, m: u32) -> Option<u32> {
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(if leap { 29 } else { 28 }),
        _ => None,
    }
}

pub(super) fn parse_iso8601_with_offset(text: &str) -> Option<u64> {
    let (date_part, rest) = text.split_once(['T', 't'])?;
    let (y, m, d) = parse_ymd(date_part)?;
    let (time_and_frac, offset_s) = if let Some(t) = rest.strip_suffix(['Z', 'z']) {
        (t, 0i64)
    } else if let Some(pos) = rest.rfind(['+', '-']) {
        let (t, off) = rest.split_at(pos);
        (t, parse_iso_offset(off)?)
    } else {
        return None;
    };
    let hms = match time_and_frac.split_once('.') {
        Some((main, frac)) if !frac.is_empty() && frac.bytes().all(|b| b.is_ascii_digit()) => main,
        Some(_) => return None,
        None => time_and_frac,
    };
    let mut parts = hms.split(':');
    let hs = parts.next()?;
    let ms = parts.next()?;
    let ss = parts.next()?;
    if parts.next().is_some() || !is_ascii_digits(hs, 2..=2) || !is_ascii_digits(ms, 2..=2) || !is_ascii_digits(ss, 2..=2) {
        return None;
    }
    let (hh, mm, sec): (u32, u32, u32) = (hs.parse().ok()?, ms.parse().ok()?, ss.parse().ok()?);
    valid_ymdhms(y, m, d, hh, mm, sec)?;
    let utc = utc_epoch_secs(y, m, d, hh, mm, sec)? as i64;
    u64::try_from(utc - offset_s).ok()
}

fn parse_iso_offset(off: &str) -> Option<i64> {
    let (sign, rest) = match off.as_bytes().first()? {
        b'+' => (1i64, &off[1..]),
        b'-' => (-1i64, &off[1..]),
        _ => return None,
    };
    let (hs, ms) = if let Some((h, m)) = rest.split_once(':') {
        (h, m)
    } else if rest.len() == 4 {
        (&rest[..2], &rest[2..])
    } else {
        return None;
    };
    if !is_ascii_digits(hs, 2..=2) || !is_ascii_digits(ms, 2..=2) {
        return None;
    }
    let (hh, mm) = (hs.parse::<i64>().ok()?, ms.parse::<i64>().ok()?);
    ((0..=23).contains(&hh) && (0..=59).contains(&mm)).then_some(sign * (hh * 3600 + mm * 60))
}

fn utc_epoch_secs(y: i32, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> Option<u64> {
    let days = days_from_civil(i64::from(y), i64::from(m), i64::from(d));
    u64::try_from(days * 86_400 + i64::from(hh) * 3600 + i64::from(mm) * 60 + i64::from(ss)).ok()
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    ((y + i64::from(m <= 2)) as i32, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::reset_time::wall_clock::{normalize_for_date, split_zone};

    #[cfg(unix)]
    #[test]
    fn a_zone_must_be_a_tzif_file_inside_the_zone_directory() {
        let dir = kael_testkit::scratch_dir::scratch_dir("cooldown", "zones");
        let root = dir.join("zoneinfo");
        std::fs::create_dir_all(root.join("Asia")).unwrap();
        std::fs::write(root.join("Asia/Jakarta"), b"TZif2 rest of the file").unwrap();
        std::fs::write(root.join("zone.tab"), b"# not a zone").unwrap();
        std::fs::write(dir.join("outside"), b"TZif2 but outside").unwrap();
        std::os::unix::fs::symlink(dir.join("outside"), root.join("Escape")).unwrap();
        std::os::unix::fs::symlink(root.join("Asia/Jakarta"), root.join("Alias")).unwrap();
        for ok in ["Asia/Jakarta", "Alias"] {
            assert!(zone_in_dir(&root, ok), "{ok}");
        }
        for bad in ["PST", "Not/AZone", "Asia", "zone.tab", "Escape", "../outside", "/etc/passwd", "", "Asia/../zone.tab"] {
            assert!(!zone_in_dir(&root, bad), "{bad}");
        }
        assert!(!zone_in_dir(&dir.join("missing"), "Asia/Jakarta"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_real_resolver_refuses_abbreviations_and_unknown_zones() {
        for zone in ["PST", "Not/AZone", "../etc", "/etc/passwd", ""] {
            assert_eq!(system_date("5pm", Some(zone)), None);
        }
        let long = "a".repeat(500);
        for text in ["$(touch /tmp/pwned)", "`id`", "5pm; rm -rf /", "5pm && ls", "5pm | cat", "@1760000000", "\"5pm\"", "5pm\n6pm", "5pm (Asia/Jakarta; ls)", "5pm (../../etc/passwd)", "5pm (/etc/passwd)", "5pm (-x)", "5pm ()", "(Asia/Jakarta)", "5pm (Asia/Jakarta", "5pm )", "5pm (a) (b", "17 h\u{e9}", "\u{0}", &long] {
            assert_eq!(system_date(text, None), None, "{text:?}");
        }
        for bad_wall in ["2026-11-20T17:00:00.abcZ", "2026-11-20T17:00:00+07:+00", "2026-02-30 12:00:00", "+5pm"] {
            assert_eq!(structured_wall_clock_resolve(bad_wall, Some("UTC")), None, "{bad_wall}");
            assert_eq!(parse_iso8601_with_offset(bad_wall), None, "{bad_wall}");
        }
    }

    #[test]
    fn the_real_resolver_runs_date_when_it_exists() {
        assert_eq!(system_date("2026-11-20T17:00:00Z", None), Some(1_795_194_000));
        assert_eq!(system_date("2026-11-20T17:00:00.250+07:00", None), Some(1_795_168_800));
        assert_eq!(system_date(&normalize_for_date("Dec 21st, 2026 9:00 AM"), Some("UTC")), Some(1_797_843_600));
        assert_eq!(system_date(&normalize_for_date("20 Nov 2026 5pm"), Some("UTC")), Some(1_795_194_000));
        assert_eq!(system_date(&normalize_for_date("Nov 24 2026"), Some("UTC")), Some(1_795_478_400));
        if zone_is_known("Asia/Jakarta", &system_zone_exists) {
            assert_eq!(
                system_date(&normalize_for_date("Dec 21st, 2026 9:00 AM"), Some("Asia/Jakarta")),
                Some(1_797_843_600 - 7 * 3600)
            );
            let at = system_date("2:10pm", Some("Asia/Jakarta")).expect("2:10pm WIB");
            assert_eq!((at + 7 * 3600) % 86_400, 14 * 3600 + 10 * 60);
        }
        for text in ["5pm (Asia/Jakarta)", "Nov 20, 5pm (Asia/Jakarta)", "Nov 20 at 5:30pm (UTC)", "Nov 24 (UTC)"] {
            let (body, zone) = split_zone(text).unwrap();
            if zone.is_some_and(|zone| !zone_is_known(zone, &system_zone_exists)) {
                continue;
            }
            assert!(system_date(&normalize_for_date(body), zone).is_some(), "{text}");
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        if let Some(at) = gnu_date("1 hour", None) {
            assert!((now + 3590..=now + 3700).contains(&at), "{at} vs {now}");
        }
    }
}
