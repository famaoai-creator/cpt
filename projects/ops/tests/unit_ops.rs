use cpt_client::Error;
use cpt_ops::model::{DesiredLoop, GoalKind, GoalStatus, OpsState, OutcomeStatus, PlanAction, RepairClass, RepairCounter, RepairStrategy, Settings};
use cpt_ops::observe::{
    ActView, CompartmentView, ConfigFileView, DigestRuleView, HoldView, IntakeView, LoopRecordView, LoopView, Observation, WatchView, WorkView,
};
use cpt_ops::panel::{build_panel, parse_panel_request};
use cpt_ops::planner::{compile_goal_deterministic, merge_loops_toml, parse_cadence_seconds};
use cpt_ops::reconcile::{execute_action, OpsBackend};
use cpt_ops::repair::diagnose;
use cpt_ops::runner::{list_goals, say, set_goal_status, show_goal, status_snapshot, tick};
use cpt_ops::store::{InMemoryStore, StateStore};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

struct MockBackend {
    calls: RefCell<Vec<String>>,
    fail_with: Option<Error>,
}

impl MockBackend {
    fn new() -> Self {
        Self { calls: RefCell::new(Vec::new()), fail_with: None }
    }

    fn failing(kind: &str, msg: &str) -> Self {
        Self { calls: RefCell::new(Vec::new()), fail_with: Some(Error { kind: kind.into(), message: msg.into() }) }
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

    fn install_intake_schedule(&self) -> Result<Value, Error> {
        self.record("install_intake_schedule");
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "output": "installed" }))
    }

    fn put_loops_toml(&self, text: &str, _if_sha256: Option<&str>) -> Result<Value, Error> {
        self.record("put_loops_toml");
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
        Ok(json!({ "schema": "cpt.loop-schedule/1", "name": name, "every_seconds": 300, "installed": false, "files": [] }))
    }

    fn install_loop_schedule(&self, name: &str) -> Result<Value, Error> {
        self.record(format!("install_loop_schedule:{name}"));
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        Ok(json!({ "output": "installed" }))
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

fn validate_ops_schema(schema_file: &str, value: &Value) {
    let schema_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas").join(schema_file);
    let schema: Value = serde_json::from_str(&std::fs::read_to_string(schema_path).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    validator.validate(value).unwrap_or_else(|e| panic!("schema {schema_file} validation failed: {e}\nvalue: {value}"));
}

fn abs_tree() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"C:\tmp\ops-tree")
    } else {
        PathBuf::from("/tmp/ops-tree")
    }
}

fn base_settings() -> Settings {
    Settings::for_root(abs_tree()).unwrap()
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
            next: Some("cpt act settle ringi/a1 made|not-made".into()),
        }],
        holds: vec![
            HoldView { scope: "loop:mail-check".into(), reason: "breaker".into(), by: "breaker".into(), at: "2026-12-17T00:00:00Z".into() },
            HoldView { scope: "all".into(), reason: "manual pause".into(), by: "person:taro".into(), at: "2026-12-17T00:00:00Z".into() },
        ],
        loops: vec![LoopView {
            name: "never-started".into(),
            compartment: "mail-hub".into(),
            every_seconds: 300,
            stall_after_seconds: 900,
            stalled: Some("installed 20m ago, never started by the OS".into()),
            record: LoopRecordView { installed_at: Some(100), started_at: None, ..Default::default() },
        }],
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
        ],
        digest_rules: vec![DigestRuleView {
            id: "r-dispatch".into(),
            decision: "dispatch".into(),
            compartment: "*".into(),
            mode: "shadow".into(),
            agreed: 8,
            disagreed: 0,
        }],
        ..Default::default()
    };

    let state = OpsState::default();
    let (diags, suggestions) = diagnose(&obs, &state, &settings, 10_000);

    // Unknown act triggers Class 3 AND blocks transient retry on ringi:w1!
    assert!(diags.iter().any(|d| d.target == "act:ringi/a1" && d.class == RepairClass::Class3EscalatePerson));
    assert!(diags.iter().any(|d| d.target == "work:ringi:w1" && d.class == RepairClass::Class3EscalatePerson));

    // Breaker hold on loop:mail-check -> Class 1 UnholdScope; person hold on all -> Class 3
    assert!(diags.iter().any(|d| d.target == "hold:loop:mail-check"
        && d.class == RepairClass::Class1AutoRepair
        && matches!(d.strategy, Some(RepairStrategy::UnholdScope { .. }))));
    assert!(diags.iter().any(|d| d.target == "hold:all" && d.class == RepairClass::Class3EscalatePerson));

    // Never-started loop & late watch -> Class 1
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

    // Shadow promotion suggestion
    assert_eq!(suggestions.len(), 1);
    assert_eq!(suggestions[0].rule_id, "r-dispatch");

    // Exhausting budget escalates Class 1 -> Class 2
    let mut exhausted = OpsState::default();
    exhausted.repair_counts.insert("work:mail-hub:w2".into(), RepairCounter { attempts: 2, last_attempt_at: 9_900, last_reason: "429".into() });
    let (diags2, _) = diagnose(&obs, &exhausted, &settings, 10_000);
    assert!(diags2.iter().any(|d| d.target == "work:mail-hub:w2" && d.class == RepairClass::Class2ImprovementIssue));
}

#[test]
fn people_only_refusal_turns_into_needs_person_without_crashing() {
    let settings = base_settings();
    let obs = Observation::default();
    let mut state = OpsState::default();
    let backend = MockBackend::failing("people_only", "cpt intake schedule install requires a rule");
    let out = execute_action(&PlanAction::EnsureIntakeSchedule { every_seconds: 3600 }, &obs, &mut state, &settings, &backend, true, 1000);
    assert_eq!(out.status, OutcomeStatus::NeedsPerson);
}

#[test]
fn runner_say_tick_status_and_panel_produce_schema_valid_json() {
    let mut settings = base_settings();
    settings.improve_compartment = Some("cpt-dev".into());
    settings.improve_source = Some("issues".into());
    let store = InMemoryStore::new(OpsState::default());
    let backend = MockBackend::new();
    let cpt = cpt_client::Cpt::new("/nonexistent/cpt").in_dir(&settings.root);

    let res = say(&cpt, &settings, &store, &backend, "1時間おきにメールチェックして振り分けて", true, 1000).unwrap();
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
    let req = parse_panel_request(r#"{"schema":"cpt.panel-request/1"}"#).unwrap();
    assert_eq!(req["schema"], "cpt.panel-request/1");
    let panel = build_panel(&obs, &store.load_state().unwrap(), &settings, 1020);
    assert_eq!(panel["schema"], "cpt.panel/1");
    assert_eq!(panel["view"]["type"], "list");
}

#[test]
fn settings_validation_rejects_forbidden_unhold_scopes() {
    let root = abs_tree();
    for bad in ["all", "decision:unhold", "rule:r1"] {
        let v = json!({
            "root": root,
            "auto_unhold_scopes": [bad],
        });
        assert!(Settings::from_extension(&v).is_err(), "{bad} should be rejected");
    }
    let ok = Settings::from_extension(&json!({
        "root": root,
        "auto_unhold_scopes": ["loop:"],
    }))
    .unwrap();
    assert!(ok.allows_auto_unhold("loop:mail-check"));
    assert!(!ok.allows_auto_unhold("all"));
    assert!(!ok.allows_auto_unhold("decision:unhold"));
    assert!(!ok.allows_auto_unhold("rule:r1"));
}
