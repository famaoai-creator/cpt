//! The schemas in `projects/notify/schemas/` take what the library writes,
//! and a full judgment round stays quiet-leaning and deduplicated.

use cpt_notify::{generate, judge, Context, FactState, Policy, Sources, Verdict};
use serde_json::{json, Value};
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
    let candidates = generate(&Sources { queue: &queue, agenda: &agenda, loops: &[] }, &[], &policy, now);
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
    let candidates = generate(&Sources { queue: &[], agenda: &[], loops: &loops }, &[], &policy, now);
    assert_eq!(candidates.len(), 1);
    let ctx = Context { now_unix: now, ..Default::default() };
    let first = judge(&candidates[0], &policy, &FactState::default(), &ctx);
    assert_eq!(first.verdict, Verdict::Notify);
    let ledger = FactState { last_notified_at_unix: Some(now), notify_count: 1 };
    let second = judge(&candidates[0], &policy, &ledger, &Context { now_unix: now + 3600, ..Default::default() });
    assert_eq!(second.verdict, Verdict::Silent);
    assert_eq!(second.reason_code, "already_notified");
}
