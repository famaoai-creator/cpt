//! The index of the audit log: kept up to date as the log grows, checked against the chain.
use cpt::*;
use serde_json::json;
use std::fs;

fn tree() -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fs::write(root.join(ROOT_FILE), "").unwrap();
    (tmp, root)
}

fn read_event(root: &std::path::Path, run: &str, owner: &str) {
    audit::append(root, &json!({ "tool": "Read", "access": "read", "allowed": true, "run": run, "path": "/x", "compartment": owner, "agreement": "nda" }))
        .unwrap();
}

#[test]
fn the_index_follows_the_log_as_it_grows() {
    let (_t, root) = tree();
    read_event(&root, "run-1", "company-a");
    assert_eq!(origin::of_session(&root, "run-1").unwrap().len(), 1);
    assert!(root.join(".cpt/index.db").is_file());
    read_event(&root, "run-1", "company-c");
    read_event(&root, "run-2", "company-a");
    assert_eq!(origin::of_session(&root, "run-1").unwrap().len(), 2, "lines appended later are read");
    assert_eq!(origin::of_session(&root, "run-2").unwrap().len(), 1);
    assert!(!index::rebuild(&root).unwrap(), "agrees with the whole log");
}

#[test]
fn a_log_that_no_longer_continues_the_index_is_read_again_and_verified() {
    let (_t, root) = tree();
    read_event(&root, "run-1", "company-a");
    read_event(&root, "run-1", "company-c");
    origin::of_session(&root, "run-1").unwrap();
    // Someone rewrites the log with fewer lines: read again from the start (it verifies).
    let log = audit::log_path(&root);
    let first = fs::read_to_string(&log).unwrap().lines().next().unwrap().to_owned();
    fs::write(&log, format!("{first}\n")).unwrap();
    assert_eq!(origin::of_session(&root, "run-1").unwrap().len(), 1);
    // A line edited where the index has not read yet: refused.
    read_event(&root, "run-1", "company-c");
    let text = fs::read_to_string(&log).unwrap().replace("company-c", "company-x");
    fs::write(&log, text).unwrap();
    let e = origin::of_session(&root, "run-1").unwrap_err();
    assert!(e.contains("fails verification"), "{e}");
}

#[test]
fn a_rebuild_finds_a_line_edited_in_what_was_indexed() {
    let (_t, root) = tree();
    read_event(&root, "run-1", "company-a");
    read_event(&root, "run-1", "company-c");
    origin::of_session(&root, "run-1").unwrap();
    // The same length, so the index alone cannot see it: the launch's rebuild does.
    let log = audit::log_path(&root);
    let text = fs::read_to_string(&log).unwrap().replacen("company-a", "company-b", 1);
    fs::write(&log, text).unwrap();
    assert!(index::rebuild(&root).unwrap_err().contains("hash does not match"));
    // A damaged index is replaced, and said to have disagreed.
    let (_t2, root2) = tree();
    read_event(&root2, "run-1", "company-a");
    origin::of_session(&root2, "run-1").unwrap();
    let db = rusqlite::Connection::open(root2.join(".cpt/index.db")).unwrap();
    db.execute("UPDATE sessions SET origin = replace(origin, 'company-a', 'company-z')", []).unwrap();
    drop(db);
    assert!(index::rebuild(&root2).unwrap());
    assert_eq!(json!(origin::of_session(&root2, "run-1").unwrap()), json!([{ "agreement": "nda", "owner": "company-a" }]));
}

#[test]
fn a_tool_call_does_not_read_the_whole_log() {
    let (_t, root) = tree();
    for i in 0..3000 {
        read_event(&root, &format!("run-{i}"), "company-a");
    }
    origin::of_session(&root, "run-1").unwrap();
    let start = std::time::Instant::now();
    for _ in 0..50 {
        origin::of_session(&root, "run-1").unwrap();
        life::launch(&root, "run-1").unwrap();
    }
    let per_call = start.elapsed() / 50;
    // Reading and verifying 3000 lines takes far longer; the index only parses itself.
    let full = std::time::Instant::now();
    audit::verify(&root).unwrap();
    let verify = full.elapsed();
    eprintln!("3000 lines: per call {per_call:?}, full verify {verify:?}");
    assert!(per_call < verify * 3, "per call {per_call:?}, full verify {verify:?}");
}
