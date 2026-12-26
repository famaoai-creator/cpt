//! `cpt-notify` against the real `cpt` in a tree of its own.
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
            None => Some(Path::new(env!("CARGO_BIN_EXE_cpt-notify")).with_file_name("cpt")).filter(|p| p.is_file()).or_else(|| {
                eprintln!("skipping: cpt is not beside cpt-notify; build cpt or set CPT_TEST_BIN");
                None
            })?,
        };
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = Tree { _tmp: tmp, base, cpt };
        t.write(&format!("tree/{}", cpt_client::layout::ROOT_FILE), "");
        // Both end in three days, which the agenda shows.
        let until = &cpt_client::rfc3339_unix(cpt_client::now_unix() + 3 * 86_400)[..10];
        for c in ["company-a", "company-b"] {
            t.write(&format!("tree/{c}/{}", cpt_client::layout::LABEL_FILE), &format!("compartment = \"{c}\"\nallow = []\nuntil = \"{until}\"\n"));
        }
        t.write("config/ext/notify.toml", settings);
        std::fs::create_dir_all(t.base.join("state")).unwrap();
        Some(t)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.base.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn run(&self, program: &Path, args: &[&str]) -> (Option<i32>, String, String) {
        let mut cmd = Command::new(program);
        for (k, _) in std::env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("CPT_")) {
            cmd.env_remove(k);
        }
        cmd.env(cpt_client::env::CONFIG_DIR, self.base.join("config")).env(cpt_client::env::STATE_DIR, self.base.join("state"));
        let out = cmd.current_dir(self.base.join("tree")).args(args).output().unwrap();
        (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
    }

    fn notify(&self, args: &[&str]) -> Value {
        let mut all = args.to_vec();
        all.extend(["--cpt", self.cpt.to_str().unwrap()]);
        let (code, out, err) = self.run(Path::new(env!("CARGO_BIN_EXE_cpt-notify")), &all);
        assert_eq!(code, Some(0), "{args:?}: {out}{err}");
        serde_json::from_str(&out).unwrap()
    }
}

/// The settings the README shows.
fn readme_settings() -> String {
    let readme = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md")).unwrap();
    readme.split("```toml\n").nth(1).and_then(|s| s.split("```").next()).unwrap().to_owned()
}

#[test]
fn the_readme_settings_judge_the_registered_compartments_and_name_the_others() {
    let Some(t) = Tree::new(&readme_settings()) else { return };
    // Both scopes the README lists: company-a and operator. company-b is not registered.
    let checked = t.notify(&["check-settings"]);
    assert_eq!(checked["compartments"], serde_json::json!(["company-a"]), "{checked}");
    assert_eq!(checked["unregistered"], serde_json::json!(["company-b"]), "{checked}");

    let first = t.notify(&["tick"]);
    assert_eq!((&first["recorded"], &first["frequency_scope"], &first["dropped"]), (&true.into(), &"operator".into(), &0.into()), "{first}");
    assert!(first["audit_cursor"].is_u64(), "{first}");
    let judged = first["decisions"].as_array().unwrap();
    assert!(judged.len() == 1 && judged[0]["compartment"] == "company-a" && judged[0]["reason_code"] == "deadline_within_7d", "{first}");
    let second = t.notify(&["tick"]);
    assert!(second["audit_cursor"].as_u64() > first["audit_cursor"].as_u64(), "{second}");
    assert_eq!(t.notify(&["decisions"])["decisions"].as_array().unwrap().len(), 2);
}
