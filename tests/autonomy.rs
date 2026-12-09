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
use std::path::{Path, PathBuf};
use std::sync::Mutex;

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

struct T {
    _t: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
}

fn tree() -> T {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let root = base.join("tree");
    fs::create_dir_all(root.join("company-b/inbox/docs")).unwrap();
    fs::create_dir_all(base.join("config")).unwrap();
    fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
    fs::write(root.join("company-b/.label.toml"), LABEL).unwrap();
    T { root, state: base.join("state"), config: base.join("config"), _t: t }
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
