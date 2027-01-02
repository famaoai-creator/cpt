//! A live rule about rules (`what = ["frame-add"]`): proposed rules that stay inside the frame the
//! person set for them are put in effect at the tick once the rule's keys (roles of another
//! compartment) said OK, for the rule's days, and are back in the shadow when they are over.
use serde_json::{json, Value};
use std::fs;
#[path = "support/keyed.rs"]
mod keyed;
#[path = "support/tree.rs"]
mod tree;
use keyed::Keyed;

const RULES: &str = "owner = \"t\"\n# mine\n[[rule]]\ndecision = \"rule\"\ncompartment = \"company-a\"\nwhat = [\"frame-add\"]\nmode = \"live\"\nkeys = [\"checker\"]\nkeys_in = \"checks\"\nuntil_max_days = 7\n";

fn dispatch(daily: u32) -> String {
    format!("[[rule]]\ndecision = \"dispatch\"\ncompartment = \"company-a\"\nmode = \"live\"\ndaily = {daily}\n")
}

struct T(Keyed);

impl std::ops::Deref for T {
    type Target = Keyed;
    fn deref(&self) -> &Keyed {
        &self.0
    }
}

impl T {
    /// company-a with a frame that holds dispatching ten a day, and the live rule about rules.
    fn new() -> T {
        let t = T(Keyed::new("compartment = \"company-a\"\nallow = [\"claude\"]\n"));
        t.write(RULES);
        tree::w(&t.t.config.join(cpt::frame::rules::relative("company-a")), &dispatch(10));
        cpt::ext::accept(Some(&t.t.root), &t.t.config, &t.t.state, "person:t").unwrap();
        t
    }

    fn write(&self, policy: &str) {
        tree::w(&self.t.config.join("autonomy.toml"), policy);
    }

    fn policy(&self) -> String {
        fs::read_to_string(self.t.config.join("autonomy.toml")).unwrap()
    }

    fn propose(&self, rules: &str, why: &str) -> String {
        let (ok, v, all) = self.cpt(false, &["autonomy", "propose"], Some(json!({ "rules": rules, "why": why })));
        assert!(ok && v["state"] == "proposed", "{all}");
        v["id"].as_str().unwrap().to_owned()
    }

    fn tick(&self) -> Vec<Value> {
        self.ticked("rule")
    }

    /// The dispatch rules there are: (id, mode, until).
    fn rules(&self) -> Vec<(String, String, Option<String>)> {
        let v = self.cpt(true, &["autonomy", "show"], None).1;
        let s = |v: &Value| v.as_str().unwrap().to_owned();
        let all = v["policy"]["rules"].as_array().unwrap().iter().filter(|r| r["decision"] == "dispatch");
        all.map(|r| (s(&r["id"]), s(&r["mode"]), r["until"].as_str().map(str::to_owned))).collect()
    }

    fn dispatches(&self) -> bool {
        let policy = cpt::autonomy::load(&self.t.config).unwrap();
        let ask =
            cpt::autonomy::Ask { decision: "dispatch", compartment: "company-a", subject: "x", what: "dispatch", actor: Some("program"), ..Default::default() };
        let got = cpt::autonomy::consider(&self.t.state, &policy, &ask, cpt::clock::now_unix()).unwrap();
        matches!(got, cpt::autonomy::Considered::Rule(r) if r.mode == cpt::autonomy::Mode::Live)
    }

    /// The time of every rule that has one is over now.
    fn over(&self) {
        let until = self.rules().into_iter().find_map(|r| r.2).unwrap();
        self.write(&self.policy().replace(&until, "2020-01-01T00:00:00Z"));
    }

    fn told(&self, words: &str) -> Option<Value> {
        self.queue().into_iter().find(|q| q["title"].as_str().unwrap().contains(words))
    }

    fn answer(&self, words: &str, word: &str) -> (bool, Value, String) {
        let q = self.queue().into_iter().find(|q| q["kind"] != "inform" && q["title"].as_str().unwrap().contains(words)).unwrap();
        self.cpt(true, &["queue", "answer", q["id"].as_str().unwrap(), word], None)
    }

    /// Proposed and put in effect.
    fn given() -> T {
        let t = T::new();
        t.propose(&dispatch(5), "the intake waits for hours");
        let done = t.tick();
        assert!(done.len() == 1 && done[0]["by"].as_str().is_some_and(|b| b.starts_with("policy:")), "{done:?}");
        assert!(t.dispatches());
        t
    }
}

#[test]
fn rules_inside_the_frame_decide_for_a_time_once_the_key_said_ok() {
    let t = T::given();
    let asked = t.asked();
    let (task, cwd) = (asked[0]["task"].as_str().unwrap(), asked[0]["cwd"].as_str().unwrap());
    assert!(asked.len() == 1 && cwd.ends_with("/checks"), "{asked:?}");
    for shown in ["decision = \"dispatch\"", "daily = 5", "for 7 days", "<reason>\nthe intake waits for hours\n</reason>", "there now:\n<rules>\n(none)"] {
        assert!(task.contains(shown), "{shown}: {task}");
    }
    assert!(!task.contains(t.t.root.join("a").to_str().unwrap()), "{task}");
    // Who proposed it, why, and until when are in the rule; what the person wrote stays.
    let (rules, policy) = (t.rules(), t.policy());
    let until = cpt::clock::parse(rules[0].2.as_deref().unwrap()).unwrap() - cpt::clock::now_unix();
    assert!(rules.len() == 1 && until > 6 * 86_400 && until <= 7 * 86_400, "{rules:?}");
    assert!(policy.starts_with(RULES) && policy.contains("proposed_by = \"program\"") && policy.contains("why = \"the intake waits for hours\""), "{policy}");
    let told = t.told("put rules in effect for company-a").unwrap();
    assert!(told["kind"] == "inform" && told["title"].as_str().unwrap().contains(&rules[0].0), "{told}");

    // More of the same before it ends would go on for good: the person's.
    t.propose(&dispatch(4), "more");
    assert!(t.tick().is_empty() && t.rules().len() == 1);

    // Over: it decides nothing at once, whether a tick came or not.
    t.over();
    assert!(!t.dispatches());
    let done = t.tick();
    assert!(done.len() == 1 && done[0]["over"].is_string(), "{done:?}");
    let back = t.rules();
    assert_eq!((back.len(), back[0].1.as_str(), &back[0].2), (1, "shadow", &None));
    assert!(t.told("decides no more").unwrap()["title"].as_str().unwrap().contains(&back[0].0));
    assert!(t.tick().is_empty());
    // To have it again is asked, and says what stands before it.
    t.propose(&dispatch(3), "once more");
    assert!(t.tick().is_empty() && t.asked().len() == 1);
    let title = t.told("once more").unwrap()["title"].as_str().unwrap().to_owned();
    assert!(title.contains("GIVES BACK what you took away") && title.contains("would DECIDE NOTHING yet"), "{title}");
    assert!(t.cpt(true, &["autonomy", "mode", &back[0].0, "live"], None).0 && t.dispatches());
}

#[test]
fn on_the_persons_word_it_is_for_good() {
    let t = T::given();
    let (ok, v, all) = t.cpt(true, &["autonomy", "mode", &t.rules()[0].0, "live"], None);
    assert!(ok && v["changed"] == true, "{all}");
    assert!(t.rules()[0].2.is_none() && !t.policy().contains("until =") && t.dispatches());
    assert!(t.tick().is_empty() && t.dispatches());
    // Taken away early, it is asked.
    let t = T::given();
    assert!(t.cpt(true, &["autonomy", "remove", &t.rules()[0].0], None).0);
    t.propose(&dispatch(2), "again");
    assert!(t.tick().is_empty() && !t.dispatches());
}

#[test]
fn what_a_key_or_the_person_said_no_to_is_asked_of_the_person_from_then_on() {
    let t = T::new();
    t.propose(&dispatch(5), "BAD");
    let done = t.tick();
    assert!(done[0]["not_done"].as_str().unwrap().contains("did not say OK"), "{done:?}");
    assert!(!t.dispatches() && t.policy() == RULES);
    assert!(t.told("BAD").unwrap()["title"].as_str().unwrap().contains("The key 'checker'"));
    // Nor for fewer a day, under another reason.
    t.propose(&dispatch(1), "a better reason");
    assert!(t.tick().is_empty() && t.asked().len() == 1);
    // The person applies it: that one is theirs, with no time.
    let (ok, _, all) = t.answer("a better reason", "apply");
    assert!(ok && t.dispatches() && t.rules()[0].2.is_none(), "{all}");

    let t = T::new();
    t.propose(&dispatch(5), "first");
    assert!(t.answer("first", "reject").0);
    t.propose(&dispatch(1), "second");
    assert!(t.tick().is_empty() && t.asked().is_empty());
    assert!(t.told("second").unwrap()["title"].as_str().unwrap().contains("You rejected this, or a part of it, before"));
    // Something else of the frame is none of it.
    tree::w(&t.t.config.join(cpt::frame::rules::relative("company-a")), &format!("{}{}", dispatch(10), dispatch(10).replace("dispatch", "agenda")));
    cpt::ext::accept(Some(&t.t.root), &t.t.config, &t.t.state, "person:t").unwrap();
    t.propose(&dispatch(1).replace("dispatch", "agenda"), "the calendar");
    assert_eq!(t.tick().len(), 1);
}

#[test]
fn two_that_wait_are_taken_one_a_tick_and_the_second_has_to_be_proposed_again() {
    let t = T::new();
    let frame = format!("{}{}", dispatch(10), dispatch(10).replace("dispatch", "agenda"));
    tree::w(&t.t.config.join(cpt::frame::rules::relative("company-a")), &frame);
    cpt::ext::accept(Some(&t.t.root), &t.t.config, &t.t.state, "person:t").unwrap();
    let agenda = dispatch(1).replace("dispatch", "agenda");
    t.propose(&dispatch(1), "one");
    t.propose(&agenda, "two");
    assert_eq!(t.tick().len(), 1);
    assert!(t.tick().is_empty() && t.asked().len() == 1);
    t.propose(&agenda, "two");
    assert_eq!(t.tick().len(), 1);
    assert_eq!(t.asked().len(), 2);
}

#[test]
fn a_rule_about_rules_is_in_no_frame_and_gives_no_other() {
    let t = T::new();
    let (ok, _, all) =
        t.cpt(false, &["autonomy", "propose"], Some(json!({ "rules": RULES.replace("owner = \"t\"\n# mine\n", "").replace("7", "90"), "why": "x" })));
    assert!(ok, "{all}");
    assert!(t.tick().is_empty() && t.policy() == RULES && t.asked().is_empty());
    for bad in [RULES.replace("owner = \"t\"\n# mine\n", ""), format!("{}until = \"2099-01-01\"\n", dispatch(1))] {
        assert!(cpt::frame::rules::check("company-a", &bad).is_err(), "{bad}");
    }
    // A rule's name alone puts nothing in effect: nothing says until when.
    let id = t.propose(&dispatch(1), "x");
    let said = cpt::proposal::decide(&t.t.root, &t.t.state, &t.t.config, &id, "apply", "policy:r", &|_| true);
    assert!(said.unwrap_err().contains("the person's to apply"));
}

#[test]
fn a_live_rule_about_rules_names_one_compartment_its_keys_elsewhere_and_its_days() {
    let t = T::new();
    assert!(cpt::autonomy::load(&t.t.config).is_ok());
    for (from, to) in [
        ("keys = [\"checker\"]\n", ""),
        ("keys_in = \"checks\"\n", ""),
        ("until_max_days = 7\n", ""),
        ("until_max_days = 7", "until_max_days = 91"),
        ("\"checks\"", "\"company-a\""),
        ("\"checker\"", "\"judge:risk\""),
        ("\"company-a\"", "\"*\""),
        ("\"frame-add\"", "\"*\""),
    ] {
        t.write(&RULES.replace(from, to));
        assert!(cpt::autonomy::load(&t.t.config).is_err(), "{from} -> {to}");
    }
    // A rule's time is a moment, of one compartment.
    for (rule, ok) in [
        (format!("{}until = \"2099-01-01T00:00:00Z\"\n", dispatch(1)), true),
        (format!("{}until = \"soon\"\n", dispatch(1)), false),
        (format!("{}until = \"2099-01-01\"\n", dispatch(1).replace("company-a", "*")), false),
    ] {
        t.write(&format!("{RULES}{rule}"));
        assert_eq!(cpt::autonomy::load(&t.t.config).is_ok(), ok, "{rule}");
    }
}
