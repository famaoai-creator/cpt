//! Replay the verified events of one compartment, in sequence.
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
pub const ACCESS: &str = "matter";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Active,
    Done,
    Abandoned,
}

#[derive(Debug, Clone, Serialize)]
pub struct FactRec {
    pub id: String,
    pub name: String,
    pub level: String,
    pub by: String,
    pub value: Map<String, Value>,
    #[serde(skip)]
    pub seq: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActRec {
    pub act: String,
    /// `<connection>:<tool>`.
    pub action: String,
    /// ok, error (the connector said no), unknown (the call was cut off) or refused (a key of
    /// the rule said no: it was not made).
    pub outcome: String,
    /// The plain values of its answer (for `is` and `binds`).
    pub value: Map<String, Value>,
    /// The state the matter was in when the write was asked: it moves that state only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_in: Option<String>,
    #[serde(skip)]
    pub seq: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Matter {
    pub id: String,
    pub compartment: String,
    pub process: String,
    pub version: u32,
    pub process_sha256: String,
    pub source: String,
    pub item: String,
    pub state: String,
    pub status: Status,
    pub entered_at: String,
    #[serde(skip)]
    pub entered_seq: u64,
    pub visits: BTreeMap<String, u32>,
    pub vars: BTreeMap<String, String>,
    /// The work opened in the current state, if any.
    pub work: Option<String>,
    pub works: Vec<Value>,
    pub facts: Vec<FactRec>,
    /// The writes it asked for that were done.
    pub acts: Vec<ActRec>,
    /// The way it came: every move, with its cause.
    pub path: Vec<Value>,
    #[serde(skip)]
    pub used: BTreeSet<String>,
}

/// Group host-selected writes once for a whole list, preserving their input order.
/// Only identifiers are needed here, never envelopes, credentials or arguments.
#[derive(Default)]
pub struct WriteIndex<'a> {
    by_matter: BTreeMap<(&'a str, &'a str), Writes<'a>>,
}

#[derive(Default)]
struct Writes<'a> {
    pending: Vec<String>,
    unsettled: Vec<Unsettled<'a>>,
}

struct Unsettled<'a> {
    id: &'a str,
    state: Option<&'a str>,
    entry: Option<u64>,
}

/// The highest-priority reason, independent of how the CLI describes it.
#[derive(Debug, PartialEq, Eq)]
pub enum Wait<'a> {
    Settle(Vec<String>),
    Held(&'a str),
    Decision,
    Work(&'a str),
    Cause,
    None,
}

impl<'a> WriteIndex<'a> {
    pub fn pending(&mut self, c: &'a str, matter: &'a str, id: &str) {
        self.by_matter.entry((c, matter)).or_default().pending.push(format!("{c}/{id}"));
    }

    pub fn unsettled(&mut self, c: &'a str, matter: &'a str, id: &'a str, state: Option<&'a str>, entry: Option<u64>) {
        self.by_matter.entry((c, matter)).or_default().unsettled.push(Unsettled { id, state, entry });
    }

    pub fn waiting<'b>(&'b self, m: &'b Matter, held: Option<&'b str>) -> (&'b [String], Wait<'b>) {
        let writes = self.by_matter.get(&(m.compartment.as_str(), m.id.as_str()));
        let pending = writes.map_or(&[][..], |w| w.pending.as_slice());
        if m.status == Status::Active {
            // Older envelopes may lack a state or entry. A known mismatch rules one out.
            let unknown: Vec<_> = writes
                .into_iter()
                .flat_map(|w| &w.unsettled)
                .filter(|a| a.state.is_none_or(|s| s == m.state) && a.entry.is_none_or(|n| n == m.entered_seq))
                .map(|a| format!("{}/{}", m.compartment, a.id))
                .collect();
            if !unknown.is_empty() {
                return (pending, Wait::Settle(unknown));
            }
        }
        let reason = if let Some(scope) = held {
            Wait::Held(scope)
        } else if !pending.is_empty() {
            Wait::Decision
        } else if m.status == Status::Active {
            m.work.as_deref().map_or(Wait::Cause, Wait::Work)
        } else {
            Wait::None
        };
        (pending, reason)
    }
}

pub fn event_sequence(l: &Value) -> u64 {
    l["seq"].as_u64().unwrap_or(0)
}

/// Fold the matter lines of a compartment.
pub fn fold(lines: &[Value]) -> BTreeMap<String, Matter> {
    let mut out: BTreeMap<String, Matter> = BTreeMap::new();
    for l in lines.iter().filter(|l| l["access"] == ACCESS && l["allowed"] == true) {
        let id = l["matter"].as_str().unwrap_or_default().to_owned();
        let s = |k: &str| l[k].as_str().unwrap_or_default().to_owned();
        match l["event"].as_str().unwrap_or_default() {
            "open" if !out.contains_key(&id) => {
                let state = s("state");
                out.insert(
                    id.clone(),
                    Matter {
                        id: id.clone(),
                        compartment: s("compartment"),
                        process: s("process"),
                        version: l["version"].as_u64().unwrap_or(0) as u32,
                        process_sha256: s("process_sha256"),
                        source: s("source"),
                        item: s("item"),
                        state: state.clone(),
                        status: Status::Active,
                        entered_at: s("time"),
                        entered_seq: event_sequence(l),
                        visits: [(state, 1)].into(),
                        // Its own id is always a value: `{matter.id}` (a tool told which
                        // matter it works for, as a per-matter checkout).
                        vars: [("id".to_owned(), id.clone())].into(),
                        work: None,
                        works: Vec::new(),
                        facts: Vec::new(),
                        acts: Vec::new(),
                        path: vec![json!({ "to": l["state"], "cause": l["cause"], "time": l["time"] })],
                        used: [s("cause")].into(),
                    },
                );
            }
            "move" => {
                let Some(m) = out.get_mut(&id) else { continue };
                let to = s("to");
                m.state = to.clone();
                m.entered_at = s("time");
                m.entered_seq = event_sequence(l);
                *m.visits.entry(to).or_insert(0) += 1;
                m.work = None;
                if let Some(v) = l["vars"].as_object() {
                    for (k, x) in v {
                        if let Some(x) = x.as_str() {
                            m.vars.insert(k.clone(), x.to_owned());
                        }
                    }
                }
                m.used.insert(s("cause"));
                if l["final"] == true {
                    m.status = Status::Done;
                }
                m.path.push(json!({ "from": l["from"], "to": l["to"], "edge": l["edge"], "cause": l["cause"], "by": l["by"], "time": l["time"] }));
            }
            "work" => {
                let Some(m) = out.get_mut(&id) else { continue };
                m.work = Some(s("work"));
                m.works.push(json!({ "state": l["state"], "work": l["work"], "time": l["time"] }));
            }
            "fact" => {
                let Some(m) = out.get_mut(&id) else { continue };
                m.facts.push(FactRec {
                    id: s("fact"),
                    name: s("name"),
                    level: s("level"),
                    by: s("by"),
                    value: l["value"].as_object().cloned().unwrap_or_default(),
                    seq: event_sequence(l),
                });
            }
            "act" => {
                let Some(m) = out.get_mut(&id) else { continue };
                m.acts.push(ActRec {
                    act: s("act"),
                    action: s("action"),
                    outcome: s("outcome"),
                    value: l["value"].as_object().cloned().unwrap_or_default(),
                    asked_in: l["asked_in"].as_str().map(str::to_owned),
                    seq: event_sequence(l),
                });
            }
            "abandon" => {
                let Some(m) = out.get_mut(&id) else { continue };
                m.status = Status::Abandoned;
                m.state = crate::process::ABANDONED.into();
                m.path.push(json!({ "from": l["from"], "to": crate::process::ABANDONED, "by": l["by"], "reason": l["reason"], "time": l["time"] }));
            }
            _ => {}
        }
    }
    out
}

/// Why a work opened by `opened_by` (`matter:<id>`) waits for nobody: its matter ended, by
/// being abandoned or by reaching a final state (a person's edge, a fact) while the work
/// was not yet accepted or rejected. `None`: not a matter's work, or its matter is active.
pub fn ended_why(matters: &BTreeMap<String, Matter>, opened_by: &str) -> Option<String> {
    let m = matters.get(opened_by.strip_prefix("matter:")?)?;
    match m.status {
        Status::Active => None,
        Status::Abandoned => Some(format!("its matter {} was abandoned", m.id)),
        Status::Done => Some(format!("its matter {} ended in state {}", m.id, m.state)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_uses_the_current_entry_and_never_another_compartments_writes() {
        let start = json!({"allowed":true,"access":"matter","compartment":"b","event":"open","matter":"m1","state":"check","seq":5});
        let mut m = fold(&[start]).remove("m1").unwrap();
        let mut writes = WriteIndex::default();
        writes.pending("a", "m1", "other");
        writes.unsettled("a", "m1", "other", None, None);
        writes.unsettled("b", "m2", "elsewhere", None, None);
        writes.unsettled("b", "m1", "old", Some("check"), Some(1));
        writes.unsettled("b", "m1", "wrong", Some("review"), None);
        assert_eq!(writes.waiting(&m, None), (&[][..], Wait::Cause));
        m.work = Some("w1".into());
        assert_eq!(writes.waiting(&m, None).1, Wait::Work("w1"));
        writes.pending("b", "m1", "a2");
        writes.pending("b", "m1", "a1");
        assert_eq!(writes.waiting(&m, None).1, Wait::Decision);
        assert_eq!(writes.waiting(&m, Some("all")).1, Wait::Held("all"));
        writes.unsettled("b", "m1", "new", Some("check"), Some(5));
        writes.unsettled("b", "m1", "legacy", None, None);
        let (pending, reason) = writes.waiting(&m, Some("all"));
        assert_eq!(pending, ["b/a2", "b/a1"]);
        assert_eq!(reason, Wait::Settle(vec!["b/new".into(), "b/legacy".into()]));
        m.status = Status::Abandoned;
        assert_eq!(writes.waiting(&m, None).1, Wait::Decision);
        assert_eq!(WriteIndex::default().waiting(&m, None).1, Wait::None);
    }

    #[test]
    fn only_an_allowed_end_retires_the_work() {
        let start = json!({"allowed":true,"access":"matter","event":"open","matter":"m1","state":"review"});
        let mut end = json!({"allowed":false,"access":"matter","event":"move","matter":"m1","to":"done","final":true});
        assert!(ended_why(&fold(&[start.clone(), end.clone()]), "matter:m1").is_none());
        end["allowed"] = json!(true);
        let matters = fold(&[start, end]);
        assert!(ended_why(&matters, "matter:m1").unwrap().contains("done"));
        assert!(ended_why(&matters, "matter:m2").is_none());
    }
}
