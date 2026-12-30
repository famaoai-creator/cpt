//! Recordings of scheduled events: how far one may reach around its event
//! (`cpt_core::recording`, the rule cpt itself decides with), and cpt's evidence that a
//! recording is of the event a program means.

pub use cpt_core::recording::*;

use crate::{err, Cpt, Error};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

/// The most of an evidence answer that is read.
const MAX_EVIDENCE: usize = 4 << 20;
/// How long cpt may take to say what it recorded.
const WITHIN: Duration = Duration::from_secs(60);

/// What cpt recorded of one event ([`Cpt::recorded`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Evidence {
    /// The whole `cpt.capture-audio/1` answer.
    pub value: Value,
    /// The times recorded.
    pub span: Span,
    /// The compartment the recording belongs to.
    pub compartment: String,
}

impl Evidence {
    /// The absolute folder the recording is in.
    pub fn folder(&self) -> Result<&Path, Error> {
        Cpt::path_setting(&self.value, "folder").map(Path::new)
    }
}

impl Cpt {
    /// `cpt capture-audio evidence <event>`, checked to be of the event as `scheduled`
    /// ([`Span::is_recorded_as`]): an id used again for another time is refused.
    pub fn recorded(&self, event: &str, scheduled: Span, exact: bool) -> Result<Evidence, Error> {
        let answer = self.call_within(&["capture-audio", "evidence", event], "cpt.capture-audio/1", MAX_EVIDENCE, WITHIN)?;
        checked(answer.held, answer.value, event, scheduled, exact)
    }
}

fn checked(held: bool, value: Value, event: &str, scheduled: Span, exact: bool) -> Result<Evidence, Error> {
    let span = match (value["start_unix"].as_i64(), value["end_unix"].as_i64()) {
        (Some(start), Some(end)) if held && value["event"] == event => Span { start, end },
        _ => return Err(err("protocol", format!("cpt gave no evidence of a recording of {event:?}"))),
    };
    if !scheduled.is_recorded_as(span, exact) {
        return Err(err("error", "recording evidence does not match the scheduled occurrence"));
    }
    let compartment = value["compartment"].as_str().filter(|c| !c.is_empty()).ok_or_else(|| err("protocol", "recording evidence names no compartment"))?;
    Ok(Evidence { compartment: compartment.to_owned(), span, value })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn evidence_is_taken_only_for_the_event_and_the_times_it_is_scheduled() {
        let at = |start, end| json!({ "event": "e", "start_unix": start, "end_unix": end, "compartment": "a", "folder": "/media" });
        let scheduled = Span { start: 10_000, end: 13_600 };
        let take = |held, value, exact| checked(held, value, "e", scheduled, exact);
        let got = take(true, at(9_990, 13_600), false).unwrap();
        assert_eq!((got.span, got.compartment.as_str()), (Span { start: 9_990, end: 13_600 }, "a"));
        #[cfg(unix)]
        assert_eq!(got.folder().unwrap(), Path::new("/media"));
        assert!(take(true, at(9_990, 13_600), true).unwrap_err().message.contains("does not match"));
        assert!(take(true, at(90_000, 93_600), false).unwrap_err().message.contains("does not match"));
        assert!(take(false, at(10_000, 13_600), false).is_err());
        assert!(checked(true, at(10_000, 13_600), "other", scheduled, false).is_err());
        assert!(take(true, json!({ "event": "e", "compartment": "a" }), false).is_err());
        assert!(take(true, json!({ "event": "e", "start_unix": 10_000, "end_unix": 13_600 }), true).unwrap_err().message.contains("no compartment"));
    }
}
