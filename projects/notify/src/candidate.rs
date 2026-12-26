//! Candidates: the events that might be worth telling the person about,
//! generated from the current state cpt reports (`cpt queue`, `cpt agenda`,
//! `cpt loop`). State, not the audit log, decides what is a candidate: a
//! reason that has already been resolved produces no candidate at all.

use crate::policy::Policy;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    QueueDecision,
    Deadline,
    LoopStalled,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::QueueDecision, Kind::Deadline, Kind::LoopStalled];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::QueueDecision => "queue_decision",
            Kind::Deadline => "deadline",
            Kind::LoopStalled => "loop_stalled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Notify,
    Batch,
    Silent,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Notify => "notify",
            Verdict::Batch => "batch",
            Verdict::Silent => "silent",
        }
    }
}

/// One event that might be worth a notification. `fact` is a one-line
/// summary built from operator-visible metadata only (titles the person
/// already sees in the queue and agenda), never compartment contents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub schema: String,
    pub id: String,
    pub compartment: String,
    pub kind: Kind,
    pub subject_ref: String,
    pub fact: String,
    /// Identity of the fact for deduplication: the same fact is not
    /// notified twice unless the renotify conditions are met. A changed
    /// date or a new stall episode is a new fact.
    pub fact_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_unix: Option<i64>,
    /// When the underlying thing started waiting (queue creation, stall).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_unix: Option<i64>,
    pub evidence_ref: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub schema: String,
    pub candidate_id: String,
    pub compartment: String,
    pub kind: Kind,
    pub fact_key: String,
    pub verdict: Verdict,
    pub reason_code: String,
    pub reason: String,
    pub decided_at_unix: i64,
    pub policy_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_review_at_unix: Option<i64>,
    /// Shadow mode: the decision is recorded, nothing is sent.
    pub shadow: bool,
}

/// The state cpt reported, as JSON items from the stable commands.
#[derive(Debug, Default)]
pub struct Sources<'a> {
    /// `cpt queue list` items (`cpt.queue/1`).
    pub queue: &'a [Value],
    /// `cpt agenda list` items (`cpt.agenda/1`), all compartments.
    pub agenda: &'a [Value],
    /// `cpt loop list` items (`cpt.loops/1`).
    pub loops: &'a [Value],
}

const MAX_CANDIDATES: usize = 200;

fn clip(text: &str, max: usize) -> String {
    cpt_client::clip(text, max)
}

struct NewCandidate {
    compartment: String,
    kind: Kind,
    subject_ref: String,
    fact: String,
    fact_key: String,
    deadline_unix: Option<i64>,
    since_unix: Option<i64>,
    evidence_ref: String,
}

fn candidate(new: NewCandidate) -> Candidate {
    let id = format!("nc-{}", &cpt_client::sha256_hex(new.fact_key.as_bytes())[..16]);
    Candidate {
        schema: crate::CANDIDATE_SCHEMA.to_owned(),
        id,
        compartment: new.compartment,
        kind: new.kind,
        subject_ref: new.subject_ref,
        fact: clip(&new.fact, 200),
        fact_key: new.fact_key,
        deadline_unix: new.deadline_unix,
        since_unix: new.since_unix,
        evidence_ref: new.evidence_ref,
    }
}

/// Generate candidates from current state. `compartments` limits the set
/// (empty: every compartment the sources mention). Deadlines farther out
/// than the policy's batch window are not candidates yet; they become
/// candidates when they enter the window.
pub fn generate(sources: &Sources, compartments: &[String], policy: &Policy, now_unix: i64) -> Vec<Candidate> {
    let wanted = |c: &str| compartments.is_empty() || compartments.iter().any(|x| x == c);
    let mut out = Vec::new();

    for item in sources.queue {
        let (Some(id), Some(compartment)) = (item["id"].as_str(), item["compartment"].as_str()) else { continue };
        if !wanted(compartment) || item["state"].as_str() != Some("open") {
            continue;
        }
        let title = item["title"].as_str().unwrap_or("");
        let decision = item["decision"].as_str().unwrap_or("");
        out.push(candidate(NewCandidate {
            compartment: compartment.to_owned(),
            kind: Kind::QueueDecision,
            subject_ref: id.to_owned(),
            fact: format!("decision waiting ({decision}): {title}"),
            fact_key: format!("queue:{compartment}:{id}"),
            deadline_unix: None,
            since_unix: item["created"].as_i64(),
            evidence_ref: format!("queue:{id}"),
        }));
    }

    let horizon = now_unix + policy.deadline_batch_within_days as i64 * 86_400;
    for item in sources.agenda {
        let (Some(id), Some(compartment), Some(start)) = (item["id"].as_str(), item["compartment"].as_str(), item["start_unix"].as_i64()) else { continue };
        if !wanted(compartment) || item["state"].as_str() != Some("open") || start > horizon {
            continue;
        }
        let title = item["title"].as_str().unwrap_or("");
        let kind = item["kind"].as_str().unwrap_or("due");
        let overdue = item["overdue"].as_bool() == Some(true);
        out.push(candidate(NewCandidate {
            compartment: compartment.to_owned(),
            kind: Kind::Deadline,
            subject_ref: id.to_owned(),
            fact: format!("{}{kind}: {title}", if overdue { "overdue " } else { "" }),
            // A moved date is a new fact; the same date is the same fact.
            fact_key: format!("agenda:{compartment}:{id}:{start}"),
            deadline_unix: Some(start),
            since_unix: None,
            evidence_ref: format!("agenda:{id}"),
        }));
    }

    for item in sources.loops {
        let (Some(name), Some(compartment)) = (item["name"].as_str(), item["compartment"].as_str()) else { continue };
        let Some(stalled) = item["stalled"].as_str() else { continue };
        if !wanted(compartment) {
            continue;
        }
        // One stall episode is one fact: key it by the last run boundary.
        let episode = item["record"]["finished_at"].as_i64().or_else(|| item["record"]["started_at"].as_i64()).unwrap_or(0);
        out.push(candidate(NewCandidate {
            compartment: compartment.to_owned(),
            kind: Kind::LoopStalled,
            subject_ref: name.to_owned(),
            fact: format!("loop stalled: {name} ({stalled})"),
            fact_key: format!("loop:{compartment}:{name}:stalled:{episode}"),
            deadline_unix: None,
            since_unix: item["record"]["finished_at"].as_i64(),
            evidence_ref: format!("loop:{name}"),
        }));
    }

    out.sort_by(|a, b| a.compartment.cmp(&b.compartment).then(a.fact_key.cmp(&b.fact_key)));
    out.dedup_by(|a, b| a.fact_key == b.fact_key);
    out.truncate(MAX_CANDIDATES);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn candidates_come_from_open_state_only() {
        let queue = vec![
            json!({ "id": "q1", "compartment": "acme", "kind": "work", "decision": "review", "subject": "w1", "title": "Accept w1?", "created": 100, "from": "agent", "state": "open" }),
            json!({ "id": "q2", "compartment": "acme", "kind": "work", "decision": "review", "subject": "w2", "title": "Done", "created": 100, "from": "agent", "state": "answered" }),
        ];
        let agenda = vec![
            json!({ "id": "a1", "compartment": "acme", "kind": "due", "title": "File taxes", "start_unix": 1_000_000, "state": "open", "overdue": false }),
            json!({ "id": "a2", "compartment": "acme", "kind": "due", "title": "Far away", "start_unix": 9_999_999_999i64, "state": "open", "overdue": false }),
        ];
        let loops = vec![json!({ "name": "digest", "compartment": "acme", "stalled": "no run for 3 days", "record": { "finished_at": 500 } })];
        let now = 900_000;
        let got = generate(&Sources { queue: &queue, agenda: &agenda, loops: &loops }, &[], &Policy::default(), now);
        assert_eq!(got.len(), 3);
        assert!(got.iter().any(|c| c.kind == Kind::QueueDecision && c.fact_key == "queue:acme:q1"));
        assert!(got.iter().any(|c| c.kind == Kind::Deadline));
        assert!(got.iter().any(|c| c.kind == Kind::LoopStalled));
    }
}
