//! Feedback: what the person made of a judgment, and what that suggests
//! changing in the policy. Two sources, kept apart:
//!
//! - the person, who can mark a fact `useful`, `too_early`, `too_late`,
//!   `unneeded` or `acted` (`cpt-notify feedback`);
//! - observation, which derives `resolved` (the fact is no longer a
//!   candidate: the queue item was answered, the deadline settled, the loop
//!   recovered) and `no_response` (still open, a week after the decision,
//!   with no word from the person) from the state (`cpt-notify observe`).
//!
//! Observation is not proof the person acted, and silence is neither
//! approval nor refusal: neither observed reaction ever proposes a policy
//! change. Proposals come only from the person's own corrections, at least
//! [`PROPOSAL_THRESHOLD`] facts of one kind saying the same thing, and they
//! are proposals only — the policy file changes when the person edits it
//! and runs `cpt ext accept`, never from here.

use crate::candidate::{Decision, Kind, Verdict};
use crate::policy::Policy;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Facts of one kind that must carry the same correction before a policy
/// change is proposed. One correction is a flag, not a pattern.
pub const PROPOSAL_THRESHOLD: usize = 3;
/// How long a notified fact may stay open with no word from the person
/// before observation records `no_response`.
pub const NO_RESPONSE_AFTER: i64 = 7 * 86_400;
/// Possible misses listed in a report.
const MAX_MISSES_SHOWN: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reaction {
    Useful,
    TooEarly,
    TooLate,
    Unneeded,
    /// The person says they acted on it.
    Acted,
    /// Observed: no longer a candidate. Not proof the person acted.
    Resolved,
    /// Observed: still open, no word from the person. A weak signal only.
    NoResponse,
}

impl Reaction {
    pub const ALL: [Reaction; 7] =
        [Reaction::Useful, Reaction::TooEarly, Reaction::TooLate, Reaction::Unneeded, Reaction::Acted, Reaction::Resolved, Reaction::NoResponse];
    /// What the person may record by hand; the rest is observation's.
    pub const PERSON: [Reaction; 5] = [Reaction::Useful, Reaction::TooEarly, Reaction::TooLate, Reaction::Unneeded, Reaction::Acted];

    pub fn as_str(self) -> &'static str {
        match self {
            Reaction::Useful => "useful",
            Reaction::TooEarly => "too_early",
            Reaction::TooLate => "too_late",
            Reaction::Unneeded => "unneeded",
            Reaction::Acted => "acted",
            Reaction::Resolved => "resolved",
            Reaction::NoResponse => "no_response",
        }
    }

    pub fn parse(text: &str) -> Option<Reaction> {
        Reaction::PERSON.into_iter().find(|r| r.as_str() == text.replace('-', "_"))
    }

    /// A rating of the judgment itself, for the useful rate and proposals.
    fn is_rating(self) -> bool {
        matches!(self, Reaction::Useful | Reaction::TooEarly | Reaction::TooLate | Reaction::Unneeded)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Person,
    Observed,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Person => "person",
            Source::Observed => "observed",
        }
    }
}

/// One reaction to one judged fact, as recorded in the ledger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Feedback {
    pub schema: String,
    pub id: String,
    pub compartment: String,
    pub kind: Kind,
    pub candidate_id: String,
    pub fact_key: String,
    /// The verdict being reacted to (`ledger::decision_for`).
    pub decision_verdict: Verdict,
    pub reaction: Reaction,
    pub source: Source,
    pub at_unix: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Feedback {
    /// The person's reaction to the fact `decision` judged. The id carries
    /// the time, so a later correction is a new record and the newest one
    /// is the person's current word.
    pub fn from_person(decision: &Decision, reaction: Reaction, note: Option<String>, now: i64) -> Feedback {
        Feedback::new(decision, reaction, Source::Person, note, now, &now.to_string())
    }

    fn observed(decision: &Decision, reaction: Reaction, now: i64) -> Feedback {
        // One observed record per fact and reaction, however often
        // observation runs: the id has no time in it.
        Feedback::new(decision, reaction, Source::Observed, None, now, "observed")
    }

    fn new(decision: &Decision, reaction: Reaction, source: Source, note: Option<String>, now: i64, salt: &str) -> Feedback {
        let id = format!("fb-{}", &cpt_client::sha256_hex(format!("{}\n{}\n{}\n{salt}", decision.fact_key, reaction.as_str(), source.as_str()))[..16]);
        Feedback {
            schema: crate::FEEDBACK_SCHEMA.to_owned(),
            id,
            compartment: decision.compartment.clone(),
            kind: decision.kind,
            candidate_id: decision.candidate_id.clone(),
            fact_key: decision.fact_key.clone(),
            decision_verdict: decision.verdict,
            reaction,
            source,
            at_unix: now,
            note,
        }
    }
}

/// Per fact the person was told of (or would be, in shadow): since when, and
/// the newest decision that told it. A notification outweighs a digest place,
/// and a silent decision tells nothing: the ticks after a notification record
/// `already_notified`, and an item waiting for its digest is batched again on
/// every tick.
fn told_per_fact(decisions: &[Decision]) -> BTreeMap<&str, (i64, &Decision)> {
    let mut out: BTreeMap<&str, (i64, &Decision)> = BTreeMap::new();
    for d in decisions.iter().filter(|d| d.verdict != Verdict::Silent) {
        let (since, newest) = out.entry(&d.fact_key).or_insert((d.decided_at_unix, d));
        if d.verdict == newest.verdict {
            *since = (*since).min(d.decided_at_unix);
            if d.decided_at_unix >= newest.decided_at_unix {
                *newest = d;
            }
        } else if d.verdict == Verdict::Notify {
            (*since, *newest) = (d.decided_at_unix, d);
        }
    }
    out
}

/// Derive the observed reactions that are not recorded yet, for one
/// compartment. Only facts the judgment told (or would tell) the person
/// about — `notify` or `batch` — are observed; a silent fact resolving is
/// the ordinary course, not feedback. A live decision counts once its
/// delivery is in `delivered`: nobody can answer what never reached them.
/// `current_facts` must be every candidate there is: a fact missing from it
/// is taken for resolved.
pub fn observe(decisions: &[Decision], recorded: &[Feedback], current_facts: &BTreeSet<String>, delivered: &BTreeSet<String>, now: i64) -> Vec<Feedback> {
    let decisions: Vec<Decision> = decisions.iter().filter(|d| d.delivery_id.as_ref().is_none_or(|id| delivered.contains(id))).cloned().collect();
    let have: BTreeSet<(&str, Reaction, Source)> = recorded.iter().map(|f| (f.fact_key.as_str(), f.reaction, f.source)).collect();
    let person_spoke: BTreeSet<&str> = recorded.iter().filter(|f| f.source == Source::Person).map(|f| f.fact_key.as_str()).collect();
    let mut out = Vec::new();
    for (fact_key, (since, decision)) in told_per_fact(&decisions) {
        if !current_facts.contains(fact_key) {
            if !have.contains(&(fact_key, Reaction::Resolved, Source::Observed)) {
                out.push(Feedback::observed(decision, Reaction::Resolved, now));
            }
        } else if now - since >= NO_RESPONSE_AFTER && !person_spoke.contains(fact_key) && !have.contains(&(fact_key, Reaction::NoResponse, Source::Observed)) {
            out.push(Feedback::observed(decision, Reaction::NoResponse, now));
        }
    }
    out
}

/// The person's current word per fact: their newest rating, if any.
fn latest_ratings(feedback: &[Feedback]) -> BTreeMap<&str, &Feedback> {
    let mut out: BTreeMap<&str, &Feedback> = BTreeMap::new();
    for f in feedback.iter().filter(|f| f.source == Source::Person && f.reaction.is_rating()) {
        let newer = out.get(f.fact_key.as_str()).is_none_or(|old| f.at_unix >= old.at_unix);
        if newer {
            out.insert(&f.fact_key, f);
        }
    }
    out
}

fn counts_by<T: Ord>(items: impl Iterator<Item = T>) -> BTreeMap<T, usize> {
    let mut out = BTreeMap::new();
    for item in items {
        *out.entry(item).or_insert(0) += 1;
    }
    out
}

struct Proposal {
    setting: String,
    current: Value,
    proposed: Value,
    toml: String,
    kind: Kind,
    reaction: Reaction,
    facts: usize,
    rationale: String,
}

impl Proposal {
    fn to_json(&self) -> Value {
        json!({
            "setting": self.setting,
            "current": self.current,
            "proposed": self.proposed,
            "toml": self.toml,
            "basis": { "kind": self.kind.as_str(), "reaction": self.reaction.as_str(), "facts": self.facts },
            "rationale": self.rationale,
        })
    }
}

fn rule_proposal(policy: &Policy, kind: Kind, verdict: &str, reaction: Reaction, count: usize, rationale: String) -> Option<Value> {
    if policy.kind_verdicts.get(kind.as_str()).map(String::as_str) == Some(verdict) {
        return None;
    }
    Some(
        Proposal {
            setting: format!("rule.{}", kind.as_str()),
            current: json!(policy.kind_verdicts.get(kind.as_str())),
            proposed: json!(verdict),
            toml: format!("[[rule]]\nkind = \"{}\"\nverdict = \"{verdict}\"", kind.as_str()),
            kind,
            reaction,
            facts: count,
            rationale,
        }
        .to_json(),
    )
}

/// Policy changes the person's corrections suggest. Deterministic, from the
/// newest rating per fact; observed reactions — `no_response` above all —
/// never count here. The result is a proposal: nothing is applied.
pub fn proposals(feedback: &[Feedback], policy: &Policy) -> Vec<Value> {
    let ratings = latest_ratings(feedback);
    let by = counts_by(ratings.values().map(|f| (f.kind.as_str(), f.reaction)));
    let n = |kind: Kind, reaction: Reaction| by.get(&(kind.as_str(), reaction)).copied().unwrap_or(0);
    let mut out = Vec::new();
    for kind in Kind::ALL {
        let (useful, unneeded, early, late) = (n(kind, Reaction::Useful), n(kind, Reaction::Unneeded), n(kind, Reaction::TooEarly), n(kind, Reaction::TooLate));
        if unneeded >= PROPOSAL_THRESHOLD && unneeded > useful {
            // One step quieter than the kind's current base verdict.
            let quieter = match policy.kind_verdicts.get(kind.as_str()).map(String::as_str) {
                Some("silent") => None,
                Some("batch") => Some("silent"),
                _ => Some("batch"),
            };
            if let Some(verdict) = quieter.and_then(|v| {
                rule_proposal(
                    policy,
                    kind,
                    v,
                    Reaction::Unneeded,
                    unneeded,
                    format!("{unneeded} {} facts were marked unneeded, against {useful} useful", kind.as_str()),
                )
            }) {
                out.push(verdict);
            }
        }
        if late >= PROPOSAL_THRESHOLD {
            let why = format!("{late} {} facts were marked too late", kind.as_str());
            match kind {
                Kind::Deadline if policy.deadline_notify_within_hours < 720 => {
                    let proposed = (policy.deadline_notify_within_hours * 2).clamp(24, 720);
                    out.push(
                        Proposal {
                            setting: "deadline.notify_within_hours".to_owned(),
                            current: json!(policy.deadline_notify_within_hours),
                            proposed: json!(proposed),
                            toml: format!("[deadline]\nnotify_within_hours = {proposed}"),
                            kind,
                            reaction: Reaction::TooLate,
                            facts: late,
                            rationale: why,
                        }
                        .to_json(),
                    );
                }
                Kind::QueueDecision if policy.queue_notify_after_hours > 1 => {
                    let proposed = (policy.queue_notify_after_hours / 2).max(1);
                    out.push(
                        Proposal {
                            setting: "queue_notify_after_hours".to_owned(),
                            current: json!(policy.queue_notify_after_hours),
                            proposed: json!(proposed),
                            toml: format!("queue_notify_after_hours = {proposed}"),
                            kind,
                            reaction: Reaction::TooLate,
                            facts: late,
                            rationale: why,
                        }
                        .to_json(),
                    );
                }
                Kind::LoopStalled => {
                    if let Some(p) = rule_proposal(policy, kind, "notify", Reaction::TooLate, late, why) {
                        out.push(p);
                    }
                }
                _ => {}
            }
        }
        if early >= PROPOSAL_THRESHOLD {
            let why = format!("{early} {} facts were marked too early", kind.as_str());
            match kind {
                Kind::Deadline if policy.deadline_notify_within_hours > 1 => {
                    let proposed = (policy.deadline_notify_within_hours / 2).max(1);
                    out.push(
                        Proposal {
                            setting: "deadline.notify_within_hours".to_owned(),
                            current: json!(policy.deadline_notify_within_hours),
                            proposed: json!(proposed),
                            toml: format!("[deadline]\nnotify_within_hours = {proposed}"),
                            kind,
                            reaction: Reaction::TooEarly,
                            facts: early,
                            rationale: why,
                        }
                        .to_json(),
                    );
                }
                Kind::QueueDecision if policy.queue_notify_after_hours < 720 => {
                    let proposed = (policy.queue_notify_after_hours * 2).clamp(24, 720);
                    out.push(
                        Proposal {
                            setting: "queue_notify_after_hours".to_owned(),
                            current: json!(policy.queue_notify_after_hours),
                            proposed: json!(proposed),
                            toml: format!("queue_notify_after_hours = {proposed}"),
                            kind,
                            reaction: Reaction::TooEarly,
                            facts: early,
                            rationale: why,
                        }
                        .to_json(),
                    );
                }
                Kind::LoopStalled => {
                    if let Some(p) = rule_proposal(policy, kind, "batch", Reaction::TooEarly, early, why) {
                        out.push(p);
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// The report body (`cpt.notify-report/1` without the envelope fields the
/// CLI adds): how the judgments landed, what the person said, what staying
/// silent may have missed, and the policy changes proposed.
pub fn summarize(decisions: &[Decision], feedback: &[Feedback], policy: &Policy) -> Value {
    let ratings = latest_ratings(feedback);
    let rated = ratings.len();
    let useful = ratings.values().filter(|f| f.reaction == Reaction::Useful).count();
    let by_reaction = counts_by(feedback.iter().map(|f| f.reaction.as_str()));
    let by_kind: BTreeMap<&str, Value> = Kind::ALL
        .into_iter()
        .map(|kind| {
            let of_kind: Vec<&&Feedback> = ratings.values().filter(|f| f.kind == kind).collect();
            let kind_useful = of_kind.iter().filter(|f| f.reaction == Reaction::Useful).count();
            (
                kind.as_str(),
                json!({
                    "decisions": decisions.iter().filter(|d| d.kind == kind).count(),
                    "rated_facts": of_kind.len(),
                    "useful": kind_useful,
                    "useful_rate": (!of_kind.is_empty()).then_some(kind_useful as f64 / of_kind.len() as f64),
                    "reactions": counts_by(feedback.iter().filter(|f| f.kind == kind).map(|f| f.reaction.as_str())),
                }),
            )
        })
        .collect();

    // Silent review: what staying silent (or batching) may have missed — a
    // fact judged silent/batch before any notification and later urgent, and
    // facts the person called too late that were kept quiet at first.
    let mut chronological: Vec<&Decision> = decisions.iter().collect();
    chronological.sort_by_key(|d| d.decided_at_unix);
    let mut quiet_first: BTreeSet<&str> = BTreeSet::new();
    let mut notified: BTreeSet<&str> = BTreeSet::new();
    let mut misses: Vec<Value> = Vec::new();
    let mut missed_facts: BTreeSet<&str> = BTreeSet::new();
    for d in &chronological {
        if d.verdict != Verdict::Notify {
            if !notified.contains(d.fact_key.as_str()) {
                quiet_first.insert(&d.fact_key);
            }
            continue;
        }
        notified.insert(&d.fact_key);
        if d.urgent && quiet_first.contains(d.fact_key.as_str()) && missed_facts.insert(&d.fact_key) {
            misses.push(json!({ "fact_key": d.fact_key, "compartment": d.compartment, "kind": d.kind.as_str(), "then": "urgent" }));
        }
    }
    for f in
        ratings.values().filter(|f| f.reaction == Reaction::TooLate && (f.decision_verdict != Verdict::Notify || quiet_first.contains(f.fact_key.as_str())))
    {
        if missed_facts.insert(&f.fact_key) {
            misses.push(json!({ "fact_key": f.fact_key, "compartment": f.compartment, "kind": f.kind.as_str(), "then": "too_late" }));
        }
    }
    let silent = decisions.iter().filter(|d| d.verdict == Verdict::Silent);
    json!({
        "decisions": {
            "total": decisions.len(),
            "by_verdict": counts_by(decisions.iter().map(|d| d.verdict.as_str())),
            "by_kind": counts_by(decisions.iter().map(|d| d.kind.as_str())),
        },
        "feedback": {
            "total": feedback.len(),
            "by_reaction": by_reaction,
            "by_source": counts_by(feedback.iter().map(|f| f.source.as_str())),
            "rated_facts": rated,
            "useful_rate": (rated > 0).then_some(useful as f64 / rated as f64),
            "by_kind": by_kind,
        },
        "silent_review": {
            "silent_decisions": silent.clone().count(),
            "by_reason_code": counts_by(silent.map(|d| d.reason_code.as_str())),
            "possible_misses": misses.iter().take(MAX_MISSES_SHOWN).cloned().collect::<Vec<_>>(),
            "possible_miss_facts": missed_facts.len(),
        },
        "proposals": proposals(feedback, policy),
        "apply": "proposals are not applied: edit <config>/ext/notify.toml yourself, then run cpt ext accept",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decision(fact_key: &str, kind: Kind, verdict: Verdict, at: i64) -> Decision {
        Decision {
            schema: crate::DECISION_SCHEMA.to_owned(),
            candidate_id: format!("nc-{fact_key}"),
            compartment: "acme".to_owned(),
            kind,
            fact_key: fact_key.to_owned(),
            verdict,
            reason_code: "new_fact".to_owned(),
            reason: "because".to_owned(),
            decided_at_unix: at,
            policy_ref: "notify.toml".to_owned(),
            next_review_at_unix: None,
            urgent: false,
            shadow: true,
            delivery_id: None,
        }
    }

    fn rated(kind: Kind, reaction: Reaction, facts: usize) -> Vec<Feedback> {
        (0..facts).map(|i| Feedback::from_person(&decision(&format!("f{i}"), kind, Verdict::Notify, 100), reaction, None, 200 + i as i64)).collect()
    }

    #[test]
    fn observation_derives_resolved_and_no_response_once() {
        let decisions = vec![
            decision("gone", Kind::QueueDecision, Verdict::Notify, 100),
            decision("open", Kind::QueueDecision, Verdict::Notify, 100),
            decision("quiet", Kind::QueueDecision, Verdict::Silent, 100),
            decision("fresh", Kind::Deadline, Verdict::Batch, 100 + NO_RESPONSE_AFTER),
        ];
        let current: BTreeSet<String> = ["open", "fresh"].into_iter().map(str::to_owned).collect();
        let now = 100 + NO_RESPONSE_AFTER;
        let none = BTreeSet::new();
        let first = observe(&decisions, &[], &current, &none, now);
        let got: Vec<(&str, Reaction)> = first.iter().map(|f| (f.fact_key.as_str(), f.reaction)).collect();
        assert_eq!(got, [("gone", Reaction::Resolved), ("open", Reaction::NoResponse)], "silent and fresh facts are not observed");
        assert!(observe(&decisions, &first, &current, &none, now + 86_400).is_empty(), "observation does not repeat itself");
        // The person's word on a fact ends no_response observation for it.
        let spoken = vec![Feedback::from_person(&decisions[1], Reaction::Useful, None, now)];
        assert!(observe(&decisions[1..2], &spoken, &current, &none, now + 86_400).is_empty());
    }

    #[test]
    fn the_ticks_after_a_notification_do_not_hide_it_from_observation() {
        let none = BTreeSet::new();
        // Notified once, then `already_notified` on every tick; batched on every tick.
        let mut decisions = vec![decision("told", Kind::QueueDecision, Verdict::Notify, 100)];
        for day in 0..=7 {
            decisions.push(decision("told", Kind::QueueDecision, Verdict::Silent, 200 + day * 86_400));
            decisions.push(decision("listed", Kind::Deadline, Verdict::Batch, 100 + day * 86_400));
        }
        let now = 100 + NO_RESPONSE_AFTER;
        let open: BTreeSet<String> = ["told", "listed"].into_iter().map(str::to_owned).collect();
        let got = observe(&decisions, &[], &open, &none, now);
        assert_eq!(
            got.iter().map(|f| (f.fact_key.as_str(), f.reaction)).collect::<Vec<_>>(),
            [("listed", Reaction::NoResponse), ("told", Reaction::NoResponse)]
        );
        assert_eq!(got[1].decision_verdict, Verdict::Notify);
        assert!(observe(&decisions, &[], &none, &none, now).iter().all(|f| f.reaction == Reaction::Resolved));
    }

    #[test]
    fn a_live_decision_is_observed_only_once_it_was_delivered() {
        let mut d = decision("f", Kind::QueueDecision, Verdict::Notify, 100);
        d.delivery_id = Some("n1".into());
        let (open, now) = (BTreeSet::from(["f".to_owned()]), 100 + NO_RESPONSE_AFTER);
        assert!(observe(std::slice::from_ref(&d), &[], &open, &BTreeSet::new(), now).is_empty());
        assert_eq!(observe(std::slice::from_ref(&d), &[], &open, &BTreeSet::from(["n1".to_owned()]), now).len(), 1);
    }

    #[test]
    fn a_fact_notified_before_it_went_quiet_is_not_a_miss() {
        let mut urgent = decision("f", Kind::Deadline, Verdict::Notify, 500);
        urgent.urgent = true;
        let told_first = [decision("f", Kind::Deadline, Verdict::Notify, 100), decision("f", Kind::Deadline, Verdict::Silent, 200), urgent];
        assert_eq!(summarize(&told_first, &[], &Policy::default())["silent_review"]["possible_miss_facts"], 0);
        // Kept quiet, then notified, and the person says that was too late.
        let quiet_first = [decision("g", Kind::Deadline, Verdict::Batch, 100), decision("g", Kind::Deadline, Verdict::Notify, 200)];
        let late = [Feedback::from_person(&quiet_first[1], Reaction::TooLate, None, 300)];
        assert_eq!(summarize(&quiet_first, &late, &Policy::default())["silent_review"]["possible_misses"][0]["then"], "too_late");
    }

    #[test]
    fn silence_alone_never_proposes_a_policy_change() {
        let mut feedback = Vec::new();
        for i in 0..10 {
            let d = decision(&format!("f{i}"), Kind::Deadline, Verdict::Notify, 100);
            feedback.push(Feedback::observed(&d, Reaction::NoResponse, 200));
            feedback.push(Feedback::observed(&d, Reaction::Resolved, 300));
        }
        assert!(proposals(&feedback, &Policy::default()).is_empty());
    }

    #[test]
    fn proposals_need_a_pattern_of_the_persons_corrections() {
        assert!(proposals(&rated(Kind::LoopStalled, Reaction::Unneeded, 2), &Policy::default()).is_empty(), "two is a flag, not a pattern");
        let got = proposals(&rated(Kind::LoopStalled, Reaction::Unneeded, 3), &Policy::default());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["setting"], "rule.loop_stalled");
        assert_eq!(got[0]["proposed"], "batch");
        // Useful outweighing unneeded proposes nothing.
        let mut mixed = rated(Kind::LoopStalled, Reaction::Unneeded, 3);
        mixed.extend((0..4).map(|i| Feedback::from_person(&decision(&format!("u{i}"), Kind::LoopStalled, Verdict::Notify, 100), Reaction::Useful, None, 300)));
        assert!(proposals(&mixed, &Policy::default()).is_empty());
        // Timing corrections move the timing setting, one step.
        let late = proposals(&rated(Kind::Deadline, Reaction::TooLate, 3), &Policy::default());
        assert_eq!(
            (late[0]["setting"].as_str(), late[0]["current"].as_u64(), late[0]["proposed"].as_u64()),
            (Some("deadline.notify_within_hours"), Some(24), Some(48))
        );
        let early = proposals(&rated(Kind::QueueDecision, Reaction::TooEarly, 3), &Policy::default());
        assert_eq!(early[0]["proposed"], 48);
        // A newer rating replaces the person's older word on the same fact.
        let mut changed = rated(Kind::LoopStalled, Reaction::Unneeded, 3);
        changed.push(Feedback::from_person(&decision("f0", Kind::LoopStalled, Verdict::Notify, 100), Reaction::Useful, None, 999));
        assert!(proposals(&changed, &Policy::default()).is_empty());
    }

    #[test]
    fn the_report_counts_usefulness_and_possible_misses() {
        let mut urgent = decision("late", Kind::Deadline, Verdict::Notify, 500);
        urgent.urgent = true;
        let decisions = vec![decision("late", Kind::Deadline, Verdict::Silent, 100), urgent, decision("ok", Kind::QueueDecision, Verdict::Notify, 100)];
        let feedback =
            vec![Feedback::from_person(&decisions[2], Reaction::Useful, None, 200), Feedback::from_person(&decisions[0], Reaction::TooLate, None, 600)];
        let report = summarize(&decisions, &feedback, &Policy::default());
        assert_eq!(report["feedback"]["rated_facts"], 2);
        assert_eq!(report["feedback"]["useful_rate"], 0.5);
        assert_eq!(report["silent_review"]["possible_miss_facts"], 1);
        assert_eq!(report["silent_review"]["possible_misses"][0]["fact_key"], "late");
        assert!(report["proposals"].as_array().unwrap().is_empty());
    }
}
