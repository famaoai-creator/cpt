//! The policy's time zone and a rule's `hours`.

use super::*;

/// The policy's time zone: a fixed offset, or a named zone whose offset is read for each
/// moment (summer time). Never one offset taken at load for a named zone: a process that
/// runs across a change would be an hour off (model A7).
#[derive(Debug, Clone)]
pub enum Zone {
    Fixed(i64),
    Named(jiff::tz::TimeZone),
}

impl Default for Zone {
    fn default() -> Self {
        Zone::Fixed(0)
    }
}

impl Zone {
    /// The offset from UTC at unix second `at`, in seconds.
    pub fn offset_at(&self, at: i64) -> i64 {
        match self {
            Zone::Fixed(s) => *s,
            Zone::Named(tz) => jiff::Timestamp::from_second(at).map(|t| tz.to_offset(t).seconds() as i64).unwrap_or(0),
        }
    }
}

impl Policy {
    /// Unix second `at` moved to the policy's local time (its minute of the day and its day).
    pub fn local(&self, at: i64) -> i64 {
        at + self.zone.offset_at(at)
    }
}

/// `+09:00` / `-05:30`, or a time zone name of the built-in database (`Asia/Tokyo`).
pub fn parse_tz(tz: &str) -> Result<Zone, String> {
    let bad = || format!("tz is an offset like +09:00 or -05:00, or a time zone name like Asia/Tokyo; not {tz:?}");
    let (sign, rest) = match tz.as_bytes().first() {
        Some(b'+') => (1, &tz[1..]),
        Some(b'-') => (-1, &tz[1..]),
        _ => {
            if tz.is_empty() || tz.len() > 64 || !tz.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_+-".contains(&b)) {
                return Err(bad());
            }
            return jiff::tz::TimeZone::get(tz).map(Zone::Named).map_err(|_| bad());
        }
    };
    let (h, m) = rest.split_once(':').ok_or_else(bad)?;
    if !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let (h, m): (i64, i64) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    if h > 14 || m > 59 {
        return Err(bad());
    }
    Ok(Zone::Fixed(sign * (h * 3600 + m * 60)))
}

/// `HH:MM-HH:MM` in minutes of the day; a window past midnight wraps (22:00-06:00).
pub(super) fn parse_hours(h: &str) -> Result<(u32, u32), String> {
    let bad = || format!("hours are like 09:00-18:00; not {h:?}");
    let min = |s: &str| -> Result<u32, String> {
        let (a, b) = s.trim().split_once(':').ok_or_else(bad)?;
        let (a, b): (u32, u32) = (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?);
        if a > 24 || b > 59 || (a == 24 && b > 0) {
            return Err(bad());
        }
        Ok(a * 60 + b)
    };
    let (a, b) = h.split_once('-').ok_or_else(bad)?;
    let (a, b) = (min(a)?, min(b)?);
    if a == b {
        return Err(bad());
    }
    Ok((a, b))
}

/// Whether every minute of the window `inner` is one of `outer`.
pub fn narrower_hours(outer: &str, inner: &str) -> Result<bool, String> {
    parse_hours(outer)?;
    parse_hours(inner)?;
    Ok((0..24 * 60).all(|m| !in_window(inner, m) || in_window(outer, m)))
}

pub(super) fn in_window(h: &str, minute: u32) -> bool {
    match parse_hours(h) {
        Ok((a, b)) if a < b => minute >= a && minute < b,
        Ok((a, b)) => minute >= a || minute < b,
        Err(_) => false,
    }
}
