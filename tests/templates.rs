//! Policy templates: anyone may list them; writing one as the policy is the person's.
use serde_json::Value;
#[path = "support/tree.rs"]
mod tree;

#[test]
fn the_templates_are_listed_and_only_a_person_writes_one() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let cpt = |args: &[&str]| {
        tree::cpt().args(args).current_dir(&base).env("CPT_CONFIG_DIR", base.join("config")).env("CPT_STATE_DIR", base.join("state")).output().unwrap()
    };
    let o = cpt(&["autonomy", "templates"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["default"], "autonomous");
    let names: Vec<&str> = v["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["autonomous", "by-hand", "fsa", "nist"]);
    // Not at a terminal (a program, a schedule): refused, nothing written.
    let o = cpt(&["autonomy", "init", "--owner", "P"]);
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("for a person"), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(!base.join("config/autonomy.toml").exists());
}
