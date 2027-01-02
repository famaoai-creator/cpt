//! Process declarations (`cpt.process/1`): the shape a matter (see [`crate::matter`]) may
//! take — its states, the edges between them, and what must have happened for each edge
//! to be passed. A declaration grants nothing: it only narrows the paths a matter may
//! follow. Which compartment uses which declaration is the label's (`[process.<name>]`,
//! pinned by sha256); the file lives in the operator's `<config>/processes/`.
//!
//! cpt passes an edge itself when its cause is recorded (core advances; an engine outside
//! only makes causes happen), so a declaration must leave no choice: the causes of the
//! edges leaving one state must not overlap. [`check`] proves that, and the rest of the
//! shape, before a declaration is used:
//! * every state is reachable from `start`, and a final state from every state;
//! * every loop passes a state with `max_visits`;
//! * each `[[require]]` holds: every path from `start` to its state passes the states it
//!   names;
//! * a fact anyone may record (`from = "any"`, asserted) leads only to a final state: it
//!   can stop a matter, never move it towards an effect. So is a person's fact that a rule
//!   let a program record (see [`crate::matter::takes`]).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const SCHEMA: &str = "cpt.process/1";
/// Where declarations live: `<config>/processes/<file>`.
pub const DIR: &str = "processes";
/// A matter abandoned by anyone ends here, outside the declared graph (it only narrows).
pub const ABANDONED: &str = "abandoned";
/// The seconds a `do` answer's `again_after` may say: from one second to a day. Outside
/// them it is no "not yet", and the write is not asked again of itself.
pub const AGAIN_AFTER: std::ops::RangeInclusive<i64> = 1..=86_400;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Process {
    pub schema: String,
    pub name: String,
    pub version: u32,
    pub start: String,
    #[serde(rename = "final")]
    pub finals: Vec<String>,
    /// The intake source of the label whose items each open a matter.
    pub open_on: OpenOn,
    #[serde(default)]
    pub state: BTreeMap<String, State>,
    #[serde(default)]
    pub edge: Vec<Edge>,
    /// Who may record each fact the edges look at.
    #[serde(default)]
    pub fact: BTreeMap<String, FactDecl>,
    #[serde(default)]
    pub require: Vec<Require>,
    /// A write cpt asks for itself, once, when a matter has ended (a final state, or
    /// abandoned), through the same decision as any write: what the matter held outside cpt
    /// (a working copy) is let go however it ended. Its arguments are bound as a state's
    /// action's. A matter that ended before the declaration had one is asked for too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Action>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OpenOn {
    pub inbox: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    /// The label's recipe whose work cpt opens each time the matter enters this state.
    #[serde(default)]
    pub work: Option<String>,
    /// The most times a matter enters this state; one more entry holds the matter.
    #[serde(default)]
    pub max_visits: Option<u32>,
    /// After this long in the state (`6h`), the matter is held for a person.
    #[serde(default)]
    pub timeout: Option<String>,
    /// Matters in the states of this key at once (`exclusive = "repo"`: one at a time,
    /// counted over every state that names the key; more with `slots`).
    #[serde(default)]
    pub exclusive: Option<String>,
    /// How many matters the `exclusive` key lets in at once (default 1; 1 to 64). The states
    /// of one key say the same. A matter whose start state is full waits to open.
    #[serde(default)]
    pub slots: Option<u32>,
    /// The writes a matter's work may ask for in this state (`"github:create_pull_request"`,
    /// `<connection>:<tool>`, or `{ tool = "...", args = { pull_number = "{matter.pr}" } }`
    /// to bind arguments to the matter's values); in any other state they are refused.
    /// `send:<channel>` names a message on one of the compartment's channels.
    #[serde(default)]
    pub actions: Vec<Action>,
    /// A write cpt asks for itself when the matter enters this state (one of `actions`,
    /// its arguments all given): it passes the same decision as any write. An answer that
    /// says `again_after` (whole seconds, [`AGAIN_AFTER`]) is a "not yet": the write is asked
    /// for again that long after, while the matter stays.
    #[serde(default, rename = "do")]
    pub on_enter: Option<String>,
    /// When cpt lifts the hold it put on a matter here because its `do` ended in error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lift: Option<Lift>,
}

/// `lift = { fact = "base.checks", is = { state = "passed" }, said = "itself fails at" }`: a
/// hold cpt put on the matter in this state because its `do` ended in error, with the
/// connector's words holding `said`, is lifted by cpt once the source records the fact with
/// these values after the hold. The write is then asked again (when reversible). Any other hold
/// is left alone.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Lift {
    pub fact: String,
    #[serde(default)]
    pub is: BTreeMap<String, Value>,
    pub said: String,
}

/// A write a state allows, and what its arguments must be.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Action {
    pub tool: String,
    /// Argument name → the value it must have: text, a number, true/false, or
    /// `{matter.<var>}` (the matter's value; a matter without it may not ask).
    pub args: BTreeMap<String, Value>,
}

impl<'de> Deserialize<'de> for Action {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Full {
            tool: String,
            #[serde(default)]
            args: BTreeMap<String, Value>,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Spec {
            Name(String),
            Full(Full),
        }
        Ok(match Spec::deserialize(d)? {
            Spec::Name(tool) => Action { tool, args: BTreeMap::new() },
            Spec::Full(f) => Action { tool: f.tool, args: f.args },
        })
    }
}

impl State {
    pub fn action(&self, tool: &str) -> Option<&Action> {
        self.actions.iter().find(|a| a.tool == tool)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub cause: Cause,
    /// Values the matter keeps from the fact that caused the edge: `{ head_sha = "head_sha" }`
    /// takes the fact's `head_sha`. Only from a fact cause.
    #[serde(default)]
    pub binds: BTreeMap<String, String>,
    /// Said to the work the next state opens (`{why}` in the recipe's goal): written by
    /// whoever wrote the declaration, never taken from what came in.
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Cause {
    /// The work the matter opened in the `from` state reached this status.
    #[serde(default)]
    pub work: Option<WorkEnd>,
    /// A fact of this name, recorded for the matter since it entered the state.
    #[serde(default)]
    pub fact: Option<String>,
    /// The fact's values this edge needs (`{matter.<var>}` is the matter's value).
    #[serde(default)]
    pub is: BTreeMap<String, Value>,
    /// A person at a terminal, or a program by a `move` rule, moves the matter along this
    /// edge (`cpt matter move`).
    #[serde(default)]
    pub person: bool,
    /// A write of the matter (`<connection>:<tool>`), asked for in the `from` state, was done.
    #[serde(default)]
    pub act: Option<String>,
    /// How the write ended (an act only): `ok`, the connector answered without an error (what
    /// an act cause waits for when it says nothing), or `refused`, a key of the rule that
    /// would have made it said no and it was not made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<ActEnd>,
    /// A decision of the compartment's ledger (`<case>/<issue>`) was decided, and stands.
    #[serde(default)]
    pub decision: Option<String>,
    /// Who must have decided it, as the ledger has it now (`<kind>:<id>`, e.g.
    /// `member:sales/tanaka`; a `*` at the end takes whatever follows: `customer:acme/*`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The decision must be confirmed: it has evidence of a kind the ledger's policy counts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirmed: bool,
    /// The decision must have evidence cpt itself read through this pull source of the
    /// compartment (`*`: any of its pull sources), not only a file someone put there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_from: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkEnd {
    Accepted,
    Rejected,
}

/// How a write of the matter ended, as an act cause names it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ActEnd {
    #[default]
    Ok,
    Refused,
}

impl ActEnd {
    /// The outcome a write's record has (`ok`, `refused`).
    pub fn word(self) -> &'static str {
        match self {
            ActEnd::Ok => "ok",
            ActEnd::Refused => "refused",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FactDecl {
    /// `source:<id>` (a pinned program cpt runs: observed or computed), `person` (a person
    /// at a terminal, or a program a `move` rule names it for, which may only end a matter), or `any` (asserted: any program outside sessions).
    pub from: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Require {
    pub state: String,
    pub after: Vec<String>,
}

/// What kind of cause an edge waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Work,
    Fact,
    Person,
    Act,
    Decision,
}

impl Cause {
    pub fn kind(&self) -> Result<Kind, String> {
        let set = [self.work.is_some(), self.fact.is_some(), self.person, self.act.is_some(), self.decision.is_some()];
        let kind = match set {
            [true, false, false, false, false] => Kind::Work,
            [false, true, false, false, false] => Kind::Fact,
            [false, false, true, false, false] => Kind::Person,
            [false, false, false, true, false] => Kind::Act,
            [false, false, false, false, true] => Kind::Decision,
            _ => return Err(CAUSES.into()),
        };
        if !self.is.is_empty() && !matches!(kind, Kind::Fact | Kind::Act) {
            return Err(format!("is applies to a fact or an act; {CAUSES}"));
        }
        if (self.by.is_some() || self.confirmed || self.evidence_from.is_some()) && kind != Kind::Decision {
            return Err(format!("by, confirmed and evidence_from apply to a decision; {CAUSES}"));
        }
        if self.outcome.is_some() && kind != Kind::Act {
            return Err(format!("outcome applies to an act; {CAUSES}"));
        }
        Ok(kind)
    }

    /// How the write an act cause waits for must have ended (`ok` unless it says).
    pub fn act_end(&self) -> ActEnd {
        self.outcome.unwrap_or_default()
    }

    /// Whether a decision by `who` (`<kind>:<id>`), confirmed or only stated, with evidence
    /// cpt read through the pull sources `pulled`, is one this edge waits for: `by`,
    /// `confirmed` and `evidence_from` only take away from what `decision` allows.
    pub fn takes_decision(&self, who: &str, confirmed: bool, pulled: &BTreeSet<String>) -> bool {
        let from = match self.evidence_from.as_deref() {
            None => true,
            Some("*") => !pulled.is_empty(),
            Some(source) => pulled.contains(source),
        };
        from && (confirmed || !self.confirmed) && self.by.as_deref().is_none_or(|by| by_matches(by, who))
    }
}

/// `by` against who decided: the whole of it, or what is before a `*` at the end
/// ([`cpt_core::pattern`], the one wildcard of permissions).
fn by_matches(by: &str, who: &str) -> bool {
    cpt_core::pattern::matches(by, who)
}

/// Whether no one is taken by both: then two edges of one decision do not leave a choice.
fn by_apart(a: &str, b: &str) -> bool {
    match (a.strip_suffix('*'), b.strip_suffix('*')) {
        (Some(x), Some(y)) => !x.starts_with(y) && !y.starts_with(x),
        (Some(x), None) => !b.starts_with(x),
        (None, Some(y)) => !a.starts_with(y),
        (None, None) => a != b,
    }
}

/// `by` as written: `<kind>:<id>` as the ledger writes who decided, `*` only at the end.
fn by_ok(by: &str) -> bool {
    let Some((kind, id)) = by.split_once(':') else { return false };
    let kind_ok = !kind.is_empty() && kind.len() <= 32 && kind.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    let id_ok = !id.is_empty()
        && id.len() <= 128
        && !id.chars().any(char::is_control)
        && matches!(cpt_core::pattern::Pattern::parse(by), Ok(cpt_core::pattern::Pattern::Exact(_) | cpt_core::pattern::Pattern::Prefix(_)));
    kind_ok && id_ok
}

const CAUSES: &str = "a cause is one of: work = \"accepted\"|\"rejected\", fact = \"<name>\" (with is), act = \"<connection>:<tool>\" (with is, or outcome = \"refused\"), decision = \"<case>/<issue>\" (with by, confirmed, evidence_from), person = true";

fn a_dup(a: &[Action]) -> bool {
    let set: BTreeSet<&str> = a.iter().map(|x| x.tool.as_str()).collect();
    set.len() != a.len()
}

/// Whether `args` (a tool's arguments) carry the values `want` names, with `{matter.<var>}`
/// read from `vars`; the first that does not, and why.
pub fn args_bound(want: &BTreeMap<String, Value>, args: &Value, vars: &BTreeMap<String, String>) -> Result<(), String> {
    for (k, w) in want {
        let w = match w.as_str().and_then(|s| s.strip_prefix("{matter.")).and_then(|s| s.strip_suffix('}')) {
            Some(var) => Value::String(vars.get(var).cloned().ok_or_else(|| format!("the matter has no value {var:?} for argument {k:?}"))?),
            None => w.clone(),
        };
        let got = args.get(k).ok_or_else(|| format!("argument {k:?} must be {w}, and is missing"))?;
        let same = got == &w || (got.is_number() && w.as_str() == Some(&got.to_string())) || (w.is_number() && got.as_str() == Some(&w.to_string()));
        if !same {
            // What was sent is not repeated (it may be anything); what is bound is the
            // declaration's or the matter's own.
            return Err(format!("argument {k:?} must be {w}"));
        }
    }
    Ok(())
}

/// The arguments of a write cpt makes itself (`do`): every bound value filled in.
pub fn args_filled(want: &BTreeMap<String, Value>, vars: &BTreeMap<String, String>) -> Result<Value, String> {
    let mut out = serde_json::Map::new();
    for (k, w) in want {
        let v = match w.as_str().and_then(|s| s.strip_prefix("{matter.")).and_then(|s| s.strip_suffix('}')) {
            Some(var) => Value::String(vars.get(var).cloned().ok_or_else(|| format!("the matter has no value {var:?} for argument {k:?}"))?),
            None => w.clone(),
        };
        out.insert(k.clone(), v);
    }
    Ok(Value::Object(out))
}

/// `<connection>:<tool>`.
pub fn action_ok(a: &str) -> bool {
    a.split_once(':').is_some_and(|(c, t)| {
        !c.is_empty()
            && !t.is_empty()
            && a.len() <= 128
            && a.chars().all(|ch| ch.is_ascii_alphanumeric() || "-_.:".contains(ch))
            && !c.contains(':')
            && !t.contains(':')
    })
}

/// Where the fact comes from, as declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum From {
    Source(String),
    Person,
    Any,
}

impl FactDecl {
    pub fn origin(&self) -> Result<From, String> {
        match self.from.as_str() {
            "person" => Ok(From::Person),
            "any" => Ok(From::Any),
            s => match s.strip_prefix("source:") {
                Some(id) if name_ok(id) => Ok(From::Source(id.to_owned())),
                _ => Err(format!("from {s:?}: source:<id>, person or any")),
            },
        }
    }
}

/// A name in a process declaration (the process, a state, a variable, a fact as
/// `<source>.<fact>`): names joined by `.`.
pub fn name_ok(s: &str) -> bool {
    cpt_client::name::dotted_ok(s)
}

/// A value a matter keeps: short, and of characters that read as an identifier (a number,
/// a hash, `org/repo#12`), so it can be put in a goal without carrying words.
pub fn var_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 128 && v.chars().all(|c| c.is_ascii_alphanumeric() || "._:/#-".contains(c))
}

impl Process {
    pub fn parse(text: &str) -> Result<Self, String> {
        let p: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        if p.schema != SCHEMA {
            return Err(format!("schema is {:?}, not {SCHEMA:?}", p.schema));
        }
        Ok(p)
    }

    /// The states, declared or named by edges, `start` and `final`.
    pub fn names(&self) -> BTreeSet<&str> {
        let mut s: BTreeSet<&str> = self.state.keys().map(String::as_str).collect();
        s.insert(&self.start);
        s.extend(self.finals.iter().map(String::as_str));
        // A state named only by edges is a state too; a misspelt one is caught by the
        // shape checks (it reaches no final state, or nothing reaches it).
        s.extend(self.edge.iter().flat_map(|e| [e.from.as_str(), e.to.as_str()]).filter(|n| *n != "*"));
        s
    }

    pub fn is_final(&self, s: &str) -> bool {
        s == ABANDONED || self.finals.iter().any(|f| f == s)
    }

    /// The edges leaving `s` (a `*` edge leaves every state that is not final).
    pub fn leaving<'a>(&'a self, s: &'a str) -> impl Iterator<Item = (usize, &'a Edge)> + 'a {
        self.edge.iter().enumerate().filter(move |(_, e)| e.from == s || (e.from == "*" && !self.is_final(s)))
    }

    fn successors<'a>(&'a self, s: &'a str) -> BTreeSet<&'a str> {
        self.leaving(s).map(|(_, e)| e.to.as_str()).collect()
    }

    /// States reachable from `from` without passing through `without`.
    fn reach<'a>(&'a self, from: &'a str, without: &BTreeSet<&str>) -> BTreeSet<&'a str> {
        let mut seen = BTreeSet::new();
        let mut todo = vec![from];
        while let Some(s) = todo.pop() {
            if without.contains(s) || !seen.insert(s) {
                continue;
            }
            todo.extend(self.successors(s));
        }
        seen
    }
}

/// What `check` found: `failed` lists every property that does not hold.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub process: String,
    pub version: u32,
    pub sha256: String,
    pub states: usize,
    pub edges: usize,
    pub ok: bool,
    pub failed: Vec<String>,
    /// What every verdict here assumes.
    pub assuming: Vec<String>,
}

/// Check a declaration's shape (see the module's notes). `recipes`: the label's recipes,
/// when a label is known (`None` checks the file alone).
pub fn check(text: &str, recipes: Option<&BTreeSet<String>>) -> Result<Report, String> {
    let p = Process::parse(text)?;
    let mut failed = Vec::new();
    let mut bad = |s: String| failed.push(s);
    if !name_ok(&p.name) {
        bad(format!("name {:?}: names of lowercase letters, digits, '-' and '_' joined by '.', at most 63", p.name));
    }
    if p.version == 0 {
        bad("version starts at 1".into());
    }
    if p.finals.is_empty() {
        bad("final names at least one state".into());
    }
    if p.is_final(&p.start) {
        bad(format!("start {:?} is final", p.start));
    }
    let names = p.names();
    for n in &names {
        if !name_ok(n) || *n == ABANDONED || *n == "*" {
            bad(format!("state {n:?}: names of lowercase letters, digits, '-' and '_' joined by '.', at most 63 (not {ABANDONED:?}, cpt's own)"));
        }
    }
    if let Some(a) = &p.end {
        for f in action_faults("end", a) {
            bad(f);
        }
        if a.tool.starts_with("send:") {
            bad(format!("end = {:?}: cpt does not write messages itself; a work's session does", a.tool));
        }
    }
    for (n, s) in &p.state {
        for a in &s.actions {
            for f in action_faults(&format!("state {n:?}"), a) {
                bad(f);
            }
        }
        if a_dup(&s.actions) {
            bad(format!("state {n:?}: an action is listed twice"));
        }
        if let Some(d) = &s.on_enter {
            if s.action(d).is_none() {
                bad(format!("state {n:?}: do = {d:?} is not one of its actions"));
            } else if d.starts_with("send:") {
                bad(format!("state {n:?}: do = {d:?}: cpt does not write messages itself; a work's session does"));
            }
        }
        if let Some(l) = &s.lift {
            if s.on_enter.is_none() {
                bad(format!("state {n:?}: lift is for a hold its do put; it has no do"));
            }
            // Lifting widens: only a pinned source cpt runs itself may say what ended.
            if !matches!(p.fact.get(&l.fact).map(FactDecl::origin), Some(Ok(From::Source(_)))) {
                bad(format!(
                    "state {n:?}: lift waits for fact {:?}, which is not declared from a source ([fact.\"{}\"] from = \"source:<id>\")",
                    l.fact, l.fact
                ));
            }
            if l.is.is_empty() || l.is.iter().any(|(k, v)| !matches!(v, Value::String(_) | Value::Bool(_) | Value::Number(_)) || !name_ok(k) || is_var(v)) {
                bad(format!("state {n:?}: lift's is names at least one value, each plain (text, number or true/false)"));
            }
            if l.said.trim().is_empty() || l.said.chars().count() > 100 || l.said.chars().any(char::is_control) {
                bad(format!("state {n:?}: lift's said is words of the connector's answer, one line of at most 100 characters"));
            }
        }
        if p.is_final(n)
            && (s.work.is_some() || s.timeout.is_some() || s.max_visits.is_some() || s.exclusive.is_some() || s.slots.is_some() || !s.actions.is_empty())
        {
            bad(format!("state {n:?} is final: nothing happens in it"));
        }
        if let Some(t) = &s.timeout {
            if let Err(e) = cpt_client::duration(t) {
                bad(format!("state {n:?}: timeout {e}"));
            }
        }
        if s.max_visits == Some(0) {
            bad(format!("state {n:?}: max_visits is at least 1"));
        }
        if let Some(k) = &s.exclusive {
            if !name_ok(k) {
                bad(format!("state {n:?}: exclusive {k:?} is a key name"));
            }
            let other = p.state.iter().find(|(_, o)| o.exclusive.as_ref() == Some(k) && o.slots != s.slots);
            if let Some((o, _)) = other {
                bad(format!("state {n:?}: exclusive {k:?} has other slots than state {o:?} (the states of one key say the same)"));
            }
        }
        match (s.slots, &s.exclusive) {
            (Some(0) | Some(65..), _) => bad(format!("state {n:?}: slots is 1 to 64")),
            (Some(_), None) => bad(format!("state {n:?}: slots is the count of an exclusive key")),
            _ => {}
        }
        if let (Some(r), Some(known)) = (&s.work, recipes) {
            if !known.contains(r) {
                bad(format!("state {n:?}: the label has no recipe {r:?}"));
            }
        }
    }
    for (name, f) in &p.fact {
        if !name_ok(name) {
            bad(format!("fact {name:?}: names of lowercase letters, digits, '-' and '_' joined by '.', at most 63"));
        }
        if let Err(e) = f.origin() {
            bad(format!("fact {name:?}: {e}"));
        }
    }
    for (i, e) in p.edge.iter().enumerate() {
        let at = format!("edge {} ({} -> {})", i + 1, e.from, e.to);
        if e.from != "*" && !names.contains(e.from.as_str()) {
            bad(format!("{at}: no state {:?}", e.from));
        }
        if !names.contains(e.to.as_str()) {
            bad(format!("{at}: no state {:?}", e.to));
        }
        if p.is_final(&e.from) {
            bad(format!("{at}: leaves a final state"));
        }
        let kind = match e.cause.kind() {
            Ok(k) => k,
            Err(why) => {
                bad(format!("{at}: {why}"));
                continue;
            }
        };
        if e.from == "*" && kind != Kind::Person {
            bad(format!("{at}: an edge from every state is a person's"));
        }
        if kind == Kind::Work && p.state.get(&e.from).is_none_or(|s| s.work.is_none()) {
            bad(format!("{at}: waits for a work, but state {:?} opens none", e.from));
        }
        if let Some(f) = &e.cause.fact {
            match p.fact.get(f).map(FactDecl::origin) {
                None => bad(format!("{at}: fact {f:?} is not declared ([fact.\"{f}\"] from = ...)")),
                Some(Ok(From::Any)) if !p.is_final(&e.to) => {
                    bad(format!("{at}: fact {f:?} is asserted (from = \"any\"): it may only end a matter, not move it"))
                }
                _ => {}
            }
        }
        if let Some(a) = &e.cause.act {
            if p.state.get(&e.from).is_none_or(|s| s.action(a).is_none()) {
                bad(format!("{at}: waits for the write {a:?}, but state {:?} does not allow it (actions)", e.from));
            }
        }
        if let Some(d) = &e.cause.decision {
            let ok = d.split_once('/').is_some_and(|(c, i)| !c.is_empty() && !i.is_empty() && !i.contains('/'));
            if !ok {
                bad(format!("{at}: decision {d:?} is <case>/<issue>"));
            }
        }
        if let Some(f) = e.cause.evidence_from.as_deref().filter(|f| *f != "*" && !name_ok(f)) {
            bad(format!("{at}: evidence_from {f:?} is a pull source of the compartment (its name in the label), or \"*\" for any"));
        }
        if let Some(by) = e.cause.by.as_deref().filter(|by| !by_ok(by)) {
            bad(format!("{at}: by {by:?} is who decided, <kind>:<id> (member:sales/tanaka), or its start and a * (customer:acme/*)"));
        }
        if (kind == Kind::Fact || kind == Kind::Act) && !e.cause.is.is_empty() {
            for (k, v) in &e.cause.is {
                if !matches!(v, Value::String(_) | Value::Bool(_) | Value::Number(_)) || !name_ok(k) {
                    bad(format!("{at}: is.{k} is a plain value (text, number or true/false)"));
                }
            }
        }
        if !e.binds.is_empty() && !matches!(kind, Kind::Fact | Kind::Act) {
            bad(format!("{at}: binds takes values from a fact or an act only"));
        }
        // A refused write was not made: no answer, so no values to look at or keep.
        if e.cause.act_end() == ActEnd::Refused && (!e.cause.is.is_empty() || !e.binds.is_empty()) {
            bad(format!("{at}: a refused write has no answer: is and binds do not apply to outcome = \"refused\""));
        }
        for (var, key) in &e.binds {
            if var == "id" {
                bad(format!("{at}: binds id: the matter's own id is {{matter.id}}, not bound"));
            }
            if !name_ok(var) || !name_ok(key) {
                bad(format!("{at}: binds {var:?} = {key:?}: names of lowercase letters, digits, '-' and '_' joined by '.', at most 63"));
            }
        }
        if e.note.as_ref().is_some_and(|n| n.chars().count() > 300 || n.chars().any(char::is_control)) {
            bad(format!("{at}: note is one line of at most 300 characters"));
        }
    }
    // No choice is left to anyone but a person: causes leaving one state do not overlap.
    for s in &names {
        let out: Vec<(usize, &Edge)> = p.leaving(s).filter(|(_, e)| !e.cause.person).collect();
        for (a, (i, x)) in out.iter().enumerate() {
            for (j, y) in out.iter().skip(a + 1) {
                if overlap(&x.cause, &y.cause) {
                    bad(format!("state {s:?}: edges {} and {} wait for causes that can both hold; cpt would have to choose", i + 1, j + 1));
                }
            }
        }
    }
    // Shape.
    let none = BTreeSet::new();
    let reachable = p.reach(&p.start, &none);
    for n in &names {
        if !reachable.contains(n) {
            bad(format!("state {n:?} cannot be reached from {:?}", p.start));
        }
    }
    for n in &reachable {
        if !p.is_final(n) && !p.reach(n, &none).iter().any(|r| p.is_final(r)) {
            bad(format!("from state {n:?} no final state can be reached"));
        }
    }
    let bounded: BTreeSet<&str> = p.state.iter().filter(|(_, s)| s.max_visits.is_some()).map(|(n, _)| n.as_str()).collect();
    for n in &names {
        if bounded.contains(n) {
            continue;
        }
        // A loop through n that passes no bounded state: n reaches itself without them.
        let again = p.successors(n).into_iter().any(|next| p.reach(next, &bounded).contains(n));
        if again {
            bad(format!("state {n:?} is on a loop that passes no state with max_visits"));
        }
    }
    for r in &p.require {
        if !names.contains(r.state.as_str()) {
            bad(format!("require: no state {:?}", r.state));
            continue;
        }
        for a in &r.after {
            if !names.contains(a.as_str()) {
                bad(format!("require {:?}: no state {a:?}", r.state));
                continue;
            }
            let without: BTreeSet<&str> = [a.as_str()].into();
            if p.reach(&p.start, &without).contains(r.state.as_str()) {
                bad(format!("require: state {:?} can be reached without passing {a:?}", r.state));
            }
        }
    }
    let ok = failed.is_empty();
    Ok(Report {
        process: p.name.clone(),
        version: p.version,
        sha256: cpt_client::sha256_hex(text.as_bytes()),
        states: names.len(),
        edges: p.edge.len(),
        ok,
        failed,
        assuming: vec![
            "facts are recorded only by those their declaration names (cpt checks this when it records them)".into(),
            "a person may abandon any matter; that ends it outside the graph".into(),
        ],
    })
}

/// What is wrong with a write a declaration lists (`at`: where it stands): its name, and each
/// argument that is not a plain value or exactly `{matter.<name>}`.
fn action_faults(at: &str, a: &Action) -> Vec<String> {
    let mut out = Vec::new();
    if !action_ok(&a.tool) {
        out.push(format!("{at}: action {:?} is <connection>:<tool> (or send:<channel>)", a.tool));
    }
    for (k, v) in &a.args {
        let ok = match v {
            Value::String(t) => {
                t.chars().count() <= 256 && (!t.contains("{matter.") || t.strip_prefix("{matter.").and_then(|x| x.strip_suffix('}')).is_some_and(var_ok))
            }
            Value::Bool(_) | Value::Number(_) => true,
            _ => false,
        };
        if !ok || k.is_empty() || k.len() > 64 {
            out.push(format!("{at}: {} arg {k:?} is a plain value or exactly {{matter.<name>}}", a.tool));
        }
    }
    out
}

/// Whether two causes can hold at once.
fn overlap(a: &Cause, b: &Cause) -> bool {
    // Disjoint only when some value both name differs (literally).
    let values = || !a.is.iter().any(|(k, v)| b.is.get(k).is_some_and(|w| w != v && !is_var(v) && !is_var(w)));
    match (&a.work, &b.work, &a.fact, &b.fact, &a.act, &b.act, &a.decision, &b.decision) {
        (Some(x), Some(y), ..) => x == y,
        (_, _, Some(f), Some(g), ..) => f == g && values(),
        (_, _, _, _, Some(f), Some(g), ..) => f == g && a.act_end() == b.act_end() && values(),
        (.., Some(x), Some(y)) => x == y && !a.by.as_deref().zip(b.by.as_deref()).is_some_and(|(p, q)| by_apart(p, q)),
        _ => false,
    }
}

fn is_var(v: &Value) -> bool {
    v.as_str().is_some_and(|s| s.starts_with("{matter.") && s.ends_with('}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
schema = "cpt.process/1"
name = "fix-issue"
version = 1
start = "implement"
final = ["done"]
open_on = { inbox = "issues" }

[state.implement]
work = "fix"
max_visits = 3

[fact."gh.checks"]
from = "source:github"

[[edge]]
from = "implement"
to = "wait_ci"
cause = { work = "accepted" }

[[edge]]
from = "wait_ci"
to = "done"
cause = { fact = "gh.checks", is = { status = "success" } }

[[edge]]
from = "wait_ci"
to = "implement"
cause = { fact = "gh.checks", is = { status = "failure" } }

[[require]]
state = "done"
after = ["wait_ci"]
"#;

    #[test]
    fn a_good_declaration_passes() {
        let r = check(GOOD, None).unwrap();
        assert!(r.ok, "{:?}", r.failed);
    }

    #[test]
    fn overlapping_causes_unbounded_loops_and_skipped_requirements_fail() {
        let overlap = GOOD.replace("is = { status = \"failure\" }", "is = { conclusion = \"x\" }");
        assert!(check(&overlap, None).unwrap().failed.iter().any(|f| f.contains("cpt would have to choose")));
        let unbounded = GOOD.replace("max_visits = 3\n", "");
        assert!(check(&unbounded, None).unwrap().failed.iter().any(|f| f.contains("loop")));
        let skip = GOOD.replace("to = \"wait_ci\"\ncause = { work = \"accepted\" }", "to = \"done\"\ncause = { work = \"accepted\" }");
        let r = check(&skip, None).unwrap();
        assert!(r.failed.iter().any(|f| f.contains("without passing \"wait_ci\"")), "{:?}", r.failed);
        let asserted = GOOD.replace("from = \"source:github\"", "from = \"any\"");
        assert!(check(&asserted, None).unwrap().failed.iter().any(|f| f.contains("asserted")));
        let recipes: BTreeSet<String> = ["other".to_owned()].into();
        assert!(check(GOOD, Some(&recipes)).unwrap().failed.iter().any(|f| f.contains("no recipe")));
    }

    #[test]
    fn a_decision_edge_may_name_who_decided_and_ask_that_it_is_confirmed() {
        let text = |a: &str, b: &str| {
            format!(
                "schema = \"cpt.process/1\"\nname = \"m\"\nversion = 1\nstart = \"a\"\nfinal = [\"y\", \"z\"]\nopen_on = {{ inbox = \"i\" }}\n[state.a]\n\
                 [[edge]]\nfrom = \"a\"\nto = \"y\"\ncause = {{ {a} }}\n[[edge]]\nfrom = \"a\"\nto = \"z\"\ncause = {{ {b} }}\n"
            )
        };
        let failed = |a: &str, b: &str| check(&text(a, b), None).unwrap().failed;
        let d = "decision = \"req/I-0001\"";
        // Two edges of one decision leave no choice only when no one is taken by both.
        assert!(failed(&format!("{d}, by = \"member:sales/tanaka\", confirmed = true"), &format!("{d}, by = \"customer:acme/*\"")).is_empty());
        assert!(failed(&format!("{d}, by = \"member:sales/*\""), &format!("{d}, by = \"member:sales/tanaka\""))
            .iter()
            .any(|f| f.contains("cpt would have to choose")));
        assert!(failed(&format!("{d}, by = \"member:sales/tanaka\""), &format!("{d}, confirmed = true"))
            .iter()
            .any(|f| f.contains("cpt would have to choose")));
        // by is who decided as the ledger writes it; both belong to a decision only.
        for bad in ["tanaka", "member:", "member:*/tanaka", "Member:tanaka"] {
            assert!(failed(&format!("{d}, by = \"{bad}\""), "person = true").iter().any(|f| f.contains("is who decided")), "{bad}");
        }
        assert!(failed("person = true, confirmed = true", d).iter().any(|f| f.contains("apply to a decision")));
        let c = |by: Option<&str>, confirmed| Cause {
            by: by.map(str::to_owned),
            confirmed,
            ..Process::parse(&text(d, "person = true")).unwrap().edge[0].cause.clone()
        };
        let none = BTreeSet::new();
        assert!(c(None, false).takes_decision("customer:acme/suzuki", false, &none));
        assert!(c(Some("member:sales/*"), true).takes_decision("member:sales/tanaka", true, &none));
        assert!(!c(Some("member:sales/*"), true).takes_decision("member:sales/tanaka", false, &none), "stated only");
        assert!(!c(Some("member:sales/*"), false).takes_decision("member:salesforce", true, &none));
        assert!(!c(Some("member:sales/tanaka"), false).takes_decision("member:sales/tanaka2", true, &none));
        assert!(c(Some("member:田中*"), false).takes_decision("member:田中太郎", false, &none));
        // Evidence cpt read itself: through the source named, or through any.
        let from = |f: &str| Cause { evidence_from: Some(f.to_owned()), ..c(None, false) };
        let mail: BTreeSet<String> = ["mail".to_owned()].into();
        assert!(from("mail").takes_decision("member:a", false, &mail) && from("*").takes_decision("member:a", false, &mail));
        assert!(!from("chat").takes_decision("member:a", true, &mail), "read through another source");
        assert!(!from("*").takes_decision("member:a", true, &none) && !from("mail").takes_decision("member:a", true, &none), "only a file someone put there");
        assert!(failed(&format!("{d}, evidence_from = \"In Box\""), "person = true").iter().any(|f| f.contains("is a pull source")));
        assert!(failed(&format!("{d}, evidence_from = \"*\""), "person = true").is_empty());
        assert!(failed("person = true, evidence_from = \"mail\"", d).iter().any(|f| f.contains("apply to a decision")));
    }

    #[test]
    fn a_states_actions_bind_arguments_and_its_do_is_one_of_them() {
        let text = r#"schema = "cpt.process/1"
name = "m"
version = 1
start = "a"
final = ["z"]
open_on = { inbox = "i" }
[state.a]
actions = ["gh:create", { tool = "gh:merge", args = { pr = "{matter.pr}", squash = true } }]
do = "gh:merge"
[[edge]]
from = "a"
to = "z"
cause = { act = "gh:merge" }
"#;
        assert!(check(text, None).unwrap().ok, "{:?}", check(text, None).unwrap().failed);
        let p = Process::parse(text).unwrap();
        let merge = p.state["a"].action("gh:merge").unwrap();
        let vars: BTreeMap<String, String> = [("pr".to_owned(), "7".to_owned())].into();
        assert!(args_bound(&merge.args, &serde_json::json!({ "pr": 7, "squash": true }), &vars).is_ok());
        assert!(args_bound(&merge.args, &serde_json::json!({ "pr": 8, "squash": true }), &vars).unwrap_err().contains("must be"));
        assert!(args_bound(&merge.args, &serde_json::json!({ "pr": 7 }), &vars).unwrap_err().contains("missing"));
        assert!(args_bound(&merge.args, &serde_json::json!({ "pr": 7, "squash": true }), &BTreeMap::new()).unwrap_err().contains("no value"));
        assert_eq!(args_filled(&merge.args, &vars).unwrap(), serde_json::json!({ "pr": "7", "squash": true }));
        let other = text.replace("do = \"gh:merge\"", "do = \"gh:close\"");
        assert!(check(&other, None).unwrap().failed.iter().any(|f| f.contains("not one of its actions")));
        let send = text.replace("\"gh:create\"", "\"send:ops\"").replace("do = \"gh:merge\"", "do = \"send:ops\"");
        assert!(check(&send, None).unwrap().failed.iter().any(|f| f.contains("does not write messages itself")));
        let bad = text.replace("{matter.pr}", "pr-{matter.pr}");
        assert!(check(&bad, None).unwrap().failed.iter().any(|f| f.contains("exactly {matter.<name>}")));
    }

    #[test]
    fn an_end_write_is_checked_as_a_states_action_and_is_never_a_message() {
        let text = |end: &str| {
            format!(
                "schema = \"cpt.process/1\"\nname = \"m\"\nversion = 1\nstart = \"a\"\nfinal = [\"z\"]\nopen_on = {{ inbox = \"i\" }}\nend = {end}\n\
                 [state.a]\n[[edge]]\nfrom = \"a\"\nto = \"z\"\ncause = {{ person = true }}\n"
            )
        };
        let failed = |end: &str| check(&text(end), None).unwrap().failed;
        let good = "{ tool = \"dev:release\", args = { matter = \"{matter.id}\" } }";
        assert!(failed(good).is_empty(), "{:?}", failed(good));
        let p = Process::parse(&text(good)).unwrap();
        assert_eq!(p.end.as_ref().map(|a| a.tool.as_str()), Some("dev:release"));
        assert!(failed("{ tool = \"send:ops\" }").iter().any(|f| f.contains("does not write messages itself")));
        assert!(failed("{ tool = \"release\" }").iter().any(|f| f.contains("<connection>:<tool>")));
        assert!(failed("{ tool = \"dev:release\", args = { matter = \"m-{matter.id}\" } }").iter().any(|f| f.contains("exactly {matter.<name>}")));
        // None declared: nothing is asked when a matter ends.
        assert!(Process::parse(GOOD).unwrap().end.is_none());
    }

    #[test]
    fn a_write_a_key_refused_is_a_cause_of_its_own_with_no_values() {
        let text = |refused: &str| {
            format!(
                "schema = \"cpt.process/1\"\nname = \"m\"\nversion = 1\nstart = \"a\"\nfinal = [\"y\", \"z\"]\nopen_on = {{ inbox = \"i\" }}\n\
                 [state.a]\nactions = [\"gh:merge\"]\ndo = \"gh:merge\"\n\
                 [[edge]]\nfrom = \"a\"\nto = \"y\"\ncause = {{ act = \"gh:merge\" }}\n[[edge]]\nfrom = \"a\"\nto = \"z\"\ncause = {{ {refused} }}\n"
            )
        };
        let failed = |refused: &str| check(&text(refused), None).unwrap().failed;
        // Beside the write that was made, the refused one leaves no choice.
        assert!(failed("act = \"gh:merge\", outcome = \"refused\"").is_empty());
        let p = Process::parse(&text("act = \"gh:merge\", outcome = \"refused\"")).unwrap();
        assert_eq!((p.edge[0].cause.act_end(), p.edge[1].cause.act_end()), (ActEnd::Ok, ActEnd::Refused));
        assert!(failed("act = \"gh:merge\", outcome = \"ok\"").iter().any(|f| f.contains("cpt would have to choose")));
        // It has no answer: nothing to look at or keep.
        assert!(failed("act = \"gh:merge\", outcome = \"refused\", is = { status = \"x\" }").iter().any(|f| f.contains("has no answer")));
        // An outcome is a write's only.
        assert!(failed("person = true, outcome = \"refused\"").iter().any(|f| f.contains("outcome applies to an act")));
        assert!(Process::parse(&text("act = \"gh:merge\", outcome = \"maybe\"")).is_err());
    }

    #[test]
    fn a_state_lifts_its_dos_hold_only_on_a_sources_fact_with_plain_values() {
        let text = |lift: &str, from: &str| {
            format!(
                "schema = \"cpt.process/1\"\nname = \"m\"\nversion = 1\nstart = \"a\"\nfinal = [\"z\"]\nopen_on = {{ inbox = \"i\" }}\n\
                 [state.a]\nactions = [\"gh:merge\"]\ndo = \"gh:merge\"\n{lift}\n\
                 [fact.\"base.checks\"]\nfrom = \"{from}\"\n\
                 [[edge]]\nfrom = \"a\"\nto = \"z\"\ncause = {{ act = \"gh:merge\" }}\n"
            )
        };
        let failed = |lift: &str, from: &str| check(&text(lift, from), None).unwrap().failed;
        let good = "lift = { fact = \"base.checks\", is = { state = \"passed\" }, said = \"itself fails at\" }";
        assert!(failed(good, "source:gh").is_empty(), "{:?}", failed(good, "source:gh"));
        let p = Process::parse(&text(good, "source:gh")).unwrap();
        assert_eq!(p.state["a"].lift.as_ref().map(|l| l.said.as_str()), Some("itself fails at"));
        // Lifting widens: a person's or anyone's fact does not lift.
        for from in ["person", "any"] {
            assert!(failed(good, from).iter().any(|f| f.contains("not declared from a source")), "{from}");
        }
        assert!(failed(&good.replace("base.checks", "other"), "source:gh").iter().any(|f| f.contains("not declared from a source")));
        // Something to wait for, and words to know the hold by.
        assert!(failed(&good.replace("state = \"passed\"", ""), "source:gh").iter().any(|f| f.contains("at least one value")));
        assert!(failed(&good.replace("\"passed\"", "\"{matter.pr}\""), "source:gh").iter().any(|f| f.contains("at least one value")));
        assert!(failed(&good.replace("itself fails at", " "), "source:gh").iter().any(|f| f.contains("lift's said")));
        assert!(failed(&good.replace("itself fails at", &"x".repeat(101)), "source:gh").iter().any(|f| f.contains("lift's said")));
        // Only a hold its do put.
        let no_do = text(good, "source:gh").replace("do = \"gh:merge\"\n", "");
        assert!(check(&no_do, None).unwrap().failed.iter().any(|f| f.contains("it has no do")));
    }
}
