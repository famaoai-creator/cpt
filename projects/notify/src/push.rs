//! Event push: `notify` and `batch` decisions, pushed to an external support
//! agent over a signed HTTPS webhook. Off unless the person writes a
//! `[[push.route]]` in `<config>/ext/notify.toml` and accepts it.
//!
//! A route names a destination. The destination must be declared in
//! `connections.toml` as `kind = "external"` and the compartment's label must
//! allow that name; both, and the route itself, are read again on every tick
//! that attempts, so removing any of them stops the push. The payload is the
//! decision's metadata and the words of its fact that may leave
//! ([`Candidate::words_outside`]), never compartment contents.
//!
//! Each event has a stable id (the receiver deduplicates on it), is signed
//! with HMAC-SHA256 over `<timestamp>.<body>` using a secret named by
//! environment variable (never written in the policy file), and is retried a
//! bounded number of times from the ledger (`push` table in the compartment's
//! store scope). A refusal (egress) is recorded with its reason and never
//! retried; a final failure is recorded too. What a hold covers waits.

use crate::candidate::{Candidate, Decision, Verdict};
use cpt_client::{Db, Error, Sql, Statement};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::Instant;

pub const PUSH_SCHEMA: &str = "cpt.notify-push/1";
/// A claim older than this is taken again: the tick that held it stopped.
const CLAIM_STALE_SECONDS: i64 = 600;
/// Push rows kept after they settle.
const KEEP_PUSH: i64 = 30 * 86_400;
/// Most events one tick attempts, so a backlog cannot stall the tick.
const MAX_ATTEMPTS_PER_TICK: usize = 50;

#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    /// The declared external destination (`connections.toml`, `kind = "external"`).
    pub destination: String,
    pub url: String,
    /// Name of the environment variable holding the shared secret.
    pub secret_env: String,
    /// Compartments this route covers; empty: every judged compartment.
    pub compartments: Vec<String>,
    /// Verdicts pushed: `notify`, `batch`, or both.
    pub verdicts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PushPolicy {
    pub routes: Vec<Route>,
    /// Total attempts per event, the first included.
    pub retry_max: u32,
    /// First retry wait in minutes; each later wait doubles.
    pub retry_interval_minutes: u32,
}

impl Default for PushPolicy {
    fn default() -> PushPolicy {
        PushPolicy { routes: Vec::new(), retry_max: 3, retry_interval_minutes: 30 }
    }
}

impl Route {
    /// Whether the person sends this decision this way.
    fn covers(&self, decision: &Decision) -> bool {
        self.verdicts.iter().any(|v| v == decision.verdict.as_str()) && (self.compartments.is_empty() || self.compartments.contains(&decision.compartment))
    }
}

impl PushPolicy {
    /// Parse the `[push]` table of the settings. Unknown keys are refused, as
    /// everywhere in the policy.
    pub fn from_settings(v: &Value) -> Result<PushPolicy, String> {
        let mut p = PushPolicy::default();
        let table = v.as_object().ok_or("notify settings: push is a table")?;
        for key in table.keys() {
            if !["route", "retry_max", "retry_interval_minutes"].contains(&key.as_str()) {
                return Err(format!("notify settings: push.{key} is not a setting (route, retry_max, retry_interval_minutes)"));
            }
        }
        if let Some(n) = v.get("retry_max") {
            p.retry_max = n.as_u64().filter(|n| (1..=10).contains(n)).ok_or("notify settings: push.retry_max is 1 to 10")? as u32;
        }
        if let Some(n) = v.get("retry_interval_minutes") {
            p.retry_interval_minutes =
                n.as_u64().filter(|n| (1..=24 * 60).contains(n)).ok_or("notify settings: push.retry_interval_minutes is 1 to 1440")? as u32;
        }
        let Some(routes) = v.get("route") else { return Ok(p) };
        let routes = routes.as_array().filter(|a| !a.is_empty() && a.len() <= 8).ok_or("notify settings: push.route is 1 to 8 tables")?;
        for r in routes {
            let table = r.as_object().ok_or("notify settings: push.route is a list of tables")?;
            for key in table.keys() {
                if !["destination", "url", "secret_env", "compartments", "verdicts"].contains(&key.as_str()) {
                    return Err(format!("notify settings: push.route.{key} is not a setting (destination, url, secret_env, compartments, verdicts)"));
                }
            }
            let destination = r["destination"].as_str().ok_or("notify settings: push.route.destination is a string")?;
            cpt_client::name::check("push destination", destination)?;
            let url = r["url"].as_str().ok_or("notify settings: push.route.url is a string")?;
            // The url may hold a token: the error does not repeat it.
            if url.len() > 2048 || !cpt_client::endpoint::may_carry_secret(url) {
                return Err(format!("notify settings: push.route.url for {destination}: https://..., or http:// to this machine, at most 2048 characters"));
            }
            let secret_env = r["secret_env"].as_str().ok_or("notify settings: push.route.secret_env is a string")?;
            if secret_env.is_empty()
                || secret_env.len() > 128
                || !secret_env.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || secret_env.as_bytes()[0].is_ascii_digit()
            {
                return Err(format!("notify settings: push.route.secret_env {secret_env:?}: an environment variable name"));
            }
            let strings = |key: &str, max: usize| -> Result<Vec<String>, String> {
                match r.get(key) {
                    None => Ok(Vec::new()),
                    Some(list) => {
                        let list = list
                            .as_array()
                            .filter(|a| !a.is_empty() && a.len() <= max)
                            .ok_or_else(|| format!("notify settings: push.route.{key} is a list of 1 to {max} strings"))?;
                        list.iter().map(|x| x.as_str().map(str::to_owned).ok_or_else(|| format!("notify settings: push.route.{key} holds strings"))).collect()
                    }
                }
            };
            let compartments = strings("compartments", 64)?;
            for c in &compartments {
                cpt_client::name::check("compartment", c)?;
            }
            let mut verdicts = strings("verdicts", 2)?;
            if verdicts.is_empty() {
                verdicts = vec!["notify".into(), "batch".into()];
            }
            if verdicts.iter().any(|v| !["notify", "batch"].contains(&v.as_str())) {
                return Err("notify settings: push.route.verdicts holds notify and/or batch (silent is never pushed)".into());
            }
            verdicts.sort();
            verdicts.dedup();
            if p.routes.iter().any(|x: &Route| x.destination == destination && x.url == url) {
                return Err(format!("notify settings: two push routes to {destination} at the same url; keep one"));
            }
            p.routes.push(Route { destination: destination.to_owned(), url: url.to_owned(), secret_env: secret_env.to_owned(), compartments, verdicts });
        }
        Ok(p)
    }

    pub fn enabled(&self) -> bool {
        !self.routes.is_empty()
    }
}

/// What cpt says of the way out of one compartment.
pub struct Egress<'a> {
    pub compartment: &'a str,
    /// The `allow` list of the compartment's label.
    pub label_allow: &'a [String],
    /// Destinations declared `kind = "external"` in connections.toml.
    pub external: &'a BTreeSet<String>,
}

impl Egress<'_> {
    /// Why nothing may go to `destination`. `None`: it may.
    pub fn refusal(&self, destination: &str) -> Option<String> {
        if !self.external.contains(destination) {
            return Some(format!("destination {destination:?} is not declared kind = \"external\" in connections.toml"));
        }
        if !self.label_allow.iter().any(|a| a == destination) {
            return Some(format!("the label of {} does not allow {destination:?}", self.compartment));
        }
        None
    }
}

/// The stable id of one event on one route. The receiver deduplicates on it;
/// a retry carries the same id. A notification is recorded once, so its time
/// names it; an item for the digest is batched again on every tick, so it is
/// one event for its fact.
pub fn event_id(route: &Route, decision: &Decision) -> String {
    let at = if decision.verdict == Verdict::Notify { decision.decided_at_unix } else { 0 };
    let key = format!("{}\n{}\n{}\n{}\n{at}", route.destination, route.url, decision.fact_key, decision.verdict.as_str());
    format!("np-{}", &cpt_client::sha256_hex(key.as_bytes())[..32])
}

/// The payload: decision metadata and the words of the fact that may leave.
/// No compartment contents, no fact_key (it names subjects), no evidence.
pub fn payload(route: &Route, candidate: &Candidate, decision: &Decision, attempt: u32, sent_at_unix: i64) -> Value {
    json!({
        "schema": PUSH_SCHEMA,
        "event_id": event_id(route, decision),
        "destination": route.destination,
        "attempt": attempt,
        "sent_at_unix": sent_at_unix,
        "compartment": decision.compartment,
        "kind": decision.kind,
        "verdict": decision.verdict,
        "reason_code": decision.reason_code,
        "reason": decision.reason,
        "fact": candidate.words_outside(),
        "candidate_id": candidate.id,
        "deadline_unix": candidate.deadline_unix,
        "decided_at_unix": decision.decided_at_unix,
        "next_review_at_unix": decision.next_review_at_unix,
    })
}

fn unhex(hex: &str) -> Vec<u8> {
    (0..hex.len()).step_by(2).filter_map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect()
}

/// HMAC-SHA256 (RFC 2104) as lowercase hex, over `cpt_client`'s one SHA-256.
pub fn hmac_sha256_hex(secret: &[u8], message: &[u8]) -> String {
    let mut key = [0u8; 64];
    if secret.len() > 64 {
        key[..32].copy_from_slice(&unhex(&cpt_client::sha256_hex(secret)));
    } else {
        key[..secret.len()].copy_from_slice(secret);
    }
    let inner: Vec<u8> = key.iter().map(|b| b ^ 0x36).chain(message.iter().copied()).collect();
    let outer: Vec<u8> = key.iter().map(|b| b ^ 0x5c).chain(unhex(&cpt_client::sha256_hex(&inner))).collect();
    cpt_client::sha256_hex(&outer)
}

/// The signature header value over `<timestamp>.<body>`.
pub fn signature(secret: &str, timestamp_unix: i64, body: &str) -> String {
    format!("sha256={}", hmac_sha256_hex(secret.as_bytes(), format!("{timestamp_unix}.{body}").as_bytes()))
}

/// How one POST is made. The real one is HTTPS via ureq; tests use a mock.
pub trait Transport {
    /// POST `body` with `headers`; the HTTP status, or why it never arrived.
    /// The error never contains the secret or the signature.
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &str) -> Result<u16, String>;
}

pub struct Https;

impl Transport for Https {
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &str) -> Result<u16, String> {
        let agent: ureq::Agent =
            ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(10))).max_redirects(0).http_status_as_error(false).build().into();
        let mut request = agent.post(url).header("content-type", "application/json");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        match request.send(body) {
            Ok(response) => Ok(response.status().as_u16()),
            Err(e) => Err(cpt_client::clip(&e.to_string(), 200)),
        }
    }
}

fn sql(text: &str) -> Sql {
    Sql::numbered(text)
}

/// The push table: step 4 of `ledger::steps`. A step that has run is never edited.
pub(crate) const STEP_4: &str = "CREATE TABLE push (id TEXT PRIMARY KEY, destination TEXT NOT NULL, url TEXT NOT NULL,
        state TEXT NOT NULL, attempts BIGINT NOT NULL, next_attempt_at BIGINT NOT NULL, claimed_at BIGINT,
        last_error TEXT, candidate TEXT NOT NULL, decision TEXT NOT NULL, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL);
    CREATE INDEX push_due ON push (state, next_attempt_at);";

/// How many events went which way in one tick.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct PushOutcome {
    pub queued: usize,
    pub sent: usize,
    pub refused: usize,
    pub failed: usize,
    pub retrying: usize,
}

/// Queue one decision's event on every route that covers it. Idempotent:
/// the same event queued twice is one row. Egress is checked here; a refusal
/// is recorded as a settled row, so the reason stays in the ledger.
pub fn enqueue(
    db: &dyn Db,
    policy: &PushPolicy,
    candidate: &Candidate,
    decision: &Decision,
    egress: &Egress,
    now: i64,
    out: &mut PushOutcome,
) -> Result<(), Error> {
    if decision.verdict == Verdict::Silent {
        return Ok(());
    }
    for route in policy.routes.iter().filter(|r| r.covers(decision)) {
        let refusal = egress.refusal(&route.destination);
        let tx = db.tx(&[Statement::new(sql(
            "INSERT INTO push (id, destination, url, state, attempts, next_attempt_at, last_error, candidate, decision, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, ?8, ?5, ?5) ON CONFLICT (id) DO NOTHING",
        ))
        .param(event_id(route, decision))
        .param(route.destination.as_str())
        .param(route.url.as_str())
        .param(if refusal.is_some() { "refused" } else { "queued" })
        .param(now)
        .param(json!(refusal))
        .param(serde_json::to_string(candidate).map_err(|e| e.to_string())?)
        .param(serde_json::to_string(decision).map_err(|e| e.to_string())?)
        .changed(1)])?;
        // Not committed: the same event was already queued (or refused).
        if tx.committed {
            *(if refusal.is_some() { &mut out.refused } else { &mut out.queued }) += 1;
        }
    }
    Ok(())
}

/// One event this tick looks at, as the ledger holds it.
struct Row {
    id: String,
    state: String,
    attempts: u32,
    destination: String,
    url: String,
    candidate: Candidate,
    decision: Decision,
}

impl Row {
    fn of(r: &Value) -> Result<Row, Error> {
        let text = |key: &str| r[key].as_str().unwrap_or_default().to_owned();
        let broken = |e: serde_json::Error| Error::from(format!("a recorded push: {e}"));
        Ok(Row {
            id: text("id"),
            state: text("state"),
            attempts: r["attempts"].as_u64().unwrap_or(0) as u32,
            destination: text("destination"),
            url: text("url"),
            candidate: serde_json::from_str(&text("candidate")).map_err(broken)?,
            decision: serde_json::from_str(&text("decision")).map_err(broken)?,
        })
    }

    /// Move the event on, unless another tick has touched it since it was read.
    fn step(&self, db: &dyn Db, state: &str, attempts: u32, error: Option<&str>, next: i64, now: i64) -> Result<bool, Error> {
        let claimed = (state == "sending").then_some(now);
        let statement =
            Statement::new(sql("UPDATE push SET state = ?4, attempts = ?5, last_error = ?6, next_attempt_at = ?7, claimed_at = ?8, updated_at = ?9 \
             WHERE id = ?1 AND state = ?2 AND attempts = ?3"))
            .param(self.id.as_str())
            .param(self.state.as_str())
            .param(self.attempts)
            .param(state)
            .param(attempts)
            .param(json!(error))
            .param(next)
            .param(json!(claimed))
            .param(now)
            .changed(1);
        Ok(db.tx(&[statement])?.committed)
    }
}

/// What attempts need besides the ledger and the policy.
pub struct Attempts<'a> {
    pub egress: Egress<'a>,
    /// Whether a hold covers the candidate now.
    pub held: &'a dyn Fn(&Candidate) -> bool,
    /// The value of the environment variable a route names.
    pub secret: &'a dyn Fn(&str) -> Option<String>,
    pub transport: &'a dyn Transport,
}

/// Attempt every due event in one compartment's store, oldest first, up to a
/// bound. `out` counts what was done, also when the ledger fails on the way.
pub fn attempt_due(db: &dyn Db, policy: &PushPolicy, with: &Attempts, now: i64, out: &mut PushOutcome) -> Result<(), Error> {
    let started = Instant::now();
    // Posting may be slow: a claim and a signature are dated when they are made.
    let clock = || now + started.elapsed().as_secs() as i64;
    // Forgotten once settled for a while; an event as old that never went is no news either.
    db.tx(&[Statement::new(sql("DELETE FROM push WHERE updated_at < ?1")).param(now.min(cpt_client::now_unix()) - KEEP_PUSH)])?;
    let due = db.query(
        sql("SELECT id, state, attempts, destination, url, candidate, decision FROM push \
             WHERE (state = 'queued' AND next_attempt_at <= ?1) OR (state = 'sending' AND claimed_at <= ?2) \
             ORDER BY created_at, id LIMIT ?3"),
        &[json!(now), json!(now - CLAIM_STALE_SECONDS), json!(MAX_ATTEMPTS_PER_TICK)],
    )?;
    for row in &due {
        let mut row = Row::of(row)?;
        if row.attempts >= policy.retry_max {
            let why = "no attempts left, and the last one was cut short: the receiver may have it";
            out.failed += usize::from(row.step(db, "failed", row.attempts, Some(why), now, clock())?);
            continue;
        }
        if (with.held)(&row.candidate) {
            row.step(db, "queued", row.attempts, Some("hold_active: a hold covers this"), now + retry_wait(policy, 1), clock())?;
            continue;
        }
        // The route as the person's policy has it now, not as it was when queued.
        let route = policy.routes.iter().find(|r| r.destination == row.destination && r.url == row.url && r.covers(&row.decision));
        let route = match (route, with.egress.refusal(&row.destination)) {
            (Some(route), None) => route,
            (_, refusal) => {
                let why = refusal.unwrap_or_else(|| "the policy no longer has this route".into());
                out.refused += usize::from(row.step(db, "refused", row.attempts, Some(&why), now, clock())?);
                continue;
            }
        };
        // Claim it: one tick sends one event, however many ticks run.
        let attempt = row.attempts + 1;
        let at = clock();
        if !row.step(db, "sending", attempt, None, at, at)? {
            continue;
        }
        (row.state, row.attempts) = ("sending".into(), attempt);
        // Why it did not go, and whether another try may help.
        let failure = match (with.secret)(&route.secret_env).filter(|s| !s.is_empty()) {
            None => Some((format!("the secret environment variable {} is not set", route.secret_env), true)),
            Some(secret) => {
                let body = payload(route, &row.candidate, &row.decision, attempt, at).to_string();
                let (timestamp, sig) = (at.to_string(), signature(&secret, at, &body));
                let headers = [("x-cpt-event-id", row.id.as_str()), ("x-cpt-timestamp", timestamp.as_str()), ("x-cpt-signature", sig.as_str())];
                match with.transport.post(&route.url, &headers, &body) {
                    Ok(200..=299) => None,
                    Ok(status) => Some((format!("the receiver answered HTTP {status}"), !(400..500).contains(&status) || [408, 429].contains(&status))),
                    Err(why) => Some((why, true)),
                }
            }
        };
        let (state, error, next, count) = match &failure {
            None => ("sent", None, at, &mut out.sent),
            Some((why, true)) if attempt < policy.retry_max => ("queued", Some(why.as_str()), at + retry_wait(policy, attempt), &mut out.retrying),
            Some((why, _)) => ("failed", Some(why.as_str()), at, &mut out.failed),
        };
        *count += usize::from(row.step(db, state, attempt, error, next, clock())?);
    }
    Ok(())
}

fn retry_wait(policy: &PushPolicy, attempt: u32) -> i64 {
    let base = policy.retry_interval_minutes as i64 * 60;
    base.saturating_mul(1i64 << attempt.saturating_sub(1).min(6))
}

/// The newest push rows, newest first, without payloads or secrets.
pub fn newest(db: &dyn Db, limit: usize) -> Result<Vec<Value>, Error> {
    db.query(
        sql("SELECT id, destination, state, attempts, next_attempt_at AS next_attempt_at_unix, last_error, \
             created_at AS created_at_unix, updated_at AS updated_at_unix \
             FROM push ORDER BY created_at DESC, id LIMIT ?1"),
        &[json!(limit)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candidate::Kind;

    #[test]
    fn hmac_matches_the_rfc_4231_vector() {
        // RFC 4231 test case 2.
        assert_eq!(hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn push_is_off_by_default_and_routes_are_checked() {
        assert!(!PushPolicy::default().enabled());
        let ok = json!({ "route": [{ "destination": "moka", "url": "https://example.invalid/hook", "secret_env": "CPT_NOTIFY_SECRET" }] });
        let p = PushPolicy::from_settings(&ok).unwrap();
        assert_eq!(p.routes[0].verdicts, ["batch", "notify"]);
        for bad in [
            json!({ "route": [{ "destination": "moka", "url": "http://example.invalid/hook", "secret_env": "S" }] }),
            json!({ "route": [{ "destination": "moka", "url": "http://localhost:80@example.invalid/hook", "secret_env": "S" }] }),
            json!({ "route": [{ "destination": "moka", "url": "https://x.invalid", "secret_env": "has space" }] }),
            json!({ "route": [{ "destination": "moka", "url": "https://x.invalid", "secret_env": "S", "verdicts": ["silent"] }] }),
            json!({ "route": [{ "destination": "moka", "url": "https://x.invalid", "secret_env": "S", "token": "plain" }] }),
            json!({ "retry_max": 0 }),
        ] {
            assert!(PushPolicy::from_settings(&bad).is_err(), "{bad}");
        }
        let local = json!({ "route": [{ "destination": "moka", "url": "http://127.0.0.1:8787/hook", "secret_env": "S" }] });
        assert!(PushPolicy::from_settings(&local).is_ok());
    }

    fn decision() -> (Candidate, Decision) {
        let candidate = Candidate {
            schema: crate::CANDIDATE_SCHEMA.into(),
            id: "nc-1".into(),
            compartment: "acme".into(),
            kind: Kind::Deadline,
            subject_ref: "a1".into(),
            fact: "due: File".into(),
            outside: None,
            fact_key: "agenda:acme:a1:100".into(),
            deadline_unix: Some(100),
            overdue: false,
            since_unix: None,
            evidence_ref: "agenda:a1".into(),
        };
        let decision = Decision {
            schema: crate::DECISION_SCHEMA.into(),
            candidate_id: "nc-1".into(),
            compartment: "acme".into(),
            kind: Kind::Deadline,
            fact_key: candidate.fact_key.clone(),
            verdict: Verdict::Notify,
            reason_code: "deadline_within_24h".into(),
            reason: "close".into(),
            decided_at_unix: 50,
            policy_ref: "notify.toml#deadline".into(),
            next_review_at_unix: None,
            urgent: false,
            shadow: true,
            delivery_id: None,
        };
        (candidate, decision)
    }

    fn route(url: &str) -> Route {
        Route { destination: "moka".into(), url: url.into(), secret_env: "S".into(), compartments: vec![], verdicts: vec!["batch".into(), "notify".into()] }
    }

    #[test]
    fn the_payload_is_metadata_and_holds_only_words_that_may_leave() {
        let (mut candidate, decision) = decision();
        let route = route("https://example.invalid/hook");
        let body = payload(&route, &candidate, &decision, 2, 60);
        assert_eq!(body["event_id"], event_id(&route, &decision));
        assert!(body.get("fact_key").is_none() && body.get("evidence_ref").is_none());
        assert_eq!(body["fact"], "due: File");
        candidate.fact = "Send? the draft nobody approved".into();
        candidate.outside = Some("a send waits (see cpt queue)".into());
        assert!(!payload(&route, &candidate, &decision, 1, 60).to_string().contains("draft"));
    }

    #[test]
    fn an_event_id_is_one_per_route_notification_and_batched_fact() {
        let (_, notify) = decision();
        let (a, b) = (route("https://example.invalid/a"), route("https://example.invalid/b"));
        assert_ne!(event_id(&a, &notify), event_id(&b, &notify));
        let again = Decision { decided_at_unix: 90_000, ..notify.clone() };
        assert_ne!(event_id(&a, &notify), event_id(&a, &again), "a renotification is news");
        let (batch, later) = (Decision { verdict: Verdict::Batch, ..notify }, Decision { verdict: Verdict::Batch, ..again });
        assert_eq!(event_id(&a, &batch), event_id(&a, &later), "the next tick batches the same item");
    }

    #[test]
    fn egress_needs_the_declaration_and_the_label() {
        let (external, allow) = (BTreeSet::from(["moka".to_owned()]), ["moka".to_owned()]);
        let refusal = |label_allow: &[String], external: &BTreeSet<String>| Egress { compartment: "acme", label_allow, external }.refusal("moka");
        assert!(refusal(&allow, &external).is_none());
        assert!(refusal(&[], &external).is_some());
        assert!(refusal(&allow, &BTreeSet::new()).is_some());
    }
}
