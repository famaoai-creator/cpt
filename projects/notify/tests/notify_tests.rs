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

    let record = Feedback::from_person(&by_fact, Reaction::Useful, Some("good timing".to_owned()), NOON + 60);
    validate("cpt.notify-feedback-1.schema.json", &serde_json::to_value(&record).unwrap());
    assert_eq!(ledger::record_feedback(store, std::slice::from_ref(&record), NOON + 60).unwrap(), 1);
    assert_eq!(ledger::record_feedback(store, std::slice::from_ref(&record), NOON + 60).unwrap(), 0, "the same record twice is one");

    // The loop recovered: observation derives resolved, once.
    let decisions = ledger::decisions(store, ledger::LOAD_LIMIT).unwrap();
    let have = ledger::feedback(store, ledger::LOAD_LIMIT).unwrap();
    let observed = feedback::observe(&decisions, &have, &Default::default(), NOON + 3600);
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0].reaction, Reaction::Resolved);
    assert_eq!(ledger::record_feedback(store, &observed, NOON + 3600).unwrap(), 1);
    let have = ledger::feedback(store, ledger::LOAD_LIMIT).unwrap();
    assert!(feedback::observe(&decisions, &have, &Default::default(), NOON + 7200).is_empty());

    let mut report = feedback::summarize(&decisions, &have, &Policy::default());
    report["schema"] = json!(cpt_notify::REPORT_SCHEMA);
    report["at_unix"] = json!(NOON);
    report["shadow"] = json!(true);
    validate("cpt.notify-report-1.schema.json", &report);
    assert_eq!(report["feedback"]["useful_rate"], 1.0);
    assert!(report["proposals"].as_array().unwrap().is_empty());
}
