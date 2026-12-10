//! When an agreement ends, what the reader holds under it is found and, a person deciding,
//! deleted: files, the agent's memory, the conversation records.
use cpt::*;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

struct Tree {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
}

const LATER: &str = "2031-01-01";

fn tree() -> Tree {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let root = base.join("work");
    let home = base.join("state/agents/company-b");
    let w = |p: PathBuf, s: &str| {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    };
    w(root.join(ROOT_FILE), "");
    w(root.join("a/.label.toml"), "compartment = \"company-a\"\n");
    w(root.join("a/to-b/price.md"), "A's prices");
    w(root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"claude\"]\n");
    w(root.join(AGREEMENTS_FILE), "[[agreement]]\nid = \"nda-ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"to-b\"\nuntil = \"2030-12-31\"\n");
    w(home.join("projects/-work-b/conv-1234abcd.jsonl"), "the transcript, with A's prices");
    w(home.join("projects/-work-b/conv-other99.jsonl"), "another conversation");
    Tree { _tmp: tmp, root, home }
}

fn call(t: &Tree, event: &str, tool: &str, file: Option<PathBuf>) -> Option<String> {
    let payload = json!({ "cwd": t.root.join("b"), "session_id": "conv-1234abcd", "hook_event_name": event, "tool_name": tool,
                          "tool_input": { "file_path": file } });
    let env = hook::HookEnv { session: Some("company-b"), run: Some("run-d"), agent_home: Some(&t.home), ..Default::default() };
    hook::pre_tool_use(&payload.to_string(), &env)
}

fn session(t: &Tree) {
    let Value::Object(m) = json!({ "agent_home": t.home }) else { panic!() };
    life::start_with(&t.root, &CompartmentId::new("company-b").unwrap(), "run-d", "claude", 0, m).unwrap();
    assert_eq!(call(t, "SessionStart", "", None), None);
    assert_eq!(call(t, "PreToolUse", "Read", Some(t.root.join("a/to-b/price.md"))), None);
    for f in [t.root.join("b/offer.md"), t.home.join("memory/prices.md")] {
        assert_eq!(call(t, "PreToolUse", "Write", Some(f.clone())), None);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(&f, "derived").unwrap();
    }
    fs::write(t.root.join("b/own.md"), "B's own").unwrap();
}

#[test]
fn what_came_under_an_agreement_is_listed() {
    let t = tree();
    session(&t);
    let h = dispose::holdings(&t.root, "nda-ab", LATER).unwrap();
    assert!(!h.in_force);
    let held: Vec<(&str, PathBuf)> = h.held.iter().map(|x| (x.kind, x.path.clone())).collect();
    assert_eq!(held.len(), 2);
    assert!(held.contains(&("file", t.root.join("b/offer.md"))) && held.contains(&("memory", t.home.join("memory/prices.md"))), "{held:?}");
    assert_eq!(h.conversations.len(), 1);
    assert_eq!(h.conversations[0].records, [t.home.join("projects/-work-b/conv-1234abcd.jsonl")]);
    assert!(h.conversations[0].running);
    assert!(dispose::holdings(&t.root, "nope", LATER).is_err());
}

#[test]
fn disposal_waits_for_the_end_and_for_the_sessions_then_deletes_and_records() {
    let t = tree();
    session(&t);
    let e = dispose::dispose(&t.root, "nda-ab", "2030-06-01", "person:x").unwrap_err();
    assert!(e.contains("still in force"), "{e}");
    let e = dispose::dispose(&t.root, "nda-ab", LATER, "person:x").unwrap_err();
    assert!(e.contains("running") && e.contains("run-d"), "{e}");
    life::end(&t.root, "run-d", "other").unwrap();

    // A file a person reviewed and released is not held.
    fs::write(t.root.join("b/reviewed.md"), "checked").unwrap();
    assert_eq!(call(&t, "PreToolUse", "Write", Some(t.root.join("b/reviewed.md"))), None);
    origin::release(&t.root, &t.root.join("b/reviewed.md"), &CompartmentId::new("company-b").unwrap(), "person:x", "no A data").unwrap();

    let d = dispose::dispose(&t.root, "nda-ab", LATER, "person:x").unwrap();
    assert!(d.kept.is_empty(), "{:?}", d.kept);
    assert_eq!(d.deleted.len(), 3, "{:?}", d.deleted);
    assert!(!t.root.join("b/offer.md").exists() && !t.home.join("memory/prices.md").exists());
    assert!(!t.home.join("projects/-work-b/conv-1234abcd.jsonl").exists());
    assert!(t.root.join("b/own.md").exists() && t.root.join("b/reviewed.md").exists());
    assert!(t.home.join("projects/-work-b/conv-other99.jsonl").exists());
    assert!(t.root.join("a/to-b/price.md").exists(), "the owner's own stays");
    let records: Vec<Value> = audit::read(&t.root, None, None).unwrap().into_iter().filter(|e| e["access"] == "dispose").collect();
    assert_eq!(records.len(), 3);
    assert!(records.iter().all(|r| r["agreement"] == "nda-ab" && r["by"] == "person:x"));
    assert!(audit::verify(&t.root).is_ok());
    // Nothing is left to hold.
    let h = dispose::holdings(&t.root, "nda-ab", LATER).unwrap();
    assert!(h.held.is_empty() && h.conversations.iter().all(|c| c.records.is_empty()));
}

#[test]
fn only_a_person_disposes() {
    let t = tree();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_cpt"))
        .args(["agreement", "dispose", "nda-ab"])
        .current_dir(t.root.join("b"))
        .env_remove("CPT_SESSION")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("for a person at a terminal"));
}
