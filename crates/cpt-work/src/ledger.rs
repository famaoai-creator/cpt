//! The decisions ledger's state, restored from its lines: what stands on each issue of a
//! case, who decided it, when, and on what evidence. The host reads the lines (the audit
//! log's `access = "ledger"` rows, in log order), holds the lock and records; this module
//! only folds what it is given. It reads no file and no clock: the views' times come in as
//! values, and a line's own times are read with [`cpt_core::clock::parse`].
//!
//! What other compartments' information a line carries is the host's type (`O`): this
//! module only reads it from a line and gathers it, so the host checks each mark once, as
//! it reads (its own `Deserialize`).
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The `access` of a ledger line in the audit log.
pub const ACCESS: &str = "ledger";
const TEXT_LIMIT: usize = 2000;

/// What other compartments' information a line carries, as the fold needs it: read from a
/// line (absent or null is none), gathered into an issue, and left out of evidence when empty.
pub trait Marks: Default + Serialize + DeserializeOwned + IntoIterator + Extend<<Self as IntoIterator>::Item> {
    fn is_empty(&self) -> bool;
}

impl<T: Ord + Serialize + DeserializeOwned> Marks for BTreeSet<T> {
    fn is_empty(&self) -> bool {
        BTreeSet::is_empty(self)
    }
}

/// A person's text (a role, a reason): trimmed, not empty, at most 2000 characters.
pub fn text(s: &str, what: &str) -> Result<String, String> {
    let t = s.trim();
    if t.is_empty() {
        return Err(format!("{what} is empty"));
    }
    if t.chars().count() > TEXT_LIMIT {
        return Err(format!("{what} is longer than {TEXT_LIMIT} characters"));
    }
    Ok(t.to_owned())
}

// ---- the parts of an event ----

/// Who decided: `<kind>:<id>` (member:famao, customer:acme/suzuki), and their role then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actor {
    pub kind: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

impl std::fmt::Display for Actor {
    /// `<kind>:<id>`, as it was given.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.kind, self.id)
    }
}

impl Actor {
    pub fn parse(s: &str, role: Option<&str>) -> Result<Actor, String> {
        let (kind, id) = s.split_once(':').ok_or(format!("{s:?}: who decided is <kind>:<id>, e.g. customer:acme/suzuki or member:taro"))?;
        // The id is the owner's own (a customer's person, `acme/suzuki`): one line, as written.
        if !cpt_client::name::ok(kind) || !cpt_client::name::line_ok(id, 128) {
            return Err(format!("{s:?}: who decided is <kind>:<id> (the kind: {})", cpt_client::name::RULE));
        }
        Ok(Actor { kind: kind.into(), id: id.into(), role: role.map(|r| text(r, "role")).transpose()? })
    }
}

/// A file that shows a decision was taken: where it is in the compartment, its SHA-256
/// when recorded, its kind, and what other compartments' information it carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound = "O: Marks")]
pub struct Evidence<O> {
    pub path: String,
    pub sha256: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Marks::is_empty")]
    pub carries: O,
}

// ---- the fold ----

/// Which view of the record to fold.
#[derive(Debug, Clone, Copy, Default)]
pub struct View {
    /// What stood at this time in the world (by `decided_at` and `at`).
    pub as_of: Option<i64>,
    /// What the record said at this time (by when lines were written).
    pub known_at: Option<i64>,
}

/// The decision that stands on an issue.
#[derive(Debug, Clone, Serialize)]
#[serde(bound = "O: Marks")]
pub struct Decision<O> {
    pub event: String,
    pub value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Value>,
    pub decided_by: Actor,
    pub decided_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    pub evidence: Vec<Evidence<O>>,
    /// `stated` (no evidence that confirms it) or `confirmed`.
    pub assurance: String,
    pub recorded_by: String,
    pub recorded_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub confirmed_by: Vec<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub corrected_by: Vec<String>,
}

/// One issue, folded.
#[derive(Debug, Clone, Serialize)]
#[serde(bound = "O: Marks")]
pub struct Issue<O> {
    pub case: String,
    pub issue: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// open | proposed | decided | reopened | withdrawn
    pub state: String,
    pub current: Option<Decision<O>>,
    /// Proposals since the issue was raised, reopened or last decided.
    pub proposals: Vec<Value>,
    /// How often a decision was superseded.
    pub changes: u32,
    pub raised_by: String,
    pub raised_at: String,
    /// What other compartments' information its events carry.
    pub carries: O,
    pub history: Vec<Value>,
}

fn recorded(l: &Value) -> i64 {
    l["time"].as_str().and_then(cpt_core::clock::parse).unwrap_or(0)
}

/// When an event happened in the world: `decided_at` or `at`, else when it was recorded.
fn happened(l: &Value) -> i64 {
    l["decided_at"].as_str().or(l["at"].as_str()).and_then(cpt_core::clock::parse).unwrap_or_else(|| recorded(l))
}

/// What a history row shows of a line: the event, without the log's own fields.
fn row_of(l: &Value) -> Value {
    let mut m: Map<String, Value> = l.as_object().cloned().unwrap_or_default();
    for k in ["tool", "access", "allowed", "compartment", "case", "seq", "prev", "hash"] {
        m.remove(k);
    }
    if let Some(t) = m.remove("time") {
        m.insert("recorded_at".into(), t);
    }
    if let Some(e) = m.remove("event") {
        m.insert("type".into(), e);
    }
    Value::Object(m)
}

/// Why `fold` refuses a line whose field `k` it cannot read: which line, what, and how to fix
/// it. A field that says where information came from (`carries`, the evidence) is never read
/// as empty instead: that would drop another compartment's mark and let what the issue
/// carries go where its owner did not agree to.
fn malformed(l: &Value, k: &str, e: impl std::fmt::Display) -> String {
    // What the line says is shown on one line and bounded: the line may be the one that is wrong.
    let shown = |t: &str, max: usize| cpt_client::clip(&t.chars().filter(|c| !cpt_client::name::control(*c)).collect::<String>(), max);
    let s = |k: &str| shown(l[k].as_str().unwrap_or("?"), 128);
    format!(
        "decisions ledger of '{}', case {}, issue {}, event {} (audit line {}): `{k}` is malformed ({}). \
         cpt reads no issue of the case until it is fixed, so that no other compartment's mark is lost \
         (nor a list of every case: another case still reads when it is named). \
         Run `cpt audit verify`: if the chain is broken, the log was changed after it was written: compare it with the operator's copy \
         (`cpt audit verify --against <place>`) and restore that copy into a new tree (`cpt audit restore <place>`). \
         If the chain holds, the line was written so (the log is append-only, so no command rewrites it): keep the log as it is and report the line",
        s("compartment"),
        s("case"),
        s("issue"),
        s("id"),
        l["seq"].as_u64().map_or("?".into(), |n| n.to_string()),
        shown(&e.to_string(), 300),
    )
}

/// Field `k` of a ledger line: absent or null is the empty value; anything else must read.
fn field<T: DeserializeOwned + Default>(l: &Value, k: &str) -> Result<T, String> {
    match l.get(k) {
        None | Some(Value::Null) => Ok(T::default()),
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| malformed(l, k, e)),
    }
}

/// Fold the lines of one compartment's ledger (in log order) into its issues. A line whose
/// `decided_by`, `carries` or evidence does not read stops the fold (see [`malformed`]).
pub fn fold<O: Marks>(lines: &[Value], view: View) -> Result<Vec<Issue<O>>, String> {
    let known: Vec<Value> = lines.iter().filter(|l| l["access"] == ACCESS && view.known_at.is_none_or(|k| recorded(l) <= k)).cloned().collect();
    // Corrections first: they say what a line should have said from the start.
    let mut by_id: BTreeMap<(String, String), Value> = BTreeMap::new();
    for l in &known {
        if l["event"] != "corrected" {
            let key = (l["case"].as_str().unwrap_or_default().to_owned(), l["id"].as_str().unwrap_or_default().to_owned());
            by_id.insert(key, l.clone());
        }
    }
    for l in known.iter().filter(|l| l["event"] == "corrected") {
        let key = (l["case"].as_str().unwrap_or_default().to_owned(), l["target"].as_str().unwrap_or_default().to_owned());
        if let Some(t) = by_id.get_mut(&key) {
            if let (Some(t), Some(f)) = (t.as_object_mut(), l["fields"].as_object()) {
                for (k, v) in f {
                    t.insert(k.clone(), v.clone());
                }
                let mut c = t.get("corrected_by").and_then(Value::as_array).cloned().unwrap_or_default();
                c.push(l["id"].clone());
                t.insert("corrected_by".into(), Value::Array(c));
            }
        }
    }
    let mut issues: BTreeMap<(String, String), Issue<O>> = BTreeMap::new();
    let mut flags: BTreeMap<(String, String), (bool, bool)> = BTreeMap::new(); // (reopened, withdrawn)
    for raw in &known {
        let case = raw["case"].as_str().unwrap_or_default().to_owned();
        let kind = raw["event"].as_str().unwrap_or_default();
        let l = if kind == "corrected" {
            raw.clone()
        } else {
            by_id.get(&(case.clone(), raw["id"].as_str().unwrap_or_default().to_owned())).cloned().unwrap_or_else(|| raw.clone())
        };
        // `as_of` looks at what happened in the world. Raising a question has no time there
        // (past decisions are often written down later), and a correction fixes the record.
        let when = match kind {
            "raised" | "corrected" => None,
            "proposed" => Some(recorded(&l)),
            _ => Some(happened(&l)),
        };
        if view.as_of.zip(when).is_some_and(|(a, w)| w > a) {
            continue;
        }
        let key = (case.clone(), l["issue"].as_str().unwrap_or_default().to_owned());
        let carries: O = field(&l, "carries")?;
        if kind == "raised" {
            issues.insert(
                key.clone(),
                Issue {
                    case: case.clone(),
                    issue: key.1.clone(),
                    title: l["title"].as_str().unwrap_or_default().into(),
                    subject: l["subject"].as_str().map(str::to_owned),
                    reference: l["ref"].as_str().map(str::to_owned),
                    state: "open".into(),
                    current: None,
                    proposals: Vec::new(),
                    changes: 0,
                    raised_by: l["by"].as_str().unwrap_or_default().into(),
                    raised_at: l["time"].as_str().unwrap_or_default().into(),
                    carries: O::default(),
                    history: Vec::new(),
                },
            );
            flags.insert(key.clone(), (false, false));
        }
        let Some(issue) = issues.get_mut(&key) else {
            continue;
        };
        let f = flags.entry(key.clone()).or_default();
        issue.carries.extend(carries);
        match kind {
            "proposed" => issue.proposals.push(row_of(&l)),
            "decided" => {
                if let Some(old) = &issue.current {
                    issue.changes += 1;
                    if let Some(h) = issue.history.iter_mut().find(|h| h["id"] == old.event.as_str()) {
                        h["superseded_by"] = l["id"].clone();
                    }
                }
                let evidence: Vec<Evidence<O>> = field(&l, "evidence")?;
                issue.current = Some(Decision {
                    event: l["id"].as_str().unwrap_or_default().into(),
                    value: l["value"].clone(),
                    options: l.get("options").filter(|o| !o.is_null()).cloned(),
                    decided_by: serde_json::from_value(l["decided_by"].clone()).map_err(|e| malformed(&l, "decided_by", e))?,
                    decided_at: l["decided_at"].as_str().unwrap_or_default().into(),
                    via: l["via"].as_str().map(str::to_owned),
                    evidence,
                    assurance: l["assurance"].as_str().unwrap_or("stated").into(),
                    recorded_by: l["by"].as_str().unwrap_or_default().into(),
                    recorded_at: l["time"].as_str().unwrap_or_default().into(),
                    supersedes: l["supersedes"].as_str().map(str::to_owned),
                    change: l["change"].as_str().map(str::to_owned),
                    reason: l["reason"].as_str().map(str::to_owned),
                    confirmed_by: Vec::new(),
                    corrected_by: serde_json::from_value(l["corrected_by"].clone()).unwrap_or_default(),
                });
                issue.proposals.clear();
                *f = (false, false);
            }
            "confirmed" => {
                let evidence: Vec<Evidence<O>> = field(&l, "evidence")?;
                if let Some(d) = issue.current.as_mut().filter(|d| l["decision"] == d.event.as_str()) {
                    d.assurance = "confirmed".into();
                    d.evidence.extend(evidence);
                    d.confirmed_by.push(json!({ "event": l["id"], "by": l["confirmed_by"], "at": l["at"], "via": l["via"] }));
                }
            }
            "reopened" => {
                issue.proposals.clear();
                *f = (true, false);
            }
            "withdrawn" => f.1 = true,
            _ => {}
        }
        issue.history.push(row_of(&l));
        issue.state = match (*f, &issue.current) {
            ((_, true), _) => "withdrawn",
            ((true, _), _) => "reopened",
            (_, Some(_)) => "decided",
            _ if !issue.proposals.is_empty() => "proposed",
            _ => "open",
        }
        .into();
    }
    Ok(issues.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for the host's origin: one mark, read as given (the host checks its own).
    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Mark {
        agreement: String,
        owner: String,
    }
    type Marked = BTreeSet<Mark>;

    fn fold(lines: &[Value], view: View) -> Result<Vec<Issue<Marked>>, String> {
        super::fold(lines, view)
    }

    fn at(s: &str) -> Option<i64> {
        cpt_core::clock::parse(s)
    }

    fn line(seq: u64, time: &str, kind: &str, issue: &str, id: &str, extra: Value) -> Value {
        let mut v = json!({ "access": ACCESS, "seq": seq, "time": time, "case": "req", "issue": issue, "event": kind, "id": id, "by": "person:t" });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    }

    fn who(id: &str) -> Value {
        json!({ "kind": "customer", "id": id })
    }

    fn sample() -> Vec<Value> {
        vec![
            line(1, "2026-11-01T00:00:00Z", "raised", "I-0001", "E-0001", json!({ "title": "CSV columns" })),
            line(2, "2026-11-02T00:00:00Z", "proposed", "I-0001", "E-0002", json!({ "value": "a,b" })),
            line(
                3,
                "2026-11-22T00:00:00Z",
                "decided",
                "I-0001",
                "E-0003",
                json!({ "value": "a,b", "decided_by": who("acme/suzuki"), "decided_at": "2026-11-20", "assurance": "stated" }),
            ),
            line(
                4,
                "2026-11-23T00:00:00Z",
                "confirmed",
                "I-0001",
                "E-0004",
                json!({ "decision": "E-0003", "at": "2026-11-23", "evidence": [{ "path": "inbox/m.pdf", "sha256": "x", "kind": "minutes" }] }),
            ),
            line(
                5,
                "2026-12-02T00:00:00Z",
                "decided",
                "I-0001",
                "E-0005",
                json!({ "value": "a,b,c", "decided_by": who("acme/sato"), "decided_at": "2026-12-01", "assurance": "stated", "supersedes": "E-0003", "change": "overturn", "reason": "accounting" }),
            ),
            line(
                6,
                "2026-12-03T00:00:00Z",
                "corrected",
                "I-0001",
                "E-0006",
                json!({ "target": "E-0005", "fields": { "decided_at": "2026-11-30" }, "reason": "typo" }),
            ),
        ]
    }

    #[test]
    fn folds_overturns_and_corrections() {
        let f = fold(&sample(), View::default()).unwrap();
        assert_eq!(f.len(), 1);
        let i = &f[0];
        assert_eq!(i.state, "decided");
        assert_eq!(i.changes, 1);
        let d = i.current.as_ref().unwrap();
        assert_eq!(d.event, "E-0005");
        assert_eq!(d.value, json!("a,b,c"));
        assert_eq!(d.decided_at, "2026-11-30");
        assert_eq!(d.corrected_by, vec!["E-0006".to_owned()]);
        assert_eq!(i.history.iter().find(|h| h["id"] == "E-0003").unwrap()["superseded_by"], "E-0005");
    }

    #[test]
    fn as_of_and_known_at() {
        // In the world on 11-25: the first decision stood, confirmed.
        let f = fold(&sample(), View { as_of: at("2026-11-25"), known_at: None }).unwrap();
        let d = f[0].current.as_ref().unwrap();
        assert_eq!((d.event.as_str(), d.assurance.as_str()), ("E-0003", "confirmed"));
        // As recorded on 12-02 (before the correction): the overturn, with its first date.
        let f = fold(&sample(), View { as_of: None, known_at: at("2026-12-02T12:00:00Z") }).unwrap();
        assert_eq!(f[0].current.as_ref().unwrap().decided_at, "2026-12-01");
        // On 11-21, the decision existed in the world but was not yet recorded.
        let f = fold(&sample(), View { as_of: None, known_at: at("2026-11-21") }).unwrap();
        assert_eq!(f[0].state, "proposed");
    }

    #[test]
    fn reopen_and_withdraw() {
        let mut l = sample();
        l.push(line(7, "2026-12-04T00:00:00Z", "reopened", "I-0001", "E-0007", json!({ "at": "2026-12-04", "reason": "r" })));
        assert_eq!(fold(&l, View::default()).unwrap()[0].state, "reopened");
        l.push(line(8, "2026-12-05T00:00:00Z", "withdrawn", "I-0001", "E-0008", json!({ "at": "2026-12-05", "reason": "r" })));
        assert_eq!(fold(&l, View::default()).unwrap()[0].state, "withdrawn");
    }

    /// The sample with `extra` written over line `seq`'s fields.
    fn with(seq: u64, extra: Value) -> Vec<Value> {
        let mut l = sample();
        l[seq as usize - 1].as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        l
    }

    /// A line whose origin, evidence or who decided does not read stops the fold, and says
    /// which line and how to fix it. (An owner the host's origin refuses: `src/ledger.rs`.)
    #[test]
    fn a_malformed_origin_or_evidence_stops_the_fold() {
        let refused = |l: Vec<Value>, k: &str, id: &str| {
            let e = fold(&l, View::default()).unwrap_err();
            for part in [format!("`{k}` is malformed"), format!("event {id}"), "case req".into(), "cpt audit verify".into(), "cpt audit restore".into()] {
                assert!(e.contains(&part), "{part}: {e}");
            }
        };
        refused(with(2, json!({ "carries": "company-c" })), "carries", "E-0002");
        // A raised line's carries too, and a correction's own.
        refused(with(1, json!({ "carries": {} })), "carries", "E-0001");
        refused(with(6, json!({ "carries": 3 })), "carries", "E-0006");
        // Evidence: of a decision, of a confirmation, and one a correction wrote.
        let bad_evidence = json!([{ "path": "inbox/m.pdf" }]);
        refused(with(3, json!({ "evidence": bad_evidence })), "evidence", "E-0003");
        refused(with(4, json!({ "evidence": bad_evidence })), "evidence", "E-0004");
        refused(with(6, json!({ "fields": { "evidence": "m.pdf" } })), "evidence", "E-0005");
        refused(with(3, json!({ "decided_by": "suzuki" })), "decided_by", "E-0003");
        // What the line says is shown on one line, bounded.
        let e = fold(&with(2, json!({ "id": "E-0002\n\u{1b}[2J", "carries": "x".repeat(5000) })), View::default()).unwrap_err();
        assert!(!e.chars().any(cpt_client::name::control) && e.contains("event E-0002[2J") && e.chars().count() < 2000, "{e}");
        // Absent or null is no origin; a good one is kept, on the issue and on the evidence.
        assert!(fold(&with(2, json!({ "carries": null, "evidence": null })), View::default()).is_ok());
        let good = json!({ "carries": [{ "agreement": "nda-bc", "owner": "company-c" }] });
        assert_eq!(fold(&with(2, good.clone()), View::default()).unwrap()[0].carries.len(), 1);
        let marked = json!({ "evidence": [{ "path": "inbox/m.pdf", "sha256": "x", "kind": "minutes", "carries": good["carries"] }] });
        let before_overturn = View { as_of: None, known_at: at("2026-11-30") };
        let d = fold(&with(4, marked), before_overturn).unwrap()[0].current.clone().unwrap();
        assert_eq!((d.event.as_str(), d.evidence[0].carries.len()), ("E-0003", 1));
        // A line past `known_at` is not read, so it stops nothing.
        let mut l = sample();
        l.push(line(7, "2026-12-09T00:00:00Z", "proposed", "I-0001", "E-0007", json!({ "carries": "x" })));
        assert!(fold(&l, View { as_of: None, known_at: at("2026-12-08") }).is_ok());
    }

    /// Evidence without marks is written without `carries`, as before; with marks, with them.
    #[test]
    fn evidence_leaves_out_empty_marks() {
        let e = Evidence::<Marked> { path: "m.pdf".into(), sha256: "x".into(), kind: "minutes".into(), carries: Marked::new() };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({ "path": "m.pdf", "sha256": "x", "kind": "minutes" }));
        let back: Evidence<Marked> = serde_json::from_value(json!({ "path": "m.pdf", "sha256": "x", "kind": "minutes" })).unwrap();
        assert_eq!(back, e);
        let mark = Mark { agreement: "nda-bc".into(), owner: "company-c".into() };
        let e = Evidence { carries: Marked::from([mark]), ..e };
        assert_eq!(serde_json::to_value(&e).unwrap()["carries"], json!([{ "agreement": "nda-bc", "owner": "company-c" }]));
    }

    #[test]
    fn actors() {
        assert_eq!(Actor::parse("customer:acme/suzuki", Some("owner")).unwrap().kind, "customer");
        assert!(Actor::parse("suzuki", None).is_err());
        assert!(Actor::parse("Customer:x", None).is_err());
        assert_eq!(Actor::parse("member:taro", Some("  ")).unwrap_err(), "role is empty");
    }
}
