//! The calendar snapshot: when the meetings are. It lets nothing be recorded; cpt decides that.

use crate::Result;
use cpt_client::{files, name, recording};
use recording::Span;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

const MAX_BYTES: u64 = 256 << 10;
/// The last Unix time taken (the year 2100).
pub const LAST: i64 = 4_102_444_800;

pub struct Meeting {
    pub id: String,
    pub span: Span,
    pub confirmed: bool,
    /// Recorded under a grant for its exact times (`events` in the settings), not a rule.
    pub granted: bool,
    /// As the snapshot has it: checked where it is opened.
    pub join_url: Value,
}

fn time(value: &Value, what: &str) -> Result<i64> {
    value.as_i64().filter(|t| (0..=LAST).contains(t)).ok_or_else(|| format!("{what} must be a Unix time in seconds").into())
}

/// The snapshot at `path`, in the order the meetings start.
pub fn read(path: &Path, now: i64, max_age: i64, granted: &BTreeSet<String>) -> Result<Vec<Meeting>> {
    let link = path.symlink_metadata().map_err(files::failed("read", path))?;
    if link.file_type().is_symlink() {
        return Err("calendar snapshot must not be a link".into());
    }
    let bytes = files::read_file_at_most(path, MAX_BYTES).map_err(files::failed("read", path))?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "calendar snapshot is not valid JSON")?;
    parse(&value, now, max_age, granted)
}

fn parse(value: &Value, now: i64, max_age: i64, granted: &BTreeSet<String>) -> Result<Vec<Meeting>> {
    let events = value["events"]
        .as_array()
        .filter(|_| matches!(value["schema"].as_str(), Some("cpt.meeting-calendar/1" | "cpt.calendar-events/1")))
        .ok_or("calendar snapshot must be cpt.meeting-calendar/1 or cpt.calendar-events/1")?;
    if !recording::fresh(time(&value["generated_at_unix"], "generated_at_unix")?, now, max_age) {
        return Err("calendar snapshot is stale or from the future".into());
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for event in events {
        let id = event["id"].as_str().filter(|id| name::line_ok(id, 300)).ok_or("event id must be text of at most 300 characters")?;
        if !seen.insert(id) {
            return Err("calendar snapshot contains duplicate event IDs".into());
        }
        let span = Span { start: time(&event["start_unix"], "event start_unix")?, end: time(&event["end_unix"], "event end_unix")? };
        if span.end <= span.start {
            return Err("an event ends before it starts".into());
        }
        let confirmed = event["confirmed"].as_bool().ok_or("event confirmed must be true or false")?;
        out.push(Meeting { id: id.to_owned(), span, confirmed, granted: granted.contains(id), join_url: event["join_url"].clone() });
    }
    out.sort_by(|a, b| (a.span.start, &a.id).cmp(&(b.span.start, &b.id)));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn snapshot(schema: &str, generated: i64, events: Value) -> Result<Vec<Meeting>> {
        parse(&json!({ "schema": schema, "provider": "fixture", "generated_at_unix": generated, "events": events }), 1000, 300, &["b".to_owned()].into())
    }

    #[test]
    fn a_fresh_snapshot_of_either_shape_is_read_in_order() {
        let events = json!([
            { "id": "b", "start_unix": 2000, "end_unix": 2600, "confirmed": true, "title": "Sync" },
            { "id": "a", "start_unix": 1000, "end_unix": 1600, "confirmed": false },
        ]);
        for schema in ["cpt.meeting-calendar/1", "cpt.calendar-events/1"] {
            let got = snapshot(schema, 700, events.clone()).unwrap();
            let got: Vec<_> = got.iter().map(|m| (m.id.as_str(), m.span.start, m.confirmed, m.granted)).collect();
            assert_eq!(got, [("a", 1000, false, false), ("b", 2000, true, true)]);
        }
        assert!(snapshot("another/1", 1000, events).is_err());
    }

    #[test]
    fn a_stale_or_broken_snapshot_is_refused() {
        for generated in [699, 1001] {
            assert!(snapshot("cpt.calendar-events/1", generated, json!([])).err().unwrap().message.contains("stale"));
        }
        let event = json!({ "id": "a", "start_unix": 1000, "end_unix": 1600, "confirmed": true });
        assert!(snapshot("cpt.calendar-events/1", 1000, json!([event, event])).err().unwrap().message.contains("duplicate"));
        for (key, value) in [("id", json!("a\nb")), ("end_unix", json!(1000)), ("start_unix", json!(-1)), ("start_unix", json!(true)), ("confirmed", json!(1))]
        {
            let mut bad = event.clone();
            bad[key] = value;
            assert!(snapshot("cpt.calendar-events/1", 1000, json!([bad])).is_err(), "{bad}");
        }
    }
}
