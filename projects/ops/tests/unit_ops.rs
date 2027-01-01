use cpt_client::settings_check::answer;
use cpt_client::Error;
use cpt_ops::model::{
    check_settings, validate_goal_text, DesiredLoop, Goal, GoalKind, GoalStatus, OpsState, OutcomeStatus, PlanAction, RepairClass, RepairCounter,
    RepairStrategy, Settings, MAX_GOAL_BYTES,
};
use cpt_ops::observe::{
    ActView, CompartmentView, ConfigFileView, DigestRuleView, HoldView, IntakeView, LoopRecordView, LoopView, Observation, WatchView, WorkView,
};
use cpt_ops::panel::{build_panel, parse_panel_request, request_locale};
use cpt_ops::planner::{compile_goal_deterministic, merge_loops_toml, parse_cadence_seconds, parse_llm_plan, plan_goal};
use cpt_ops::reconcile::{execute_action, OpsBackend};
use cpt_ops::repair::diagnose;
use cpt_ops::runner::{list_goals, say, set_goal_status, show_goal, status_snapshot, tick};
use cpt_ops::store::{update_state, InMemoryStore, StateStore};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

struct MockBackend {
    calls: RefCell<Vec<String>>,
    fail_with: Option<Error>,
    seen_if_shas: RefCell<Vec<Option<String>>>,
}

impl MockBackend {
    fn new() -> Self {
        Self { calls: RefCell::new(Vec::new()), fail_with: None, seen_if_shas: RefCell::new(Vec::new()) }
    }

    fn failing(kind: &str, msg: &str) -> Self {
        Self { calls: RefCell::new(Vec::new()), fail_with: Some(Error { kind: kind.into(), message: msg.into() }), seen_if_shas: RefCell::new(Vec::new()) }
    }

    fn record(&self, s: impl Into<String>) {
        self.calls.borrow_mut().push(s.into());
    }
}

impl OpsBackend for MockBackend {
    fn ensure_compartment(&self, name: &str) -> Result<Value, Error> {
        self.record(format!("ensure_compartment:{name}"));
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "path": format!("/tmp/tree/{name}") }))
    }

    fn install_intake_schedule(&self, every_seconds: u64) -> Result<Value, Error> {
        self.record(format!("install_intake_schedule:{every_seconds}"));
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "output": "installed" }))
    }

    fn put_loops_toml(&self, text: &str, if_sha256: Option<&str>) -> Result<Value, Error> {
        self.record("put_loops_toml");
        self.seen_if_shas.borrow_mut().push(if_sha256.map(str::to_owned));
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "sha256": cpt_client::sha256_hex(text.as_bytes()), "written": true }))
    }

    fn accept_config_file(&self, file: &str, sha256: &str) -> Result<Value, Error> {
        self.record(format!("accept_config_file:{file}:{sha256}"));
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "schema": "cpt.ext-accept/1", "accepted": true, "file": file, "sha256": sha256 }))
    }

    fn loop_schedule_show(&self, name: &str) -> Result<Value, Error> {
        self.record(format!("loop_schedule_show:{name}"));
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "schema": "cpt.loop-schedule/1", "name": name, "every_seconds": 300, "installed": false, "files": [] }))
    }

    fn install_loop_schedule(&self, name: &str) -> Result<Value, Error> {
        self.record(format!("install_loop_schedule:{name}"));
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "output": "installed" }))
    }

    fn watch_schedule_show(&self) -> Result<Value, Error> {
        self.loop_schedule_show("watch")
    }

    fn install_watch_schedule(&self) -> Result<Value, Error> {
        self.record("install_watch_schedule");
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "output": "installed" }))
    }

    fn unhold(&self, scope: &str) -> Result<Value, Error> {
        self.record(format!("unhold:{scope}"));
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "schema": "cpt.hold/1", "scope": scope, "held": false }))
    }

    fn run_work(&self, id: &str) -> Result<Value, Error> {
        self.record(format!("run_work:{id}"));
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "schema": "cpt.work-run/1", "items": [] }))
    }

    fn open_work(&self, _compartment_dir: &Path, goal: &str, _artifact: &str, reference: &str) -> Result<Value, Error> {
        self.record(format!("open_work:{reference}:{goal}"));
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "schema": "cpt.work-open/1", "work": "w1" }))
    }

    fn intake_put(&self, compartment: &str, source: &str, name: &str, _text: &str) -> Result<Value, Error> {
        self.record(format!("intake_put:{compartment}:{source}:{name}"));
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "schema": "cpt.intake-put/1", "compartment": compartment, "source": source, "path": name, "sha256": "a".repeat(64) }))
    }

    fn inform_person(&self, reference: &str, _text: &str) -> Result<Option<Value>, Error> {
        self.record(format!("inform_person:{reference}"));
        Ok(None)
    }
}

fn validate_schema_at(schema_path: &Path, value: &Value) {
    let schema: Value = serde_json::from_str(&std::fs::read_to_string(schema_path).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    validator.validate(value).unwrap_or_else(|e| panic!("schema {} validation failed: {e}\nvalue: {value}", schema_path.display()));
}

fn validate_ops_schema(schema_file: &str, value: &Value) {
    let schema_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas").join(schema_file);
    validate_schema_at(&schema_path, value);
}

fn base_settings() -> Settings {
    Settings::for_root(PathBuf::from("/tmp/ops-tree")).unwrap()
}

#[test]
fn parses_japanese_and_english_cadences() {
    assert_eq!(parse_cadence_seconds("1時間おきにメールをチェック"), Some(3600));
    assert_eq!(parse_cadence_seconds("30分ごとに巡回"), Some(1800));
    assert_eq!(parse_cadence_seconds("毎時実行"), Some(3600));
    assert_eq!(parse_cadence_seconds("毎日レポート"), Some(86_400));
    assert_eq!(parse_cadence_seconds("every 15m poll"), Some(900));
    assert_eq!(parse_cadence_seconds("every 2 hours"), Some(7200));
}

#[test]
fn compiles_mail_dispatch_and_browser_approval_goals_and_matches_schemas() {
    let settings = base_settings();
    let obs = Observation {
        compartments: vec![
            CompartmentView {
                compartment: "mail-hub".into(),
                folder: "/tmp/ops-tree/mail-hub".into(),
                allow: vec!["claude".into(), "gmail".into()],
                roles: vec!["classifier".into()],
                intake_sources: vec!["inbox-mail".into()],
                error: None,
            },
            CompartmentView {
                compartment: "ringi".into(),
                folder: "/tmp/ops-tree/ringi".into(),
                allow: vec!["claude".into(), "browser".into()],
                roles: vec!["reviewer".into()],
                intake_sources: vec![],
                error: None,
            },
        ],
        intakes: vec![IntakeView { compartment: "mail-hub".into(), armed: true, missing: vec![], label_error: None }],
        ..Default::default()
    };

    let (kind, desired, plan) = compile_goal_deterministic("g1", "1時間おきにメールをチェックして各コンパートメントにアクションを振り分けて", &obs, &settings);
    assert_eq!(kind, GoalKind::MailDispatch);
    assert_eq!(desired.intake_schedule.unwrap().every_seconds, 3600);
    assert!(plan.person_needs.is_empty());
    validate_ops_schema("cpt.ops-plan-1.schema.json", &serde_json::to_value(&plan).unwrap());

    let (kind2, desired2, plan2) = compile_goal_deterministic("g2", "ブラウザで稟議の確認と承認をしておいて", &obs, &settings);
    assert_eq!(kind2, GoalKind::BrowserApproval);
    assert_eq!(desired2.works.len(), 1);
    assert_eq!(desired2.works[0].compartment, "ringi");
    assert!(plan2.person_needs.is_empty());
    validate_ops_schema("cpt.ops-plan-1.schema.json", &serde_json::to_value(&plan2).unwrap());
}

#[test]
fn merges_loops_toml_idempotently_and_preserves_other_loops() {
    let existing = r#"[loop.existing]
compartment = "acme"
program = "/usr/local/bin/cpt-desk"
args = ["--settings", "{cpt}", "tick"]
every = "5m"
"#;
    let desired = DesiredLoop {
        name: "ops-outer".into(),
        compartment: "self".into(),
        program: "/usr/local/bin/cpt-ops".into(),
        args: vec!["tick".into(), "--live".into()],
        every: "10m".into(),
        stall_after: None,
        timeout: None,
        sha256: None,
        schedule: true,
    };
    let (merged, changed) = merge_loops_toml(existing, &desired).unwrap();
    assert!(changed);
    assert!(merged.contains("[loop.existing]"));
    assert!(merged.contains("[loop.ops-outer]"));

    let (merged2, changed2) = merge_loops_toml(&merged, &desired).unwrap();
    assert!(!changed2);
    assert_eq!(merged, merged2);
}

#[test]
fn repair_engine_enforces_three_classes_cooldown_budget_and_act_safety() {
    let mut settings = base_settings();
    settings.max_repairs_per_target = 2;
    settings.repair_cooldown_seconds = 60;
    settings.shadow_promote_min_agreed = 5;

    let obs = Observation {
        acts: vec![ActView {
            act: "ringi/a1".into(),
            compartment: "ringi".into(),
            status: "unsettled".into(),
            outcome: Some("unknown".into()),
            tool: Some("approve".into()),
            effect: Some("irreversible".into()),
            waits: Some("no answer came".into()),
            requires_settlement: None,
            next: Some("cpt act settle ringi/a1 made|not-made".into()),
        }],
        holds: vec![
            HoldView { scope: "loop:mail-check".into(), reason: "breaker".into(), by: "breaker".into(), at: "2026-12-17T00:00:00Z".into() },
            HoldView {
                scope: "loop:disagreed-loop".into(),
                reason: "breaker: the person disagreed with sampled decision 1".into(),
                by: "breaker".into(),
                at: "2026-12-17T00:00:00Z".into(),
            },
            HoldView {
                scope: "loop:ringi-poll".into(),
                reason: "breaker: 3 failures in a row".into(),
                by: "breaker".into(),
                at: "2026-12-17T00:00:00Z".into(),
            },
            HoldView { scope: "all".into(), reason: "manual pause".into(), by: "person:taro".into(), at: "2026-12-17T00:00:00Z".into() },
        ],
        loops: vec![
            LoopView {
                name: "never-started".into(),
                compartment: "mail-hub".into(),
                every_seconds: 300,
                stall_after_seconds: 900,
                stalled: Some("installed 20m ago, never started by the OS".into()),
                record: LoopRecordView { installed_at: Some(100), started_at: None, ..Default::default() },
            },
            LoopView {
                name: "ringi-poll".into(),
                compartment: "ringi".into(),
                every_seconds: 300,
                stall_after_seconds: 900,
                stalled: Some("installed 20m ago, never started by the OS".into()),
                record: LoopRecordView { installed_at: Some(100), started_at: None, ..Default::default() },
            },
        ],
        watch: Some(WatchView { every_seconds: 600, installed_at: Some(100), last_at: None, late: Some("watch late".into()) }),
        works: vec![
            WorkView {
                id: "ringi:w1".into(),
                compartment: "ringi".into(),
                work: "w1".into(),
                status: "open".into(),
                stands: "due".into(),
                goal: "approve".into(),
                last_error: Some("429 rate limit exceeded".into()),
                ..Default::default()
            },
            WorkView {
                id: "mail-hub:w2".into(),
                compartment: "mail-hub".into(),
                work: "w2".into(),
                status: "open".into(),
                stands: "due".into(),
                goal: "mail".into(),
                last_error: Some("503 service temporarily unavailable".into()),
                ..Default::default()
            },
            WorkView {
                id: "mail-hub:w3".into(),
                compartment: "mail-hub".into(),
                work: "w3".into(),
                status: "open".into(),
                stands: "stuck".into(),
                goal: "stuck work".into(),
                wants: Some("needs fix".into()),
                ..Default::default()
            },
            WorkView {
                id: "mail-hub:w4".into(),
                compartment: "mail-hub".into(),
                work: "w4".into(),
                status: "open".into(),
                stands: "due".into(),
                goal: "auth fail".into(),
                last_error: Some("401 unauthorized login expired".into()),
                ..Default::default()
            },
            WorkView {
                id: "mail-hub:w5".into(),
                compartment: "mail-hub".into(),
                work: "w5".into(),
                status: "delivered".into(),
                stands: "delivered".into(),
                goal: "review waiting".into(),
                last_error: Some("503 service temporarily unavailable".into()),
                ..Default::default()
            },
            WorkView {
                id: "mail-hub:w6".into(),
                compartment: "mail-hub".into(),
                work: "w6".into(),
                status: "open".into(),
                stands: "due".into(),
                goal: "rate limited".into(),
                last_error: Some("429 rate limit exceeded".into()),
                waits: Some(json!({ "limited_until": 20_000 })),
                ..Default::default()
            },
        ],
        digest_rules: vec![
            DigestRuleView {
                id: "r-dispatch".into(),
                decision: "dispatch".into(),
                compartment: "*".into(),
                mode: "shadow".into(),
                agreed: 8,
                disagreed: 0,
                agreed_in_a_row: 6,
                shadowed_by: None,
            },
            DigestRuleView {
                id: "r-shadowed".into(),
                decision: "dispatch".into(),
                compartment: "*".into(),
                mode: "shadow".into(),
                agreed: 20,
                disagreed: 0,
                agreed_in_a_row: 20,
                shadowed_by: Some("r-dispatch".into()),
            },
            DigestRuleView {
                id: "r-broken-streak".into(),
                decision: "dispatch".into(),
                compartment: "*".into(),
                mode: "shadow".into(),
                agreed: 12,
                disagreed: 0,
                agreed_in_a_row: 3,
                shadowed_by: None,
            },
        ],
        ..Default::default()
    };

    let state = OpsState::default();
    let (diags, suggestions) = diagnose(&obs, &state, &settings, 10_000);

    // Unknown act triggers Class 3 AND blocks transient retry, breaker unhold, and loop reinstall in `ringi`!
    assert!(diags.iter().any(|d| d.target == "act:ringi/a1" && d.class == RepairClass::Class3EscalatePerson));
    assert!(diags.iter().any(|d| d.target == "work:ringi:w1" && d.class == RepairClass::Class3EscalatePerson));
    assert!(diags.iter().any(|d| d.target == "hold:loop:ringi-poll" && d.class == RepairClass::Class3EscalatePerson));
    assert!(diags.iter().any(|d| d.target == "loop-schedule:ringi-poll" && d.class == RepairClass::Class3EscalatePerson));

    // Breaker hold on loop:mail-check -> Class 1 UnholdScope; person-disagreed breaker & person hold -> Class 3
    assert!(diags.iter().any(|d| d.target == "hold:loop:mail-check"
        && d.class == RepairClass::Class1AutoRepair
        && matches!(d.strategy, Some(RepairStrategy::UnholdScope { .. }))));
    assert!(diags.iter().any(|d| d.target == "hold:loop:disagreed-loop" && d.class == RepairClass::Class3EscalatePerson));
    assert!(diags.iter().any(|d| d.target == "hold:all" && d.class == RepairClass::Class3EscalatePerson));

    // Never-started loop in unblocked compartment & late watch -> Class 1
    assert!(diags.iter().any(|d| d.target == "loop-schedule:never-started"
        && d.class == RepairClass::Class1AutoRepair
        && matches!(d.strategy, Some(RepairStrategy::ReinstallLoopSchedule { .. }))));
    assert!(diags
        .iter()
        .any(|d| d.target == "loop-watch" && d.class == RepairClass::Class1AutoRepair && matches!(d.strategy, Some(RepairStrategy::ReinstallWatchSchedule))));

    // Transient work in unblocked compartment -> Class 1; stuck -> Class 2; auth -> Class 3
    assert!(diags.iter().any(|d| d.target == "work:mail-hub:w2" && d.class == RepairClass::Class1AutoRepair));
    assert!(diags.iter().any(|d| d.target == "work:mail-hub:w3" && d.class == RepairClass::Class2ImprovementIssue));
    assert!(diags.iter().any(|d| d.target == "work:mail-hub:w4" && d.class == RepairClass::Class3EscalatePerson));

    // Delivered work & waits-blocked work are NOT retried
    assert!(!diags.iter().any(|d| d.target == "work:mail-hub:w5"));
    assert!(!diags.iter().any(|d| d.target == "work:mail-hub:w6"));

    // Shadow promotion suggestion: only unshadowed rule meeting agreed_in_a_row threshold
    assert_eq!(suggestions.len(), 1);
    assert_eq!(suggestions[0].rule_id, "r-dispatch");
    assert_eq!(suggestions[0].agreed, 6);

    // Exhausting budget escalates Class 1 -> Class 2
    let mut exhausted = OpsState::default();
    exhausted.repair_counts.insert("work:mail-hub:w2".into(), RepairCounter { attempts: 2, last_attempt_at: 9_900, last_reason: "429".into() });
    let (diags2, _) = diagnose(&obs, &exhausted, &settings, 10_000);
    assert!(diags2.iter().any(|d| d.target == "work:mail-hub:w2" && d.class == RepairClass::Class2ImprovementIssue));
}

#[test]
fn open_work_is_blocked_in_compartment_with_unsettled_act() {
    let settings = base_settings();
    let mut obs = Observation {
        acts: vec![ActView {
            act: "ringi/a1".into(),
            compartment: "ringi".into(),
            status: "unsettled".into(),
            outcome: Some("unknown".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut state = OpsState::default();
    let backend = MockBackend::new();
    let out = execute_action(
        &PlanAction::OpenWork { compartment: "ringi".into(), goal: "check ringi".into(), artifact: "work/report.md".into(), reference: "ops:g1:ringi".into() },
        &mut obs,
        &mut state,
        &settings,
        &backend,
        true,
        1000,
    );
    assert_eq!(out.status, OutcomeStatus::NeedsPerson);
    assert!(!backend.calls.borrow().iter().any(|c| c.starts_with("open_work:")));
}

#[test]
fn people_only_refusal_turns_into_needs_person_without_crashing() {
    let settings = base_settings();
    let mut obs = Observation::default();
    let mut state = OpsState::default();
    obs.intake_schedule = Some(cpt_ops::observe::IntakeScheduleView { registration: "absent".into(), ..Default::default() });
    let backend = MockBackend::failing("people_only", "cpt intake schedule install requires a rule");
    let out = execute_action(&PlanAction::EnsureIntakeSchedule { every_seconds: 3600 }, &mut obs, &mut state, &settings, &backend, true, 1000);
    assert_eq!(out.status, OutcomeStatus::NeedsPerson);
}

#[test]
fn ensure_intake_schedule_passes_every_seconds_and_multiple_loops_update_sha256() {
    let settings = base_settings();
    let mut obs =
        Observation { loops_config: Some(ConfigFileView { file: "loops.toml".into(), exists: false, sha256: None, text: None }), ..Default::default() };
    let mut state = OpsState::default();
    let backend = MockBackend::new();

    obs.intake_schedule = Some(cpt_ops::observe::IntakeScheduleView { registration: "absent".into(), ..Default::default() });
    let sched = execute_action(&PlanAction::EnsureIntakeSchedule { every_seconds: 3600 }, &mut obs, &mut state, &settings, &backend, true, 1000);
    assert_eq!(sched.status, OutcomeStatus::Applied);
    assert!(backend.calls.borrow().iter().any(|c| c == "install_intake_schedule:3600"));

    let loop_a = DesiredLoop {
        name: "loop-a".into(),
        compartment: "self".into(),
        program: "/bin/echo".into(),
        args: vec!["a".into()],
        every: "5m".into(),
        stall_after: None,
        timeout: None,
        sha256: None,
        schedule: false,
    };
    let loop_b = DesiredLoop {
        name: "loop-b".into(),
        compartment: "self".into(),
        program: "/bin/echo".into(),
        args: vec!["b".into()],
        every: "10m".into(),
        stall_after: None,
        timeout: None,
        sha256: None,
        schedule: false,
    };
    let out_a = execute_action(&PlanAction::EnsureLoop { desired: loop_a }, &mut obs, &mut state, &settings, &backend, true, 1001);
    let out_b = execute_action(&PlanAction::EnsureLoop { desired: loop_b }, &mut obs, &mut state, &settings, &backend, true, 1002);
    assert_eq!(out_a.status, OutcomeStatus::Applied);
    assert_eq!(out_b.status, OutcomeStatus::Applied);
    let shas = backend.seen_if_shas.borrow();
    assert_eq!(shas.len(), 2);
    assert_eq!(shas[0].as_deref(), Some(""));
    assert!(shas[1].as_deref().is_some_and(|s| s.len() == 64), "second loop must receive updated sha256: {shas:?}");
    assert!(obs.loops_config.as_ref().unwrap().text.as_deref().unwrap().contains("[loop.loop-a]"));
    assert!(obs.loops_config.as_ref().unwrap().text.as_deref().unwrap().contains("[loop.loop-b]"));
}

#[test]
fn dispatch_intake_drop_is_idempotent_across_ticks() {
    let settings = base_settings();
    let mut obs = Observation::default();
    let mut state = OpsState::default();
    let backend = MockBackend::new();
    let drop = PlanAction::DispatchIntakeDrop { compartment: "mail-hub".into(), source: "inbox".into(), name: "msg-1.md".into(), text: "hello".into() };
    let first = execute_action(&drop, &mut obs, &mut state, &settings, &backend, true, 1000);
    let second = execute_action(&drop, &mut obs, &mut state, &settings, &backend, true, 1010);
    assert_eq!(first.status, OutcomeStatus::Applied);
    assert_eq!(second.status, OutcomeStatus::AlreadyConverged);
    assert_eq!(backend.calls.borrow().iter().filter(|c| c.starts_with("intake_put:")).count(), 1);
}

#[test]
fn say_dry_run_does_not_persist_and_failed_observation_preserves_repairs() {
    let settings = base_settings();
    let store = InMemoryStore::new(OpsState::default());
    let backend = MockBackend::new();
    let cpt = cpt_client::Cpt::new("/nonexistent/cpt").in_dir(&settings.root);

    let dry = say(&cpt, &settings, &store, &backend, "1時間おきにメールチェックして振り分けて", true, 1000).unwrap();
    validate_ops_schema("cpt.ops-goal-1.schema.json", &dry);
    assert!(store.load_state().unwrap().goals.is_empty(), "dry_run must not save goal");

    // Missing observations cannot establish recovery.
    update_state(&store, |s| {
        s.repair_counts.insert("work:mail-hub:old".into(), RepairCounter { attempts: 2, last_attempt_at: 900, last_reason: "429".into() });
        Ok(())
    })
    .unwrap();
    tick(&cpt, &settings, &store, &backend, true, 1010).unwrap();
    assert!(store.load_state().unwrap().repair_counts.contains_key("work:mail-hub:old"));
}

#[test]
fn cas_conflict_retries_and_tick_preserves_concurrent_say_and_pause() {
    struct ConflictOnceStore {
        inner: InMemoryStore,
        fail_first_cas: RefCell<bool>,
    }
    impl StateStore for ConflictOnceStore {
        fn acquire_lease(&self, holder: &str, now: i64, ttl: i64) -> Result<bool, String> {
            self.inner.acquire_lease(holder, now, ttl)
        }
        fn release_lease(&self, holder: &str) -> Result<(), String> {
            self.inner.release_lease(holder)
        }
        fn load_versioned(&self) -> Result<(OpsState, i64), String> {
            self.inner.load_versioned()
        }
        fn cas_state(&self, state: &OpsState, expected_version: i64) -> Result<Option<i64>, String> {
            if *self.fail_first_cas.borrow() {
                *self.fail_first_cas.borrow_mut() = false;
                return Ok(None);
            }
            self.inner.cas_state(state, expected_version)
        }
    }

    let store = ConflictOnceStore { inner: InMemoryStore::new(OpsState::default()), fail_first_cas: RefCell::new(true) };
    let updated = update_state(&store, |s| {
        s.allocate_goal_id();
        Ok(())
    })
    .unwrap();
    assert_eq!(updated.next_goal_seq, 1);

    // Simulate tick preserving a goal paused while tick was running, plus a newly added goal
    let plain_store = InMemoryStore::new(OpsState {
        next_goal_seq: 1,
        goals: vec![Goal {
            id: "g1".into(),
            text: "mail".into(),
            kind: GoalKind::MailDispatch,
            status: GoalStatus::Active,
            desired: Default::default(),
            person_needs: vec![],
            linked_works: BTreeMap::new(),
            last_note: None,
            created_at: 100,
            updated_at: 100,
        }],
        ..Default::default()
    });
    set_goal_status(&plain_store, "g1", GoalStatus::Paused, 150).unwrap();
    let settings = base_settings();
    let backend = MockBackend::new();
    let cpt = cpt_client::Cpt::new("/nonexistent/cpt").in_dir(&settings.root);
    tick(&cpt, &settings, &plain_store, &backend, true, 200).unwrap();
    assert_eq!(plain_store.load_state().unwrap().goals[0].status, GoalStatus::Paused);
}

#[test]
fn llm_plan_parser_validates_actions_and_paths_strictly() {
    let valid = json!({
        "schema": "cpt.ops-plan/1",
        "goal_id": "ignored",
        "summary": "run work",
        "planner": "",
        "actions": [
            { "kind": "open_work", "compartment": "ringi", "goal": "check", "artifact": "work/out.md", "reference": "ops:g1:w" },
            { "kind": "ask_person", "key": "ops:k1", "title": "Confirm", "hint": "Please check" }
        ],
        "person_needs": []
    })
    .to_string();
    let parsed = parse_llm_plan(&valid, "g9").unwrap();
    assert_eq!(parsed.goal_id, "g9");
    assert_eq!(parsed.planner, "llm-readonly");
    assert_eq!(parsed.person_needs.len(), 1);

    for bad in [
        json!({"schema":"cpt.ops-plan/1","goal_id":"g1","summary":"x","planner":"llm","actions":[{"kind":"repair_and_retry","target":"t","strategy":{"op":"reinstall_watch_schedule"},"reason":"r"}],"person_needs":[]}),
        json!({"schema":"cpt.ops-plan/1","goal_id":"g1","summary":"x","planner":"llm","actions":[{"kind":"file_improvement_issue","compartment":"c","source":"s","name":"n","title":"t","body":"b","fingerprint":"f"}],"person_needs":[]}),
        json!({"schema":"cpt.ops-plan/1","goal_id":"g1","summary":"x","planner":"llm","actions":[{"kind":"ensure_compartment","name":"BAD_NAME"}],"person_needs":[]}),
        json!({"schema":"cpt.ops-plan/1","goal_id":"g1","summary":"x","planner":"llm","actions":[{"kind":"ensure_loop","loop":{"name":"l1","compartment":"self","program":"relative/bin","args":[],"every":"5m"}}],"person_needs":[]}),
        json!({"schema":"cpt.ops-plan/1","goal_id":"g1","summary":"x","planner":"llm","actions":[{"kind":"open_work","compartment":"self","goal":"g","artifact":"../escape.md","reference":"ref1"}],"person_needs":[]}),
    ] {
        assert!(parse_llm_plan(&bad.to_string(), "g1").is_err(), "expected rejection for {bad}");
    }

    // Fallback check when planner_compartment is unset keeps deterministic desired
    let settings = base_settings();
    let obs = Observation::default();
    let cpt = cpt_client::Cpt::new("/nonexistent/cpt").in_dir(&settings.root);
    let (kind, _desired, plan, warnings) = plan_goal(&cpt, "g1", "1時間おきにメールチェック", &obs, &settings);
    assert_eq!(kind, GoalKind::MailDispatch);
    assert_eq!(plan.planner, "deterministic");
    assert!(warnings.is_empty());
}

#[test]
fn runner_say_tick_status_and_panel_produce_schema_valid_json_and_locales() {
    let mut settings = base_settings();
    settings.improve_compartment = Some("cpt-dev".into());
    settings.improve_source = Some("issues".into());
    let store = InMemoryStore::new(OpsState::default());
    let backend = MockBackend::new();
    let cpt = cpt_client::Cpt::new("/nonexistent/cpt").in_dir(&settings.root);

    let res = say(&cpt, &settings, &store, &backend, "1時間おきにメールチェックして振り分けて", false, 1000).unwrap();
    validate_ops_schema("cpt.ops-goal-1.schema.json", &res);

    let goals_v = list_goals(&store).unwrap();
    validate_ops_schema("cpt.ops-goals-1.schema.json", &goals_v);

    let one_goal = show_goal(&store, "g1").unwrap();
    validate_ops_schema("cpt.ops-goal-1.schema.json", &one_goal);

    let paused = set_goal_status(&store, "g1", GoalStatus::Paused, 1005).unwrap();
    assert_eq!(paused["goal"]["status"], "paused");

    let report = tick(&cpt, &settings, &store, &backend, true, 1010).unwrap();
    let report_v = serde_json::to_value(&report).unwrap();
    validate_ops_schema("cpt.ops-tick-1.schema.json", &report_v);

    let status_v = status_snapshot(&cpt, &settings, &store, 1020).unwrap();
    validate_ops_schema("cpt.ops-status-1.schema.json", &status_v);

    let obs = Observation { loops_config: Some(ConfigFileView { file: "loops.toml".into(), exists: false, sha256: None, text: None }), ..Default::default() };
    let req_en = parse_panel_request(r#"{"schema":"cpt.panel-request/1","locale":"en"}"#).unwrap();
    assert_eq!(request_locale(&req_en), "en");
    let panel_en = build_panel(&obs, &store.load_state().unwrap(), &settings, request_locale(&req_en), 1020);
    let console_panel_schema = Path::new(env!("CARGO_MANIFEST_DIR")).join("../console/schemas/cpt.panel-1.schema.json");
    validate_schema_at(&console_panel_schema, &panel_en);
    assert!(panel_en["badge"].is_u64());
    let first_item = &panel_en["view"]["items"][0];
    assert!(first_item["badges"].is_array());
    assert!(first_item.get("badge").is_none());
    assert!(first_item["subtitle"].as_str().unwrap().starts_with("status:"));

    let panel_ja = build_panel(&obs, &store.load_state().unwrap(), &settings, "ja", 1020);
    assert!(panel_ja["view"]["items"][0]["subtitle"].as_str().unwrap().starts_with("状態:"));
}

#[test]
fn settings_validation_and_check_settings_enforce_bounds_and_names() {
    for bad in ["all", "decision:unhold", "rule:r1"] {
        let v = json!({
            "root": "/tmp/ops-tree",
            "auto_unhold_scopes": [bad],
        });
        assert!(Settings::from_extension(&v).is_err(), "{bad} should be rejected");
    }
    assert!(Settings::from_extension(&json!({ "root": "/tmp/ops-tree", "planner_compartment": "BAD_NAME" })).is_err());
    assert!(Settings::from_extension(&json!({ "root": "/tmp/ops-tree", "unknown_key": true })).is_err());

    let ok = Settings::from_extension(&json!({
        "root": "/tmp/ops-tree",
        "auto_unhold_scopes": ["loop:"],
        "browser_compartment": "ringi",
    }))
    .unwrap();
    assert!(ok.allows_auto_unhold("loop:mail-check"));
    assert!(!ok.allows_auto_unhold("all"));
    assert!(!ok.allows_auto_unhold("decision:unhold"));
    assert!(!ok.allows_auto_unhold("rule:r1"));

    let schema_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../console/schemas/cpt.settings-check-1.schema.json");
    let valid_req = json!({
        "schema": "cpt.settings-check-request/1",
        "file": "ext/ops.toml",
        "settings": { "root": "/tmp/ops-tree", "max_repairs_per_target": 3 }
    })
    .to_string();
    let valid_ans = answer(&valid_req, check_settings).unwrap();
    validate_schema_at(&schema_path, &valid_ans);
    assert_eq!(valid_ans["ok"], true);

    let invalid_req = json!({
        "schema": "cpt.settings-check-request/1",
        "file": "ext/ops.toml",
        "settings": { "root": "relative/path", "improve_compartment": "BAD" }
    })
    .to_string();
    let invalid_ans = answer(&invalid_req, check_settings).unwrap();
    validate_schema_at(&schema_path, &invalid_ans);
    assert_eq!(invalid_ans["ok"], false);
    assert!(!invalid_ans["problems"].as_array().unwrap().is_empty());

    assert!(validate_goal_text("").is_err());
    assert!(validate_goal_text(&"a".repeat(MAX_GOAL_BYTES + 1)).is_err());
    assert!(validate_goal_text("bad\u{0007}goal").is_err());
    assert_eq!(validate_goal_text("  valid goal  ").unwrap(), "valid goal");
}

#[test]
fn ambiguous_requests_do_not_turn_into_recurring_jobs_or_approvals() {
    let mut obs = Observation::default();
    for name in ["a", "b"] {
        obs.compartments.push(CompartmentView { compartment: name.into(), allow: vec!["browser".into()], ..Default::default() });
    }
    for text in [
        "ブラウザで天気を調べて",
        "メールの下書きを作って",
        "ブラウザで稟議を確認",
        "check approval in browser",
        "a と b の作業",
        "unknown ループを毎日",
        "メール振り分け",
    ] {
        let (_, desired, plan) = compile_goal_deterministic("g1", text, &obs, &base_settings());
        assert_eq!(desired, Default::default(), "{text}");
        assert!(matches!(&plan.actions[..], [PlanAction::AskPerson { .. }]), "{text}");
    }
    let settings = Settings::from_extension(
        &json!({"root":"/tmp/ops-tree","work_routes":{"forecast":{"compartment":"b","artifact":"work/weather.md","requires":"browser"}}}),
    )
    .unwrap();
    let route = || "@forecast ブラウザで天気を調べて";
    let (_, desired, _) = compile_goal_deterministic("g1", route(), &obs, &settings);
    assert_eq!(desired.works[0].compartment, "b");
    assert_eq!(desired.works[0].artifact, "work/weather.md");
    obs.compartments[1].allow.clear();
    assert_eq!(compile_goal_deterministic("g1", route(), &obs, &settings).0, GoalKind::Custom);
    assert!(Settings::from_extension(&json!({"root":"/tmp/ops-tree","work_routes":{"bad":{"compartment":"b","artifact":"work/../escape"}}})).is_err());
}

#[test]
fn all_mutations_share_the_act_guard_but_settled_writes_do_not_block() {
    let mut obs = Observation {
        loops: vec![LoopView { name: "daily".into(), compartment: "a".into(), ..Default::default() }],
        holds: vec![HoldView { scope: "loop:daily".into(), by: "breaker".into(), ..Default::default() }],
        acts: vec![ActView { compartment: "a".into(), outcome: Some("unknown".into()), ..Default::default() }],
        ..Default::default()
    };
    let mut state = OpsState::default();
    let backend = MockBackend::new();
    let mut actions = vec![
        PlanAction::EnsureLoopSchedule { name: "daily".into() },
        PlanAction::EnsureIntakeSchedule { every_seconds: 3600 },
        PlanAction::DispatchIntakeDrop { compartment: "a".into(), source: "inbox".into(), name: "note".into(), text: "text".into() },
        PlanAction::OpenWork { compartment: "a".into(), goal: "test".into(), artifact: "work/a.md".into(), reference: "test".into() },
    ];
    for strategy in [
        RepairStrategy::RetryWork { id: "a:w1".into() },
        RepairStrategy::ReinstallWatchSchedule,
        RepairStrategy::ReinstallLoopSchedule { name: "daily".into() },
        RepairStrategy::UnholdScope { scope: "loop:daily".into() },
    ] {
        actions.push(PlanAction::RepairAndRetry { target: "test".into(), strategy, reason: "test".into() });
    }
    for error in [None, Some("unavailable".into())] {
        obs.act_list_error = error;
        for action in &actions {
            let result = execute_action(action, &mut obs, &mut state, &base_settings(), &backend, true, 10);
            assert_eq!(result.status, OutcomeStatus::NeedsPerson, "{action:?}");
            assert!(result.reason_code.is_some());
        }
    }
    assert!(backend.calls.borrow().iter().all(|c| c.starts_with("inform_person:")));
    assert!(state.repair_counts.is_empty());
    obs.act_list_error = None;
    obs.acts[0].requires_settlement = Some(false);
    let out = execute_action(&actions[0], &mut obs, &mut state, &base_settings(), &backend, true, 11);
    assert_eq!(out.status, OutcomeStatus::Applied);
    let out = execute_action(actions.last().unwrap(), &mut obs, &mut state, &base_settings(), &backend, true, 11);
    assert_eq!(out.status, OutcomeStatus::Applied);
}

#[test]
fn unknown_registration_never_installs_or_spends_a_repair_attempt() {
    let mut obs = Observation { loops: vec![LoopView { name: "daily".into(), compartment: "a".into(), ..Default::default() }], ..Default::default() };
    let mut state = OpsState::default();
    let backend = MockBackend::failing("error", "scheduler unavailable");
    for action in [
        PlanAction::EnsureLoopSchedule { name: "daily".into() },
        PlanAction::RepairAndRetry { target: "daily".into(), strategy: RepairStrategy::ReinstallLoopSchedule { name: "daily".into() }, reason: "late".into() },
        PlanAction::RepairAndRetry { target: "watch".into(), strategy: RepairStrategy::ReinstallWatchSchedule, reason: "late".into() },
    ] {
        let result = execute_action(&action, &mut obs, &mut state, &base_settings(), &backend, true, 10);
        assert_eq!(result.reason_code.as_deref(), Some("schedule_unavailable"));
    }
    assert!(backend.calls.borrow().iter().all(|c| c.starts_with("loop_schedule_show:")));
    assert!(state.repair_counts.is_empty());
}
