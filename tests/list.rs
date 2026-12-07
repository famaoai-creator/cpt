//! The cpt tool `list`: a session with no shell finds what to read. It lists only folders it
//! may read, leaves out cpt's own files, and every listing is in the log.
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

fn w(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

#[test]
fn a_session_lists_what_it_may_read_and_nothing_else() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("work");
    w(&root.join(cpt::ROOT_FILE), "");
    w(&root.join("company-b/.label.toml"), "compartment = \"company-b\"\nallow = []\n");
    w(&root.join("company-a/.label.toml"), "compartment = \"company-a\"\nallow = []\n");
    w(&root.join("company-b/inbox/pack/1-ledger/baseline.md"), "counts");
    w(&root.join("company-b/inbox/pack/2-decisions/decisions.json"), "[]");
    w(&root.join("company-b/inbox/pack/deep/a/b/c/far.md"), "far");
    w(&root.join("company-a/inbox/price.md"), "secret");
    fs::create_dir_all(base.join("state")).unwrap();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let server = cpt::mcp::Server {
        session: Some(b),
        run: Some("r-list".into()),
        cwd: root.join("company-b"),
        config_dir: None,
        state_dir: base.join("state"),
        peer_of: None,
        role: None,
        talks: Default::default(),
        terminals: Default::default(),
    };
    let call = |args: Value| -> Value { server.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "list", "arguments": args } })).unwrap() };
    let text = |v: &Value| v["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned();

    let v = call(json!({ "path": "inbox/pack" }));
    let t = text(&v);
    assert!(t.contains("1-ledger/baseline.md  (6 bytes)") && t.contains("2-decisions/decisions.json"), "{t}");
    // Three levels by default: what lies deeper is found by listing further down.
    assert!(t.contains("deep/a/b/") && !t.contains("far.md"), "{t}");
    assert!(text(&call(json!({ "path": "inbox/pack/deep", "depth": 8 }))).contains("a/b/c/far.md"));
    // The label is cpt's, not a file to read.
    assert!(!text(&call(json!({}))).contains(".label.toml"));
    // Another compartment's folder is refused, and the refusal is in the log.
    let v = call(json!({ "path": "../company-a/inbox" }));
    assert_eq!(v["result"]["isError"], true, "{v}");
    assert!(!text(&v).contains("price.md"));
    let log = cpt::audit::read(&root, None, None).unwrap();
    let listed: Vec<&Value> = log.iter().filter(|l| l["tool"] == "cpt list").collect();
    assert_eq!(listed.len(), 4);
    assert!(listed.iter().any(|l| l["allowed"] == false && l["path"].as_str().unwrap().ends_with("company-a/inbox")));
}

#[test]
fn an_agent_does_not_open_a_second_work_for_an_artifact_under_way() {
    use cpt::work::{self, Criterion};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("work");
    w(&root.join(cpt::ROOT_FILE), "");
    w(&root.join("company-b/.label.toml"), "compartment = \"company-b\"\nallow = []\n");
    let dir = root.join("company-b");
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let p = work::place(Some(&b), &dir).unwrap();
    let art = || vec![Criterion::Artifact(dir.join("work/report.html"))];
    let first = work::open(&p, "the report", art(), "person:P").unwrap();
    let err = work::open(&p, "the report, again", art(), "agent:run-1").unwrap_err();
    assert!(err.contains(&first), "{err}");
    // The person (or a recipe) may still open what they mean to.
    assert!(work::open(&p, "a second report", art(), "person:P").is_ok());
}
