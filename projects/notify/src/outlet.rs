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
//! A compartment may have several routes. Each carries the notification in an
//! envelope of its own, tried on its own, and together they count once. A
//! route carries only that something waits (`bell`) unless the person let it
//! carry the summary too.
//!
//! Two ticks cannot compose the same notification: one of them claims it. What
//! may have gone out is never handed again. A tick that stops between asking
//! cpt and recording the answer leaves the delivery `composing`, and after the
//! claim it is `unknown`: the person looks at `cpt send list` and the channel.

use crate::candidate::{Candidate, Kind};
use crate::ledger::{self, Delivery, Step};
use crate::policy::{Carry, Route};
use crate::round::Stores;
use crate::Policy;
use cpt_client::{Db, Error};
use serde::Serialize;
use std::collections::BTreeSet;
use std::time::Instant;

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
    /// Why it did not go at once, in cpt's words.
    pub why: Option<String>,
}

/// Why handing failed. `kind` is cpt's error kind (`refused` for the egress
/// checks: the channel does not send there, a filter refuses the words).
#[derive(Debug, Clone, PartialEq)]
pub struct SendError {
    pub kind: String,
    pub message: String,
    /// cpt gave no answer of its own, so an envelope may exist.
    pub unknown: bool,
}

/// What cpt says became of an envelope (`cpt send status`).
#[derive(Debug, Clone, PartialEq)]
pub enum Fate {
    Pending,
    /// Being posted since then, or the post was cut short or failed: cpt
    /// does not know whether it went, and never posts it again.
    Sending(Option<i64>),
    Sent,
    Withdrawn,
}

/// The way out, as the outlet uses it. The real one runs `cpt send` inside
/// the compartment's folder; tests hand to a dummy.
pub trait Sender {
    fn send(&self, compartment: &str, channel: &str, to: &str, text: &str) -> Result<Handed, SendError>;
    /// Envelope ids of the compartment still waiting (for the person or a rule).
    fn pending(&self, compartment: &str) -> Result<BTreeSet<String>, SendError>;
    fn fate(&self, compartment: &str, envelope: &str) -> Result<Fate, SendError>;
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

/// What one pass did, and the compartments whose ledger failed on the way.
/// What was handed before such a failure is still in `outcomes`.
#[derive(Debug, Default)]
pub struct Processed {
    pub outcomes: Vec<Outcome>,
    pub failed: Vec<(String, Error)>,
}

/// The words of a candidate that may leave on a channel.
fn outside(d: &Delivery) -> &str {
    d.candidate.outside.as_deref().unwrap_or(&d.candidate.fact)
}

/// The fixed text of one notification: the fact, why now, and the evidence.
pub fn notify_text(d: &Delivery) -> String {
    format!(
        "cpt-notify: {}\nWhy now: {} ({})\nEvidence: {}\nCompartment: {}\ndelivery: {}",
        outside(d),
        d.decision.reason,
        d.decision.reason_code,
        d.candidate.evidence_ref,
        d.candidate.compartment,
        d.id
    )
}

/// Only that something waits: the compartment, and of each item its kind, when
/// it was judged and its delivery id. No words from titles or names. What a
/// `bell` route carries, and any route whose words cpt refuses.
pub fn bell_text(compartment: &str, items: &[&Delivery]) -> String {
    let mut lines = vec![format!("cpt-notify: {} for {compartment}", counted(items.len()))];
    let line = |d: &&Delivery| format!("- {} at {}, delivery {}", d.candidate.kind.as_str(), cpt_client::rfc3339_unix(d.decision.decided_at_unix), d.id);
    lines.extend(items.iter().take(MAX_DIGEST_LINES).map(line));
    if items.len() > MAX_DIGEST_LINES {
        lines.push(format!("- and {} more", items.len() - MAX_DIGEST_LINES));
    }
    lines.push("Details: cpt queue, cpt-notify deliveries".to_owned());
    lines.join("\n")
}

fn counted(n: usize) -> String {
    format!("{n} notification{}", if n == 1 { "" } else { "s" })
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
    let mut lines = vec![format!("cpt-notify: {} for {compartment}", counted(sorted.len()))];
    if let Some(first) = sorted.first() {
        lines.push(format!("Most important: {} ({})", outside(first), first.decision.reason));
    }
    for d in sorted.iter().take(MAX_DIGEST_LINES) {
        lines.push(format!("- {} — {} [{}]", outside(d), d.decision.reason, d.candidate.evidence_ref));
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
/// resolved is expired instead of sent. A compartment whose ledger fails does
/// not keep the others waiting.
pub fn process<D: Db>(
    stores: &Stores<D>,
    compartments: &[String],
    policy: &Policy,
    sender: &dyn Sender,
    current: Option<&BTreeSet<String>>,
    held: &dyn Fn(&Candidate) -> bool,
    now: i64,
) -> Processed {
    let mut done = Processed::default();
    let started = Instant::now();
    for compartment in compartments {
        let Some(db) = stores.compartments.get(compartment) else { continue };
        let operator = stores.operator.as_ref().map(|o| o as &dyn Db);
        let mut pass = Pass { db, operator, compartment, policy, sender, current, held, now, started, outcomes: &mut done.outcomes };
        if let Err(e) = pass.run() {
            done.failed.push((compartment.clone(), e));
        }
    }
    done
}

/// One compartment's part of [`process`].
struct Pass<'a> {
    db: &'a dyn Db,
    operator: Option<&'a dyn Db>,
    compartment: &'a str,
    policy: &'a Policy,
    sender: &'a dyn Sender,
    current: Option<&'a BTreeSet<String>>,
    held: &'a dyn Fn(&Candidate) -> bool,
    now: i64,
    started: Instant,
    outcomes: &'a mut Vec<Outcome>,
}

impl<'a> Pass<'a> {
    /// The tick's time, moved on by how long it has run: handing may be slow,
    /// and a claim must last from when it is taken.
    fn clock(&self) -> i64 {
        self.now + self.started.elapsed().as_secs() as i64
    }

    fn step(&mut self, d: &Delivery, from: &str, step: &Step) -> Result<bool, Error> {
        if !ledger::advance(self.db, d, from, step, self.clock())? {
            return Ok(false);
        }
        self.outcomes.push(Outcome {
            id: d.id.clone(),
            compartment: self.compartment.to_owned(),
            kind: d.kind.clone(),
            state: step.state.to_owned(),
            envelope: step.envelope.map(str::to_owned).or_else(|| d.envelope.clone()),
            channel: d.channel.clone(),
            destination: d.destination.clone(),
            error: step.error.map(str::to_owned),
        });
        // Only a non-urgent notification took a place; for others this finds none.
        if d.kind == "notify" && ["failed", "expired"].contains(&step.state) {
            if let Some(operator) = self.operator {
                if ledger::never_went(self.db, &d.notice)? {
                    ledger::release(operator, &d.notice)?;
                }
            }
        }
        Ok(true)
    }

    fn routes(&self) -> Vec<&'a Route> {
        self.policy.outlet.routes_of(self.compartment)
    }

    fn run(&mut self) -> Result<(), Error> {
        self.settle_waiting()?;
        for d in ledger::abandoned(self.db, self.now)? {
            let why = "the tick handing it stopped before it recorded the result; look at cpt send list and the channel (it is not sent again)";
            self.step(&d, "composing", &Step { state: "unknown", error: Some(why), ..Default::default() })?;
        }
        if !self.routes().is_empty() {
            ledger::requeue_refused(self.db, self.now)?;
        }
        // Notifications first: one that goes takes its fact out of the digest.
        for (route, d) in self.ready("notify")? {
            self.hand(route, &[&d])?;
        }
        let batch = self.ready("batch")?;
        for route in self.routes() {
            let its: Vec<&Delivery> = batch.iter().filter(|(r, _)| *r == route).map(|(_, d)| d).collect();
            if !its.is_empty() {
                self.hand(route, &its)?;
            }
        }
        Ok(())
    }

    /// An envelope that left the pending list went, was withdrawn, or was cut
    /// short; cpt says which.
    fn settle_waiting(&mut self) -> Result<(), Error> {
        let waiting = ledger::waiting_envelopes(self.db)?;
        if waiting.is_empty() {
            return Ok(());
        }
        let Ok(pending) = self.sender.pending(self.compartment) else { return Ok(()) };
        for envelope in waiting.difference(&pending) {
            let fate = self.sender.fate(self.compartment, envelope);
            for d in ledger::waiting_in(self.db, envelope)? {
                let (state, error) = match &fate {
                    Ok(Fate::Sent) => ("delivered", None),
                    Ok(Fate::Withdrawn) => ("closed", None),
                    // Someone may be posting it right now.
                    Ok(Fate::Sending(since)) if since.unwrap_or(d.updated_at) + CLAIM_SECONDS <= self.now => {
                        let said = d.last_error.as_deref().map(|e| format!(" ({e})")).unwrap_or_default();
                        ("unknown", Some(format!("cpt does not know whether the channel posted it{said}; look there, then cpt send reconcile")))
                    }
                    // cpt forgets envelopes in time; do not ask forever.
                    Err(e) if d.updated_at + ledger::KEEP_DECISIONS <= self.now => ("unknown", Some(format!("cpt send status: {}", e.message))),
                    Ok(Fate::Pending | Fate::Sending(_)) | Err(_) => continue,
                };
                self.step(&d, "waiting", &Step { state, error: error.as_deref(), ..Default::default() })?;
            }
        }
        Ok(())
    }

    /// The deliveries of `kind` to hand now, each with its route, after setting
    /// aside those whose reason resolved, that a hold or quiet hours defer, or
    /// with no route. A notification takes its routes here, at its first try.
    fn ready(&mut self, kind: &str) -> Result<Vec<(&'a Route, Delivery)>, Error> {
        let routes = self.routes();
        let route_of =
            |d: &Delivery| routes.iter().copied().find(|r| d.channel.as_deref() == Some(r.channel.as_str()) && d.destination.as_deref() == Some(r.to.as_str()));
        let mut ready = Vec::new();
        let mut seen = BTreeSet::new();
        for d in ledger::due(self.db, kind, self.now)? {
            let retry = self.now + self.policy.outlet.retry_interval_minutes as i64 * 60;
            let no_route = format!("no_route: no [[outlet.route]] for {}; add one and this goes out", self.compartment);
            let (state, next_attempt_at, why) = if self.current.is_some_and(|keys| !keys.contains(&d.fact_key)) {
                ("expired", self.now, "the reason no longer stands")
            } else if (self.held)(&d.candidate) {
                ("queued", retry, "hold_active: a hold covers this")
            } else if kind == "notify" && !d.decision.urgent && self.policy.in_quiet_hours(self.now) {
                // A digest goes at its batch time, which the person chose.
                ("queued", self.policy.quiet_ends_at(self.now), "quiet_hours: held until they end")
            } else if routes.is_empty() {
                ("refused", self.now, no_route.as_str())
            } else {
                let routed = if route_of(&d).is_some() { Some(vec![d.clone()]) } else { ledger::assign(self.db, &d, &routes, self.clock())? };
                let Some(routed) = routed else { continue }; // another tick has it
                if !routed.is_empty() {
                    for d in routed {
                        let Some(route) = route_of(&d) else { continue };
                        if seen.insert((d.fact_key.clone(), route.channel.as_str(), route.to.as_str())) {
                            ready.push((route, d));
                        } else {
                            let why = "the same fact already goes out on this route";
                            self.step(&d, "queued", &Step { state: "superseded", error: Some(why), next_attempt_at: self.now, ..Default::default() })?;
                        }
                    }
                    continue;
                }
                ("expired", self.now, "its route is no longer in the policy, and the other routes have it")
            };
            self.step(&d, "queued", &Step { state, error: Some(why), next_attempt_at, ..Default::default() })?;
        }
        Ok(ready)
    }

    /// Hand `group` to `route` as one envelope: a notification, or a digest.
    fn hand(&mut self, route: &Route, group: &[&Delivery]) -> Result<(), Error> {
        let ids: Vec<&str> = group.iter().map(|d| d.id.as_str()).collect();
        let at = self.clock();
        if !ledger::claim_many(self.db, &ids, at, at + CLAIM_SECONDS)? {
            return Ok(()); // another tick holds some of it
        }
        let text = match route.carry {
            Carry::Bell => bell_text(self.compartment, group),
            Carry::Summary if group[0].kind == "batch" => digest_text(self.compartment, group),
            Carry::Summary => notify_text(group[0]),
        };
        let mut result = self.sender.send(self.compartment, &route.channel, &route.to, &text);
        let mut refused = None;
        if let Err(e) = &result {
            if e.kind == "refused" && !e.unknown {
                refused = Some(format!("egress_refused: {}", e.message));
                if route.carry == Carry::Summary {
                    result = self.sender.send(self.compartment, &route.channel, &route.to, &bell_text(self.compartment, group));
                }
            }
        }
        let retry = self.clock() + self.policy.outlet.retry_interval_minutes as i64 * 60;
        for d in group {
            let (state, envelope, error) = match &result {
                Ok(h) if h.delivered => ("delivered", Some(h.envelope.as_str()), refused.clone()),
                Ok(h) => ("waiting", Some(h.envelope.as_str()), refused.clone().or_else(|| h.why.clone())),
                Err(e) if e.unknown => ("unknown", None, Some(format!("send_unknown: {}; look at cpt send list and the channel", e.message))),
                Err(e) => {
                    let why = refused.clone().unwrap_or_else(|| format!("send_failed: {}: {}", e.kind, e.message));
                    (if d.attempts + 1 >= self.policy.outlet.retry_max { "failed" } else { "queued" }, None, Some(why))
                }
            };
            let step = Step { state, envelope, error: error.as_deref(), next_attempt_at: retry };
            // Slower than its claim, another tick called it unknown: this tick
            // knows, unless nothing was composed (then it stays, never resent).
            if !self.step(d, "composing", &step)? && envelope.is_some() {
                self.step(d, "unknown", &step)?;
            }
        }
        Ok(())
    }
}
