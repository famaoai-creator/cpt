//! `cpt label frame`: a compartment's frame is proposed by a program, read and set by the
//! person alone, and marks the changes of the label that wait on them. It applies nothing.
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
#[path = "support/tree.rs"]
mod tree;

const LABEL: &str = "compartment = \"company-a\"\nallow = [\"claude\"]\n";

struct T {
    t: tree::Tree,
    grant: String,
}

impl T {
    fn new() -> T {
        let t = tree::Tree::new();
        t.write("a/.label.toml", LABEL);
        cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:t").unwrap();
        let grant = tree::console_grant(&t.state, &t.root);
        T { t, grant }
    }

    /// `cpt args` with `input`, as the person at the console (`person`) or as a program.
    fn cpt(&self, person: bool, args: &[&str], input: Option<&Value>) -> (bool, Value, String) {
        let mut c = self.t.cpt("");
        c.args(args).stdin(Stdio::null());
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

    fn file(&self) -> PathBuf {
        self.t.config.join(cpt::frame::relative("company-a"))
    }

    /// The open question about the one proposal there is: its id and its title.
    fn question(&self) -> (String, String) {
        let (_, v, all) = self.cpt(true, &["queue", "list"], None);
        let items = v["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "{all}");
        (items[0]["id"].as_str().unwrap().into(), items[0]["title"].as_str().unwrap().into())
    }

    fn propose(&self, merge: &str) -> String {
        let (ok, _, all) = self.cpt(false, &["label", "frame", "propose", "company-a"], Some(&json!({ "merge": merge, "why": "often asked" })));
        assert!(ok, "{all}");
        self.question().0
    }

    fn set(&self, merge: &str) {
        let q = self.propose(merge);
        let (ok, _, all) = self.cpt(true, &["queue", "answer", &q, "apply"], None);
        assert!(ok, "{all}");
    }

    fn verdict(&self, edit: Value) -> Value {
        let (ok, v, all) = self.cpt(false, &["label", "check", "company-a"], Some(&edit));
        assert!(ok && v["ok"] == true, "{all}");
        v["frame"].clone()
    }
}

#[test]
fn a_program_proposes_a_frame_and_the_person_reads_what_it_adds_and_sets_it() {
    let t = T::new();
    assert_eq!(t.verdict(json!({ "merge": "allow = [\"codex\"]" })), json!({ "verdict": "none" }));
    let q = t.propose("allow = [\"codex\"]\ntalk.messages = 3");
    let title = t.question().1;
    for shown in ["set the frame of company-a", "without asking you", "+ allow = [\"claude\", \"codex\"]", "messages = 3", "proposed by program: often asked"] {
        assert!(title.contains(shown), "{shown}: {title}");
    }
    // It waits, and counts for nothing: no file, and the program's own word is refused.
    assert!(!t.file().exists());
    assert!(!t.cpt(false, &["queue", "answer", &q, "apply"], None).0);
    let (ok, _, all) = t.cpt(true, &["queue", "answer", &q, "apply"], None);
    assert!(ok, "{all}");

    let (_, v, all) = t.cpt(false, &["label", "frame", "show", "company-a"], None);
    assert_eq!((&v["set"], &v["error"], &v["past"]), (&json!(true), &Value::Null, &Value::Null), "{all}");
    assert!(v["beyond"].as_array().unwrap().iter().any(|l| l == "+ allow = [\"claude\", \"codex\"]"), "{all}");
    // The label is as it was, and the operator's files stand accepted.
    assert_eq!(fs::read_to_string(t.t.root.join("a/.label.toml")).unwrap(), LABEL);
    assert!(cpt::ext::preview(&t.t.config, &t.t.state).unwrap().accepted);

    assert_eq!(t.verdict(json!({ "merge": "allow = [\"codex\"]" })), json!({ "verdict": "inside" }));
    assert_eq!(t.verdict(json!({ "merge": "allow = [\"web\"]" })), json!({ "verdict": "over", "why": "allow" }));
    assert_eq!(t.verdict(json!({ "remove": [{ "path": ["allow"], "entry": "claude" }] })), json!({ "verdict": "narrows" }));
}

#[test]
fn a_waiting_change_says_how_it_stands_and_is_applied_by_the_person_alone_either_way() {
    for (add, shown) in [("codex", "WIDENS allow, INSIDE the frame you set"), ("web", "WIDENS allow, OVER the frame you set (allow)")] {
        let t = T::new();
        t.set("allow = [\"codex\"]");
        // A rule that narrows labels does not come to widen them by the frame.
        tree::w(&t.t.config.join("autonomy.toml"), "owner = \"t\"\n[[rule]]\ndecision = \"label\"\ncompartment = \"*\"\nmode = \"live\"\n");
        let edit = json!({ "merge": format!("allow = [\"{add}\"]"), "why": "x" });
        assert!(!t.cpt(false, &["label", "edit", "company-a"], Some(&edit)).0, "{add}");
        assert!(t.cpt(false, &["label", "propose", "company-a"], Some(&edit)).0);
        let (q, title) = t.question();
        assert!(title.contains(shown), "{title}");
        assert!(!t.cpt(false, &["queue", "answer", &q, "apply"], None).0);
        assert_eq!(fs::read_to_string(t.t.root.join("a/.label.toml")).unwrap(), LABEL);
        assert!(t.cpt(true, &["queue", "answer", &q, "apply"], None).0);
    }
}

#[test]
fn a_frame_the_person_did_not_accept_as_it_is_holds_nothing() {
    let t = T::new();
    t.set("allow = [\"codex\"]");
    let inside = json!({ "merge": "allow = [\"codex\"]" });
    // A program may write the file, as any of the operator's; it waits for the person.
    let wide = "compartment = \"company-a\"\nallow = [\"claude\", \"codex\", \"web\"]\n";
    let file = cpt::frame::relative("company-a");
    cpt::ext::config_put(Some(&t.t.root), &t.t.config, &t.t.state, &file, wide, None, "program").unwrap();
    let v = t.verdict(inside.clone());
    assert!(v["verdict"] == "unusable" && v["why"].as_str().unwrap().contains("not accepted"), "{v}");
    assert_eq!(t.cpt(false, &["label", "frame", "show", "company-a"], None).1["set"], false);
    // No rule accepts it, and what is no label of that compartment is not written there.
    assert!(cpt::ext::rule_may_accept(&file).is_err() && cpt::ext::guards(&file));
    for bad in ["allow = [\"claude\"]\n", "compartment = \"company-b\"\n", "compartment = \"company-a\"\nalow = []\n"] {
        assert!(cpt::ext::config_put(Some(&t.t.root), &t.t.config, &t.t.state, &file, bad, None, "program").is_err(), "{bad}");
    }
    cpt::ext::accept(Some(&t.t.root), &t.t.config, &t.t.state, "person:t").unwrap();
    assert_eq!(t.verdict(inside.clone()), json!({ "verdict": "inside" }));
    // Taken away is not lifted, until the person accepts that.
    fs::remove_file(t.file()).unwrap();
    assert_eq!(t.verdict(inside.clone())["verdict"], "unusable");
    cpt::ext::accept(Some(&t.t.root), &t.t.config, &t.t.state, "person:t").unwrap();
    assert_eq!(t.verdict(inside.clone()), json!({ "verdict": "none" }));
    t.set("allow = [\"codex\"]");
    // Accepted, and broken by hand since, or a link: none of it counts.
    fs::write(t.file(), "allow = [").unwrap();
    assert_eq!(t.verdict(inside.clone())["verdict"], "unusable");
    #[cfg(unix)]
    {
        let real = t.t.base.join("frame.toml");
        fs::write(&real, wide).unwrap();
        fs::remove_file(t.file()).unwrap();
        std::os::unix::fs::symlink(&real, t.file()).unwrap();
        assert_eq!(t.verdict(inside)["verdict"], "unusable");
    }
}

#[test]
fn a_frame_that_is_there_at_first_use_waits_for_the_person_too() {
    let t = T::new();
    fs::remove_file(t.t.state.join("ext/accepted.json")).unwrap();
    tree::w(&t.file(), "compartment = \"company-a\"\nallow = [\"claude\", \"codex\"]\n");
    let standing = cpt::ext::standing(Some(&t.t.root), &t.t.config, &t.t.state).unwrap();
    assert!(!standing.accepted && standing.added == [cpt::frame::relative("company-a")], "{standing:?}");
    assert_eq!(t.verdict(json!({ "merge": "allow = [\"codex\"]" }))["verdict"], "unusable");
}

#[test]
fn a_frame_is_set_only_beside_the_label_and_the_frame_it_was_read_with() {
    // The person took an LLM away while the proposal waited: the same frame would now let it
    // come back.
    let t = T::new();
    let q = t.propose("allow = [\"codex\"]");
    t.t.write("a/.label.toml", "compartment = \"company-a\"\nallow = []\n");
    assert!(t.question().1.contains("changed since"), "{}", t.question().1);
    let (ok, _, all) = t.cpt(true, &["queue", "answer", &q, "apply"], None);
    assert!(!ok && all.contains("changed since"), "{all}");
    assert!(!t.file().exists());

    let t = T::new();
    let q = t.propose("allow = [\"codex\"]");
    cpt::ext::config_put(Some(&t.t.root), &t.t.config, &t.t.state, &cpt::frame::relative("company-a"), LABEL, None, "program").unwrap();
    assert!(!t.cpt(true, &["queue", "answer", &q, "apply"], None).0);
    assert_eq!(fs::read_to_string(t.file()).unwrap(), LABEL);
}

#[test]
fn what_is_no_frame_is_not_proposed_nor_from_a_session() {
    let t = T::new();
    let propose = |v: Value| t.cpt(false, &["label", "frame", "propose", "company-a"], Some(&v));
    for (v, why) in [
        (json!({ "text": "compartment = \"company-a\"\nallow = []\n", "why": "x" }), "does not hold the label as it is (allow)"),
        (json!({ "merge": "allow = [\"no-such\"]", "why": "x" }), "not defined"),
        (json!({ "merge": "allow = [\"codex\"]", "why": "" }), "why"),
        (json!({ "merge": "allow = [\"codex\"]", "why": "x\ny" }), "one line"),
        (json!({ "merge": "compartment = \"company-b\"", "why": "x" }), "conflicts"),
    ] {
        let (ok, _, all) = propose(v);
        assert!(!ok && all.contains(why), "{why}: {all}");
    }
    let o = t.t.cpt("").args(["label", "frame", "show", "company-a"]).env("CPT_SESSION", "company-a").stdin(Stdio::null()).output().unwrap();
    assert!(!o.status.success());
    // At most three wait at once.
    for n in 1..=4 {
        let (ok, _, all) = propose(json!({ "merge": format!("talk.messages = {n}"), "why": "x" }));
        assert_eq!(ok, n <= 3, "{all}");
    }
}

#[test]
fn the_gate_keeps_a_frame_from_being_written_by_an_apply_too() {
    let t = T::new();
    let forbid = "@reason(\"frames are fixed\")\nforbid (principal, action == Cpt::Action::\"config\", resource) when { context.file like \"controls/*\" };\n";
    tree::w(&t.t.config.join("gate.cedar"), forbid);
    cpt::ext::accept(Some(&t.t.root), &t.t.config, &t.t.state, "person:t").unwrap();
    let q = t.propose("allow = [\"codex\"]");
    let (ok, _, all) = t.cpt(true, &["queue", "answer", &q, "apply"], None);
    assert!(!ok && all.contains("frames are fixed") && !t.file().exists(), "{all}");
}

#[test]
fn what_the_person_took_away_is_asked_until_they_set_the_frame_again() {
    let codex = json!({ "merge": "allow = [\"codex\"]", "why": "x" });
    let gone = json!({ "verdict": "taken", "why": "allow \"codex\"" });
    for by_hand in [false, true] {
        let t = T::new();
        t.set("allow = [\"codex\", \"web\"]");
        assert!(t.cpt(true, &["label", "edit", "company-a"], Some(&codex)).0);
        if by_hand {
            t.t.write("a/.label.toml", LABEL);
        } else {
            let remove = json!({ "remove": [{ "path": ["allow"], "entry": "codex" }] });
            assert!(t.cpt(true, &["label", "edit", "company-a"], Some(&remove)).0);
        }
        assert_eq!(t.verdict(json!({ "merge": "allow = [\"codex\"]" })), gone, "{by_hand}");
        assert_eq!(t.verdict(json!({ "merge": "allow = [\"web\"]" })), json!({ "verdict": "inside" }));
        assert_eq!(t.cpt(false, &["label", "frame", "show", "company-a"], None).1["asked"], json!(["allow \"codex\""]));
        assert!(t.cpt(false, &["label", "propose", "company-a"], Some(&codex)).0);
        let (q, title) = t.question();
        assert!(title.contains("GIVES BACK what you took away (allow \"codex\")"), "{title}");
        assert!(t.cpt(true, &["queue", "answer", &q, "reject"], None).0);
        // The same frame, read again and set again, is how it comes to be delegated again.
        t.set("allow = [\"codex\", \"web\"]");
        assert_eq!(t.verdict(json!({ "merge": "allow = [\"codex\"]" })), json!({ "verdict": "inside" }));
    }
}

#[test]
fn a_frame_without_the_record_of_what_was_taken_away_is_not_used() {
    let t = T::new();
    t.set("allow = [\"codex\"]");
    let kept = t.t.root.join(cpt::audit::AUDIT_DIR).join("label/company-a.taken.json");
    for broken in [Some("{"), None] {
        match broken {
            Some(text) => fs::write(&kept, text).unwrap(),
            None => fs::remove_file(&kept).unwrap(),
        }
        assert_eq!(t.verdict(json!({ "merge": "allow = [\"codex\"]" }))["verdict"], "unusable");
        // The label itself is still the person's to change.
        assert!(t.cpt(true, &["label", "edit", "company-a"], Some(&json!({ "merge": "talk.messages = 2" }))).0);
    }
}

#[test]
fn a_rule_in_the_shadow_is_compared_with_the_persons_answer_and_decides_nothing() {
    let t = T::new();
    t.set("allow = [\"codex\"]");
    let rule = |mode: &str| {
        format!("owner = \"t\"\n[[rule]]\ndecision = \"label\"\ncompartment = \"company-a\"\nwhat = [\"frame-narrow\", \"frame-widen\"]\nmode = \"{mode}\"\n")
    };
    let policy = t.t.config.join("autonomy.toml");
    tree::w(&policy, &rule("live"));
    let (ok, _, all) = t.cpt(true, &["autonomy", "show"], None);
    assert!(!ok && all.contains("in the shadow only so far"), "{all}");
    tree::w(&policy, &rule("shadow"));

    let kept = || -> Vec<Value> {
        let text = fs::read_to_string(t.t.state.join("autonomy/decided.json")).unwrap_or("[]".into());
        serde_json::from_str::<Vec<Value>>(&text).unwrap().iter().map(|d| json!([d["what"], d["mode"], d["agreed"]])).collect()
    };
    let mut want: Vec<Value> = Vec::new();
    for (edit, op, word) in [
        (json!({ "merge": "allow = [\"web\"]", "why": "x" }), None, "reject"),
        (json!({ "merge": "allow = [\"codex\"]", "why": "x" }), Some("frame-widen"), "apply"),
        (json!({ "remove": [{ "path": ["allow"], "entry": "claude" }], "why": "x" }), Some("frame-narrow"), "reject"),
    ] {
        let before = fs::read_to_string(t.t.root.join("a/.label.toml")).unwrap();
        assert!(t.cpt(false, &["label", "propose", "company-a"], Some(&edit)).0);
        if let Some(op) = op {
            want.push(json!([op, "shadow", null]));
        }
        assert_eq!(kept(), want);
        // It waits on the person as if there were no rule.
        assert_eq!(fs::read_to_string(t.t.root.join("a/.label.toml")).unwrap(), before);
        let q = t.question().0;
        assert!(!t.cpt(false, &["queue", "answer", &q, "apply"], None).0);
        assert!(t.cpt(true, &["queue", "answer", &q, word], None).0);
        if op.is_some() {
            want.last_mut().unwrap()[2] = json!(word == "apply");
        }
        assert_eq!(kept(), want);
    }
}
