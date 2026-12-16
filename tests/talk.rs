//! `cpt talk` with stand-in agents: a script that speaks Claude Code's stream-json, started
//! by `cpt run` (through `CPT_CLAUDE`) as the real one would be.
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[path = "support/tree.rs"]
mod tree;

/// The stand-in: answers each message. A message asking it to `READ-SHARED` makes it read
/// compartment A's shared file through `cpt read` (recorded like any read under the
/// agreement); `WRITE` makes it write what it heard into work/offer.md, outside any hook,
/// as a shell command would.
const AGENT: &str = r#"
import json, os, subprocess, sys
sid = "fake-%d" % os.getpid()
print(json.dumps({"type": "system", "subtype": "init", "session_id": sid}), flush=True)
for line in sys.stdin:
    msg = json.loads(line)["message"]["content"]
    if "Your part: READ-SHARED" in msg:
        out = subprocess.run([os.environ["FAKE_CPT"], "read", "../company-a/share/company-b/price.md"], capture_output=True, text=True)
        answer = out.stdout.strip() or out.stderr.strip()
    elif "Your part: WRITE" in msg:
        heard = msg.split("said (turn")[-1] if "said (turn" in msg else "nothing"
        os.makedirs("work", exist_ok=True)
        open("work/offer.md", "w").write(heard)
        answer = "written"
    else:
        answer = "heard: " + msg
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": answer, "session_id": sid}), flush=True)
"#;

struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
    agent: PathBuf,
}

impl T {
    fn new() -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("work");
        let w = |p: &Path, text: &str| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        w(&root.join(cpt::ROOT_FILE), "");
        w(&root.join(cpt::AGREEMENTS_FILE), "[[agreement]]\nid = \"nda-ab\"\nowner = \"company-a\"\nreader = \"company-b\"\npath = \"share/company-b\"\n");
        w(&root.join("company-a/.label.toml"), "compartment = \"company-a\"\n");
        w(&root.join("company-a/share/company-b/price.md"), "printing 42 yen, ref SHARED-7\n");
        w(&root.join("company-b/.label.toml"), "compartment = \"company-b\"\nallow = [\"claude\"]\n");
        let agent = base.join("bin/fake-claude");
        w(&agent, &format!("#!/bin/sh\nexec python3 -c '{}' \"$@\"\n", AGENT.replace('\'', "'\\''")));
        Command::new("chmod").arg("+x").arg(&agent).status().unwrap();
        let (state, config) = (base.join("state"), base.join("config"));
        fs::create_dir_all(&state).unwrap();
        fs::create_dir_all(&config).unwrap();
        T { _tmp: tmp, root, state, config, agent }
    }

    fn cpt(&self, args: &[&str], stdin: Option<&str>) -> (bool, String, String) {
        let mut cmd = tree::cpt();
        cmd.args(args)
            .current_dir(self.root.join("company-b"))
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_CLAUDE", &self.agent)
            .env("FAKE_CPT", env!("CARGO_BIN_EXE_cpt"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        if let Some(s) = stdin {
            child.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
        } else {
            drop(child.stdin.take());
        }
        let out = child.wait_with_output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    fn tags(&self, rel: &str) -> Vec<String> {
        cpt::origin::of_path(&self.root, &self.root.join(rel)).unwrap().into_iter().map(|s| s.owner.to_string()).collect()
    }
}

#[test]
fn what_an_agent_hears_carries_what_the_speaker_read() {
    let t = T::new();
    let (ok, out, err) = t.cpt(
        &[
            "talk",
            "--member",
            "reader=claude",
            "--member",
            "writer=claude",
            "--role",
            "reader=READ-SHARED and tell",
            "--role",
            "writer=WRITE what you hear",
            "--turns",
            "2",
            "share the price",
        ],
        None,
    );
    assert!(ok, "{err}\n{out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let said = v["said"].as_array().unwrap();
    assert_eq!(said.len(), 2);
    assert!(said[0]["text"].as_str().unwrap().contains("SHARED-7"), "the reader read the shared file: {}", said[0]);
    assert_eq!(said[1]["text"], "written");
    assert!(fs::read_to_string(t.root.join("company-b/work/offer.md")).unwrap().contains("SHARED-7"));
    assert_eq!(t.tags("company-b/work/offer.md"), ["company-a"], "the writer never read the file, but heard it");
    // The talk is in the log: each turn, and what the writer took in from the reader.
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    assert_eq!(log.iter().filter(|e| e["tool"] == "cpt talk" && e["event"] == "said").count(), 2);
    assert!(log.iter().any(|e| e["tool"] == "cpt talk" && e["access"] == "read" && e["derived_from"][0]["owner"] == "company-a"));
    assert!(cpt::audit::verify(&t.root).is_ok());
    assert_eq!(v["stopped"], "turns");
    assert_eq!(v["members"].as_array().unwrap().len(), 2);
}

#[test]
fn a_talk_where_nobody_read_anything_tagged_tags_nothing() {
    let t = T::new();
    let (ok, out, err) = t.cpt(
        &[
            "talk",
            "--member",
            "teller=claude",
            "--member",
            "writer=claude",
            "--role",
            "teller=tell what you know",
            "--role",
            "writer=WRITE what you hear",
            "--turns",
            "2",
            "write a memo",
        ],
        None,
    );
    assert!(ok, "{err}\n{out}");
    assert!(t.root.join("company-b/work/offer.md").exists());
    assert!(t.tags("company-b/work/offer.md").is_empty(), "talking carries tags, it does not make them");
}

/// The members share the folder at the same time, and what a shell command writes is
/// known only as a change to the folder: it is put down to every member's launch, so it
/// carries what any of them read, even one who read after it was written. Too much, never
/// too little.
#[test]
fn a_file_written_during_a_talk_carries_what_any_member_read() {
    let t = T::new();
    let (ok, out, err) = t.cpt(
        &[
            "talk",
            "--member",
            "reader=claude",
            "--member",
            "writer=claude",
            "--role",
            "reader=READ-SHARED and tell",
            "--role",
            "writer=WRITE what you hear",
            "--order",
            "writer,reader",
            "--turns",
            "2",
            "share the price",
        ],
        None,
    );
    assert!(ok, "{err}\n{out}");
    assert!(fs::read_to_string(t.root.join("company-b/work/offer.md")).unwrap().contains("nothing"));
    assert_eq!(t.tags("company-b/work/offer.md"), ["company-a"]);
}

#[test]
fn a_program_names_each_next_speaker() {
    let t = T::new();
    let lines = "{\"to\": \"b\"}\n{\"to\": \"a\", \"note\": \"be brief\"}\n{\"to\": \"nobody\"}\nnot json\n{\"end\": true}\n";
    let (ok, out, err) = t.cpt(&["talk", "--stdin", "--member", "a=claude", "--member", "b=claude", "hello"], Some(lines));
    assert!(ok, "{err}\n{out}");
    let replies: Vec<serde_json::Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(replies.len(), 5, "{out}");
    assert_eq!((replies[0]["by"].as_str(), replies[0]["turn"].as_u64()), (Some("b"), Some(1)));
    let to_a = replies[1]["text"].as_str().unwrap();
    assert!(to_a.contains("'b' said (turn 1)") && to_a.contains("be brief"), "a hears b, and the note: {to_a}");
    assert!(replies[2]["error"].as_str().unwrap().contains("no member 'nobody'"));
    assert!(replies[3]["error"].as_str().unwrap().contains("not JSON"));
    assert_eq!(replies[4]["done"]["said"].as_array().unwrap().len(), 2);
}

#[test]
fn a_talk_is_checked_before_anything_starts() {
    let t = T::new();
    for (args, why) in [
        (vec!["talk", "--member", "a=claude", "hi"], "two members"),
        (vec!["talk", "--member", "a=claude", "--member", "a=claude", "hi"], "two members are called 'a'"),
        (vec!["talk", "--member", "a=claude", "--member", "b=codex", "hi"], "allows no LLM 'codex'"),
        (vec!["talk", "--member", "a=claude", "--member", "b=claude", "--role", "c=x", "hi"], "no member 'c'"),
        (vec!["talk", "--member", "a=claude", "--member", "b=claude", "--order", "a,c", "hi"], "no member"),
    ] {
        let (ok, _, err) = t.cpt(&args, None);
        assert!(!ok && err.contains(why), "{args:?}: {err}");
    }
    let out = tree::cpt()
        .args(["talk", "--member", "a=claude", "--member", "b=claude", "hi"])
        .current_dir(t.root.join("company-b"))
        .env("CPT_SESSION", "company-b")
        .output()
        .unwrap();
    assert!(!out.status.success(), "a session does not start a talk");
}

/// Form B: a session's cpt server starts another session to talk with (`talk_start`). The
/// peer is a launch of its own under the compartment's rules; what the starter had read
/// goes with its words, and the peer's replies come back through the starter's inbox.
#[test]
fn a_session_starts_another_to_talk_with() {
    use std::io::{BufRead, BufReader};
    let t = T::new();
    fs::write(t.root.join("company-b/.label.toml"), "compartment = \"company-b\"\nallow = [\"claude\"]\n[talk]\npeers = 1\n").unwrap();
    let b = cpt::label::CompartmentId::new("company-b").unwrap();
    // The starting session: a launch this test stands for, which read A's shared file.
    cpt::life::start_with(&t.root, &b, "run-1-1", "claude", std::process::id(), Default::default()).unwrap();
    let o: cpt::origin::Origin = [cpt::origin::Source { agreement: "nda-ab".into(), owner: cpt::label::CompartmentId::new("company-a").unwrap() }].into();
    cpt::mail::carry(&t.root, &b, "run-1-1", &o, "test").unwrap();

    let mut mcp = tree::cpt()
        .arg("mcp")
        .current_dir(t.root.join("company-b"))
        .env("CPT_SESSION", "company-b")
        .env("CPT_RUN", "run-1-1")
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_CLAUDE", &t.agent)
        .env("FAKE_CPT", env!("CARGO_BIN_EXE_cpt"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let mut output = BufReader::new(mcp.stdout.take().unwrap());
    let mut n = 0;
    let mut call = |name: &str, args: serde_json::Value| -> (bool, String) {
        n += 1;
        let msg = serde_json::json!({ "jsonrpc": "2.0", "id": n, "method": "tools/call", "params": { "name": name, "arguments": args } });
        writeln!(input, "{msg}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let r: serde_json::Value = serde_json::from_str(&line).unwrap();
        (r["result"]["isError"] == false, r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned())
    };
    let (ok, out) = call("talk_start", serde_json::json!({ "name": "pen", "llm": "claude", "text": "Your part: WRITE the offer" }));
    assert!(ok, "{out}");
    let (ok, inbox) = call("talk_inbox", serde_json::json!({ "wait_seconds": 30 }));
    assert!(ok && inbox.contains("from 'pen'") && inbox.contains("written"), "{inbox}");
    let (ok, e) = call("talk_start", serde_json::json!({ "name": "pen2", "llm": "claude", "text": "hi" }));
    assert!(!ok && e.contains("start 1 session"), "the label's limit: {e}");
    let (ok, out) = call("talk_send", serde_json::json!({ "to": "pen", "text": "thanks" }));
    assert!(ok, "{out}");
    let (_, inbox) = call("talk_inbox", serde_json::json!({ "wait_seconds": 30 }));
    assert!(inbox.contains("heard:") && inbox.contains("thanks"), "{inbox}");
    let (ok, list) = call("talk_sessions", serde_json::json!({}));
    assert!(ok);
    let list: serde_json::Value = serde_json::from_str(&list).unwrap();
    let peer = list["sessions"].as_array().unwrap().iter().find(|s| s["peer_of"] == "run-1-1").cloned().unwrap_or_default();
    assert_eq!(list["started_by_me"][0]["session"], peer["run"], "{list}");
    let (ok, _) = call("talk_end", serde_json::json!({ "name": "pen" }));
    assert!(ok);
    drop(input);
    assert!(mcp.wait().unwrap().success());

    // The peer never read A's file; what it wrote is tagged all the same.
    assert_eq!(t.tags("company-b/work/offer.md"), ["company-a"]);
    let peer_run = peer["run"].as_str().unwrap();
    let run = cpt::life::runs(&t.root).unwrap().into_iter().find(|r| r.run == peer_run).unwrap();
    assert_ne!(run.status, cpt::life::RunStatus::Running, "the peer ended with its starter's talk");
    let log = cpt::audit::read(&t.root, None, None).unwrap();
    assert_eq!(log.iter().filter(|e| e["event"] == "sent" && e["run"] == "run-1-1").count(), 2, "both turns counted");
    assert_eq!(log.iter().filter(|e| e["event"] == "sent" && e["run"] == peer_run).count(), 2, "both replies");
    assert!(cpt::audit::verify(&t.root).is_ok());
}

fn talk_tree(limit: u32) -> T {
    let t = T::new();
    fs::write(t.root.join("company-b/.label.toml"), format!("compartment = \"company-b\"\nallow = [\"claude\"]\n[talk]\npeers = {limit}\n")).unwrap();
    let b = cpt::label::CompartmentId::new("company-b").unwrap();
    cpt::life::start_with(&t.root, &b, "run-1-1", "claude", std::process::id(), Default::default()).unwrap();
    t
}

fn with_server(t: &T, test: impl FnOnce(&mut dyn FnMut(&str, serde_json::Value) -> (bool, String))) {
    use std::io::{BufRead, BufReader};
    let mut mcp = tree::cpt()
        .arg("mcp")
        .current_dir(t.root.join("company-b"))
        .env("CPT_SESSION", "company-b")
        .env("CPT_RUN", "run-1-1")
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_CLAUDE", &t.agent)
        .env("FAKE_CPT", env!("CARGO_BIN_EXE_cpt"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let mut output = BufReader::new(mcp.stdout.take().unwrap());
    let mut n = 0;
    test(&mut |name, args| {
        n += 1;
        let msg = serde_json::json!({ "jsonrpc": "2.0", "id": n, "method": "tools/call", "params": { "name": name, "arguments": args } });
        writeln!(input, "{msg}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let r: serde_json::Value = serde_json::from_str(&line).unwrap();
        (r["result"]["isError"] == false, r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned())
    });
    drop(input);
    assert!(mcp.wait().unwrap().success());
}

fn peer(name: &str) -> serde_json::Value {
    serde_json::json!({ "name": name, "llm": "claude", "text": "hi" })
}

fn remaining((ok, text): (bool, String)) -> u64 {
    assert!(ok, "{text}");
    serde_json::from_str::<serde_json::Value>(&text).unwrap()["may_start"].as_u64().unwrap()
}

#[test]
fn a_restarted_server_still_counts_the_sessions_started_before_it() {
    let t = talk_tree(1);
    with_server(&t, |call| {
        let (ok, out) = call("talk_start", peer("pen"));
        assert!(ok, "{out}");
        let (ok, inbox) = call("talk_inbox", serde_json::json!({ "wait_seconds": 30 }));
        assert!(ok && inbox.contains("from 'pen'"), "{inbox}");
    });
    with_server(&t, |call| {
        assert_eq!(remaining(call("talk_sessions", serde_json::json!({}))), 0);
        let (ok, e) = call("talk_start", peer("pen2"));
        assert!(!ok && e.contains("start 1 session"), "{e}");
    });
}

#[test]
fn ending_a_peer_immediately_does_not_free_its_slot() {
    let t = talk_tree(1);
    with_server(&t, |call| {
        let (ok, out) = call("talk_start", peer("pen"));
        assert!(ok, "{out}");
        let (ok, out) = call("talk_end", serde_json::json!({"name":"pen"}));
        assert!(ok, "{out}");
        let left = remaining(call("talk_sessions", serde_json::json!({})));
        let (ok, e) = call("talk_start", peer("pen2"));
        assert!(!ok && e.contains("start 1 session"), "{e}");
        assert_eq!(left, 0);
    });
}

#[test]
fn recording_a_launch_does_not_take_a_second_slot() {
    let t = talk_tree(2);
    with_server(&t, |call| {
        let (ok, out) = call("talk_start", peer("pen"));
        assert!(ok, "{out}");
        // Ask as soon as the audit sees the launch, without waiting for the worker to report its id.
        let start = std::time::Instant::now();
        while cpt::index::load(&t.root).unwrap().launches().unwrap().len() < 2 {
            assert!(start.elapsed().as_secs() < 30, "no peer launch");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(remaining(call("talk_sessions", serde_json::json!({}))), 1);
        let (ok, out) = call("talk_start", peer("pen2"));
        assert!(ok, "{out}");
        assert_eq!(remaining(call("talk_sessions", serde_json::json!({}))), 0);
    });
}

#[test]
fn a_line_over_64_mib_ends_cpt_mcp_and_cpt_talk_with_that_error_not_a_cut() {
    let t = talk_tree(1);
    let big = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"params\":\"{}\"}}\n", "x".repeat(cpt::stdio_rpc::LINE_LIMIT));
    let mut mcp = tree::cpt()
        .arg("mcp")
        .current_dir(t.root.join("company-b"))
        .env("CPT_SESSION", "company-b")
        .env("CPT_RUN", "run-1-1")
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONFIG_DIR", &t.config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    // A small request is answered; the big line after it ends the server.
    let _ = input.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"ping\"}\n");
    let _ = input.write_all(big.as_bytes());
    drop(input);
    let out = mcp.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"id\":0"), "{}", String::from_utf8_lossy(&out.stdout));
    assert!(String::from_utf8_lossy(&out.stderr).contains("a line over 64 MiB on standard input"), "{}", String::from_utf8_lossy(&out.stderr));

    let lines = format!("{{\"to\": \"b\"}}\n{big}");
    let (ok, out, err) = t.cpt(&["talk", "--stdin", "--member", "a=claude", "--member", "b=claude", "hello"], Some(&lines));
    assert!(!ok && err.contains("a line over 64 MiB on standard input"), "{err}");
    assert!(out.lines().next().is_some_and(|l| l.contains("\"by\":\"b\"")), "the turn before it was taken: {out}");
    assert!(out.contains("\"done\""), "the members were closed and reported: {out}");
}

/// A peer that does not end when its input closes (as Codex does not), with a helper in its
/// group: it writes its pid to `peer.pid` beside itself, and `term` once asked to end.
#[cfg(unix)]
const LINGERING_PEER: &str = r#"
import json, os, signal, subprocess, sys, time
if "--version" in sys.argv:
    sys.exit(0)
here = os.path.dirname(os.path.abspath(sys.argv[0]))
def term(*_):
    open(os.path.join(here, "term"), "w").close()
    sys.exit(0)
signal.signal(signal.SIGTERM, term)
subprocess.Popen(["sleep", "60"])
open(os.path.join(here, "peer.tmp"), "w").write(str(os.getpid()))
os.rename(os.path.join(here, "peer.tmp"), os.path.join(here, "peer.pid"))
print(json.dumps({"type": "system", "subtype": "init", "session_id": "peer"}), flush=True)
for line in sys.stdin:
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": "heard", "session_id": "peer"}), flush=True)
if os.path.exists(os.path.join(here, "leaves")):
    sys.exit(0)
time.sleep(60)
"#;

#[cfg(unix)]
#[test]
fn the_sweep_stops_a_peer_whose_starter_ended_outside_cpt_ask() {
    the_sweep_stops_an_orphaned_peer(false);
}

/// A peer that ended by itself once its input closed with its server, leaving its helper in
/// its group: the sweep does not record it aborted and pass its group by while its starter
/// runs, and stops that group once its starter has ended.
#[cfg(unix)]
#[test]
fn the_sweep_stops_what_an_orphaned_peer_that_ended_left_in_its_group() {
    the_sweep_stops_an_orphaned_peer(true);
}

#[cfg(unix)]
fn the_sweep_stops_an_orphaned_peer(leaves: bool) {
    use std::io::{BufRead, BufReader};
    use std::time::{Duration, Instant};
    let t = talk_tree(1);
    // The starting session's agent: a process this test ends, recorded as the launch run-2-2.
    let mut agent = Command::new("sleep").arg("60").spawn().unwrap();
    let b = cpt::label::CompartmentId::new("company-b").unwrap();
    cpt::life::start_with(&t.root, &b, "run-2-2", "claude", agent.id(), Default::default()).unwrap();
    let bin = t.root.parent().unwrap().join("peer-bin/claude");
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::write(bin.with_file_name("peer.py"), LINGERING_PEER).unwrap();
    tree::program(&bin, &format!("#!/bin/sh\nexec python3 '{}' \"$@\"\n", bin.with_file_name("peer.py").display()));
    if leaves {
        fs::write(bin.with_file_name("leaves"), "").unwrap();
    }

    let mut mcp = tree::cpt()
        .arg("mcp")
        .current_dir(t.root.join("company-b"))
        .env("CPT_SESSION", "company-b")
        .env("CPT_RUN", "run-2-2")
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_CLAUDE", &bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let msg = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "talk_start", "arguments": peer("p") } });
    writeln!(mcp.stdin.as_mut().unwrap(), "{msg}").unwrap();
    let mut line = String::new();
    BufReader::new(mcp.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
    assert!(line.contains("\"isError\":false"), "{line}");
    let pid_file = bin.with_file_name("peer.pid");
    let until = Instant::now() + Duration::from_secs(60);
    while !pid_file.exists() {
        assert!(Instant::now() < until, "the peer never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    let peer: u32 = fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    let swept = |reason: &str| {
        cpt::audit::read(&t.root, None, None).unwrap().iter().filter(|e| e["event"] == "end" && e["reason"] == reason && e["run"] != "run-2-2").count()
    };
    let reason = "the session that started it to talk had ended; stopped by the sweep";

    // cpt mcp is killed outside cpt ask: nothing of it is left to end the peer.
    mcp.kill().unwrap();
    mcp.wait().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(cpt::platform::launch_group_alive(peer), "the peer outlives its server");
    if leaves {
        let until = Instant::now() + Duration::from_secs(10);
        while cpt::platform::alive(peer) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!cpt::platform::alive(peer), "the peer ended by itself");
        assert!(cpt::platform::launch_group_alive(peer), "its helper is left in its group");
    }
    // Its starter still runs: a sweep leaves its peer alone (its agent may start another server).
    let (ok, _, err) = t.cpt(&["sessions"], None);
    assert!(ok, "{err}");
    assert!(cpt::platform::launch_group_alive(peer) && swept(reason) == 0, "a running starter keeps its peer");

    // Then the starter's agent is gone too: the next sweep stops the peer's group, politely.
    agent.kill().unwrap();
    agent.wait().unwrap();
    let (ok, out, err) = t.cpt(&["sessions"], None);
    let left = cpt::platform::launch_group_alive(peer);
    cpt::platform::stop(peer, cpt::platform::Stop::Tree);
    assert!(ok, "{err}");
    let log: Vec<String> = cpt::audit::read(&t.root, None, None).unwrap().iter().map(|e| format!("{} {} {}", e["event"], e["run"], e["reason"])).collect();
    assert!(!left, "nothing of the peer's group is left: {out} {err} {log:#?} term={}", bin.with_file_name("term").exists());
    assert!(leaves || bin.with_file_name("term").exists(), "the peer was asked to end (SIGTERM) first");
    assert_eq!(swept(reason), 1, "the peer's end is recorded with its reason: {out}");
    let starter = cpt::life::run_info(&t.root, "run-2-2").unwrap().unwrap();
    assert_eq!(starter.status, cpt::life::RunStatus::Aborted);
}
