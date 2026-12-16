//! End-to-end integration tests running `cpt-ops` against the real `cpt` binary in isolated temp trees.
#![cfg(unix)]

use cpt_ops::model::{DesiredLoop, Settings};
use cpt_ops::model::{OpsState, OutcomeStatus, PlanAction};
use cpt_ops::observe::observe_tree;
use cpt_ops::reconcile::{execute_action, RealCptBackend};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn binaries() -> Option<(PathBuf, PathBuf)> {
    let ops_bin = PathBuf::from(env!("CARGO_BIN_EXE_cpt-ops"));
    let cpt_bin = match std::env::var_os("CPT_TEST_BIN") {
        Some(p) => PathBuf::from(p).canonicalize().expect("CPT_TEST_BIN must point to cpt"),
        None => {
            let sibling = ops_bin.with_file_name("cpt");
            if !sibling.is_file() {
                eprintln!("skipping integration test: cpt binary not found beside {ops_bin:?}; build cpt or set CPT_TEST_BIN");
                return None;
            }
            sibling
        }
    };
    Some((cpt_bin, ops_bin))
}

struct TestEnv {
    _temp: tempfile::TempDir,
    root: PathBuf,
    config: PathBuf,
    state: PathBuf,
    cpt_bin: PathBuf,
    ops_bin: PathBuf,
}

impl TestEnv {
    fn new(cpt_bin: PathBuf, ops_bin: PathBuf) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("tree");
        let config = base.join("config");
        let state = base.join("state");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(config.join("ext")).unwrap();
        fs::create_dir_all(&state).unwrap();
        fs::write(root.join(cpt_client::layout::ROOT_FILE), "").unwrap();
        for comp in ["common", "self", "ringi", "cpt-dev"] {
            let dir = root.join(comp);
            fs::create_dir_all(dir.join("work")).unwrap();
            fs::create_dir_all(dir.join("inbox")).unwrap();
            let label = match comp {
                "ringi" => "compartment = \"ringi\"\nallow = [\"claude\", \"browser\"]\n",
                "cpt-dev" => "compartment = \"cpt-dev\"\nallow = []\n\n[intake.issues]\nkind = \"drop\"\n",
                _ => &format!("compartment = \"{comp}\"\nallow = []\n"),
            };
            fs::write(dir.join(cpt_client::layout::LABEL_FILE), label).unwrap();
        }
        // Write ext/ops.toml before the first `cpt` invocation so CPT accepts it on first use.
        let ext_toml = format!(
            "root = \"{}\"\nimprove_compartment = \"cpt-dev\"\nimprove_source = \"issues\"\nbrowser_compartment = \"ringi\"\nrepair_cooldown_seconds = 0\n\n[cpt]\nscopes = [\"operator\"]\n",
            root.display()
        );
        fs::write(config.join("ext/ops.toml"), &ext_toml).unwrap();
        Self { _temp: temp, root, config, state, cpt_bin, ops_bin }
    }

    fn clean_cmd(&self, program: &Path) -> Command {
        let mut cmd = Command::new(program);
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("CPT_") {
                cmd.env_remove(k);
            }
        }
        cmd.env(cpt_client::env::CONFIG_DIR, &self.config)
            .env(cpt_client::env::STATE_DIR, &self.state)
            .env(cpt_client::env::SECRET_BACKEND, "file")
            .env(cpt_client::env::FILE_SECRETS, "1")
            .current_dir(&self.root);
        cmd
    }

    fn run_ops(&self, args: &[&str]) -> Output {
        self.clean_cmd(&self.ops_bin).args(args).output().unwrap()
    }

    fn run_cpt(&self, args: &[&str]) -> Output {
        self.clean_cmd(&self.cpt_bin).args(args).output().unwrap()
    }

    fn cpt_client(&self) -> cpt_client::Cpt {
        cpt_client::Cpt::new(&self.cpt_bin)
            .apart()
            .in_dir(&self.root)
            .env(cpt_client::env::CONFIG_DIR, &self.config)
            .env(cpt_client::env::STATE_DIR, &self.state)
            .env(cpt_client::env::SECRET_BACKEND, "file")
            .env(cpt_client::env::FILE_SECRETS, "1")
    }

    fn setup_autonomy(&self, autonomy_toml: &str) {
        fs::write(self.config.join("autonomy.toml"), autonomy_toml).unwrap();
    }
}

#[test]
fn refuses_inside_cpt_session() {
    let Some((cpt_bin, ops_bin)) = binaries() else { return };
    let env = TestEnv::new(cpt_bin, ops_bin);
    let out = env
        .clean_cmd(&env.ops_bin)
        .env(cpt_client::env::SESSION, "s-test")
        .args(["--cpt", env.cpt_bin.to_str().unwrap(), "--root", env.root.to_str().unwrap(), "status", "--json"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("people_only") || stderr.contains("agent session"), "{stderr}");
}

#[test]
fn mail_goal_dry_run_browser_goal_live_reconcile_and_panel() {
    let Some((cpt_bin, ops_bin)) = binaries() else { return };
    let env = TestEnv::new(cpt_bin, ops_bin);
    let cpt_s = env.cpt_bin.to_str().unwrap();
    let root_s = env.root.to_str().unwrap();

    // 1. Mail dispatch goal via `--settings <cpt>` (dry-run so launchd is never touched on host)
    let out = env.run_ops(&["--settings", cpt_s, "say", "1時間おきにメールをチェックして各コンパートメントにアクションを振り分けて", "--dry-run", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema"], "cpt.ops-goal/1");
    assert_eq!(v["goal"]["kind"], "mail_dispatch");
    assert_eq!(v["goal"]["desired"]["intake_schedule"]["every_seconds"], 3600);

    // 2. Browser approval goal (live reconcile opens real CPT Work in `ringi`)
    let out = env.run_ops(&["--cpt", cpt_s, "--root", root_s, "say", "ブラウザで稟議の確認と承認をしておいて", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["goal"]["kind"], "browser_approval");
    assert!(v["reconcile_outcomes"].as_array().unwrap().iter().any(|o| o["action"] == "open_work" && o["status"] == "applied"), "{v}");

    // Verify work exists in `cpt work list`
    let works_out = env.run_cpt(&["work", "list"]);
    assert!(works_out.status.success(), "{}", String::from_utf8_lossy(&works_out.stderr));
    let works_v: Value = serde_json::from_slice(&works_out.stdout).unwrap();
    let ringi_works: Vec<_> = works_v["items"].as_array().unwrap().iter().filter(|w| w["compartment"] == "ringi").collect();
    assert_eq!(ringi_works.len(), 1, "{works_v}");

    // 3. Running live tick again must be idempotent (no duplicate work created)
    // Pause mail_dispatch goal g1 so tick doesn't touch launchd during test.
    let pause_out = env.run_ops(&["--cpt", cpt_s, "--root", root_s, "pause", "g1"]);
    assert!(pause_out.status.success(), "{}", String::from_utf8_lossy(&pause_out.stderr));

    let tick_out = env.run_ops(&["--cpt", cpt_s, "--root", root_s, "tick", "--live", "--json"]);
    assert!(tick_out.status.success(), "{}", String::from_utf8_lossy(&tick_out.stderr));
    let tick_v: Value = serde_json::from_slice(&tick_out.stdout).unwrap();
    assert_eq!(tick_v["schema"], "cpt.ops-tick/1");

    let works_out2 = env.run_cpt(&["work", "list"]);
    let works_v2: Value = serde_json::from_slice(&works_out2.stdout).unwrap();
    let ringi_works2: Vec<_> = works_v2["items"].as_array().unwrap().iter().filter(|w| w["compartment"] == "ringi").collect();
    assert_eq!(ringi_works2.len(), 1, "tick must not duplicate work: {works_v2}");

    // 4. Goals & Status & Panel
    let goals_out = env.run_ops(&["--cpt", cpt_s, "--root", root_s, "goals", "--json"]);
    assert!(goals_out.status.success());
    let goals_v: Value = serde_json::from_slice(&goals_out.stdout).unwrap();
    assert_eq!(goals_v["schema"], "cpt.ops-goals/1");
    assert_eq!(goals_v["items"].as_array().unwrap().len(), 2);

    let status_out = env.run_ops(&["--cpt", cpt_s, "--root", root_s, "status", "--json"]);
    assert!(status_out.status.success());
    let status_v: Value = serde_json::from_slice(&status_out.stdout).unwrap();
    assert_eq!(status_v["schema"], "cpt.ops-status/1");

    let mut child = env
        .clean_cmd(&env.ops_bin)
        .args(["--cpt", cpt_s, "--root", root_s, "panel"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(br#"{"schema":"cpt.panel-request/1"}"#).unwrap();
    let panel_out = child.wait_with_output().unwrap();
    assert!(panel_out.status.success(), "{}", String::from_utf8_lossy(&panel_out.stderr));
    let panel_v: Value = serde_json::from_slice(&panel_out.stdout).unwrap();
    assert_eq!(panel_v["schema"], "cpt.panel/1");
}

#[test]
fn declarative_loops_toml_config_put_auto_accept_and_class1_unhold_and_class2_issue() {
    let Some((cpt_bin, ops_bin)) = binaries() else { return };
    let env = TestEnv::new(cpt_bin, ops_bin);
    let autonomy = r#"owner = "Ops Test"
tz = "Asia/Tokyo"

[[rule]]
decision = "config"
compartment = "*"
files = ["loops.toml"]
mode = "live"

[[rule]]
decision = "unhold"
compartment = "*"
what = ["loop:*"]
mode = "live"
"#;
    env.setup_autonomy(autonomy);

    let cpt_client = env.cpt_client();
    let settings = Settings {
        root: env.root.clone(),
        planner_compartment: None,
        planner_role: None,
        improve_compartment: Some("cpt-dev".into()),
        improve_source: Some("issues".into()),
        browser_compartment: Some("ringi".into()),
        max_repairs_per_target: 3,
        repair_cooldown_seconds: 0,
        shadow_promote_min_agreed: 10,
        auto_unhold_scopes: vec!["loop:".into()],
        enable_dialog: false,
    };
    let backend = RealCptBackend::new(cpt_client.clone(), false);
    let mut state = OpsState::default();

    // 1. Declarative loops.toml update via `cpt config put` + auto `cpt ext accept loops.toml --sha256`
    let obs = observe_tree(&cpt_client);
    let desired_loop = DesiredLoop {
        name: "mail-check".into(),
        compartment: "self".into(),
        program: "/bin/echo".into(),
        args: vec!["ok".into()],
        every: "1h".into(),
        stall_after: None,
        timeout: None,
        sha256: None,
        schedule: false, // do not touch host launchd in test
    };
    let out = execute_action(&PlanAction::EnsureLoop { desired: desired_loop }, &obs, &mut state, &settings, &backend, true, 1000);
    assert_eq!(out.status, OutcomeStatus::Applied, "{out:?}");

    let loops_toml = fs::read_to_string(env.config.join("loops.toml")).unwrap();
    assert!(loops_toml.contains("[loop.mail-check]"), "{loops_toml}");
    let ext_status_out = env.run_cpt(&["ext", "status"]);
    let ext_status: Value = serde_json::from_slice(&ext_status_out.stdout).unwrap();
    // Only ext/ops.toml (unaccepted because we wrote it directly) may remain unaccepted, NOT loops.toml!
    let changed: Vec<&str> = ext_status["changed"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    let added: Vec<&str> = ext_status["added"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(!changed.contains(&"loops.toml") && !added.contains(&"loops.toml"), "loops.toml was not auto-accepted: {ext_status}");

    // 2. Class 1 breaker hold -> auto-unhold via live `unhold` rule
    let hold_out = env.run_cpt(&["hold", "loop:mail-check", "--reason", "breaker"]);
    assert!(hold_out.status.success(), "{}", String::from_utf8_lossy(&hold_out.stderr));

    let holds_before: Value = serde_json::from_slice(&env.run_cpt(&["hold", "list"]).stdout).unwrap();
    assert_eq!(holds_before["items"].as_array().unwrap().len(), 1);

    let obs_held = observe_tree(&cpt_client);
    let (diags, _) = cpt_ops::repair::diagnose(&obs_held, &state, &settings, 1005);
    assert!(diags.iter().any(|d| d.target == "hold:loop:mail-check"));
    let res = execute_action(
        &PlanAction::RepairAndRetry {
            target: "hold:loop:mail-check".into(),
            strategy: cpt_ops::model::RepairStrategy::UnholdScope { scope: "loop:mail-check".into() },
            reason: "breaker".into(),
        },
        &obs_held,
        &mut state,
        &settings,
        &backend,
        true,
        1005,
    );
    assert_eq!(res.status, OutcomeStatus::Applied, "{res:?}");

    let holds_after: Value = serde_json::from_slice(&env.run_cpt(&["hold", "list"]).stdout).unwrap();
    assert!(holds_after["items"].as_array().unwrap().is_empty(), "hold should be lifted: {holds_after}");

    // 3. Class 2 improvement issue dropped into `cpt-dev/inbox/issues` via `cpt intake put` & deduplicated
    let fp = cpt_ops::repair::fingerprint("loop-fail", "mail-check", "exit 1");
    let issue_action = PlanAction::FileImprovementIssue {
        compartment: "cpt-dev".into(),
        source: "issues".into(),
        name: format!("ops-{}.md", &fp[..12]),
        title: "[cpt-ops] loop:mail-check".into(),
        body: "repeated failure".into(),
        fingerprint: fp.clone(),
    };
    let issue_res1 = execute_action(&issue_action, &obs_held, &mut state, &settings, &backend, true, 1010);
    assert_eq!(issue_res1.status, OutcomeStatus::Applied, "{issue_res1:?}");
    let issue_file = env.root.join("cpt-dev/inbox/issues").join(format!("ops-{}.md", &fp[..12]));
    assert!(issue_file.is_file(), "expected issue file at {}", issue_file.display());

    // Second run deduplicates
    let issue_res2 = execute_action(&issue_action, &obs_held, &mut state, &settings, &backend, true, 1020);
    assert_eq!(issue_res2.status, OutcomeStatus::AlreadyConverged, "{issue_res2:?}");
}
