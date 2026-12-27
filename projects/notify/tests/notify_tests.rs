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
    let (candidates, _) = generate(&Sources { queue: &queue, agenda: &agenda, ..Default::default() }, &[], &policy, now);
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
    let (candidates, _) = generate(&Sources { loops: &loops, ..Default::default() }, &[], &policy, now);
    assert_eq!(candidates.len(), 1);
    let ctx = Context { now_unix: now, ..Default::default() };
    let first = judge(&candidates[0], &policy, &FactState::default(), &ctx);
    assert_eq!(first.verdict, Verdict::Notify);
    let ledger = FactState { last_notified_at_unix: Some(now), notify_count: 1, rev: 1, ..Default::default() };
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

#[test]
fn feedback_is_recorded_found_and_observed_once() {
    use cpt_notify::feedback::{self, Feedback, Reaction};
    let acme = new_db();
    let s = stores(&acme, None);
    let c = stalled(&["digest"]);
    tick(&c, &s, NOON);
    let store = &s.compartments["acme"];
    // Found by fact key and by candidate id.
    let by_fact = ledger::decision_for(store, &c[0].fact_key).unwrap().unwrap();
    let by_id = ledger::decision_for(store, &c[0].id).unwrap().unwrap();
    assert_eq!(by_fact.candidate_id, by_id.candidate_id);
    assert!(ledger::decision_for(store, "queue:acme:nope").unwrap().is_none());
    // The next tick is silent; a reaction is still to what the person was told.
    assert_eq!(tick(&c, &s, NOON + 30), ["already_notified"]);
    assert_eq!(ledger::decision_for(store, &c[0].fact_key).unwrap().unwrap(), by_fact);

    let record = Feedback::from_person(&by_fact, Reaction::Useful, Some("good timing".to_owned()), NOON + 60);
    validate("cpt.notify-feedback-1.schema.json", &serde_json::to_value(&record).unwrap());
    assert_eq!(ledger::record_feedback(store, std::slice::from_ref(&record), NOON + 60).unwrap(), 1);
    assert_eq!(ledger::record_feedback(store, std::slice::from_ref(&record), NOON + 60).unwrap(), 0, "the same record twice is one");

    // The loop recovered: observation derives resolved, once.
    let decisions = ledger::decisions(store, ledger::LOAD_LIMIT).unwrap();
    let have = ledger::feedback(store, ledger::LOAD_LIMIT).unwrap();
    let observed = feedback::observe(&decisions, &have, &Default::default(), &Default::default(), NOON + 3600);
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0].reaction, Reaction::Resolved);
    assert_eq!(ledger::record_feedback(store, &observed, NOON + 3600).unwrap(), 1);
    let have = ledger::feedback(store, ledger::LOAD_LIMIT).unwrap();
    assert!(feedback::observe(&decisions, &have, &Default::default(), &Default::default(), NOON + 7200).is_empty());

    let mut report = feedback::summarize(&decisions, &have, &Policy::default());
    report["schema"] = json!(cpt_notify::REPORT_SCHEMA);
    report["at_unix"] = json!(NOON);
    report["shadow"] = json!(true);
    validate("cpt.notify-report-1.schema.json", &report);
    assert_eq!(report["feedback"]["useful_rate"], 1.0);
    assert!(report["proposals"].as_array().unwrap().is_empty());
}

#[test]
fn a_ledger_from_before_feedback_keeps_its_decisions_findable() {
    let db = Local::new(&ledger::steps()[..2]);
    let candidate = &stalled(&["digest"])[0];
    let old = judge(candidate, &Policy::default(), &FactState::default(), &Context { now_unix: NOON, ..Default::default() });
    let insert = Statement::new(Sql::numbered("INSERT INTO decision (id, at, value) VALUES ('d1', ?1, ?2)"));
    db.tx(&[insert.param(NOON).param(serde_json::to_string(&old).unwrap())]).unwrap();
    assert_eq!(db.migrate(&ledger::steps()).unwrap(), [3, 4]);
    for target in [&old.fact_key, &old.candidate_id] {
        assert_eq!(ledger::decision_for(&db, target).unwrap().unwrap(), old);
    }
    assert_eq!(db.value("SELECT verdict FROM decision"), "notify");
}

#[test]
fn a_long_history_is_read_whole_and_in_order() {
    let db = new_db();
    let candidate = &stalled(&["digest"])[0];
    let one = judge(candidate, &Policy::default(), &FactState::default(), &Context { now_unix: 7, ..Default::default() });
    // More rows than cpt answers at once, several with one time.
    db.exec(&format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 12000)
         INSERT INTO decision (id, at, value) SELECT 'd' || i, i / 3, json_set('{}', '$.decided_at_unix', i / 3) FROM n",
        serde_json::to_string(&one).unwrap().replace('\'', "''")
    ));
    let all = ledger::decisions(&db, ledger::LOAD_LIMIT).unwrap();
    assert_eq!(all.len(), 12_000);
    assert!(all.windows(2).all(|w| w[0].decided_at_unix <= w[1].decided_at_unix));
    let newest = ledger::decisions(&db, 7_000).unwrap();
    assert_eq!((newest.len(), newest.last()), (7_000, all.last()));
}

// ------------------------------------------------ the outlet

use cpt_notify::outlet::{process, Fate, Handed, Processed, SendError, Sender};
use cpt_notify::{Carry, Outlet, Route};
use std::collections::BTreeSet;

fn route(compartment: &str, channel: &str, to: &str, carry: Carry) -> Route {
    Route { compartment: compartment.into(), channel: channel.into(), to: to.into(), carry }
}

fn live_policy() -> Policy {
    Policy {
        outlet: Outlet { live: true, retry_max: 2, retry_interval_minutes: 30, routes: vec![route("acme", "ops", "room", Carry::Summary)] },
        ..Policy::default()
    }
}

#[derive(Default)]
struct FakeSender {
    calls: RefCell<Vec<(String, String, String, String)>>,
    delivered: bool,
    fail: Option<SendError>,
    /// The one channel `fail` is about; none: every channel.
    broken: Option<&'static str>,
    /// Words cpt's filter refuses.
    refuses: Option<&'static str>,
    fate: RefCell<Option<Fate>>,
    pending: RefCell<BTreeSet<String>>,
}

impl Sender for FakeSender {
    fn send(&self, compartment: &str, channel: &str, to: &str, text: &str) -> Result<Handed, SendError> {
        self.calls.borrow_mut().push((compartment.into(), channel.into(), to.into(), text.into()));
        if let Some(e) = self.fail.as_ref().filter(|_| self.broken.is_none_or(|b| b == channel)) {
            return Err(e.clone());
        }
        if self.refuses.is_some_and(|w| text.contains(w)) {
            return Err(refused("a filter refuses these words"));
        }
        let envelope = format!("s-{}", self.calls.borrow().len());
        if !self.delivered {
            self.pending.borrow_mut().insert(envelope.clone());
        }
        Ok(Handed { envelope, delivered: self.delivered, why: None })
    }
    fn pending(&self, _compartment: &str) -> Result<BTreeSet<String>, SendError> {
        Ok(self.pending.borrow().clone())
    }
    fn fate(&self, _compartment: &str, _envelope: &str) -> Result<Fate, SendError> {
        Ok(self.fate.borrow().clone().unwrap_or(Fate::Sent))
    }
}

fn refused(message: &str) -> SendError {
    SendError { kind: "refused".into(), message: message.into(), unknown: false }
}

fn all_ok(p: Processed) -> Vec<cpt_notify::outlet::Outcome> {
    assert!(p.failed.is_empty(), "{:?}", p.failed);
    p.outcomes
}

fn live_tick(candidates: &[Candidate], stores: &Stores<Shared<'_>>, policy: &Policy, now: i64) -> Vec<cpt_notify::Decision> {
    let round = run(candidates, policy, &|_| false, stores, now, true).unwrap();
    assert!(round.failed.is_empty(), "{:?}", round.failed);
    round.decisions
}

fn hand(stores: &Stores<Shared<'_>>, policy: &Policy, sender: &FakeSender, candidates: &[Candidate], now: i64) -> Vec<cpt_notify::outlet::Outcome> {
    let current: BTreeSet<String> = candidates.iter().map(|c| c.fact_key.clone()).collect();
    all_ok(process(stores, &["acme".to_owned()], policy, sender, Some(&current), &|_| false, now))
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
    assert_eq!(outcomes[0].state, "delivered", "cpt says it was sent");
    assert_eq!(sender.calls.borrow().len(), 1, "never composed twice");
}

#[test]
fn an_egress_refusal_is_recorded_and_retried_only_up_to_the_limit() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = live_policy(); // retry_max 2, every 30 minutes
    let c = stalled(&["digest"]);
    live_tick(&c, &s, &policy, NOON);
    let sender = FakeSender { fail: Some(refused("channel 'ops' of 'acme' does not send to \"room\"")), ..Default::default() };
    let first = hand(&s, &policy, &sender, &c, NOON);
    assert_eq!(first[0].state, "queued");
    assert!(first[0].error.as_deref().unwrap().starts_with("egress_refused:"), "{first:?}");
    assert!(hand(&s, &policy, &sender, &c, NOON + 60).is_empty(), "the retry interval has not passed");
    let second = hand(&s, &policy, &sender, &c, NOON + 30 * 60);
    assert_eq!(second[0].state, "failed");
    assert!(hand(&s, &policy, &sender, &c, NOON + 3600).is_empty(), "the limit is spent");
    assert_eq!(sender.calls.borrow().len(), 4, "each attempt also tries without the words");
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
    assert!(calls[0].3.contains("Most important: decision waiting (review)"), "{}", calls[0].3);
    assert!(calls[0].3.contains("queue:q1") && !calls[0].3.contains("q3"), "{}", calls[0].3);
    assert!(!calls[0].3.contains("Accept"), "a queue title stays inside: {}", calls[0].3);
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
    let outcomes = all_ok(process(&s, &["acme".to_owned()], &policy, &sender, Some(&current), &|_| true, NOON));
    assert_eq!(outcomes[0].state, "queued");
    assert!(outcomes[0].error.as_deref().unwrap().starts_with("hold_active:"), "{outcomes:?}");
    assert!(sender.calls.borrow().is_empty(), "nothing handed under a hold");
    // The hold lifts: the same delivery goes out.
    let outcomes = hand(&s, &policy, &sender, &c, NOON + 30 * 60);
    assert_eq!(outcomes[0].state, "delivered");
}

fn state_of(db: &Local) -> Value {
    db.value("SELECT state FROM delivery")
}

fn due_soon(days: i64) -> Vec<Candidate> {
    let agenda = [json!({ "id": "a1", "compartment": "acme", "kind": "due", "title": "File", "start_unix": NOON + days * 86_400, "state": "open" })];
    generate(&Sources { agenda: &agenda, ..Default::default() }, &[], &Policy::default(), NOON).0
}

#[test]
fn a_claimed_delivery_is_not_handed_twice_and_an_abandoned_one_is_unknown_not_resent() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = live_policy();
    let c = stalled(&["digest"]);
    live_tick(&c, &s, &policy, NOON);
    // Another tick holds the claim.
    acme.exec("UPDATE delivery SET state = 'composing', attempts = 1, claim_until = 9999999999");
    let sender = FakeSender { delivered: true, ..Default::default() };
    assert!(hand(&s, &policy, &sender, &c, NOON).is_empty());
    // That tick stopped: it may have sent it, so nobody sends it again.
    acme.exec(&format!("UPDATE delivery SET claim_until = {}", NOON - 1));
    let got = hand(&s, &policy, &sender, &c, NOON);
    assert_eq!(got.iter().map(|o| o.state.as_str()).collect::<Vec<_>>(), ["unknown"]);
    assert!(hand(&s, &policy, &sender, &c, NOON + 3600).is_empty());
    assert!(sender.calls.borrow().is_empty());
}

#[test]
fn an_answer_that_never_came_is_unknown_and_not_retried() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = live_policy();
    let c = stalled(&["digest"]);
    live_tick(&c, &s, &policy, NOON);
    let sender = FakeSender { fail: Some(SendError { kind: "error".into(), message: "cpt exited None: ".into(), unknown: true }), ..Default::default() };
    assert_eq!(hand(&s, &policy, &sender, &c, NOON)[0].state, "unknown");
    assert!(hand(&s, &policy, &sender, &c, NOON + 3600).is_empty());
    assert_eq!(sender.calls.borrow().len(), 1);
}

#[test]
fn a_slow_tick_records_its_envelope_over_unknown() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    live_tick(&stalled(&["digest"]), &s, &live_policy(), NOON);
    let d = ledger::due(&acme, "notify", NOON).unwrap().remove(0);
    assert!(ledger::claim_many(&acme, &[&d.id], NOON, NOON + 600).unwrap());
    let unknown = ledger::Step { state: "unknown", ..Default::default() };
    let sent = ledger::Step { state: "delivered", envelope: Some("s-1"), ..Default::default() };
    assert!(ledger::advance(&acme, &d, "composing", &unknown, NOON + 700).unwrap());
    assert!(!ledger::advance(&acme, &d, "composing", &sent, NOON + 701).unwrap());
    assert!(ledger::advance(&acme, &d, "unknown", &sent, NOON + 701).unwrap());
    assert_eq!(state_of(&acme), "delivered");
}

#[test]
fn a_post_cpt_cannot_vouch_for_is_unknown_and_a_withdrawn_one_is_closed() {
    for (fate, later, state) in [(Fate::Sending(Some(NOON)), 60, "waiting"), (Fate::Sending(Some(NOON)), 600, "unknown"), (Fate::Withdrawn, 60, "closed")] {
        let (acme, operator) = (new_db(), new_db());
        let s = stores(&acme, Some(&operator));
        let c = stalled(&["digest"]);
        live_tick(&c, &s, &live_policy(), NOON);
        let sender = FakeSender::default();
        hand(&s, &live_policy(), &sender, &c, NOON);
        sender.pending.borrow_mut().clear();
        *sender.fate.borrow_mut() = Some(fate.clone());
        hand(&s, &live_policy(), &sender, &c, NOON + later);
        assert_eq!(state_of(&acme), state, "{fate:?} after {later}s");
    }
}

#[test]
fn a_ledger_of_the_first_version_opens_and_keeps_what_it_knows() {
    // Step 1 as released, byte for byte: cpt refuses a step whose text changed.
    let released =
        "CREATE TABLE fact (key TEXT PRIMARY KEY, rev BIGINT NOT NULL, last_notified_at BIGINT, notify_count BIGINT NOT NULL, updated_at BIGINT NOT NULL);
             CREATE TABLE decision (id TEXT PRIMARY KEY, at BIGINT NOT NULL, sent_id TEXT, value TEXT NOT NULL);
             CREATE INDEX decision_at ON decision (at);
             CREATE TABLE sent (id TEXT PRIMARY KEY, at BIGINT NOT NULL);";
    let old = Local::new(&[(1, Sql::same(released))]);
    old.exec("INSERT INTO fact VALUES ('k', 1, 5, 2, 5)");
    assert_eq!(old.migrate(&ledger::steps()).unwrap(), [2, 3, 4]);
    assert_eq!(old.value("SELECT notify_count FROM fact"), 2);
}

#[test]
fn what_shadow_decided_does_not_silence_live() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let c = stalled(&["digest"]);
    let judged = |policy: &Policy, now| live_tick(&c, &s, policy, now)[0].verdict;
    assert_eq!(judged(&Policy::default(), NOON), Verdict::Notify);
    assert_eq!(judged(&Policy::default(), NOON + 60), Verdict::Silent);
    assert_eq!(judged(&live_policy(), NOON + 120), Verdict::Notify, "nobody received the shadow one");
    assert_eq!(judged(&live_policy(), NOON + 180), Verdict::Silent);
    // A look back at shadow does not forget what really went out.
    assert_eq!(judged(&Policy::default(), NOON + 240), Verdict::Silent);
    assert_eq!(judged(&live_policy(), NOON + 300), Verdict::Silent);
}

#[test]
fn a_digest_does_not_repeat_an_item_but_urgency_still_notifies() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = live_policy();
    let c = due_soon(6);
    let sender = FakeSender { delivered: true, ..Default::default() };
    let mut now = NOON;
    while now < NOON + 5 * 86_400 - 3600 {
        live_tick(&c, &s, &policy, now);
        hand(&s, &policy, &sender, &c, now);
        now += 1800;
    }
    assert_eq!(sender.calls.borrow().len(), 2, "renotify_max digests");
    let close = live_tick(&c, &s, &policy, NOON + 5 * 86_400 + 60);
    assert_eq!(close[0].verdict, Verdict::Notify, "{:?}", close[0]);
}

#[test]
fn what_went_out_on_its_own_leaves_the_next_digest() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = live_policy();
    let c = stalled(&["digest"]);
    let (night, morning, batch) = (NOON - 10 * 3600, NOON - 5 * 3600, NOON - 5 * 3600 + 40 * 60);
    assert_eq!(live_tick(&c, &s, &policy, night)[0].reason_code, "quiet_hours");
    let sender = FakeSender { delivered: true, ..Default::default() };
    for now in [morning, batch, batch + 60] {
        live_tick(&c, &s, &policy, now);
        hand(&s, &policy, &sender, &c, now);
    }
    assert_eq!(sender.calls.borrow().len(), 1);
    assert_eq!(acme.value("SELECT COUNT(*) FROM delivery WHERE state = 'superseded'"), 1);
}

#[test]
fn a_digest_in_place_of_a_notification_counts_as_one() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = Policy { batch_times: vec![6 * 60], ..live_policy() };
    let c = stalled(&["digest"]);
    let sender = FakeSender { delivered: true, ..Default::default() };
    for now in [NOON - 10 * 3600, NOON - 6 * 3600, NOON] {
        live_tick(&c, &s, &policy, now);
        hand(&s, &policy, &sender, &c, now);
    }
    assert_eq!(sender.calls.borrow().len(), 1, "not again on its own at noon");
}

#[test]
fn words_a_filter_refuses_do_not_hold_back_the_digest() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = live_policy();
    let c = due_soon(6);
    let due = live_tick(&c, &s, &policy, NOON)[0].next_review_at_unix.unwrap();
    let sender = FakeSender { delivered: true, refuses: Some("File"), ..Default::default() };
    let got = hand(&s, &policy, &sender, &c, due);
    assert_eq!(got[0].state, "delivered");
    assert!(got[0].error.as_deref().unwrap().starts_with("egress_refused:"), "{got:?}");
    assert!(!sender.calls.borrow()[1].3.contains("File"));
}

#[test]
fn a_notification_that_never_went_out_gives_its_count_and_place_back() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let mut policy = live_policy();
    policy.outlet.retry_max = 1;
    let c = stalled(&["digest"]);
    let broken = FakeSender { fail: Some(refused("no")), ..Default::default() };
    for day in 0..3 {
        let now = NOON + day * 86_400;
        assert_eq!(live_tick(&c, &s, &policy, now)[0].verdict, Verdict::Notify, "day {day}");
        assert_eq!(hand(&s, &policy, &broken, &c, now)[0].state, "failed");
        assert_eq!(live_tick(&c, &s, &policy, now + 60)[0].verdict, Verdict::Silent, "the interval paces it");
        assert_eq!(operator.value("SELECT COUNT(*) FROM sent"), 0);
        assert_eq!(acme.value("SELECT notify_count FROM fact"), 0);
    }
    let sender = FakeSender { delivered: true, ..Default::default() };
    live_tick(&c, &s, &policy, NOON + 3 * 86_400);
    assert_eq!(hand(&s, &policy, &sender, &c, NOON + 3 * 86_400)[0].state, "delivered");
}

#[test]
fn a_route_added_later_sends_what_waited_for_it() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let c = stalled(&["digest"]);
    let mut none = live_policy();
    none.outlet.routes.clear();
    live_tick(&c, &s, &none, NOON);
    let sender = FakeSender { delivered: true, ..Default::default() };
    assert_eq!(hand(&s, &none, &sender, &c, NOON)[0].state, "refused");
    assert!(hand(&s, &none, &sender, &c, NOON + 60).is_empty(), "said once");
    assert_eq!(hand(&s, &live_policy(), &sender, &c, NOON + 120)[0].state, "delivered");
}

#[test]
fn a_retry_waits_for_the_end_of_quiet_hours_not_for_a_quiet_batch_time() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = Policy { batch_times: vec![6 * 60 + 30], ..live_policy() };
    let c = stalled(&["digest"]);
    let evening = NOON + 10 * 3600 + 50 * 60;
    live_tick(&c, &s, &policy, evening);
    hand(&s, &policy, &FakeSender { fail: Some(refused("no")), ..Default::default() }, &c, evening);
    let sender = FakeSender { delivered: true, ..Default::default() };
    assert!(hand(&s, &policy, &sender, &c, evening + 1800)[0].error.as_deref().unwrap().starts_with("quiet_hours:"));
    assert_eq!(hand(&s, &policy, &sender, &c, NOON + 19 * 3600)[0].state, "delivered");
}

#[test]
fn a_thousand_waiting_envelopes_do_not_hold_up_a_new_notification() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let c = stalled(&["digest"]);
    live_tick(&c, &s, &live_policy(), NOON);
    acme.exec(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1001)
         INSERT INTO delivery (id, fact_key, kind, state, candidate, decision, envelope, attempts, due_at, next_attempt_at, created_at, updated_at)
         SELECT 'w' || i, 'f' || i, 'batch', 'waiting', candidate, decision, 's-old', 1, 0, 0, 0, 0 FROM delivery, n",
    );
    let sender = FakeSender { delivered: true, ..Default::default() };
    sender.pending.borrow_mut().insert("s-old".into());
    assert_eq!(hand(&s, &live_policy(), &sender, &c, NOON)[0].state, "delivered");
}

#[test]
fn one_broken_ledger_does_not_stop_the_other_compartments() {
    let (bad, good, operator) = (new_db(), new_db(), new_db());
    let c = stalled(&["digest"]);
    live_tick(&c, &stores(&good, Some(&operator)), &live_policy(), NOON);
    bad.exec("DROP TABLE delivery");
    let mut policy = live_policy();
    policy.outlet.routes.push(route("zeta", "ops", "room", Carry::Summary));
    let s = Stores { compartments: BTreeMap::from([("acme".to_owned(), Shared::new(&bad)), ("zeta".to_owned(), Shared::new(&good))]), operator: None };
    let sender = FakeSender { delivered: true, ..Default::default() };
    let got = process(&s, &["acme".to_owned(), "zeta".to_owned()], &policy, &sender, None, &|_| false, NOON);
    assert_eq!((got.failed.len(), got.failed[0].0.as_str(), got.outcomes[0].state.as_str()), (1, "acme", "delivered"));
}

#[test]
fn the_outlets_own_envelopes_are_not_news() {
    let queue = [
        json!({ "id": "q1", "compartment": "acme", "decision": "send", "subject": "send:acme:s-1", "title": "t", "created": NOON, "state": "open" }),
        json!({ "id": "q2", "compartment": "acme", "decision": "send", "subject": "send:acme:s-2", "title": "draft text", "created": NOON, "state": "open" }),
    ];
    let own = BTreeSet::from(["send:acme:s-1".to_owned()]);
    let (c, _) = generate(&Sources { queue: &queue, own: &own, ..Default::default() }, &[], &Policy::default(), NOON);
    assert_eq!(c.iter().map(|c| c.subject_ref.as_str()).collect::<Vec<_>>(), ["q2"]);
    assert!(!c[0].outside.as_deref().unwrap().contains("draft"));
}

// ------------------------------------------------ several routes

fn two_routes() -> Policy {
    let mut policy = live_policy();
    policy.outlet.routes.push(route("acme", "hook", "https://example.com/in", Carry::Bell));
    policy
}

fn states(outcomes: &[cpt_notify::outlet::Outcome]) -> Vec<(&str, &str)> {
    outcomes.iter().map(|o| (o.channel.as_deref().unwrap_or("-"), o.state.as_str())).collect()
}

#[test]
fn each_route_gets_its_own_envelope_and_a_bell_says_nothing_of_the_fact() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = two_routes();
    let c = stalled(&["merger-digest"]);
    let decided = live_tick(&c, &s, &policy, NOON);
    let sender = FakeSender { delivered: true, ..Default::default() };
    assert_eq!(states(&hand(&s, &policy, &sender, &c, NOON)), [("ops", "delivered"), ("hook", "delivered")]);
    let calls = sender.calls.borrow().clone();
    assert!(calls[0].3.contains("merger-digest"), "{}", calls[0].3);
    let bell = &calls[1].3;
    assert!(!bell.contains("merger") && !bell.contains("no run") && bell.contains("for acme") && bell.contains("loop_stalled"), "{bell}");
    assert_eq!(acme.value("SELECT notify_count FROM fact"), 1, "two routes are one notification");
    assert_eq!(operator.value("SELECT COUNT(*) FROM sent"), 1);
    assert_eq!(ledger::delivered(&acme).unwrap(), BTreeSet::from([decided[0].delivery_id.clone().unwrap()]), "observed as one");
    live_tick(&c, &s, &policy, NOON + 60);
    assert!(hand(&s, &policy, &sender, &c, NOON + 60).is_empty(), "each route had it once");
}

#[test]
fn a_digest_goes_to_each_route_and_counts_once() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = two_routes();
    let c = due_soon(6);
    let due = live_tick(&c, &s, &policy, NOON)[0].next_review_at_unix.unwrap();
    let sender = FakeSender::default(); // both wait for the person
    assert_eq!(states(&hand(&s, &policy, &sender, &c, due)), [("ops", "waiting"), ("hook", "waiting")]);
    let calls = sender.calls.borrow();
    assert!(calls[0].3.contains("File") && !calls[1].3.contains("File"), "{calls:?}");
    assert_eq!(acme.value("SELECT batch_count FROM fact"), 1);
}

#[test]
fn one_broken_route_neither_stops_nor_repeats_the_other() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let policy = two_routes(); // retry_max 2, every 30 minutes
    let c = stalled(&["digest"]);
    live_tick(&c, &s, &policy, NOON);
    let sender = FakeSender { delivered: true, fail: Some(refused("no")), broken: Some("ops"), ..Default::default() };
    assert_eq!(states(&hand(&s, &policy, &sender, &c, NOON)), [("ops", "queued"), ("hook", "delivered")]);
    assert_eq!(states(&hand(&s, &policy, &sender, &c, NOON + 1800)), [("ops", "failed")]);
    assert_eq!(sender.calls.borrow().iter().filter(|c| c.1 == "hook").count(), 1);
    // It reached the person on one route: the count and the place stand.
    assert_eq!(acme.value("SELECT notify_count FROM fact"), 1);
    assert_eq!(operator.value("SELECT COUNT(*) FROM sent"), 1);
}

#[test]
fn only_when_every_route_failed_is_the_notification_given_back_and_tried_on_all_again() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let mut policy = two_routes();
    policy.outlet.retry_max = 1;
    let c = stalled(&["digest"]);
    live_tick(&c, &s, &policy, NOON);
    let broken = FakeSender { fail: Some(refused("no")), ..Default::default() };
    assert_eq!(states(&hand(&s, &policy, &broken, &c, NOON)), [("ops", "failed"), ("hook", "failed")]);
    assert_eq!(acme.value("SELECT notify_count FROM fact"), 0, "given back once");
    assert_eq!(operator.value("SELECT COUNT(*) FROM sent"), 0);
    let calls = broken.calls.borrow().len();
    assert_eq!(calls, 3, "a refused bell has nothing less to say");
    let sender = FakeSender { delivered: true, ..Default::default() };
    live_tick(&c, &s, &policy, NOON + 86_400);
    assert_eq!(states(&hand(&s, &policy, &sender, &c, NOON + 86_400)), [("ops", "delivered"), ("hook", "delivered")]);
    assert_eq!(acme.value("SELECT COUNT(*) FROM delivery"), 2);
}

#[test]
fn a_corrected_route_takes_what_the_old_one_could_not_send() {
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    let old = two_routes();
    let c = stalled(&["digest"]);
    live_tick(&c, &s, &old, NOON);
    let sender = FakeSender { delivered: true, fail: Some(refused("no")), broken: Some("ops"), ..Default::default() };
    hand(&s, &old, &sender, &c, NOON);
    // The person fixes the channel's name: only it is tried, not the route that has it.
    let mut fixed = two_routes();
    fixed.outlet.routes[0].channel = "ops2".into();
    assert_eq!(states(&hand(&s, &fixed, &sender, &c, NOON + 1800)), [("ops2", "delivered")]);

    // A route only taken out: its try ends, and the other route's delivery stands.
    let (acme, operator) = (new_db(), new_db());
    let s = stores(&acme, Some(&operator));
    live_tick(&c, &s, &old, NOON);
    hand(&s, &old, &sender, &c, NOON);
    let mut fewer = two_routes();
    fewer.outlet.routes.remove(0);
    assert_eq!(states(&hand(&s, &fewer, &sender, &c, NOON + 1800)), [("ops", "expired")]);
    assert_eq!(acme.value("SELECT notify_count FROM fact"), 1);
}

#[test]
fn a_ledger_from_before_several_routes_goes_on_where_it_was() {
    // Recorded with one route each: one queued untried, one being retried.
    let old = Local::new(&ledger::steps()[..3]);
    let c = stalled(&["a", "b"]);
    let decision = judge(&c[0], &live_policy(), &FactState::default(), &Context { now_unix: NOON, ..Default::default() });
    for (id, x, route) in [("n1", &c[0], "NULL, NULL"), ("n2", &c[1], "'ops', 'room'")] {
        old.exec(&format!(
            "INSERT INTO delivery (id, fact_key, kind, state, candidate, decision, channel, destination, attempts, due_at, next_attempt_at, created_at, updated_at) \
             VALUES ('{id}', '{}', 'notify', 'queued', '{}', '{}', {route}, 0, 0, 0, 0, 0)",
            x.fact_key,
            serde_json::to_string(x).unwrap().replace('\'', "''"),
            serde_json::to_string(&decision).unwrap().replace('\'', "''")
        ));
    }
    assert_eq!(old.migrate(&ledger::steps()).unwrap(), [4]);
    let s = stores(&old, None);
    let sender = FakeSender { delivered: true, ..Default::default() };
    let mut got: Vec<(String, String)> = hand(&s, &two_routes(), &sender, &c, NOON).into_iter().map(|o| (o.channel.unwrap(), o.state)).collect();
    got.sort();
    let sent = |c: &str| (c.to_owned(), "delivered".to_owned());
    assert_eq!(got, [sent("hook"), sent("ops"), sent("ops")]);
}

#[test]
fn a_tick_that_assigned_the_routes_first_wins() {
    let acme = new_db();
    let s = stores(&acme, None);
    live_tick(&stalled(&["digest"]), &s, &two_routes(), NOON);
    let d = ledger::due(&acme, "notify", NOON).unwrap().remove(0);
    let policy = two_routes();
    let routes = policy.outlet.routes_of("acme");
    assert_eq!(ledger::assign(&acme, &d, &routes, NOON).unwrap().map(|v| v.len()), Some(2));
    assert_eq!(ledger::assign(&acme, &d, &routes, NOON + 1).unwrap(), None, "from what it read before");
    assert_eq!(acme.value("SELECT COUNT(*) FROM delivery"), 2);
}
