//! Candidates: the events that might be worth telling the person about,
//! generated from the current state cpt reports (`cpt queue`, `cpt agenda`,
//! `cpt loop`). State, not the audit log, decides what is a candidate: a
//! reason that has already been resolved produces no candidate at all.

use crate::policy::Policy;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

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
    /// The words of `fact` that may leave (a channel, an event push), when not all may: a
    /// queue title can hold a message or a write the person has not approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside: Option<String>,
    /// Identity of the fact for deduplication: the same fact is not
    /// notified twice unless the renotify conditions are met. A changed
    /// date or a new stall episode is a new fact.
    pub fact_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_unix: Option<i64>,
    /// cpt says the due date has passed with the thing not done.
    #[serde(default)]
    pub overdue: bool,
    /// When the underlying thing started waiting (queue creation, stall).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_unix: Option<i64>,
    pub evidence_ref: String,
}

impl Candidate {
    /// The words that may leave this machine.
    pub fn words_outside(&self) -> &str {
        self.outside.as_deref().unwrap_or(&self.fact)
    }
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
    /// Notifies in quiet hours too, and does not count toward the daily limit.
    #[serde(default)]
    pub urgent: bool,
    /// Shadow mode: the decision is recorded, nothing is sent.
    pub shadow: bool,
    /// The delivery this decision queued at the outlet (live mode, notify or
    /// batch). The same notification keeps the same id across ticks, so it
    /// is handed to `cpt send` at most once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_id: Option<String>,
}

impl Decision {
    /// Quiet hours or the daily limit put this notification in a digest.
    pub fn moved_to_batch(&self) -> bool {
        self.verdict == Verdict::Batch && ["quiet_hours", "rate_limited"].contains(&self.reason_code.as_str())
    }
}

/// The state cpt reported, as JSON items from the stable commands.
#[derive(Debug)]
pub struct Sources<'a> {
    /// `cpt queue list` items (`cpt.queue/1`).
    pub queue: &'a [Value],
    /// `cpt agenda list` items (`cpt.agenda/1`), all compartments.
    pub agenda: &'a [Value],
    /// `cpt loop list` items (`cpt.loops/1`).
    pub loops: &'a [Value],
    /// Queue subjects (`send:<compartment>:<envelope>`) of the outlet's own
    /// envelopes: a notification that waits to be sent is not news itself.
    pub own: &'a BTreeSet<String>,
}

static NONE: BTreeSet<String> = BTreeSet::new();

impl Default for Sources<'_> {
    fn default() -> Self {
        Sources { queue: &[], agenda: &[], loops: &[], own: &NONE }
    }
}

const MAX_CANDIDATES: usize = 1000;

fn clip(text: &str, max: usize) -> String {
    cpt_client::clip(text, max)
}

struct NewCandidate {
    compartment: String,
    kind: Kind,
    subject_ref: String,
    fact: String,
    outside: Option<String>,
    fact_key: String,
    deadline_unix: Option<i64>,
    overdue: bool,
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
        outside: new.outside.map(|o| clip(&o, 200)),
        fact_key: new.fact_key,
        deadline_unix: new.deadline_unix,
        overdue: new.overdue,
        since_unix: new.since_unix,
        evidence_ref: new.evidence_ref,
    }
}

/// Whether a hold (`cpt hold list`, its scopes) covers what `candidate` is
/// about: its compartment, or the loop itself, which a hold stops on purpose.
pub fn held(candidate: &Candidate, scopes: &[&str]) -> bool {
    scopes.iter().any(|scope| {
        cpt_client::hold::quiets(scope, &candidate.compartment)
            || (candidate.kind == Kind::LoopStalled && scope.strip_prefix("loop:") == Some(candidate.subject_ref.as_str()))
    })
}

/// The day a date-only `start` or `end` names lasts until its end.
fn end_of(at: Option<i64>, day: bool) -> Option<i64> {
    at.map(|t| if day { t + 86_400 } else { t })
}

/// When an agenda entry is due: a due date, or an agreement's or a
/// compartment's end, when it is over (as cpt counts `overdue`); an event or a
/// reminder when it starts.
fn due_at(item: &Value) -> Option<i64> {
    let start = item["start_unix"].as_i64();
    match item["kind"].as_str() {
        Some("due" | "expires") => {
            let date_only = item["end"].as_str().is_some_and(|e| e.len() == "YYYY-MM-DD".len());
            end_of(item["end_unix"].as_i64(), date_only).or_else(|| end_of(start, item["all_day"] == true))
        }
        _ => start,
    }
}

/// Generate candidates from current state, the most urgent first, and say how
/// many were left out past the cap. `compartments` limits the set (empty:
/// every compartment the sources mention). Deadlines farther out than the
/// policy's windows are not candidates yet; they become candidates when they
/// enter one.
pub fn generate(sources: &Sources, compartments: &[String], policy: &Policy, now_unix: i64) -> (Vec<Candidate>, usize) {
    let wanted = |c: &str| compartments.is_empty() || compartments.iter().any(|x| x == c);
    let mut out = Vec::new();

    for item in sources.queue {
        let (Some(id), Some(compartment)) = (item["id"].as_str(), item["compartment"].as_str()) else { continue };
        if !wanted(compartment) || item["state"].as_str() != Some("open") {
            continue;
        }
        let informs = item["decision"] == "inform";
        // cpt also puts each stalled loop in the queue; it is a candidate below.
        if informs && item["from"] == "cpt loop" {
            continue;
        }
        if item["subject"].as_str().is_some_and(|s| sources.own.contains(s)) {
            continue;
        }
        let decision = item["decision"].as_str().unwrap_or("");
        let what = if informs { "notice in the queue".to_owned() } else { format!("decision waiting ({decision})") };
        // Text with another compartment's information is only for the terminal.
        let title = if item["carries"] == true { "its text is shown only at the terminal (cpt queue)" } else { item["title"].as_str().unwrap_or("") };
        out.push(candidate(NewCandidate {
            compartment: compartment.to_owned(),
            kind: Kind::QueueDecision,
            subject_ref: id.to_owned(),
            fact: format!("{what}: {title}"),
            outside: Some(format!("{what} (see cpt queue)")),
            fact_key: format!("queue:{compartment}:{id}"),
            deadline_unix: None,
            overdue: false,
            since_unix: item["created"].as_i64(),
            evidence_ref: format!("queue:{id}"),
        }));
    }

    for item in sources.agenda {
        let (Some(id), Some(compartment), Some(at)) = (item["id"].as_str(), item["compartment"].as_str(), due_at(item)) else { continue };
        if !wanted(compartment) || item["state"].as_str() != Some("open") || at > now_unix + policy.deadline_horizon() {
            continue;
        }
        let kind = item["kind"].as_str().unwrap_or("due");
        let overdue = item["overdue"] == true;
        // Nothing waits any more: an event that began, or a due date whose work is settled.
        let over = at <= now_unix && !overdue;
        let settled = kind == "due" && matches!(item["work"].as_str(), Some("accepted" | "rejected"));
        if over || settled {
            continue;
        }
        let title = item["title"].as_str().unwrap_or("");
        out.push(candidate(NewCandidate {
            compartment: compartment.to_owned(),
            kind: Kind::Deadline,
            subject_ref: id.to_owned(),
            fact: format!("{}{kind}: {title}", if overdue { "overdue " } else { "" }),
            outside: None,
            // A moved date is a new fact; the same date is the same fact.
            fact_key: format!("agenda:{compartment}:{id}:{at}"),
            deadline_unix: Some(at),
            overdue,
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
        // One stall is one fact, however often the loop runs and fails in it:
        // it lasts from the last success (or the install) to the next.
        let record = &item["record"];
        let since = record["ok_at"].as_i64().or_else(|| record["installed_at"].as_i64());
        out.push(candidate(NewCandidate {
            compartment: compartment.to_owned(),
            kind: Kind::LoopStalled,
            subject_ref: name.to_owned(),
            fact: format!("loop stalled: {name} ({stalled})"),
            outside: None,
            fact_key: format!("loop:{compartment}:{name}:stalled:{}", since.unwrap_or(0)),
            deadline_unix: None,
            overdue: false,
            since_unix: since,
            evidence_ref: format!("loop:{name}"),
        }));
    }

    let urgency = |c: &Candidate| match c.kind {
        Kind::Deadline if c.overdue => 0,
        Kind::Deadline => 1,
        Kind::LoopStalled => 2,
        Kind::QueueDecision => 3,
    };
    out.sort_by(|a, b| (urgency(a), a.deadline_unix.or(a.since_unix), &a.fact_key).cmp(&(urgency(b), b.deadline_unix.or(b.since_unix), &b.fact_key)));
    let mut seen = BTreeSet::new();
    out.retain(|c| seen.insert(c.fact_key.clone()));
    let dropped = out.len().saturating_sub(MAX_CANDIDATES);
    out.truncate(MAX_CANDIDATES);
    (out, dropped)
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
        let (got, _) = generate(&Sources { queue: &queue, agenda: &agenda, loops: &loops, ..Default::default() }, &[], &Policy::default(), now);
        assert_eq!(got.len(), 3);
        assert!(got.iter().any(|c| c.kind == Kind::QueueDecision && c.fact_key == "queue:acme:q1"));
        assert!(got.iter().any(|c| c.kind == Kind::Deadline));
        assert!(got.iter().any(|c| c.kind == Kind::LoopStalled));
    }
    const NOW: i64 = 1_000_000;

    fn from_agenda(items: &[Value], policy: &Policy) -> Vec<Candidate> {
        generate(&Sources { agenda: items, ..Default::default() }, &[], policy, NOW).0
    }

    #[test]
    fn overdue_is_what_cpt_calls_overdue() {
        let entry = |kind: &str, start: i64, more: Value| {
            let mut v = json!({ "id": "a", "compartment": "acme", "kind": kind, "title": "T", "start_unix": start, "all_day": false, "state": "open", "overdue": false });
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            v
        };
        let one = |v: Value| from_agenda(&[v], &Policy::default()).pop();
        // A whole day is over at its end, not at its start.
        let today = one(entry("due", NOW - 300, json!({ "all_day": true }))).unwrap();
        assert!(!today.overdue && today.deadline_unix == Some(NOW - 300 + 86_400));
        assert!(one(entry("due", NOW - 9, json!({ "overdue": true }))).unwrap().overdue);
        // An event that began waits for nobody; one ahead does.
        assert!(one(entry("event", NOW - 9, json!({ "end_unix": NOW + 900, "end": "x" }))).is_none());
        assert!(one(entry("event", NOW + 9, json!({}))).is_some());
        // The work a due date is for is accepted: nothing is due.
        assert!(one(entry("due", NOW + 9, json!({ "work": "accepted" }))).is_none());
        assert!(one(entry("due", NOW + 9, json!({ "work": "open" }))).is_some());
    }

    #[test]
    fn a_deadline_inside_either_window_is_a_candidate() {
        let ten_days = [json!({ "id": "a", "compartment": "acme", "kind": "due", "title": "T", "start_unix": NOW + 10 * 86_400, "state": "open" })];
        assert!(from_agenda(&ten_days, &Policy::default()).is_empty());
        assert_eq!(from_agenda(&ten_days, &Policy { deadline_notify_within_hours: 336, ..Default::default() }).len(), 1);
    }

    #[test]
    fn a_loop_that_keeps_failing_is_one_fact_and_its_queue_notice_no_second() {
        let queue = [
            json!({ "id": "q1", "compartment": "acme", "decision": "inform", "from": "cpt loop", "title": "loop digest has stopped", "created": 1, "state": "open" }),
        ];
        let at = |finished: i64| {
            let loops = [
                json!({ "name": "digest", "compartment": "acme", "stalled": "failed", "record": { "installed_at": 1, "ok_at": 500, "finished_at": finished } }),
            ];
            generate(&Sources { queue: &queue, agenda: &[], loops: &loops, ..Default::default() }, &[], &Policy::default(), NOW).0
        };
        assert_eq!(at(600).len(), 1);
        assert_eq!(at(600)[0].fact_key, at(900)[0].fact_key);
    }

    #[test]
    fn a_hold_on_the_loop_or_its_compartment_covers_its_stall() {
        let loops = [json!({ "name": "digest", "compartment": "acme", "stalled": "no run", "record": {} })];
        let c = &generate(&Sources { loops: &loops, ..Default::default() }, &[], &Policy::default(), NOW).0[0];
        assert!(held(c, &["loop:digest"]) && held(c, &["compartment:acme"]) && held(c, &["all"]));
        assert!(!held(c, &["loop:other", "compartment:acme-2", "ext:desk/acme-2"]));
    }

    #[test]
    fn text_only_for_the_terminal_is_not_copied() {
        let queue = [json!({ "id": "q1", "compartment": "acme", "decision": "answer", "title": "SECRET", "carries": true, "created": 1, "state": "open" })];
        let c = generate(&Sources { queue: &queue, ..Default::default() }, &[], &Policy::default(), NOW).0;
        assert!(c.len() == 1 && !c[0].fact.contains("SECRET"), "{c:?}");
    }

    #[test]
    fn the_cap_drops_the_least_urgent_and_counts_them() {
        let queue: Vec<Value> = (0..MAX_CANDIDATES)
            .map(|i| json!({ "id": format!("q{i}"), "compartment": "acme", "decision": "review", "title": "T", "created": i, "state": "open" }))
            .collect();
        let agenda = [json!({ "id": "a", "compartment": "zeta", "kind": "due", "title": "T", "start_unix": 5, "state": "open", "overdue": true })];
        let (got, dropped) = generate(&Sources { queue: &queue, agenda: &agenda, ..Default::default() }, &[], &Policy::default(), NOW);
        assert_eq!((got.len(), dropped, got[0].compartment.as_str()), (MAX_CANDIDATES, 1, "zeta"));
    }
}
