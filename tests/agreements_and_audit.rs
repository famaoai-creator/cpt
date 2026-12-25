use cpt::*;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// root/ (.cpt-root.toml)
///   a/ company-a: secret.md, to-b/plan.md (shared with b under nda-ab)
///   b/ company-b: own.md
///   c/ company-c
struct Tree {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Tree {
    fn new(agreements: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("work");
        let t = Tree { _tmp: tmp, root };
        t.w(ROOT_FILE, "");
        t.w("a/.label.toml", "compartment = \"company-a\"\n");
        t.w("a/secret.md", "A only");
        t.w("a/to-b/plan.md", "A shares this with B");
        t.w("b/.label.toml", "compartment = \"company-b\"\n");
        t.w("b/own.md", "B");
        t.w("c/.label.toml", "compartment = \"company-c\"\n");
        if !agreements.is_empty() {
            t.w(AGREEMENTS_FILE, agreements);
        }
        t
    }
    fn w(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
    fn decide(&self, session: &str, access: Access, rel: &str, today: &str) -> Decision {
        let agreements = agreement::load(&self.root).unwrap();
        let r = locate(&self.p(rel), &self.root).unwrap();
        let s = CompartmentId::new(session).unwrap();
        decide(Some(&s), access, &r, &Context { agreements: &agreements, today, ..Context::NONE })
    }
    fn hook(&self, cwd: &str, tool: &str, input: Value) -> Option<String> {
        let payload = json!({ "cwd": self.p(cwd), "tool_name": tool, "tool_input": input });
        test_hook::pre_tool_use_unpinned(&payload.to_string(), None)
    }
    fn log_lines(&self) -> Vec<Value> {
        audit::read(&self.root, None, None).unwrap()
    }
}

const NDA: &str = r#"
[[agreement]]
id = "nda-ab"
owner = "company-a"
reader = "company-b"
path = "to-b"
until = "2027-03-31"
"#;

use Access::{Read, Write};

// ---- agreements ----

#[test]
fn an_agreement_lets_the_reader_read_only_the_granted_folder() {
    let t = Tree::new(NDA);
    let d = t.decide("company-b", Read, "a/to-b/plan.md", "2026-12-04");
    assert!(d.allowed, "{}", d.reason);
    assert_eq!(d.agreement.as_deref(), Some("nda-ab"));

    assert!(!t.decide("company-b", Read, "a/secret.md", "2026-12-04").allowed, "outside the granted folder");
    assert!(!t.decide("company-b", Write, "a/to-b/plan.md", "2026-12-04").allowed, "agreements never grant writing");
    assert!(!t.decide("company-c", Read, "a/to-b/plan.md", "2026-12-04").allowed, "only the named reader");
    assert!(!t.decide("company-a", Read, "b/own.md", "2026-12-04").allowed, "one-way");
}

#[test]
fn an_agreement_ends_after_its_last_day() {
    let t = Tree::new(NDA);
    assert!(t.decide("company-b", Read, "a/to-b/plan.md", "2027-03-31").allowed, "last day inclusive");
    assert!(!t.decide("company-b", Read, "a/to-b/plan.md", "2027-04-01").allowed);
}

#[cfg(unix)]
#[test]
fn symlinks_cannot_widen_an_agreement() {
    let t = Tree::new(NDA);
    // A link inside the granted folder that points elsewhere in A.
    std::os::unix::fs::symlink(t.p("a/secret.md"), t.p("a/to-b/link.md")).unwrap();
    assert!(!t.decide("company-b", Read, "a/to-b/link.md", "2026-12-04").allowed);
    // The granted folder itself replaced by a link to all of A.
    fs::remove_dir_all(t.p("a/to-b")).unwrap();
    std::os::unix::fs::symlink(t.p("a"), t.p("a/to-b")).unwrap();
    assert!(!t.decide("company-b", Read, "a/secret.md", "2026-12-04").allowed);
    assert!(!t.decide("company-b", Read, "a/to-b/secret.md", "2026-12-04").allowed);
}

#[test]
fn broken_agreements_are_errors() {
    for bad in [
        "[[agreement]]\nid = \"x\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"../b\"\n",
        "[[agreement]]\nid = \"x\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"/etc\"\n",
        "[[agreement]]\nid = \"x\"\nowner = \"company-a\"\nreader = \"company-a\"\npath = \".\"\n",
        "[[agreement]]\nid = \"x\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \".\"\nuntil = \"next year\"\n",
        "[[agreement]]\nid = \"x\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \".\"\npurpose = \"typo\"\n",
    ] {
        let t = Tree::new(bad);
        assert!(agreement::load(&t.root).is_err(), "{bad}");
    }
}

#[test]
fn the_agreements_file_cannot_be_written_from_a_session() {
    let t = Tree::new(NDA);
    assert!(!t.decide("company-a", Write, AGREEMENTS_FILE, "2026-12-04").allowed);
    assert!(!t.decide("company-a", Write, &format!("a/{AGREEMENTS_FILE}"), "2026-12-04").allowed);
}

#[test]
fn a_label_outside_any_managed_tree_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("loose");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(LABEL_FILE), "compartment = \"company-x\"\n").unwrap();
    let err = locate(&dir.join("f.md"), tmp.path()).unwrap_err();
    assert!(err.message.contains(ROOT_FILE), "{err}");
}

// ---- audit log via the hook ----

#[test]
fn the_hook_records_every_managed_decision_and_the_chain_verifies() {
    let t = Tree::new(NDA);
    assert_eq!(t.hook("b", "Read", json!({"file_path": "own.md"})), None);
    assert_eq!(t.hook("b", "Read", json!({"file_path": t.p("a/to-b/plan.md")})), None);
    assert!(t.hook("b", "Read", json!({"file_path": t.p("a/secret.md")})).is_some());

    let lines = t.log_lines();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["allowed"], true);
    assert_eq!(lines[0]["session"], "company-b");
    assert_eq!(lines[0]["tool"], "Read");
    assert!(lines[0]["label_sha256"].as_str().is_some_and(|h| h.len() == 64));
    assert_eq!(lines[1]["agreement"], "nda-ab");
    assert_eq!(lines[2]["allowed"], false);
    assert_eq!(lines[2]["compartment"], "company-a");

    let v = audit::verify(&t.root).unwrap();
    assert_eq!(v.lines, 3);
    assert_eq!(v.head, lines[2]["hash"]);
}

#[test]
fn the_disclosure_ledger_is_the_log_filtered_by_agreement() {
    let t = Tree::new(NDA);
    t.hook("b", "Read", json!({"file_path": "own.md"}));
    t.hook("b", "Read", json!({"file_path": t.p("a/to-b/plan.md")}));
    t.hook("b", "Grep", json!({"pattern": "x", "path": t.p("a/to-b")}));
    let ledger = audit::read(&t.root, Some("nda-ab"), None).unwrap();
    assert_eq!(ledger.len(), 2);
    assert!(ledger.iter().all(|l| l["agreement"] == "nda-ab"));
    assert_eq!(audit::read(&t.root, None, Some(1)).unwrap().len(), 1);
}

#[test]
fn unmanaged_reads_are_not_logged_but_denials_are() {
    let t = Tree::new("");
    let outside = t.root.parent().unwrap().join("outside.txt");
    fs::write(&outside, "x").unwrap();
    assert_eq!(t.hook("a", "Read", json!({"file_path": outside})), None);
    assert!(t.log_lines().is_empty());
    assert!(t.hook("a", "Write", json!({"file_path": outside})).is_some());
    assert_eq!(t.log_lines().len(), 1, "the denial is logged in the session's tree");
}

fn rewrite_log(t: &Tree, f: impl FnOnce(&mut Vec<String>)) {
    let path = audit::log_path(&t.root);
    let mut lines: Vec<String> = fs::read_to_string(&path).unwrap().lines().map(str::to_owned).collect();
    f(&mut lines);
    fs::write(&path, lines.join("\n") + "\n").unwrap();
}

fn three_events(t: &Tree) {
    for _ in 0..3 {
        t.hook("a", "Read", json!({"file_path": "secret.md"}));
    }
}

#[test]
fn verify_finds_an_edited_line() {
    let t = Tree::new("");
    three_events(&t);
    rewrite_log(&t, |l| l[1] = l[1].replace("\"allowed\":true", "\"allowed\":false"));
    let err = audit::verify(&t.root).unwrap_err();
    assert!(err.starts_with("line 2") && err.contains("edited"), "{err}");
}

#[test]
fn verify_finds_a_removed_line() {
    let t = Tree::new("");
    three_events(&t);
    rewrite_log(&t, |l| {
        l.remove(1);
    });
    let err = audit::verify(&t.root).unwrap_err();
    assert!(err.starts_with("line 2"), "{err}");
}

#[test]
fn no_record_no_access() {
    let t = Tree::new("");
    // Make the log directory impossible to create.
    fs::write(t.p(audit::AUDIT_DIR), "not a directory").unwrap();
    let out = t.hook("a", "Read", json!({"file_path": "secret.md"})).expect("denied");
    assert!(out.contains("audit log") && out.contains("\"deny\""), "{out}");
}

#[test]
fn the_log_is_out_of_reach_of_governed_file_tools() {
    let t = Tree::new("");
    three_events(&t);
    let log = audit::log_path(&t.root);
    assert!(t.hook("a", "Read", json!({"file_path": log})).is_some());
    assert!(t.hook("a", "Write", json!({"file_path": log})).is_some());
}

#[test]
fn concurrent_hooks_keep_one_unbroken_chain() {
    let t = Tree::new("");
    let root = t.root.clone();
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let cwd: PathBuf = root.join("a");
            std::thread::spawn(move || {
                for _ in 0..10 {
                    let payload = json!({ "cwd": cwd, "tool_name": "Read", "tool_input": {"file_path": "secret.md"} });
                    assert_eq!(test_hook::pre_tool_use_unpinned(&payload.to_string(), None), None);
                }
            })
        })
        .collect();
    for th in threads {
        th.join().unwrap();
    }
    let v = audit::verify(Path::new(&t.root)).unwrap();
    assert_eq!(v.lines, 80);
}

#[path = "support/hook.rs"]
mod test_hook;

#[test]
fn compartment_filter_applies_before_the_audit_tail() {
    let t = tempfile::tempdir().unwrap();
    for c in ["a", "a", "b"] {
        if c == "b" {
            audit::seal(t.path(), 1, &mut |_| Ok(())).unwrap().unwrap();
        }
        audit::append(t.path(), &json!({"compartment":c,"event":"test"})).unwrap();
    }
    let id = CompartmentId::new("a").unwrap();
    let last = |n: usize| {
        let mut out = Vec::new();
        audit::show(t.path(), &audit::Only::default().compartment(id.clone()), Some(n), &mut |v| {
            out.push(v);
            Ok(())
        })
        .unwrap();
        out
    };
    let events = last(1);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["compartment"], "a");
    // Two are not in the open segment: the sealed one is read as well.
    assert_eq!(last(2).len(), 2);
    assert!(last(0).is_empty());
}

/// A line that cannot be added is an `audit_log` error whoever asked for it, and says what to
/// look at: programs act on the kind, and a person on the words.
#[test]
fn a_line_that_cannot_be_written_is_an_audit_log_error_that_says_what_to_do() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    // The log's folder cannot be made: a file has its name.
    fs::write(root.join(audit::AUDIT_DIR), "").unwrap();
    let e = audit::append(&root, &json!({ "tool": "test" })).unwrap_err();
    assert_eq!(e.kind, cpt::error::Kind::AuditLog, "{e}");
    assert!(e.message.contains("cpt audit verify") && e.message.contains(&root.join(audit::AUDIT_DIR).display().to_string()), "{e}");
    // A caller that only reports the words still passes them on.
    let said: String = e.into();
    assert!(said.contains("was not written"), "{said}");
}
