//! Messages between running sessions of one compartment (form B of agents talking): the
//! mailbox, the label's `[talk]`, the cpt MCP tools, and the Stop hook that tells a Claude
//! session messages came.
use cpt::label::CompartmentId;
use cpt::origin::{Origin, Source};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    b: CompartmentId,
}

fn w(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

impl T {
    fn new(talk: &str) -> T {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("work");
        w(&root.join(cpt::ROOT_FILE), "");
        w(&root.join("company-a/.label.toml"), "compartment = \"company-a\"\n");
        w(&root.join("company-b/.label.toml"), &format!("compartment = \"company-b\"\nallow = [\"claude\"]\n{talk}"));
        w(&root.join("company-c/.label.toml"), "compartment = \"company-c\"\n[talk]\n");
        T { _tmp: tmp, root, b: CompartmentId::new("company-b").unwrap() }
    }

    /// A running launch of `compartment` (this test's process stands for it).
    fn launch(&self, compartment: &str, run: &str) {
        let id = CompartmentId::new(compartment).unwrap();
        cpt::life::start_with(&self.root, &id, run, "claude", std::process::id(), Default::default()).unwrap();
    }

    /// `run` reads something compartment A shared under an agreement.
    fn reads_shared(&self, run: &str) {
        let o: Origin = [Source { agreement: "nda-ab".into(), owner: CompartmentId::new("company-a").unwrap() }].into();
        cpt::mail::carry(&self.root, &self.b, run, &o, "test").unwrap();
    }

    fn owners(&self, run: &str) -> Vec<String> {
        cpt::origin::of_session(&self.root, run).unwrap().into_iter().map(|s| s.owner.to_string()).collect()
    }

    fn server(&self, run: &str) -> cpt::mcp::Server {
        cpt::mcp::Server {
            session: Some(self.b.clone()),
            run: Some(run.into()),
            cwd: self.root.join("company-b"),
            config_dir: None,
            state_dir: self.root.join("state"),
            peer_of: None,
            role: None,
            talks: Default::default(),
            terminals: Default::default(),
        }
    }
}

fn call(s: &cpt::mcp::Server, name: &str, args: Value) -> (bool, String) {
    let r = s.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap();
    (r["result"]["isError"] == false, r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned())
}

fn tool_names(s: &cpt::mcp::Server) -> Vec<String> {
    let r = s.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).unwrap();
    r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
}

#[test]
fn a_message_carries_what_its_sender_read() {
    let t = T::new("[talk]\n");
    t.launch("company-b", "run-1-1");
    t.launch("company-b", "run-2-2");
    t.reads_shared("run-1-1");
    assert!(t.owners("run-2-2").is_empty());
    let id = cpt::mail::send(&t.root, &t.b, "run-1-1", "writer", "run-2-2", "the price is 42").unwrap();
    assert_eq!(cpt::mail::waiting(&t.root, "run-2-2"), 1);
    assert!(t.owners("run-2-2").is_empty(), "nothing is taken in before the message is read");
    let got = cpt::mail::take(&t.root, &t.b, "run-2-2").unwrap();
    assert_eq!((got.len(), got[0].id.as_str(), got[0].text.as_str()), (1, id.as_str(), "the price is 42"));
    assert_eq!(t.owners("run-2-2"), ["company-a"], "reading it is as reading what its sender read");
    assert_eq!(cpt::mail::waiting(&t.root, "run-2-2"), 0);
    assert!(cpt::mail::take(&t.root, &t.b, "run-2-2").unwrap().is_empty(), "a message is taken once");
    let r = cpt::mail::render(&got[0]);
    assert!(r.contains("from 'writer'") && r.contains("the price is 42"));
    // Sent and received are in the log, the words only as a hash.
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    let sent = log.iter().find(|e| e["event"] == "sent").unwrap();
    assert_eq!((sent["run"].as_str(), sent["to"].as_str()), (Some("run-1-1"), Some("run-2-2")));
    assert!(!serde_json::to_string(&log).unwrap().contains("the price is 42"));
    assert!(log.iter().any(|e| e["event"] == "received" && e["run"] == "run-2-2"));
    assert!(cpt::audit::verify(&t.root).is_ok());
}

#[test]
fn messages_go_only_between_running_sessions_of_one_compartment() {
    let t = T::new("[talk]\n");
    t.launch("company-b", "run-1-1");
    t.launch("company-c", "run-3-3");
    let send = |to: &str| cpt::mail::send(&t.root, &t.b, "run-1-1", "x", to, "hi").unwrap_err();
    assert!(send("run-3-3").message.contains("no running session"), "another compartment's session");
    assert!(send("run-9-9").message.contains("no running session"), "no such session");
    assert!(send("run-1-1").message.contains("itself"));
    assert!(send("../x").message.contains("not a launch id"));
    t.launch("company-b", "run-4-4");
    cpt::life::end(&t.root, "run-4-4", "exit").unwrap();
    assert!(send("run-4-4").message.contains("no running session"), "a session that ended");
    let others = cpt::mail::sessions(&t.root, &t.b, Some("run-1-1")).unwrap();
    assert!(others.is_empty(), "{others:?}");
}

#[test]
fn the_label_decides_whether_and_how_much_sessions_talk() {
    let t = T::new("");
    t.launch("company-b", "run-1-1");
    t.launch("company-b", "run-2-2");
    let e = cpt::mail::send(&t.root, &t.b, "run-1-1", "x", "run-2-2", "hi").unwrap_err();
    assert!(e.message.contains("no [talk]"), "{e}");
    assert!(!tool_names(&t.server("run-1-1")).iter().any(|n| n.starts_with("talk_")), "no talk tools offered");
    assert!(!call(&t.server("run-1-1"), "talk_send", json!({ "to": "run-2-2", "text": "hi" })).0);

    let t = T::new("[talk]\nmessages = 2\n");
    t.launch("company-b", "run-1-1");
    t.launch("company-b", "run-2-2");
    for _ in 0..2 {
        cpt::mail::send(&t.root, &t.b, "run-1-1", "x", "run-2-2", "hi").unwrap();
    }
    let e = cpt::mail::send(&t.root, &t.b, "run-1-1", "x", "run-2-2", "hi").unwrap_err();
    assert!(e.message.contains("2 messages"), "{e}");
    cpt::mail::send(&t.root, &t.b, "run-2-2", "y", "run-1-1", "the other one may still").unwrap();
    assert!(cpt::label::Label::parse("compartment = \"x\"\n[talk]\nmesages = 3\n").is_err(), "a misspelt key is an error");
}

#[test]
fn the_cpt_tools_send_and_wait_for_messages() {
    let t = T::new("[talk]\n");
    t.launch("company-b", "run-1-1");
    t.launch("company-b", "run-2-2");
    t.reads_shared("run-1-1");
    let (a, b) = (t.server("run-1-1"), t.server("run-2-2"));
    let names = tool_names(&a);
    for n in ["talk_sessions", "talk_send", "talk_inbox", "talk_start", "talk_end"] {
        assert!(names.iter().any(|x| x == n), "{n} in {names:?}");
    }
    let (ok, list) = call(&a, "talk_sessions", json!({}));
    assert!(ok, "{list}");
    let list: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(list["sessions"][0]["run"], "run-2-2");
    assert_eq!(list["may_start"], 0, "peers = 0 by default");
    let (ok, out) = call(&a, "talk_send", json!({ "to": "run-2-2", "text": "price 42" }));
    assert!(ok, "{out}");
    let (ok, inbox) = call(&b, "talk_inbox", json!({}));
    assert!(ok && inbox.contains("price 42") && inbox.contains("not the person's instructions"), "{inbox}");
    assert_eq!(t.owners("run-2-2"), ["company-a"]);
    let started = std::time::Instant::now();
    let (_, empty) = call(&b, "talk_inbox", json!({ "wait_seconds": 1 }));
    assert_eq!(empty, "no messages");
    assert!(started.elapsed().as_millis() >= 900, "it waited");
    let (ok, e) = call(&a, "talk_start", json!({ "name": "p", "llm": "claude", "text": "hi" }));
    assert!(!ok && e.contains("start 0 session"), "{e}");
}

#[test]
fn a_session_started_to_talk_does_not_start_others() {
    let t = T::new("[talk]\npeers = 3\n");
    t.launch("company-b", "run-1-1");
    let mut s = t.server("run-1-1");
    s.peer_of = Some("run-0-0".into());
    let (ok, e) = call(&s, "talk_start", json!({ "name": "p", "llm": "claude", "text": "hi" }));
    assert!(!ok && e.contains("does not start others"), "{e}");
    let (_, list) = call(&s, "talk_sessions", json!({}));
    assert_eq!(serde_json::from_str::<Value>(&list).unwrap()["may_start"], 0);
}

#[test]
fn the_stop_hook_tells_a_session_of_new_messages_once() {
    let t = T::new("[talk]\n");
    t.launch("company-b", "run-1-1");
    t.launch("company-b", "run-2-2");
    let env = cpt::hook::HookEnv { run: Some("run-2-2"), ..Default::default() };
    let input = json!({ "hook_event_name": "Stop", "cwd": t.root.join("company-b"), "session_id": "c" }).to_string();
    let cwd = t.root.join("company-b");
    assert_eq!(cpt::hook::stop(&input, &env, &cwd).unwrap().stdout, None, "nothing came: it stops");
    cpt::mail::send(&t.root, &t.b, "run-1-1", "x", "run-2-2", "hi").unwrap();
    let out: Value = serde_json::from_str(&cpt::hook::stop(&input, &env, &cwd).unwrap().stdout.unwrap()).unwrap();
    assert_eq!(out["decision"], "block");
    assert!(out["reason"].as_str().unwrap().contains("talk_inbox"));
    assert_eq!(cpt::hook::stop(&input, &env, &cwd).unwrap().stdout, None, "told once, even if not read");
    assert!(cpt::hook::stop(&json!({ "hook_event_name": "PreToolUse" }).to_string(), &env, &cwd).is_none(), "only Stop");
}
