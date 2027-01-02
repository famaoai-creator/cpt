//! Judges' records from audit lines the host has read and verified. The host keeps the
//! records on disk and decides what a rule may do with them.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The audit `access` of a judgment line.
pub const ACCESS: &str = "judgment";

/// A judge's record against the person's later decisions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Stat {
    pub judged: u32,
    /// Judgments whose subject the person decided later.
    pub settled: u32,
    pub agreed: u32,
    /// It said yes; the person said no.
    pub false_ok: u32,
    /// It said no; the person said yes.
    pub false_no: u32,
    /// No answer.
    pub unanswered: u32,
}

impl Stat {
    pub fn agreement(&self) -> f64 {
        if self.settled == 0 {
            0.0
        } else {
            f64::from(self.agreed) / f64::from(self.settled)
        }
    }
}

/// The person's decision a line records, on which subject: true (yes) or false (no).
fn person_outcome(l: &Value) -> Option<(String, bool)> {
    let by = l["by"].as_str()?;
    if !cpt_core::actor::Actor::parse(by).speaks_for_operator() {
        return None;
    }
    let c = l["compartment"].as_str()?;
    match (l["access"].as_str()?, l["event"].as_str()?) {
        ("act", "executing") => Some((format!("{c}:{}", l["act"].as_str()?), true)),
        ("act", "withdrawn") => Some((format!("{c}:{}", l["act"].as_str()?), false)),
        ("send", "sending") => Some((format!("{c}:{}", l["envelope"].as_str()?), true)),
        ("send", "withdrawn") => Some((format!("{c}:{}", l["envelope"].as_str()?), false)),
        ("work", "verdict") => Some((format!("{c}:{}", l["work"].as_str()?), l["verdict"] == "accept")),
        _ => None,
    }
}

/// A judgment the person has settled: kept apart from the audit log, so a pruned log does
/// not take a judge's record with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settled {
    judge: String,
    compartment: String,
    decision: String,
    passed: bool,
    yes: bool,
    /// What judged it (the judgment's `engine`); `None`: recorded before cpt kept it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    engine: Option<String>,
}

/// What judges under one name in one compartment for one decision ([`scoped`]): the engine
/// of its latest judgment, and every engine that judged there. Kept beside the records, so
/// a pruned log does not forget that the engine changed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Engines {
    pub current: Option<String>,
    #[serde(default)]
    pub seen: BTreeSet<String>,
}

impl Engines {
    fn saw(&mut self, engine: &str) {
        self.current = Some(engine.to_owned());
        self.seen.insert(engine.to_owned());
    }

    /// Whether a judgment by `engine` counts in the record here: it is the engine that
    /// judges now. A judgment kept without its engine counts while no other engine than
    /// the one judging now has judged here (the record goes on over the change that began
    /// keeping engines, and over no other).
    pub fn counts(&self, engine: Option<&str>) -> bool {
        match (self.current.as_deref(), engine) {
            (None, _) => true,
            (Some(now), Some(e)) => now == e,
            (Some(now), None) => self.seen.iter().all(|e| e == now),
        }
    }
}

/// The name of a judge's record in one compartment, for one decision.
pub fn scoped(judge: &str, compartment: &str, decision: &str) -> String {
    format!("{judge}@{compartment}/{decision}")
}

/// The judge name of a rule's key: `judge:<id>` as written, a role as `role:<name>`.
pub fn judge_of_key(key: &str) -> String {
    if key.starts_with("judge:") {
        key.to_owned()
    } else {
        format!("role:{key}")
    }
}

/// The weakest of `records` (the fewest settled, then the lowest agreement, then the most
/// false OKs).
pub fn weakest(records: impl IntoIterator<Item = Stat>) -> Option<Stat> {
    records.into_iter().min_by(|a, b| {
        a.settled.cmp(&b.settled).then(a.agreement().partial_cmp(&b.agreement()).unwrap_or(std::cmp::Ordering::Equal)).then(b.false_ok.cmp(&a.false_ok))
    })
}

/// A judgment the person has not decided yet: (compartment, decision, passed, engine).
type Open = (String, String, bool, Option<String>);

/// Streaming state for [`tally`] so callers need not hold the entire audit log in memory.
/// It serializes, so a host may keep it with how far it has read and feed only the lines
/// after: the judgments are kept as counts, not one for each line.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Tally {
    open: BTreeMap<String, BTreeMap<String, Open>>,
    judged: Vec<Judged>,
}

/// How many judgments one judge made in one scope with one engine, answered or not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Judged {
    judge: String,
    scope: String,
    engine: Option<String>,
    answered: bool,
    count: u32,
}

impl Tally {
    /// Feed one audit event into the tally.
    pub fn feed(&mut self, l: &Value, settled: &mut BTreeMap<String, Settled>, engines: &mut BTreeMap<String, Engines>) {
        if l["access"] == ACCESS && l["event"] == "judged" {
            let (Some(judge), Some(subject)) = (l["judge"].as_str(), l["subject"].as_str()) else { return };
            let (c, d) = (l["compartment"].as_str().unwrap_or_default().to_owned(), l["decision"].as_str().unwrap_or_default().to_owned());
            let engine = l["engine"].as_str().map(str::to_owned);
            let scope = scoped(judge, &c, &d);
            if let Some(e) = &engine {
                engines.entry(scope.clone()).or_default().saw(e);
            }
            let answered = l["passed"].as_bool().is_some();
            match self.judged.iter_mut().find(|j| j.judge == judge && j.scope == scope && j.engine == engine && j.answered == answered) {
                Some(j) => j.count = j.count.saturating_add(1),
                None => self.judged.push(Judged { judge: judge.to_owned(), scope, engine: engine.clone(), answered, count: 1 }),
            }
            if let Some(p) = l["passed"].as_bool() {
                if !settled.contains_key(&format!("{judge}|{subject}")) {
                    self.open.entry(subject.to_owned()).or_default().insert(judge.to_owned(), (c, d, p, engine));
                }
            }
        } else if let Some((subject, yes)) = person_outcome(l) {
            for (judge, (compartment, decision, passed, engine)) in self.open.remove(&subject).unwrap_or_default() {
                settled.insert(format!("{judge}|{subject}"), Settled { judge, compartment, decision, passed, yes, engine });
            }
        }
    }

    /// Finalize the per-judge and scoped statistics.
    pub fn finish(&self, settled: &BTreeMap<String, Settled>, engines: &mut BTreeMap<String, Engines>) -> BTreeMap<String, Stat> {
        for x in settled.values() {
            if let Some(e) = &x.engine {
                let known = engines.entry(scoped(&x.judge, &x.compartment, &x.decision)).or_default();
                known.seen.insert(e.clone());
                // A scope the log no longer speaks of, kept before engines were: its last word.
                known.current.get_or_insert_with(|| e.clone());
            }
        }
        let counts = |scope: &str, engine: Option<&str>| engines.get(scope).is_none_or(|e| e.counts(engine));
        let mut out: BTreeMap<String, Stat> = BTreeMap::new();
        for Judged { judge, scope, engine, answered, count } in &self.judged {
            for k in [Some(judge), counts(scope, engine.as_deref()).then_some(scope)].into_iter().flatten() {
                let s = out.entry(k.clone()).or_default();
                s.judged = s.judged.saturating_add(*count);
                if !answered {
                    s.unanswered = s.unanswered.saturating_add(*count);
                }
            }
        }
        for x in settled.values() {
            let scope = scoped(&x.judge, &x.compartment, &x.decision);
            for k in [Some(&x.judge), counts(&scope, x.engine.as_deref()).then_some(&scope)].into_iter().flatten() {
                let s = out.entry(k.clone()).or_default();
                s.settled += 1;
                match (x.passed, x.yes) {
                    (true, true) | (false, false) => s.agreed += 1,
                    (true, false) => s.false_ok += 1,
                    (false, true) => s.false_no += 1,
                }
            }
        }
        out
    }
}

/// The records from the audit log `lines` and the judgments settled before (`settled`, by
/// `judge|subject`; new ones are added to it). A judge asked again about the same subject
/// counts once: its latest answer before the person decided. Each record comes twice: by
/// judge, and by judge in one compartment for one decision ([`scoped`]).
///
/// The scoped record is the one rules read, and it is the record of what judges there now
/// (`engines`, by scoped name; the log's judgments are added to it): when a role's model or
/// a judge's program changes, the judgments of the one before no longer count there, and
/// the record starts again. The record by judge alone counts every judgment.
pub fn tally(lines: &[Value], settled: &mut BTreeMap<String, Settled>, engines: &mut BTreeMap<String, Engines>) -> BTreeMap<String, Stat> {
    let mut state = Tally::default();
    for l in lines {
        state.feed(l, settled, engines);
    }
    state.finish(settled, engines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_judgment_is_settled_by_the_persons_later_decision_on_the_same_subject() {
        let j = |judge: &str, subject: &str, passed: Option<bool>| json!({ "access": ACCESS, "event": "judged", "judge": judge, "subject": subject, "passed": passed });
        let lines = vec![
            // Asked twice about the same write (two ticks): counts once.
            j("role:checker", "b:a-1", Some(true)),
            j("role:checker", "b:a-1", Some(true)),
            j("judge:risk", "b:a-1", Some(false)),
            json!({ "access": "act", "event": "executing", "compartment": "b", "act": "a-1", "by": "person:p" }),
            j("role:checker", "b:a-2", Some(true)),
            json!({ "access": "act", "event": "withdrawn", "compartment": "b", "act": "a-2", "by": "person:p" }),
            j("role:checker", "b:s-1", None),
            j("role:reviewer", "b:w3", Some(false)),
            json!({ "access": "work", "event": "verdict", "compartment": "b", "work": "w3", "verdict": "rework", "by": "person:p" }),
            json!({ "access": "send", "event": "sending", "compartment": "b", "envelope": "e-1", "by": "person:p" }),
            // A rule's decision settles nothing.
            j("role:checker", "b:a-3", Some(true)),
            json!({ "access": "act", "event": "executing", "compartment": "b", "act": "a-3", "by": "policy:r-1" }),
        ];
        let s = tally(&lines, &mut BTreeMap::new(), &mut BTreeMap::new());
        let checker = s["role:checker"];
        assert_eq!((checker.judged, checker.settled, checker.agreed, checker.false_ok, checker.unanswered), (5, 2, 1, 1, 1));
        assert_eq!((s["judge:risk"].settled, s["judge:risk"].false_no), (1, 1));
        assert_eq!((s["role:reviewer"].agreed, s["role:reviewer"].settled), (1, 1));
    }

    #[test]
    fn a_record_earned_by_one_model_does_not_count_for_another() {
        let j = |subject: &str, engine: Option<&str>| json!({ "access": ACCESS, "event": "judged", "judge": "role:checker", "compartment": "b", "decision": "act", "subject": subject, "passed": true, "engine": engine });
        let yes = |act: &str| json!({ "access": "act", "event": "executing", "compartment": "b", "act": act, "by": "person:p" });
        let scope = scoped("role:checker", "b", "act");
        let run = |lines: &[Value], settled: &mut BTreeMap<String, Settled>, engines: &mut BTreeMap<String, Engines>| {
            let s = tally(lines, settled, engines);
            (s.get(&scope).map_or(0, |x| x.settled), s["role:checker"].settled)
        };
        // Kept before cpt kept engines, then the same role with its engine: one record.
        let mut lines = vec![j("b:a-1", None), yes("a-1"), j("b:a-2", Some("claude/opus")), yes("a-2")];
        let (mut settled, mut engines) = (BTreeMap::new(), BTreeMap::new());
        assert_eq!(run(&lines, &mut settled, &mut engines), (2, 2));
        // Another model judges: here its record starts again, at its first judgment.
        lines.push(j("b:a-3", Some("claude/haiku")));
        assert_eq!(run(&lines, &mut settled, &mut engines), (0, 2));
        assert_eq!(engines[&scope].current.as_deref(), Some("claude/haiku"));
        lines.push(yes("a-3"));
        assert_eq!(run(&lines, &mut settled, &mut engines), (1, 3), "the record by judge alone counts every judgment");
        // The log is pruned: what was kept still says which engine earned what.
        assert_eq!(run(&[], &mut settled, &mut engines), (1, 3));
        // The first model again: what it earned before counts again, the undated one does not.
        assert_eq!(run(&[j("b:a-4", Some("claude/opus"))], &mut settled, &mut engines), (1, 3));
        // No engine kept for a scope: every judgment there counts, as before.
        assert!(Engines::default().counts(Some("x")) && Engines::default().counts(None));
    }

    #[test]
    fn the_weakest_record_has_the_fewest_settled_then_the_lowest_agreement_then_the_most_false_oks() {
        let s = |settled, agreed, false_ok| Stat { settled, agreed, false_ok, ..Stat::default() };
        assert_eq!(weakest([s(5, 5, 0), s(2, 2, 0), s(9, 1, 0)]), Some(s(2, 2, 0)));
        assert_eq!(weakest([s(4, 4, 0), s(4, 2, 0)]), Some(s(4, 2, 0)));
        assert_eq!(weakest([s(4, 2, 0), s(4, 2, 2)]), Some(s(4, 2, 2)));
        assert_eq!(weakest([]), None);
        assert_eq!((judge_of_key("judge:risk"), judge_of_key("checker")), ("judge:risk".into(), "role:checker".into()));
        assert_eq!(scoped("role:c", "b", "act"), "role:c@b/act");
    }
}
