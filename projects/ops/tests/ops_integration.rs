//! End-to-end integration tests running `cpt-ops` against the real `cpt` binary in isolated temp trees.
#![cfg(unix)]

use cpt_ops::model::{DesiredLoop, OpsState, OutcomeStatus, PlanAction, Settings};
use cpt_ops::observe::observe_tree;
use cpt_ops::reconcile::{execute_action, OpsBackend, RealCptBackend};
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

    fn setup_ops_ext(&self, autonomy_toml: &str) {
        fs::write(self.config.join("autonomy.toml"), autonomy_toml).unwrap();
        let ext_toml = format!(
            "root = \"{}\"\nimprove_compartment = \"cpt-dev\"\nimprove_source = \"issues\"\nbrowser_compartment = \"ringi\"\nrepair_cooldown_seconds = 0\n\n[cpt]\nscopes = [\"operator\"]\n",
            self.root.display()
        );
        fs::write(self.config.join("ext/ops.toml"), &ext_toml).unwrap();
    }

    fn accept_ext(&self) {
        let script = r#"
import os, pty, subprocess, sys
m, s = pty.openpty()
p = subprocess.Popen(sys.argv[1:], stdin=s, stdout=s, stderr=s, close_fds=True)
os.close(s)
chunks = []
while True:
    try:
        b = os.read(m, 4096)
        if not b:
            break
        chunks.append(b)
    except OSError:
        break
os.close(m)
sys.stdout.buffer.write(b"".join(chunks))
sys.exit(p.wait())
"#;
        let out = self.clean_cmd(Path::new("python3")).args(["-c", script, self.cpt_bin.to_str().unwrap(), "ext", "accept"]).output().unwrap();
        assert!(out.status.success(), "cpt ext accept failed: stdout={} stderr={}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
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
    env.setup_ops_ext("owner = \"Ops Test\"\ntz = \"Asia/Tokyo\"\n");
    env.accept_ext();
    let cpt_s = env.cpt_bin.to_str().unwrap();
    let root_s = env.root.to_str().unwrap();

    // 1. Mail dispatch goal (--dry-run must NOT persist goal to store)
    let out = env.run_ops(&["--settings", cpt_s, "say", "1時間おきにメールをチェックして各コンパートメントにアクションを振り分けて", "--dry-run", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema"], "cpt.ops-goal/1");
    assert_eq!(v["goal"]["kind"], "mail_dispatch");
    assert_eq!(v["goal"]["desired"]["intake_schedule"]["every_seconds"], 3600);

    let goals_after_dry = env.run_ops(&["--cpt", cpt_s, "--root", root_s, "goals", "--json"]);
    assert!(goals_after_dry.status.success());
    let dry_items: Value = serde_json::from_slice(&goals_after_dry.stdout).unwrap();
    assert!(dry_items["items"].as_array().unwrap().is_empty(), "dry-run must not persist goals: {dry_items}");

    // 2. Browser approval goal (live reconcile opens real CPT Work in `ringi`)
    let out = env.run_ops(&["--cpt", cpt_s, "--root", root_s, "say", "ブラウザで稟議の確認と承認をしておいて", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["goal"]["id"], "g1");
    assert_eq!(v["goal"]["kind"], "browser_approval");
    assert!(v["reconcile_outcomes"].as_array().unwrap().iter().any(|o| o["action"] == "open_work" && o["status"] == "applied"), "{v}");

    // Verify work exists in `cpt work list`
    let works_out = env.run_cpt(&["work", "list"]);
    assert!(works_out.status.success(), "{}", String::from_utf8_lossy(&works_out.stderr));
    let works_v: Value = serde_json::from_slice(&works_out.stdout).unwrap();
    let ringi_works: Vec<_> = works_v["items"].as_array().unwrap().iter().filter(|w| w["compartment"] == "ringi").collect();
    assert_eq!(ringi_works.len(), 1, "{works_v}");

    // 3. Running live tick again must be idempotent (no duplicate work created)
    let tick_out = env.run_ops(&["--cpt", cpt_s, "--root", root_s, "tick", "--live", "--json"]);
    assert!(tick_out.status.success(), "{}", String::from_utf8_lossy(&tick_out.stderr));
    let tick_v: Value = serde_json::from_slice(&tick_out.stdout).unwrap();
    assert_eq!(tick_v["schema"], "cpt.ops-tick/1");

    let works_out2 = env.run_cpt(&["work", "list"]);
    let works_v2: Value = serde_json::from_slice(&works_out2.stdout).unwrap();
    let ringi_works2: Vec<_> = works_v2["items"].as_array().unwrap().iter().filter(|w| w["compartment"] == "ringi").collect();
    assert_eq!(ringi_works2.len(), 1, "tick must not duplicate work: {works_v2}");

    // 4. Goals & Status & Panel (en locale) & init-snippets (--settings)
    let goals_out = env.run_ops(&["--cpt", cpt_s, "--root", root_s, "goals", "--json"]);
    assert!(goals_out.status.success());
    let goals_v: Value = serde_json::from_slice(&goals_out.stdout).unwrap();
    assert_eq!(goals_v["schema"], "cpt.ops-goals/1");
    assert_eq!(goals_v["items"].as_array().unwrap().len(), 1);

    let status_out = env.run_ops(&["--settings", cpt_s, "status", "--json"]);
    assert!(status_out.status.success(), "{}", String::from_utf8_lossy(&status_out.stderr));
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
    child.stdin.take().unwrap().write_all(br#"{"schema":"cpt.panel-request/1","locale":"en"}"#).unwrap();
    let panel_out = child.wait_with_output().unwrap();
    assert!(panel_out.status.success(), "{}", String::from_utf8_lossy(&panel_out.stderr));
    let panel_v: Value = serde_json::from_slice(&panel_out.stdout).unwrap();
    assert_eq!(panel_v["schema"], "cpt.panel/1");
    assert!(panel_v["badge"].is_u64(), "{panel_v}");
    assert!(panel_v["view"]["items"][0]["badges"].is_array(), "{panel_v}");

    let snip_out = env.run_ops(&["init-snippets", "--root", root_s, "--cpt", cpt_s]);
    assert!(snip_out.status.success());
    let snip_text = String::from_utf8_lossy(&snip_out.stdout);
    assert!(snip_text.contains(r#"args = ["--settings""#), "{snip_text}");
}

#[test]
fn check_settings_cli_validates_stdin_and_run_work_passes_compartment() {
    let Some((cpt_bin, ops_bin)) = binaries() else { return };
    let env = TestEnv::new(cpt_bin, ops_bin);

    // 1. check-settings valid & invalid
    let mut valid_child =
        env.clean_cmd(&env.ops_bin).args(["check-settings"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let valid_req = format!(
        r#"{{"schema":"cpt.settings-check-request/1","file":"ext/ops.toml","settings":{{"root":"{}","improve_compartment":"cpt-dev","improve_source":"issues"}}}}"#,
        env.root.display()
    );
    valid_child.stdin.take().unwrap().write_all(valid_req.as_bytes()).unwrap();
    let valid_out = valid_child.wait_with_output().unwrap();
    assert!(valid_out.status.success(), "{}", String::from_utf8_lossy(&valid_out.stderr));
    let valid_v: Value = serde_json::from_slice(&valid_out.stdout).unwrap();
    assert_eq!(valid_v["schema"], "cpt.settings-check/1");
    assert_eq!(valid_v["ok"], true);

    let mut bad_child =
        env.clean_cmd(&env.ops_bin).args(["check-settings"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    bad_child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"schema":"cpt.settings-check-request/1","file":"ext/ops.toml","settings":{"root":"relative","auto_unhold_scopes":["all"]}}"#)
        .unwrap();
    let bad_out = bad_child.wait_with_output().unwrap();
    assert!(bad_out.status.success(), "{}", String::from_utf8_lossy(&bad_out.stderr));
    let bad_v: Value = serde_json::from_slice(&bad_out.stdout).unwrap();
    assert_eq!(bad_v["ok"], false);
    assert!(!bad_v["problems"].as_array().unwrap().is_empty());

    // 2. RealCptBackend::run_work passes `--compartment <c>` to `cpt work run`
    let cpt_client = env.cpt_client();
    let backend = RealCptBackend::new(cpt_client.clone(), false);
    let open = backend.open_work(&env.root.join("ringi"), "test retry", "work/out.md", "ops:test:retry").unwrap();
    let work_id = open["work"].as_str().unwrap();
    let err = backend.run_work(&format!("ringi:{work_id}")).unwrap_err();
    assert!(!err.message.contains("name the works' compartment"), "run_work did not pass --compartment to cpt work run: {err}");
}

#[test]
fn declarative_loops_toml_config_put_auto_accept_preserves_person_hold_and_files_issue() {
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
    env.setup_ops_ext(autonomy);

    let cpt_client = env.cpt_client();
    let settings = Settings {
        root: env.root.clone(),
        planner_compartment: None,
        planner_role: None,
        improve_compartment: Some("cpt-dev".into()),
        improve_source: Some("issues".into()),
        work_routes: Default::default(),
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
    let mut obs = observe_tree(&cpt_client);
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
    let out = execute_action(&PlanAction::EnsureLoop { desired: desired_loop }, &mut obs, &mut state, &settings, &backend, true, 1000);
    assert_eq!(out.status, OutcomeStatus::Applied, "{out:?}");

    let loops_toml = fs::read_to_string(env.config.join("loops.toml")).unwrap();
    assert!(loops_toml.contains("[loop.mail-check]"), "{loops_toml}");
    let ext_status_out = env.run_cpt(&["ext", "status"]);
    let ext_status: Value = serde_json::from_slice(&ext_status_out.stdout).unwrap();
    // Only ext/ops.toml (unaccepted because we wrote it directly) may remain unaccepted, NOT loops.toml!
    let changed: Vec<&str> = ext_status["changed"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    let added: Vec<&str> = ext_status["added"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(!changed.contains(&"loops.toml") && !added.contains(&"loops.toml"), "loops.toml was not auto-accepted: {ext_status}");

    // A person-authored hold cannot be released by labelling its reason "breaker".
    let hold_out = env.run_cpt(&["hold", "loop:mail-check", "--reason", "breaker"]);
    assert!(hold_out.status.success(), "{}", String::from_utf8_lossy(&hold_out.stderr));

    let holds_before: Value = serde_json::from_slice(&env.run_cpt(&["hold", "list"]).stdout).unwrap();
    assert_eq!(holds_before["items"].as_array().unwrap().len(), 1);

    let mut obs_held = observe_tree(&cpt_client);
    let (diags, _) = cpt_ops::repair::diagnose(&obs_held, &state, &settings, 1005);
    assert!(diags.iter().any(|d| d.target == "hold:loop:mail-check"));
    let res = execute_action(
        &PlanAction::RepairAndRetry {
            target: "hold:loop:mail-check".into(),
            strategy: cpt_ops::model::RepairStrategy::UnholdScope { scope: "loop:mail-check".into() },
            reason: "breaker".into(),
        },
        &mut obs_held,
        &mut state,
        &settings,
        &backend,
        true,
        1005,
    );
    assert_eq!(res.status, OutcomeStatus::NeedsPerson, "{res:?}");

    let holds_after: Value = serde_json::from_slice(&env.run_cpt(&["hold", "list"]).stdout).unwrap();
    assert_eq!(holds_after["items"], holds_before["items"]);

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
    let issue_res1 = execute_action(&issue_action, &mut obs_held, &mut state, &settings, &backend, true, 1010);
    assert_eq!(issue_res1.status, OutcomeStatus::Applied, "{issue_res1:?}");
    let issue_file = env.root.join("cpt-dev/inbox/issues").join(format!("ops-{}.md", &fp[..12]));
    assert!(issue_file.is_file(), "expected issue file at {}", issue_file.display());

    // Second run deduplicates
    let issue_res2 = execute_action(&issue_action, &mut obs_held, &mut state, &settings, &backend, true, 1020);
    assert_eq!(issue_res2.status, OutcomeStatus::AlreadyConverged, "{issue_res2:?}");
}

#[test]
fn failed_or_partial_act_list_blocks_work_and_saved_schedule_reconciles_after_recovery() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let Some((cpt_bin, ops_bin)) = binaries() else { return };
    let env = TestEnv::new(cpt_bin, ops_bin);
    env.setup_ops_ext("owner = \"Ops Test\"\ntz = \"Asia/Tokyo\"\n");
    env.accept_ext();
    let dir = env.root.parent().unwrap();
    symlink(&env.cpt_bin, dir.join("real")).unwrap();
    let proxy = dir.join("proxy");
    fs::write(
        &proxy,
        r#"#!/bin/sh
base=${0%/*}
case "$*" in
  *"act list"*) cat "$base/acts"; exit $? ;;
  *"loop list"*) echo '{"schema":"cpt.loops/1","items":[{"name":"daily","compartment":"ringi"}]}'; exit 0 ;;
  *"loop schedule daily show"*) echo '{"schema":"cpt.loop-schedule/1","installed":false}'; exit 0 ;;
  *"loop schedule daily install"*) touch "$base/installed"; exit 0 ;;
  *"schedule"*"install"*) exit 1 ;;
esac
exec "$base/real" "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&proxy, fs::Permissions::from_mode(0o700)).unwrap();
    let run = |cmd: &str, arg: &str| {
        let out = env.run_ops(&["--cpt", proxy.to_str().unwrap(), "--root", env.root.to_str().unwrap(), cmd, arg, "--json"]);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let work = run("say", "ringi の議事録を作成");
    assert_eq!(work["reconcile_outcomes"][0]["reason_code"], "act_list_unavailable", "{work}");
    fs::write(dir.join("acts"), r#"{"schema":"cpt.act-list/1","items":[{}]}"#).unwrap();
    let report = run("tick", "--live");
    assert_eq!(report["reconcile_outcomes"][0]["reason_code"], "act_list_unavailable");
    assert!(serde_json::from_slice::<Value>(&env.run_cpt(&["work", "list"]).stdout).unwrap()["items"].as_array().unwrap().is_empty());
    fs::write(dir.join("acts"), r#"{"schema":"cpt.act-list/1","items":[{"act":"ringi/a1","status":"executing","outcome":null,"requires_settlement":true}]}"#)
        .unwrap();
    let goal = run("say", "daily ループを登録");
    assert_eq!(goal["goal"]["desired"]["loop_schedules"][0], "daily", "{goal}");
    assert_eq!(goal["reconcile_outcomes"][0]["reason_code"], "unsettled_act");
    run("tick", "--live");
    assert!(!dir.join("installed").exists());
    fs::write(dir.join("acts"), r#"{"schema":"cpt.act-list/1","items":[]}"#).unwrap();
    let report = run("tick", "--live");
    assert!(dir.join("installed").exists(), "{report}");
    assert_eq!(report["reconcile_outcomes"][0]["status"], "applied");
}

#[test]
fn registered_work_route_checks_the_connection_again_on_tick() {
    let Some((cpt_bin, ops_bin)) = binaries() else { return };
    let env = TestEnv::new(cpt_bin, ops_bin);
    env.setup_ops_ext("owner = \"Ops Test\"\ntz = \"Asia/Tokyo\"\n");
    let mut cfg = fs::OpenOptions::new().append(true).open(env.config.join("ext/ops.toml")).unwrap();
    writeln!(cfg, "\n[work_routes.forecast]\ncompartment = \"ringi\"\nartifact = \"work/weather.md\"\nrequires = \"browser\"").unwrap();
    drop(cfg);
    env.accept_ext();
    let cpt = env.cpt_bin.to_str().unwrap();
    let out = env.run_ops(&["--settings", cpt, "say", "@forecast ブラウザで天気を調べて", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let goal: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(goal["goal"]["desired"]["works"][0]["artifact"], "work/weather.md", "{goal}");
    assert_eq!(goal["reconcile_outcomes"][0]["status"], "applied", "{goal}");
    fs::write(env.root.join("ringi").join(cpt_client::layout::LABEL_FILE), "compartment = \"ringi\"\nallow = []\n").unwrap();
    let out = env.run_ops(&["--settings", cpt, "tick", "--live", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["reconcile_outcomes"][0]["reason_code"], "route_unavailable", "{report}");
}
