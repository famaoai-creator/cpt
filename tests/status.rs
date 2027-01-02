//! `cpt status`: every check in one answer, what to run next for each that is not well,
//! exit 1 if one is not, and nothing changed by asking.
#![cfg(unix)]
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
#[path = "support/schema.rs"]
mod schema;
#[path = "support/tree.rs"]
mod tree;
use tree::Tree as T;

fn status(t: &T, dir: &str) -> (Option<i32>, Value) {
    let o = t.cpt(dir).args(["status"]).output().unwrap();
    let v: Value =
        serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)));
    schema::validate(&Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas/cpt.status-1.schema.json"), &v);
    (o.status.code(), v)
}

fn item<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["items"].as_array().unwrap().iter().find(|i| i["name"] == name).unwrap_or_else(|| panic!("no item {name}: {v}"))
}

/// Every file under `dir` with its length and time of change, but the index of the audit
/// log: a copy of the log that every cpt command brings up to date when it looks for the
/// launches (is a session calling?), and whose database SQLite opens with files beside it.
fn snapshot(dir: &Path) -> Vec<(String, u64, std::time::SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let m = e.metadata().unwrap();
            if m.is_dir() {
                stack.push(e.path());
            } else if !e.file_name().to_string_lossy().starts_with("index.") {
                out.push((e.path().to_string_lossy().into_owned(), m.len(), m.modified().unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn a_tree_that_is_well_says_so_and_asking_changes_nothing() {
    let t = T::new();
    t.label("acme", "acme", "");
    cpt::audit::append(&t.root, &json!({ "tool": "Read", "access": "read", "allowed": true, "run": "r1", "path": "/x", "compartment": "acme" })).unwrap();
    cpt::index::load(&t.root).unwrap();
    let before = snapshot(&t.base);
    let (code, v) = status(&t, "acme");
    assert_eq!(code, Some(0), "{v}");
    assert_eq!(v["ok"], true);
    assert_eq!(v["root"], json!(t.root));
    let names: Vec<&str> = v["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["config", "state", "extensions", "policy", "loops", "loop-watch", "tree", "labels", "audit", "index", "intake", "backups"]);
    assert!(v["items"].as_array().unwrap().iter().all(|i| i["ok"] == true && i["next"].is_null()), "{v}");
    assert_eq!(item(&v, "index")["reason"], "holds all 1 line(s) of the log");
    assert_eq!(snapshot(&t.base), before, "no file is made, written or touched");
}

/// The checks themselves read only: an index that is behind or damaged is said, and left as
/// it is (the command that needs it takes the lines in, or writes it again from the log).
#[test]
fn the_index_is_looked_at_as_it_is_on_disk() {
    let t = T::new();
    t.label("acme", "acme", "");
    let look = || cpt::status::items(Some(&t.root), Some(&t.config), Some(&t.state), cpt::clock::now_unix()).into_iter().find(|i| i.name == "index").unwrap();
    assert!(look().ok && look().reason.starts_with("not built yet"));
    let line = json!({ "tool": "Read", "access": "read", "allowed": true, "run": "r1", "path": "/x", "compartment": "acme" });
    cpt::audit::append(&t.root, &line).unwrap();
    cpt::index::load(&t.root).unwrap();
    cpt::audit::append(&t.root, &line).unwrap();
    let before = snapshot(&t.root);
    assert_eq!((look().ok, look().reason.as_str()), (true, "holds 1 line(s); the next command that needs it takes in the rest"));
    for f in ["index.db-wal", "index.db-shm"] {
        let _ = fs::remove_file(t.root.join(".cpt").join(f));
    }
    fs::write(t.root.join(".cpt/index.db"), "not a database, though as long as a page of one".repeat(40)).unwrap();
    let i = look();
    assert_eq!((i.ok, i.next.as_deref()), (false, Some("cpt audit verify")));
    assert!(i.reason.contains("damaged"), "{}", i.reason);
    assert!(fs::read_to_string(t.root.join(".cpt/index.db")).unwrap().starts_with("not a database"), "it is left as it is");
    assert_eq!(snapshot(&t.root), before);
}

#[test]
fn each_thing_that_is_not_well_is_named_with_what_to_run_next() {
    let t = T::new();
    t.label("acme", "acme", "[backup.offsite]\npath = \"/nonexistent/backups\"\nevery = \"1d\"\n");
    t.write("broken/.label.toml", "compartment = \n");
    cpt::audit::append(&t.root, &json!({ "tool": "Read", "access": "read", "allowed": true, "run": "r1", "path": "/x", "compartment": "acme" })).unwrap();
    // The operator's files, accepted, then changed.
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    fs::write(t.config.join("loops.toml"), "[loop.x]\ncompartment = \"acme\"\nprogram = \"/bin/sh\"\nargs = [\"-c\", \"exit 1\"]\nevery = \"5m\"\n").unwrap();
    let (code, v) = status(&t, "");
    assert_eq!(code, Some(1), "{v}");
    assert_eq!(v["ok"], false);
    let bad = |name: &str, why: &str, next: &str| {
        let i = item(&v, name);
        assert_eq!(i["ok"], false, "{name}: {v}");
        assert!(i["reason"].as_str().unwrap().contains(why), "{name}: {i}");
        assert_eq!(i["next"], next, "{name}: {i}");
    };
    bad("extensions", "loops.toml", "cpt ext status");
    bad("labels", "broken", "cpt label show");
    bad("backups", "acme -> offsite", "cpt backup list");
    assert_eq!(item(&v, "audit")["ok"], true, "{v}");
    // A log that does not verify.
    let log = cpt::audit::log_path(&t.root);
    fs::write(&log, fs::read_to_string(&log).unwrap().replace("/x", "/z")).unwrap();
    let (code, v) = status(&t, "");
    assert_eq!(code, Some(1));
    assert_eq!((&item(&v, "audit")["ok"], &item(&v, "audit")["next"]), (&json!(false), &json!("cpt audit verify")), "{v}");
    assert_eq!(item(&v, "backups")["next"], "cpt audit verify", "{v}");
    // When its launches cannot be read either (no index, and none can be built from it), cpt
    // cannot tell that no session calls. The person still learns what is wrong and what to
    // run; what names compartments is left out.
    for f in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = fs::remove_file(t.root.join(".cpt").join(f));
    }
    let (code, v) = status(&t, "");
    assert_eq!(code, Some(1));
    assert_eq!((&item(&v, "audit")["ok"], &item(&v, "audit")["next"]), (&json!(false), &json!("cpt audit verify")), "{v}");
    assert_eq!(item(&v, "caller")["next"], "cpt caller");
    let names: Vec<&str> = v["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["caller", "audit", "index"]);
}

#[test]
fn outside_a_tree_the_machine_is_still_looked_at_and_a_session_is_refused() {
    let t = T::new();
    let o = tree::cpt().args(["status", "--json"]).current_dir(&t.base).env("CPT_CONFIG_DIR", &t.config).env("CPT_STATE_DIR", &t.state).output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert_eq!((&v["root"], &item(&v, "tree")["ok"], &item(&v, "config")["ok"]), (&Value::Null, &json!(false), &json!(true)), "{v}");
    assert!(v["items"].as_array().unwrap().iter().all(|i| i["name"] != "audit"));
    // It names every compartment's loops and sources: not for a session.
    let o = t.cpt("").args(["status"]).env("CPT_SESSION", "acme").output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.code() == Some(1) && err.contains("\"kind\":\"people_only\""), "{err}");
    let o = t.cpt("").args(["status", "--no-such-flag"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn a_person_at_a_terminal_reads_a_line_per_check() {
    let items = [
        cpt::status::Item { name: "audit", ok: true, reason: "3 line(s)".into(), next: None },
        cpt::status::Item { name: "index", ok: false, reason: "its database is damaged".into(), next: Some("cpt audit verify".into()) },
    ];
    assert_eq!(
        cpt::status::text(&items),
        "ok   audit       3 line(s)\nBAD  index       its database is damaged\n     next: cpt audit verify\n1 of 2 not well\n"
    );
    assert_eq!(cpt::status::report(None, &items, 0)["ok"], false);
}
