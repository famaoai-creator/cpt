//! The decisions ledger: what was decided on each issue of a case, by whom, when and how,
//! kept as events and folded into the state of each issue. Kyberion's decision ledger
//! (SSOD) reduced to its kernel.
//!
//! * A **case** is a body of decisions of one compartment (a customer's requirements
//!   definition, a contract negotiation). An **issue** is one question in it (`I-0001`);
//!   every event of a case has its own id (`E-0001`).
//! * **Events** are only ever added, as lines of the audit log (`access = "ledger"`), so the
//!   hash chain covers them: `raised`, `proposed`, `decided`, `confirmed`, `reopened`,
//!   `withdrawn`, `corrected`.
//! * **Who decided and who recorded are apart.** `decided_by` is who made the decision (a
//!   member, a customer's person: `customer:acme/suzuki`); `by` is who recorded it.
//! * **Two times.** `decided_at` is when it was decided in the world; the line's `time` is
//!   when it was recorded. A fold can look at either: `as_of` (what stood then) and
//!   `known_at` (what the record said then).
//! * **Evidence** is a file of the compartment (minutes, a mail in inbox/), fixed by its
//!   SHA-256, with the tags of what it carries. A decision without evidence is `stated`;
//!   with evidence of a kind the policy counts it is `confirmed`.
//! * **Overturning is not correcting.** A new `decided` names the decision it `supersedes`
//!   (`change`: overturn or change) and why: the old one stood until then. `corrected`
//!   says a record was wrong from the start, and what it should have said.
//! * Sessions may raise issues and propose; deciding, confirming, reopening, withdrawing
//!   and correcting are a person's (at a terminal). The core never reads `value`: it is the
//!   decision's content, kept as given.
//!
//! The person's policy is `<config>/ledger.toml` (closed to agents):
//! ```toml
//! oral = true                    # a decision without evidence is kept as stated (default)
//! confirm_kinds = ["minutes-approved", "signed", "mail"]  # evidence kinds that confirm;
//!                                # empty: any evidence confirms
//! kinds = []                     # evidence kinds allowed (empty: any)
//! vias = []                      # ways a decision may be taken (empty: any)
//! [compartment.company-b]        # the same keys, for one compartment
//! oral = false
//! ```

use crate::audit;
use crate::label::CompartmentId;
use crate::locate::locate;
use crate::origin::Origin;
use crate::work::Place;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

pub const ACCESS: &str = "ledger";
pub const POLICY_FILE: &str = "ledger.toml";
pub const TYPES: &[&str] = &["raised", "proposed", "decided", "confirmed", "reopened", "withdrawn", "corrected"];
/// Events only a person records, or a program by a live `decisions` rule (`policy:` by).
pub const PERSON_ONLY: &[&str] = &["decided", "confirmed", "reopened", "withdrawn", "corrected"];
/// The most a decision's value (as JSON) may take.
const VALUE_LIMIT: usize = 16 * 1024;
const TEXT_LIMIT: usize = 2000;

// ---- policy ----

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyPart {
    oral: Option<bool>,
    confirm_kinds: Option<Vec<String>>,
    kinds: Option<Vec<String>>,
    vias: Option<Vec<String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyFile {
    #[serde(flatten)]
    base: PolicyPart,
    #[serde(default)]
    compartment: BTreeMap<String, PolicyPart>,
}

/// The rules the person set for one compartment's ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Policy {
    pub oral: bool,
    pub confirm_kinds: Vec<String>,
    pub kinds: Vec<String>,
    pub vias: Vec<String>,
    /// The SHA-256 of `ledger.toml` as read; `None`: there is none (the defaults).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

impl Default for Policy {
    fn default() -> Self {
        Policy { oral: true, confirm_kinds: Vec::new(), kinds: Vec::new(), vias: Vec::new(), sha256: None }
    }
}

impl Policy {
    /// Whether this evidence confirms a decision.
    pub fn confirms(&self, e: &[Evidence]) -> bool {
        e.iter().any(|x| self.confirm_kinds.is_empty() || self.confirm_kinds.contains(&x.kind))
    }
}

/// `<config>/ledger.toml` for `c`; the defaults when there is none.
pub fn policy(config: Option<&Path>, c: &CompartmentId) -> Result<Policy, String> {
    let Some(path) = config.map(|d| d.join(POLICY_FILE)) else {
        return Ok(Policy::default());
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Policy::default()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let f: PolicyFile = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut p = Policy { sha256: Some(audit::sha256_hex(text.as_bytes())), ..Policy::default() };
    for part in [Some(&f.base), f.compartment.get(c.as_str())].into_iter().flatten() {
        if let Some(v) = part.oral {
            p.oral = v;
        }
        if let Some(v) = &part.confirm_kinds {
            p.confirm_kinds = v.clone();
        }
        if let Some(v) = &part.kinds {
            p.kinds = v.clone();
        }
        if let Some(v) = &part.vias {
            p.vias = v.clone();
        }
    }
    Ok(p)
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
        if !crate::name::ok(kind) || !crate::name::line_ok(id, 128) {
            return Err(format!("{s:?}: who decided is <kind>:<id> (the kind: {})", crate::name::RULE));
        }
        Ok(Actor { kind: kind.into(), id: id.into(), role: role.map(|r| text(r, "role")).transpose()? })
    }
}

/// A file that shows a decision was taken: where it is in the compartment, its SHA-256
/// when recorded, its kind, and what other compartments' information it carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub path: String,
    pub sha256: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Origin::is_empty")]
    pub carries: Origin,
}

/// Fix evidence: `<path>[=<kind>]`, a file of the compartment. The kind defaults to `document`.
pub fn evidence(p: &Place, pol: &Policy, spec: &str) -> Result<Evidence, String> {
    let (path, kind) = match spec.rsplit_once('=') {
        Some((a, k)) if !k.contains('/') => (a, k),
        _ => (spec, "document"),
    };
    if !pol.kinds.is_empty() && !pol.kinds.iter().any(|k| k == kind) {
        return Err(format!("evidence kind {kind:?} is not one of the policy's: {}", pol.kinds.join(", ")));
    }
    let kind = text(kind, "evidence kind")?;
    let r = locate(Path::new(path), &p.dir)?;
    if r.location.compartment() != Some(&p.compartment) || r.location.root() != Some(p.root.as_path()) {
        return Err(format!("evidence {} is outside compartment '{}'", r.path.display(), p.compartment));
    }
    let bytes = crate::work::read_artifact(&r.path)?;
    let rel = r.path.strip_prefix(&p.dir).unwrap_or(&r.path).to_string_lossy().replace('\\', "/");
    let carries: Origin = crate::origin::of_path(&p.root, &r.path)?.into_iter().filter(|s| s.owner != p.compartment).collect();
    Ok(Evidence { path: rel, sha256: audit::sha256_hex(&bytes), kind, carries })
}

/// A decision's value: JSON when it parses, else the text.
pub fn value(s: &str) -> Result<Value, String> {
    let v = serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.to_owned()));
    if v.to_string().len() > VALUE_LIMIT {
        return Err(format!("the value is longer than {VALUE_LIMIT} bytes: keep the document as evidence and record what was decided"));
    }
    Ok(v)
}

fn text(s: &str, what: &str) -> Result<String, String> {
    let t = s.trim();
    if t.is_empty() {
        return Err(format!("{what} is empty"));
    }
    if t.chars().count() > TEXT_LIMIT {
        return Err(format!("{what} is longer than {TEXT_LIMIT} characters"));
    }
    Ok(t.to_owned())
}

fn case_ok(case: &str) -> Result<(), String> {
    // The case's id is its owner's (a customer's ticket): an id as written, never a path.
    if !crate::name::id_ok(case) || !case.as_bytes()[0].is_ascii_alphanumeric() {
        return Err(format!("{case:?}: a case id is letters, digits, _ and -, a letter or digit first (up to 128)"));
    }
    Ok(())
}

/// A time a person gives (`2026-11-20`, `2026-11-20T15:00+09:00`), as written and in seconds.
pub fn when(s: &str) -> Result<(String, i64), String> {
    let t = crate::clock::parse(s).ok_or(format!("{s:?}: a date (2026-11-20) or a time with its zone (2026-11-20T15:00+09:00)"))?;
    if t > crate::clock::now_unix() + 86_400 {
        return Err(format!("{s} is in the future: record a decision once it is taken"));
    }
    Ok((s.trim().to_owned(), t))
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
pub struct Decision {
    pub event: String,
    pub value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Value>,
    pub decided_by: Actor,
    pub decided_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    pub evidence: Vec<Evidence>,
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
pub struct Issue {
    pub case: String,
    pub issue: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// open | proposed | decided | reopened | withdrawn
    pub state: String,
    pub current: Option<Decision>,
    /// Proposals since the issue was raised, reopened or last decided.
    pub proposals: Vec<Value>,
    /// How often a decision was superseded.
    pub changes: u32,
    pub raised_by: String,
    pub raised_at: String,
    /// What other compartments' information its events carry.
    pub carries: Origin,
    pub history: Vec<Value>,
}

fn recorded(l: &Value) -> i64 {
    l["time"].as_str().and_then(crate::clock::parse).unwrap_or(0)
}

/// When an event happened in the world: `decided_at` or `at`, else when it was recorded.
fn happened(l: &Value) -> i64 {
    l["decided_at"].as_str().or(l["at"].as_str()).and_then(crate::clock::parse).unwrap_or_else(|| recorded(l))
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
    let s = |k: &str| l[k].as_str().unwrap_or("?").to_owned();
    format!(
        "decisions ledger of '{}', case {}, issue {}, event {} (audit line {}): `{k}` is malformed ({e}). \
         cpt reads no issue of the case until it is fixed, so that no other compartment's mark is lost. \
         Run `cpt audit verify`: if the chain is broken, the log was changed after it was written: compare it with the operator's copy \
         (`cpt audit verify --against <place>`) and restore that copy into a new tree (`cpt audit restore <place>`). \
         If the chain holds, the line was written so (the log is append-only, so no command rewrites it): keep the log as it is and report the line",
        s("compartment"),
        s("case"),
        s("issue"),
        s("id"),
        l["seq"],
    )
}

/// Field `k` of a ledger line: absent or null is the empty value; anything else must read.
fn field<T: serde::de::DeserializeOwned + Default>(l: &Value, k: &str) -> Result<T, String> {
    match l.get(k) {
        None | Some(Value::Null) => Ok(T::default()),
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| malformed(l, k, e)),
    }
}

/// Fold the lines of one compartment's ledger (in log order) into its issues. A line whose
/// `decided_by`, `carries` or evidence does not read stops the fold (see [`malformed`]).
pub fn fold(lines: &[Value], view: View) -> Result<Vec<Issue>, String> {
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
    let mut issues: BTreeMap<(String, String), Issue> = BTreeMap::new();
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
        let carries: Origin = field(&l, "carries")?;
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
                    carries: Origin::new(),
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
                let evidence: Vec<Evidence> = field(&l, "evidence")?;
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
                let evidence: Vec<Evidence> = field(&l, "evidence")?;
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

/// The ledger lines of `c` (of one case, when given), in log order.
pub fn lines(root: &Path, c: &CompartmentId, case: Option<&str>) -> Result<Vec<Value>, String> {
    crate::index::load(root)?.ledger(c.as_str(), case)
}

/// The issues of `c`, folded.
pub fn issues(root: &Path, c: &CompartmentId, case: Option<&str>, view: View) -> Result<Vec<Issue>, String> {
    fold(&lines(root, c, case)?, view)
}

// ---- recording ----

/// What a new decision says.
#[derive(Debug, Clone)]
pub struct Decide {
    pub value: Value,
    pub options: Option<Value>,
    pub decided_by: Actor,
    pub decided_at: String,
    pub via: Option<String>,
    pub evidence: Vec<Evidence>,
    pub supersedes: Option<String>,
    pub change: Option<String>,
    pub reason: Option<String>,
}

/// What a correction puts right (only the fields given).
#[derive(Debug, Clone, Default)]
pub struct Correct {
    pub title: Option<String>,
    pub value: Option<Value>,
    pub decided_by: Option<Actor>,
    pub decided_at: Option<String>,
    pub via: Option<String>,
    pub evidence: Option<Vec<Evidence>>,
}

fn is_person(by: &str) -> bool {
    by.starts_with("person:")
}

fn via_ok(pol: &Policy, via: Option<&str>) -> Result<Option<String>, String> {
    match via {
        None => Ok(None),
        Some(v) if !pol.vias.is_empty() && !pol.vias.iter().any(|x| x == v) => Err(format!("via {v:?} is not one of the policy's: {}", pol.vias.join(", "))),
        Some(v) => text(v, "via").map(Some),
    }
}

/// Add one event under the ledger's lock, after `check` saw the case as it stands.
/// The row's `id` is given here; `issue: None` raises a new issue.
fn record(
    p: &Place,
    case: &str,
    issue: Option<&str>,
    kind: &str,
    by: &str,
    carries: Origin,
    check: impl FnOnce(&[Issue]) -> Result<Value, String>,
) -> Result<(String, String), crate::CptError> {
    case_ok(case)?;
    if PERSON_ONLY.contains(&kind) && !is_person(by) && crate::autonomy::rule_of(by).is_none() {
        return Err(crate::CptError::people_only(format!(
            "recording a {kind} event is for a person at a terminal, or a decisions rule (cpt decisions); a session may raise issues and propose"
        )));
    }
    let lock_path = p.root.join(audit::AUDIT_DIR).join("ledger.lock");
    std::fs::create_dir_all(lock_path.parent().expect("in a folder")).map_err(|e| format!("{}: {e}", lock_path.parent().expect("in a folder").display()))?;
    let _lock = crate::platform::lock_file(&lock_path)?;
    let all = lines(&p.root, &p.compartment, Some(case))?;
    let folded = fold(&all, View::default())?;
    let issue = match issue {
        Some(i) => {
            if !folded.iter().any(|x| x.issue == i) {
                return Err(format!("no issue {i} in case {case} of '{}'", p.compartment).into());
            }
            i.to_owned()
        }
        None => format!("I-{:04}", folded.len() + 1),
    };
    let mut row = check(&folded)?;
    let id = format!("E-{:04}", all.len() + 1);
    let base = json!({
        "tool": "cpt decisions", "access": ACCESS, "allowed": true, "compartment": p.compartment,
        "case": case, "issue": issue, "event": kind, "id": id, "by": by, "carries": carries,
    });
    if let (Value::Object(r), Value::Object(b)) = (&mut row, base) {
        r.extend(b);
    }
    audit::append(&p.root, &row)?;
    Ok((issue, id))
}

fn find<'a>(folded: &'a [Issue], issue: &str) -> &'a Issue {
    folded.iter().find(|x| x.issue == issue).expect("checked by record")
}

/// Raise an issue: the question to be decided. Its id is returned.
pub fn raise(p: &Place, case: &str, title: &str, subject: Option<&str>, reference: Option<&str>, by: &str, carries: Origin) -> Result<String, String> {
    let title = text(title, "title")?;
    let subject = subject.map(|s| text(s, "subject")).transpose()?;
    let reference = reference.map(|s| text(s, "ref")).transpose()?;
    if let Some(r) = &reference {
        if lines(&p.root, &p.compartment, Some(case))?.iter().any(|l| l["event"] == "raised" && l["ref"] == r.as_str()) {
            return Err(format!("case {case} has an issue with ref {r} already"));
        }
    }
    let (issue, _) = record(p, case, None, "raised", by, carries, |_| Ok(json!({ "title": title, "subject": subject, "ref": reference })))?;
    Ok(issue)
}

/// Propose a value for an issue (a session's, or a person's draft). Decides nothing.
pub fn propose(p: &Place, case: &str, issue: &str, value: Value, reason: Option<&str>, by: &str, carries: Origin) -> Result<String, String> {
    let reason = reason.map(|r| text(r, "reason")).transpose()?;
    let (_, id) = record(p, case, Some(issue), "proposed", by, carries, |f| {
        if find(f, issue).state == "withdrawn" {
            return Err(format!("{issue} was withdrawn: reopen it first"));
        }
        Ok(json!({ "value": value, "reason": reason }))
    })?;
    Ok(id)
}

/// Record a decision. Over one that stands, it must name it (`supersedes`), say whether it
/// is an overturn or a change, and why.
pub fn decide(p: &Place, pol: &Policy, case: &str, issue: &str, d: Decide, by: &str) -> Result<(String, String), String> {
    let (_, at) = when(&d.decided_at)?;
    let via = via_ok(pol, d.via.as_deref())?;
    if d.evidence.is_empty() && !pol.oral {
        return Err("the policy keeps no decision without evidence (oral = false): give --evidence <file>[=<kind>]".into());
    }
    let reason = d.reason.as_deref().map(|r| text(r, "reason")).transpose()?;
    let assurance = if pol.confirms(&d.evidence) { "confirmed" } else { "stated" };
    let carries: Origin = d.evidence.iter().flat_map(|e| e.carries.iter().cloned()).collect();
    let (_, id) = record(p, case, Some(issue), "decided", by, carries, |f| {
        let i = find(f, issue);
        if i.state == "withdrawn" {
            return Err(format!("{issue} was withdrawn: reopen it first"));
        }
        match (&i.current, &d.supersedes) {
            (None, Some(s)) => return Err(format!("{issue} has no decision for {s} to supersede")),
            (Some(c), None) => {
                return Err(format!("{issue} stands decided by {}: a new decision names it (--supersedes {} --change overturn|change --reason ...); a record that was wrong is corrected instead (cpt decisions correct)", c.event, c.event))
            }
            (Some(c), Some(s)) if &c.event != s => return Err(format!("{issue}'s decision is {}, not {s}", c.event)),
            (Some(c), Some(_)) => {
                if !matches!(d.change.as_deref(), Some("overturn" | "change")) {
                    return Err("--change overturn (the decision was reversed) or change (it was revised)".into());
                }
                if reason.is_none() {
                    return Err("say why it changed (--reason)".into());
                }
                if crate::clock::parse(&c.decided_at).is_some_and(|old| at < old) {
                    return Err(format!("{} was decided at {}, after {}: if a record is wrong, correct it", c.event, c.decided_at, d.decided_at));
                }
            }
            (None, None) => {}
        }
        Ok(json!({
            "value": d.value, "options": d.options, "decided_by": d.decided_by, "decided_at": d.decided_at, "via": via,
            "evidence": d.evidence, "assurance": assurance, "supersedes": d.supersedes,
            "change": d.supersedes.as_ref().and(d.change.clone()), "reason": reason, "policy_sha256": pol.sha256,
        }))
    })?;
    Ok((id, assurance.into()))
}

/// Confirm the standing decision with evidence (minutes approved, a signed mail).
#[allow(clippy::too_many_arguments)]
pub fn confirm(
    p: &Place,
    pol: &Policy,
    case: &str,
    issue: &str,
    who: Option<Actor>,
    at: &str,
    via: Option<&str>,
    evidence: Vec<Evidence>,
    by: &str,
) -> Result<String, String> {
    when(at)?;
    let via = via_ok(pol, via)?;
    if !pol.confirms(&evidence) {
        return Err(if pol.confirm_kinds.is_empty() {
            "confirming needs evidence (--evidence <file>[=<kind>])".into()
        } else {
            format!("confirming needs evidence of a kind the policy counts: {}", pol.confirm_kinds.join(", "))
        });
    }
    let carries: Origin = evidence.iter().flat_map(|e| e.carries.iter().cloned()).collect();
    let (_, id) = record(p, case, Some(issue), "confirmed", by, carries, |f| {
        let i = find(f, issue);
        let d = i.current.as_ref().filter(|_| i.state == "decided").ok_or(format!("{issue} has no standing decision to confirm"))?;
        Ok(json!({ "decision": d.event, "confirmed_by": who, "at": at, "via": via, "evidence": evidence, "policy_sha256": pol.sha256 }))
    })?;
    Ok(id)
}

/// Open the question again (the standing decision is kept, marked reopened), or close it
/// without a decision.
pub fn reopen_or_withdraw(p: &Place, case: &str, issue: &str, kind: &str, at: &str, reason: &str, by: &str) -> Result<String, String> {
    when(at)?;
    let reason = text(reason, "reason")?;
    let (_, id) = record(p, case, Some(issue), kind, by, Origin::new(), |f| {
        let state = find(f, issue).state.as_str();
        match (kind, state) {
            ("reopened", "open" | "proposed" | "reopened") => Err(format!("{issue} is {state}: nothing to reopen")),
            ("withdrawn", "withdrawn") => Err(format!("{issue} is withdrawn already")),
            ("reopened" | "withdrawn", _) => Ok(json!({ "at": at, "reason": reason })),
            _ => Err(format!("no event {kind}")),
        }
    })?;
    Ok(id)
}

/// Correct an event that was recorded wrong: what it should have said, and why.
pub fn correct(p: &Place, pol: &Policy, case: &str, event: &str, c: Correct, reason: &str, by: &str) -> Result<String, String> {
    let reason = text(reason, "reason")?;
    let all = lines(&p.root, &p.compartment, Some(case))?;
    let target = all.iter().find(|l| l["id"] == event).ok_or(format!("no event {event} in case {case}"))?;
    let kind = target["event"].as_str().unwrap_or_default();
    let mut fields = Map::new();
    if let Some(t) = c.title {
        if kind != "raised" {
            return Err("--title corrects a raised event".into());
        }
        fields.insert("title".into(), json!(text(&t, "title")?));
    }
    let decision_fields = c.value.is_some() || c.decided_by.is_some() || c.decided_at.is_some() || c.via.is_some() || c.evidence.is_some();
    if decision_fields && kind != "decided" {
        return Err(format!("{event} is a {kind} event: only a decided event's value, who, when, via and evidence are corrected"));
    }
    if let Some(v) = c.value {
        fields.insert("value".into(), v);
    }
    if let Some(a) = c.decided_by {
        fields.insert("decided_by".into(), json!(a));
    }
    if let Some(t) = c.decided_at {
        when(&t)?;
        fields.insert("decided_at".into(), json!(t));
    }
    if let Some(v) = c.via {
        fields.insert("via".into(), json!(via_ok(pol, Some(&v))?));
    }
    let mut carries = Origin::new();
    if let Some(e) = c.evidence {
        carries.extend(e.iter().flat_map(|x| x.carries.iter().cloned()));
        fields.insert("assurance".into(), json!(if pol.confirms(&e) { "confirmed" } else { "stated" }));
        fields.insert("evidence".into(), json!(e));
    }
    if fields.is_empty() {
        return Err("nothing to correct: give what the record should have said".into());
    }
    let before: Map<String, Value> = fields.keys().map(|k| (k.clone(), target[k].clone())).collect();
    let issue = target["issue"].as_str().unwrap_or_default().to_owned();
    let (_, id) = record(p, case, Some(&issue), "corrected", by, carries, |_| {
        Ok(json!({ "target": event, "fields": fields, "before": before, "reason": reason, "policy_sha256": pol.sha256 }))
    })?;
    Ok(id)
}

// ---- what depends on decisions ----

/// `<case>/<E-id>` of a decision.
pub fn decision_ref(s: &str) -> Result<(String, String), String> {
    let (case, id) = s.split_once('/').ok_or(format!("{s:?}: a decision is <case>/<event id>, e.g. req-x/E-0031"))?;
    case_ok(case)?;
    if !id.strip_prefix("E-").is_some_and(|n| n.len() >= 4 && n.bytes().all(|b| b.is_ascii_digit())) {
        return Err(format!("{id:?}: an event id is E-0001"));
    }
    Ok((case.to_owned(), id.to_owned()))
}

/// Whether `<case>/<E-id>` is a decision that stands now; `Err` says why not.
pub fn stands(root: &Path, c: &CompartmentId, reference: &str) -> Result<Result<(), String>, String> {
    Ok(standing(root, c, reference)?.map(|_| ()))
}

/// The decision `<case>/<E-id>` as it stands now (who decided, how sure: corrections and
/// confirmations folded in); `Err` says why it does not stand.
pub fn standing(root: &Path, c: &CompartmentId, reference: &str) -> Result<Result<Decision, String>, String> {
    let (case, id) = decision_ref(reference)?;
    let folded = issues(root, c, Some(&case), View::default())?;
    for i in folded {
        if let Some(h) = i.history.iter().find(|h| h["id"] == id.as_str() && h["type"] == "decided") {
            return Ok(match (i.current, i.state.as_str()) {
                (_, "withdrawn") => Err(format!("{} was withdrawn", i.issue)),
                (_, "reopened") => Err(format!("{} was reopened", i.issue)),
                (Some(d), _) if d.event == id => Ok(d),
                _ => Err(format!("superseded by {}", h["superseded_by"].as_str().unwrap_or("a later decision"))),
            });
        }
    }
    Err(format!("{reference} is not a decided event of '{c}'"))
}

/// Works of `c` that rest on decisions that no longer stand.
pub fn affected(root: &Path, c: &CompartmentId) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for w in crate::work::load(root, c)?.values() {
        for d in &w.decisions {
            if let Err(why) = stands(root, c, d)? {
                out.push(json!({ "work": w.id, "status": w.status, "goal": w.goal, "decision": d, "why": why }));
            }
        }
    }
    Ok(out)
}

// ---- what a session is told ----

/// What a session that sees ledger records takes in: the other compartments' information
/// they carry goes into its run, as any read would.
pub fn note_read(root: &Path, c: &CompartmentId, run: Option<&str>, tool: &str, carries: &Origin) -> Result<(), String> {
    let (Some(run), false) = (run, carries.is_empty()) else {
        return Ok(());
    };
    audit::append(
        root,
        &json!({
            "tool": tool, "access": "read", "allowed": true, "run": run, "session": c, "compartment": c,
            "derived_from": carries, "reason": "decision records",
        }),
    )
    .map(|_| ())
}

/// What a session's own words carry: what its run took in from other compartments.
pub fn session_carries(root: &Path, c: &CompartmentId, run: Option<&str>) -> Result<Origin, String> {
    Ok(match run {
        Some(r) => crate::origin::of_session(root, r)?.into_iter().filter(|s| &s.owner != c).collect(),
        None => Origin::new(),
    })
}

/// One row of a list: the issue without its history.
pub fn summary(i: &Issue) -> Value {
    json!({
        "case": i.case, "issue": i.issue, "title": i.title, "ref": i.reference, "state": i.state,
        "value": i.current.as_ref().map(|d| &d.value), "event": i.current.as_ref().map(|d| &d.event),
        "decided_by": i.current.as_ref().map(|d| &d.decided_by), "decided_at": i.current.as_ref().map(|d| &d.decided_at),
        "via": i.current.as_ref().and_then(|d| d.via.as_ref()), "assurance": i.current.as_ref().map(|d| &d.assurance),
        "evidence": i.current.as_ref().map(|d| d.evidence.len()).unwrap_or(0),
        "proposals": i.proposals.len(), "changes": i.changes,
    })
}

/// A short account of the compartment's standing decisions and open issues, for a session
/// to start with, and what other compartments' information it carries. `None`: no ledger.
pub fn digest(root: &Path, c: &CompartmentId) -> Result<Option<(String, Origin)>, String> {
    const MAX: usize = 8 * 1024;
    let all = issues(root, c, None, View::default())?;
    if all.is_empty() {
        return Ok(None);
    }
    let mut text = String::from(
        "# Decisions of this compartment (cpt decisions)\n\nThe person keeps these records. A decision stands until the person records another; \
         `stated` ones were said but not yet shown in writing. Proposals decide nothing. Use the `decisions` tool for an issue's history.\n",
    );
    let mut carries = Origin::new();
    let mut left = 0;
    for i in all.iter().filter(|i| i.state != "withdrawn") {
        let line = match &i.current {
            Some(d) => format!(
                "\n- {}/{} {}{}: {} ({}, {} by {}:{} on {}{})",
                i.case,
                i.issue,
                i.title,
                if i.state == "reopened" { " [reopened]" } else { "" },
                d.value,
                d.event,
                d.assurance,
                d.decided_by.kind,
                d.decided_by.id,
                d.decided_at,
                if i.changes > 0 { format!(", changed {} time(s)", i.changes) } else { String::new() }
            ),
            None => format!("\n- {}/{} {}: {}", i.case, i.issue, i.title, i.state),
        };
        if text.len() + line.len() > MAX {
            left += 1;
            continue;
        }
        text.push_str(&line);
        carries.extend(i.carries.iter().cloned());
    }
    if left > 0 {
        text.push_str(&format!("\n\n({left} more issue(s): see the decisions tool)"));
    }
    Ok(Some((text, carries)))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let f = fold(&sample(), View { as_of: crate::clock::parse("2026-11-25"), known_at: None }).unwrap();
        let d = f[0].current.as_ref().unwrap();
        assert_eq!((d.event.as_str(), d.assurance.as_str()), ("E-0003", "confirmed"));
        // As recorded on 12-02 (before the correction): the overturn, with its first date.
        let f = fold(&sample(), View { as_of: None, known_at: crate::clock::parse("2026-12-02T12:00:00Z") }).unwrap();
        assert_eq!(f[0].current.as_ref().unwrap().decided_at, "2026-12-01");
        // On 11-21, the decision existed in the world but was not yet recorded.
        let f = fold(&sample(), View { as_of: None, known_at: crate::clock::parse("2026-11-21") }).unwrap();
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

    #[test]
    fn a_malformed_origin_or_evidence_stops_the_fold() {
        // Read as empty, a bad owner would drop another compartment's mark (the boundary
        // would open), so the fold refuses the line, as it does a bad decided_by.
        let refused = |l: Vec<Value>, k: &str, id: &str| {
            let e = fold(&l, View::default()).unwrap_err();
            for part in [format!("`{k}` is malformed"), format!("event {id}"), "case req".into(), "cpt audit verify".into(), "cpt audit restore".into()] {
                assert!(e.contains(&part), "{part}: {e}");
            }
        };
        let bad_owner = json!({ "carries": [{ "agreement": "nda-bc", "owner": "../company-c" }] });
        refused(with(2, bad_owner), "carries", "E-0002");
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
        // Absent or null is no origin, as before; a good one is kept.
        assert!(fold(&with(2, json!({ "carries": null, "evidence": null })), View::default()).is_ok());
        let good = json!({ "carries": [{ "agreement": "nda-bc", "owner": "company-c" }] });
        assert_eq!(fold(&with(2, good), View::default()).unwrap()[0].carries.len(), 1);
        // A line past `known_at` is not read, so it stops nothing.
        let mut l = sample();
        l.push(line(7, "2026-12-09T00:00:00Z", "proposed", "I-0001", "E-0007", json!({ "carries": "x" })));
        assert!(fold(&l, View { as_of: None, known_at: crate::clock::parse("2026-12-08") }).is_ok());
    }

    #[test]
    fn actors() {
        assert_eq!(Actor::parse("customer:acme/suzuki", Some("owner")).unwrap().kind, "customer");
        assert!(Actor::parse("suzuki", None).is_err());
        assert!(Actor::parse("Customer:x", None).is_err());
        assert!(decision_ref("req-x/E-0031").is_ok());
        assert!(decision_ref("req-x/31").is_err());
    }
}
