//! Robustness: the clock set back, two readers of one inbox, a reused pid, a gate that
//! hangs with children, and what the command line says when called wrong.
use cpt::label::CompartmentId;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

#[path = "support/tree.rs"]
mod tree;
use tree::w;
use tree::Tree;

fn tree() -> (Tree, PathBuf) {
    let t = Tree::named("work");
    t.label("company-a", "company-a", "").label("company-b", "company-b", "[talk]\n");
    t.write("company-a/share/b/x.md", "shared");
    let root = t.root.clone();
    (t, root)
}

/// A first log line dated `time`, chained as cpt chains it.
fn plant(root: &Path, time: &str) {
    let mut body = Map::new();
    body.insert("tool".into(), json!("test"));
    body.insert("access".into(), json!("note"));
    body.insert("seq".into(), json!(0));
    body.insert("time".into(), json!(time));
    body.insert("prev".into(), json!(cpt::audit::genesis()));
    let sorted: std::collections::BTreeMap<_, _> = body.clone().into_iter().collect();
    let hash = cpt::audit::sha256_hex(format!("{}\n{}", cpt::audit::genesis(), serde_json::to_string(&sorted).unwrap()).as_bytes());
    body.insert("hash".into(), json!(hash));
    w(&cpt::audit::log_path(root), &format!("{}\n", Value::Object(body)));
    assert!(cpt::audit::verify(root).is_ok(), "the planted line chains");
}

#[test]
fn a_clock_set_back_does_not_bring_an_ended_agreement_back() {
    let (_t, root) = tree();
    w(
        &root.join(".cpt-agreements.toml"),
        "[[agreement]]\nid = \"nda-ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"share/b\"\nuntil = \"2098-12-31\"\n",
    );
    let b = CompartmentId::new("company-b").unwrap();
    let file = root.join("company-a/share/b/x.md");
    assert!(cpt::judge(Some(&b), cpt::Access::Read, &file, &root).unwrap().1.allowed, "in force today");
    plant(&root, "2099-01-01T00:00:00Z");
    assert_eq!(cpt::clock::today(&root).unwrap(), "2099-01-01");
    let (_, d) = cpt::judge(Some(&b), cpt::Access::Read, &file, &root).unwrap();
    assert!(!d.allowed && d.reason.contains("ended on 2098-12-31"), "{}", d.reason);
}

#[test]
fn turning_the_clock_back_does_not_reopen_an_expired_compartment() {
    let (_t, root) = tree();
    let label = root.join("company-a/.label.toml");
    let text = std::fs::read_to_string(&label).unwrap();
    w(&label, &format!("{text}until = \"2098-12-31\"\n"));
    let a = CompartmentId::new("company-a").unwrap();
    let file = root.join("company-a/x.md");
    assert!(cpt::judge(Some(&a), cpt::Access::Write, &file, &root).unwrap().1.allowed, "open today");
    plant(&root, "2099-01-01T00:00:00Z");
    let (_, d) = cpt::judge(Some(&a), cpt::Access::Read, &file, &root).unwrap();
    assert!(!d.allowed && d.reason.contains("ended on 2098-12-31"), "{}", d.reason);
}

#[test]
fn two_readers_of_one_inbox_take_each_message_once() {
    let (_t, root) = tree();
    let b = CompartmentId::new("company-b").unwrap();
    for run in ["r-from", "r-to"] {
        cpt::life::start_with(&root, &b, run, "claude", std::process::id(), Default::default()).unwrap();
    }
    let sent: Vec<String> = (0..20).map(|i| cpt::mail::send(&root, &b, "r-from", "from", "r-to", &format!("m{i}")).unwrap()).collect();
    let readers: Vec<_> = (0..2)
        .map(|_| {
            let (root, b) = (root.clone(), b.clone());
            std::thread::spawn(move || {
                let mut got = Vec::new();
                for _ in 0..5 {
                    got.extend(cpt::mail::take(&root, &b, "r-to").unwrap().into_iter().map(|m| m.id));
                }
                got
            })
        })
        .collect();
    let mut got: Vec<String> = readers.into_iter().flat_map(|h| h.join().unwrap()).collect();
    got.sort();
    let mut want = sent.clone();
    want.sort();
    assert_eq!(got, want, "every message once, none twice");
    assert!(cpt::mail::take(&root, &b, "r-to").unwrap().is_empty());
}

#[test]
fn a_reused_pid_is_not_the_launch() {
    let me = std::process::id();
    let started = cpt::life::process_started(me).expect("ps tells when this process started");
    let run = |pid_started: Option<String>| cpt::life::Run {
        run: "r1".into(),
        compartment: CompartmentId::new("company-b").unwrap(),
        llm: "claude".into(),
        pid: me,
        pid_started,
        started: "2026-01-01T00:00:00Z".into(),
        status: cpt::life::RunStatus::Running,
        reason: None,
    };
    assert!(cpt::life::running(&run(Some(started))));
    assert!(!cpt::life::running(&run(Some("Thu Jan  1 00:00:00 1970".into()))), "same pid, another process");
    assert!(cpt::life::running(&run(None)), "an old record without the time is judged by the pid");
}

#[test]
fn a_gate_that_hangs_is_a_refusal_and_its_children_go_too() {
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("child-alive");
    let script = format!("(sleep 3; touch '{}') & sleep 30", marker.display());
    let gate = cpt::gate::Gate::parse(&format!("command = [\"/bin/sh\", \"-c\", {script:?}]\ntimeout_ms = 300\n")).unwrap();
    let t = std::time::Instant::now();
    let why = gate.ask(&json!({ "schema": "cpt.gate/1", "point": "tool" })).expect("a gate that does not answer refuses");
    assert!(t.elapsed() < std::time::Duration::from_secs(3), "answered at the timeout, not when the gate ended");
    assert!(!why.is_empty());
    std::thread::sleep(std::time::Duration::from_millis(3500));
    assert!(!marker.exists(), "the gate's child was killed with it");
}

fn cpt(args: &[&str], dir: &Path) -> std::process::Output {
    tree::cpt().args(args).current_dir(dir).output().unwrap()
}

#[test]
fn the_command_line_helps_and_says_what_went_wrong() {
    let (_t, root) = tree();
    let help = cpt(&["help"], &root);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Outside sessions"));
    let v = cpt(&["--version"], &root);
    assert!(v.status.success() && String::from_utf8_lossy(&v.stdout).starts_with("cpt "));
    // It says the commit it was built from: hex digits, or `unknown` for a build without git.
    let said = String::from_utf8_lossy(&v.stdout).trim().to_owned();
    let commit = said.strip_suffix(')').and_then(|s| s.rsplit_once(" (commit ")).map(|(_, c)| c.to_owned()).unwrap_or_default();
    assert!(commit == "unknown" || (commit.len() >= 7 && commit.bytes().all(|b| b.is_ascii_hexdigit())), "{said}");

    let wrong = cpt(&["stop", "r1"], &root);
    assert_eq!(wrong.status.code(), Some(2));
    let err = String::from_utf8_lossy(&wrong.stderr);
    assert!(err.lines().next().unwrap().starts_with("cpt: usage: cpt stop <run> --reason <text>"), "{err}");
    let j: Value = serde_json::from_str(err.lines().nth(1).expect("a JSON line when stderr is no terminal")).unwrap();
    assert_eq!((j["schema"].as_str(), j["kind"].as_str()), (Some("cpt.error/1"), Some("usage")));

    // A refusal is an answer: exit 1, kind people_only.
    let refused = tree::cpt().args(["release", "x", "--reason", "y"]).current_dir(&root).env("CPT_SESSION", "company-b").output().unwrap();
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("\"kind\":\"people_only\""));
    // Stopping a run that has ended is no error.
    cpt::life::start_with(&root, &CompartmentId::new("company-b").unwrap(), "r-done", "claude", std::process::id(), Default::default()).unwrap();
    cpt::life::end(&root, "r-done", "done").unwrap();
    let s = cpt(&["stop", "r-done", "--reason", "no", "longer", "needed"], &root);
    assert!(s.status.success(), "{}", String::from_utf8_lossy(&s.stderr));
    let j: Value = serde_json::from_slice(&s.stdout).unwrap();
    assert_eq!((j["stopped"].as_bool(), j["status"].as_str()), (Some(false), Some("ended")));
    assert!(String::from_utf8_lossy(&cpt(&["stop", "nope", "--reason", "x"], &root).stderr).contains("no run 'nope'; cpt sessions lists them"));

    let outside = tempfile::tempdir().unwrap();
    let e = cpt(&["agreement", "list"], outside.path());
    assert!(String::from_utf8_lossy(&e.stderr).contains("touch <folder>/.cpt-root.toml"));

    for (args, schema) in
        [(&["which", "company-a"][..], "cpt.which/1"), (&["agreement", "list"][..], "cpt.agreements/1"), (&["sessions"][..], "cpt.sessions/1")]
    {
        let out = cpt(args, &root);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        let j: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(j["schema"], json!(schema), "{args:?}");
    }
}

#[test]
fn what_ended_launches_leave_is_tidied() {
    let (_t, root) = tree();
    let state = root.join("state");
    let b = CompartmentId::new("company-b").unwrap();
    for run in ["r-old", "r-live"] {
        cpt::life::start_with(&root, &b, run, "claude", std::process::id(), Default::default()).unwrap();
        w(&state.join("broken").join(run), "x");
        w(&root.join(".cpt/mail").join(run).join("read/m.json"), "{}");
    }
    cpt::life::end(&root, "r-old", "done").unwrap();
    assert_eq!(cpt::life::tidy(&root, &state, 30).unwrap(), 0, "ended today: kept");
    assert_eq!(cpt::life::tidy(&root, &state, 0).unwrap(), 1);
    assert!(!state.join("broken/r-old").exists() && !root.join(".cpt/mail/r-old").exists());
    assert!(state.join("broken/r-live").exists() && root.join(".cpt/mail/r-live").exists(), "a running launch keeps its own");
}
