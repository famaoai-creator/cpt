//! Unit and schema tests for `cpt-resume`.

use cpt_client::local::Local;
use cpt_client::Kv;
use cpt_resume::briefing::{build_briefing, TriggerBrief, WorkBrief};
use cpt_resume::engine::{self, AskResult, Backend, CompartmentLocation, DropObservation, OpenedWork, QueueItem, RegisterRequest, SessionLaunch, WorkInfo};
use cpt_resume::model::{AnswerSourceFilter, ArtifactRef, ContinueAction, Settings, WaitStatus, WaitTrigger};
use cpt_resume::panel;
use cpt_resume::store::{self, LeaseStore};
use cpt_resume::{MAX_ACTIVE_WAITS_PER_COMPARTMENT, MAX_BRIEF_ANSWER};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Mutex;

#[derive(Clone, Default)]
struct MemLease {
    entries: std::sync::Arc<Mutex<BTreeMap<String, (Value, i64)>>>,
}

impl LeaseStore for MemLease {
    fn lease_get(&self, key: &str) -> Result<Kv, cpt_client::Error> {
        let map = self.entries.lock().unwrap();
        Ok(match map.get(key) {
            Some((v, ver)) => Kv { value: Some(v.clone()), version: *ver },
            None => Kv { value: None, version: 0 },
        })
    }

    fn lease_cas(&self, key: &str, value: &Value, version: i64) -> Result<Option<i64>, cpt_client::Error> {
        let mut map = self.entries.lock().unwrap();
        let cur = map.get(key).map(|(_, v)| *v).unwrap_or(0);
        if cur != version {
            return Ok(None);
        }
        let next = cur + 1;
        map.insert(key.to_owned(), (value.clone(), next));
        Ok(Some(next))
    }
}

type OpenedRecord = (String, Vec<String>, Vec<String>, Option<(String, String)>);

struct FakeBackend {
    loc: CompartmentLocation,
    holds: Mutex<Vec<String>>,
    queue: Mutex<Vec<QueueItem>>,
    works: Mutex<BTreeMap<String, WorkInfo>>,
    accepted: Mutex<Vec<ArtifactRef>>,
    hold_during_drop: Mutex<Option<String>>,
    drop_file: Mutex<Option<DropObservation>>,
    drop_error: Mutex<Option<String>>,
    sessions: Mutex<Vec<SessionLaunch>>,
    asks: Mutex<Vec<(String, String, String)>>,
    work_runs: Mutex<Vec<String>>,
    opened: Mutex<Vec<OpenedRecord>>,
    fail_ask: Mutex<Option<String>>,
}

impl FakeBackend {
    fn new(compartment: &str) -> Self {
        Self {
            loc: CompartmentLocation { root: "/tmp/tree".to_owned(), compartment: compartment.to_owned(), folder: format!("/tmp/tree/{compartment}") },
            holds: Mutex::new(Vec::new()),
            queue: Mutex::new(Vec::new()),
            works: Mutex::new(BTreeMap::new()),
            accepted: Mutex::new(Vec::new()),
            hold_during_drop: Mutex::new(None),
            drop_file: Mutex::new(None),
            drop_error: Mutex::new(None),
            sessions: Mutex::new(Vec::new()),
            asks: Mutex::new(Vec::new()),
            work_runs: Mutex::new(Vec::new()),
            opened: Mutex::new(Vec::new()),
            fail_ask: Mutex::new(None),
        }
    }

    fn add_work(&self, id: &str, status: &str, hash: &str) {
        self.works.lock().unwrap().insert(
            id.to_owned(),
            WorkInfo {
                id: id.to_owned(),
                compartment: self.loc.compartment.clone(),
                goal: format!("Goal for {id}"),
                status: status.to_owned(),
                opened_sha256: hash.to_owned(),
                matter_ended: None,
                rework_note: Some("add根拠".to_owned()),
                checkpoint_reason: Some("waiting for answer".to_owned()),
                checkpoint_tried: Some("read memo".to_owned()),
                checkpoint_next: Some("draft reply".to_owned()),
                artifact_indices: vec![0],
                artifact_paths: vec!["work/reply.md".to_owned()],
                asks: vec!["Is the date accurate?".to_owned()],
            },
        );
    }

    fn add_queue(&self, id: &str, state: &str, carries: bool, answer: Option<&str>, answer_source: Option<&str>) {
        self.queue.lock().unwrap().push(QueueItem {
            id: id.to_owned(),
            compartment: self.loc.compartment.clone(),
            state: state.to_owned(),
            carries,
            answer: answer.map(str::to_owned),
            answer_source: answer_source.map(str::to_owned),
        });
    }
}

impl Backend for FakeBackend {
    fn which_compartment(&self) -> Result<CompartmentLocation, String> {
        Ok(self.loc.clone())
    }
    fn holds(&self) -> Result<Vec<String>, String> {
        Ok(self.holds.lock().unwrap().clone())
    }
    fn queue_all(&self) -> Result<Vec<QueueItem>, String> {
        Ok(self.queue.lock().unwrap().clone())
    }
    fn work_show(&self, id: &str) -> Result<WorkInfo, String> {
        self.works.lock().unwrap().get(id).cloned().ok_or_else(|| format!("work {id} not found"))
    }
    fn work_accepted_artifacts(&self, _specs: &[String]) -> Result<Vec<ArtifactRef>, String> {
        Ok(self.accepted.lock().unwrap().clone())
    }
    fn check_drop(&self, _source: &str, _name: &str) -> Result<Option<DropObservation>, String> {
        if let Some(err) = self.drop_error.lock().unwrap().clone() {
            return Err(err);
        }
        if let Some(scope) = self.hold_during_drop.lock().unwrap().take() {
            self.holds.lock().unwrap().push(scope);
        }
        Ok(self.drop_file.lock().unwrap().clone())
    }
    fn work_open(&self, goal: &str, artifacts: &[String], asks: &[String], source: Option<(&str, &str)>) -> Result<OpenedWork, String> {
        let mut opened = self.opened.lock().unwrap();
        let n = opened.len() + 1;
        let id = format!("w-new-{n}");
        let sha = "b".repeat(64);
        opened.push((goal.to_owned(), artifacts.to_vec(), asks.to_vec(), source.map(|(r, s)| (r.to_owned(), s.to_owned()))));
        drop(opened);
        self.add_work(&id, "open", &sha);
        Ok(OpenedWork { work_id: id, opened_sha256: sha })
    }
    fn work_run(&self, id: &str) -> Result<Value, String> {
        self.work_runs.lock().unwrap().push(id.to_owned());
        Ok(json!({ "schema": "cpt.work-run/1", "items": [] }))
    }
    fn ask(&self, role: &str, reference: &str, prompt: &str) -> Result<AskResult, String> {
        if let Some(err) = self.fail_ask.lock().unwrap().clone() {
            return Err(err);
        }
        self.asks.lock().unwrap().push((role.to_owned(), reference.to_owned(), prompt.to_owned()));
        Ok(AskResult { run_id: Some("r-123".to_owned()) })
    }
    fn sessions_by_ref(&self, _reference: &str) -> Result<Vec<SessionLaunch>, String> {
        Ok(self.sessions.lock().unwrap().clone())
    }
}

fn setup() -> (Local, MemLease, FakeBackend) {
    let db = Local::new(&store::migrations());
    (db, MemLease::default(), FakeBackend::new("company-a"))
}

fn validate_against(schema_path: &str, value: &Value) {
    let raw = std::fs::read_to_string(schema_path).unwrap();
    let mut schema: Value = serde_json::from_str(&raw).unwrap();
    schema.as_object_mut().unwrap().remove("$id");
    let v = jsonschema::validator_for(&schema).unwrap();
    assert!(v.is_valid(value), "{schema_path}: {:?}", v.iter_errors(value).map(|e| e.to_string()).collect::<Vec<_>>());
}

#[test]
fn queue_trigger_dispatches_once_with_briefing_and_never_stores_answer_body() {
    let (db, lease, backend) = setup();
    let hash = "a".repeat(64);
    backend.add_work("w1", "open", &hash);
    backend.add_queue("q1", "open", false, None, None);

    let rec = engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Queue { question_id: "q1".to_owned(), require_source: AnswerSourceFilter::Operator },
            action: ContinueAction::Ask { role: "writer".to_owned(), work_id: Some("w1".to_owned()), work_opened_sha256: Some(hash) },
            note: Some("Draft follow-up".to_owned()),
            expires_unix: None,
        },
        100,
    )
    .unwrap();
    validate_against("schemas/cpt.resume-wait-1.schema.json", &rec.to_json());

    let r1 = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 105).unwrap();
    assert_eq!(r1.waiting, 1);
    assert!(r1.dispatched.is_empty());

    let secret_answer = "SECRET_BODY_RENEWAL_APRIL_1";
    backend.queue.lock().unwrap()[0].state = "answered".to_owned();
    backend.queue.lock().unwrap()[0].answer = Some(secret_answer.to_owned());
    backend.queue.lock().unwrap()[0].answer_source = Some("operator".to_owned());

    let dry = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), true, 16, 110).unwrap();
    assert_eq!(dry.dispatched.len(), 1);
    assert!(backend.asks.lock().unwrap().is_empty());
    assert_eq!(store::get_wait(&db, &rec.id).unwrap().unwrap().status, WaitStatus::Waiting);

    let r2 = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 115).unwrap();
    assert_eq!(r2.dispatched.len(), 1);
    let asks = backend.asks.lock().unwrap();
    assert_eq!(asks.len(), 1);
    assert!(asks[0].2.contains(secret_answer));
    assert!(asks[0].2.contains("waiting for answer"));
    assert!(asks[0].2.contains("route metadata is not proof of identity"));
    drop(asks);

    let stored = store::get_wait(&db, &rec.id).unwrap().unwrap();
    assert_eq!(stored.status, WaitStatus::Done);
    assert_eq!(stored.updated_unix, 115); // deterministic now_unix
    let serialized = serde_json::to_string(&stored).unwrap();
    assert!(!serialized.contains(secret_answer), "raw answer leaked into store: {serialized}");
    assert!(stored.trigger_summary.as_ref().unwrap().answer_sha256.is_some());

    let r3 = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 120).unwrap();
    assert!(r3.dispatched.is_empty());
}

#[test]
fn register_rejects_missing_carried_closed_queue_and_ended_work() {
    let (db, _lease, backend) = setup();
    let act = ContinueAction::Ask { role: "writer".to_owned(), work_id: None, work_opened_sha256: None };

    // Missing question
    assert!(engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Queue { question_id: "q-missing".to_owned(), require_source: AnswerSourceFilter::Any },
            action: act.clone(),
            note: None,
            expires_unix: None,
        },
        100,
    )
    .unwrap_err()
    .contains("not found"));

    // Carried question rejected upfront
    backend.add_queue("q-carried", "open", true, None, None);
    assert!(engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Queue { question_id: "q-carried".to_owned(), require_source: AnswerSourceFilter::Any },
            action: act.clone(),
            note: None,
            expires_unix: None,
        },
        100,
    )
    .unwrap_err()
    .contains("carried_question_requires_person"));

    // Closed unanswered question rejected upfront
    backend.add_queue("q-closed", "closed", false, None, None);
    assert!(engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Queue { question_id: "q-closed".to_owned(), require_source: AnswerSourceFilter::Any },
            action: act.clone(),
            note: None,
            expires_unix: None,
        },
        100,
    )
    .unwrap_err()
    .contains("already closed"));

    // Rejected predecessor work
    let h1 = "1".repeat(64);
    backend.add_work("w-rej", "rejected", &h1);
    assert!(engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::WorkAccepted { work_id: "w-rej".to_owned(), opened_sha256: h1 },
            action: act.clone(),
            note: None,
            expires_unix: None
        },
        100,
    )
    .unwrap_err()
    .contains("already rejected"));

    // Ended matter predecessor work
    let h2 = "2".repeat(64);
    backend.add_work("w-ended", "open", &h2);
    backend.works.lock().unwrap().get_mut("w-ended").unwrap().matter_ended = Some("abandoned".to_owned());
    assert!(engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::WorkAccepted { work_id: "w-ended".to_owned(), opened_sha256: h2 },
            action: act,
            note: None,
            expires_unix: None
        },
        100,
    )
    .unwrap_err()
    .contains("ended matter"));
}

#[test]
fn carried_queue_question_marked_after_registration_is_blocked() {
    let (db, lease, backend) = setup();
    backend.add_queue("q9", "open", false, None, None);
    let rec = engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Queue { question_id: "q9".to_owned(), require_source: AnswerSourceFilter::Any },
            action: ContinueAction::Ask { role: "writer".to_owned(), work_id: None, work_opened_sha256: None },
            note: None,
            expires_unix: None,
        },
        100,
    )
    .unwrap();
    {
        let mut q = backend.queue.lock().unwrap();
        q[0].carries = true;
        q[0].state = "answered".to_owned();
        q[0].answer = Some("CONFIDENTIAL_FROM_B".to_owned());
        q[0].answer_source = Some("operator".to_owned());
    }
    let r = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 110).unwrap();
    assert_eq!(r.blocked, 1);
    assert!(backend.asks.lock().unwrap().is_empty());
    let stored = store::get_wait(&db, &rec.id).unwrap().unwrap();
    assert_eq!(stored.status, WaitStatus::Blocked);
    assert_eq!(stored.blocked_reason.as_deref(), Some("carried_question_requires_person"));
}

#[test]
fn require_source_rejects_mismatched_route() {
    let (db, lease, backend) = setup();
    backend.add_queue("q2", "answered", false, Some("agent reply"), Some("agent"));
    let rec = engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Queue { question_id: "q2".to_owned(), require_source: AnswerSourceFilter::Operator },
            action: ContinueAction::OpenWork { goal: "Follow up".to_owned(), artifacts: vec!["work/followup.md".to_owned()], asks: vec![], role: None },
            note: None,
            expires_unix: None,
        },
        100,
    )
    .unwrap();
    let r = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 110).unwrap();
    assert_eq!(r.blocked, 1);
    assert!(backend.opened.lock().unwrap().is_empty());
    let stored = store::get_wait(&db, &rec.id).unwrap().unwrap();
    assert!(stored.blocked_reason.unwrap().starts_with("answer_source_mismatch"));
}

#[test]
fn partial_open_work_retry_reuses_opened_work_without_duplicate() {
    let (db, lease, backend) = setup();
    let drop_sha = "d".repeat(64);
    *backend.fail_ask.lock().unwrap() = Some("model unavailable".to_owned());
    let drop_rec = engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Drop { source: "meeting-notes".to_owned(), name: "renewal.md".to_owned() },
            action: ContinueAction::OpenWork {
                goal: "Draft renewal reply".to_owned(),
                artifacts: vec!["work/reply.md".to_owned()],
                asks: vec![],
                role: Some("writer".to_owned()),
            },
            note: None,
            expires_unix: None,
        },
        100,
    )
    .unwrap();
    *backend.drop_file.lock().unwrap() = Some(DropObservation { rel_path: "inbox/meeting-notes/renewal.md".to_owned(), sha256: drop_sha.clone(), bytes: 42 });

    let r1 = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 110).unwrap();
    assert_eq!(r1.failed, 1);
    assert_eq!(backend.opened.lock().unwrap().len(), 1);
    // Verify provenance source_sha256 was passed to work_open.
    assert_eq!(backend.opened.lock().unwrap()[0].3.as_ref().map(|(_, s)| s.as_str()), Some(drop_sha.as_str()));

    let stored = store::get_wait(&db, &drop_rec.id).unwrap().unwrap();
    assert_eq!(stored.status, WaitStatus::Failed);
    assert_eq!(stored.result.as_ref().unwrap().opened_work.as_deref(), Some("w-new-1"));

    // Retry resets to waiting while preserving opened_work & opened_sha256.
    let retried = engine::retry_wait(&backend, &lease, &db, &drop_rec.id, 120).unwrap();
    assert_eq!(retried.status, WaitStatus::Waiting);
    assert_eq!(retried.result.as_ref().unwrap().opened_work.as_deref(), Some("w-new-1"));
    assert_eq!(retried.result.as_ref().unwrap().error, None);

    // Second tick succeeds and reuses w-new-1 without opening a second Work.
    *backend.fail_ask.lock().unwrap() = None;
    let r2 = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 125).unwrap();
    assert_eq!(r2.dispatched.len(), 1);
    assert_eq!(r2.dispatched[0]["status"], "done");
    assert_eq!(r2.dispatched[0]["opened_work"], "w-new-1");
    assert_eq!(backend.opened.lock().unwrap().len(), 1, "must not open duplicate work on retry");
    assert_eq!(backend.asks.lock().unwrap().len(), 1);
}

#[test]
fn expiry_matter_ended_and_transient_drop_error() {
    let (db, lease, backend) = setup();

    // Expired wait cancels without dispatching.
    let exp_rec = engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Drop { source: "notes".to_owned(), name: "late.md".to_owned() },
            action: ContinueAction::OpenWork { goal: "Late".to_owned(), artifacts: vec!["work/late.md".to_owned()], asks: vec![], role: None },
            note: None,
            expires_unix: Some(150),
        },
        100,
    )
    .unwrap();
    *backend.drop_file.lock().unwrap() = Some(DropObservation { rel_path: "inbox/notes/late.md".to_owned(), sha256: "3".repeat(64), bytes: 10 });
    let r = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 150).unwrap();
    assert_eq!(r.expired, 1);
    assert_eq!(r.cancelled, 1);
    assert!(r.dispatched.is_empty());
    let stored = store::get_wait(&db, &exp_rec.id).unwrap().unwrap();
    assert_eq!(stored.status, WaitStatus::Cancelled);
    assert_eq!(stored.cancel_reason.as_deref(), Some("wait_expired"));

    // Transient drop error keeps waiting and records a warning.
    *backend.drop_error.lock().unwrap() = Some("drop file inbox/notes/race.md changed while being inspected".to_owned());
    let race_rec = engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Drop { source: "notes".to_owned(), name: "race.md".to_owned() },
            action: ContinueAction::OpenWork { goal: "Race".to_owned(), artifacts: vec!["work/race.md".to_owned()], asks: vec![], role: None },
            note: None,
            expires_unix: None,
        },
        100,
    )
    .unwrap();
    let rt = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 110).unwrap();
    assert_eq!(rt.waiting, 1);
    assert_eq!(rt.warnings.len(), 1);
    assert_eq!(store::get_wait(&db, &race_rec.id).unwrap().unwrap().status, WaitStatus::Waiting);

    // Matter ended cancels a WorkAccepted wait.
    let h = "a".repeat(64);
    backend.add_work("w-mat", "open", &h);
    let mat_rec = engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::WorkAccepted { work_id: "w-mat".to_owned(), opened_sha256: h },
            action: ContinueAction::OpenWork { goal: "After".to_owned(), artifacts: vec!["work/after.md".to_owned()], asks: vec![], role: None },
            note: None,
            expires_unix: None,
        },
        100,
    )
    .unwrap();
    backend.works.lock().unwrap().get_mut("w-mat").unwrap().matter_ended = Some("done".to_owned());
    *backend.drop_error.lock().unwrap() = None;
    let rm = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 120).unwrap();
    assert_eq!(rm.cancelled, 2);
    let mat_stored = store::get_wait(&db, &mat_rec.id).unwrap().unwrap();
    assert_eq!(mat_stored.status, WaitStatus::Cancelled);
    assert_eq!(mat_stored.cancel_reason.as_deref(), Some("predecessor_work_matter_ended"));
}

#[test]
fn holds_suppress_dispatch_and_active_limit_is_enforced() {
    let (db, lease, backend) = setup();
    let rec = engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Drop { source: "notes".to_owned(), name: "a.md".to_owned() },
            action: ContinueAction::OpenWork { goal: "Do work".to_owned(), artifacts: vec!["work/out.md".to_owned()], asks: vec![], role: None },
            note: None,
            expires_unix: None,
        },
        100,
    )
    .unwrap();
    *backend.drop_file.lock().unwrap() = Some(DropObservation { rel_path: "inbox/notes/a.md".to_owned(), sha256: "1".repeat(64), bytes: 10 });

    for scope in ["all", "compartment:company-a", "ext:resume/company-a", &format!("ext:resume/company-a/{}", rec.id)] {
        *backend.holds.lock().unwrap() = vec![scope.to_owned()];
        let r = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 110).unwrap();
        assert!(!r.skipped_held.is_empty(), "scope {scope} should hold");
        assert!(backend.opened.lock().unwrap().is_empty(), "scope {scope} must not dispatch");
        assert_eq!(store::get_wait(&db, &rec.id).unwrap().unwrap().status, WaitStatus::Waiting);
    }

    backend.holds.lock().unwrap().clear();
    *backend.hold_during_drop.lock().unwrap() = Some(format!("ext:resume/company-a/{}", rec.id));
    let held = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 115).unwrap();
    assert_eq!(held.skipped_held, vec![format!("company-a/{}", rec.id)]);
    assert_eq!(held.waiting, 1);
    assert!(held.dispatched.is_empty());
    assert!(backend.opened.lock().unwrap().is_empty());
    assert_eq!(store::get_wait(&db, &rec.id).unwrap().unwrap().status, WaitStatus::Waiting);

    *backend.holds.lock().unwrap() = vec!["compartment:company-a-2".to_owned(), "ext:resume/company-a-2".to_owned()];
    let r = engine::tick_compartment(&backend, &lease, &db, &Settings::default(), false, 16, 120).unwrap();
    assert_eq!(r.dispatched.len(), 1);
    assert_eq!(store::get_wait(&db, &rec.id).unwrap().unwrap().status, WaitStatus::Done);

    // Fill up to MAX_ACTIVE_WAITS_PER_COMPARTMENT and verify next insert is refused.
    for i in 0..MAX_ACTIVE_WAITS_PER_COMPARTMENT {
        engine::register_wait(
            &backend,
            &db,
            RegisterRequest {
                trigger: WaitTrigger::Drop { source: "notes".to_owned(), name: format!("f{i}.md") },
                action: ContinueAction::OpenWork { goal: "Cap".to_owned(), artifacts: vec!["work/c.md".to_owned()], asks: vec![], role: None },
                note: None,
                expires_unix: None,
            },
            100,
        )
        .unwrap();
    }
    let err = engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Drop { source: "notes".to_owned(), name: "overflow.md".to_owned() },
            action: ContinueAction::OpenWork { goal: "Cap".to_owned(), artifacts: vec!["work/c.md".to_owned()], asks: vec![], role: None },
            note: None,
            expires_unix: None,
        },
        100,
    )
    .unwrap_err();
    assert!(err.contains("active waits"), "{err}");
}

#[test]
fn claim_is_exclusive_and_retry_covers_dispatching_and_blocked() {
    let (db, lease, backend) = setup();
    let rec = engine::register_wait(
        &backend,
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Drop { source: "notes".to_owned(), name: "crash.md".to_owned() },
            action: ContinueAction::Ask { role: "writer".to_owned(), work_id: None, work_opened_sha256: None },
            note: None,
            expires_unix: None,
        },
        100,
    )
    .unwrap();
    let summary = Default::default();
    let g1 = store::claim_for_dispatch(&lease, &db, &rec.id, "resume:ref-1", &summary, 100, 3600).unwrap();
    assert!(g1.is_some());
    let g2 = store::claim_for_dispatch(&lease, &db, &rec.id, "resume:ref-2", &summary, 105, 3600).unwrap();
    assert!(g2.is_none());

    // Simulate a crash leaving a live lease (3600s heartbeat never fires during this test).
    std::mem::forget(g1);
    let key = store::lease_key(&rec.id);
    let cur = lease.lease_get(&key).unwrap();
    lease.lease_cas(&key, &json!({"pid": 99999, "until": 5000}), cur.version).unwrap();

    assert!(engine::retry_wait(&backend, &lease, &db, &rec.id, 200).unwrap_err().contains("live dispatch lease"));

    backend.sessions.lock().unwrap().push(SessionLaunch { run: "r-run".to_owned(), status: "running".to_owned() });
    assert!(engine::retry_wait(&backend, &lease, &db, &rec.id, 6000).unwrap_err().contains("running session"));

    backend.sessions.lock().unwrap()[0].status = "ended".to_owned();
    let retried = engine::retry_wait(&backend, &lease, &db, &rec.id, 6000).unwrap();
    assert_eq!(retried.status, WaitStatus::Waiting);
    assert!(retried.dispatch_ref.is_none());
    assert_eq!(retried.retired_refs, vec!["resume:ref-1".to_owned()]);

    // Blocked wait can also be retried.
    assert!(store::mark_blocked(&db, &rec.id, "temporary", None, 6010).unwrap());
    let unblocked = engine::retry_wait(&backend, &lease, &db, &rec.id, 6020).unwrap();
    assert_eq!(unblocked.status, WaitStatus::Waiting);
    assert!(unblocked.blocked_reason.is_none());
}

#[test]
fn settings_validation_panel_table_shape_and_briefing_truncation() {
    let bad: Result<Settings, _> = serde_json::from_value(json!({ "unknown_key": true }));
    assert!(bad.is_err());
    let s = Settings { max_per_tick: 0, ..Settings::default() };
    assert!(s.validate().is_err());

    let db = Local::new(&store::migrations());
    let mut rec = engine::register_wait(
        &FakeBackend::new("company-a"),
        &db,
        RegisterRequest {
            trigger: WaitTrigger::Drop { source: "docs".to_owned(), name: "note.md".to_owned() },
            action: ContinueAction::OpenWork { goal: "Review note".to_owned(), artifacts: vec!["work/review.md".to_owned()], asks: vec![], role: None },
            note: Some("Check dates".to_owned()),
            expires_unix: None,
        },
        1000,
    )
    .unwrap();
    rec.status = WaitStatus::Blocked;
    rec.blocked_reason = Some("carried_question_requires_person".to_owned());

    let rendered =
        panel::render_panel(&json!({ "schema": "cpt.panel-request/1", "panel": "resume", "locale": "ja" }), &[("company-a".to_owned(), vec![rec])], None, &[]);
    validate_against("../console/schemas/cpt.panel-1.schema.json", &rendered);
    assert_eq!(rendered["badge"], 1);
    assert_eq!(rendered["actions"][0]["kind"], "program");
    assert_eq!(rendered["actions"][0]["name"], "tick:*");
    let row = &rendered["view"]["rows"][0];
    assert_eq!(row["compartment"], "company-a");
    assert!(row["key"].as_str().unwrap().starts_with("company-a:"));
    assert_eq!(row["cells"]["status"], "保留");
    assert!(row["cells"]["detail"].as_str().unwrap().contains("他区画"));
    assert_eq!(row["actions"].as_array().unwrap().len(), 2);

    let long_answer = "x".repeat(MAX_BRIEF_ANSWER + 50);
    let brief = build_briefing(
        Some(&WorkBrief { id: "w1".to_owned(), goal: "Reply".to_owned(), status: "open".to_owned(), ..Default::default() }),
        &TriggerBrief::QueueAnswer {
            question_id: "q1".to_owned(),
            answer_source: Some("operator".to_owned()),
            answer_text: long_answer,
            fence: "abc123def456".to_owned(),
        },
        Some("be concise"),
    );
    assert!(brief.contains("[abc123def456:begin]"));
    assert!(brief.contains("[truncated to 8000 chars]"));
    assert!(brief.contains("[abc123def456:end]"));
    assert!(brief.contains("Operator note: be concise"));
}

#[test]
fn drop_name_and_relative_path_reject_traversal_and_hidden() {
    assert!(cpt_resume::model::validate_drop_name("../secret.md").is_err());
    assert!(cpt_resume::model::validate_drop_name(".hidden.md").is_err());
    assert!(cpt_resume::model::validate_drop_name("sub/.hidden").is_err());
    assert!(cpt_resume::model::validate_drop_name("/abs/path.md").is_err());
    assert!(cpt_resume::model::validate_drop_name("sub/renewal.md").is_ok());
}
