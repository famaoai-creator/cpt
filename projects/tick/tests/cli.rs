//! `cpt-tick` against the real `cpt` in a tree of its own, with shell
//! one-liners standing in for the extension ticks.
#![cfg(unix)]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Tree {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    cpt: PathBuf,
}

impl Tree {
    /// None when `cpt` is not built beside this program and `CPT_TEST_BIN` is not set.
    fn new(settings: &str) -> Option<Tree> {
        let cpt = match std::env::var_os("CPT_TEST_BIN") {
            Some(p) => PathBuf::from(p).canonicalize().expect("CPT_TEST_BIN must point to cpt"),
            None => Some(Path::new(env!("CARGO_BIN_EXE_cpt-tick")).with_file_name("cpt")).filter(|p| p.is_file()).or_else(|| {
                eprintln!("skipping: cpt is not beside cpt-tick; build cpt or set CPT_TEST_BIN");
                None
            })?,
        };
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = Tree { _tmp: tmp, base, cpt };
        t.write(&format!("tree/{}", cpt_client::layout::ROOT_FILE), "");
        let until = &cpt_client::rfc3339_unix(cpt_client::now_unix() + 3 * 86_400)[..10];
        t.write(&format!("tree/company-a/{}", cpt_client::layout::LABEL_FILE), &format!("compartment = \"company-a\"\nallow = []\nuntil = \"{until}\"\n"));
        t.write("config/ext/tick.toml", settings);
        std::fs::create_dir_all(t.base.join("state")).unwrap();
        Some(t)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.base.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn tick(&self, args: &[&str]) -> (Option<i32>, Value, String) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_cpt-tick"));
        for (k, _) in std::env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("CPT_")) {
            cmd.env_remove(k);
        }
        cmd.env(cpt_client::env::CONFIG_DIR, self.base.join("config")).env(cpt_client::env::STATE_DIR, self.base.join("state"));
        let out = cmd.current_dir(self.base.join("tree")).args(args).args(["--cpt", self.cpt.to_str().unwrap()]).output().unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        let value = serde_json::from_str(&stdout).unwrap_or(Value::Null);
        (out.status.code(), value, String::from_utf8(out.stderr).unwrap())
    }
}

fn validate(schema_file: &str, value: &Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("schemas").join(schema_file);
    let schema: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let errors: Vec<_> = validator.iter_errors(value).map(|e| e.to_string()).collect();
    assert!(errors.is_empty(), "{schema_file}: {errors:?} for {value}");
}

const SETTINGS: &str = r#"
stale_after_minutes = 15

[[job]]
name = "first"
program = "/bin/sh"
args = ["-c", "echo first >> {root}/order.txt"]

[[job]]
name = "second"
program = "/bin/sh"
args = ["-c", "echo second >> {root}/order.txt"]

[cpt]
scopes = ["operator"]
"#;

#[test]
fn tick_runs_the_jobs_in_order_and_status_shows_the_freshness() {
    let Some(t) = Tree::new(SETTINGS) else { return };

    let (code, checked, err) = t.tick(&["check-settings"]);
    assert_eq!(code, Some(0), "{checked}{err}");
    validate("cpt.tick-settings-1.schema.json", &checked);
    assert_eq!(checked["jobs"].as_array().unwrap().len(), 2, "{checked}");

    // Before any tick, both jobs have never succeeded: status says stopped.
    let (code, before, err) = t.tick(&["status"]);
    assert_eq!(code, Some(1), "{before}{err}");
    assert_eq!(before["ok"], false, "{before}");
    assert_eq!(before["jobs"][0]["age_minutes"], Value::Null, "{before}");

    let (code, ran, err) = t.tick(&["tick"]);
    assert_eq!(code, Some(0), "{ran}{err}");
    validate("cpt.tick-run-1.schema.json", &ran);
    assert_eq!(ran["ok"], true, "{ran}");
    assert_eq!(std::fs::read_to_string(t.base.join("tree/order.txt")).unwrap(), "first\nsecond\n");

    let (code, fresh, err) = t.tick(&["status"]);
    assert_eq!(code, Some(0), "{fresh}{err}");
    validate("cpt.tick-status-1.schema.json", &fresh);
    assert_eq!(fresh["jobs"][0]["age_minutes"], 0, "{fresh}");
    assert_eq!(fresh["jobs"][1]["stale"], false, "{fresh}");

    // An hour later with no tick in between, the bundle has stopped.
    let later = (cpt_client::now_unix() + 3600).to_string();
    let (code, stale, err) = t.tick(&["status", "--now", &later]);
    assert_eq!(code, Some(1), "{stale}{err}");
    assert_eq!(stale["jobs"][0]["stale"], true, "{stale}");
    assert!(stale["jobs"][0]["age_minutes"].as_i64().unwrap() >= 59, "{stale}");
    // The same moment is fresh under a wider bound.
    let (code, wide, err) = t.tick(&["status", "--now", &later, "--max-age-minutes", "120"]);
    assert_eq!(code, Some(0), "{wide}{err}");
}

#[test]
fn a_failing_job_does_not_stop_the_others_and_is_recorded() {
    let settings = SETTINGS.replace("echo first >> {root}/order.txt", "echo boom >&2; exit 3");
    let Some(t) = Tree::new(&settings) else { return };

    let (code, ran, err) = t.tick(&["tick"]);
    assert_eq!(code, Some(2), "{ran}{err}");
    assert_eq!(ran["ok"], false, "{ran}");
    assert_eq!(ran["jobs"][0]["ok"], false, "{ran}");
    assert_eq!(ran["jobs"][0]["exit_code"], 3, "{ran}");
    assert!(!ran.to_string().contains("boom"));
    assert_eq!(ran["jobs"][1]["ok"], true, "{ran}");
    assert_eq!(std::fs::read_to_string(t.base.join("tree/order.txt")).unwrap(), "second\n");

    // The failed job never succeeded, so status reports it stopped, with
    // the failure on the record; the other job is fresh.
    let (code, status, err) = t.tick(&["status"]);
    assert_eq!(code, Some(1), "{status}{err}");
    assert_eq!(status["jobs"][0]["stale"], true, "{status}");
    assert!(!status.to_string().contains("boom"));
    assert_eq!(status["jobs"][0]["exit_code"], 3, "{status}");
    assert_eq!(status["jobs"][1]["stale"], false, "{status}");
}

#[test]
fn slow_job_advances_the_next_start_and_overlaps_preserve_success() {
    let settings = SETTINGS.replace("echo first", "sleep 1; echo first");
    let Some(t) = Tree::new(&settings) else { return };
    assert_eq!(t.tick(&["check-settings"]).0, Some(0));
    std::thread::scope(|scope| {
        let older = scope.spawn(|| t.tick(&["tick", "--now", "100"]));
        let (code, ran, err) = t.tick(&["tick", "--now", "500"]);
        assert_eq!(code, Some(0), "{ran}{err}");
        assert!(ran["jobs"][1]["started_at"].as_i64().unwrap() >= 501);
        let (code, ran, err) = older.join().unwrap();
        assert_eq!(code, Some(0), "{ran}{err}");
    });
    let (code, status, err) = t.tick(&["status", "--now", "510"]);
    assert_eq!(code, Some(0), "{status}{err}");
    for job in status["jobs"].as_array().unwrap() {
        assert!(job["last_ok_at"].as_i64().unwrap() >= 501);
    }
}
