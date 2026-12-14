//! Read calendar formats without accessing the filesystem or the receiving agenda.
use serde_json::Value;

/// Events read from one item or file, at most.
const MAX_EVENTS: usize = 500;
/// One event as the calendar says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEvent {
    /// Which event (an item's id, an `.ics` UID).
    pub key: String,
    pub title: String,
    /// JSON timestamps are unvalidated. Date ends are exclusive.
    pub start: String,
    pub end: Option<String>,
    pub cancelled: bool,
}

fn or<'a>(v: &'a [String], default: &'a [&'a str]) -> Vec<&'a str> {
    if v.is_empty() {
        default.to_vec()
    } else {
        v.iter().map(String::as_str).collect()
    }
}

/// The event of one JSON item.
pub fn from_json(
    key: &str,
    item: &Value,
    title: &[String],
    start: &[String],
    end: &[String],
    cancellation: Option<(&str, &[String])>,
) -> Result<RawEvent, String> {
    let first = |ps: Vec<&str>| ps.into_iter().find_map(|p| item.pointer(p).and_then(Value::as_str).filter(|s| !s.trim().is_empty()));
    let title = first(or(title, &["/summary", "/title", "/subject"])).unwrap_or_default();
    let start = first(or(start, &["/start/dateTime", "/start/date", "/start"])).ok_or("no start")?;
    let end = first(or(end, &["/end/dateTime", "/end/date", "/end"]));
    let (field, words) = cancellation.map(|(field, words)| (field, or(words, &[]))).unwrap_or(("/status", vec!["cancelled"]));
    let cancelled = item.pointer(field).and_then(Value::as_str).is_some_and(|s| words.iter().any(|w| w.eq_ignore_ascii_case(s.trim())));
    Ok(RawEvent { key: key.into(), title: title.into(), start: start.into(), end: end.map(str::to_owned), cancelled })
}

/// The events of an iCalendar file (`VEVENT`s; a recurring event's rule is not expanded:
/// its first time, and each moved occurrence, are events of their own).
pub fn from_ics(text: &str, zone: Option<&str>) -> Result<Vec<RawEvent>, String> {
    // Lines folded with a leading space or tab are one.
    let mut physical = text.lines().peekable();
    let lines = std::iter::from_fn(|| {
        let mut line = physical.next()?.to_owned();
        while let Some(next) = physical.next_if(|l| l.starts_with([' ', '\t'])) {
            line.push_str(&next[1..]);
        }
        Some(line)
    });
    let unescape = |v: &str| v.replace("\\n", " ").replace("\\N", " ").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\");
    let mut out = Vec::new();
    let mut cur: Option<Vec<(String, Vec<String>, String)>> = None;
    for l in lines {
        if l.eq_ignore_ascii_case("BEGIN:VEVENT") {
            cur = Some(Vec::new());
            continue;
        }
        if l.eq_ignore_ascii_case("END:VEVENT") {
            let Some(props) = cur.take() else { continue };
            let get = |n: &str| props.iter().find(|(k, _, _)| k == n);
            let Some((_, _, uid)) = get("UID") else {
                continue;
            };
            let key = match get("RECURRENCE-ID") {
                Some((_, _, r)) => format!("{uid}@{r}"),
                None => uid.clone(),
            };
            let time = |n: &str| -> Result<Option<String>, String> {
                let Some((_, params, v)) = get(n) else {
                    return Ok(None);
                };
                let v = v.trim();
                let b = v.as_bytes();
                let date = |s: &str| format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..8]);
                if b.len() == 8 && b.iter().all(u8::is_ascii_digit) {
                    return Ok(Some(date(v)));
                }
                if (b.len() == 15 || (b.len() == 16 && b[15] == b'Z')) && b[8] == b'T' && b[..8].iter().chain(&b[9..15]).all(u8::is_ascii_digit) {
                    let t = format!("{}T{}:{}:{}", date(v), &v[9..11], &v[11..13], &v[13..15]);
                    if v.ends_with('Z') {
                        return Ok(Some(format!("{t}Z")));
                    }
                    let tz = params.iter().find_map(|p| p.strip_prefix("TZID="));
                    return match zone {
                        Some(z) => Ok(Some(format!("{t}{z}"))),
                        None => Err(format!(
                            "{n} {v} is in {}: give the source's agenda a zone (\"+09:00\")",
                            tz.filter(|s| s.len() <= 64 && !s.contains(char::is_control)).unwrap_or("local time")
                        )),
                    };
                }
                Err(format!("{n}: use YYYYMMDD or YYYYMMDDTHHMMSS with optional Z"))
            };
            let number = out.len() + 1;
            let time = |name| time(name).map_err(|e| format!("event {number}: {e}"));
            let start = time("DTSTART")?.ok_or_else(|| format!("event {number}: no DTSTART"))?;
            let end = time("DTEND")?;
            let title = get("SUMMARY").map(|(_, _, v)| unescape(v)).unwrap_or_default();
            let cancelled = get("STATUS").is_some_and(|(_, _, v)| v.trim().eq_ignore_ascii_case("CANCELLED"));
            out.push(RawEvent { key, title, start, end, cancelled });
            if out.len() > MAX_EVENTS {
                return Err(format!("more than {MAX_EVENTS} events in one file"));
            }
            continue;
        }
        if let Some(props) = cur.as_mut() {
            // NAME;PARAM=..;PARAM=..:VALUE (a value may hold ':').
            let Some((head, value)) = l.split_once(':') else {
                continue;
            };
            let mut parts = head.split(';');
            let name = parts.next().unwrap_or_default().to_ascii_uppercase();
            props.push((name, parts.map(str::to_owned).collect(), value.to_owned()));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mapped_fields_take_precedence_over_calendar_defaults() {
        let json = serde_json::json!({"summary":"default","name":"mapped","from":"2026-01-02","state":" Gone "});
        let e = from_json("k", &json, &["/missing".into(), "/name".into()], &["/from".into()], &[], Some(("/state", &["gone".into()]))).unwrap();
        assert_eq!(e.title, "mapped");
        assert!(e.cancelled);
    }
    #[test]
    fn folded_occurrences_and_event_limit() {
        let line = "BEGIN:VEVENT\r\nUID:a\r\nRECURRENCE-ID:20260101\r\nDTSTART:20260102\r\nSUMMARY:foo\r\n bar\r\nEND:VEVENT\r\n";
        let events = from_ics(&line.repeat(500), None).unwrap();
        assert_eq!(events.len(), 500);
        assert_eq!(events[0].key, "a@20260101");
        assert_eq!(events[0].title, "foobar");
        assert!(from_ics(&line.repeat(501), None).is_err());
    }
}
