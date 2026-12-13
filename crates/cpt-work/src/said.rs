//! What was said to a work, read from its verified rows: the notes a person wrote when
//! deciding about it (a rework's note, the reason for more rounds, a verdict's note, a move
//! of its matter), and the launches that worked on it or judged it (whose questions to the
//! person belong to the work). The host reads the questions themselves from its queue.
use serde::Serialize;
use serde_json::Value;

/// One note of a person: the event it came with, who wrote it and when (the log's time).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Note {
    pub event: String,
    pub by: String,
    pub at: String,
    pub note: String,
}

/// What a work's rows say of it beyond its state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Said {
    /// The person's notes, oldest first.
    pub notes: Vec<Note>,
    /// The launches that worked on it or reviewed it, in the order they are named.
    pub runs: Vec<String>,
}

/// Whether `by` is a person (`person:<name>`): a rule's or an agent's words are not the
/// person's, and are not given as such.
pub fn is_person(by: &str) -> bool {
    by.starts_with("person:")
}

/// The events of a work whose note a person writes in deciding about it. Other rows a
/// person's command writes (the evidence and delivery cpt records after an agent's turn
/// that a person started) carry cpt's words, not the person's.
const DECIDING: &[&str] = &["verdict", "rounds", "retract"];

/// The fields of a work's row that name a launch: its agent's, its reviewer's, a step's,
/// and the second launch a verdict was read from.
const RUN_FIELDS: &[&str] = &["run", "verdict_run"];

/// Fold the rows of compartment `compartment` about work `id` (its `work` rows), and the
/// rows of the matter that opened it (`matter_rows`, its `matter` rows, when it was).
pub fn of_work(compartment: &str, id: &str, work_rows: &[Value], matter: Option<&str>, matter_rows: &[Value]) -> Said {
    let mut s = Said::default();
    let mut note = |l: &Value, text: &str| {
        let by = l["by"].as_str().unwrap_or_default();
        if is_person(by) && !text.trim().is_empty() {
            let event = l["event"].as_str().unwrap_or_default().to_owned();
            let at = l["time"].as_str().unwrap_or_default().to_owned();
            s.notes.push(Note { event, by: by.to_owned(), at, note: text.trim().to_owned() });
        }
    };
    let mut rows: Vec<(&Value, bool)> =
        work_rows.iter().filter(|l| l["access"] == "work" && l["compartment"] == compartment && l["work"] == id).map(|l| (l, true)).collect();
    if let Some(m) = matter {
        rows.extend(
            matter_rows
                .iter()
                .filter(|l| l["access"] == "matter" && l["allowed"] == true && l["compartment"] == compartment && l["matter"] == m)
                .map(|l| (l, false)),
        );
    }
    // One order for both: the log's line numbers.
    rows.sort_by_key(|(l, _)| l["seq"].as_u64().unwrap_or(0));
    for (l, of_work) in rows {
        if of_work {
            if let Some(n) = l["note"].as_str().filter(|_| DECIDING.iter().any(|e| l["event"] == *e)) {
                note(l, n);
            }
            continue;
        }
        if l["event"] == "move" {
            note(l, l["reason"].as_str().unwrap_or_default());
        }
    }
    for l in work_rows.iter().filter(|l| l["access"] == "work" && l["compartment"] == compartment && l["work"] == id) {
        for f in RUN_FIELDS {
            if let Some(r) = l[*f].as_str().filter(|r| !r.is_empty()) {
                if !s.runs.iter().any(|x| x == r) {
                    s.runs.push(r.to_owned());
                }
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(seq: u64, event: &str, by: &str, extra: Value) -> Value {
        let mut l = json!({ "access": "work", "compartment": "b", "work": "w1", "event": event, "by": by, "seq": seq, "time": format!("t{seq}") });
        if let (Value::Object(a), Value::Object(b)) = (&mut l, extra) {
            a.extend(b);
        }
        l
    }

    #[test]
    fn only_a_persons_notes_are_theirs_and_every_launch_of_the_work_is_named_once() {
        let works = vec![
            row(1, "open", "matter:m1", json!({})),
            row(2, "handoff", "program", json!({ "run": "r1", "note": "" })),
            row(3, "deliver", "person:famao", json!({ "note": "delivered by cpt after the agent's turn" })),
            row(4, "advice", "program", json!({ "run": "r2", "verdict_run": "r3", "note": "advice from role check" })),
            row(5, "verdict", "policy:x (owner p)", json!({ "verdict": "rework", "note": "sent back by rule x" })),
            row(6, "rounds", "person:famao", json!({ "more": 2, "note": "Person: q14 is A" })),
            row(8, "handoff", "program", json!({ "run": "r1" })),
            json!({ "access": "work", "compartment": "other", "work": "w1", "event": "rounds", "by": "person:x", "note": "not this one", "seq": 9 }),
        ];
        let matters = vec![
            json!({ "access": "matter", "allowed": true, "compartment": "b", "matter": "m1", "event": "move", "by": "person:famao", "reason": "go on", "seq": 7, "time": "t7" }),
            json!({ "access": "matter", "allowed": true, "compartment": "b", "matter": "m2", "event": "move", "by": "person:famao", "reason": "another matter", "seq": 10 }),
        ];
        let s = of_work("b", "w1", &works, Some("m1"), &matters);
        let notes: Vec<(&str, &str, &str)> = s.notes.iter().map(|n| (n.event.as_str(), n.at.as_str(), n.note.as_str())).collect();
        assert_eq!(notes, [("rounds", "t6", "Person: q14 is A"), ("move", "t7", "go on")]);
        assert_eq!(s.runs, ["r1", "r2", "r3"]);
        // Without its matter, a move is not the work's.
        assert_eq!(of_work("b", "w1", &works, None, &matters).notes.len(), 1);
    }
}
