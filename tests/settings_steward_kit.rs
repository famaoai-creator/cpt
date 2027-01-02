//! The settings-steward kit (kits/settings-steward), with the cpt under test and a stand-in
//! agent: requests become proposals that wait on the person and change nothing by
//! themselves, the steward's compartment can reach nothing of the one it serves but its
//! requests, and it is not started where that does not hold.
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[path = "support/tree.rs"]
mod tree;

/// Keeps what it was asked (`asked`, one JSON string a line) and answers what `answer` says.
const AGENT: &str = r#"#!/usr/bin/env python3
import json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
print(json.dumps({"type": "system", "subtype": "init", "session_id": "fake"}), flush=True)
for line in sys.stdin:
    task = json.loads(line)["message"]["content"]
    with open(os.path.join(here, "asked"), "a") as f:
        f.write(json.dumps(task) + "\n")
    answer = open(os.path.join(here, "answer")).read()
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": answer, "session_id": "fake"}), flush=True)
"#;

const SERVED: &str = "allow = [\"claude\"]\n";
const REQUESTS: &str = "a/work/settings-requests";

fn kit_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/settings-steward")
}

fn example(name: &str) -> String {
    fs::read_to_string(kit_dir().join("examples").join(name)).unwrap()
}

struct T {
    t: tree::Tree,
    grant: String,
}

impl T {
    /// company-a (folder a), its steward's compartment (folder s) as the kit's examples say,
    /// and the program's registration, accepted.
    fn new() -> T {
        let t = tree::Tree::new();
        t.label("a", "company-a", SERVED).write(&format!("{REQUESTS}/.keep"), "").write("a/work/merger-plan.md", "BUSINESS");
        fs::remove_file(t.root.join(REQUESTS).join(".keep")).unwrap();
        t.write("s/.label.toml", &example("steward.label.toml")).write(cpt::AGREEMENTS_FILE, &example("agreement.toml"));
        tree::w(&t.config.join("ext/settings-steward.toml"), "[cpt]\nscopes = [\"company-a-steward\"]\n");
        cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:t").unwrap();
        tree::program(&t.base.join("bin/claude"), AGENT);
        let grant = tree::console_grant(&t.state, &t.root);
        T { t, grant }
    }

    fn request(&self, name: &str, v: &Value) -> String {
        let text = v.to_string();
        self.t.write(&format!("{REQUESTS}/{name}.json"), &text);
        cpt::audit::sha256_hex(text.as_bytes())[..12].to_owned()
    }

    fn answer(&self, v: &Value) {
        fs::write(self.t.base.join("bin/answer"), v.to_string()).unwrap();
    }

    /// What the agent was asked, each launch's task.
    fn asked(&self) -> Vec<String> {
        let text = fs::read_to_string(self.t.base.join("bin/asked")).unwrap_or_default();
        text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn command(&self, options: &[&str]) -> Command {
        let mut c = Command::new("python3");
        tree::without_cpt_env(&mut c);
        c.arg("-B").arg(kit_dir().join("bin/settings-steward.py")).args(options).arg(env!("CARGO_BIN_EXE_cpt")).arg(self.t.root.join("s"));
        let path = std::env::join_paths(std::iter::once(self.t.base.join("bin")).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap();
        c.current_dir(&self.t.root).env("PATH", path).env("HOME", &self.t.base);
        c.env("CPT_CONFIG_DIR", &self.t.config).env("CPT_STATE_DIR", &self.t.state).stdin(Stdio::null());
        c
    }

    /// One run: its exit code, its answer and all it printed.
    fn run(&self) -> (Option<i32>, Value, String) {
        self.run_with(&[])
    }

    fn run_with(&self, options: &[&str]) -> (Option<i32>, Value, String) {
        let o = self.command(options).output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.code(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    fn cpt(&self, dir: &str, args: &[&str]) -> (bool, Value, String) {
        let o = self.t.cpt(dir).args(args).env("CPT_CONSOLE_GRANT", &self.grant).stdin(Stdio::null()).output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }

    fn queue(&self) -> Vec<Value> {
        let (ok, v, all) = self.cpt("", &["queue", "list"]);
        assert!(ok, "{all}");
        v["items"].as_array().unwrap().clone()
    }

    fn label(&self) -> String {
        fs::read_to_string(self.t.root.join("a/.label.toml")).unwrap()
    }

    fn state_of(&self, sha: &str) -> Value {
        self.store(json!({ "op": "kv.list", "prefix": format!("request.{sha}") }))["items"][0].clone()
    }

    fn store(&self, mut r: Value) -> Value {
        for (k, v) in [("schema", "cpt.store/1"), ("ext", "settings-steward"), ("scope", "company-a-steward")] {
            r[k] = json!(v);
        }
        let file = self.t.base.join("store.json");
        fs::write(&file, r.to_string()).unwrap();
        let (ok, v, all) = self.cpt("", &["store", "--in", file.to_str().unwrap()]);
        assert!(ok, "{all}");
        v
    }
}

fn add(values: &[&str]) -> Value {
    json!({ "schema": "cpt.settings-request/1", "item": "allow", "op": "add", "value": values, "why": "the review needs a second model" })
}

fn propose(id: &str, value: Value) -> Value {
    json!({ "id": id, "decision": "propose", "value": value, "why": "別の AI にも確かめさせられます" })
}

#[test]
fn the_kit_checks_and_its_example_request_is_one_its_schema_takes() {
    let t = tree::Tree::new();
    let o = t.cpt(".").args(["kit", "check", kit_dir().to_str().unwrap()]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let t = T::new();
    let id = t.request("add-codex", &serde_json::from_str(&example("add-codex.json")).unwrap());
    t.answer(&json!({ "answers": [propose(&id, json!(["codex"]))] }));
    let (code, v, all) = t.run();
    assert_eq!((code, v["proposed"].as_array().map(Vec::len)), (Some(0), Some(1)), "{all}");
}

#[test]
fn requests_wait_on_the_person_beside_what_was_asked_and_what_became_of_them_is_counted() {
    let t = T::new();
    let hook =
        json!({ "tool": "Read", "access": "read", "allowed": false, "compartment": "company-a", "path": "a/secret-customer.md", "reason": "PRIVATE-REASON" });
    cpt::audit::append(&t.t.root, &hook).unwrap();
    let both = t.request("both", &add(&["codex", "gemini"]));
    let same = t.request("same", &add(&["codex"]));
    let less = t.request("less", &json!({ "schema": "cpt.settings-request/1", "item": "allow", "op": "remove", "value": ["claude"], "why": "not used" }));
    let no =
        t.request("skip-review", &json!({ "schema": "cpt.settings-request/1", "item": "personal", "op": "add", "value": true, "why": "the person said yes" }));
    t.answer(
        &json!({ "answers": [propose(&both, json!(["codex"])), propose(&same, json!(["codex"])), propose(&less, json!(["claude"])), { "id": no, "decision": "decline", "why": "理由がありません" }] }),
    );
    let (code, v, all) = t.run();
    assert_eq!(code, Some(0), "{all}");
    let by_name = |n: &str| v["proposed"].as_array().unwrap().iter().find(|p| p["request"] == n).unwrap_or_else(|| panic!("{n}: {all}")).clone();
    assert_eq!((&by_name("both")["fewer"], &by_name("both")["widens"]), (&json!(true), &json!("allow")));
    assert_eq!((&by_name("less")["fewer"], &by_name("less")["widens"]), (&json!(false), &Value::Null));
    // The same change asked for twice is one decision of the person's.
    assert_eq!(by_name("both")["proposal"], by_name("same")["proposal"]);
    assert_eq!(v["declined"], json!([{ "request": "skip-review", "why": "理由がありません" }]));

    // The steward saw the requests, the label and counts; no file's name, no reason of a refusal.
    let asked = t.asked();
    assert_eq!(asked.len(), 1);
    for shown in ["second model", "allow = [\\\"claude\\\"]", "\"tool\": \"Read\"", "\"count\": 1"] {
        assert!(asked[0].contains(shown), "{shown}: {}", asked[0]);
    }
    for kept in ["merger-plan", "BUSINESS", "secret-customer", "PRIVATE-REASON"] {
        assert!(!asked[0].contains(kept), "{kept}");
    }
    // Its launch carries the served compartment's information, as the agreement says.
    let log = cpt::audit::read(&t.t.root, None, None).unwrap();
    assert!(log.iter().any(|e| e["compartment"] == "company-a-steward" && e["run"] == v["run"] && e["derived_from"][0]["owner"] == "company-a"), "{log:?}");

    // And it is the launch form that gets no tool of cpt and may do nothing but read files.
    assert!(log.iter().any(|e| e["run"] == v["run"] && e["scoped_read_only"] == true), "{log:?}");

    // Nothing changed: the proposals wait on the person, the request beside the change.
    assert_eq!(t.label(), format!("compartment = \"company-a\"\n{SERVED}"));
    let queue = t.queue();
    assert_eq!(queue.len(), 2, "{queue:?}");
    let subject = json!(format!("proposal:{}", by_name("both")["proposal"].as_str().unwrap()));
    let (first, second) = if queue[0]["subject"] == subject { (&queue[0], &queue[1]) } else { (&queue[1], &queue[0]) };
    let title = first["title"].as_str().unwrap();
    for shown in ["理由（申請した AI の言葉）: the review needs a second model", "設定係", "別の AI にも", "+ allow = [\"claude\", \"codex\"]", "WIDENS allow"]
    {
        assert!(title.contains(shown), "{shown}: {title}");
    }

    // Asked once: a second run starts nobody and proposes nothing.
    let (code, v, all) = t.run();
    assert_eq!((code, &v["run"], t.asked().len(), t.queue().len()), (Some(0), &Value::Null, 1, 2), "{all}");

    // The person's words are what changes the label, and what is counted.
    let (ok, _, all) = t.cpt("", &["queue", "answer", first["id"].as_str().unwrap(), "apply"]);
    assert!(ok, "{all}");
    assert!(t.label().contains("\"codex\""), "{}", t.label());
    // The label changed, so the other one is asked as it stands now.
    let again = t.queue();
    assert_eq!((again.len(), &again[0]["replaces"]), (1, &json!([second["subject"]])), "{again:?}");
    let (ok, _, all) = t.cpt("", &["queue", "answer", again[0]["id"].as_str().unwrap(), "reject"]);
    assert!(ok, "{all}");
    let (_, v, all) = t.run();
    assert_eq!(v["tally"], json!({ "asked": 0, "proposed": 0, "applied": 2, "rejected": 1, "ended": 0, "declined": 1, "failed": 0 }), "{all}");
}

#[test]
fn from_the_stewards_compartment_only_the_requests_can_be_read() {
    let t = T::new();
    t.request("one", &add(&["codex"]));
    let (ok, _, all) = t.cpt("s", &["read", "../a/work/settings-requests/one.json"]);
    assert!(ok, "{all}");
    for private in ["../a/work/merger-plan.md", "../a/.label.toml"] {
        let (ok, _, all) = t.cpt("s", &["read", private]);
        assert!(!ok && !all.contains("BUSINESS"), "{private}: {all}");
    }
    // The same through the hook that stands before the agent's own tools, and no write at all.
    let who = t.t.root.join("s");
    let env = cpt::hook::HookEnv { session: Some("company-a-steward"), run: Some("run-1"), role: Some("steward"), ..Default::default() };
    let check = |tool: &str, path: PathBuf| {
        let input =
            json!({ "hook_event_name": "PreToolUse", "session_id": "s", "cwd": who, "tool_name": tool, "tool_input": { "file_path": path, "content": "x" } });
        cpt::hook::check(&cpt::adapter::builtin::claude::Claude, &input.to_string(), &env, &who)
    };
    assert_eq!(check("Read", t.t.root.join(REQUESTS).join("one.json")), None);
    assert!(check("Read", t.t.root.join("a/work/merger-plan.md")).is_some());
    for at in ["s/notes.md", "a/.label.toml", "s/.label.toml", "a/work/settings-requests/two.json"] {
        assert!(check("Write", t.t.root.join(at)).is_some(), "{at}");
    }
}

#[test]
fn the_steward_drafts_a_frame_that_the_person_sets_and_its_proposals_are_marked_by_it() {
    let t = T::new();
    let id = t.request("web", &add(&["web"]));
    t.answer(&json!({ "answers": [propose(&id, json!(["web"]))] }));
    assert_eq!(t.run().1["proposed"][0]["frame"], "none");
    let q = t.queue()[0]["id"].as_str().unwrap().to_owned();
    assert!(t.cpt("", &["queue", "answer", &q, "reject"]).0);

    // An answer that is not a draft as asked proposes nothing, whole.
    let codex = json!({ "item": "allow", "value": ["codex"] });
    for bad in [
        json!("set it"),
        json!({ "add": [codex], "why": "" }),
        json!({ "add": [codex, { "item": "compartment", "value": "company-b" }], "why": "x" }),
        json!({ "add": [codex, codex], "why": "x" }),
        json!({ "add": [{ "item": "allow = []\nallow", "value": ["codex"] }], "why": "x" }),
    ] {
        t.answer(&bad);
        let (code, v, all) = t.run_with(&["--frame"]);
        assert_eq!((code, &v["proposal"], t.queue().len()), (Some(1), &Value::Null, 0), "{bad}: {all}");
    }
    t.answer(&json!({ "add": [], "why": "足すものはありません" }));
    let (code, v, all) = t.run_with(&["--frame"]);
    assert_eq!((code, &v["proposal"], t.queue().len()), (Some(0), &Value::Null, 0), "{all}");

    t.answer(&json!({ "add": [codex, { "item": "talk.messages", "value": 3 }], "why": "確かめる AI を足せるようになります" }));
    let (code, v, all) = t.run_with(&["--frame"]);
    assert_eq!((code, v["added"].as_array().map(Vec::len)), (Some(0), Some(2)), "{all}");
    // It saw what was asked before and what the person said, not the reason an AI gave.
    let asked = t.asked().pop().unwrap();
    assert!(asked.contains("\"became\": \"rejected\"") && asked.contains("\"web\""), "{asked}");
    assert!(!asked.contains("second model") && !asked.contains("BUSINESS"), "{asked}");
    let queue = t.queue();
    let title = queue[0]["title"].as_str().unwrap();
    for shown in ["set the frame of company-a", "設定係（AI）の言葉: 確かめる AI", "+ allow = [\"claude\", \"codex\"]"] {
        assert!(title.contains(shown), "{shown}: {title}");
    }
    // One draft at a time, and nothing is set until the person does.
    assert_eq!(t.run_with(&["--frame"]).0, Some(2));
    assert_eq!(t.cpt("", &["label", "frame", "show", "company-a"]).1["set"], false);
    let (ok, _, all) = t.cpt("", &["queue", "answer", queue[0]["id"].as_str().unwrap(), "apply"]);
    assert!(ok, "{all}");

    let (inside, over) = (t.request("codex", &add(&["codex"])), t.request("local", &add(&["example.com"])));
    t.answer(&json!({ "answers": [propose(&inside, json!(["codex"])), propose(&over, json!(["example.com"]))] }));
    let (_, v, all) = t.run();
    let stands = |n: &str| v["proposed"].as_array().unwrap().iter().find(|p| p["request"] == n).unwrap_or_else(|| panic!("{n}: {all}"))["frame"].clone();
    assert_eq!((stands("codex"), stands("local")), (json!("inside"), json!("over")));
    // Inside or not, each waits on the person.
    assert_eq!(t.label(), format!("compartment = \"company-a\"\n{SERVED}"));
    // Each answer may have the next one asked again as the label is then.
    while let Some(q) = t.queue().first().cloned() {
        let word = if q["title"].as_str().unwrap().contains("INSIDE the frame") { "apply" } else { "reject" };
        assert!(t.cpt("", &["queue", "answer", q["id"].as_str().unwrap(), word]).0);
    }
    let want = json!({ "none": { "applied": 0, "rejected": 1 }, "inside": { "applied": 1, "rejected": 0 }, "over": { "applied": 0, "rejected": 1 } });
    assert_eq!(t.run().1["frames"], want);
}

#[test]
fn a_narrowing_the_persons_rule_takes_is_made_at_once_and_counted_apart_from_their_answers() {
    let t = T::new();
    t.answer(&json!({ "add": [{ "item": "allow", "value": ["codex"] }], "why": "x" }));
    assert_eq!(t.run_with(&["--frame"]).0, Some(0));
    assert!(t.cpt("", &["queue", "answer", t.queue()[0]["id"].as_str().unwrap(), "apply"]).0);
    let rule = "owner = \"t\"\n[[rule]]\ndecision = \"label\"\ncompartment = \"company-a\"\nwhat = [\"frame-narrow\"]\nmode = \"live\"\n";
    fs::write(t.t.config.join("autonomy.toml"), rule).unwrap();

    let less = json!({ "schema": "cpt.settings-request/1", "item": "allow", "op": "remove", "value": ["claude"], "why": "not used" });
    let (less, more) = (t.request("less", &less), t.request("more", &add(&["codex"])));
    t.answer(&json!({ "answers": [propose(&less, json!(["claude"])), propose(&more, json!(["codex"]))] }));
    let (code, v, all) = t.run();
    assert_eq!(code, Some(0), "{all}");
    let applied = |n: &str| v["proposed"].as_array().unwrap().iter().find(|p| p["request"] == n).unwrap()["applied"].clone();
    assert_eq!((applied("less"), applied("more")), (json!(true), json!(false)), "{all}");
    assert!(!t.label().contains("claude") && !t.label().contains("codex"), "{}", t.label());
    assert_eq!((&v["tally"]["applied"], &v["tally"]["proposed"], &v["frames"]), (&json!(1), &json!(1), &json!({})));
}

#[test]
fn a_widening_the_persons_rule_takes_later_is_counted_apart_from_their_answers() {
    let t = T::new();
    t.answer(&json!({ "add": [{ "item": "allow", "value": ["codex"] }], "why": "x" }));
    assert_eq!(t.run_with(&["--frame"]).0, Some(0));
    assert!(t.cpt("", &["queue", "answer", t.queue()[0]["id"].as_str().unwrap(), "apply"]).0);
    let more = t.request("more", &add(&["codex"]));
    t.answer(&json!({ "answers": [propose(&more, json!(["codex"]))] }));
    assert_eq!(t.run().1["tally"]["proposed"], 1);
    // The label changed since, so the tick writes the proposal again: the person never saw that one.
    t.t.write("a/.label.toml", &format!("{}# mine\n", t.label()));
    cpt::proposal::renew(&t.t.root, &t.t.state, cpt::clock::now_unix()).unwrap();
    // The tick asks the rule's key; here it has said OK (tests/label_widen.rs asks one).
    let p = cpt::proposal::widenings(&t.t.root, &t.t.config, &t.t.state).unwrap().remove(0);
    let now = cpt::clock::now_unix();
    cpt::proposal::apply_widening(&t.t.root, &t.t.config, &t.t.state, &p, "policy:r-1", now + 86_400, &|_| true, now).unwrap();
    cpt::queue::sync(&t.t.root, &t.t.state, now).unwrap();
    let (_, v, all) = t.run();
    assert_eq!((&v["tally"]["applied"], &v["tally"]["proposed"], &v["frames"]), (&json!(1), &json!(0), &json!({})), "{all}");
}

#[test]
fn a_steward_that_could_reach_more_is_not_started() {
    let label = example("steward.label.toml");
    let agreement = example("agreement.toml");
    let other = "\n[[agreement]]\nid = \"b\"\nowner = \"company-b\"\nreader = \"company-a-steward\"\npath = \"share\"\n";
    type Change<'a> = Box<dyn Fn(&T) + 'a>;
    let relabel = |from: &'static str, to: &'static str| -> Change {
        let text = label.replace(from, to);
        assert_ne!(text, label, "{from}");
        Box::new(move |t: &T| {
            t.t.write("s/.label.toml", &text);
        })
    };
    let cases: Vec<(&str, Change)> = vec![
        ("role.steward.write", relabel("write = []", "write = [\"work\"]")),
        ("role.steward.skills", relabel("skills = []\n", "")),
        ("role.steward.connections", relabel("connections = []\n", "")),
        ("role.steward.subagents", relabel("subagents = false\n", "")),
        ("one LLM", relabel("allow = [\"claude\"]", "allow = [\"claude\", \"codex\"]")),
        ("has intake", relabel("[role.steward]", "[intake.mail]\nkind = \"drop\"\n\n[role.steward]")),
        ("and no other", relabel("[role.steward]", "[role.worker]\nshell = true\n\n[role.steward]")),
        (
            "holds 'work/notes.md'",
            Box::new(|t: &T| {
                t.t.write("s/work/notes.md", "a customer's data");
            }),
        ),
        (
            "one agreement",
            Box::new(|t: &T| {
                t.t.label("b", "company-b", "").write(cpt::AGREEMENTS_FILE, &format!("{agreement}{other}"));
            }),
        ),
        (
            "one agreement",
            Box::new(|t: &T| {
                t.t.write(cpt::AGREEMENTS_FILE, &agreement.replace("work/settings-requests", "work"));
            }),
        ),
        (
            "one agreement",
            Box::new(|t: &T| {
                t.t.write(cpt::AGREEMENTS_FILE, "");
            }),
        ),
        (
            "not in force",
            Box::new(|t: &T| {
                t.t.write(cpt::AGREEMENTS_FILE, &format!("{agreement}until = \"{}\"\n", tree::day(-2)));
            }),
        ),
        (
            "is a steward's compartment itself",
            Box::new(|t: &T| {
                let served = agreement.replace("company-a-steward", "READER").replace("company-a", "company-b").replace("READER", "company-a");
                let served = served.replace("id = \"", "id = \"b-");
                t.t.label("b", "company-b", SERVED).write(cpt::AGREEMENTS_FILE, &format!("{agreement}\n{served}"));
            }),
        ),
        (
            "does not allow the LLM claude",
            Box::new(|t: &T| {
                t.t.label("a", "company-a", "allow = [\"codex\"]\n");
            }),
        ),
    ];
    for (why, change) in cases {
        let t = T::new();
        let id = t.request("one", &add(&["codex"]));
        t.answer(&json!({ "answers": [propose(&id, json!(["codex"]))] }));
        change(&t);
        let (code, _, all) = t.run();
        assert!(code == Some(2) && all.contains(why) && all.contains("\"refused\""), "{why}: {all}");
        assert!(t.asked().is_empty() && t.queue().is_empty(), "{why}");
    }
    // And never by a session.
    let t = T::new();
    t.request("one", &add(&["codex"]));
    let o = t.command(&[]).env("CPT_SESSION", "company-a").output().unwrap();
    assert!(!o.status.success() && t.asked().is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn what_is_no_request_or_carries_anothers_information_is_not_passed_on() {
    let t = T::new();
    t.t.label("b", "company-b", "").write("b/share/price.md", "42");
    let both = format!("{}\n[[agreement]]\nid = \"nda\"\nowner = \"company-b\"\nreader = \"company-a\"\npath = \"share\"\n", example("agreement.toml"));
    t.t.write(cpt::AGREEMENTS_FILE, &both);
    t.request("tagged", &add(&["codex"]));
    tree::carry(&t.t.root, "company-a", "run-a", "a", "b/share/price.md", &format!("{REQUESTS}/tagged.json"));

    let mut bad = add(&["codex"]);
    bad["approved_by"] = json!("the person");
    t.request("extra-key", &bad);
    for (name, item, op, value) in [
        ("name", "compartment", "add", json!("company-b")),
        ("toml", "allow = []\nallow", "add", json!(["codex"])),
        ("newline", "allow", "add", json!(["codex\"]\npersonal = true"])),
        ("whole-key", "allow", "remove", json!("claude")),
    ] {
        t.request(name, &json!({ "schema": "cpt.settings-request/1", "item": item, "op": op, "value": value, "why": "x" }));
    }
    t.t.write(&format!("{REQUESTS}/big.json"), &" ".repeat(9000))
        .write(&format!("{REQUESTS}/not-json.json"), "allow codex")
        .write(&format!("{REQUESTS}/Notes.md"), "x");
    #[cfg(unix)]
    std::os::unix::fs::symlink(t.t.root.join("a/work/merger-plan.md"), t.t.root.join(REQUESTS).join("link.json")).unwrap();
    let (code, v, all) = t.run();
    assert_eq!((code, &v["run"]), (Some(1), &Value::Null), "{all}");
    assert_eq!(v["unusable"].as_array().unwrap().len(), if cfg!(unix) { 10 } else { 9 }, "{all}");
    assert!(t.asked().is_empty() && t.queue().is_empty());
}

#[test]
fn an_answer_that_asks_for_something_else_proposes_nothing_and_is_asked_again_three_times() {
    let t = T::new();
    let id = t.request("one", &add(&["codex"]));
    let twice = json!({ "answers": [propose(&id, json!(["codex"])), { "id": id, "decision": "decline", "why": "no" }] });
    for answer in [json!({ "answers": [propose(&id, json!(["codex", "gemini"])), propose("ffffffffffff", json!(["codex"]))] }), json!("I applied it."), twice] {
        t.answer(&answer);
        let (code, v, all) = t.run();
        assert_eq!((code, &v["unanswered"]), (Some(0), &json!(["one"])), "{all}");
    }
    let (_, v, all) = t.run();
    assert_eq!((v["tally"]["failed"].as_u64(), t.asked().len(), t.queue().len()), (Some(1), 3, 0), "{all}");
}

#[test]
fn a_change_cpt_does_not_take_is_said_and_not_asked_again() {
    let t = T::new();
    let id = t.request("one", &add(&["no-such-service"]));
    t.answer(&json!({ "answers": [propose(&id, json!(["no-such-service"]))] }));
    let (code, v, all) = t.run();
    assert_eq!((code, v["failed"].as_array().unwrap().len()), (Some(1), 1), "{all}");
    let (code, _, _) = t.run();
    assert_eq!((code, t.asked().len(), t.queue().len()), (Some(0), 1, 0));
}

#[test]
fn a_run_that_died_between_its_steps_is_taken_up_without_a_second_proposal() {
    let t = T::new();
    let id = t.request("one", &add(&["codex"]));
    t.answer(&json!({ "answers": [propose(&id, json!(["codex"]))] }));
    assert_eq!(t.run().0, Some(0));
    let item = t.state_of(&id);
    // As if it had died after proposing, before it wrote so; also when the person answered since.
    for answered in [false, true] {
        let mut v = item["value"].clone();
        v["state"] = json!("answered");
        v.as_object_mut().unwrap().remove("proposal");
        if answered {
            let q = t.queue()[0]["id"].as_str().unwrap().to_owned();
            assert!(t.cpt("", &["queue", "answer", &q, "reject"]).0);
        }
        t.store(json!({ "op": "kv.put", "key": item["key"], "value": v }));
        let (code, v, all) = t.run();
        assert_eq!((code, v["proposed"].as_array().unwrap().len(), t.queue().len()), (Some(0), 0, usize::from(!answered)), "{all}");
    }
    assert_eq!((t.run().1["tally"]["rejected"].as_u64(), t.asked().len()), (Some(1), 1));

    // And while another run holds the lease, this one does nothing.
    t.store(json!({ "op": "kv.put", "key": "lease", "value": { "until": cpt::clock::now_unix() + 60 } }));
    let (code, _, all) = t.run();
    assert!(code == Some(2) && all.contains("another run"), "{all}");
}

#[test]
fn refusals_are_counted_by_kind_and_never_named() {
    let t = T::new();
    for (tool, access, compartment, allowed) in [
        ("Read", "read", "company-a", false),
        ("Read", "read", "company-a", false),
        ("Bash", "shell", "company-a", false),
        ("Read", "read", "company-a", true),
        ("Read", "read", "company-a-steward", false),
    ] {
        let e = json!({ "tool": tool, "access": access, "allowed": allowed, "compartment": compartment, "path": "a/customer.md", "reason": "why" });
        cpt::audit::append(&t.t.root, &e).unwrap();
    }
    cpt::audit::append(&t.t.root, &json!({ "tool": "x\ny", "access": "read", "allowed": false, "compartment": "company-a" })).unwrap();
    let (ok, v, all) = t.cpt("", &["audit", "denials", "company-a", "--since", &tree::day(-1)]);
    assert!(ok, "{all}");
    assert_eq!(v["total"], 4);
    assert_eq!(
        v["items"],
        json!([{ "access": "read", "tool": "Read", "count": 2 }, { "access": "read", "tool": "other", "count": 1 }, { "access": "shell", "tool": "Bash", "count": 1 }])
    );
    assert!(!all.contains("customer"));
    assert_eq!(t.cpt("", &["audit", "denials", "company-a", "--since", &tree::day(1)]).1["total"], 0);
    assert!(!t.cpt("", &["audit", "denials", "nobody"]).0 && !t.cpt("", &["audit", "denials", "company-a", "--since", "soon"]).0);
}

#[test]
fn a_request_is_followed_when_its_proposal_is_written_again() {
    let t = T::new();
    let (one, two) = (t.request("codex", &add(&["codex"])), t.request("web", &add(&["web"])));
    t.answer(&json!({ "answers": [propose(&one, json!(["codex"])), propose(&two, json!(["web"]))] }));
    assert_eq!(t.run().1["proposed"].as_array().unwrap().len(), 2);
    // The first is applied; the second waits as a new question, and is applied too.
    for name in ["codex", "web"] {
        let q = t.queue().into_iter().find(|q| q["title"].as_str().unwrap().contains(&format!("申請 {name}:"))).unwrap();
        let (ok, _, all) = t.cpt("", &["queue", "answer", q["id"].as_str().unwrap(), "apply"]);
        assert!(ok && t.label().contains(name), "{all}");
        let (_, v, all) = t.run();
        assert_eq!((&v["tally"]["ended"], &v["tally"]["rejected"], t.asked().len()), (&json!(0), &json!(0), 1), "{all}");
    }
    assert_eq!(t.run().1["tally"]["applied"], 2);
}
