//! Matters end to end, through the CLI: an item opens a matter and its first work; an
//! accepted work, a source's fact and a person's edge move it; a failure goes back to
//! work with the declaration's note; too many visits hold it; an asserted fact may only end
//! it; a changed declaration and a session are refused.
#![cfg_attr(not(target_os = "macos"), allow(dead_code, unused_imports))]
use cpt::work::{self, Verdict};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
#[path = "support/tree.rs"]
mod tree;

const PROCESS: &str = r#"schema = "cpt.process/1"
name = "fix-issue"
version = 1
start = "implement"
final = ["done", "dropped"]
open_on = { inbox = "issues" }

[state.implement]
work = "fix"
max_visits = 2

[fact."gh.checks"]
from = "source:gh"

[fact.duplicate]
from = "any"

[[edge]]
from = "implement"
to = "wait_ci"
cause = { work = "accepted" }

[[edge]]
from = "wait_ci"
to = "done"
cause = { fact = "gh.checks", is = { status = "success" } }
binds = { pr = "pr" }

[[edge]]
from = "wait_ci"
to = "implement"
cause = { fact = "gh.checks", is = { status = "failure" } }
note = "CI failed: read the checks of the pull request and fix them"

[[edge]]
from = "wait_ci"
to = "dropped"
cause = { fact = "duplicate" }

[[edge]]
from = "*"
to = "dropped"
cause = { person = true }

[[require]]
state = "done"
after = ["wait_ci"]
"#;

struct T {
    _t: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    config: PathBuf,
    state: PathBuf,
}

impl T {
    fn new() -> T {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let (root, config, state) = (base.join("tree"), base.join("config"), base.join("state"));
        for d in [root.join("b/inbox/issues"), config.join("processes"), state.clone(), base.join("bin")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        fs::write(config.join("processes/fix-issue.toml"), PROCESS).unwrap();
        let script = base.join("bin/gh-facts");
        tree::program(&script, &format!("#!/bin/sh\ncat {}\n", base.join("bin/answer.json").display()));
        let sha = cpt::runtime::sha256_file(&script).unwrap();
        fs::write(config.join("sources.toml"), format!("[source.gh]\ncommand = [\"{}\"]\nsha256 = \"{sha}\"\nevery = \"0s\"\n", script.display())).unwrap();
        let t = T { _t: t, base, root, config, state };
        t.label(&cpt::audit::sha256_hex(PROCESS.as_bytes()));
        t
    }

    fn label(&self, sha: &str) {
        fs::write(
            self.root.join("b/.label.toml"),
            format!(
                "compartment = \"company-b\"\n\
                 [intake.issues]\nkind = \"drop\"\n\
                 [recipe.fix]\ngoal = \"fix {{path}} ({{matter}}) {{why}}\"\nartifact = [\"work/fix/{{sid}}.md\"]\n\
                 [process.fix-issue]\nfile = \"fix-issue.toml\"\nsha256 = \"{sha}\"\n"
            ),
        )
        .unwrap();
    }

    fn cpt(&self, args: &[&str], session: Option<&str>) -> (bool, Value, String) {
        let mut c = tree::cpt();
        c.args(args).current_dir(&self.root).env("HOME", &self.base).env("CPT_CONFIG_DIR", &self.config).env("CPT_STATE_DIR", &self.state);
        if let Some(s) = session {
            c.env("CPT_SESSION", s);
        }
        let o = c.output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        let v = serde_json::from_str(&out).unwrap_or(Value::Null);
        (o.status.success(), v, format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    /// The person looked at what the operator's files hold now and accepted them.
    fn accept_files(&self) {
        cpt::ext::accept(Some(&self.root), &self.config, &self.state, "person:test").unwrap();
    }

    fn tick(&self) -> Value {
        let (_, v, all) = self.cpt(&["matter", "tick"], None);
        assert!(v.is_array() || v.is_object(), "{all}");
        v
    }

    fn matter(&self, id: &str) -> Value {
        let (ok, v, all) = self.cpt(&["matter", "show", &format!("company-b/{id}")], None);
        assert!(ok, "{all}");
        v
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn answer(&self, status: &str) {
        fs::write(self.base.join("bin/answer.json"), format!("{{\"facts\":[{{\"name\":\"gh.checks\",\"value\":{{\"status\":\"{status}\",\"pr\":\"12\"}}}}]}}"))
            .unwrap();
    }

    /// Deliver and accept the matter's current work, as a person reviewing it would.
    fn accept(&self, id: &str) {
        let m = self.matter(id);
        let w = m["work"].as_str().expect("a work is open").to_owned();
        let p = work::Place { compartment: cpt::CompartmentId::new("company-b").unwrap(), dir: self.root.join("b"), root: self.root.clone() };
        let wk = work::show(&p, &w).unwrap();
        let Some(work::Criterion::Artifact(a)) = wk.criteria.first().cloned() else { panic!() };
        fs::create_dir_all(a.parent().unwrap()).unwrap();
        fs::write(&a, format!("fix {}", wk.reworks)).unwrap();
        work::evidence(&p, &w, 0, "", "agent:test").unwrap();
        work::deliver(&p, &w, "", "agent:test").unwrap();
        work::verdict(&p, &w, Verdict::Accept, "", "person:test").unwrap();
    }

    fn issue(&self, n: &str) {
        fs::write(self.root.join(format!("b/inbox/issues/{n}.json")), format!("{{\"number\":{n}}}")).unwrap();
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn goal(t: &T, id: &str) -> String {
    let w = t.matter(id)["work"].as_str().unwrap().to_owned();
    let p = work::Place { compartment: cpt::CompartmentId::new("company-b").unwrap(), dir: t.root.join("b"), root: t.root.clone() };
    work::show(&p, &w).unwrap().goal
}

#[cfg(target_os = "macos")]
#[test]
fn an_issue_goes_to_done_through_work_and_a_source_and_back_when_ci_fails() {
    let t = T::new();
    let (ok, v, all) = t.cpt(&["process", "check", t.config.join("processes/fix-issue.toml").to_str().unwrap(), "--compartment", "company-b"], None);
    assert!(ok && v["ok"] == true, "{all}");
    t.issue("1");
    t.tick();
    let m = t.matter("m1");
    assert_eq!((m["state"].as_str(), m["status"].as_str()), (Some("implement"), Some("active")));
    assert!(goal(&t, "m1").starts_with("fix inbox/issues/1.json (m1)"), "{}", goal(&t, "m1"));
    // Nothing moves while the work is open.
    t.tick();
    assert_eq!(t.matter("m1")["state"], "implement");
    t.accept("m1");
    t.answer("failure");
    t.tick(); // implement -> wait_ci
    assert_eq!(t.matter("m1")["state"], "wait_ci");
    t.tick(); // the source says failure: back to work, with the declaration's note
    let m = t.matter("m1");
    assert_eq!((m["state"].as_str(), m["visits"]["implement"].as_u64()), (Some("implement"), Some(2)));
    assert!(goal(&t, "m1").contains("CI failed: read the checks"), "{}", goal(&t, "m1"));
    let fact = &m["facts"][0];
    assert_eq!((fact["level"].as_str(), fact["by"].as_str()), (Some("computed"), Some("source:gh")));
    // The old failure is used: it does not move the matter again on the next entry.
    t.accept("m1");
    t.answer("success");
    t.tick(); // -> wait_ci
    t.tick(); // success -> done, keeping the PR number
    let m = t.matter("m1");
    assert_eq!((m["state"].as_str(), m["status"].as_str(), m["vars"]["pr"].as_str()), (Some("done"), Some("done"), Some("12")));
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    assert!(log.iter().any(|l| l["access"] == "matter" && l["event"] == "move" && l["to"] == "done" && l["by"] == "cpt"));
}

#[cfg(target_os = "macos")]
#[test]
fn a_matter_that_loops_too_often_is_held_for_a_person() {
    let t = T::new();
    t.issue("2");
    t.tick();
    t.answer("failure");
    t.accept("m1");
    t.tick();
    t.tick(); // failure: implement, visit 2
    t.accept("m1");
    t.tick(); // wait_ci
    t.tick(); // failure again: a third visit would pass max_visits
    let (_, list, _) = t.cpt(&["matter", "list"], None);
    let m = &list["items"][0];
    assert_eq!((m["state"].as_str(), m["held"].as_str()), (Some("wait_ci"), Some("matter:company-b/m1")), "{list}");
}

#[test]
fn an_asserted_fact_only_ends_a_matter_and_the_pin_and_sessions_hold() {
    let t = T::new();
    t.issue("3");
    t.tick();
    // A program may record an asserted fact, but only one the declaration says anyone may.
    let (ok, _, all) = t.cpt(&["fact", "record", "company-b/m1", "--name", "gh.checks", "--value", "{\"status\":\"success\"}"], None);
    assert!(!ok && all.contains("source 'gh' only"), "{all}");
    t.accept("m1");
    t.tick();
    let (ok, v, all) = t.cpt(&["fact", "record", "company-b/m1", "--name", "duplicate", "--value", "{\"of\":\"#1\"}"], None);
    assert!(ok, "{all}");
    assert_eq!(v["fact"], "f1");
    let m = t.matter("m1");
    assert_eq!((m["state"].as_str(), m["facts"][0]["level"].as_str()), (Some("dropped"), Some("asserted")));
    // A person's edge is a person's: a program is told so.
    t.issue("4");
    t.tick();
    let (ok, _, all) = t.cpt(&["matter", "move", "company-b/m2", "--to", "dropped"], None);
    assert!(!ok && all.contains("person"), "{all}");
    let (ok, _, all) = t.cpt(&["matter", "abandon", "company-b/m2", "--reason", "not ours"], None);
    assert!(ok, "{all}");
    assert_eq!(t.matter("m2")["status"], "abandoned");
    // Sessions never touch matters.
    let (ok, _, all) = t.cpt(&["matter", "tick"], Some("company-b"));
    assert!(!ok && all.contains("not for a session"), "{all}");
    // A declaration changed since the label pinned it is not followed.
    fs::write(t.config.join("processes/fix-issue.toml"), PROCESS.replace("max_visits = 2", "max_visits = 9")).unwrap();
    t.accept_files();
    t.issue("5");
    let v = t.tick();
    assert!(v["items"][0]["error"].as_str().unwrap().contains("changed since the label pinned it"), "{v}");
    let (_, list, _) = t.cpt(&["matter", "list"], None);
    assert_eq!(list["items"].as_array().unwrap().len(), 2, "no matter opened for issue 5: {list}");
}

/// A source with hosts reaches them through cpt's door only: its facts are `observed`, and
/// its passage is in the log under the source's run.
#[cfg(target_os = "macos")]
#[test]
fn a_source_with_hosts_observes_through_the_door() {
    use std::io::{Read, Write};
    let up = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = up.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for c in up.incoming().flatten() {
            let mut c = c;
            let mut buf = [0u8; 4096];
            let _ = c.read(&mut buf);
            let body = r#"{"facts":[{"name":"gh.checks","value":{"status":"success","pr":"7"}}]}"#;
            let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        }
    });
    let t = T::new();
    let script = t.base.join("bin/gh-facts");
    fs::write(&script, format!("#!/bin/sh\nexec /usr/bin/curl -fsS --max-time 10 http://127.0.0.1:{port}/checks\n")).unwrap();
    let sha = cpt::runtime::sha256_file(&script).unwrap();
    fs::write(
        t.config.join("sources.toml"),
        format!("[source.gh]\ncommand = [\"{}\"]\nsha256 = \"{sha}\"\nhosts = [\"127.0.0.1\"]\nevery = \"0s\"\n", script.display()),
    )
    .unwrap();
    t.accept_files();
    t.issue("6");
    t.tick();
    t.accept("m1");
    t.tick(); // -> wait_ci
    t.tick(); // the source observes success through the door -> done
    let m = t.matter("m1");
    assert_eq!((m["state"].as_str(), m["facts"][0]["level"].as_str(), m["vars"]["pr"].as_str()), (Some("done"), Some("observed"), Some("7")), "{m}");
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    assert!(log.iter().any(|l| l["access"] == "egress" && l["allowed"] == true && l["run"].as_str().is_some_and(|r| r.starts_with("source:gh:m1:"))));
    // A changed program is not run: nothing is observed, and the tick says why.
    fs::write(&script, "#!/bin/sh\necho '{\"facts\":[]}'\n").unwrap();
    t.issue("7");
    t.tick();
    t.accept("m2");
    t.tick();
    let v = t.tick();
    assert!(v.to_string().contains("not the pinned program"), "{v}");
}

const APPROVAL: &str = r#"schema = "cpt.process/1"
name = "approval"
version = 1
start = "wait"
final = ["go", "dropped"]
open_on = { inbox = "issues" }

[state.wait]

[[edge]]
from = "wait"
to = "go"
cause = { decision = "req/I-0001" }

[[edge]]
from = "wait"
to = "dropped"
cause = { person = true }
"#;

#[test]
fn a_ledger_decision_that_stands_moves_a_matter_and_a_withdrawn_one_does_not() {
    use cpt::ledger::{self, Actor, Decide, Policy};
    let t = T::new();
    fs::write(t.config.join("processes/approval.toml"), APPROVAL).unwrap();
    t.accept_files();
    fs::write(
        t.root.join("b/.label.toml"),
        format!(
            "compartment = \"company-b\"\n[intake.issues]\nkind = \"drop\"\n[process.approval]\nfile = \"approval.toml\"\nsha256 = \"{}\"\n",
            cpt::audit::sha256_hex(APPROVAL.as_bytes())
        ),
    )
    .unwrap();
    fs::write(t.root.join("b/inbox/issues/a.md"), "approve?").unwrap();
    let p = work::Place { compartment: cpt::CompartmentId::new("company-b").unwrap(), dir: t.root.join("b"), root: t.root.clone() };
    ledger::raise(&p, "req", "go ahead?", None, None, "person:t", Default::default()).unwrap();
    t.tick();
    assert_eq!(t.matter("m1")["state"], "wait");
    let decide = |at: &str, sup: Option<&str>| Decide {
        value: serde_json::json!("yes"),
        options: None,
        decided_by: Actor::parse("customer:acme/a", None).unwrap(),
        decided_at: at.into(),
        via: None,
        evidence: vec![],
        supersedes: sup.map(str::to_owned),
        change: sup.map(|_| "overturn".to_owned()),
        reason: sup.map(|_| "changed their mind".to_owned()),
    };
    let (e, _) = ledger::decide(&p, &Policy::default(), "req", "I-0001", decide("2026-12-01", None), "person:t").unwrap();
    // Withdrawn before the tick: it does not stand, so the matter waits.
    ledger::reopen_or_withdraw(&p, "req", "I-0001", "withdrawn", "2026-12-02", "no longer asked", "person:t").unwrap_or_else(|x| panic!("{x} ({e})"));
    t.tick();
    assert_eq!(t.matter("m1")["state"], "wait");
    // A second matter opens now: decisions before it entered its state are not its causes.
    fs::write(t.root.join("b/inbox/issues/b.md"), "approve again?").unwrap();
    t.tick();
    ledger::reopen_or_withdraw(&p, "req", "I-0001", "reopened", "2026-12-03", "asked again", "person:t").unwrap();
    ledger::decide(&p, &Policy::default(), "req", "I-0001", decide("2026-12-04", Some(&e)), "person:t").unwrap();
    t.tick();
    assert_eq!(t.matter("m1")["state"], "go");
    assert_eq!(t.matter("m2")["state"], "go");
    // m3 entered after that decision: it waits for a new one.
    fs::write(t.root.join("b/inbox/issues/c.md"), "and again?").unwrap();
    t.tick();
    assert_eq!(t.matter("m3")["state"], "wait");
}

#[test]
fn a_decision_moves_a_matter_only_when_the_one_named_decided_it_and_it_is_confirmed() {
    use cpt::ledger::{self, Actor, Decide, Policy};
    let t = T::new();
    let text = APPROVAL.replace("decision = \"req/I-0001\"", "decision = \"req/I-0001\", by = \"member:sales/*\", confirmed = true");
    fs::write(t.config.join("processes/approval.toml"), &text).unwrap();
    t.accept_files();
    fs::write(
        t.root.join("b/.label.toml"),
        format!(
            "compartment = \"company-b\"\n[intake.issues]\nkind = \"drop\"\n[process.approval]\nfile = \"approval.toml\"\nsha256 = \"{}\"\n",
            cpt::audit::sha256_hex(text.as_bytes())
        ),
    )
    .unwrap();
    fs::write(t.root.join("b/inbox/issues/a.md"), "approve?").unwrap();
    fs::create_dir_all(t.root.join("b/work")).unwrap();
    fs::write(t.root.join("b/work/approval.eml"), "approved. tanaka").unwrap();
    let p = work::Place { compartment: cpt::CompartmentId::new("company-b").unwrap(), dir: t.root.join("b"), root: t.root.clone() };
    let pol = Policy::default();
    let mail = || vec![ledger::evidence(&p, &pol, "work/approval.eml=mail").unwrap()];
    ledger::raise(&p, "req", "go ahead?", None, None, "person:t", Default::default()).unwrap();
    t.tick();
    let decide = |who: &str, evidence, sup: Option<&str>| Decide {
        value: serde_json::json!("yes"),
        options: None,
        decided_by: Actor::parse(who, None).unwrap(),
        decided_at: "2026-12-01".into(),
        via: None,
        evidence,
        supersedes: sup.map(str::to_owned),
        change: sup.map(|_| "change".to_owned()),
        reason: sup.map(|_| "asked the department".to_owned()),
    };
    // The one who records it decides it themselves, with evidence: not the one the edge names.
    let (mine, sure) = ledger::decide(&p, &pol, "req", "I-0001", decide("member:me", mail(), None), "person:t").unwrap();
    assert_eq!(sure, "confirmed");
    t.tick();
    assert_eq!(t.matter("m1")["state"], "wait");
    // The department's head decided, as the person says: stated only, so the matter waits.
    let (theirs, sure) = ledger::decide(&p, &pol, "req", "I-0001", decide("member:sales/tanaka", vec![], Some(&mine)), "person:t").unwrap();
    assert_eq!(sure, "stated");
    t.tick();
    assert_eq!(t.matter("m1")["state"], "wait");
    // Confirmed with their mail: now it moves, by that decision.
    ledger::confirm(&p, &pol, "req", "I-0001", None, "2026-12-02", None, mail(), "person:t").unwrap();
    t.tick();
    let m = t.matter("m1");
    assert_eq!(m["state"], "go");
    assert!(m.to_string().contains(&format!("decision:req/{theirs}")), "{m}");
}

#[test]
fn a_decision_edge_may_ask_for_evidence_cpt_read_itself() {
    use cpt::ledger::{self, Actor, Decide, Policy};
    let t = T::new();
    let text = APPROVAL.replace("decision = \"req/I-0001\"", "decision = \"req/I-0001\", by = \"member:sales/*\", evidence_from = \"mail\"");
    fs::write(t.config.join("processes/approval.toml"), &text).unwrap();
    t.accept_files();
    fs::write(
        t.root.join("b/.label.toml"),
        format!(
            "compartment = \"company-b\"\n[intake.issues]\nkind = \"drop\"\n[process.approval]\nfile = \"approval.toml\"\nsha256 = \"{}\"\n",
            cpt::audit::sha256_hex(text.as_bytes())
        ),
    )
    .unwrap();
    fs::write(t.root.join("b/inbox/issues/a.md"), "approve?").unwrap();
    fs::create_dir_all(t.root.join("b/inbox/mail")).unwrap();
    fs::write(t.root.join("b/inbox/mail/ok.json"), "{\"from\":\"tanaka\",\"text\":\"approved\"}").unwrap();
    let p = work::Place { compartment: cpt::CompartmentId::new("company-b").unwrap(), dir: t.root.join("b"), root: t.root.clone() };
    let pol = Policy::default();
    let mail = ledger::evidence(&p, &pol, "inbox/mail/ok.json=mail").unwrap();
    ledger::raise(&p, "req", "go ahead?", None, None, "person:t", Default::default()).unwrap();
    t.tick();
    let d = Decide {
        value: serde_json::json!("yes"),
        options: None,
        decided_by: Actor::parse("member:sales/tanaka", None).unwrap(),
        decided_at: "2026-12-01".into(),
        via: None,
        evidence: vec![mail.clone()],
        supersedes: None,
        change: None,
        reason: None,
    };
    // Confirmed, by the one named, but its evidence is a file someone put in the folder.
    let (_, sure) = ledger::decide(&p, &pol, "req", "I-0001", d, "person:t").unwrap();
    assert_eq!(sure, "confirmed");
    t.tick();
    assert_eq!(t.matter("m1")["state"], "wait");
    // cpt read those bytes itself, but through another source: still not the mail.
    let poll = |source: &str| {
        serde_json::json!({ "tool": "cpt intake", "access": "intake", "event": "poll", "compartment": "company-b", "source": source, "kind": "pull",
                            "allowed": true, "landed": [{ "path": mail.path, "sha256": mail.sha256, "works": [] }] })
    };
    cpt::audit::append(&t.root, &poll("chat")).unwrap();
    t.tick();
    assert_eq!(t.matter("m1")["state"], "wait");
    // Read through the mail source: the edge is passed.
    cpt::audit::append(&t.root, &poll("mail")).unwrap();
    t.tick();
    assert_eq!(t.matter("m1")["state"], "go");
}

#[cfg(target_os = "macos")]
#[test]
fn a_candidate_is_replayed_over_recorded_moves_and_a_shadow_audits_where_it_differs_once() {
    let t = T::new();
    t.issue("3");
    t.tick();
    t.accept("m1");
    t.answer("failure");
    t.tick(); // implement -> wait_ci
    t.tick(); // failure: back to implement
              // The same declaration replays the same.
    let live = t.config.join("processes/fix-issue.toml");
    let (ok, v, all) = t.cpt(&["process", "replay", live.to_str().unwrap(), "--compartment", "company-b"], None);
    assert!(ok && v["same"] == true, "{all} {}", t.matter("m1"));
    // A candidate that drops a matter on failure instead.
    let cand = PROCESS.replace("version = 1", "version = 2").replace(
        "to = \"implement\"\ncause = { fact = \"gh.checks\", is = { status = \"failure\" } }",
        "to = \"dropped\"\ncause = { fact = \"gh.checks\", is = { status = \"failure\" } }",
    );
    assert_ne!(cand, PROCESS);
    let file = t.config.join("processes/fix-issue-v2.toml");
    fs::write(&file, &cand).unwrap();
    t.accept_files();
    let (ok, v, all) = t.cpt(&["process", "replay", file.to_str().unwrap(), "--compartment", "company-b"], None);
    assert!(!ok && v["same"] == false, "{all}");
    let m = &v["matters"][0];
    assert_eq!((m["diverges_at"].as_u64(), m["steps"][1]["candidate"].as_str()), (Some(2), Some("dropped")), "{m}");
    // Pinned as the shadow: each tick replays it; a divergence is audited once.
    let sha = cpt::audit::sha256_hex(cand.as_bytes());
    let label = fs::read_to_string(t.root.join("b/.label.toml")).unwrap();
    fs::write(t.root.join("b/.label.toml"), format!("{}shadow = {{ file = \"fix-issue-v2.toml\", sha256 = \"{sha}\" }}\n", label.trim_end().to_owned() + "\n"))
        .unwrap();
    let v = t.tick();
    let s = &v["items"][0]["shadow"];
    assert_eq!((s["agree"].as_u64(), s["new_divergences"].as_array().map(Vec::len)), (Some(0), Some(1)), "{v}");
    let v = t.tick();
    assert_eq!(v["items"][0]["shadow"]["new_divergences"].as_array().map(Vec::len), Some(0), "{v}");
    let audited = cpt::audit::read(&t.root, None, None).unwrap().into_iter().filter(|l| l["access"] == "process-shadow").count();
    assert_eq!(audited, 1);
    // The live declaration still runs the matter: it is back at work, not dropped.
    assert_eq!(t.matter("m1")["state"], "implement");
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const PUSHED: &str = r#"schema = "cpt.process/1"
name = "wait-ci"
version = 1
start = "wait"
final = ["done"]
open_on = { inbox = "issues" }

[state.wait]

[fact."ci.status"]
from = "source:ci"

[[edge]]
from = "wait"
to = "done"
cause = { fact = "ci.status", is = { status = "success" } }
"#;

#[cfg(target_os = "macos")]
#[test]
fn an_event_pushed_into_a_sources_intake_is_read_at_once_and_its_facts_are_received() {
    let t = T::new();
    fs::write(t.config.join("processes/wait-ci.toml"), PUSHED).unwrap();
    t.accept_files();
    let script = t.base.join("bin/ci-events");
    tree::program(
        &script,
        "#!/bin/sh\nf=$(/usr/bin/grep -o '\"/[^\"]*/inbox/ci/[^\"]*\"' \"$1\" | /usr/bin/tail -1 | /usr/bin/tr -d '\"')\n\
         if [ -n \"$f\" ]; then /bin/cat \"$f\"; else echo '{\"facts\":[]}'; fi\n",
    );
    let sha = cpt::runtime::sha256_file(&script).unwrap();
    fs::write(
        t.config.join("sources.toml"),
        format!("[source.ci]\ncommand = [\"{}\"]\nsha256 = \"{sha}\"\nevery = \"1h\"\nevents = \"ci\"\n", script.display()),
    )
    .unwrap();
    t.accept_files();
    fs::create_dir_all(t.root.join("b/inbox/ci")).unwrap();
    fs::write(
        t.root.join("b/.label.toml"),
        format!(
            "compartment = \"company-b\"\n[intake.issues]\nkind = \"drop\"\n[intake.ci]\nkind = \"drop\"\n[process.wait-ci]\nfile = \"wait-ci.toml\"\nsha256 = \"{}\"\n",
            cpt::audit::sha256_hex(PUSHED.as_bytes())
        ),
    )
    .unwrap();
    t.issue("5");
    t.tick();
    t.tick();
    assert_eq!(t.matter("m1")["state"], "wait");
    // An event arrives: asked at once, though `every` is an hour.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fs::write(t.root.join("b/inbox/ci/run-1.json"), "{\"facts\":[{\"name\":\"ci.status\",\"value\":{\"status\":\"success\"}}]}").unwrap();
    t.tick();
    let m = t.matter("m1");
    assert_eq!(m["state"], "done", "{m}");
    assert_eq!(m["facts"][0]["level"], "received");
}

#[test]
fn a_broken_label_is_reported_instead_of_disappearing_from_matter_and_process_views() {
    let t = T::new();
    fs::write(
        t.root.join("b/.label.toml"),
        "compartment = \"company-b\"
allow = [\"claude\"]
[role.implementer]
connections = [\"dev\"]
",
    )
    .unwrap();
    let (ok, v, _) = t.cpt(&["matter", "tick"], None);
    assert!(!ok, "a broken label is a failure, not an empty successful tick");
    let items = v["items"].as_array().unwrap();
    assert!(items.iter().any(|x| x["compartment"] == "b" && x["label_error"].as_str().is_some_and(|e| e.contains("not in allow"))), "{v}");
    let (ok, v, _) = t.cpt(&["process", "list"], None);
    assert!(ok, "process list still prints the compartments that parse");
    let items = v["items"].as_array().unwrap();
    assert!(items.iter().any(|x| x["compartment"] == "b" && x["label_error"].as_str().is_some()), "{v}");
}

/// `exclusive` with `slots`: at most that many matters in the key's states at once, a
/// matter whose start state is full waits to open, and every matter knows its own id
/// (`{matter.id}`), for a per-matter checkout.
#[test]
fn slots_let_a_few_matters_in_at_once_and_the_rest_wait_to_open() {
    let t = T::new();
    let p = PROCESS
        .replace("[state.implement]\nwork = \"fix\"", "[state.implement]\nwork = \"fix\"\nexclusive = \"tree\"\nslots = 2")
        .replace("[fact.\"gh.checks\"]", "[state.wait_ci]\nexclusive = \"tree\"\nslots = 2\n\n[fact.\"gh.checks\"]");
    fs::write(t.config.join("processes/fix-issue.toml"), &p).unwrap();
    t.accept_files();
    t.label(&cpt::audit::sha256_hex(p.as_bytes()));
    for n in ["1", "2", "3"] {
        t.issue(n);
    }
    t.tick();
    let (_, list, _) = t.cpt(&["matter", "list"], None);
    assert_eq!(list["items"].as_array().unwrap().len(), 2, "the third waits: {list}");
    assert_eq!(t.matter("m1")["vars"]["id"], "m1");
    // Moving inside the key keeps the slot (implement -> wait_ci): no new matter.
    t.accept("m1");
    t.tick();
    assert_eq!(t.matter("m1")["state"], "wait_ci");
    let (_, list, _) = t.cpt(&["matter", "list"], None);
    assert_eq!(list["items"].as_array().unwrap().len(), 2, "{list}");
    // One leaves: the waiting item opens.
    let (ok, _, all) = t.cpt(&["matter", "abandon", "company-b/m1", "--reason", "done elsewhere"], None);
    assert!(ok, "{all}");
    t.tick();
    let (_, list, _) = t.cpt(&["matter", "list"], None);
    assert_eq!(list["items"].as_array().unwrap().len(), 3, "{list}");
    // A key's states say the same slots; slots needs a key.
    for bad in [p.replacen("slots = 2", "slots = 3", 1), p.replacen("exclusive = \"tree\"\nslots = 2", "slots = 2", 1), p.replace("slots = 2", "slots = 0")] {
        fs::write(t.config.join("processes/fix-issue.toml"), &bad).unwrap();
        t.accept_files();
        let (ok, _, all) = t.cpt(&["process", "check", &t.config.join("processes/fix-issue.toml").to_string_lossy()], None);
        assert!(!ok && all.contains("slots"), "{all}");
    }
}

/// A matter under way whose cause to re-enter a full key is recorded goes before a new item:
/// the item does not take the place the matter waits for, and the list says it waits for a
/// free place (in which state, taken by whom).
#[cfg(target_os = "macos")]
#[test]
fn a_matter_that_comes_back_goes_before_a_new_item_and_is_shown_waiting_for_a_place() {
    let t = T::new();
    let p = PROCESS.replace("[state.implement]\nwork = \"fix\"", "[state.implement]\nwork = \"fix\"\nexclusive = \"tree\"");
    fs::write(t.config.join("processes/fix-issue.toml"), &p).unwrap();
    t.accept_files();
    t.label(&cpt::audit::sha256_hex(p.as_bytes()));
    t.issue("1");
    t.tick();
    t.accept("m1");
    t.answer("failure");
    t.tick(); // m1: implement -> wait_ci, the place is free
    t.issue("2");
    t.tick(); // m2 opens into implement; m1's CI fails: it waits for m2's place
    assert_eq!((t.matter("m1")["state"].as_str(), t.matter("m2")["state"].as_str()), (Some("wait_ci"), Some("implement")));
    let (_, list, _) = t.cpt(&["matter", "list"], None);
    let m1 = list["items"].as_array().unwrap().iter().find(|m| m["matter"] == "company-b/m1").unwrap().clone();
    assert_eq!(m1["waits_for"], "a free place in state implement (key tree, 1 at once): taken by company-b/m2; waiting longer: none", "{list}");
    assert_eq!(t.matter("m1")["waits_for_place"]["taken_by"], serde_json::json!(["company-b/m2"]));
    // m2 leaves the key while a new item comes in: m1 takes the place, the item waits.
    t.accept("m2");
    t.issue("3");
    t.tick();
    t.tick();
    let (_, list, _) = t.cpt(&["matter", "list"], None);
    assert_eq!(list["items"].as_array().unwrap().len(), 2, "issue 3 is not opened: {list}");
    assert_eq!(t.matter("m1")["state"], "implement");
    assert!(t.matter("m1")["waits_for_place"].is_null());
    assert_eq!(t.matter("m2")["state"], "wait_ci");
}

/// An agent for a matter's work: writes the files its task names; before it writes, it may
/// have the matter abandoned (what a person does while the agent runs).
struct Writer<'a> {
    t: &'a T,
    abandon: Option<&'a str>,
    asked: std::sync::Mutex<Vec<String>>,
}

impl cpt::handoff::Agent for Writer<'_> {
    fn ask(&self, _dir: &std::path::Path, _role: &str, _resume: Option<&str>, task: &str, ext: &str) -> work::Handed {
        self.asked.lock().unwrap().push(ext.to_owned());
        if let Some(m) = self.abandon {
            let (ok, _, all) = self.t.cpt(&["matter", "abandon", m, "--reason", "while its agent runs"], None);
            assert!(ok, "{all}");
        }
        for line in task.lines().filter(|l| l.contains("the file ")) {
            let p = line.split("the file ").nth(1).unwrap().trim_end_matches(" is written");
            fs::create_dir_all(std::path::Path::new(p).parent().unwrap()).unwrap();
            fs::write(p, "a fix").unwrap();
        }
        work::Handed { llm: "claude".into(), conversation: Some("conv-1".into()), run: Some("r1".into()), ..Default::default() }
    }
}

/// A matter that ended (abandoned, or moved to a final state) while its work was open: the
/// work is not handed to an agent on its own and is not shown as due, and the list says
/// why. Ending the matter touches nothing of the work: what was written stays, nothing is
/// accepted. An agent already running ends its turn; what it wrote is delivered for a
/// person, and no reviewing agent or rule is asked about it.
#[test]
fn a_work_of_a_matter_that_ended_goes_to_no_agent_on_its_own_and_the_list_says_why() {
    use cpt::handoff::{self, Pick};
    tree::no_own_config("matter");
    let t = T::new();
    let sha = cpt::audit::sha256_hex(PROCESS.as_bytes());
    fs::write(
        t.root.join("b/.label.toml"),
        format!(
            "compartment = \"company-b\"\nallow = [\"claude\"]\n\
             [role.writer]\nllms = [\"claude\"]\nconnections = []\nwrite = [\"work/fix\"]\nshell = false\n\
             [role.checker]\nllms = [\"claude\"]\nconnections = []\nwrite = []\nshell = false\n\
             [intake.issues]\nkind = \"drop\"\n\
             [recipe.fix]\ngoal = \"fix {{path}} ({{matter}}) {{why}}\"\nartifact = [\"work/fix/{{sid}}.md\"]\nrun = \"writer\"\nreview = \"checker\"\nrounds = 2\n\
             [process.fix-issue]\nfile = \"fix-issue.toml\"\nsha256 = \"{sha}\"\n"
        ),
    )
    .unwrap();
    for n in ["1", "2", "3"] {
        t.issue(n);
    }
    t.tick();
    let p = work::Place { compartment: cpt::CompartmentId::new("company-b").unwrap(), dir: t.root.join("b"), root: t.root.clone() };
    let shown = |id: &str| serde_json::to_value(work::show(&p, id).unwrap()).unwrap();
    assert!(["w1", "w2", "w3"].iter().all(|w| shown(w)["due"] == true), "each matter's work waits for its agent");
    // m1 is abandoned (a program may); m2 ends along a person's edge (here a move rule's).
    let (ok, _, all) = t.cpt(&["matter", "abandon", "company-b/m1", "--reason", "not ours"], None);
    assert!(ok, "{all}");
    fs::write(
        t.config.join("autonomy.toml"),
        "owner = \"P\"\n[[rule]]\ndecision = \"move\"\ncompartment = \"company-b\"\nwhat = [\"dropped\"]\nmode = \"live\"\n",
    )
    .unwrap();
    let (ok, _, all) = t.cpt(&["matter", "move", "company-b/m2", "--to", "dropped"], None);
    assert!(ok, "{all}");
    assert_eq!((t.matter("m1")["status"].as_str(), t.matter("m2")["status"].as_str()), (Some("abandoned"), Some("done")));
    // Only the work of the matter still under way goes to its agent.
    let a = Writer { t: &t, abandon: None, asked: Default::default() };
    let ran = handoff::run(&t.root, &t.state, None, Pick::Due(3), &a, "person:test").unwrap();
    let handed: Vec<&str> = ran.iter().map(|r| r.work.as_str()).collect();
    assert_eq!(handed, ["w3"], "works of ended matters are not handed on: {:?}", a.asked.lock().unwrap());
    // Their works are as they were (open, nothing accepted or deleted), not due, with why.
    let (w1, w2) = (shown("w1"), shown("w2"));
    assert_eq!((w1["status"].as_str(), w1["due"].as_bool(), w1["handoffs"].as_u64()), (Some("open"), Some(false), Some(0)), "{w1}");
    assert_eq!(w1["matter_ended"], "its matter m1 was abandoned");
    assert_eq!((w2["due"].as_bool(), w2["matter_ended"].as_str()), (Some(false), Some("its matter m2 ended in state dropped")), "{w2}");
    let (ok, v, all) = t.cpt(&["work", "list"], None);
    assert!(ok, "{all}");
    let items = v["items"].as_array().or(v.as_array()).cloned().unwrap_or_else(|| v["data"].as_array().unwrap().clone());
    let by = |id: &str| items.iter().find(|i| i["id"] == id).unwrap().clone();
    assert_eq!((by("company-b:w1")["stands"].as_str(), by("company-b:w1")["why"].as_str()), (Some("open"), Some("its matter m1 was abandoned")), "{all}");
    assert_eq!((by("company-b:w1")["next"].as_str(), by("company-b:w3")["why"].as_str()), (Some(""), None), "{all}");
    let (_, due, _) = t.cpt(&["work", "list", "--status", "due"], None);
    assert!(!due.to_string().contains("company-b:w1") && !due.to_string().contains("company-b:w2"), "{due}");
    let st = handoff::stats(&t.root, None, None).unwrap();
    assert_eq!((st[0]["due"].as_u64(), st[0]["stuck"].as_array().map(Vec::len)), (Some(0), Some(0)), "{st:?}");
    // The matter list no longer says an ended matter waits for its work.
    let (_, list, _) = t.cpt(&["matter", "list"], None);
    let m1 = list["items"].as_array().unwrap().iter().find(|m| m["matter"] == "company-b/m1").unwrap().clone();
    assert_eq!(m1["waits_for"], "", "{m1}");
    // A matter abandoned while its work's agent runs: the turn ends as any; what it wrote
    // stays and is delivered for a person, and neither the recipe's reviewer nor a rule is
    // asked. Nothing is handed on again.
    t.issue("4");
    t.tick();
    let a = Writer { t: &t, abandon: Some("company-b/m4"), asked: Default::default() };
    let ran = handoff::run(&t.root, &t.state, None, Pick::Due(3), &a, "person:test").unwrap();
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert_eq!((ran[0].work.as_str(), ran[0].outcome, ran[0].status), ("w4", "delivered", work::Status::Delivered));
    assert_eq!(a.asked.lock().unwrap().as_slice(), ["work:company-b/w4"], "no reviewing agent for a matter that ended");
    assert!(ran[0].advice.is_none() && ran[0].decided.as_ref().is_some_and(|d| d["as"] == "person"), "{:?}", ran[0].decided);
    let w4 = shown("w4");
    assert_eq!((w4["status"].as_str(), w4["matter_ended"].as_str()), (Some("delivered"), Some("its matter m4 was abandoned")), "{w4}");
    assert!(t.root.join("b/work/fix").read_dir().unwrap().count() >= 2, "what the agents wrote stays");
    assert!(!t.root.join("b/out").exists() || t.root.join("b/out").read_dir().unwrap().count() == 0, "nothing was accepted");
    assert!(handoff::run(&t.root, &t.state, None, Pick::Due(3), &a, "person:test").unwrap().is_empty());
    // Sent back by the person, it still waits for nobody.
    work::verdict(&p, "w4", Verdict::Rework, "not needed after all", "person:test").unwrap();
    assert_eq!(shown("w4")["due"], false);
    assert!(handoff::run(&t.root, &t.state, None, Pick::Due(3), &a, "person:test").unwrap().is_empty());
}

/// An orchestrator that plans notes, then the fix; its first member abandons the matter (once)
/// while it writes.
struct Team<'a> {
    t: &'a T,
    abandon: std::sync::Mutex<Option<&'static str>>,
    asked: std::sync::Mutex<Vec<String>>,
}

impl cpt::handoff::Agent for Team<'_> {
    fn ask(&self, dir: &std::path::Path, role: &str, _resume: Option<&str>, task: &str, _ext: &str) -> work::Handed {
        let turn = {
            let mut asked = self.asked.lock().unwrap();
            asked.push(role.to_owned());
            asked.len()
        };
        let mut h = work::Handed { llm: "claude".into(), conversation: Some(format!("conv-{role}")), run: Some(format!("run-{role}")), ..Default::default() };
        if role == "planner" {
            let fix = task.lines().find(|l| l.starts_with("  work/fix/")).unwrap().trim();
            h.answer = serde_json::json!({ "steps": [
                { "id": "notes", "role": "researcher", "task": "Collect the facts", "writes": ["work/notes/n.md"] },
                { "id": "fix", "role": "writer", "task": "Write the fix", "writes": [fix], "after": ["notes"] }
            ] })
            .to_string();
            return h;
        }
        if let Some(m) = self.abandon.lock().unwrap().take() {
            let (ok, _, all) = self.t.cpt(&["matter", "abandon", m, "--reason", "while its team works"], None);
            assert!(ok, "{all}");
        }
        for f in task.lines().find_map(|l| l.strip_prefix("Write: ")).unwrap().split(", ") {
            fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            // Each turn writes something new: a step that leaves its file as it was failed.
            fs::write(dir.join(f), format!("by {role} in turn {turn}")).unwrap();
        }
        h
    }
}

/// A matter that ends during an orchestrated round: the step that runs is not cut off and
/// what it wrote stays, but the steps after it do not start and nobody plans again. A person
/// who names the work after the end hands it on all the same.
#[test]
fn a_matter_that_ends_during_an_orchestrated_round_starts_none_of_its_remaining_steps() {
    use cpt::handoff::{self, Pick};
    tree::no_own_config("matter");
    let t = T::new();
    let sha = cpt::audit::sha256_hex(PROCESS.as_bytes());
    let role = |name: &str, write: &str| format!("[role.{name}]\nllms = [\"claude\"]\nconnections = []\nwrite = [{write}]\nshell = false\n");
    fs::write(
        t.root.join("b/.label.toml"),
        format!(
            "compartment = \"company-b\"\nallow = [\"claude\"]\n{}{}{}\
             [intake.issues]\nkind = \"drop\"\n\
             [recipe.fix]\ngoal = \"fix {{path}} ({{matter}}) {{why}}\"\nartifact = [\"work/fix/{{sid}}.md\"]\n\
             orchestrate = \"planner\"\nteam = [\"researcher\", \"writer\"]\nrounds = 2\n\
             [process.fix-issue]\nfile = \"fix-issue.toml\"\nsha256 = \"{sha}\"\n",
            role("planner", ""),
            role("researcher", "\"work/notes\""),
            role("writer", "\"work/fix\"")
        ),
    )
    .unwrap();
    t.issue("1");
    t.tick();
    let a = Team { t: &t, abandon: std::sync::Mutex::new(Some("company-b/m1")), asked: Default::default() };
    let ran = handoff::run(&t.root, &t.state, None, Pick::Due(3), &a, "person:test").unwrap();
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert_eq!(a.asked.lock().unwrap().as_slice(), ["planner", "researcher"], "the writer's step was not started");
    assert_eq!((ran[0].outcome, ran[0].status), ("no_evidence", work::Status::Open), "{ran:?}");
    let p = work::Place { compartment: cpt::CompartmentId::new("company-b").unwrap(), dir: t.root.join("b"), root: t.root.clone() };
    let w = work::show(&p, "w1").unwrap();
    assert_eq!((w.due, w.matter_ended.as_deref()), (false, Some("its matter m1 was abandoned")));
    assert_eq!(fs::read_to_string(t.root.join("b/work/notes/n.md")).unwrap(), "by researcher in turn 2", "what the step wrote stays");
    assert!(handoff::run(&t.root, &t.state, None, Pick::Due(3), &a, "person:test").unwrap().is_empty());
    // A person names it after the end: the round goes on as they asked.
    let c = cpt::CompartmentId::new("company-b").unwrap();
    let ran = handoff::run(&t.root, &t.state, Some(&c), Pick::These(&["w1".into()], None), &a, "person:test").unwrap();
    assert_eq!((ran[0].outcome, ran[0].status), ("delivered", work::Status::Delivered), "{ran:?}");
    assert_eq!(a.asked.lock().unwrap().last().map(String::as_str), Some("writer"));
}

/// A hold on a matter (as cpt places one itself) or on its process stops the automatic
/// handoff of that matter's work, also when it is placed while the poll that chose the work
/// runs another's agent. The work stays open and due, and goes on when the hold is lifted.
#[test]
fn a_held_matters_work_is_not_handed_on_until_the_hold_is_lifted() {
    use cpt::handoff::{self, Agent, Pick};
    tree::no_own_config("matter");
    let t = T::new();
    let sha = cpt::audit::sha256_hex(PROCESS.as_bytes());
    fs::write(
        t.root.join("b/.label.toml"),
        format!(
            "compartment = \"company-b\"\nallow = [\"claude\"]\n\
             [role.writer]\nllms = [\"claude\"]\nconnections = []\nwrite = [\"work/fix\"]\nshell = false\n\
             [intake.issues]\nkind = \"drop\"\n\
             [recipe.fix]\ngoal = \"fix {{path}} ({{matter}}) {{why}}\"\nartifact = [\"work/fix/{{sid}}.md\"]\nrun = \"writer\"\nrounds = 2\n\
             [process.fix-issue]\nfile = \"fix-issue.toml\"\nsha256 = \"{sha}\"\n"
        ),
    )
    .unwrap();
    t.issue("1");
    t.issue("2");
    t.tick();
    let p = work::Place { compartment: cpt::CompartmentId::new("company-b").unwrap(), dir: t.root.join("b"), root: t.root.clone() };
    /// While the first work's agent runs, the other work's matter is held.
    struct Holding<'a>(Writer<'a>);
    impl Agent for Holding<'_> {
        fn ask(&self, dir: &std::path::Path, role: &str, resume: Option<&str>, task: &str, ext: &str) -> work::Handed {
            if self.0.asked.lock().unwrap().is_empty() {
                cpt::autonomy::hold(&self.0.t.root, &self.0.t.state, "matter:company-b/m2", "its state's write (do) ended in error", "matter").unwrap();
            }
            self.0.ask(dir, role, resume, task, ext)
        }
    }
    let a = Holding(Writer { t: &t, abandon: None, asked: Default::default() });
    let run = |a: &dyn Agent| handoff::run(&t.root, &t.state, None, Pick::Due(3), a, "person:test").unwrap();
    let handed = |ran: &[handoff::Ran]| ran.iter().map(|r| r.work.clone()).collect::<Vec<_>>();
    assert_eq!(handed(&run(&a)), ["w1"], "m2 was held while w1's agent ran: {:?}", a.0.asked.lock().unwrap());
    let w2 = work::show(&p, "w2").unwrap();
    assert!(w2.due && w2.status == work::Status::Open && w2.handoffs == 0, "as it was: {w2:?}");
    // Listing suggests the real command and leaves the hold and work alone.
    let (ok, list, all) = t.cpt(&["matter", "list"], None);
    assert!(ok, "{all}");
    let held = list["items"].as_array().unwrap().iter().find(|m| m["matter"] == "company-b/m2").unwrap();
    assert_eq!(held["held"], "matter:company-b/m2");
    assert_eq!(held["waits_for"], "held (matter:company-b/m2): cpt unhold matter:company-b/m2");
    // Held when the next poll chooses, too.
    assert!(run(&a).is_empty());
    cpt::autonomy::unhold(&t.root, &t.state, "matter:company-b/m2", "person:test").unwrap();
    assert_eq!(handed(&run(&a)), ["w2"]);
    // The process's hold covers the works of its matters.
    t.issue("3");
    t.tick();
    cpt::autonomy::hold(&t.root, &t.state, "process:company-b/fix-issue", "checking the process", "person:test").unwrap();
    assert!(run(&a).is_empty());
    assert!(work::show(&p, "w3").unwrap().due);
    cpt::autonomy::unhold(&t.root, &t.state, "process:company-b/fix-issue", "person:test").unwrap();
    assert_eq!(handed(&run(&a)), ["w3"]);
}

/// A person's edge may be a `move` rule's for a program: only to the states its `what`
/// names, and in the rule's name.
#[test]
fn a_move_rule_takes_a_persons_edge_only_to_the_states_it_names() {
    let t = T::new();
    t.issue("4");
    t.tick();
    let policy = |what: &str| {
        fs::write(
            t.config.join("autonomy.toml"),
            format!("owner = \"P\"\n[[rule]]\ndecision = \"move\"\ncompartment = \"company-b\"\nwhat = [{what}]\nmode = \"live\"\n"),
        )
        .unwrap()
    };
    policy("\"done\"");
    let (ok, _, all) = t.cpt(&["matter", "move", "company-b/m1", "--to", "dropped"], None);
    assert!(!ok && all.contains("no rule delegates it"), "{all}");
    policy("\"dropped\"");
    let (ok, v, all) = t.cpt(&["matter", "move", "company-b/m1", "--to", "dropped"], None);
    assert!(ok, "{all}");
    assert!(v["by"].as_str().unwrap().starts_with("policy:r-"), "{v}");
    assert_eq!(t.matter("m1")["state"], "dropped");
    // A session never does it, whatever the rules.
    t.issue("5");
    t.tick();
    let (ok, _, all) = t.cpt(&["matter", "move", "company-b/m2", "--to", "dropped"], Some("company-b"));
    assert!(!ok, "{all}");
}

const CHECKED: &str = r#"schema = "cpt.process/1"
name = "checked-fix"
version = 1
start = "implement"
final = ["done", "dropped"]
open_on = { inbox = "issues" }

[state.implement]
work = "fix"
actions = [{ tool = "dev:test", args = { matter = "{matter.id}" } }, { tool = "dev:checks", args = { matter = "{matter.id}" } }]

[[edge]]
from = "implement"
to = "done"
cause = { work = "accepted" }

[[edge]]
from = "*"
to = "dropped"
cause = { person = true }
"#;

/// Writes a new fix each turn, reviews with OK, and stands in for the connector: each of cpt's
/// own runs answers the next of `answers` (a status and the tree it was of).
struct Checked {
    turns: std::sync::Mutex<usize>,
    answers: std::sync::Mutex<Vec<(&'static str, &'static str)>>,
    acts: std::sync::Mutex<Vec<(String, Value)>>,
    reviews: std::sync::Mutex<Vec<String>>,
}

impl cpt::handoff::Agent for Checked {
    fn ask(&self, _dir: &std::path::Path, role: &str, _resume: Option<&str>, task: &str, _ext: &str) -> work::Handed {
        if role == "checker" {
            self.reviews.lock().unwrap().push(task.to_owned());
            return work::Handed { llm: "claude".into(), answer: tree::verdict_line(task, "OK"), run: Some("r-review".into()), ..Default::default() };
        }
        let n = {
            let mut t = self.turns.lock().unwrap();
            *t += 1;
            *t
        };
        for line in task.lines().filter(|l| l.contains("the file ")) {
            let p = line.split("the file ").nth(1).unwrap().trim_end_matches(" is written");
            fs::create_dir_all(std::path::Path::new(p).parent().unwrap()).unwrap();
            fs::write(p, format!("fix {n}")).unwrap();
        }
        work::Handed { llm: "claude".into(), conversation: Some("conv-1".into()), run: Some(format!("r{n}")), ..Default::default() }
    }

    fn act(
        &self,
        _root: &std::path::Path,
        _state: &std::path::Path,
        _c: &cpt::intake::Compartment,
        matter: &str,
        tool: &str,
        args: &Value,
    ) -> Result<Value, String> {
        assert_eq!(matter, "m1");
        let mut acts = self.acts.lock().unwrap();
        acts.push((tool.to_owned(), args.clone()));
        let (status, tree) = self.answers.lock().unwrap().remove(0);
        // "": the run names no tree.
        let values = serde_json::json!({ "status": status, "summary": format!("{tool}: {status}"), "tree": (!tree.is_empty()).then_some(tree), "report": "/failures/m1.md" });
        Ok(
            serde_json::json!({ "act": format!("company-b/a-{}", acts.len()), "done": true, "outcome": "ok", "answer": { "result": { "structuredContent": values } } }),
        )
    }
}

/// A recipe's `before_review`: cpt runs the state's tests and checks on each delivery before
/// its reviewer is asked. A failure sends the work back with what was said and no reviewer; a
/// pass is given to the reviewer as cpt's record, with what happens after its OK; runs of two
/// different trees, or of which only some name their tree, are no tested delivery, so nobody
/// reviews it. Rounds spent on cpt's own send-backs are told as such. The label refuses the
/// field without a reviewer, and a tool that is not `<connection>:<tool>`.
#[test]
fn the_reviewer_is_asked_only_after_cpts_own_runs_passed_and_is_given_them() {
    use cpt::handoff::{self, Pick};
    tree::no_own_config("matter");
    let t = T::new();
    // The tick reads the test's config folder; the handoff in this process reads the one
    // no_own_config names: the declaration is in both.
    let own = PathBuf::from(std::env::var("CPT_CONFIG_DIR").unwrap());
    for d in [&t.config, &own] {
        tree::write(d, "processes/checked-fix.toml", CHECKED);
    }
    let role = |name: &str, write: &str| format!("[role.{name}]\nllms = [\"claude\"]\nconnections = []\nwrite = [{write}]\nshell = false\n");
    let label = format!(
        "compartment = \"company-b\"\nallow = [\"claude\"]\n{}{}\
         [intake.issues]\nkind = \"drop\"\n\
         [recipe.fix]\ngoal = \"fix {{path}} ({{matter}})\"\nartifact = [\"work/fix/{{sid}}.md\"]\nrun = \"writer\"\nreview = \"checker\"\nrounds = 4\n\
         before_review = [\"dev:test\", \"dev:checks\"]\nafter_review = \"cpt runs the whole suite on the newest base, then opens a pull request\"\n\
         [process.checked-fix]\nfile = \"checked-fix.toml\"\nsha256 = \"{}\"\n",
        role("writer", "\"work/fix\""),
        role("checker", ""),
        cpt::audit::sha256_hex(CHECKED.as_bytes())
    );
    let bad = |from: &str, to: &str| cpt::label::Label::parse(&label.replace(from, to)).unwrap_err();
    assert!(bad("review = \"checker\"\n", "").contains("need review"));
    assert!(bad("\"dev:checks\"", "\"checks\"").contains("<connection>:<tool>"));
    fs::write(t.root.join("b/.label.toml"), &label).unwrap();
    t.issue("1");
    t.tick();
    let p = work::Place { compartment: cpt::CompartmentId::new("company-b").unwrap(), dir: t.root.join("b"), root: t.root.clone() };
    let a = Checked { turns: Default::default(), answers: Default::default(), acts: Default::default(), reviews: Default::default() };
    let run = |answers: Vec<(&'static str, &'static str)>| {
        *a.answers.lock().unwrap() = answers;
        let ran = handoff::run(&t.root, &t.state, None, Pick::Due(3), &a, "person:test").unwrap();
        assert_eq!(ran.len(), 1, "{ran:?}");
        ran.into_iter().next().unwrap()
    };

    // The tests fail: back to the agent with what they said, the checks not run, no reviewer.
    let r = run(vec![("failure", "t1")]);
    assert_eq!((r.status, r.decided.as_ref().unwrap()["as"].as_str()), (work::Status::Open, Some("cpt")), "{r:?}");
    assert_eq!(a.acts.lock().unwrap().as_slice(), [("dev:test".to_owned(), serde_json::json!({ "matter": "m1" }))]);
    assert!(a.reviews.lock().unwrap().is_empty());
    let w = work::show(&p, "w1").unwrap();
    let note = w.rework_note.clone().unwrap_or_default();
    assert!(w.due && note.contains("dev:test: failure") && note.contains("/failures/m1.md"), "{w:?}");

    // Both pass on one tree: the reviewer is told what ran, as cpt's record, and what comes next.
    let r = run(vec![("success", "t2"), ("success", "t2")]);
    assert_eq!(r.status, work::Status::Delivered, "{r:?}");
    assert_eq!(a.acts.lock().unwrap().len(), 3);
    let task = a.reviews.lock().unwrap().last().cloned().expect("the reviewer was asked");
    assert!(task.contains("cpt itself ran") && task.contains("dev:test {\"matter\":\"m1\"}: success (act company-b/a-2, tree t2)"), "{task}");
    assert!(task.contains("dev:checks") && task.contains("its author's claim"), "{task}");
    assert!(task.contains("After an OK: cpt runs the whole suite on the newest base, then opens a pull request"), "{task}");

    // Runs of two trees: no reviewer, and the review is one that failed.
    work::verdict(&p, "w1", Verdict::Rework, "once more", "person:test").unwrap();
    let r = run(vec![("success", "t3"), ("success", "t4")]);
    assert_eq!((r.status, r.outcome), (work::Status::Delivered, "delivered"), "{r:?}");
    assert_eq!(a.reviews.lock().unwrap().len(), 1, "nobody reviews it");
    let w = work::show(&p, "w1").unwrap();
    assert!(w.advice.as_ref().unwrap()["error"].as_str().unwrap().contains("the tree changed between the runs (t3, then t4)"), "{w:?}");

    // One run names its tree and the other none: nothing says they were of one tree either.
    work::verdict(&p, "w1", Verdict::Rework, "once more", "person:test").unwrap();
    let r = run(vec![("success", "t5"), ("success", "")]);
    assert_eq!(r.status, work::Status::Delivered, "{r:?}");
    assert_eq!(a.reviews.lock().unwrap().len(), 1, "nobody reviews it");
    let w = work::show(&p, "w1").unwrap();
    assert!(w.advice.as_ref().unwrap()["error"].as_str().unwrap().contains("dev:checks named no tree"), "{w:?}");

    // cpt's own send-back uses the last round: the person is told it is a failing run.
    work::verdict(&p, "w1", Verdict::Rework, "once more", "person:test").unwrap();
    work::more_rounds(&p, "w1", 1, "one more try", "person:test").unwrap();
    let r = run(vec![("failure", "t6")]);
    assert_eq!(r.status, work::Status::Open, "{r:?}");
    let told: Vec<String> =
        cpt::queue::all(&t.state).unwrap().into_iter().filter_map(|q| q.title.own().map(str::to_owned)).filter(|t| t.contains("rounds")).collect();
    assert!(told.len() == 1 && told[0].contains("a run cpt made before its review still fails"), "{told:?}");
}

/// docs/formal/work/delegated_fact.py: who may record which fact, and what it does to the
/// matter, as the model says, done with the cpt command (a person's with cpt's own function,
/// as at a terminal).
#[test]
fn a_persons_fact_is_recorded_by_a_rule_exactly_when_the_model_says() {
    type Row = (String, String, String, bool, bool, String);
    let out = std::process::Command::new("python3").args(["-B", "docs/formal/work/delegated_fact.py", "--vectors"]).output().unwrap();
    let rows: Vec<Row> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows.len(), 144);
    std::thread::scope(|s| {
        for rows in rows.chunks(48) {
            s.spawn(move || rows.chunk_by(|a, b| (&a.0, &a.1) == (&b.0, &b.1)).for_each(facts_by));
        }
    });
    /// The rows of one origin and one giver: a tree, and a matter for each row.
    fn facts_by(rows: &[Row]) {
        let (from, who) = (&rows[0].0, rows[0].1.as_str());
        let on = "[[edge]]\nfrom = \"wait\"\nto = \"next\"\ncause = { fact = \"approved\", is = { v = \"on\" } }\n\
                  [[edge]]\nfrom = \"next\"\nto = \"done\"\ncause = { person = true }\n";
        let process = format!(
            "schema = \"cpt.process/1\"\nname = \"fix-issue\"\nversion = 1\nstart = \"wait\"\nfinal = [\"done\"]\nopen_on = {{ inbox = \"issues\" }}\n\
             [fact.approved]\nfrom = \"{from}\"\n[[edge]]\nfrom = \"wait\"\nto = \"done\"\ncause = {{ fact = \"approved\", is = {{ v = \"end\" }} }}\n{}",
            if from == "person" { on } else { "" }
        );
        let t = T::new();
        fs::write(t.config.join("processes/fix-issue.toml"), &process).unwrap();
        t.label(&cpt::audit::sha256_hex(process.as_bytes()));
        let rule = |what: &str, mode: &str| {
            let text = format!("owner = \"P\"\n[[rule]]\ndecision = \"move\"\ncompartment = \"company-b\"\n{what}mode = \"{mode}\"\n");
            fs::write(t.config.join("autonomy.toml"), text).unwrap();
        };
        match who {
            "person" | "none" => {}
            "any-move" => rule("", "live"),
            "star" => rule("what = [\"*\"]\n", "live"),
            "other-fact" => rule("what = [\"fact:fix-issue/paid\"]\n", "live"),
            "other-process" => rule("what = [\"fact:other/approved\"]\n", "live"),
            "shadow" => rule("what = [\"fact:fix-issue/approved\"]\n", "shadow"),
            "named" => rule("what = [\"fact:fix-issue/approved\"]\n", "live"),
            other => panic!("{other}: a giver this test does not know"),
        }
        (1..=rows.len()).for_each(|n| t.issue(&n.to_string()));
        t.tick();
        for (i, row) in rows.iter().enumerate() {
            let (_, _, v, held, recorded, state) = row;
            let (id, value) = (format!("m{}", i + 1), format!("{{\"v\":\"{v}\"}}"));
            if *held {
                cpt::autonomy::hold(&t.root, &t.state, &format!("matter:company-b/{id}"), "wait", "person:test").unwrap();
            }
            let (did, said) = if who == "person" {
                let c = cpt::intake::compartments(&t.root).unwrap().remove(0);
                let value = serde_json::from_str(&value).unwrap();
                let fact = cpt::matter::give_fact(&t.root, &t.config, &t.state, &c, &id, "approved", &value, cpt::matter::Recorder::Person, "person:test");
                t.tick();
                (fact.is_ok(), format!("{fact:?}"))
            } else {
                let (ok, _, all) = t.cpt(&["fact", "record", &format!("company-b/{id}"), "--name", "approved", "--value", &value], None);
                (ok, all)
            };
            let m = t.matter(&id);
            assert_eq!((did, m["state"].as_str()), (*recorded, Some(state.as_str())), "{row:?}: {said}");
            assert_eq!(m["facts"].as_array().unwrap().len(), usize::from(*recorded), "{row:?}");
            if *recorded && who == "named" && from == "person" {
                let f = &m["facts"][0];
                assert_eq!(f["level"], "delegated");
                assert!(f["by"].as_str().unwrap().starts_with("policy:r-"), "{f}");
            }
        }
    }
}

/// What a rule in the shadow would have let be recorded agrees with the person only where the
/// person gives the same value.
#[test]
fn a_rule_in_the_shadow_for_a_persons_fact_is_compared_by_value() {
    let t = T::new();
    let process = PROCESS.replace("[fact.duplicate]\nfrom = \"any\"", "[fact.duplicate]\nfrom = \"person\"");
    fs::write(t.config.join("processes/fix-issue.toml"), &process).unwrap();
    t.label(&cpt::audit::sha256_hex(process.as_bytes()));
    fs::write(
        t.config.join("autonomy.toml"),
        "owner = \"P\"\n[[rule]]\ndecision = \"move\"\ncompartment = \"company-b\"\nwhat = [\"fact:fix-issue/duplicate\"]\n",
    )
    .unwrap();
    ["1", "2"].iter().for_each(|n| t.issue(n));
    t.tick();
    for id in ["m1", "m2"] {
        t.accept(id);
    }
    t.tick();
    let decided = |id: &str| {
        let text = fs::read_to_string(t.state.join("autonomy/decided.json")).unwrap();
        let rows: Vec<Value> = serde_json::from_str(&text).unwrap();
        rows.into_iter().filter(|d| d["subject"] == format!("company-b:{id}/duplicate")).collect::<Vec<_>>()
    };
    for (id, same) in [("m1", true), ("m2", false)] {
        let (ok, _, all) = t.cpt(&["fact", "record", &format!("company-b/{id}"), "--name", "duplicate", "--value", "{\"of\":\"#1\",\"by\":1}"], None);
        assert!(!ok && all.contains("shadow"), "{all}");
        let rows = decided(id);
        assert_eq!((rows.len(), rows[0]["agreed"].is_null()), (1, true));
        let value: Value = serde_json::from_str(if same { "{\"by\":1,\"of\":\"#1\"}" } else { "{\"of\":\"#2\",\"by\":1}" }).unwrap();
        // As `cpt fact record` at a terminal does (src/cli/decide.rs `fact_by`).
        let c = cpt::intake::compartments(&t.root).unwrap().remove(0);
        cpt::matter::facts::by_person(&t.root, &t.config, &t.state, &c, id, "duplicate", &value, "person:test").unwrap();
        assert_eq!(decided(id)[0]["agreed"], same, "{id}");
    }
}
