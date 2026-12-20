//! The decision-conformance kit (kits/decision-conformance): it checks as a cpt.kit/2 kit
//! that needs the compartment's probes, and its program reads the decisions that stand
//! through `cpt decisions list` (the values as JSON, as `--value` parsed them) and the
//! probes through `cpt def show`, and finds a file that says otherwise; with --publish the
//! conflict lands once in the compartment's conformance drop source. It records nothing in
//! the ledger.
use cpt::ledger::{self, Actor, Decide, Policy};
use cpt::work::Place;
use cpt::CompartmentId;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[path = "support/tree.rs"]
mod tree;

const PERSON: &str = "person:t";

fn kit_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/decision-conformance")
}

fn request_label() -> String {
    let (k, _) = cpt::kit::load(&kit_dir()).unwrap();
    k.request.label.unwrap()
}

/// A tree whose compartment `example-co` holds the kit's example files and probes, and a
/// ledger in which a person decided the example case's five issues as `values` say
/// (each as `cpt decisions decide --value` reads it).
fn tree(values: &[&str]) -> (tree::Tree, Place) {
    let t = tree::Tree::new();
    t.label("co", "example-co", &request_label());
    copy(&kit_dir().join("examples/example-co"), &t.root.join("co"));
    let c = CompartmentId::new("example-co").unwrap();
    let probes = fs::read_to_string(kit_dir().join("examples/decision-probes.toml")).unwrap();
    cpt::defs::put(&t.root, &c, &probes, cpt::defs::Put::Add, PERSON).unwrap();
    let p = Place { compartment: c, dir: t.root.join("co"), root: t.root.clone() };
    for (n, v) in values.iter().enumerate() {
        let i = ledger::raise(&p, "req-portal", &format!("issue {n}"), None, None, PERSON, Default::default()).unwrap();
        let d = Decide {
            value: ledger::value(v).unwrap(),
            options: None,
            decided_by: Actor::parse("customer:example-co/tanaka", None).unwrap(),
            decided_at: "2026-12-01".into(),
            via: None,
            evidence: vec![],
            supersedes: None,
            change: None,
            reason: None,
        };
        ledger::decide(&p, &Policy::default(), "req-portal", &i, d, PERSON).unwrap();
    }
    (t, p)
}

fn copy(from: &Path, to: &Path) {
    for e in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            fs::create_dir_all(&target).unwrap();
            copy(&e.path(), &target);
        } else {
            fs::copy(e.path(), target).unwrap();
        }
    }
}

/// Run decision-conform.py in the compartment's folder: its exit code, JSON answer and all it printed.
fn conform(t: &tree::Tree, extra: &[&str]) -> (Option<i32>, Value, String) {
    let mut c = Command::new("python3");
    tree::without_cpt_env(&mut c);
    let o = c
        .arg("-B")
        .arg(kit_dir().join("bin/decision-conform.py"))
        .args([env!("CARGO_BIN_EXE_cpt"), ".", "portal"])
        .args(extra)
        .current_dir(t.root.join("co"))
        .env("HOME", &t.base)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    (o.status.code(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
}

const AS_DECIDED: [&str; 5] = ["30", "#1A73E8", "400", "UTF-8", "true"];

#[test]
fn the_kit_checks_needs_its_probes_and_asks_for_one_conformance_work() {
    let t = tree::Tree::new();
    let o = t.cpt(".").args(["kit", "check", kit_dir().to_str().unwrap()]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["requires"], json!([{ "type": "cpt.decision-probes/1", "need": "required", "why": v["requires"][0]["why"] }]));
    let label = cpt::label::Label::parse(&format!("compartment = \"example-co\"\n{}", request_label())).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(label.recipe.len(), 1);
    let fix = &label.recipe["conformance-fix"];
    assert_eq!(fix.artifact, ["work/conformance/{sid}.md"]);
    assert_eq!(fix.on, ["conformance"]);
}

#[test]
fn decided_values_come_as_json_and_a_file_that_says_otherwise_is_a_conflict() {
    let (t, p) = tree(&AS_DECIDED);
    let recorded = ledger::lines(&p.root, &p.compartment, Some("req-portal")).unwrap().len();
    // The ledger gives each value as --value read it: a number, text, a boolean.
    let o = t.cpt("co").args(["decisions", "list", "req-portal"]).output().unwrap();
    let list: Value = serde_json::from_slice(&o.stdout).unwrap();
    let values: Vec<Value> = list["items"].as_array().unwrap().iter().map(|i| i["value"].clone()).collect();
    assert_eq!(values, [json!(30), json!("#1A73E8"), json!(400), json!("UTF-8"), json!(true)]);

    // Code, a design definition, a configuration and a document all say what was decided.
    let (code, v, all) = conform(&t, &[]);
    assert_eq!(code, Some(0), "{all}");
    assert_eq!(v["tally"], json!({ "match": 5, "conflict": 0, "stale": 0, "unprobed": 0, "open": 0 }), "{all}");

    // The configuration keeps logs 90 days, not the 400 decided: exit 1, with the line to see.
    fs::write(t.root.join("co/config/service.toml"), "[logging]\nretention_days = 90\n\n[export]\nencoding = \"utf8\"\n").unwrap();
    let (md, lock) = (t.base.join("conformance.md"), t.base.join("lock.json"));
    let (code, v, all) = conform(&t, &["--markdown", md.to_str().unwrap(), "--lock", lock.to_str().unwrap(), "--publish"]);
    assert_eq!(code, Some(1), "{all}");
    let conflict = v["checks"].as_array().unwrap().iter().find(|c| c["verdict"] == "conflict").unwrap();
    assert_eq!((&conflict["issue"], &conflict["decided"], &conflict["observed"]), (&json!("I-0003"), &json!(400), &json!(90)));
    assert!(fs::read_to_string(&md).unwrap().contains("| I-0003 | issue 2 | conflict | 400 | 90 | config/service.toml |"));
    let lock: Value = serde_json::from_str(&fs::read_to_string(&lock).unwrap()).unwrap();
    assert_eq!(lock["decisions"].as_array().unwrap().len(), 5);

    // Published once into inbox/conformance/; the same conflict found again opens no second Work.
    assert_eq!(v["publication"]["status"], "published", "{all}");
    let placed = t.root.join("co/inbox/conformance").join(v["publication"]["name"].as_str().unwrap());
    let report: Value = serde_json::from_str(&fs::read_to_string(placed).unwrap()).unwrap();
    assert_eq!(report["checks"].as_array().unwrap().len(), 1);
    let (code, v, all) = conform(&t, &["--publish"]);
    assert_eq!((code, &v["publication"]["status"]), (Some(1), &json!("already-present")), "{all}");

    // It recorded nothing in the ledger.
    assert_eq!(ledger::lines(&p.root, &p.compartment, Some("req-portal")).unwrap().len(), recorded);
}

#[cfg(unix)]
#[test]
fn a_probe_that_reads_outside_the_compartment_through_a_link_is_refused() {
    let (t, _) = tree(&AS_DECIDED);
    t.write("other/secret.toml", "[logging]\nretention_days = 400\n");
    fs::remove_file(t.root.join("co/config/service.toml")).unwrap();
    std::os::unix::fs::symlink(t.root.join("other/secret.toml"), t.root.join("co/config/service.toml")).unwrap();
    let (code, v, all) = conform(&t, &[]);
    assert_eq!((code, &v), (Some(2), &Value::Null), "{all}");
    assert!(all.contains("is a link") && all.contains("cpt.error/1") && !all.contains("Traceback"), "{all}");
}
