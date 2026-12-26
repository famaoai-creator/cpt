//! The outlet: hand live decisions to the compartment's own channel through
//! `cpt send`, and record how each handing went.
//!
//! The envelope is the only way out, and cpt guards it: the channel must
//! send to the destination, an envelope carrying another compartment's
//! information is refused whoever decides, a hold blocks delivery, and the
//! person or a live `send` rule decides whether it goes. This module adds
//! no permission of its own. It composes the envelope (the handing), and
//! records the result: delivered, waiting for the person or a rule, refused
//! (egress), or failed after the policy's retries.
//!
//! One delivery is handed at most once per attempt claim: two ticks cannot
//! compose the same notification twice. A tick that stops after composing
//! but before recording the envelope id leaves the delivery `composing`;
//! after the claim expires it is tried again, and the text carries the
//! delivery id so the person can withdraw a duplicate envelope.

use crate::candidate::{Candidate, Kind};
use crate::ledger::{self, Delivery};
use crate::round::Stores;
use crate::Policy;
use cpt_client::{Db, Error};
use serde::Serialize;
use std::collections::BTreeSet;

/// How long one tick holds a delivery while handing it.
const CLAIM_SECONDS: i64 = 600;
/// Digest lines shown before the rest are counted.
const MAX_DIGEST_LINES: usize = 20;

/// What `cpt send` answered for one envelope.
#[derive(Debug, Clone, PartialEq)]
pub struct Handed {
    pub envelope: String,
    /// Posted already (the person or a live rule decided).
    pub delivered: bool,
    pub by: Option<String>,
    pub waits_for: Option<String>,
}

/// Why handing failed. `kind` is cpt's error kind (`refused` for the egress
/// checks: the channel does not send there, a filter refuses the words).
#[derive(Debug, Clone, PartialEq)]
pub struct SendError {
    pub kind: String,
    pub message: String,
}

/// The way out, as the outlet uses it. The real one runs `cpt send` inside
/// the compartment's folder; tests hand to a dummy.
pub trait Sender {
    fn send(&self, compartment: &str, channel: &str, to: &str, text: &str) -> Result<Handed, SendError>;
    /// Envelope ids of the compartment still waiting (for the person or a rule).
    fn pending(&self, compartment: &str) -> Result<BTreeSet<String>, SendError>;
}

/// How one delivery stands after this tick touched it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Outcome {
    pub id: String,
    pub compartment: String,
    pub kind: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub envelope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn outcome(compartment: &str, d: &Delivery, state: &str, envelope: Option<String>, error: Option<String>) -> Outcome {
    Outcome {
        id: d.id.clone(),
        compartment: compartment.to_owned(),
        kind: d.kind.clone(),
        state: state.to_owned(),
        envelope: envelope.or_else(|| d.envelope.clone()),
        channel: d.channel.clone(),
        destination: d.destination.clone(),
        error,
    }
}

/// The fixed text of one notification: the fact, why now, and the evidence.
pub fn notify_text(d: &Delivery) -> String {
    format!(
        "cpt-notify: {}\nWhy now: {} ({})\nEvidence: {}\nCompartment: {}\ndelivery: {}",
        d.candidate.fact, d.decision.reason, d.decision.reason_code, d.candidate.evidence_ref, d.candidate.compartment, d.id
    )
}

fn urgency(d: &Delivery) -> (u8, i64) {
    let rank = match d.candidate.kind {
        Kind::Deadline if d.candidate.overdue => 0,
        Kind::Deadline => 1,
        Kind::LoopStalled => 2,
        Kind::QueueDecision => 3,
    };
    (rank, d.candidate.deadline_unix.or(d.candidate.since_unix).unwrap_or(i64::MAX))
}

/// The fixed text of one compartment's digest: how many, the most important
/// first, then one line each.
pub fn digest_text(compartment: &str, items: &[&Delivery]) -> String {
    let mut sorted: Vec<&Delivery> = items.to_vec();
    sorted.sort_by_key(|d| (urgency(d), d.fact_key.clone()));
    let mut lines = vec![format!("cpt-notify: {} notification{} for {compartment}", sorted.len(), if sorted.len() == 1 { "" } else { "s" })];
    if let Some(first) = sorted.first() {
        lines.push(format!("Most important: {} ({})", first.candidate.fact, first.decision.reason));
    }
    for d in sorted.iter().take(MAX_DIGEST_LINES) {
        lines.push(format!("- {} — {} [{}]", d.candidate.fact, d.decision.reason, d.candidate.evidence_ref));
    }
    if sorted.len() > MAX_DIGEST_LINES {
        lines.push(format!("- and {} more (cpt-notify decisions)", sorted.len() - MAX_DIGEST_LINES));
    }
    let ids: Vec<&str> = sorted.iter().take(MAX_DIGEST_LINES).map(|d| d.id.as_str()).collect();
    lines.push(format!("deliveries: {}{}", ids.join(", "), if sorted.len() > MAX_DIGEST_LINES { ", ..." } else { "" }));
    lines.join("\n")
}

/// Hand every due delivery of `compartments` to its route, and settle the
/// waiting ones. `current` is this tick's candidate fact keys, or none when
/// the candidate cap dropped some: a queued delivery whose reason has
/// resolved is expired instead of sent. A hold defers; no route refuses.
pub fn process<D: Db>(
    stores: &Stores<D>,
    compartments: &[String],
    policy: &Policy,
    sender: &dyn Sender,
    current: Option<&BTreeSet<String>>,
    held: &dyn Fn(&Candidate) -> bool,
    now: i64,
) -> Result<Vec<Outcome>, Error> {
    let mut outcomes = Vec::new();
    for compartment in compartments {
        let Some(db) = stores.compartments.get(compartment) else { continue };
        let open = ledger::open_deliveries(db)?;
        // Waiting envelopes: gone from the pending list means delivered or
        // withdrawn; either way it no longer waits.
        let waiting: Vec<&Delivery> = open.iter().filter(|d| d.state == "waiting").collect();
        if !waiting.is_empty() {
            if let Ok(pending) = sender.pending(compartment) {
                for d in waiting {
                    if d.envelope.as_ref().is_some_and(|e| !pending.contains(e))
                        && ledger::finish(db, &d.id, "waiting", "closed", None, None, None, None, now, now)?
                    {
                        outcomes.push(outcome(compartment, d, "closed", None, None));
                    }
                }
            }
        }
        // A claim whose tick stopped: queue it again for another attempt.
        for d in open.iter().filter(|d| d.state == "composing" && d.claim_until.is_some_and(|until| until <= now)) {
            if ledger::finish(db, &d.id, "composing", "queued", None, None, None, Some("the tick handing it stopped; trying again"), now, now)? {
                outcomes.push(outcome(compartment, d, "queued", None, Some("the tick handing it stopped; trying again".into())));
            }
        }
        let open = ledger::open_deliveries(db)?;
        let mut due: Vec<Delivery> = open.into_iter().filter(|d| d.state == "queued" && d.due_at <= now && d.next_attempt_at <= now).collect();
        // One place per fact in a digest: later places for the same fact go.
        // A fact notified on its own this tick leaves the digest too.
        let notified: BTreeSet<String> = due.iter().filter(|d| d.kind == "notify").map(|d| d.fact_key.clone()).collect();
        let mut seen_batch = BTreeSet::new();
        let mut ready = Vec::new();
        for d in due.drain(..) {
            if d.kind == "batch" && notified.contains(d.fact_key.as_str()) {
                if ledger::finish(db, &d.id, "queued", "superseded", None, None, None, Some("notified on its own"), now, now)? {
                    outcomes.push(outcome(compartment, &d, "superseded", None, Some("notified on its own".into())));
                }
                continue;
            }
            if d.kind == "batch" && !seen_batch.insert(d.fact_key.clone()) {
                if ledger::finish(db, &d.id, "queued", "superseded", None, None, None, Some("the same fact is already in this digest"), now, now)? {
                    outcomes.push(outcome(compartment, &d, "superseded", None, Some("the same fact is already in this digest".into())));
                }
                continue;
            }
            // The reason resolved since it was queued: do not send it.
            let stale = d.created_at < now || d.due_at < now;
            if stale && current.is_some_and(|keys| !keys.contains(&d.fact_key)) {
                if ledger::finish(db, &d.id, "queued", "expired", None, None, None, Some("the reason no longer stands"), now, now)? {
                    outcomes.push(outcome(compartment, &d, "expired", None, Some("the reason no longer stands".into())));
                }
                continue;
            }
            // Attempts are spent at claim time, so an expired claim cannot
            // retry past the limit either.
            if d.attempts >= policy.outlet.retry_max {
                let why = format!("failed: {} attempts spent (retry_max)", d.attempts);
                if ledger::finish(db, &d.id, "queued", "failed", None, None, None, Some(&why), now, now)? {
                    outcomes.push(outcome(compartment, &d, "failed", None, Some(why)));
                }
                continue;
            }
            if held(&d.candidate) {
                let next = now + policy.outlet.retry_interval_minutes as i64 * 60;
                if ledger::finish(db, &d.id, "queued", "queued", None, None, None, Some("hold_active: a hold covers this"), next, now)? {
                    outcomes.push(outcome(compartment, &d, "queued", None, Some("hold_active: a hold covers this".into())));
                }
                continue;
            }
            // A retry does not land in quiet hours either (urgent excepted,
            // as in the judgment). A digest goes at its batch time, which
            // the person chose.
            if d.kind == "notify" && !d.decision.urgent && policy.in_quiet_hours(now) {
                let next = policy.next_batch_at(now);
                if ledger::finish(db, &d.id, "queued", "queued", None, None, None, Some("quiet_hours: held for the next batch time"), next, now)? {
                    outcomes.push(outcome(compartment, &d, "queued", None, Some("quiet_hours: held for the next batch time".into())));
                }
                continue;
            }
            ready.push(d);
        }
        let Some(route) = policy.outlet.routes.get(compartment) else {
            for d in &ready {
                let why = format!("no_route: no [[outlet.route]] for {compartment}; add one and the next notification goes out");
                if ledger::finish(db, &d.id, "queued", "refused", None, None, None, Some(&why), now, now)? {
                    outcomes.push(outcome(compartment, d, "refused", None, Some(why)));
                }
            }
            continue;
        };
        // Notify deliveries go one by one; batch places go as one digest.
        let (notify, batch): (Vec<&Delivery>, Vec<&Delivery>) = ready.iter().partition(|d| d.kind == "notify");
        let mut groups: Vec<Vec<&Delivery>> = notify.into_iter().map(|d| vec![d]).collect();
        if !batch.is_empty() {
            groups.push(batch);
        }
        for group in groups {
            let ids: Vec<&str> = group.iter().map(|d| d.id.as_str()).collect();
            if !ledger::claim_many(db, &ids, now, now + CLAIM_SECONDS)? {
                continue; // another tick holds some of it
            }
            let claimed = group;
            let text = if claimed[0].kind == "batch" { digest_text(compartment, &claimed) } else { notify_text(claimed[0]) };
            let result = sender.send(compartment, &route.channel, &route.to, &text);
            for d in &claimed {
                let attempts = d.attempts + 1;
                let (state, envelope, error, next) = match &result {
                    Ok(handed) if handed.delivered => ("delivered", Some(handed.envelope.clone()), None, now),
                    Ok(handed) => ("waiting", Some(handed.envelope.clone()), None, now),
                    Err(e) => {
                        // Egress refusals are recorded as such; retrying is
                        // bounded either way, so fixing the label or the
                        // route lets a later attempt through.
                        let why =
                            if e.kind == "refused" { format!("egress_refused: {}", e.message) } else { format!("send_failed: {}: {}", e.kind, e.message) };
                        if attempts >= policy.outlet.retry_max {
                            ("failed", None, Some(why), now)
                        } else {
                            ("queued", None, Some(why), now + policy.outlet.retry_interval_minutes as i64 * 60)
                        }
                    }
                };
                if ledger::finish(db, &d.id, "composing", state, Some(&route.channel), Some(&route.to), envelope.as_deref(), error.as_deref(), next, now)? {
                    let mut o = outcome(compartment, d, state, envelope, error);
                    o.channel = Some(route.channel.clone());
                    o.destination = Some(route.to.clone());
                    outcomes.push(o);
                }
            }
        }
    }
    Ok(outcomes)
}
