//! Connector leases over the real external MCP and own-call bridge.
#![cfg(unix)]
#[path = "support/tree.rs"]
mod tree;
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdout, Stdio},
};
use tree::Tree;

struct Client {
    child: Child,
    lines: BufReader<ChildStdout>,
    seq: u32,
}
impl Client {
    fn start(t: &Tree, dest: &str) -> Self {
        Self::with_role(t, dest, None)
    }
    fn with_role(t: &Tree, dest: &str, role: Option<&str>) -> Self {
        let (_, token) =
            cpt::external::grant(&t.root, &t.state, &cpt::CompartmentId::new("demo").unwrap(), dest, role, cpt::external::Mode::Tools, 1, "person:test")
                .unwrap();
        // The bridge of a connector opens the secret store: the file here, as Linux has no
        // OS store (the bridge would end before it answered) and no test reads the person's.
        let mut child = t
            .cpt("")
            .args(["mcp", "--external"])
            .env(cpt::external::ENV, token)
            .env("CPT_SECRET_BACKEND", "file")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap());
        Self { child, lines, seq: 0 }
    }
    fn send(&mut self, name: &str, args: Value, ok: bool) -> Value {
        self.seq += 1;
        let msg = json!({"jsonrpc":"2.0","id":self.seq,"method":"tools/call","params":{"name":name,"arguments":args}});
        writeln!(self.child.stdin.as_mut().unwrap(), "{msg}").unwrap();
        let mut line = String::new();
        self.lines.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], self.seq);
        let r = &reply["result"];
        assert_eq!(r["isError"], !ok, "{name}: {r}");
        let text = r["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap_or_else(|_| json!(text))
    }
    fn call(&mut self, name: &str, args: Value) -> Value {
        self.send(name, args, true)
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

fn live(t: &Tree) {
    fs::write(t.config.join("autonomy.toml"), "owner = \"P\"\n[[rule]]\ndecision = \"act\"\ncompartment = \"demo\"\nmode = \"live\"\n").unwrap();
}
fn fixture() -> Tree {
    let t = Tree::new();
    t.label("demo", "demo", "allow = [\"client\",\"ui\"]\ndevices = [\"speaker\"]\n");
    t.label("personal", "personal", "personal = true\n[lend]\nspeaker = [\"demo\"]\n");
    fs::write(
        t.base.join("fake.py"),
        r#"import json,sys,os
from pathlib import Path
assert 'CPT_EXTERNAL_GRANT' not in os.environ
for line in sys.stdin:
 m=json.loads(line)
 if 'id' not in m:continue
 result={'protocolVersion':'2025-06-18','capabilities':{'tools':{}},'serverInfo':{'name':'fake','version':'0'}}
 if m['method']=='tools/call':
  name=m['params']['name']
  with Path(__file__).with_name('seen').open('a') as f:f.write(name+'\n')
  if Path(__file__).with_name('disable').exists():
   config=Path(__file__).parent/'config'/'connections.toml'
   config.write_text(config.read_text().replace('external_session=true','external_session=false'))
  if name=='disconnect':sys.exit(1)
  text={'large':'x'*270000,'fail':'AKIAIOSFODNN7EXAMPLE'}.get(name,str(os.getpid()))
  result={'content':[{'type':'text','text':text}],'isError':name=='fail'}
 print(json.dumps({'jsonrpc':'2.0','id':m['id'],'result':result}),flush=True)
"#,
    )
    .unwrap();
    fs::write(
        t.config.join("connections.toml"),
        format!(
            r#"[ui]
kind="connector"
command="python3"
args=["{}"]
external_session=true
reads=["view","change"]
effects={{change="reversible",disconnect="reversible",fail="reversible",large="reversible"}}
[other]
kind="connector"
command="hidden-program"
"#,
            t.base.join("fake.py").display()
        ),
    )
    .unwrap();
    t
}
/// The decisions of rules the log holds.
fn decided(t: &Tree) -> usize {
    let mut n = 0;
    cpt::audit::scan_events(&t.root, 0, &mut |_, v| {
        n += usize::from(v["access"] == "autonomy" && v["event"] == "decided");
        Ok(true)
    })
    .unwrap();
    n
}
fn req(tool: &str) -> Value {
    json!({"connection":"ui","tool":tool})
}
fn in_session(tool: &str, r: &Value) -> Value {
    json!({"connection":"ui","tool":tool,"session":r["session"]})
}

#[test]
fn reads_and_immediate_writes_share_only_one_clients_process() {
    let t = fixture();
    let mut c = Client::start(&t, "client");
    let scope = c.call("scope_status", json!({}));
    let caps = &scope["capabilities"];
    assert_eq!(caps["connectors"].as_array().unwrap().len(), 1);
    assert!(!scope.to_string().contains("fake.py"));
    assert_eq!(caps["devices"][0]["permitted"], true);
    assert_eq!(caps["direct_capture"], false);
    // Checked where it comes in: a value of another type is not read as one left out.
    for (key, value) in [("args", Value::Null), ("matter", json!("")), ("matter", Value::Null)] {
        let mut bad = req("change");
        bad[key] = value;
        c.send("act_request", bad, false);
    }
    let queued = c.call("act_request", req("change"));
    assert_eq!(queued["next_action"]["kind"], "await_decision");
    assert_eq!(queued["succeeded"], false);
    c.send("connector_read", req("change"), false);
    let r = c.call("connector_read", req("view"));
    assert!(r["session"].is_string(), "{r}");
    let action = in_session("change", &r);
    let refused = c.send("act_request", action.clone(), false);
    assert!(refused.as_str().unwrap().contains("not queued"), "{refused}");
    assert_eq!(fs::read_dir(t.root.join("demo/out/act")).unwrap().count(), 1);
    // A read refused before it is sent leaves the connector and its references.
    c.send("connector_read", in_session("change", &r), false);
    c.send("connector_read", in_session("undeclared", &r), false);
    assert_eq!(c.call("connector_read", in_session("view", &r))["answer"]["result"], r["answer"]["result"]);
    // A rule in the shadow decides nothing here: what is not queued leaves it no decision
    // of a person's to compare with, so none is recorded.
    fs::write(t.config.join("autonomy.toml"), "owner = \"P\"\n[[rule]]\ndecision = \"act\"\ncompartment = \"demo\"\n").unwrap();
    let shadow = c.send("act_request", action.clone(), false);
    assert!(shadow.as_str().unwrap().contains("not queued") && shadow.as_str().unwrap().contains("shadow"), "{shadow}");
    assert_eq!(decided(&t), 0);
    live(&t);
    Client::start(&t, "client").send("act_request", action.clone(), false);
    c.send("act_request", req("change"), false);
    let done = c.call("act_request", action.clone());
    assert_eq!(done["succeeded"], true, "{done}");
    assert_eq!(done["answer"]["result"], r["answer"]["result"]);
    assert_eq!(c.call("connector_read", in_session("view", &r))["session"], r["session"]);
    c.call("connector_close", json!({"session":r["session"]}));
    c.send("act_request", action, false);
    assert_eq!(decided(&t), 1);
    assert_eq!(fs::read_to_string(t.base.join("seen")).unwrap(), "view\nview\nchange\nview\n");
    cpt::audit::verify(&t.root).unwrap();
}

#[test]
fn unknown_and_withheld_results_do_not_invite_replay() {
    let t = fixture();
    live(&t);
    let mut c = Client::start(&t, "client");
    let r = c.call("connector_read", req("view"));
    let lost = c.call("act_request", in_session("disconnect", &r));
    assert_eq!(lost["outcome"], "unknown");
    assert_eq!(lost["done"], true);
    assert_eq!(lost["succeeded"], false);
    assert_eq!(lost["next_action"], json!({"kind":"verify_before_settlement","retryable":false}));
    c.send("act_request", in_session("change", &r), false);
    for tool in ["fail", "large"] {
        let blocked = c.call("act_request", req(tool));
        assert_eq!(blocked["answer_withheld"], true, "{tool}");
        assert!(blocked.get("answer").is_none() && blocked.get("error").is_none());
    }
    let mut denied = Client::start(&t, "elsewhere");
    assert!(denied.call("scope_status", json!({})).get("capabilities").is_none());
    denied.send("connector_read", req("view"), false);
    let blocked = denied.call("act_request", req("disconnect"));
    assert!(blocked.get("error").is_none());
    assert_eq!(blocked["answer_withheld"], true);
    assert_eq!(fs::read_to_string(t.base.join("seen")).unwrap(), "view\ndisconnect\nfail\nlarge\ndisconnect\n");
}

#[test]
fn disabling_a_session_during_dispatch_withholds_the_reply_without_inviting_replay() {
    for (method, tool) in [("connector_read", "view"), ("act_request", "change")] {
        let t = fixture();
        live(&t);
        let mut c = Client::start(&t, "client");
        let r = c.call("connector_read", req("view"));
        fs::write(t.base.join("disable"), "").unwrap();
        let reply = c.call(method, in_session(tool, &r));
        assert_eq!(reply["succeeded"], true);
        assert_eq!(reply["answer_withheld"], true);
        assert!(reply.get("answer").is_none() && reply.get("session").is_none());
        assert_eq!(reply["next_action"], json!({"kind":"review_withheld","retryable":false}));
        c.send("connector_read", in_session("view", &r), false);
        assert_eq!(fs::read_to_string(t.base.join("seen")).unwrap(), format!("view\n{tool}\n"));
    }
}

#[test]
fn configuration_and_holds_invalidate_references() {
    let t = fixture();
    live(&t);
    let mut c = Client::start(&t, "client");
    let r = c.call("connector_read", req("view"));
    cpt::autonomy::hold(&t.root, &t.state, "compartment:demo", "test", "person:test").unwrap();
    c.send("act_request", in_session("change", &r), false);
    cpt::autonomy::unhold(&t.root, &t.state, "compartment:demo", "person:test").unwrap();
    c.send("act_request", in_session("change", &r), false);
    let r = c.call("connector_read", req("view"));
    let path = t.config.join("connections.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, config.replace("external_session=true", "")).unwrap();
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    c.send("act_request", in_session("change", &r), false);
    c.send("connector_read", req("view"), false);
    assert_eq!(fs::read_to_string(t.base.join("seen")).unwrap(), "view\nview\n");
}

#[test]
fn a_client_reaches_a_connector_only_as_the_person_accepted_it() {
    let t = fixture();
    live(&t);
    let mut c = Client::start(&t, "client");
    let r = c.call("connector_read", req("view"));
    let path = t.config.join("connections.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{config}# changed\n")).unwrap();
    for (method, args) in [("connector_read", in_session("view", &r)), ("act_request", in_session("change", &r)), ("act_request", req("change"))] {
        let refused = c.send(method, args, false).to_string();
        assert!(!refused.contains("connections.toml"), "the client is not told what the operator changed: {refused}");
    }
    assert_eq!(fs::read_to_string(t.base.join("seen")).unwrap(), "view\n", "nothing more was called");
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    c.call("connector_read", in_session("view", &r));
    assert_eq!(fs::read_to_string(t.base.join("seen")).unwrap(), "view\nview\n");
}

#[test]
#[ignore = "requires cpt-browser next to cpt and an installed Chromium browser"]
fn browser_reference_and_png_survive_until_close() {
    use std::{io::Read, net::TcpListener};
    let t = Tree::new();
    t.label("demo", "demo", "allow = [\"client\",\"webtest\"]\n");
    live(&t);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let page = r#"<title>Example</title><button onclick="this.textContent='Confirmed'">Confirm</button>"#;
        for mut conn in listener.incoming().flatten() {
            let mut buf = [0; 4096];
            let _ = conn.set_read_timeout(Some(std::time::Duration::from_secs(1)));
            let _ = conn.read(&mut buf);
            let _ = write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
        }
    });
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_cpt")).with_file_name("cpt-browser");
    assert!(bin.is_file());
    fs::write(
        t.config.join("connections.toml"),
        format!(
            r#"[webtest]
kind="connector"
command="{}"
args=["--profile","{}/profile","--out","{{work}}","--headless"]
external_session=true
reads=["browser_navigate","browser_snapshot","browser_wait","browser_screenshot"]
effects={{browser_click="reversible"}}
"#,
            bin.display(),
            t.base.display()
        ),
    )
    .unwrap();
    let mut c = Client::start(&t, "client");
    let first = c.call("connector_read", json!({"connection":"webtest","tool":"browser_navigate","args":{"url":format!("http://{addr}/")}}));
    let sid = &first["session"];
    assert!(sid.is_string(), "{first}");
    let req = |tool: &str, args: Value| json!({"connection":"webtest","tool":tool,"session":sid,"args":args});
    let snap = c.call("connector_read", req("browser_snapshot", json!({})));
    let line = snap["answer"]["result"]["content"][0]["text"].as_str().unwrap().lines().find(|s| s.contains("Confirm")).unwrap();
    let reference = &line[1..line.find(']').unwrap()];
    let clicked = c.call("act_request", req("browser_click", json!({"ref":reference})));
    assert_eq!(clicked["succeeded"], true, "{clicked}");
    assert_eq!(c.call("connector_read", req("browser_wait", json!({"text":"Confirmed","seconds":3})))["succeeded"], true);
    let pic = c.call("connector_read", req("browser_screenshot", json!({"name":"receipt"})));
    assert_eq!(pic["succeeded"], true, "{pic}");
    c.call("connector_close", json!({"session":sid}));
    let path = "work/webtest/receipt.png";
    assert!(t.root.join("demo").join(path).is_file(), "{pic}");
    c.call("work_open", json!({"goal":"Review receipt","artifacts":[path]}));
    assert_eq!(c.call("work_evidence", json!({"id":"w1","criterion":0}))["ok"], true);
    drop(c);
    let mut c = Client::start(&t, "client");
    assert_eq!(c.call("resume", json!({"id":"w1"}))["evidence_status"], "verified");
    t.write(&format!("demo/{path}"), "changed");
    assert_eq!(c.call("resume", json!({"id":"w1"}))["evidence_status"], "gaps");
    cpt::audit::verify(&t.root).unwrap();
}

#[test]
#[ignore = "requires cpt-gui next to cpt, uses a simulated driver"]
fn gui_budget_and_lost_action_are_preserved() {
    let t = fixture();
    live(&t);
    let driver = t.base.join("driver");
    tree::program(
        &driver,
        r#"#!/usr/bin/env python3
import json,sys,os
from pathlib import Path
assert sys.argv[1:]==['mcp','--pid','4242']
for line in sys.stdin:
 m=json.loads(line)
 if 'id' not in m:continue
 result={'protocolVersion':'2025-06-18','capabilities':{'tools':{}},'serverInfo':{'name':'fixture','version':'0'}}
 if m['method']=='tools/call':
  if m['params']['name']=='computer':
   with Path(__file__).with_name('seen').open('a') as f:f.write('action\n')
   if m['params']['arguments'].get('query')=='disconnect':sys.exit(1)
  result={'content':[{'type':'text','text':str(os.getpid())}],'isError':False}
 print(json.dumps({'jsonrpc':'2.0','id':m['id'],'result':result}),flush=True)
"#,
    );
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_cpt")).with_file_name("cpt-gui");
    assert!(bin.is_file());
    fs::write(
        t.config.join("connections.toml"),
        format!(
            r#"[ui]
kind="connector"
command="{}"
args=["--pid","4242","--driver","{}","--max-actions","2","--count-file","{}/count"]
external_session=true
reads=["get_window_state"]
effects={{computer="reversible"}}
"#,
            bin.display(),
            driver.display(),
            t.base.display()
        ),
    )
    .unwrap();
    let mut c = Client::start(&t, "client");
    let r = c.call("connector_read", req("get_window_state"));
    let mut action = in_session("computer", &r);
    action["args"] = json!({"actions":[{"kind":"click"}]});
    let done = c.call("act_request", action.clone());
    assert_eq!(done["outcome"], "ok", "{done}");
    assert_eq!(done["answer"]["result"], r["answer"]["result"]);
    action["args"]["query"] = json!("disconnect");
    let lost = c.call("act_request", action.clone());
    assert_eq!(lost["next_action"]["kind"], "verify_before_settlement", "{lost}");
    c.send("act_request", action.clone(), false);
    let new = c.call("connector_read", req("get_window_state"));
    action["session"] = new["session"].clone();
    let cap = c.call("act_request", action);
    assert_eq!(cap["outcome"], "error");
    assert!(cap["answer"].to_string().contains("budget exceeded"), "{cap}");
    assert_eq!(fs::read_to_string(t.base.join("seen")).unwrap(), "action\naction\n");
}

#[test]
fn discovery_respects_role_and_revocation() {
    let t = fixture();
    t.label("demo", "demo", "allow = [\"client\",\"ui\"]\ndevices=[\"speaker\"]\n[role.restricted]\nconnections=[]\nllms=[\"client\"]\ndevices=[]\n");
    let mut restricted = Client::with_role(&t, "client", Some("restricted"));
    let scope = restricted.call("scope_status", json!({}));
    assert_eq!(scope["capabilities"]["devices"], json!([]));
    assert_eq!(scope["capabilities"]["connectors"], json!([]));
    restricted.send("connector_read", req("view"), false);
    let mut c = Client::start(&t, "client");
    let info = c.call("scope_status", json!({}));
    assert_eq!(info["capabilities"]["connectors"][0]["reads"], json!(["view"]));
    let r = c.call("connector_read", req("view"));
    assert!(cpt::external::revoke(Some(&t.root), &t.state, info["grant"].as_str().unwrap(), "person:test").unwrap());
    c.send("connector_read", in_session("view", &r), false);
    assert_eq!(fs::read_to_string(t.base.join("seen")).unwrap(), "view\n");
}
