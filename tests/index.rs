//! The index of the audit log: kept up to date as the log grows, checked against the chain.
use cpt::*;
use serde_json::json;
use std::fs;
#[path = "support/tree.rs"]
mod tree;
use tree::Tree;

fn tree() -> (Tree, std::path::PathBuf) {
    let t = Tree::new();
    let root = t.root.clone();
    (t, root)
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
fn the_index_reads_the_legacy_agent_session_field() {
    let (_t, root) = tree();
    audit::append(&root, &json!({ "tool": "Read", "access": "read", "allowed": true, "claude_session": "conv-old", "path": "/x", "compartment": "company-a", "agreement": "nda" }))
        .unwrap();
    audit::append(&root, &json!({ "tool": "SessionStart", "access": "session", "event": "conversation", "run": "run-old", "claude_session": "conv-old", "compartment": "company-a" }))
        .unwrap();
    assert_eq!(origin::of_session(&root, "conv-old").unwrap().len(), 1);
    assert!(index::load(&root).unwrap().links_of("conv-old").unwrap().contains("run-old"));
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

fn break_the_index(root: &std::path::Path) {
    for f in ["index.db-wal", "index.db-shm"] {
        let _ = fs::remove_file(root.join(".cpt").join(f));
    }
    fs::write(root.join(".cpt/index.db"), "not a database, though as long as a page of one".repeat(40)).unwrap();
}

/// An index file that is no database any more is only a broken copy: it is written again
/// from the log, which verifies, and what reads it goes on. The damaged file is kept aside.
#[test]
fn an_index_that_is_no_database_is_written_again_from_a_log_that_verifies() {
    let (_t, root) = tree();
    read_event(&root, "run-1", "company-a");
    origin::of_session(&root, "run-1").unwrap();
    break_the_index(&root);
    assert_eq!(origin::of_session(&root, "run-1").unwrap().len(), 1);
    assert!(fs::read_to_string(root.join(".cpt/index.damaged.db")).unwrap().starts_with("not a database"));
    assert!(!index::rebuild(&root).unwrap(), "the index written again agrees with the log");
    assert!(audit::verify(&root).is_ok());
    // Damaged a second time: mended again, and one file is kept aside, not one per time.
    break_the_index(&root);
    assert_eq!(origin::of_session(&root, "run-1").unwrap().len(), 1);
    let kept = fs::read_dir(root.join(".cpt")).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains("damaged")).count();
    assert_eq!(kept, 1);
}

/// With a log that does not verify, a damaged index is not replaced: the error stays, says
/// both, and the files are as they were.
#[test]
fn a_damaged_index_is_not_written_again_from_a_log_that_does_not_verify() {
    let (_t, root) = tree();
    read_event(&root, "run-1", "company-a");
    read_event(&root, "run-1", "company-c");
    origin::of_session(&root, "run-1").unwrap();
    let log = audit::log_path(&root);
    fs::write(&log, fs::read_to_string(&log).unwrap().replacen("company-a", "company-b", 1)).unwrap();
    break_the_index(&root);
    let e = origin::of_session(&root, "run-1").unwrap_err();
    assert!(e.contains("index is damaged") && e.contains("the log itself does not verify") && e.contains("cpt audit verify"), "{e}");
    assert!(fs::read_to_string(root.join(".cpt/index.db")).unwrap().starts_with("not a database"), "the damaged index is left where it was");
    assert!(!root.join(".cpt/index.damaged.db").exists());
}

/// An origin the index kept that no longer reads is refused, not read as none (which would
/// drop another compartment's mark); `cpt audit verify`'s rebuild replaces it from the log.
#[test]
fn a_kept_origin_that_does_not_read_is_refused_until_the_index_is_rebuilt() {
    let (_t, root) = tree();
    read_event(&root, "run-1", "company-a");
    audit::append(&root, &json!({ "tool": "Write", "access": "write", "allowed": true, "run": "run-1", "path": "/w", "compartment": "company-b", "derived_from": [{ "agreement": "nda", "owner": "company-a" }] }))
        .unwrap();
    assert_eq!(origin::of_session(&root, "run-1").unwrap().len(), 1);
    assert_eq!(origin::of_path(&root, std::path::Path::new("/w")).unwrap().len(), 1);
    let db = rusqlite::Connection::open(root.join(".cpt/index.db")).unwrap();
    db.execute("UPDATE sessions SET origin = 'company-a'", []).unwrap();
    db.execute("UPDATE files SET origin = '[{\"owner\": \"../company-a\"}]'", []).unwrap();
    drop(db);
    for e in [origin::of_session(&root, "run-1").unwrap_err(), origin::of_path(&root, std::path::Path::new("/w")).unwrap_err()] {
        assert!(e.contains("a kept origin does not read") && e.contains("cpt audit verify"), "{e}");
    }
    assert!(index::rebuild(&root).unwrap(), "said to have disagreed");
    assert_eq!(origin::of_session(&root, "run-1").unwrap().len(), 1);
    assert_eq!(origin::of_path(&root, std::path::Path::new("/w")).unwrap().len(), 1);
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

/// `cpt hook` keeps the index it opened for its one call (`index::keep`). A kept index is
/// handed out only while a load now would read no line either: not past a line appended
/// since, not past an index written again, and not once the call is over.
#[test]
fn a_kept_index_is_never_behind_one_opened_now() {
    use std::sync::Arc;
    let (_t, root) = tree();
    read_event(&root, "run-1", "company-a");
    assert!(!Arc::ptr_eq(&index::load(&root).unwrap(), &index::load(&root).unwrap()), "nothing is kept unless asked");
    {
        let _kept = index::keep();
        let first = index::load(&root).unwrap();
        assert!(Arc::ptr_eq(&first, &index::load(&root).unwrap()), "opened once while the log stays as it is");
        assert_eq!(origin::of_session(&root, "run-1").unwrap().len(), 1);

        read_event(&root, "run-1", "company-c");
        let second = index::load(&root).unwrap();
        assert!(!Arc::ptr_eq(&first, &second), "a line was appended: the index is opened again");
        assert_eq!(second.lines(), first.lines() + 1);
        assert_eq!(origin::of_session(&root, "run-1").unwrap().len(), 2, "what the line says is seen");
        assert!(Arc::ptr_eq(&second, &index::load(&root).unwrap()));

        // The log cut back behind what the kept index read (as a restored log would be).
        let log = root.join(".cpt/audit.jsonl");
        let before = fs::read(&log).unwrap();
        read_event(&root, "run-2", "company-a");
        let third = index::load(&root).unwrap();
        fs::write(&log, &before).unwrap();
        assert!(!Arc::ptr_eq(&third, &index::load(&root).unwrap()), "an index that read on is not the log's");
        assert!(origin::of_session(&root, "run-2").unwrap().is_empty(), "the log has no such line");

        // The index written again as a new file: the kept one is of a file that is gone.
        let kept = index::load(&root).unwrap();
        for x in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(root.join(format!(".cpt/index.db{x}")));
        }
        let again = index::load(&root).unwrap();
        assert!(!Arc::ptr_eq(&kept, &again));
        assert_eq!(again.lines(), kept.lines());

        // One tree's index does not answer for another.
        let (_u, other) = tree();
        read_event(&other, "run-9", "company-a");
        assert_eq!(index::load(&other).unwrap().lines(), 1);
        assert_eq!(index::load(&root).unwrap().lines(), 2);
    }
    assert!(!Arc::ptr_eq(&index::load(&root).unwrap(), &index::load(&root).unwrap()), "the call is over: nothing is kept");
}
