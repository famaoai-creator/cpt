//! What tools outside the compartments (Kyberion) may do: follow the log, stop a launch,
//! refuse through the operator's gate, tell a session something with what it carries.
use cpt::*;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
#[path = "support/tree.rs"]
mod tree;

struct Tree {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    tmp: PathBuf,
}

impl Tree {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("work");
        let t = Tree { _tmp: tmp, root, tmp: base };
        t.w(ROOT_FILE, "");
        t.w("a/.label.toml", "compartment = \"company-a\"\n");
        t.w("a/to-b/price.md", "A's prices");
        t.w("b/.label.toml", "compartment = \"company-b\"\nallow = [\"claude\"]\n\n[role.reader]\nwrite = []\nshell = false\n");
        t.w("c/.label.toml", "compartment = \"company-c\"\n");
        t.w(AGREEMENTS_FILE, "[[agreement]]\nid = \"nda-ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"to-b\"\n");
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
    fn start(&self, run: &str, pid: u32, more: Value) {
        let Value::Object(m) = more else { panic!() };
        life::start_with(&self.root, &CompartmentId::new("company-b").unwrap(), run, "claude", pid, m).unwrap();
    }
    /// One call in launch `run` of company-b; `Some(reason)` if refused.
    fn call(&self, run: &str, role: Option<&str>, tool: &str, input: Value) -> Option<String> {
        let payload = json!({ "cwd": self.p("b"), "session_id": format!("c-{run}"), "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": input });
        let env = hook::HookEnv { session: Some("company-b"), run: Some(run), role, ..Default::default() };
        let out = test_hook::pre_tool_use(&payload.to_string(), &env)?;
        Some(cpt::adapter::claude_denied_reason(&out).unwrap_or(out))
    }
    fn write(&self, run: &str, rel: &str) -> Option<String> {
        self.call(run, None, "Write", json!({ "file_path": self.p(rel), "content": "THE-CONTENT-7731" }))
    }
}

#[test]
fn a_stopped_launch_is_refused_every_call_and_its_agent_is_signalled() {
    let t = Tree::new();
    let mut child = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
    t.start("run-s", child.id(), json!({}));
    assert_eq!(t.write("run-s", "b/a.md"), None);
    assert!(life::stop(&t.root, "run-s", "  ", "program").unwrap_err().message.contains("reason"));
    assert!(life::stop(&t.root, "run-x", "why", "program").is_err(), "no such launch");
    assert!(life::stop(&t.root, "run-s", "the mission was cancelled", "program").unwrap(), "signalled");
    let status = child.wait().unwrap();
    assert!(!status.success(), "the agent ended on the signal");
    let no = t.write("run-s", "b/b.md").expect("refused after the stop");
    assert!(no.contains("stopped from outside (the mission was cancelled)"), "{no}");
    assert_eq!(t.call("run-s", None, "TodoWrite", json!({})).as_deref().map(|r| r.contains("stopped")), Some(true), "every call");
}

#[test]
fn the_role_a_launch_was_started_as_holds_whatever_its_settings_say() {
    let t = Tree::new();
    t.start("run-r", 0, json!({ "role": "reader" }));
    // Settings that dropped CPT_ROLE: the record still holds.
    let no = t.write("run-r", "b/x.md").expect("reads only");
    assert!(no.contains("the role 'reader' reads only"), "{no}");
    let no = t.call("run-r", Some("other"), "Read", json!({ "file_path": t.p("b/x.md") })).expect("another role");
    assert!(no.contains("started as 'reader'"), "{no}");
}

fn gate_script(t: &Tree, body: &str) -> Value {
    let script = t.tmp.join("gate.sh");
    fs::write(&script, format!("#!/bin/sh\nrequest=$(cat)\nprintf '%s\\n' \"$request\" >> {}/asked.jsonl\n{body}\n", t.tmp.display())).unwrap();
    std::process::Command::new("/bin/chmod").args(["+x", script.to_str().unwrap()]).status().unwrap();
    json!({ "command": [script], "timeout_ms": 2000, "points": ["tool"] })
}

fn asked(t: &Tree) -> Vec<Value> {
    fs::read_to_string(t.tmp.join("asked.jsonl")).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[test]
fn the_operators_gate_may_refuse_what_the_rules_allow_and_sees_no_contents() {
    let t = Tree::new();
    let gate =
        gate_script(&t, r#"case "$request" in *secret*) echo '{"decision":"deny","reason":"not in the mission"}' ;; *) echo '{"decision":"allow"}' ;; esac"#);
    t.start("run-g", 0, json!({ "gate": gate, "ref": "kyb-task-42" }));
    assert_eq!(t.write("run-g", "b/plan.md"), None);
    let no = t.write("run-g", "b/secret.md").expect("the gate refuses");
    assert!(no.contains("the operator's gate refused: not in the mission"), "{no}");
    // What cpt refuses, the gate is not asked about (and cannot allow).
    assert!(t.write("run-g", "c/plan.md").is_some());
    let a = asked(&t);
    assert_eq!(a.len(), 2, "{a:?}");
    assert_eq!(a[0]["schema"], "cpt.gate/1");
    assert_eq!(a[0]["point"], "tool");
    assert_eq!(a[0]["ref"], "kyb-task-42");
    assert_eq!(a[0]["reach"]["files"][0]["access"], "write");
    assert!(!a[0].to_string().contains("THE-CONTENT-7731"), "no contents to the gate");
    let gates: Vec<Value> = audit::read(&t.root, None, None).unwrap().into_iter().filter(|e| e["access"] == "gate").collect();
    assert_eq!(gates.iter().map(|g| g["allowed"].clone()).collect::<Vec<_>>(), [json!(true), json!(false)]);
}

#[test]
fn a_gate_that_does_not_answer_refuses() {
    for body in ["sleep 5", "exit 3", "echo maybe", r#"echo '{"decision":"perhaps"}'"#] {
        let t = Tree::new();
        let mut gate = gate_script(&t, body);
        gate["timeout_ms"] = json!(300);
        t.start("run-n", 0, json!({ "gate": gate }));
        let no = t.write("run-n", "b/plan.md").expect(body);
        assert!(no.contains("did not answer, so the call is refused"), "{body}: {no}");
    }
    assert!(gate::Gate::parse("command = []").is_err());
    assert!(gate::Gate::parse("command = [\"x\"]\npoints = [\"read\"]").is_err());
    assert!(gate::Gate::parse("command = [\"x\"]\ntimeout_ms = 0").is_err());
    assert!(gate::Gate::parse("command = [\"x\"]\nallow_all = true").is_err());
}

#[test]
fn what_the_operator_tells_a_session_carries_what_it_was_declared_to() {
    let t = Tree::new();
    t.start("run-t", 0, json!({}));
    let b = CompartmentId::new("company-b").unwrap();
    let today = clock::date(clock::now_unix());
    // Only owners whose agreements open their information to the session's compartment.
    assert!(mail::declared(&t.root, &b, &["company-c:nda-ab".into()], &today).unwrap_err().contains("no agreement"));
    assert!(mail::declared(&t.root, &b, &["company-a".into()], &today).is_err());
    assert!(mail::declared(&t.root, &b, &["company-b:own".into()], &today).unwrap().is_empty(), "its own: no tag");
    let carried = mail::declared(&t.root, &b, &["company-a:nda-ab".into()], &today).unwrap();
    let id = mail::tell(&t.root, "run-t", "A's unit price is 1200", &carried, "program").unwrap();
    assert!(mail::tell(&t.root, "run-none", "x", &carried, "program").is_err());

    // The session gets it when it would stop, marked as from outside.
    let stop = json!({ "cwd": t.p("b"), "session_id": "c-run-t", "hook_event_name": "Stop" });
    let env = hook::HookEnv { session: Some("company-b"), run: Some("run-t"), ..Default::default() };
    let Some(cpt::adapter::HookEventAnswer::TellBeforeStop { reason }) = hook::stop(&stop.to_string(), &env, &t.p("b")) else {
        panic!("a message from outside holds the stop once")
    };
    assert!(reason.contains("A's unit price is 1200") && reason.contains(&id) && reason.contains("outside"), "{reason}");
    // Once.
    assert_eq!(hook::stop(&stop.to_string(), &env, &t.p("b")), Some(cpt::adapter::HookEventAnswer::Quiet));

    // What it writes now carries A's information, and so do its answers.
    assert_eq!(t.write("run-t", "b/offer.md"), None);
    let last = audit::read(&t.root, None, Some(1)).unwrap().remove(0);
    assert_eq!(last["derived_from"], json!([{ "agreement": "nda-ab", "owner": "company-a" }]));
    assert_eq!(json!(ask::facts(&t.root, "run-t").unwrap().derived_from), json!([{ "agreement": "nda-ab", "owner": "company-a" }]));
}

#[test]
fn the_log_can_be_followed_from_a_line_or_from_now() {
    let t = Tree::new();
    t.start("run-f", 0, json!({}));
    assert_eq!(t.write("run-f", "b/one.md"), None);
    let mut out = Vec::new();
    audit::follow_while(&t.root, Some(2), &mut out, &mut |_| false).unwrap();
    let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(!lines.is_empty());
    assert_eq!(lines[0]["schema"], "cpt.audit-follow/1");
    assert_eq!(lines[0]["line"], 2);
    assert!(lines[0]["event"]["hash"].is_string());

    // From now: only what is appended while following.
    let root = t.root.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        audit::append(&root, &json!({ "tool": "test", "access": "note", "note": "later" })).unwrap();
    });
    let mut out = Vec::new();
    let mut polls = 0;
    audit::follow_while(&t.root, None, &mut out, &mut |printed| {
        polls += 1;
        printed == 0 && polls < 20
    })
    .unwrap();
    writer.join().unwrap();
    let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["event"]["note"], "later");
}

#[test]
fn a_program_that_ends_reads_the_log_up_to_now_and_only_its_compartments_lines() {
    let t = Tree::new();
    audit::append(&t.root, &json!({ "tool": "test", "access": "note", "compartment": "company-b", "note": "b" })).unwrap();
    audit::append(&t.root, &json!({ "tool": "test", "access": "note", "compartment": "company-a", "note": "a" })).unwrap();
    let follow = |args: &[&str]| -> Vec<Value> {
        let o = tree::cpt().args(["audit", "follow"]).args(args).current_dir(&t.root).env("CPT_STATE_DIR", t.tmp.join("state")).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    };
    // It ends: what is there, from line 1.
    let all = follow(&["--from", "1", "--until-now"]);
    assert_eq!(all.len(), 2, "{all:?}");
    let b = follow(&["--from", "1", "--until-now", "--compartment", "company-b"]);
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0]["event"]["note"], "b");
    // From now: nothing yet, and it still ends.
    assert!(follow(&["--until-now"]).is_empty());
}

/// A program that keeps a follower running holds its input: when the program ends, however it
/// ends, the input closes and the follower goes too.
#[test]
fn a_follower_ends_when_the_program_that_keeps_it_is_gone() {
    use std::io::BufRead;
    let t = Tree::new();
    audit::append(&t.root, &json!({ "tool": "test", "access": "note", "note": "a" })).unwrap();
    let mut child = tree::cpt()
        .args(["audit", "follow", "--until-stdin-closes", "--from", "1"])
        .current_dir(&t.root)
        .env("CPT_STATE_DIR", t.tmp.join("state"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
    assert!(line.contains("\"note\":\"a\""), "{line}");
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert!(child.try_wait().unwrap().is_none(), "it follows while its input is open");
    drop(child.stdin.take());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let ended = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if std::time::Instant::now() > until {
            child.kill().unwrap();
            panic!("the follower goes on without the program that kept it");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert!(ended.success());
}

/// The labels say which of them do not work with the configuration in use, in the words the
/// launch would refuse with.
#[test]
fn the_labels_say_what_the_configuration_in_use_does_not_define() {
    let t = Tree::new();
    t.w("a/.label.toml", "compartment = \"company-a\"\nallow = [\"claude\", \"factory-llm\"]\n");
    let config = t.tmp.join("other-config");
    std::fs::create_dir_all(&config).unwrap();
    let blocked = || {
        let o =
            tree::cpt().args(["label", "show"]).current_dir(&t.root).env("CPT_CONFIG_DIR", &config).env("CPT_STATE_DIR", t.tmp.join("state")).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        v["items"].as_array().unwrap().iter().find(|i| i["compartment"] == "company-a").unwrap()["blocked"].clone()
    };
    let why = blocked();
    assert!(why.as_str().is_some_and(|w| w.contains("'factory-llm'") && !w.contains("'claude'")), "{why}");
    std::fs::write(config.join("connections.toml"), "[factory-llm]\nkind = \"external\"\n").unwrap();
    assert_eq!(blocked(), Value::Null);
}

#[test]
fn a_gate_in_cedar_refuses_in_the_hook_from_the_launchs_record() {
    let t = Tree::new();
    let policy = format!(
        "@reason(\"drafts only\") forbid (principal, action == Cpt::Action::\"tool\", resource == Cpt::Compartment::\"company-b\") \
         when {{ context.writes.contains(\"{}\") }};",
        t.p("b/final.md").display()
    );
    t.start("run-c", 0, json!({ "gate": { "points": ["tool"], "timeout_ms": 5000, "cedar": policy } }));
    assert_eq!(t.write("run-c", "b/draft.md"), None);
    let no = t.write("run-c", "b/final.md").expect("the policy forbids");
    assert!(no.contains("the operator's gate policy refused: drafts only"), "{no}");
    let gates: Vec<Value> = audit::read(&t.root, None, None).unwrap().into_iter().filter(|e| e["access"] == "gate").collect();
    assert_eq!(gates.iter().map(|g| g["allowed"].clone()).collect::<Vec<_>>(), [json!(true), json!(false)]);
}

#[test]
fn reference_lookup_is_scoped_and_reports_recorded_lifecycle_only() {
    let t = Tree::new();
    t.start("run-a", 0, json!({"ref":"workflow:same"}));
    t.start("run-other", 0, json!({"ref":"workflow:same-suffix"}));
    life::start_with(
        &t.root,
        &CompartmentId::new("company-a").unwrap(),
        "run-private",
        "claude",
        0,
        serde_json::from_value(json!({"ref":"workflow:same"})).unwrap(),
    )
    .unwrap();
    life::stop(&t.root, "run-a", "verified operator stop", "test:operator").unwrap();
    let query = |reference| {
        let out = tree::cpt().args(["sessions", "--ref", reference]).current_dir(t.p("b")).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let report = query("workflow:same");
    assert_eq!(report["schema"], "cpt.sessions-ref/1");
    assert_eq!(report["compartment"], "company-b");
    assert_eq!(report["items"].as_array().unwrap().len(), 1);
    assert_eq!(report["items"][0]["run"], "run-a");
    assert_eq!(report["items"][0]["status"], "running");
    assert_eq!(report["items"][0]["stop_recorded"], true);
    assert!(report["items"][0].get("pid").is_none());
    life::end(&t.root, "run-a", "finished").unwrap();
    assert_eq!(query("workflow:same")["items"][0]["status"], "ended");
    assert_eq!(query("workflow:absent")["items"], json!([]));
}

#[path = "support/hook.rs"]
mod test_hook;
