//! UTC dates without a date library.

use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// `YYYY-MM-DD` (UTC) for a unix time.
pub fn date(unix: i64) -> String {
    let (y, m, d) = civil(unix.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Today (`YYYY-MM-DD`, UTC) for the rules of the tree at `root`: never earlier than the
/// day of the last line of its audit log, so a clock set back does not bring an ended
/// agreement back into force.
pub fn today(root: &std::path::Path) -> Result<String, String> {
    let now = date(now_unix());
    let index = crate::index::load(root)?;
    let logged = index.last_time().map(|t| t.get(..10).unwrap_or_default().to_owned()).unwrap_or_default();
    Ok(if logged > now { logged } else { now })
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
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    #[test]
    fn known_dates() {
        assert_eq!(super::date(0), "1970-01-01");
        assert_eq!(super::rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(super::rfc3339(1_796_366_096), "2026-12-04T06:34:56Z");
    }
}
