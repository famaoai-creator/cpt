//! Human on the loop: the person's policy decides delivered works (accept when the reviewer
//! says ok, send back on concerns), in the shadow first; holds and breakers stop it, and an
//! accepted work can be taken back.
use cpt::autonomy::{self, Policy};
use cpt::handoff::{self, Agent, Pick};
use cpt::intake::{self, Compartment, Ctx, Reader, Source};
use cpt::work::{self, Handed, Place, Status};
use cpt::CompartmentId;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
#[path = "support/tree.rs"]
mod tree;
use tree::Tree as T;

const LABEL: &str = r#"compartment = "company-b"
allow = ["claude"]
[role.writer]
llms = ["claude"]
connections = []
write = ["work/replies"]
shell = false
[role.checker]
llms = ["claude"]
connections = []
write = []
shell = false
[intake.docs]
kind = "drop"
[recipe.reply]
on = ["docs"]
goal = "Draft a reply to {path}"
artifact = ["work/replies/{sid}.md"]
run = "writer"
review = "checker"
rounds = 3
"#;

fn tree() -> T {
    let t = T::new();
    t.write("company-b/.label.toml", LABEL);
    fs::create_dir_all(t.root.join("company-b/inbox/docs")).unwrap();
    t
}

struct NoReads;
impl Reader for NoReads {
    fn read(&self, _c: &Compartment, _s: &Source) -> Result<Value, String> {
        Err("no pull sources here".into())
    }
}

/// The writer writes what the task names; the checker answers from a script of words.
struct Fake {
    words: Mutex<Vec<&'static str>>,
    tasks: Mutex<Vec<(String, String)>>,
}

impl Fake {
    fn new(words: &[&'static str]) -> Self {
        Fake { words: Mutex::new(words.iter().rev().copied().collect()), tasks: Mutex::new(Vec::new()) }
    }
}

impl Agent for Fake {
    fn ask(&self, _dir: &Path, role: &str, _resume: Option<&str>, task: &str, _ext: &str) -> Handed {
        let n = {
            let mut t = self.tasks.lock().unwrap();
            t.push((role.into(), task.into()));
            t.len()
        };
        let mut h = Handed { llm: "claude".into(), conversation: Some(format!("conv-{role}")), run: Some(format!("r{n}")), ..Default::default() };
        if role == "checker" {
            h.answer = self.words.lock().unwrap().pop().unwrap_or("OK").into();
        } else {
            for line in task.lines().filter(|l| l.contains("the file ")) {
                let p = line.split("the file ").nth(1).unwrap().trim_end_matches(" is written");
                fs::create_dir_all(Path::new(p).parent().unwrap()).unwrap();
                fs::write(p, format!("draft {n}")).unwrap();
            }
        }
        h
    }
}

impl T {
    fn policy(&self, text: &str) -> Policy {
        fs::write(self.config.join(autonomy::POLICY_FILE), text).unwrap();
        autonomy::load(&self.config).unwrap()
    }
    fn drop_doc(&self, name: &str) {
        fs::write(self.root.join("company-b/inbox/docs").join(name), "hello").unwrap();
        let ctx = Ctx { root: &self.root, state: &self.state, now: 1000, force: true };
        intake::poll(&ctx, None, &NoReads).unwrap();
    }
    fn run(&self, a: &dyn Agent, p: &Policy) -> Vec<handoff::Ran> {
        handoff::run_with(&self.root, &self.state, None, Pick::Due(3), a, "program", p).unwrap()
    }
    fn place(&self) -> Place {
        Place { compartment: CompartmentId::new("company-b").unwrap(), dir: self.root.join("company-b"), root: self.root.clone() }
    }
    fn work(&self, id: &str) -> work::Work {
        work::show(&self.place(), id).unwrap()
    }
}

const LIVE: &str = "owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\n[[rule]]\ndecision = \"rework\"\nmode = \"live\"\n";

#[test]
fn without_a_policy_the_person_still_decides() {
    let t = tree();
    t.drop_doc("q.txt");
    let ran = t.run(&Fake::new(&["OK"]), &Policy::default());
    assert_eq!(ran[0].status, Status::Delivered);
    assert_eq!(ran[0].decided.as_ref().unwrap()["as"], "person");
}

#[test]
fn a_live_rule_accepts_what_the_reviewer_passed_and_names_its_owner() {
    let t = tree();
    let p = t.policy(LIVE);
    t.drop_doc("q.txt");
    let ran = t.run(&Fake::new(&["OK, fine"]), &p);
    assert_eq!(ran[0].status, Status::Accepted, "{:?}", ran[0].decided);
    assert!(t.work("w1").out.iter().all(|o| o.is_file() && o.starts_with(t.root.join("company-b/out/replies"))));
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let v = log.iter().find(|l| l["event"] == "verdict").unwrap();
    assert!(v["by"].as_str().unwrap().starts_with("policy:r-") && v["by"].as_str().unwrap().contains("owner P"), "{v}");
    assert!(log.iter().any(|l| l["event"] == "decided" && l["mode"] == "live" && l["policy_sha256"].is_string()));
}

#[test]
fn concerns_send_it_back_with_the_reviewers_words_until_ok() {
    let t = tree();
    let p = t.policy(LIVE);
    t.drop_doc("q.txt");
    let a = Fake::new(&["CONCERNS: the date is missing", "OK"]);
    let ran = t.run(&a, &p);
    assert_eq!(ran[0].status, Status::Open);
    let w = t.work("w1");
    assert!(w.due && w.rework_note.as_deref().unwrap().contains("the date is missing"));
    let ran = t.run(&a, &p);
    assert_eq!(ran[0].status, Status::Accepted);
    // The writer heard the concerns in its second task.
    let tasks = a.tasks.lock().unwrap();
    assert!(tasks.iter().filter(|(r, _)| r == "writer").nth(1).unwrap().1.contains("the date is missing"));
}

/// A long review reaches the writer whole: what is cut off cannot be answered. The log keeps
/// only its start, since a review quotes the work.
#[test]
fn a_long_review_reaches_the_writer_whole_and_the_log_keeps_its_start() {
    let t = tree();
    let p = t.policy(LIVE);
    t.drop_doc("q.txt");
    let long: &'static str = Box::leak(format!("CONCERNS: {}\n3. THE LAST POINT", "日付がない。".repeat(1000)).into_boxed_str());
    let a = Fake::new(&[long, "OK"]);
    assert_eq!(t.run(&a, &p)[0].status, Status::Open);
    let noted = t.work("w1").rework_note.unwrap();
    assert!(noted.chars().count() < 1700 && noted.ends_with("[cut here in the log]"), "{noted}");
    assert_eq!(t.run(&a, &p)[0].status, Status::Accepted);
    let tasks = a.tasks.lock().unwrap();
    let second = &tasks.iter().filter(|(r, _)| r == "writer").nth(1).unwrap().1;
    assert!(second.contains(long) && !second.contains("[cut here"), "{second}");
}

/// When the kept review was changed, the writer is told the start the log has, not the
/// changed text.
#[test]
fn a_kept_review_that_was_changed_is_not_passed_on() {
    let t = tree();
    let p = t.policy(LIVE);
    t.drop_doc("q.txt");
    let long: &'static str = Box::leak(format!("CONCERNS: {}", "x".repeat(3000)).into_boxed_str());
    let a = Fake::new(&[long, "OK"]);
    t.run(&a, &p);
    let dir = t.state.join("advice/company-b");
    for f in fs::read_dir(&dir).unwrap() {
        fs::write(f.unwrap().path(), format!("{long} SLIPPED IN")).unwrap();
    }
    t.run(&a, &p);
    let tasks = a.tasks.lock().unwrap();
    let second = &tasks.iter().filter(|(r, _)| r == "writer").nth(1).unwrap().1;
    assert!(!second.contains("SLIPPED IN") && second.contains("[cut here in the log]"), "{second}");
}

#[test]
fn a_shadow_rule_records_and_the_persons_verdict_is_compared() {
    let t = tree();
    let p = t.policy("owner = \"P\"\n[[rule]]\ndecision = \"accept\"\n");
    t.drop_doc("q.txt");
    let ran = t.run(&Fake::new(&["OK"]), &p);
    assert_eq!(ran[0].status, Status::Delivered);
    assert_eq!(ran[0].decided.as_ref().unwrap()["as"], "shadow");
    work::verdict(&t.place(), "w1", work::Verdict::Accept, "", "person:me").unwrap();
    autonomy::person_decided(&t.state, &["accept", "rework"], "company-b:w1", "accept", "person:me").unwrap();
    let d = autonomy::digest(&t.state, &p, "").unwrap();
    // The person's rule (cpt's built-in ones are listed too).
    let r = d["rules"].as_object().unwrap().iter().find(|(id, _)| id.starts_with("r-")).unwrap().1;
    assert_eq!((r["shadow"].as_u64(), r["shadow_agreed"].as_u64()), (Some(1), Some(1)));
}

#[test]
fn a_hold_stops_the_handoffs_and_the_decisions_and_a_person_lifts_it() {
    let t = tree();
    let p = t.policy(LIVE);
    t.drop_doc("q.txt");
    autonomy::hold(&t.root, &t.state, "recipe:company-b/reply", "checking the recipe", "program").unwrap();
    assert!(t.run(&Fake::new(&["OK"]), &p).is_empty(), "nothing is handed on while held");
    autonomy::unhold(&t.root, &t.state, "recipe:company-b/reply", "person:me").unwrap();
    autonomy::hold(&t.root, &t.state, "decision:accept", "not today", "program").unwrap();
    let ran = t.run(&Fake::new(&["OK"]), &p);
    assert_eq!(ran[0].status, Status::Delivered, "handed on, but the accept is the person's");
    assert!(ran[0].decided.as_ref().unwrap()["why"].as_str().unwrap().contains("held"));
}

#[test]
fn failures_in_a_row_trip_the_breaker() {
    let t = tree();
    let p = t.policy("owner = \"P\"\n[breaker]\nfailures = 1\n");
    t.drop_doc("q.txt");
    struct Nothing;
    impl Agent for Nothing {
        fn ask(&self, _d: &Path, _r: &str, _res: Option<&str>, _t: &str, _e: &str) -> Handed {
            Handed { error: Some("rate limited".into()), ..Default::default() }
        }
    }
    let ran = t.run(&Nothing, &p);
    assert_eq!(ran[0].decided.as_ref().unwrap()["breaker"], "recipe:company-b/reply");
    assert!(autonomy::holds(&t.state).unwrap().iter().any(|h| h.scope == "recipe:company-b/reply" && h.by == "breaker"));
}

#[test]
fn an_accepted_work_is_taken_back_with_its_tags_and_reviewed_again() {
    let t = tree();
    let p = t.policy(LIVE);
    t.drop_doc("q.txt");
    t.run(&Fake::new(&["OK"]), &p);
    let out = t.work("w1").out[0].clone();
    assert!(out.is_file());
    let moved = work::retract(&t.place(), "w1", "accepted too early", "person:me").unwrap();
    assert!(!out.exists());
    assert_eq!(moved.len(), 1);
    assert!(moved[0].starts_with(t.root.join("company-b/work/retracted/w1")));
    assert_eq!(t.work("w1").status, Status::Delivered);
    assert!(work::retract(&t.place(), "w1", "again", "person:me").is_err());
}

#[test]
fn only_explicit_rules_reconsider_a_current_review() {
    for (answer, decision, status) in [("OK", "accept", Status::Accepted), ("CONCERNS", "rework", Status::Open)] {
        let t = tree();
        t.drop_doc("q.txt");
        t.run(&Fake::new(&[answer]), &Policy::default());
        let auto = || t.cpt("company-b").args(["work", "review", "w1", "--auto"]).output().unwrap();
        t.policy(LIVE);
        let result = auto();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(t.work("w1").status, Status::Delivered);
        let rule = format!("owner='P'\n[[rule]]\ndecision='{decision}'\nreview_delivered=true\nrecipe='reply'\n");
        t.policy(&rule);
        assert!(auto().status.success());
        assert_eq!(t.work("w1").status, Status::Delivered);
        t.policy(&format!("{rule}mode='live'\n"));
        assert!(!t.cpt("company-b").env("CPT_SESSION", "company-b").args(["work", "review", "w1", "--auto"]).output().unwrap().status.success());
        let scope = format!("decision:{decision}");
        autonomy::hold(&t.root, &t.state, &scope, "check", "person:me").unwrap();
        assert!(auto().status.success());
        assert_eq!(t.work("w1").status, Status::Delivered);
        autonomy::unhold(&t.root, &t.state, &scope, "person:me").unwrap();
        let result = auto();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()["decision"]["as"], "live");
        assert_eq!(t.work("w1").status, status, "{result:?}");
        assert!(!auto().status.success());
        if status == Status::Accepted {
            work::retract(&t.place(), "w1", "withdrawn", "person:me").unwrap();
            assert!(!auto().status.success());
            assert_eq!(t.work("w1").status, Status::Delivered);
        }
    }
}

#[test]
fn an_old_review_cannot_decide_changed_bytes() {
    let t = tree();
    t.drop_doc("q.txt");
    t.run(&Fake::new(&["OK"]), &Policy::default());
    let p = t.policy("owner='P'\n[[rule]]\ndecision='accept'\nreview_delivered=true\nmode='live'\n");
    let w = t.work("w1");
    let work::Criterion::Artifact(path) = &w.criteria[0] else { panic!("expected an artifact") };
    fs::write(path, "different").unwrap();
    assert!(handoff::review_delivered(&t.place(), &t.state, &p, "w1").unwrap_err().contains("changed"));
    assert_eq!(t.work("w1").status, Status::Delivered);
}
