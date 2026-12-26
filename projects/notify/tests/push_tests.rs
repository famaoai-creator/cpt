//! Event push: egress gate, signing, retry and deduplication, against the
//! local store and a mock transport. No network, no real secret.

use cpt_client::local::Local;
use cpt_notify::push::{self, newest, signature, Attempts, Egress, PushOutcome, PushPolicy, Transport};
use cpt_notify::{generate, judge, ledger, Candidate, Context, Decision, FactState, Policy, Sources, Verdict};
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
    PushPolicy::from_settings(&json!({
        "retry_max": 3,
        "retry_interval_minutes": 30,
        "route": [{ "destination": "moka", "url": "https://example.invalid/hook", "secret_env": "CPT_NOTIFY_TEST_SECRET" }]
    }))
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
    Local::new(&ledger::steps())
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

/// The way out as cpt and the environment have it; open unless a test closes it.
struct World {
    allow: Vec<String>,
    external: BTreeSet<String>,
    held: bool,
    secret: Option<String>,
}

impl World {
    fn open() -> World {
        World { allow: vec!["moka".into()], external: ["moka".to_owned()].into(), held: false, secret: Some("test-secret".into()) }
    }
    fn egress(&self) -> Egress<'_> {
        Egress { compartment: "acme", label_allow: &self.allow, external: &self.external }
    }
    fn enqueue(&self, db: &Local, policy: &PushPolicy, (candidate, decision): &(Candidate, Decision), now: i64) -> PushOutcome {
        let mut out = PushOutcome::default();
        push::enqueue(db, policy, candidate, decision, &self.egress(), now, &mut out).unwrap();
        out
    }
    fn attempt(&self, db: &Local, policy: &PushPolicy, transport: &dyn Transport, now: i64) -> PushOutcome {
        let mut out = PushOutcome::default();
        let with = Attempts { egress: self.egress(), held: &|_| self.held, secret: &|_| self.secret.clone(), transport };
        push::attempt_due(db, policy, &with, now, &mut out).unwrap();
        out
    }
}

fn only(db: &Local) -> Value {
    let rows = newest(db, 10).unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    rows[0].clone()
}

#[test]
fn a_decision_is_pushed_once_signed_and_deduplicated() {
    let (db, policy, world) = (store(), policy(), World::open());
    assert_eq!(world.enqueue(&db, &policy, &decision(), NOW).queued, 1);
    // The same decision queued again is the same event, not a second row.
    assert_eq!(world.enqueue(&db, &policy, &decision(), NOW).queued, 0);

    let mock = Mock::new(vec![Ok(204)]);
    assert_eq!(world.attempt(&db, &policy, &mock, NOW).sent, 1);
    let sent = mock.sent.borrow();
    let (url, headers, body) = &sent[0];
    assert_eq!((sent.len(), url.as_str()), (1, "https://example.invalid/hook"));
    let body_json: Value = serde_json::from_str(body).unwrap();
    validate("cpt.notify-push-1.schema.json", &body_json);
    let header = |name: &str| headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).unwrap();
    assert_eq!(header("x-cpt-event-id"), body_json["event_id"].as_str().unwrap());
    assert_eq!(header("x-cpt-signature"), signature("test-secret", header("x-cpt-timestamp").parse().unwrap(), body));
    assert!(!body.contains("test-secret"));

    // Settled: a later tick sends nothing again.
    assert_eq!(world.attempt(&db, &policy, &Mock::new(vec![]), NOW + 3600), PushOutcome::default());
    assert_eq!((&only(&db)["state"], &only(&db)["attempts"]), (&json!("sent"), &json!(1)));
}

#[test]
fn an_item_batched_on_every_tick_is_one_event() {
    let (db, policy, world) = (store(), policy(), World::open());
    let (candidate, mut decision) = decision();
    decision.verdict = Verdict::Batch;
    let mut queued = 0;
    for tick in 0..5 {
        decision.decided_at_unix = NOW + tick * 300;
        queued += world.enqueue(&db, &policy, &(candidate.clone(), decision.clone()), NOW + tick * 300).queued;
    }
    assert_eq!(queued, 1);
}

#[test]
fn egress_refusal_is_recorded_and_never_sent() {
    let (db, policy) = (store(), policy());
    let closed = World { allow: vec![], ..World::open() };
    assert_eq!(closed.enqueue(&db, &policy, &decision(), NOW).refused, 1);
    // Allowed later: the refusal stays final.
    assert_eq!(World::open().attempt(&db, &policy, &Mock::new(vec![]), NOW), PushOutcome::default());
    assert_eq!(only(&db)["state"], "refused");
    assert!(only(&db)["last_error"].as_str().unwrap().contains("does not allow"));
}

#[test]
fn what_the_person_took_away_since_stops_a_queued_event() {
    let mut elsewhere = policy();
    elsewhere.routes[0].url = "https://example.invalid/other".into();
    let mut narrowed = policy();
    narrowed.routes[0].compartments = vec!["other".into()];
    let undeclared = World { external: BTreeSet::new(), ..World::open() };
    for (world, now_policy, why) in
        [(undeclared, policy(), "not declared"), (World::open(), elsewhere, "no longer has this route"), (World::open(), narrowed, "no longer has this route")]
    {
        let db = store();
        World::open().enqueue(&db, &policy(), &decision(), NOW);
        // The mock has no answer: a post would panic.
        assert_eq!(world.attempt(&db, &now_policy, &Mock::new(vec![]), NOW).refused, 1);
        assert!(only(&db)["last_error"].as_str().unwrap().contains(why), "{}", only(&db));
    }
}

#[test]
fn a_hold_postpones_the_push_without_spending_an_attempt() {
    let (db, policy) = (store(), policy());
    let held = World { held: true, ..World::open() };
    World::open().enqueue(&db, &policy, &decision(), NOW);
    assert_eq!(held.attempt(&db, &policy, &Mock::new(vec![]), NOW), PushOutcome::default());
    assert_eq!((&only(&db)["state"], &only(&db)["attempts"]), (&json!("queued"), &json!(0)));
    assert_eq!(World::open().attempt(&db, &policy, &Mock::new(vec![Ok(200)]), NOW + 1800).sent, 1);
}

#[test]
fn failures_retry_with_the_same_event_id_then_stop() {
    let (db, policy, world) = (store(), policy(), World::open());
    world.enqueue(&db, &policy, &decision(), NOW);
    let mock = Mock::new(vec![Err("connection refused".into()), Ok(500), Ok(503)]);
    assert_eq!(world.attempt(&db, &policy, &mock, NOW).retrying, 1);
    // Not due yet.
    assert_eq!(world.attempt(&db, &policy, &mock, NOW + 60), PushOutcome::default());
    assert_eq!(world.attempt(&db, &policy, &mock, NOW + 1800 + 5).retrying, 1);
    assert_eq!(world.attempt(&db, &policy, &mock, NOW + 1800 + 3600 + 10).failed, 1);
    let ids: BTreeSet<String> =
        mock.sent.borrow().iter().map(|(_, headers, _)| headers.iter().find(|(k, _)| k == "x-cpt-event-id").unwrap().1.clone()).collect();
    assert_eq!(ids.len(), 1, "retries carry the same event id");
    assert_eq!((&only(&db)["state"], &only(&db)["attempts"]), (&json!("failed"), &json!(3)));
}

#[test]
fn a_refusal_by_the_receiver_is_final_at_once() {
    let (db, policy, world) = (store(), policy(), World::open());
    world.enqueue(&db, &policy, &decision(), NOW);
    assert_eq!(world.attempt(&db, &policy, &Mock::new(vec![Ok(400)]), NOW).failed, 1);
    assert_eq!(only(&db)["last_error"], "the receiver answered HTTP 400");
}

#[test]
fn ticks_that_stop_while_sending_spend_the_attempts_too() {
    let (db, policy, world) = (store(), policy(), World::open());
    world.enqueue(&db, &policy, &decision(), NOW);
    // A tick claimed it and stopped.
    db.exec(&format!("UPDATE push SET state = 'sending', attempts = 2, claimed_at = {NOW}"));
    assert_eq!(world.attempt(&db, &policy, &Mock::new(vec![]), NOW + 60), PushOutcome::default(), "the claim still stands");
    db.exec(&format!("UPDATE push SET attempts = 3, claimed_at = {NOW}"));
    assert_eq!(world.attempt(&db, &policy, &Mock::new(vec![]), NOW + 600).failed, 1, "no fourth post");
    assert!(only(&db)["last_error"].as_str().unwrap().contains("may have it"));
}

#[test]
fn a_missing_secret_fails_without_sending() {
    let (db, policy) = (store(), policy());
    let world = World { secret: None, ..World::open() };
    world.enqueue(&db, &policy, &decision(), NOW);
    assert_eq!(world.attempt(&db, &policy, &Mock::new(vec![]), NOW).retrying, 1);
    assert!(only(&db)["last_error"].as_str().unwrap().contains("CPT_NOTIFY_TEST_SECRET"));
}

#[test]
fn silent_decisions_and_uncovered_ones_are_not_queued() {
    let (db, world) = (store(), World::open());
    let (candidate, mut silent) = decision();
    silent.verdict = Verdict::Silent;
    assert_eq!(world.enqueue(&db, &policy(), &(candidate, silent), NOW), PushOutcome::default());
    let mut narrow = policy();
    narrow.routes[0].compartments = vec!["other".into()];
    assert_eq!(world.enqueue(&db, &narrow, &decision(), NOW), PushOutcome::default());
    let mut batch_only = policy();
    batch_only.routes[0].verdicts = vec!["batch".into()];
    assert_eq!(world.enqueue(&db, &batch_only, &decision(), NOW), PushOutcome::default());
}
