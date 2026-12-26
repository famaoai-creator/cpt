//! Event push: `notify` and `batch` decisions, pushed to an external support
//! agent over a signed HTTPS webhook. Off unless the person writes a
//! `[[push.route]]` in `<config>/ext/notify.toml` and accepts it.
//!
//! A route names a destination. The destination must be declared in
//! `connections.toml` as `kind = "external"` (PR #254) and the compartment's
//! label must allow that name; both are rechecked at enqueue and at every
//! attempt, so removing either stops the push. The payload is the decision's
//! metadata and one-line fact — the same summary the operator sees — never
//! compartment contents, and never a fact the candidate itself withheld.
//!
//! Each event has a stable id (the receiver deduplicates on it), is signed
//! with HMAC-SHA256 over `<timestamp>.<body>` using a secret named by
//! environment variable (never written in the policy file), and is retried a
//! bounded number of times from the ledger (`push` table in the compartment's
//! store scope). A refusal (egress) is recorded with its reason and never
//! retried; a final failure is recorded too.

use crate::candidate::{Candidate, Decision, Verdict};
use cpt_client::{Db, Error, Sql, Statement};
use serde_json::{json, Value};
use std::collections::BTreeSet;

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

fn url_ok(url: &str) -> bool {
    // HTTPS, or plain HTTP to this machine only (a local receiver).
    if let Some(rest) = url.strip_prefix("https://") {
        return !rest.is_empty() && !rest.starts_with('/') && !url.contains(char::is_whitespace);
    }
    ["http://127.0.0.1", "http://[::1]", "http://localhost"]
        .iter()
        .any(|host| url.strip_prefix(host).is_some_and(|rest| rest.is_empty() || rest.starts_with(':') || rest.starts_with('/')))
        && !url.contains(char::is_whitespace)
}

impl PushPolicy {
    /// Parse the `[push]` table of the settings. Absent: push is off.
    /// Unknown keys are refused, as everywhere in the policy.
    pub fn from_settings(v: Option<&Value>) -> Result<PushPolicy, String> {
        let mut p = PushPolicy::default();
        let Some(v) = v else { return Ok(p) };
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
            if !url_ok(url) {
                return Err(format!("notify settings: push.route.url {url:?}: https://... (http only to this machine)"));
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

/// The egress gate for one event: the destination is declared external and
/// the compartment's label allows it. `None`: it may go.
pub fn egress_refusal(route: &Route, compartment: &str, label_allow: &[String], external: &BTreeSet<String>) -> Option<String> {
    if !external.contains(&route.destination) {
        return Some(format!("destination {:?} is not declared kind = \"external\" in connections.toml", route.destination));
    }
    if !label_allow.iter().any(|a| a == &route.destination) {
        return Some(format!("the label of {compartment} does not allow {:?}", route.destination));
    }
    None
}

/// The stable id of one decision's event to one destination. The receiver
/// deduplicates on it; a retry carries the same id.
pub fn event_id(destination: &str, decision: &Decision) -> String {
    let key = format!("{destination}\n{}\n{}\n{}", decision.fact_key, decision.verdict.as_str(), decision.decided_at_unix);
    format!("np-{}", &cpt_client::sha256_hex(key.as_bytes())[..32])
}

/// The payload: decision metadata and the candidate's one-line fact. No
/// compartment contents, no fact_key (it names subjects), no evidence text.
pub fn payload(route: &Route, candidate: &Candidate, decision: &Decision, attempt: u32, sent_at_unix: i64) -> Value {
    json!({
        "schema": PUSH_SCHEMA,
        "event_id": event_id(&route.destination, decision),
        "destination": route.destination,
        "attempt": attempt,
        "sent_at_unix": sent_at_unix,
        "compartment": decision.compartment,
        "kind": decision.kind,
        "verdict": decision.verdict,
        "reason_code": decision.reason_code,
        "reason": decision.reason,
        "fact": candidate.fact,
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

/// The push table, as the store's second migration step. Kept apart from
/// `ledger::steps` so the two can grow independently.
pub fn steps() -> Vec<(i64, Sql)> {
    vec![(
        2,
        Sql::same(
            "CREATE TABLE push (id TEXT PRIMARY KEY, destination TEXT NOT NULL, url TEXT NOT NULL, secret_env TEXT NOT NULL, \
             state TEXT NOT NULL, attempts BIGINT NOT NULL, next_attempt_at BIGINT NOT NULL, claimed_at BIGINT, \
             last_error TEXT, payload TEXT NOT NULL, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL);\
             CREATE INDEX push_due ON push (state, next_attempt_at);",
        ),
    )]
}

#[derive(Debug, Default, Clone, PartialEq)]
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
#[allow(clippy::too_many_arguments)]
pub fn enqueue(
    db: &dyn Db,
    policy: &PushPolicy,
    candidate: &Candidate,
    decision: &Decision,
    label_allow: &[String],
    external: &BTreeSet<String>,
    now: i64,
) -> Result<PushOutcome, Error> {
    let mut out = PushOutcome::default();
    if decision.verdict == Verdict::Silent {
        return Ok(out);
    }
    for route in &policy.routes {
        if !route.verdicts.iter().any(|v| v == decision.verdict.as_str()) {
            continue;
        }
        if !route.compartments.is_empty() && !route.compartments.iter().any(|c| c == &decision.compartment) {
            continue;
        }
        let id = event_id(&route.destination, decision);
        let refusal = egress_refusal(route, &decision.compartment, label_allow, external);
        let (state, error) = match &refusal {
            Some(why) => ("refused", Some(why.clone())),
            None => ("queued", None),
        };
        let body = payload(route, candidate, decision, 1, now).to_string();
        let tx = db.tx(&[Statement::new(sql(
            "INSERT INTO push (id, destination, url, secret_env, state, attempts, next_attempt_at, claimed_at, last_error, payload, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, NULL, ?7, ?8, ?6, ?6) ON CONFLICT (id) DO NOTHING",
        ))
        .param(id.as_str())
        .param(route.destination.as_str())
        .param(route.url.as_str())
        .param(route.secret_env.as_str())
        .param(state)
        .param(now)
        .param(json!(error))
        .param(body)
        .changed(1)])?;
        // Not committed: the same event was already queued (or refused).
        if tx.committed {
            if refusal.is_some() {
                out.refused += 1;
            } else {
                out.queued += 1;
            }
        }
    }
    Ok(out)
}

/// Attempt every due event in one compartment's store, oldest first, up to a
/// bound. Egress is rechecked per attempt through `gate` (destination ->
/// refusal), so a label or declaration removed since enqueue stops the push.
/// `secret` resolves a route's secret by its environment variable name.
pub fn attempt_due(
    db: &dyn Db,
    policy: &PushPolicy,
    gate: &dyn Fn(&str) -> Option<String>,
    secret: &dyn Fn(&str) -> Option<String>,
    transport: &dyn Transport,
    now: i64,
) -> Result<PushOutcome, Error> {
    let mut out = PushOutcome::default();
    let due = db.query(
        sql("SELECT id, destination, url, secret_env, attempts, payload FROM push \
             WHERE (state = 'queued' AND next_attempt_at <= ?1) OR (state = 'sending' AND claimed_at <= ?2) \
             ORDER BY created_at, id LIMIT ?3"),
        &[json!(now), json!(now - CLAIM_STALE_SECONDS), json!(MAX_ATTEMPTS_PER_TICK)],
    )?;
    for row in due {
        let (id, destination, url, secret_env) = (
            row["id"].as_str().unwrap_or_default().to_owned(),
            row["destination"].as_str().unwrap_or_default().to_owned(),
            row["url"].as_str().unwrap_or_default().to_owned(),
            row["secret_env"].as_str().unwrap_or_default().to_owned(),
        );
        let attempts = row["attempts"].as_u64().unwrap_or(0) as u32;
        // Claim it: one tick sends one event, however many ticks run.
        let claim = db.tx(&[Statement::new(sql("UPDATE push SET state = 'sending', claimed_at = ?2, attempts = attempts + 1, updated_at = ?2 \
             WHERE id = ?1 AND ((state = 'queued' AND next_attempt_at <= ?2) OR (state = 'sending' AND claimed_at <= ?3))"))
        .param(id.as_str())
        .param(now)
        .param(now - CLAIM_STALE_SECONDS)
        .changed(1)])?;
        if !claim.committed {
            continue;
        }
        let attempt = attempts + 1;
        let settle = |state: &str, error: Option<String>, next: i64| -> Result<(), Error> {
            db.tx(&[Statement::new(sql(
                "UPDATE push SET state = ?2, last_error = ?3, next_attempt_at = ?4, claimed_at = NULL, updated_at = ?5 WHERE id = ?1",
            ))
            .param(id.as_str())
            .param(state)
            .param(json!(error))
            .param(next)
            .param(now)])?;
            Ok(())
        };
        if let Some(why) = gate(&destination) {
            settle("refused", Some(why), now)?;
            out.refused += 1;
            continue;
        }
        let Some(secret) = secret(&secret_env).filter(|s| !s.is_empty()) else {
            // Not the receiver's fault and not retryable by waiting alone:
            // count it as a failed attempt, so the bound still ends it.
            let why = format!("the secret environment variable {secret_env} is not set");
            if attempt >= policy.retry_max {
                settle("failed", Some(why), now)?;
                out.failed += 1;
            } else {
                settle("queued", Some(why), now + retry_wait(policy, attempt))?;
                out.retrying += 1;
            }
            continue;
        };
        // The stored payload carries attempt 1 and the enqueue time; restamp
        // both for this attempt. The event id does not change.
        let mut body: Value = serde_json::from_str(row["payload"].as_str().unwrap_or_default()).unwrap_or_else(|_| json!({}));
        body["attempt"] = json!(attempt);
        body["sent_at_unix"] = json!(now);
        let body = body.to_string();
        let sig = signature(&secret, now, &body);
        let timestamp = now.to_string();
        let headers = [("x-cpt-event-id", id.as_str()), ("x-cpt-timestamp", timestamp.as_str()), ("x-cpt-signature", sig.as_str())];
        match transport.post(&url, &headers, &body) {
            Ok(status) if (200..300).contains(&status) => {
                settle("sent", None, now)?;
                out.sent += 1;
            }
            Ok(status) => {
                let why = format!("the receiver answered HTTP {status}");
                if attempt >= policy.retry_max || (400..500).contains(&status) && status != 408 && status != 429 {
                    settle("failed", Some(why), now)?;
                    out.failed += 1;
                } else {
                    settle("queued", Some(why), now + retry_wait(policy, attempt))?;
                    out.retrying += 1;
                }
            }
            Err(why) => {
                if attempt >= policy.retry_max {
                    settle("failed", Some(why), now)?;
                    out.failed += 1;
                } else {
                    settle("queued", Some(why), now + retry_wait(policy, attempt))?;
                    out.retrying += 1;
                }
            }
        }
    }
    // Settled rows are kept for a while, then forgotten.
    let clock = now.min(cpt_client::now_unix());
    db.tx(&[Statement::new(sql("DELETE FROM push WHERE state IN ('sent', 'failed', 'refused') AND updated_at < ?1")).param(clock - KEEP_PUSH)])?;
    Ok(out)
}

fn retry_wait(policy: &PushPolicy, attempt: u32) -> i64 {
    let base = policy.retry_interval_minutes as i64 * 60;
    base.saturating_mul(1i64 << attempt.saturating_sub(1).min(6))
}

/// The newest push rows, newest first, without payloads or secrets.
pub fn newest(db: &dyn Db, limit: usize) -> Result<Vec<Value>, Error> {
    db.query(
        sql("SELECT id, destination, state, attempts, next_attempt_at, last_error, created_at, updated_at \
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
        assert!(!PushPolicy::from_settings(None).unwrap().enabled());
        let ok = json!({ "route": [{ "destination": "moka", "url": "https://example.invalid/hook", "secret_env": "CPT_NOTIFY_SECRET" }] });
        let p = PushPolicy::from_settings(Some(&ok)).unwrap();
        assert_eq!(p.routes[0].verdicts, ["batch", "notify"]);
        for bad in [
            json!({ "route": [{ "destination": "moka", "url": "http://example.invalid/hook", "secret_env": "S" }] }),
            json!({ "route": [{ "destination": "moka", "url": "https://x.invalid", "secret_env": "has space" }] }),
            json!({ "route": [{ "destination": "moka", "url": "https://x.invalid", "secret_env": "S", "verdicts": ["silent"] }] }),
            json!({ "route": [{ "destination": "moka", "url": "https://x.invalid", "secret_env": "S", "token": "plain" }] }),
            json!({ "retry_max": 0 }),
        ] {
            assert!(PushPolicy::from_settings(Some(&bad)).is_err(), "{bad}");
        }
        let local = json!({ "route": [{ "destination": "moka", "url": "http://127.0.0.1:8787/hook", "secret_env": "S" }] });
        assert!(PushPolicy::from_settings(Some(&local)).is_ok());
    }

    fn decision() -> (Candidate, Decision) {
        let candidate = Candidate {
            schema: crate::CANDIDATE_SCHEMA.into(),
            id: "nc-1".into(),
            compartment: "acme".into(),
            kind: Kind::Deadline,
            subject_ref: "a1".into(),
            fact: "due: File".into(),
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
        };
        (candidate, decision)
    }

    #[test]
    fn the_payload_is_metadata_and_the_id_is_stable() {
        let (candidate, decision) = decision();
        let route = Route {
            destination: "moka".into(),
            url: "https://example.invalid/hook".into(),
            secret_env: "S".into(),
            compartments: vec![],
            verdicts: vec!["notify".into()],
        };
        let body = payload(&route, &candidate, &decision, 2, 60);
        assert_eq!(body["event_id"], event_id("moka", &decision));
        assert!(body.get("fact_key").is_none() && body.get("evidence_ref").is_none());
        assert_eq!(body["fact"], "due: File");
    }

    #[test]
    fn egress_needs_the_declaration_and_the_label() {
        let route = Route {
            destination: "moka".into(),
            url: "https://example.invalid/hook".into(),
            secret_env: "S".into(),
            compartments: vec![],
            verdicts: vec!["notify".into()],
        };
        let external: BTreeSet<String> = ["moka".to_owned()].into();
        assert!(egress_refusal(&route, "acme", &["moka".into()], &external).is_none());
        assert!(egress_refusal(&route, "acme", &[], &external).is_some());
        assert!(egress_refusal(&route, "acme", &["moka".into()], &BTreeSet::new()).is_some());
    }
}
