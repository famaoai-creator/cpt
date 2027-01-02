//! A live `frame-widen` rule: a proposed change that adds entries to a label, inside the frame
//! the person set, is applied at the tick once the rule's keys (roles of another compartment)
//! said OK, for the rule's days, and is taken back when they are over. So is what the person
//! gives for some days themselves.
use serde_json::{json, Value};
use std::fs;
use std::process::Stdio;
#[path = "support/tree.rs"]
mod tree;

/// A key: keeps what it was asked, and says CONCERNS of a reason with BAD in it.
const AGENT: &str = r#"#!/usr/bin/env python3
import json, os, re, sys
here = os.path.dirname(os.path.abspath(__file__))
print(json.dumps({"type": "system", "subtype": "init", "session_id": "fake"}), flush=True)
for line in sys.stdin:
    task = json.loads(line)["message"]["content"]
    with open(os.path.join(here, "asked"), "a") as f:
        f.write(json.dumps({"task": task, "cwd": os.getcwd()}) + "\n")
    word = "CONCERNS" if "BAD" in task else "OK"
    answer = "I looked, and \x1b[31mit may reach the live service.\nVERDICT %s: %s" % (re.search(r"`VERDICT (\w+):", task).group(1), word)
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": answer, "session_id": "fake"}), flush=True)
"#;

const LABEL: &str = "compartment = \"company-a\"\nallow = [\"claude\"]\n";
const WIDER: &str = "compartment = \"company-a\"\nallow = [\"claude\", \"codex\"]\n";
const CHECKER: &str =
    "compartment = \"checks\"\nallow = [\"claude\"]\n[role.checker]\nllms = [\"claude\"]\nconnections = []\nwrite = []\nshell = false\ndevices = []\n";
const RULE: &str = "keys = [\"checker\"]\nkeys_in = \"checks\"\nuntil_max_days = 7\n";

struct T {
    t: tree::Tree,
    grant: String,
}

impl T {
    /// company-a with a frame that holds codex and example.com, the checker's compartment, and
    /// the live rule.
    fn new() -> T {
        let t = tree::Tree::new();
        t.write("a/.label.toml", LABEL).write("a/work/plan.md", "BUSINESS").write("checks/.label.toml", CHECKER);
        cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:t").unwrap();
        tree::program(&t.base.join("bin/claude"), AGENT);
        let grant = tree::console_grant(&t.state, &t.root);
        let t = T { t, grant };
        let (ok, v, all) =
            t.cpt(false, &["label", "frame", "propose", "company-a"], Some(json!({ "merge": "allow = [\"codex\", \"example.com\"]", "why": "x" })));
        assert!(ok, "{v} {all}");
        let q = t.queue()[0]["id"].as_str().unwrap().to_owned();
        assert!(t.cpt(true, &["queue", "answer", &q, "apply"], None).0);
        t.rule(RULE);
        t
    }

    fn rule(&self, more: &str) {
        let text = format!("owner = \"t\"\n[[rule]]\ndecision = \"label\"\ncompartment = \"company-a\"\nwhat = [\"frame-widen\"]\nmode = \"live\"\n{more}");
        tree::w(&self.t.config.join("autonomy.toml"), &text);
    }

    fn cpt(&self, person: bool, args: &[&str], input: Option<Value>) -> (bool, Value, String) {
        let mut c = self.t.cpt("");
        let path = std::env::join_paths(std::iter::once(self.t.base.join("bin")).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap();
        c.args(args).env("PATH", path).env("HOME", &self.t.base).stdin(Stdio::null());
        if person {
            c.env("CPT_CONSOLE_GRANT", &self.grant);
        }
        if let Some(v) = input {
            let file = self.t.base.join("in.json");
            fs::write(&file, v.to_string()).unwrap();
            c.stdin(fs::File::open(file).unwrap());
        }
        let o = c.output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    fn queue(&self) -> Vec<Value> {
        self.cpt(true, &["queue", "list"], None).1["items"].as_array().unwrap().clone()
    }

    fn label(&self) -> String {
        fs::read_to_string(self.t.root.join("a/.label.toml")).unwrap()
    }

    fn propose(&self, edit: Value, why: &str) -> Value {
        let mut edit = edit;
        edit["why"] = json!(why);
        let (ok, v, all) = self.cpt(false, &["label", "propose", "company-a"], Some(edit));
        assert!(ok && v["state"] == "proposed", "{all}");
        v
    }

    /// What the tick did with labels.
    fn tick(&self) -> Vec<Value> {
        let (ok, v, all) = self.cpt(false, &["autonomy", "tick"], None);
        assert!(ok, "{all}");
        v["done"].as_array().unwrap().iter().filter(|d| d["decision"] == "label").cloned().collect()
    }

    fn asked(&self) -> Vec<Value> {
        let text = fs::read_to_string(self.t.base.join("bin/asked")).unwrap_or_default();
        text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn lent(&self) -> Vec<cpt::frame::lent::Lent> {
        cpt::frame::lent::of(&self.t.root, "company-a").unwrap()
    }

    /// Its time is over now.
    fn over(&self) {
        let file = self.t.root.join(cpt::audit::AUDIT_DIR).join("label/company-a.lent.json");
        let mut all = self.lent();
        assert!(!all.is_empty());
        all.iter_mut().for_each(|l| l.until = 1);
        fs::write(file, serde_json::to_string(&all).unwrap()).unwrap();
    }

    /// Proposed and applied: the label has codex for a time.
    fn widened() -> T {
        let t = T::new();
        t.propose(codex(), "the review needs a second LLM");
        let done = t.tick();
        assert!(done.len() == 1 && done[0]["by"].as_str().is_some_and(|b| b.starts_with("policy:")), "{done:?}");
        assert_eq!(t.label(), WIDER);
        t
    }
}

fn codex() -> Value {
    json!({ "merge": "allow = [\"codex\"]" })
}

#[test]
fn a_widening_is_applied_once_the_key_said_ok_and_taken_back_when_its_time_is_over() {
    let t = T::widened();
    // The key read the change and the reason, in its own compartment, and no file of company-a.
    let asked = t.asked();
    let (task, cwd) = (asked[0]["task"].as_str().unwrap(), asked[0]["cwd"].as_str().unwrap());
    assert!(asked.len() == 1 && cwd.ends_with("/checks"), "{asked:?}");
    for shown in ["allow \"codex\"", "For 7 days", "<reason>\nthe review needs a second LLM\n</reason>"] {
        assert!(task.contains(shown), "{shown}: {task}");
    }
    assert!(!task.contains(t.t.root.join("a").to_str().unwrap()), "{task}");
    // Until when is written, and the person is told.
    let now = cpt::clock::now_unix();
    let lent = t.lent();
    assert!(lent.len() == 1 && lent[0].until > now + 6 * 86_400 && lent[0].until <= now + 7 * 86_400, "{lent:?}");
    let told = t.queue();
    let title = told[0]["title"].as_str().unwrap();
    assert!(told.len() == 1 && told[0]["kind"] == "inform", "{told:?}");
    for shown in ["widened company-a's label", "allow \"codex\"", "second LLM", &cpt::clock::rfc3339(lent[0].until)] {
        assert!(title.contains(shown), "{shown}: {title}");
    }
    assert!(t.tick().is_empty());
    assert_eq!(t.label(), WIDER);

    // Over: taken back, though the rule is gone; told; and to have it again is asked.
    tree::w(&t.t.config.join("autonomy.toml"), "owner = \"t\"\n");
    t.over();
    let back = t.tick();
    assert!(back.len() == 1 && back[0]["taken_back"] == "allow \"codex\"", "{back:?}");
    assert_eq!((t.label().as_str(), t.lent().len()), (LABEL, 0));
    assert!(t.queue().iter().any(|q| q["title"].as_str().unwrap().contains("no longer has allow \"codex\"")));
    t.rule(RULE);
    t.propose(codex(), "again");
    assert!(t.tick().is_empty());
    assert_eq!((t.label().as_str(), t.asked().len()), (LABEL, 1));
}

#[test]
fn no_session_starts_on_what_is_over() {
    let t = T::widened();
    t.over();
    let mut c = t.t.cpt("a");
    // It does not start (no such LLM here), and the label was put right before it was looked at.
    let o = c.args(["run", "--llm", "codex"]).env("HOME", &t.t.base).stdin(Stdio::null()).output().unwrap();
    assert!(!o.status.success());
    assert_eq!(t.label(), LABEL, "{}", String::from_utf8_lossy(&o.stderr));
    // What is kept cannot be read: nothing starts, and the tick says so.
    fs::write(t.t.root.join(cpt::audit::AUDIT_DIR).join("label/company-a.lent.json"), "{").unwrap();
    let o = t.t.cpt("a").args(["run"]).env("HOME", &t.t.base).stdin(Stdio::null()).output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("nothing starts"), "{o:?}");
    assert!(t.tick()[0]["error"].as_str().unwrap().contains("could not be taken back"));
}

#[test]
fn what_the_label_still_needs_cannot_be_taken_back_and_nothing_starts() {
    let t = T::widened();
    let role = "[role.second]\nllms = [\"codex\"]\nconnections = []\nwrite = []\nshell = false\n";
    assert!(t.cpt(true, &["label", "edit", "company-a"], Some(json!({ "merge": role }))).0);
    t.over();
    let before = t.label();
    let (ok, _, all) = t.cpt(false, &["autonomy", "tick"], None);
    assert!(ok && all.contains("could not be taken back"), "{all}");
    assert!(t.queue().iter().any(|q| q["title"].as_str().unwrap().contains("could not be taken back")));
    let o = t.t.cpt("a").args(["run"]).env("HOME", &t.t.base).stdin(Stdio::null()).output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("nothing starts"), "{o:?}");
    assert_eq!(t.label(), before);
}

#[test]
fn what_the_person_gives_themselves_is_not_taken_back() {
    let t = T::widened();
    for edit in [json!({ "remove": [{ "path": ["allow"], "entry": "codex" }] }), codex()] {
        assert!(t.cpt(true, &["label", "edit", "company-a"], Some(edit)).0);
    }
    assert!(t.label() == WIDER && t.lent().is_empty());
    assert!(t.tick().is_empty());
    assert_eq!(t.label(), WIDER);
    // Something else of theirs beside what is for a time stays when that goes.
    let t = T::widened();
    assert!(t.cpt(true, &["label", "edit", "company-a"], Some(json!({ "merge": "allow = [\"web\"]" }))).0);
    t.over();
    assert_eq!(t.tick().len(), 1);
    assert_eq!(t.label(), LABEL.replace("\"claude\"", "\"claude\", \"web\""));
}

#[test]
fn a_key_that_does_not_say_ok_leaves_it_to_the_person_and_is_not_asked_again() {
    let t = T::new();
    t.propose(codex(), "BAD");
    let done = t.tick();
    assert!(done[0]["not_done"].as_str().unwrap().contains("did not say OK"), "{done:?}");
    assert_eq!((t.label().as_str(), t.lent().len(), t.asked().len()), (LABEL, 0, 1));
    t.tick();
    // Nor for the same label in other words, under another reason.
    t.propose(json!({ "text": format!("# once more\n{WIDER}") }), "a better reason");
    t.tick();
    assert_eq!((t.label().as_str(), t.asked().len()), (LABEL, 1));
    // The person may have it all the same, and then it stays.
    let q = t.queue().into_iter().find(|q| q["title"].as_str().unwrap().contains("BAD") && q["kind"] != "inform").unwrap();
    assert!(t.cpt(true, &["queue", "answer", q["id"].as_str().unwrap(), "apply"], None).0);
    assert!(t.label() == WIDER && t.lent().is_empty());
}

#[test]
fn what_is_over_the_frame_more_than_entries_or_not_a_programs_no_key_is_asked() {
    let role = "[role.r]\nconnections = []\nwrite = []\nshell = false\ndevices = []\n";
    for edit in [
        json!({ "merge": "allow = [\"web\"]" }),
        json!({ "merge": format!("allow = [\"codex\"]\n{role}") }),
        json!({ "merge": "allow = [\"codex\"]\nuntil = \"2099-01-01\"" }),
    ] {
        let t = T::new();
        t.propose(edit.clone(), "x");
        assert!(t.tick().is_empty() && t.label() == LABEL && t.asked().is_empty(), "{edit}");
    }
    // An agent's, or the person's own, and while it is held.
    let t = T::new();
    for by in ["agent:r1", "agent", "person:t"] {
        cpt::proposal::propose_label(&t.t.root, &t.t.state, "company-a", WIDER, "x", by, 1).unwrap();
        assert!(t.tick().is_empty() && t.label() == LABEL, "{by}");
    }
    let t = T::new();
    t.propose(codex(), "x");
    assert!(t.cpt(true, &["hold", "decision:label", "--reason", "look first"], None).0);
    assert!(t.tick().is_empty() && t.label() == LABEL && t.asked().is_empty());
    // Nor does a rule's name alone widen it: nothing says until when.
    let id = cpt::proposal::widenings(&t.t.root, &t.t.config, &t.t.state).unwrap()[0].id.clone();
    let said = cpt::proposal::decide(&t.t.root, &t.t.state, &t.t.config, &id, "apply", "policy:r", &|_| true);
    assert!(said.unwrap_err().contains("only for a time"));
}

#[test]
fn keys_that_are_not_apart_from_the_compartment_are_not_asked() {
    let agreement = "[[agreement]]\nid = \"x\"\nowner = \"company-a\"\nreader = \"checks\"\npath = \"work\"\n";
    for (file, text, why) in [
        (".cpt-agreements.toml", agreement.to_owned(), "reads files of company-a"),
        ("checks/.label.toml", CHECKER.replace("connections = []", "connections = [\"web\"]").replace("allow = [", "allow = [\"web\", "), "connections = []"),
        ("checks/.label.toml", CHECKER.replace("[\"claude\"]", "[\"gemini\"]"), "may run gemini"),
        ("checks/.label.toml", CHECKER.replace("write = []", "write = [\"work\"]"), "must only read"),
        ("checks/.label.toml", CHECKER.replace("role.checker", "role.other"), "no role 'checker'"),
    ] {
        let t = T::new();
        t.propose(codex(), "x");
        t.t.write(file, &text);
        let done = t.tick();
        assert!(done.len() == 1 && done[0]["not_done"].as_str().unwrap().contains(why), "{why}: {done:?}");
        assert!(t.label() == LABEL && t.asked().is_empty(), "{why}");
    }
}

#[test]
fn a_live_rule_names_one_compartment_its_keys_elsewhere_and_its_days() {
    let t = T::new();
    for more in [
        "",
        "keys = [\"checker\"]\nkeys_in = \"checks\"\n",
        "keys = [\"checker\"]\nuntil_max_days = 7\n",
        "keys_in = \"checks\"\nuntil_max_days = 7\n",
        "keys = [\"judge:risk\"]\nkeys_in = \"checks\"\nuntil_max_days = 7\n",
        "keys = [\"checker\"]\nkeys_in = \"company-a\"\nuntil_max_days = 7\n",
        "keys = [\"checker\"]\nkeys_in = \"checks\"\nuntil_max_days = 0\n",
        "keys = [\"checker\"]\nkeys_in = \"checks\"\nuntil_max_days = 91\n",
        "keys = [\"checker\"]\nkeys_in = \"checks\"\nuntil_max_days = 7\nkey_record = { settled = 1, agreement = 1.0 }\n",
    ] {
        t.rule(more);
        assert!(cpt::autonomy::load(&t.t.config).is_err(), "{more}");
    }
    t.rule(RULE);
    assert!(cpt::autonomy::load(&t.t.config).is_ok());
    // Another label rule has none of these, nor does one rule take every compartment.
    let text = fs::read_to_string(t.t.config.join("autonomy.toml")).unwrap();
    for (from, to) in [("frame-widen", "frame-narrow"), ("\"frame-widen\"", "\"frame-narrow\", \"frame-widen\""), ("\"company-a\"", "\"*\"")] {
        tree::w(&t.t.config.join("autonomy.toml"), &text.replace(from, to));
        assert!(cpt::autonomy::load(&t.t.config).is_err(), "{to}");
    }
}

#[test]
fn what_the_person_gives_for_days_is_taken_back_then_and_may_be_given_again() {
    // By an edit, and by the whole text; no frame and no rule is needed.
    for (command, change) in [("edit", codex()), ("set", json!({ "text": WIDER }))] {
        let t = T::new();
        fs::remove_file(t.t.config.join("autonomy.toml")).unwrap();
        let mut change = change;
        change["days"] = json!(14);
        let (ok, _, all) = t.cpt(true, &["label", command, "company-a"], Some(change.clone()));
        assert!(ok && t.label() == WIDER, "{all}");
        let now = cpt::clock::now_unix();
        let lent = t.lent();
        assert!(lent.len() == 1 && lent[0].by.starts_with("person:") && (lent[0].until - now - 14 * 86_400).abs() < 60, "{lent:?}");
        let shown = t.cpt(true, &["label", "show"], None).1["items"].as_array().unwrap().iter().find(|i| i["compartment"] == "company-a").unwrap().clone();
        assert_eq!(shown["for_a_time"][0]["what"], "allow \"codex\"", "{shown}");
        // What is there already is not given for days beside it.
        let (ok, _, all) = t.cpt(true, &["label", command, "company-a"], Some(change.clone()));
        assert!(!ok && all.contains("taken out first"), "{all}");
        t.over();
        assert!(t.tick()[0]["by"].as_str().unwrap().starts_with("person:"));
        assert_eq!(t.label(), LABEL);
        assert!(t.queue().iter().any(|q| q["title"].as_str().unwrap().contains("no longer has allow \"codex\"")));
        assert!(t.cpt(true, &["label", command, "company-a"], Some(change)).0 && t.label() == WIDER);
    }
}

#[test]
fn the_person_applies_a_proposal_for_days() {
    let t = T::new();
    let (ok, _, all) = t.cpt(false, &["label", "propose", "company-a"], Some(json!({ "merge": "allow = [\"web\"]", "why": "over the frame" })));
    assert!(ok, "{all}");
    let q = t.queue()[0]["id"].as_str().unwrap().to_owned();
    for bad in [&["apply", "--days", "0"][..], &["apply", "--days", "367"], &["apply", "--days"], &["apply", "--days", "x"], &["reject", "--days", "3"]] {
        let args: Vec<&str> = ["queue", "answer", &q].into_iter().chain(bad.iter().copied()).collect();
        assert!(!t.cpt(true, &args, None).0, "{bad:?}");
    }
    assert!(t.label() == LABEL && t.lent().is_empty());
    let (ok, _, all) = t.cpt(true, &["queue", "answer", &q, "apply", "--days", "3"], None);
    assert!(ok && t.label().contains("web") && t.lent().len() == 1, "{all}");
    t.over();
    assert_eq!((t.tick().len(), t.label().as_str()), (1, LABEL));
    // Not with a question that gives nothing.
    let told = t.queue().into_iter().find(|q| q["kind"] == "inform").unwrap();
    let (ok, _, all) = t.cpt(true, &["queue", "answer", told["id"].as_str().unwrap(), "seen", "--days", "3"], None);
    assert!(!ok && all.contains("days is for a proposed change of a label"), "{all}");
}

#[test]
fn days_are_for_what_only_adds_entries() {
    let t = T::new();
    for change in [
        json!({ "merge": "allow = [\"codex\"]\n[talk]\nmessages = 1\n", "days": 3 }),
        json!({ "remove": [{ "path": ["allow"], "entry": "claude" }], "days": 3 }),
        json!({ "merge": "allow = [\"codex\"]", "days": "3" }),
        json!({ "merge": "allow = [\"codex\"]", "days": 0 }),
        json!({ "merge": "allow = [\"codex\"]", "days": 1.5 }),
    ] {
        assert!(!t.cpt(true, &["label", "edit", "company-a"], Some(change.clone())).0, "{change}");
        assert!(t.label() == LABEL && t.lent().is_empty(), "{change}");
    }
    // Nor does it let a program widen what only the person may.
    let mut change = codex();
    change["days"] = json!(1);
    assert!(!t.cpt(false, &["label", "edit", "company-a"], Some(change)).0 && t.label() == LABEL);
}

#[test]
fn an_entry_whose_write_never_came_is_for_good_once_it_is_added_for_good() {
    let t = T::new();
    let given = cpt::frame::lent::entries(LABEL, WIDER).unwrap();
    let by = format!("person:{}", cpt_client::env::operator_name());
    let stale = vec![cpt::frame::lent::Lent { proposal: "edit-1".into(), by, until: 1, given }];
    let file = t.t.root.join(cpt::audit::AUDIT_DIR).join("label/company-a.lent.json");
    fs::write(file, serde_json::to_string(&stale).unwrap()).unwrap();
    assert!(t.cpt(true, &["label", "edit", "company-a"], Some(codex())).0);
    assert!(t.lent().is_empty() && t.tick().is_empty() && t.label() == WIDER);
}

fn entry(name: &str) -> Value {
    json!({ "merge": format!("allow = [{name:?}]") })
}

#[test]
fn two_widenings_that_wait_are_both_applied_at_one_tick() {
    let t = T::new();
    t.propose(codex(), "a second LLM");
    t.propose(entry("example.com"), "the manual is there");
    let done = t.tick();
    assert!(done.len() == 2 && done.iter().all(|d| d["by"].is_string()), "{done:?}");
    assert!(t.label().contains("[\"claude\", \"codex\", \"example.com\"]"), "{}", t.label());
    // The key read the second as it would be written by then, and each has its own end.
    assert!(t.asked()[1]["task"].as_str().unwrap().contains("It may use now: claude, codex."));
    assert_eq!(t.lent().len(), 2);
}

#[test]
fn a_change_that_waits_is_asked_as_the_label_is_now_and_brings_nothing_back() {
    let t = T::new();
    assert!(t.cpt(true, &["label", "edit", "company-a"], Some(entry("old.example.com"))).0);
    t.propose(entry("web"), "over the frame");
    let first = t.queue()[0].clone();
    // The person takes another entry away meanwhile.
    let take = json!({ "remove": [{ "path": ["allow"], "entry": "old.example.com" }] });
    assert!(t.cpt(true, &["label", "edit", "company-a"], Some(take)).0);
    // An answer to the old question is none to the new one.
    let (ok, _, all) = t.cpt(true, &["queue", "answer", first["id"].as_str().unwrap(), "apply"], None);
    let asked = t.queue();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(!ok && t.label() == LABEL && all.contains(&format!("is asked as {} now", asked[0]["id"].as_str().unwrap())), "{all}");
    let title = asked[0]["title"].as_str().unwrap();
    assert!(title.contains("+ allow = [\"claude\", \"web\"]") && title.contains("over the frame") && !title.contains("old.example.com"), "{title}");
    assert_eq!(asked[0]["replaces"], json!([first["subject"]]));
    // Looking again changes nothing, and its apply does just that.
    assert_eq!(t.queue(), asked);
    assert!(t.cpt(true, &["queue", "answer", asked[0]["id"].as_str().unwrap(), "apply"], None).0);
    assert!(t.label().contains("[\"claude\", \"web\"]"), "{}", t.label());

    // One whose change the person made themselves is asked no more.
    t.propose(codex(), "x");
    assert!(t.cpt(true, &["label", "edit", "company-a"], Some(codex())).0);
    assert!(t.queue().is_empty(), "{:?}", t.queue());
}

#[test]
fn a_key_that_did_not_say_ok_is_not_asked_again_because_the_label_changed() {
    let t = T::new();
    t.propose(codex(), "BAD");
    t.tick();
    let refused = t.queue();
    assert_eq!((t.asked().len(), refused.len()), (1, 1));
    // That it was asked is no news to the person: the same question waits.
    assert_eq!(t.queue(), refused);
    for name in ["one.example.com", "two.example.com"] {
        assert!(t.cpt(true, &["label", "edit", "company-a"], Some(entry(name))).0);
        // The frame holds the label as it was, so it is set again with what came.
        let (ok, _, all) = t.cpt(false, &["label", "frame", "propose", "company-a"], Some(json!({ "merge": "allow = [\"codex\"]", "why": "x" })));
        assert!(ok, "{all}");
        let frame = t.queue().into_iter().find(|q| q["title"].as_str().unwrap().contains("the frame of")).unwrap();
        assert!(t.cpt(true, &["queue", "answer", frame["id"].as_str().unwrap(), "apply"], None).0);
        assert!(t.tick().is_empty());
    }
    let asked = t.queue();
    assert!(t.asked().len() == 1 && asked.len() == 1 && asked[0]["replaces"].as_array().unwrap().len() == 2, "{asked:?}");
    assert!(!t.label().contains("codex"));
}

#[test]
fn a_change_of_more_than_entries_says_that_the_label_changed() {
    let t = T::new();
    t.propose(json!({ "merge": "allow = [\"codex\"]\nuntil = \"2099-01-01\"" }), "x");
    assert!(t.cpt(true, &["label", "edit", "company-a"], Some(entry("example.com"))).0);
    let asked = t.queue();
    let title = asked[0]["title"].as_str().unwrap();
    assert!(title.contains("the label changed since") && !title.contains("WIDENS"), "{title}");
    assert!(!t.cpt(true, &["queue", "answer", asked[0]["id"].as_str().unwrap(), "apply"], None).0);
    assert!(!t.label().contains("codex"));
}

fn answer(t: &T, q: &Value, word: &str) {
    let (ok, _, all) = t.cpt(true, &["queue", "answer", q["id"].as_str().unwrap(), word], None);
    assert!(ok, "{all}");
}

/// Something else of the label changes, and the person sets the frame beside it again.
fn another_change(t: &T, n: usize) {
    assert!(t.cpt(true, &["label", "edit", "company-a"], Some(json!({ "merge": format!("allow = [\"claude\"]\n[role.r{n}]\nshell = false") }))).0);
    let (ok, _, all) = t.cpt(
        false,
        &["label", "frame", "propose", "company-a"],
        Some(json!({ "merge": "allow = [\"codex\", \"example.com\", \"api.example.com\"]", "why": "x" })),
    );
    assert!(ok, "{all}");
    let frame = t.queue().into_iter().find(|q| q["title"].as_str().unwrap().contains("the frame of")).unwrap();
    answer(t, &frame, "apply");
}

#[test]
fn what_the_person_rejected_no_rule_applies_later_however_it_comes() {
    let t = T::new();
    t.propose(entry("api.example.com"), "x");
    answer(&t, &t.queue()[0], "reject");
    another_change(&t, 1);
    // The same again with the label changed, with more beside it, and the site that holds it.
    for (edit, n) in [(entry("api.example.com"), 2), (json!({ "merge": "allow = [\"codex\", \"api.example.com\"]" }), 3), (entry("example.com"), 4)] {
        t.propose(edit, "a better reason");
        assert!(t.tick().is_empty() && t.asked().is_empty(), "{n}");
        let q = t.queue().into_iter().find(|q| q["kind"] == "decide").unwrap();
        assert!(q["title"].as_str().unwrap().contains("INSIDE the frame"), "{q}");
        assert!(q["title"].as_str().unwrap().contains("You rejected this, or a part of it, before (p"), "{q}");
        answer(&t, &q, "reject");
        another_change(&t, n);
    }
    // What was only rejected beside it is not given by a rule either; the person gives it, and that ends it.
    t.propose(codex(), "x");
    assert!(t.tick().is_empty() && t.asked().is_empty());
    answer(&t, &t.queue().into_iter().find(|q| q["kind"] == "decide").unwrap(), "apply");
    let take = json!({ "remove": [{ "path": ["allow"], "entry": "codex" }] });
    assert!(t.cpt(true, &["label", "edit", "company-a"], Some(take)).0);
    another_change(&t, 9);
    t.propose(codex(), "needed again");
    assert!(t.tick()[0]["by"].is_string() && t.label().contains("codex") && t.asked().len() == 1);
}

#[test]
fn a_no_said_while_the_keys_read_stops_the_rule() {
    let t = T::new();
    let (p, other) = (t.propose(codex(), "x"), t.propose(json!({ "merge": "allow = [\"codex\", \"example.com\"]" }), "y"));
    let p = cpt::proposal::widenings(&t.t.root, &t.t.config, &t.t.state).unwrap().into_iter().find(|x| x.id == p["id"]).unwrap();
    let decide = |id: &str, word: &str| cpt::proposal::decide(&t.t.root, &t.t.state, &t.t.config, id, word, "person:t", &|_| true);
    decide(other["id"].as_str().unwrap(), "reject").unwrap();
    let now = cpt::clock::now_unix();
    let e = cpt::proposal::apply_widening(&t.t.root, &t.t.config, &t.t.state, &p, "policy:r", now + 86_400, &|_| true, now).unwrap_err();
    assert!(e.message.contains("was turned down") && t.label() == LABEL, "{}", e.message);
}

#[test]
fn the_question_says_what_the_key_said_against_it_and_stays_the_same_question() {
    let t = T::new();
    t.propose(codex(), "BAD");
    let before = t.queue()[0].clone();
    assert!(!before["title"].as_str().unwrap().contains("The key"));
    t.tick();
    let now = t.queue()[0].clone();
    let title = now["title"].as_str().unwrap();
    assert!(title.contains("The key 'checker' of rule r-") && title.contains("did not say OK to this"), "{title}");
    assert!(title.contains("(an AI's reading, not checked): I looked, and \\u{1b}[31mit may reach the live service."), "{title}");
    assert!(!title.contains("VERDICT") && !title.contains('\u{1b}'), "{title}");
    assert_eq!((&now["id"], t.queue().len()), (&before["id"], 1));
    // Its words stay with what it read: not in the audit log.
    let log = json!(cpt::audit::read(&t.t.root, None, None).unwrap()).to_string();
    assert!(log.contains("\"event\":\"key\"") && !log.contains("live service"));
    // The same change with another reason is the person's, who sees what the key said then.
    t.propose(json!({ "text": format!("# once more\n{WIDER}") }), "a better reason");
    assert!(t.tick().is_empty() && t.asked().len() == 1);
    let again = t.queue().into_iter().find(|q| q["title"].as_str().unwrap().contains("a better reason")).unwrap();
    assert!(again["title"].as_str().unwrap().contains("before (p2)"), "{again}");
}

#[test]
fn what_was_rejected_before_cpt_kept_what_a_proposal_adds_stays_the_persons() {
    let t = T::new();
    t.propose(codex(), "x");
    answer(&t, &t.queue()[0], "reject");
    // As an older cpt left it.
    let file = t.t.state.join("proposals.json");
    let mut kept: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    for p in kept["items"].as_array_mut().unwrap() {
        let p = p.as_object_mut().unwrap();
        p.remove("change");
        p.remove("turn");
    }
    fs::write(&file, kept.to_string()).unwrap();
    another_change(&t, 1);
    t.propose(codex(), "a better reason");
    assert!(t.tick().is_empty() && t.asked().is_empty());
    // What it did not hold is a rule's as it was.
    t.propose(entry("example.com"), "the manual is there");
    assert!(t.tick().len() == 1 && t.label().contains("example.com") && !t.label().contains("codex"));
}
