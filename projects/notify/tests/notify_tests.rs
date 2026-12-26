//! The schemas in `projects/notify/schemas/` take what the library writes,
//! and a full judgment round stays quiet-leaning and deduplicated.

use cpt_client::local::Local;
use cpt_client::{Db, Error, Sql, Statement, Tx};
use cpt_notify::round::{run, Stores};
use cpt_notify::{generate, judge, ledger, Candidate, Context, FactState, Policy, Sources, Verdict};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn schema(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("schemas").join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn validate(schema_file: &str, value: &Value) {
    let validator = jsonschema::validator_for(&schema(schema_file)).unwrap();
    let errors: Vec<String> = validator.iter_errors(value).map(|e| e.to_string()).collect();
    assert!(errors.is_empty(), "{schema_file}: {errors:?} for {value}");
}

#[test]
fn candidates_and_decisions_validate_against_their_schemas() {
    let now = 1_800_000_000;
    let queue = vec![
        json!({ "id": "q1", "compartment": "acme", "kind": "work", "decision": "review", "subject": "w1", "title": "Accept?", "created": now - 90_000, "from": "agent", "state": "open" }),
    ];
    let agenda =
        vec![json!({ "id": "a1", "compartment": "acme", "kind": "due", "title": "File", "start_unix": now + 3600, "state": "open", "overdue": false })];
    let policy = Policy::default();
    let (candidates, _) = generate(&Sources { queue: &queue, agenda: &agenda, loops: &[] }, &[], &policy, now);
    assert_eq!(candidates.len(), 2);
    for candidate in &candidates {
        validate("cpt.notify-candidate-1.schema.json", &serde_json::to_value(candidate).unwrap());
        let ctx = Context { now_unix: now, ..Default::default() };
        let decision = judge(candidate, &policy, &FactState::default(), &ctx);
        validate("cpt.notify-decision-1.schema.json", &serde_json::to_value(&decision).unwrap());
        assert!(decision.shadow, "shadow decisions are never sent");
    }
}

#[test]
fn a_second_round_over_the_same_state_stays_silent() {
    // Local noon under the default +09:00 offset, so quiet hours do not
    // interfere with what this test is about: deduplication.
    let now = 12 * 3600 - 9 * 3600 + 86_400 * 20_000;
    let loops = vec![json!({ "name": "digest", "compartment": "acme", "stalled": "no run", "record": { "finished_at": now - 3600 } })];
    let policy = Policy::default();
    let (candidates, _) = generate(&Sources { queue: &[], agenda: &[], loops: &loops }, &[], &policy, now);
    assert_eq!(candidates.len(), 1);
    let ctx = Context { now_unix: now, ..Default::default() };
    let first = judge(&candidates[0], &policy, &FactState::default(), &ctx);
    assert_eq!(first.verdict, Verdict::Notify);
    let ledger = FactState { last_notified_at_unix: Some(now), notify_count: 1, rev: 1 };
    let second = judge(&candidates[0], &policy, &ledger, &Context { now_unix: now + 3600, ..Default::default() });
    assert_eq!(second.verdict, Verdict::Silent);
    assert_eq!(second.reason_code, "already_notified");
}

// ------------------------------------------------ rounds over the ledger

/// Local noon under the default +09:00 offset.
const NOON: i64 = 12 * 3600 - 9 * 3600 + 86_400 * 20_000;

/// A store that lets a test act between a round's steps: `before` runs once,
/// before the next transaction.
struct Shared<'a> {
    db: &'a Local,
    before: RefCell<Option<Box<dyn FnOnce() + 'a>>>,
}

impl<'a> Shared<'a> {
    fn new(db: &'a Local) -> Shared<'a> {
        Shared { db, before: RefCell::new(None) }
    }
}

impl Db for Shared<'_> {
    fn migrate(&self, steps: &[(i64, Sql)]) -> Result<Vec<i64>, Error> {
        self.db.migrate(steps)
    }
    fn query(&self, sql: Sql, params: &[Value]) -> Result<Vec<Value>, Error> {
        self.db.query(sql, params)
    }
    fn tx(&self, statements: &[Statement]) -> Result<Tx, Error> {
        let before = self.before.borrow_mut().take();
        if let Some(f) = before {
            f();
        }
        self.db.tx(statements)
    }
}

fn stores<'a>(acme: &'a Local, operator: Option<&'a Local>) -> Stores<Shared<'a>> {
    Stores { compartments: BTreeMap::from([("acme".to_owned(), Shared::new(acme))]), operator: operator.map(Shared::new) }
}

fn stalled(names: &[&str]) -> Vec<Candidate> {
    let loops: Vec<Value> = names.iter().map(|n| json!({ "name": n, "compartment": "acme", "stalled": "no run", "record": { "ok_at": 5 } })).collect();
    generate(&Sources { loops: &loops, ..Default::default() }, &[], &Policy::default(), NOON).0
}

fn overdue(n: usize) -> Vec<Candidate> {
    let agenda: Vec<Value> = (0..n)
        .map(|i| json!({ "id": format!("a{i}"), "compartment": "acme", "kind": "due", "title": "T", "start_unix": 5, "state": "open", "overdue": true }))
        .collect();
    generate(&Sources { agenda: &agenda, ..Default::default() }, &[], &Policy::default(), NOON).0
}

fn tick(candidates: &[Candidate], stores: &Stores<Shared<'_>>, now: i64) -> Vec<String> {
    let round = run(candidates, &Policy::default(), &|_| false, stores, now, true).unwrap();
    assert!(round.failed.is_empty(), "{:?}", round.failed);
    round.decisions.into_iter().map(|d| d.reason_code).collect()
}

fn new_db() -> Local {
    Local::new(&ledger::steps())
}

#[test]
fn a_round_records_and_the_next_one_stays_silent() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let c = stalled(&["digest"]);
    // Judging without recording leaves nothing.
    assert_eq!(run(&c, &Policy::default(), &|_| false, &s, NOON, false).unwrap().decisions[0].verdict, Verdict::Notify);
    assert_eq!(acme.value("SELECT COUNT(*) FROM decision"), 0);
    assert_eq!(tick(&c, &s, NOON), ["loop_stalled"]);
    assert_eq!(tick(&c, &s, NOON + 60), ["already_notified"]);
    assert_eq!(tick(&c, &s, NOON + 86_400), ["loop_stalled"]);
    let newest = ledger::newest(&s.compartments["acme"], 2).unwrap();
    assert_eq!(newest.iter().map(|d| d["decided_at_unix"].as_i64().unwrap()).collect::<Vec<_>>(), [NOON + 86_400, NOON + 60]);
}

#[test]
fn the_daily_limit_counts_what_is_not_urgent_with_or_without_the_operator_scope() {
    for with_operator in [true, false] {
        let (acme, operator) = (new_db(), new_db());
        let s = stores(&acme, with_operator.then_some(&operator));
        assert_eq!(tick(&overdue(5), &s, NOON), ["deadline_overdue"; 5]);
        assert_eq!(tick(&stalled(&["a", "b"]), &s, NOON), ["loop_stalled"; 2], "overdue deadlines took no place");
        assert_eq!(tick(&stalled(&["c", "d"]), &s, NOON + 60), ["loop_stalled", "rate_limited"]);
        assert_eq!(tick(&stalled(&["d"]), &s, NOON + 86_400), ["loop_stalled"], "a day later there is room");
    }
}

#[test]
fn a_tick_that_runs_meanwhile_neither_notifies_twice_nor_loses_a_count() {
    let c = stalled(&["digest"]);
    let (acme, operator) = (new_db(), new_db());
    // The other tick runs whole after this one judged, before it writes the fact.
    let s = stores(&acme, Some(&operator));
    *s.compartments["acme"].before.borrow_mut() = Some(Box::new(|| {
        assert_eq!(tick(&c, &stores(&acme, Some(&operator)), NOON), ["loop_stalled"]);
    }));
    assert_eq!(tick(&c, &s, NOON), ["already_notified"]);
    assert_eq!(acme.value("SELECT notify_count FROM fact"), 1);
    assert_eq!(operator.value("SELECT COUNT(*) FROM sent"), 1);

    // The other tick takes the last places after this one counted them.
    let (acme, other, operator) = (new_db(), new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    *s.operator.as_ref().unwrap().before.borrow_mut() = Some(Box::new(|| {
        assert_eq!(tick(&stalled(&["x", "y", "z"]), &stores(&other, Some(&operator)), NOON), ["loop_stalled"; 3]);
    }));
    assert_eq!(tick(&c, &s, NOON), ["rate_limited"]);
}

#[test]
fn a_store_that_fails_leaves_nothing_half_recorded_and_the_next_tick_goes_on() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let c = stalled(&["a", "b", "c"]);
    acme.exec("CREATE TRIGGER full BEFORE INSERT ON decision WHEN (SELECT COUNT(*) FROM decision) = 2 BEGIN SELECT RAISE(ABORT, 'disk full'); END");
    let round = run(&c, &Policy::default(), &|_| false, &s, NOON, true).unwrap();
    assert!(round.decisions.is_empty() && round.failed.len() == 1 && round.failed[0].0 == "acme", "{round:?}");
    assert_eq!(acme.value("SELECT COUNT(*) FROM fact"), 0);
    acme.exec("DROP TRIGGER full");
    // The places the failed tick took are the same notifications', not further ones.
    assert_eq!(tick(&c, &s, NOON + 60), ["loop_stalled"; 3]);
}

#[test]
fn old_decisions_are_forgotten() {
    let acme = new_db();
    let s = stores(&acme, None);
    let c = stalled(&["digest"]);
    tick(&c, &s, NOON);
    tick(&c, &s, NOON + ledger::KEEP_DECISIONS + 1);
    assert_eq!(acme.value("SELECT COUNT(*) FROM decision"), 1);
    assert_eq!(acme.value("SELECT notify_count FROM fact"), 2, "the fact is remembered");
}

// ------------------------------------------------ the outlet

use cpt_notify::outlet::{process, Handed, SendError, Sender};
use cpt_notify::{Outlet, Route};
use std::collections::BTreeSet;

fn live_policy() -> Policy {
    Policy {
        outlet: Outlet {
            live: true,
            retry_max: 2,
            retry_interval_minutes: 30,
            routes: BTreeMap::from([("acme".to_owned(), Route { compartment: "acme".into(), channel: "ops".into(), to: "room".into() })]),
        },
        ..Policy::default()
    }
}

#[derive(Default)]
struct FakeSender {
    calls: RefCell<Vec<(String, String, String, String)>>,
    delivered: bool,
    fail: Option<SendError>,
    pending: RefCell<BTreeSet<String>>,
}

impl Sender for FakeSender {
    fn send(&self, compartment: &str, channel: &str, to: &str, text: &str) -> Result<Handed, SendError> {
        self.calls.borrow_mut().push((compartment.into(), channel.into(), to.into(), text.into()));
        if let Some(e) = &self.fail {
            return Err(e.clone());
        }
        let envelope = format!("s-{}", self.calls.borrow().len());
        if !self.delivered {
            self.pending.borrow_mut().insert(envelope.clone());
        }
        Ok(Handed { envelope, delivered: self.delivered, by: None, waits_for: (!self.delivered).then(|| "the person or a rule".into()) })
    }
    fn pending(&self, _compartment: &str) -> Result<BTreeSet<String>, SendError> {
        Ok(self.pending.borrow().clone())
    }
}

fn live_tick(candidates: &[Candidate], stores: &Stores<Shared<'_>>, policy: &Policy, now: i64) -> Vec<cpt_notify::Decision> {
    let round = run(candidates, policy, &|_| false, stores, now, true).unwrap();
    assert!(round.failed.is_empty(), "{:?}", round.failed);
    round.decisions
}

fn hand(stores: &Stores<Shared<'_>>, policy: &Policy, sender: &FakeSender, candidates: &[Candidate], now: i64) -> Vec<cpt_notify::outlet::Outcome> {
    let current: BTreeSet<String> = candidates.iter().map(|c| c.fact_key.clone()).collect();
    process(stores, &["acme".to_owned()], policy, sender, Some(&current), &|_| false, now).unwrap()
}

#[test]
fn a_live_notify_is_queued_with_its_decision_and_handed_once() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = live_policy();
    let c = stalled(&["digest"]);
    let decisions = live_tick(&c, &s, &policy, NOON);
    assert!(!decisions[0].shadow && decisions[0].delivery_id.is_some());
    assert_eq!(acme.value("SELECT COUNT(*) FROM delivery WHERE state = 'queued'"), 1, "queued in the decision's transaction");

    let sender = FakeSender { delivered: true, ..Default::default() };
    let outcomes = hand(&s, &policy, &sender, &c, NOON);
    assert_eq!(outcomes.len(), 1);
    assert_eq!((outcomes[0].state.as_str(), outcomes[0].channel.as_deref(), outcomes[0].destination.as_deref()), ("delivered", Some("ops"), Some("room")));
    let calls = sender.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].3.contains("loop stalled: digest") && calls[0].3.contains("Why now:"), "{}", calls[0].3);
    drop(calls);
    // Handed once: a second tick over the same state sends nothing again.
    live_tick(&c, &s, &policy, NOON + 60);
    assert!(hand(&s, &policy, &sender, &c, NOON + 60).is_empty());
    assert_eq!(sender.calls.borrow().len(), 1);
    assert_eq!(acme.value("SELECT COUNT(*) FROM delivery WHERE state = 'delivered'"), 1);
}

#[test]
fn shadow_queues_no_delivery() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let c = stalled(&["digest"]);
    let decisions = live_tick(&c, &s, &Policy::default(), NOON);
    assert!(decisions[0].shadow && decisions[0].delivery_id.is_none());
    assert_eq!(acme.value("SELECT COUNT(*) FROM delivery"), 0);
}

#[test]
fn a_waiting_envelope_is_recorded_and_settles_when_it_leaves_the_pending_list() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = live_policy();
    let c = stalled(&["digest"]);
    live_tick(&c, &s, &policy, NOON);
    let sender = FakeSender::default(); // not delivered: waits for the person or a rule
    let outcomes = hand(&s, &policy, &sender, &c, NOON);
    assert_eq!(outcomes[0].state, "waiting");
    assert!(hand(&s, &policy, &sender, &c, NOON + 60).is_empty(), "still waiting, nothing new");
    sender.pending.borrow_mut().clear();
    let outcomes = hand(&s, &policy, &sender, &c, NOON + 120);
    assert_eq!(outcomes[0].state, "closed");
    assert_eq!(sender.calls.borrow().len(), 1, "never composed twice");
}

#[test]
fn an_egress_refusal_is_recorded_and_retried_only_up_to_the_limit() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = live_policy(); // retry_max 2, every 30 minutes
    let c = stalled(&["digest"]);
    live_tick(&c, &s, &policy, NOON);
    let sender = FakeSender {
        fail: Some(SendError { kind: "refused".into(), message: "channel 'ops' of 'acme' does not send to \"room\"".into() }),
        ..Default::default()
    };
    let first = hand(&s, &policy, &sender, &c, NOON);
    assert_eq!(first[0].state, "queued");
    assert!(first[0].error.as_deref().unwrap().starts_with("egress_refused:"), "{first:?}");
    assert!(hand(&s, &policy, &sender, &c, NOON + 60).is_empty(), "the retry interval has not passed");
    let second = hand(&s, &policy, &sender, &c, NOON + 30 * 60);
    assert_eq!(second[0].state, "failed");
    assert!(hand(&s, &policy, &sender, &c, NOON + 3600).is_empty(), "the limit is spent");
    assert_eq!(sender.calls.borrow().len(), 2);
    let rows = ledger::newest_deliveries(&s.compartments["acme"], 1).unwrap();
    assert_eq!((rows[0].state.as_str(), rows[0].attempts), ("failed", 2));
    assert!(rows[0].last_error.as_deref().unwrap().contains("egress_refused"));
}

#[test]
fn batch_places_go_as_one_digest_at_the_batch_time_and_resolved_ones_expire() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = live_policy();
    // Two fresh queue decisions batch; the older one is the most important.
    let queue = vec![
        json!({ "id": "q1", "compartment": "acme", "decision": "review", "title": "Accept w1?", "created": NOON - 7200, "state": "open" }),
        json!({ "id": "q2", "compartment": "acme", "decision": "review", "title": "Accept w2?", "created": NOON - 3600, "state": "open" }),
        json!({ "id": "q3", "compartment": "acme", "decision": "review", "title": "Accept w3?", "created": NOON - 1800, "state": "open" }),
    ];
    let (c, _) = generate(&Sources { queue: &queue, ..Default::default() }, &[], &policy, NOON);
    let decisions = live_tick(&c, &s, &policy, NOON);
    assert!(decisions.iter().all(|d| d.verdict == Verdict::Batch && d.delivery_id.is_some()));
    let due = decisions[0].next_review_at_unix.unwrap();
    let sender = FakeSender { delivered: true, ..Default::default() };
    assert!(hand(&s, &policy, &sender, &c, NOON + 60).is_empty(), "not due yet");
    // q3 was answered meanwhile: its place expires instead of being sent.
    let still: Vec<Candidate> = c.iter().filter(|x| x.subject_ref != "q3").cloned().collect();
    let outcomes = hand(&s, &policy, &sender, &still, due);
    let states: Vec<&str> = outcomes.iter().map(|o| o.state.as_str()).collect();
    assert_eq!(states, ["expired", "delivered", "delivered"], "{outcomes:?}");
    let calls = sender.calls.borrow();
    assert_eq!(calls.len(), 1, "one digest envelope");
    assert!(calls[0].3.starts_with("cpt-notify: 2 notifications for acme"), "{}", calls[0].3);
    assert!(calls[0].3.contains("Most important: decision waiting (review): Accept w1?"), "{}", calls[0].3);
    assert!(!calls[0].3.contains("w3"), "{}", calls[0].3);
}

#[test]
fn no_route_refuses_and_a_hold_defers() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let mut policy = live_policy();
    policy.outlet.routes.clear();
    policy.outlet.live = true; // judged live, but the route was removed since
    let c = stalled(&["digest"]);
    live_tick(&c, &s, &policy, NOON);
    let sender = FakeSender { delivered: true, ..Default::default() };
    let outcomes = hand(&s, &policy, &sender, &c, NOON);
    assert_eq!(outcomes[0].state, "refused");
    assert!(outcomes[0].error.as_deref().unwrap().starts_with("no_route:"), "{outcomes:?}");
    assert!(sender.calls.borrow().is_empty());

    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = live_policy();
    live_tick(&c, &s, &policy, NOON);
    let current: BTreeSet<String> = c.iter().map(|x| x.fact_key.clone()).collect();
    let outcomes = process(&s, &["acme".to_owned()], &policy, &sender, Some(&current), &|_| true, NOON).unwrap();
    assert_eq!(outcomes[0].state, "queued");
    assert!(outcomes[0].error.as_deref().unwrap().starts_with("hold_active:"), "{outcomes:?}");
    assert!(sender.calls.borrow().is_empty(), "nothing handed under a hold");
    // The hold lifts: the same delivery goes out.
    let outcomes = hand(&s, &policy, &sender, &c, NOON + 30 * 60);
    assert_eq!(outcomes[0].state, "delivered");
}

#[test]
fn a_claimed_delivery_is_not_handed_twice_and_an_expired_claim_is_retried() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = live_policy();
    let c = stalled(&["digest"]);
    live_tick(&c, &s, &policy, NOON);
    // Another tick holds the claim.
    acme.exec("UPDATE delivery SET state = 'composing', attempts = 1, claim_until = 9999999999");
    let sender = FakeSender { delivered: true, ..Default::default() };
    assert!(hand(&s, &policy, &sender, &c, NOON).is_empty());
    assert!(sender.calls.borrow().is_empty());
    // Its claim expired (the tick stopped): queued again and handed.
    acme.exec(&format!("UPDATE delivery SET claim_until = {}", NOON - 1));
    let outcomes = hand(&s, &policy, &sender, &c, NOON);
    assert_eq!(outcomes.iter().map(|o| o.state.as_str()).collect::<Vec<_>>(), ["queued", "delivered"]);
    assert_eq!(sender.calls.borrow().len(), 1);
}
