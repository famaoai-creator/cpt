//! Replay the verified events of one compartment, in sequence.
use crate::process::{Edge, Kind, Process, WorkEnd};
use crate::work::{Status as WorkStatus, Work};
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

/// A fact any program may record ([`crate::process::From::Any`]).
pub const ASSERTED: &str = "asserted";
/// A person's fact that a program recorded because a rule names it.
pub const DELEGATED: &str = "delegated";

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
    fold_into(&mut out, lines);
    out
}

/// Take the matter lines that follow those already folded into `out`: the same as folding
/// them all from the first again.
pub fn fold_into(out: &mut BTreeMap<String, Matter>, lines: &[Value]) {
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

/// Why a write `m` asked for in state `asked_in` (in the stay entered at log sequence
/// `entry`) is never to be made: the matter ended, or left that stay. It reads the matter's
/// own state only. `None` while the stay goes on, or when the write names no state to tell by
/// and the matter is active.
pub fn left_behind(m: &Matter, asked_in: Option<&str>, entry: Option<u64>) -> Option<String> {
    match m.status {
        Status::Abandoned => return Some(format!("matter {} ended: abandoned", m.id)),
        Status::Done => return Some(format!("matter {} ended: done (in state {})", m.id, m.state)),
        Status::Active => {}
    }
    let state = asked_in?;
    if state != m.state {
        return Some(format!("matter {} left state {state} for {}", m.id, m.state));
    }
    // Back in the same state: that is a new stay, which asks for its own writes.
    entry.filter(|n| *n != m.entered_seq).map(|_| format!("matter {} left state {state} and entered it again", m.id))
}

/// `{matter.<var>}` in `s` filled with the matter's value; `None` when it has none.
pub fn subst(m: &Matter, s: &str) -> Option<String> {
    match s.strip_prefix("{matter.").and_then(|v| v.strip_suffix('}')) {
        Some(var) => m.vars.get(var).cloned(),
        None => Some(s.to_owned()),
    }
}

/// Whether `value` has every value `is` asks for (`{matter.<var>}` is the matter's value; a
/// number matches its text).
pub fn matches(m: &Matter, is: &BTreeMap<String, Value>, value: &Map<String, Value>) -> bool {
    is.iter().all(|(k, want)| {
        let want = match want.as_str().and_then(|s| s.strip_prefix("{matter.")).and_then(|s| s.strip_suffix('}')) {
            Some(var) => match m.vars.get(var) {
                Some(v) => Value::String(v.clone()),
                None => return false,
            },
            None => want.clone(),
        };
        value.get(k).is_some_and(|got| got == &want || (got.is_number() && want.as_str() == Some(&got.to_string())))
    })
}

/// Whether the fact passes the edge: its name and values, and, when nobody but the program that
/// recorded it stands for it ([`ASSERTED`], [`DELEGATED`]), only an edge that ends the matter.
pub fn takes(p: &Process, m: &Matter, e: &Edge, f: &FactRec) -> bool {
    let claimed = f.level == ASSERTED || f.level == DELEGATED;
    e.cause.fact.as_deref() == Some(f.name.as_str()) && matches(m, &e.cause.is, &f.value) && (!claimed || p.is_final(&e.to))
}

/// An edge (its index and itself), the key of the cause that passes it, and the fact's
/// value when the cause is a fact.
pub type Passing<'a> = (usize, &'a Edge, String, Option<Map<String, Value>>);

/// The cause that passes one of the edges leaving the matter's state, if one is recorded.
///
/// `works`: the compartment's works. `decided`: the host's reading of the ledger for a
/// decision edge, given the edge, its case and its issue (`{matter.<var>}` filled): the key of
/// the decision that passes it (`Some(Some(key))`), none that does (`Some(None)`, the next edge
/// is tried), or `None` when the ledger cannot be read (no cause at all).
pub fn cause_for<'a, C>(
    p: &'a Process,
    m: &'a Matter,
    works: &BTreeMap<String, Work<C>>,
    mut decided: impl FnMut(&'a Edge, &str, &str) -> Option<Option<String>>,
) -> Option<Passing<'a>> {
    for (i, e) in p.leaving(&m.state) {
        match e.cause.kind().ok()? {
            Kind::Person => continue,
            Kind::Work => {
                let Some(w) = m.work.as_ref().and_then(|w| works.get(w)) else { continue };
                let end = match w.status {
                    WorkStatus::Accepted => WorkEnd::Accepted,
                    WorkStatus::Rejected => WorkEnd::Rejected,
                    _ => continue,
                };
                let key = format!("work:{}:{end:?}", w.id).to_lowercase();
                if e.cause.work == Some(end) && !m.used.contains(&key) {
                    return Some((i, e, key, None));
                }
            }
            Kind::Act => {
                let name = e.cause.act.as_deref()?;
                let end = e.cause.act_end().word();
                // A write asked in an earlier state, answered late, does not move this one.
                for a in m
                    .acts
                    .iter()
                    .filter(|a| a.seq > m.entered_seq && a.action == name && a.outcome == end && a.asked_in.as_deref().is_none_or(|s| s == m.state))
                {
                    let key = format!("act:{}", a.act);
                    if !m.used.contains(&key) && matches(m, &e.cause.is, &a.value) {
                        return Some((i, e, key, Some(a.value.clone())));
                    }
                }
            }
            Kind::Decision => {
                let (case, issue) = e.cause.decision.as_deref()?.split_once('/')?;
                let issue = subst(m, issue)?;
                if let Some(key) = decided(e, case, &issue)? {
                    return Some((i, e, key, None));
                }
            }
            Kind::Fact => {
                for f in m.facts.iter().filter(|f| f.seq > m.entered_seq && takes(p, m, e, f)) {
                    let key = format!("fact:{}", f.id);
                    if !m.used.contains(&key) {
                        return Some((i, e, key, Some(f.value.clone())));
                    }
                }
            }
        }
    }
    None
}

/// The state the candidate's edges send a recorded cause to, from `from`; `None` when none
/// of them would pass (the matter would have waited there).
///
/// `decided`: the host's reading of the ledger for a recorded decision cause, given the edge,
/// the decision's case and its id: whether the edge takes that decision.
pub fn would_pass(p: &Process, m: &Matter, from: &str, to: &str, cause: &str, mut decided: impl FnMut(&Edge, &str, &str) -> bool) -> Option<String> {
    if !p.names().contains(from) {
        return None;
    }
    let (kind, rest) = cause.split_once(':')?;
    for (_, e) in p.leaving(from) {
        let passes = match kind {
            "person" => e.cause.person && e.to == to,
            "work" => {
                let end = rest.rsplit(':').next()?;
                e.cause.work.is_some_and(|w| format!("{w:?}").eq_ignore_ascii_case(end))
            }
            "fact" => m.facts.iter().find(|f| f.id == rest).is_some_and(|f| takes(p, m, e, f)),
            "act" => m
                .acts
                .iter()
                .find(|a| a.act == rest && a.outcome == e.cause.act_end().word())
                .is_some_and(|a| e.cause.act.as_deref() == Some(a.action.as_str()) && matches(m, &e.cause.is, &a.value)),
            "decision" => {
                let (case, id) = rest.split_once('/')?;
                decided(e, case, id)
            }
            _ => false,
        };
        if passes {
            return Some(e.to.clone());
        }
    }
    None
}

/// A matter outside an `exclusive` key with a recorded cause to enter it: it is already
/// under way, so it goes before an item not yet opened (see [`full`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiter {
    pub key: String,
    /// When it entered the state it waits in (`entered_seq`), then its id: who waited longest.
    pub since: (u64, String),
}

/// The `exclusive` key of state `state`, if it has one.
pub fn key_of<'a>(p: &'a Process, state: &str) -> Option<&'a String> {
    p.state.get(state).and_then(|s| s.exclusive.as_ref())
}

/// Whether state `to` has no room for matter `id` ("" for one not yet open): the active
/// matters of the process in the states of its `exclusive` key, besides `id`, and the
/// matters that wait to enter the key ahead of it fill its `slots`. Ahead of an item not yet
/// opened is every waiter; ahead of a waiter, those that waited longer; ahead of a matter
/// moving inside its key, nobody (it keeps its place, so two matters never wait for each
/// other). The host counts under the compartment's matter lock (model E7).
pub fn full(p: &Process, name: &str, all: &BTreeMap<String, Matter>, id: &str, to: &str, waiting: &[Waiter]) -> bool {
    let Some(target) = p.state.get(to) else { return false };
    let Some(k) = &target.exclusive else { return false };
    let inside = all.values().filter(|o| o.id != id && o.status == Status::Active && o.process == name && key_of(p, &o.state) == Some(k)).count();
    let ahead = match all.get(id) {
        Some(m) if key_of(p, &m.state) == Some(k) => 0,
        Some(m) => waiting.iter().filter(|w| &w.key == k && w.since < (m.entered_seq, m.id.clone())).count(),
        None => waiting.iter().filter(|w| &w.key == k).count(),
    };
    inside + ahead >= target.slots.unwrap_or(1) as usize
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

    const P: &str = r#"
schema = "cpt.process/1"
name = "p"
version = 1
start = "a"
final = ["done"]
open_on = { inbox = "issues" }

[state.b]
exclusive = "repo"
slots = 2

[state.c]
exclusive = "repo"
slots = 2

[[edge]]
from = "a"
to = "b"
cause = { work = "accepted" }

[[edge]]
from = "a"
to = "done"
cause = { fact = "ci", is = { status = "{matter.want}", run = "7" } }

[[edge]]
from = "b"
to = "c"
cause = { act = "gh:merge" }

[[edge]]
from = "b"
to = "done"
cause = { decision = "case/{matter.issue}" }

[[edge]]
from = "c"
to = "done"
cause = { person = true }
"#;

    fn line(event: &str, seq: u64, mut v: Value) -> Value {
        v["allowed"] = json!(true);
        v["access"] = json!(ACCESS);
        v["compartment"] = json!("b");
        v["matter"] = json!("m1");
        v["event"] = json!(event);
        v["seq"] = json!(seq);
        v
    }

    fn work(status: &str) -> BTreeMap<String, Work<&'static str>> {
        let row = |kind: &str, mut v: Value| {
            v["access"] = "work".into();
            v["compartment"] = "b".into();
            v["work"] = "w1".into();
            v["event"] = kind.into();
            v
        };
        let mut rows = vec![row("open", json!({"seq":1,"hash":"h","criteria":[]})), row("deliver", json!({}))];
        if !status.is_empty() {
            rows.push(row("verdict", json!({ "verdict": status })));
        }
        crate::work::fold(&"b", rows).unwrap()
    }

    #[test]
    fn a_value_matches_what_an_edge_asks_with_the_matters_own_values_and_numbers_as_text() {
        let mut m = fold(&[line("open", 1, json!({"state":"a"}))]).remove("m1").unwrap();
        m.vars.insert("want".into(), "success".into());
        assert_eq!(subst(&m, "{matter.want}").as_deref(), Some("success"));
        assert_eq!(subst(&m, "{matter.id}").as_deref(), Some("m1"));
        assert_eq!(subst(&m, "{matter.none}"), None);
        assert_eq!(subst(&m, "plain").as_deref(), Some("plain"));
        let is: BTreeMap<String, Value> = [("status".into(), json!("{matter.want}")), ("run".into(), json!("7"))].into();
        let got = |v: Value| v.as_object().cloned().unwrap();
        assert!(matches(&m, &is, &got(json!({"status":"success","run":7,"other":1}))));
        assert!(matches(&m, &is, &got(json!({"status":"success","run":"7"}))));
        assert!(!matches(&m, &is, &got(json!({"status":"failure","run":7}))));
        assert!(!matches(&m, &is, &got(json!({"status":"success"}))));
        m.vars.remove("want");
        assert!(!matches(&m, &is, &got(json!({"status":"{matter.want}","run":7}))), "a value the matter lacks matches nothing");
    }

    #[test]
    fn a_recorded_cause_since_the_matter_entered_its_state_passes_an_edge_once() {
        let p = Process::parse(P).unwrap();
        let none = |_: &Edge, _: &str, _: &str| -> Option<Option<String>> { panic!("no decision edge leaves a") };
        let mut lines = vec![line("open", 5, json!({"state":"a","cause":"item:x"})), line("work", 6, json!({"work":"w1"}))];
        let m = fold(&lines).remove("m1").unwrap();
        assert!(cause_for(&p, &m, &work(""), none).is_none(), "delivered is no end");
        assert!(cause_for(&p, &m, &work("reject"), none).is_none(), "no edge waits for rejected");
        let (i, e, key, value) = cause_for(&p, &m, &work("accept"), none).unwrap();
        assert_eq!((i, e.to.as_str(), key.as_str(), value), (0, "b", "work:w1:accepted", None));
        // A fact recorded before the matter entered its state is not a cause.
        lines[1] = line("fact", 4, json!({"fact":"f0","name":"ci","value":{"status":"success","run":7}}));
        lines.push(line("move", 7, json!({"from":"a","to":"a","cause":"person:x","vars":{"want":"success"}})));
        lines.push(line("fact", 8, json!({"fact":"f1","name":"ci","value":{"status":"failure","run":7}})));
        lines.push(line("fact", 9, json!({"fact":"f2","name":"ci","value":{"status":"success","run":7}})));
        let mut m = fold(&lines).remove("m1").unwrap();
        let (i, _, key, value) = cause_for(&p, &m, &BTreeMap::<String, Work<&str>>::new(), none).unwrap();
        assert_eq!((i, key.as_str(), value.unwrap()["status"].clone()), (1, "fact:f2", json!("success")));
        m.used.insert("fact:f2".into());
        assert!(cause_for(&p, &m, &BTreeMap::<String, Work<&str>>::new(), none).is_none(), "used once");
    }

    #[test]
    fn a_fact_only_its_recorder_stands_for_ends_a_matter_and_moves_none() {
        let text = P.replace("cause = { work = \"accepted\" }", "cause = { fact = \"seen\" }");
        let p = Process::parse(&text).unwrap();
        let never = |_: &Edge, _: &str, _: &str| -> Option<Option<String>> { panic!("no decision edge leaves a") };
        for level in ["person", "observed", "computed", ASSERTED, DELEGATED] {
            let claimed = level == ASSERTED || level == DELEGATED;
            for (name, to, value) in [("seen", "b", json!({})), ("ci", "done", json!({"status":"success","run":7}))] {
                let open = line("open", 1, json!({"state":"a","vars":{"want":"success"}}));
                let fact = line("fact", 2, json!({"fact":"f1","name":name,"level":level,"value":value}));
                let mut m = fold(&[open, fact]).remove("m1").unwrap();
                m.vars.insert("want".into(), "success".into());
                let want = (to == "done" || !claimed).then(|| to.to_owned());
                assert_eq!(cause_for(&p, &m, &BTreeMap::<String, Work<&str>>::new(), never).map(|(_, e, ..)| e.to.clone()), want, "{level} {name}");
                assert_eq!(would_pass(&p, &m, "a", to, "fact:f1", |_, _, _| false), want, "{level} {name}, by a candidate");
            }
        }
    }

    #[test]
    fn a_write_moves_only_the_state_it_was_asked_in_and_a_decision_is_the_hosts_reading() {
        let p = Process::parse(P).unwrap();
        let works = BTreeMap::<String, Work<&str>>::new();
        let mut lines = vec![line("open", 1, json!({"state":"b","cause":"item:x"}))];
        lines.push(line("act", 2, json!({"act":"a1","action":"gh:merge","outcome":"error","asked_in":"b"})));
        lines.push(line("act", 3, json!({"act":"a2","action":"gh:merge","outcome":"ok","asked_in":"a"})));
        let mut m = fold(&lines).remove("m1").unwrap();
        m.vars.insert("issue".into(), "i9".into());
        let mut asked = Vec::new();
        let mut no = |e: &Edge, case: &str, issue: &str| {
            asked.push((e.to.clone(), case.to_owned(), issue.to_owned()));
            Some(None)
        };
        assert!(cause_for(&p, &m, &works, &mut no).is_none());
        assert_eq!(asked, [("done".to_owned(), "case".to_owned(), "i9".to_owned())]);
        assert!(cause_for(&p, &m, &works, |_, _, _| None).is_none(), "an unread ledger is no cause");
        let (i, _, key, _) = cause_for(&p, &m, &works, |_, case, issue| Some(Some(format!("decision:{case}/{issue}")))).unwrap();
        assert_eq!((i, key.as_str()), (3, "decision:case/i9"));
        lines.push(line("act", 4, json!({"act":"a3","action":"gh:merge","outcome":"ok"})));
        let m = fold(&lines).remove("m1").unwrap();
        let (i, _, key, _) = cause_for(&p, &m, &works, |_, _, _| panic!("the write passes first")).unwrap();
        assert_eq!((i, key.as_str()), (2, "act:a3"));
    }

    #[test]
    fn a_candidate_passes_a_recorded_cause_along_its_own_edges() {
        let p = Process::parse(P).unwrap();
        let lines = vec![
            line("open", 1, json!({"state":"a"})),
            line("fact", 2, json!({"fact":"f1","name":"ci","value":{"status":"success","run":"7"}})),
            line("act", 3, json!({"act":"a1","action":"gh:merge","outcome":"ok"})),
            line("move", 4, json!({"from":"a","to":"a","vars":{"want":"success"}})),
        ];
        let m = fold(&lines).remove("m1").unwrap();
        let never = |_: &Edge, _: &str, _: &str| -> bool { panic!("not a decision") };
        assert_eq!(would_pass(&p, &m, "a", "b", "work:w1:accepted", never).as_deref(), Some("b"));
        assert_eq!(would_pass(&p, &m, "a", "b", "work:w1:rejected", never), None);
        assert_eq!(would_pass(&p, &m, "a", "done", "fact:f1", never).as_deref(), Some("done"));
        assert_eq!(would_pass(&p, &m, "a", "done", "fact:f9", never), None);
        assert_eq!(would_pass(&p, &m, "b", "c", "act:a1", never).as_deref(), Some("c"));
        assert_eq!(would_pass(&p, &m, "c", "done", "person:x", never).as_deref(), Some("done"));
        assert_eq!(would_pass(&p, &m, "c", "b", "person:x", never), None, "a person's edge goes where it was taken");
        assert_eq!(would_pass(&p, &m, "nowhere", "b", "work:w1:accepted", never), None);
        assert_eq!(would_pass(&p, &m, "a", "b", "no cause", never), None);
        assert_eq!(would_pass(&p, &m, "b", "done", "decision:case", never), None);
        let mut seen = None;
        assert_eq!(
            would_pass(&p, &m, "b", "done", "decision:case/E1", |e, case, id| {
                seen = Some((e.to.clone(), case.to_owned(), id.to_owned()));
                e.cause.decision.is_some()
            })
            .as_deref(),
            Some("done")
        );
        assert_eq!(seen, Some(("done".to_owned(), "case".to_owned(), "E1".to_owned())));
    }

    #[test]
    fn a_key_is_full_with_the_matters_inside_and_the_waiters_ahead() {
        let p = Process::parse(P).unwrap();
        let open = |id: &str, state: &str, seq: u64| {
            let mut l = line("open", seq, json!({"state":state,"process":"p"}));
            l["matter"] = json!(id);
            l
        };
        let mut all = fold(&[open("m1", "b", 1), open("m2", "a", 2), open("m3", "a", 3)]);
        assert_eq!(key_of(&p, "c").map(String::as_str), Some("repo"));
        assert_eq!(key_of(&p, "a"), None);
        assert!(!full(&p, "p", &all, "", "a", &[]), "no key");
        assert!(!full(&p, "p", &all, "", "nowhere", &[]));
        assert!(!full(&p, "p", &all, "", "b", &[]), "one of two slots taken");
        let w = |id: &str, seq: u64| Waiter { key: "repo".into(), since: (seq, id.into()) };
        let waiting = [w("m2", 2), w("m3", 3)];
        assert!(full(&p, "p", &all, "", "b", &waiting[..1]), "a new item waits behind a waiter");
        assert!(!full(&p, "p", &all, "m2", "b", &waiting), "the first waiter has none ahead");
        assert!(full(&p, "p", &all, "m3", "b", &waiting), "the second waits behind the first");
        assert!(!full(&p, "p", &all, "m1", "c", &waiting), "inside the key, nobody is ahead");
        all.get_mut("m2").unwrap().state = "c".into();
        assert!(!full(&p, "p", &all, "m1", "c", &[]), "one other inside");
        all.get_mut("m3").unwrap().state = "b".into();
        assert!(full(&p, "p", &all, "m1", "c", &[]), "two others inside fill it");
        all.get_mut("m2").unwrap().status = Status::Done;
        all.get_mut("m3").unwrap().process = "other".into();
        all.get_mut("m3").unwrap().state = "c".into();
        assert!(!full(&p, "p", &all, "m1", "c", &[]), "ended, or of another process");
    }
}
