//! Event push: egress gate, signing, retry and deduplication, against the
//! local store and a mock transport. No network, no real secret.

use cpt_client::local::Local;
use cpt_client::Db;
use cpt_notify::push::{attempt_due, enqueue, newest, payload, signature, steps, PushPolicy, Route, Transport};
use cpt_notify::{generate, judge, ledger, Context, FactState, Policy, Sources, Verdict};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;

const NOW: i64 = 12 * 3600 - 9 * 3600 + 86_400 * 20_000; // local noon, +09:00

fn validate(schema_file: &str, value: &Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("schemas").join(schema_file);
    let schema: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let errors: Vec<String> = validator.iter_errors(value).map(|e| e.to_string()).collect();
    assert!(errors.is_empty(), "{schema_file}: {errors:?} for {value}");
}

fn policy() -> PushPolicy {
    PushPolicy::from_settings(Some(&json!({
        "retry_max": 3,
        "retry_interval_minutes": 30,
        "route": [{ "destination": "moka", "url": "https://example.invalid/hook", "secret_env": "CPT_NOTIFY_TEST_SECRET" }]
    })))
    .unwrap()
}

fn decision() -> (cpt_notify::Candidate, cpt_notify::Decision) {
    let loops = vec![json!({ "name": "digest", "compartment": "acme", "stalled": "no run", "record": { "finished_at": NOW - 3600 } })];
    let (candidates, _) = generate(&Sources { loops: &loops, ..Default::default() }, &[], &Policy::default(), NOW);
    let decision = judge(&candidates[0], &Policy::default(), &FactState::default(), &Context { now_unix: NOW, ..Default::default() });
    assert_eq!(decision.verdict, Verdict::Notify);
    (candidates.into_iter().next().unwrap(), decision)
}

fn store() -> Local {
    let db = Local::new(&ledger::steps());
    db.migrate(&steps()).unwrap();
    db
}

struct Mock {
    answers: RefCell<Vec<Result<u16, String>>>,
    sent: RefCell<Vec<Sent>>,
}

type Sent = (String, Vec<(String, String)>, String);

impl Mock {
    fn new(answers: Vec<Result<u16, String>>) -> Mock {
        Mock { answers: RefCell::new(answers), sent: RefCell::new(Vec::new()) }
    }
}

impl Transport for Mock {
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &str) -> Result<u16, String> {
        self.sent.borrow_mut().push((url.to_owned(), headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body.to_owned()));
        self.answers.borrow_mut().remove(0)
    }
}

fn external() -> BTreeSet<String> {
    ["moka".to_owned()].into()
}

#[test]
fn a_decision_is_pushed_once_signed_and_deduplicated() {
    let db = store();
    let (candidate, decision) = decision();
    let policy = policy();
    let allow = vec!["moka".to_owned()];
    let first = enqueue(&db, &policy, &candidate, &decision, &allow, &external(), NOW).unwrap();
    assert_eq!(first.queued, 1);
    // The same decision queued again is the same event, not a second row.
    let again = enqueue(&db, &policy, &candidate, &decision, &allow, &external(), NOW).unwrap();
    assert_eq!(again.queued, 0);

    let mock = Mock::new(vec![Ok(204)]);
    let out = attempt_due(&db, &policy, &|_| None, &|_| Some("test-secret".into()), &mock, NOW).unwrap();
    assert_eq!(out.sent, 1);
    let sent = mock.sent.borrow();
    assert_eq!(sent.len(), 1);
    let (url, headers, body) = &sent[0];
    assert_eq!(url, "https://example.invalid/hook");
    let body_json: Value = serde_json::from_str(body).unwrap();
    validate("cpt.notify-push-1.schema.json", &body_json);
    let header = |name: &str| headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).unwrap();
    assert_eq!(header("x-cpt-event-id"), body_json["event_id"].as_str().unwrap());
    assert_eq!(header("x-cpt-signature"), signature("test-secret", NOW, body));
    assert!(!body.contains("test-secret"));

    // Settled: a later tick sends nothing again.
    let mock = Mock::new(vec![]);
    let out = attempt_due(&db, &policy, &|_| None, &|_| Some("test-secret".into()), &mock, NOW + 3600).unwrap();
    assert_eq!(out, Default::default());
    let rows = newest(&db, 10).unwrap();
    assert_eq!(rows[0]["state"], "sent");
    assert_eq!(rows[0]["attempts"], 1);
}

#[test]
fn egress_refusal_is_recorded_and_never_sent() {
    let db = store();
    let (candidate, decision) = decision();
    let policy = policy();
    // The label does not allow the destination.
    let out = enqueue(&db, &policy, &candidate, &decision, &[], &external(), NOW).unwrap();
    assert_eq!(out.refused, 1);
    let mock = Mock::new(vec![]);
    let out = attempt_due(&db, &policy, &|_| None, &|_| Some("s".into()), &mock, NOW).unwrap();
    assert_eq!(out.sent, 0);
    let rows = newest(&db, 10).unwrap();
    assert_eq!(rows[0]["state"], "refused");
    assert!(rows[0]["last_error"].as_str().unwrap().contains("does not allow"));
}

#[test]
fn egress_is_rechecked_at_attempt_time() {
    let db = store();
    let (candidate, decision) = decision();
    let policy = policy();
    enqueue(&db, &policy, &candidate, &decision, &["moka".into()], &external(), NOW).unwrap();
    // The declaration was removed between enqueue and attempt.
    let mock = Mock::new(vec![]);
    let gate = |_: &str| Some("destination \"moka\" is not declared".to_owned());
    let out = attempt_due(&db, &policy, &gate, &|_| Some("s".into()), &mock, NOW).unwrap();
    assert_eq!(out.refused, 1);
    assert!(mock.sent.borrow().is_empty());
}

#[test]
fn failures_retry_with_the_same_event_id_then_stop() {
    let db = store();
    let (candidate, decision) = decision();
    let policy = policy();
    enqueue(&db, &policy, &candidate, &decision, &["moka".into()], &external(), NOW).unwrap();

    let mock = Mock::new(vec![Err("connection refused".into()), Ok(500), Ok(400)]);
    let secret = |_: &str| Some("s".to_owned());
    let out = attempt_due(&db, &policy, &|_| None, &secret, &mock, NOW).unwrap();
    assert_eq!(out.retrying, 1);
    // Not due yet.
    let out = attempt_due(&db, &policy, &|_| None, &secret, &mock, NOW + 60).unwrap();
    assert_eq!(out, Default::default());
    let out = attempt_due(&db, &policy, &|_| None, &secret, &mock, NOW + 1800).unwrap();
    assert_eq!(out.retrying, 1);
    // Third attempt: HTTP 400 is final even though it is the last anyway.
    let out = attempt_due(&db, &policy, &|_| None, &secret, &mock, NOW + 1800 + 3600).unwrap();
    assert_eq!(out.failed, 1);
    let ids: BTreeSet<String> =
        mock.sent.borrow().iter().map(|(_, headers, _)| headers.iter().find(|(k, _)| k == "x-cpt-event-id").unwrap().1.clone()).collect();
    assert_eq!(ids.len(), 1, "retries carry the same event id");
    let rows = newest(&db, 10).unwrap();
    assert_eq!(rows[0]["state"], "failed");
    assert_eq!(rows[0]["attempts"], 3);
}

#[test]
fn a_missing_secret_fails_without_sending() {
    let db = store();
    let (candidate, decision) = decision();
    let policy = policy();
    enqueue(&db, &policy, &candidate, &decision, &["moka".into()], &external(), NOW).unwrap();
    let mock = Mock::new(vec![]);
    let out = attempt_due(&db, &policy, &|_| None, &|_| None, &mock, NOW).unwrap();
    assert_eq!(out.retrying, 1);
    assert!(mock.sent.borrow().is_empty());
    let rows = newest(&db, 10).unwrap();
    assert!(rows[0]["last_error"].as_str().unwrap().contains("CPT_NOTIFY_TEST_SECRET"));
}

#[test]
fn silent_decisions_and_uncovered_verdicts_are_not_queued() {
    let db = store();
    let (candidate, mut decision) = decision();
    decision.verdict = Verdict::Silent;
    let out = enqueue(&db, &policy(), &candidate, &decision, &["moka".into()], &external(), NOW).unwrap();
    assert_eq!(out, Default::default());

    let route = Route {
        destination: "moka".into(),
        url: "https://example.invalid/hook".into(),
        secret_env: "S".into(),
        compartments: vec!["other".into()],
        verdicts: vec!["notify".into()],
    };
    let narrow = PushPolicy { routes: vec![route], ..Default::default() };
    let (_, decision) = self::decision();
    let out = enqueue(&db, &narrow, &candidate, &decision, &["moka".into()], &external(), NOW).unwrap();
    assert_eq!(out, Default::default());
    // The payload builder itself stays metadata-only.
    let body = payload(&narrow.routes[0], &candidate, &decision, 1, NOW);
    validate("cpt.notify-push-1.schema.json", &body);
}
