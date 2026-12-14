//! Pure UTC conversions for supplied dates and timestamps.
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// `YYYY-MM-DD` (UTC) for a unix time.
pub fn date(unix: i64) -> String {
    let (y, m, d) = civil(unix.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// `YYYY-MM-DDThh:mm:ssZ` for a unix time.
pub fn rfc3339(unix: i64) -> String {
    let s = unix.rem_euclid(86_400);
    format!("{}T{:02}:{:02}:{:02}Z", date(unix), s / 3600, s % 3600 / 60, s % 60)
}

/// Days since 1970-01-01 to (year, month, day). Howard Hinnant's `civil_from_days`.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// True for a well-formed `YYYY-MM-DD`, which then compares correctly as a string.
pub fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` that exists (`2026-02-30` is `None`).
pub fn days_of(date: &str) -> Option<i64> {
    if !is_date(date) {
        return None;
    }
    parse(date).map(|start| start.div_euclid(86_400))
}

/// Days since 1970-01-01 of a civil date. Howard Hinnant's `days_from_civil`. cpt-adapter's
/// `unix_of_rfc3339` keeps a copy (it may depend on nothing of cpt's); `src/clock.rs` tests
/// that the two agree.
fn days(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Unix seconds of `YYYY-MM-DD` (that day's start, UTC) or `YYYY-MM-DDThh:mm[:ss]` followed
/// by `Z` or `±hh:mm`. A time without a zone is refused: when a person said something is a
/// fact to keep, and "09:00" means nothing without where.
pub fn parse(s: &str) -> Option<i64> {
    let s = s.trim();
    let num = |a: &str| -> Option<i64> { (!a.is_empty() && a.bytes().all(|c| c.is_ascii_digit())).then(|| a.parse().ok()).flatten() };
    let (y, m, d) = (num(s.get(0..4)?)?, num(s.get(5..7)?)? as u32, num(s.get(8..10)?)? as u32);
    if s.as_bytes().get(4) != Some(&b'-') || s.as_bytes().get(7) != Some(&b'-') || !(1..=12).contains(&m) || d == 0 {
        return None;
    }
    let day = days(y, m, d);
    // The day must exist (2026-02-30 is refused).
    if date(day * 86_400) != s[..10] {
        return None;
    }
    if s.len() == 10 {
        return Some(day * 86_400);
    }
    let t = s.get(10..)?.strip_prefix(['T', ' '])?;
    let i = t.find(['Z', '+', '-'])?;
    let (clock, zone) = (&t[..i], &t[i..]);
    let parts: Vec<&str> = clock.split(':').collect();
    let (h, mi, sec) = match parts.as_slice() {
        [h, m] => (num(h)?, num(m)?, 0),
        [h, m, s] => (num(h)?, num(m)?, num(s.split('.').next()?)?),
        _ => return None,
    };
    if h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    let offset = match zone {
        "Z" => 0,
        z => {
            let sign = if z.starts_with('-') { -1 } else { 1 };
            let (zh, zm) = z[1..].split_once(':')?;
            if zh.len() != 2 || zm.len() != 2 {
                return None;
            }
            sign * (num(zh)? * 3600 + num(zm)? * 60)
        }
    };
    Some(day * 86_400 + h * 3600 + mi * 60 + sec - offset)
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_times() {
        assert_eq!(super::parse("2026-12-04T06:34:56Z"), Some(1_796_366_096));
        assert_eq!(super::parse("2026-12-04T15:34:56+09:00"), Some(1_796_366_096));
        assert_eq!(super::parse("2026-12-04"), Some(1_796_342_400));
        assert_eq!(super::parse("2000-02-29"), Some(951_782_400));
        assert_eq!(super::parse("2026-02-30"), None);
        assert_eq!(super::parse("2026-12-04T15:34"), None);
        assert_eq!(super::parse("2026-12-04 15:34+09:00"), Some(1_796_366_040));
    }

    #[test]
    fn days_of_a_date() {
        assert_eq!(super::days_of("1970-01-01"), Some(0));
        assert_eq!(super::days_of("1970-01-02"), Some(1));
        assert_eq!(super::days_of("1969-12-31"), Some(-1));
        assert_eq!(super::days_of("2026-12-06").unwrap() - super::days_of("2025-12-06").unwrap(), 365);
        assert_eq!(super::days_of("2024-03-01").unwrap() - super::days_of("2024-02-28").unwrap(), 2);
        // A day that does not exist, or more than a date, is no date.
        assert_eq!(super::days_of("2026-02-30"), None);
        assert_eq!(super::days_of("2026-12-06T00:00:00Z"), None);
        assert_eq!(super::days_of("2026-1-0106"), None);
    }

    #[test]
    fn known_dates() {
        assert_eq!(super::date(0), "1970-01-01");
        assert_eq!(super::rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(super::rfc3339(1_796_366_096), "2026-12-04T06:34:56Z");
    }
}
