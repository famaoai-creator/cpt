//! Convert calendar events to agenda conventions before proposing them.
use crate::clock;

/// One event as the calendar says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Which event (an item's id, an `.ics` UID).
    pub key: String,
    pub title: String,
    /// `YYYY-MM-DD` or RFC 3339 with its zone.
    pub start: String,
    pub end: Option<String>,
    pub cancelled: bool,
}

pub fn valid_zone(z: &str) -> bool {
    match z.as_bytes() {
        b"Z" => true,
        [b'+' | b'-', h, i, b':', m, n] if [h, i, m, n].iter().all(|v| v.is_ascii_digit()) => [*h, *i] <= *b"23" && *m <= b'5',
        _ => false,
    }
}

/// A title as the agenda keeps it: one line, at most 200 characters.
fn title_of(t: &str) -> String {
    let title: String = t
        .split(|c: char| c.is_control() || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .flat_map(|word| std::iter::once(' ').chain(word.chars()))
        .skip(1)
        .take(200)
        .collect();
    if title.is_empty() {
        "(no title)".into()
    } else {
        title
    }
}

fn time_of(input: &str, zone: Option<&str>) -> Result<(String, i64), String> {
    let t = input.trim();
    // Bound allocation and diagnostics before parsing externally supplied text.
    if t.len() > 64 {
        return Err("date or time exceeds 64 bytes".into());
    }
    let mut value = t.to_owned();
    if let Some(time) = t.get(11..).filter(|_| matches!(t.as_bytes().get(10), Some(b'T' | b' '))) {
        let split = time.find(['Z', '+', '-']).unwrap_or(time.len());
        let (wall, suffix) = time.split_at(split);
        let (whole, fraction) = wall.split_once('.').map_or((wall, None), |(w, f)| (w, Some(f)));
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let fields = if fraction.is_some() { 3..=3 } else { 2..=3 };
        if !fields.contains(&whole.split(':').count()) || !whole.split(':').all(|part| part.len() == 2 && digits(part)) || fraction.is_some_and(|f| !digits(f))
        {
            return Err("use HH:MM or HH:MM:SS with optional fractional seconds".into());
        }
        if suffix.is_empty() {
            let z = zone.filter(|z| valid_zone(z)).ok_or_else(|| format!("{t:?} has no zone: give the source's agenda a zone (\"+09:00\")"))?;
            value.push_str(z);
        } else if !valid_zone(suffix) {
            return Err(format!("{t:?} has an invalid zone: use Z or ±hh:mm"));
        }
    }
    let unix = clock::parse(&value).ok_or_else(|| format!("{t:?} is not a date or a time"))?;
    Ok((value, unix))
}

// UTC seconds are integral in the agenda. Compare remaining decimal digits
// without rounding when two endpoints fall in the same second.
fn fraction(t: &str) -> &str {
    t.split_once('.').map_or("", |(_, rest)| rest.split(['Z', '+', '-']).next().unwrap_or_default().trim_end_matches('0'))
}

impl Event {
    /// Calendar date ends are exclusive. The agenda stores the final included
    /// date, omitting it for a single day. Timed events compare UTC instants.
    pub fn normalize(mut self, zone: Option<&str>) -> Result<Self, String> {
        let (start, first) = time_of(&self.start, zone).map_err(|e| format!("start: {e}"))?;
        let end = match self.end.as_deref().filter(|e| !e.trim().is_empty()) {
            Some(e) => {
                let (end, until) = time_of(e, zone).map_err(|e| format!("end: {e}"))?;
                let day = clock::is_date(&start);
                if day != clock::is_date(&end) {
                    return Err("start and end must both be dates or both be times".into());
                }
                if day {
                    if until <= first {
                        return Err("end: use the day after the last day of the event".into());
                    }
                    (until - first > 86_400).then(|| clock::date(until - 86_400))
                } else {
                    if (until, fraction(&end)) < (first, fraction(&start)) {
                        return Err("end: time precedes start".into());
                    }
                    Some(end)
                }
            }
            None => None,
        };
        self.title = title_of(&self.title);
        self.start = start;
        self.end = end;
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_time_precision_and_limits() {
        for bad in ["10:00:00.Z", "10:00:00.3oopsZ", "10:00:00.1.2Z", "1:00Z", "10:00.1Z"] {
            assert!(time_of(&format!("2026-01-01T{bad}"), None).is_err());
        }
        assert!(time_of(&"9".repeat(100_000), None).unwrap_err().len() < 100);
        let (start, _) = time_of("2026-01-01T10:00:00.20", Some("+09:00")).unwrap();
        let event = Event { key: "a".into(), title: "t".into(), start, end: Some("2026-01-01T01:00:00.19Z".into()), cancelled: false };
        assert!(event.clone().normalize(None).is_err());
        assert!(Event { end: Some("2026-01-01T01:00:00.2Z".into()), ..event }.normalize(None).is_ok());
    }

    #[test]
    fn titles_collapse_separators_and_count_characters() {
        assert_eq!(title_of("  朝\0\t 会議　"), "朝 会議");
        assert_eq!(title_of("　\n"), "(no title)");
        assert_eq!(title_of(&"朝".repeat(201)), "朝".repeat(200));
    }
}
