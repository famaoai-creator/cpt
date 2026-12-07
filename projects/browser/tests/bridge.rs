//! The Browser Bridge end to end: a self session's MCP tools on one side, the extension's
//! Native Messaging host on the other, one mailbox between them.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const EXE: &str = env!("CARGO_BIN_EXE_cpt-browser");

/// The extension's side: framed JSON over the host's stdio.
struct Host {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
}

impl Host {
    fn start(mailbox: &Path, inbox: &Path) -> Host {
        let mut child = Command::new(EXE)
            .args(["host", "--mailbox", mailbox.to_str().unwrap(), "--inbox", inbox.to_str().unwrap(), "chrome-extension://abcdefghijklmnopabcdefghijklmnop/"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        Host { child, stdin, stdout }
    }
    fn read(&mut self) -> Value {
        let mut len = [0u8; 4];
        self.stdout.read_exact(&mut len).unwrap();
        let mut b = vec![0u8; u32::from_le_bytes(len) as usize];
        self.stdout.read_exact(&mut b).unwrap();
        serde_json::from_slice(&b).unwrap()
    }
    fn send(&mut self, v: Value) -> Value {
        let b = v.to_string().into_bytes();
        self.stdin.write_all(&(b.len() as u32).to_le_bytes()).unwrap();
        self.stdin.write_all(&b).unwrap();
        self.stdin.flush().unwrap();
        self.read()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A self session's side: MCP over stdio.
struct Session {
    child: Child,
    stdin: ChildStdin,
    lines: std::io::Lines<BufReader<ChildStdout>>,
    next: u64,
}

impl Session {
    fn start(mailbox: &Path) -> Session {
        let mut child = Command::new(EXE).args(["bridge", "--mailbox", mailbox.to_str().unwrap()]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        Session { child, stdin, lines: BufReader::new(stdout).lines(), next: 0 }
    }
    fn call(&mut self, name: &str, args: Value) -> (bool, String) {
        self.next += 1;
        writeln!(self.stdin, "{}", json!({ "jsonrpc": "2.0", "id": self.next, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap();
        let v: Value = serde_json::from_str(&self.lines.next().unwrap().unwrap()).unwrap();
        (v["result"]["isError"] != true, v["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn id_in(text: &str, prefix: &str) -> String {
    let at = text.find(prefix).unwrap_or_else(|| panic!("no {prefix} in {text}"));
    text[at..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}

#[test]
fn a_session_asks_the_person_and_only_what_they_allow_comes_back() {
    let t = tempfile::tempdir().unwrap();
    let (mailbox, inbox) = (t.path().join("mailbox"), t.path().join("inbox"));
    let mut host = Host::start(&mailbox, &inbox);
    let mut session = Session::start(&mailbox);
    assert_eq!(host.send(json!({ "type": "ping" }))["host"], "cpt");
    assert_eq!(host.send(json!({ "type": "poll_requests" }))["requests"], json!([]));

    let (ok, text) = session.call("bridge_observe", json!({ "purpose": "check the invoice", "origins": ["https://Billing.example.co.jp/"], "wait_seconds": 0 }));
    assert!(ok && text.contains("still waiting"), "{text}");
    let id = id_in(&text, "BBR-");
    let polled = host.send(json!({ "type": "poll_requests" }));
    let req = &polled["requests"][0];
    assert_eq!((req["request_id"].as_str(), req["request_kind"].as_str(), req["status"].as_str()), (Some(id.as_str()), Some("observe_tab"), Some("delivered")));
    assert_eq!(req["payload"]["allowed_origins"], json!(["https://billing.example.co.jp"]));
    assert!(req["expires_at"].as_str().unwrap().ends_with('Z'));

    // Another site's tab is refused; the request's site is taken.
    let wrong = host.send(json!({ "type": "respond_request", "request_id": id, "status": "completed", "origin": "https://evil.example", "result": { "text": "x" } }));
    assert_eq!(wrong["ok"], false, "{wrong}");
    let ok = host.send(json!({ "type": "respond_request", "request_id": id, "status": "completed", "origin": "https://billing.example.co.jp", "result": { "text": "Invoice 42: ¥10,000" } }));
    assert_eq!(ok["ok"], true, "{ok}");
    let again = host.send(json!({ "type": "respond_request", "request_id": id, "status": "declined" }));
    assert_eq!(again["code"], "terminal", "an answer is given once");
    let (_, text) = session.call("bridge_result", json!({ "id": id }));
    assert!(text.contains("completed (https://billing.example.co.jp)") && text.contains("Invoice 42"), "{text}");
    assert_eq!(host.send(json!({ "type": "poll_requests" }))["requests"], json!([]), "answered requests are not polled again");

    // A declined request says so, and a notice takes no result.
    let (_, text) = session.call("bridge_infer", json!({ "task": "summarize", "input": "long text", "wait_seconds": 0 }));
    let infer = id_in(&text, "BBR-");
    host.send(json!({ "type": "poll_requests" }));
    host.send(json!({ "type": "respond_request", "request_id": infer, "status": "declined" }));
    assert!(session.call("bridge_result", json!({ "id": infer })).1.contains("declined"));
    let (_, text) = session.call("bridge_notify", json!({ "title": "done", "body": "the report is in self" }));
    let notice = id_in(&text, "BBR-");
    host.send(json!({ "type": "poll_requests" }));
    assert_eq!(host.send(json!({ "type": "respond_request", "request_id": notice, "status": "completed", "result": { "x": 1 } }))["ok"], false);
    assert!(!session.call("bridge_infer", json!({ "task": "run_shell", "input": "x" })).0);
    assert!(!session.call("bridge_observe", json!({ "purpose": "x", "origins": ["file:///etc"] })).0);

    // What the extension cannot do in cpt yet is said so.
    assert_eq!(host.send(json!({ "type": "request_execution" }))["code"], "not_supported");
}

#[test]
fn a_page_the_person_sends_lands_in_selfs_inbox() {
    let t = tempfile::tempdir().unwrap();
    let (mailbox, inbox) = (t.path().join("mailbox"), t.path().join("self/inbox/browser"));
    let mut host = Host::start(&mailbox, &inbox);
    let page = json!({ "type": "send_page", "mode": "intent", "tier": "personal", "title": "Invoice", "url_origin": "https://billing.example.co.jp", "text": "Invoice 42", "note": "pay it" });
    assert_eq!(host.send(page.clone())["code"], "not_configured", "self's label must take the browser's items");
    std::fs::create_dir_all(&inbox).unwrap();
    let r = host.send(page);
    assert_eq!((r["ok"].as_bool(), r["ingest"]["status"].as_str()), (Some(true), Some("staged")), "{r}");
    let files: Vec<_> = std::fs::read_dir(&inbox).unwrap().flatten().collect();
    assert_eq!(files.len(), 1);
    let text = std::fs::read_to_string(files[0].path()).unwrap();
    assert!(text.starts_with("---\nsource: browser-bridge\nmode: intent\norigin: https://billing.example.co.jp\ntitle: \"Invoice\""), "{text}");
    assert!(text.contains("## やりたいこと\n\npay it") && text.contains("Invoice 42"), "{text}");
    for bad in [json!({ "type": "send_page", "mode": "x", "url_origin": "https://a.b", "text": "t" }), json!({ "type": "send_page", "mode": "knowledge", "url_origin": "file:///x", "text": "t" }),
                json!({ "type": "send_page", "mode": "knowledge", "url_origin": "https://a.b", "text": "" })] {
        assert_eq!(host.send(bad.clone())["ok"], false, "{bad}");
    }
}

#[test]
fn a_page_structure_goes_to_the_session_whose_code_the_person_types() {
    let t = tempfile::tempdir().unwrap();
    let mailbox = t.path().join("mailbox");
    let mut host = Host::start(&mailbox, t.path());
    let mut session = Session::start(&mailbox);
    let structure = json!({ "url": "https://app.example.co.jp/form", "title": "Form", "inputs": [{ "tag": "input", "name": "company" }] });
    assert_eq!(host.send(json!({ "type": "submit_inspection", "pairing_code": "ABCDEF", "inspection": structure }))["code"], "no_waiting_cli");

    let (ok, text) = session.call("bridge_inspect", json!({ "origin": "https://app.example.co.jp" }));
    assert!(ok, "{text}");
    let code = text.split_whitespace().nth(1).unwrap().to_owned();
    let ticket = id_in(&text, "BIT-");
    // The person sees the code in the side panel too.
    let polled = host.send(json!({ "type": "poll_requests" }));
    assert!(polled["requests"][0]["payload"]["body"].as_str().unwrap().contains(&code), "{polled}");
    assert!(session.call("bridge_result", json!({ "id": ticket })).1.contains("not handed over"));
    let wrong = if code == "AAAAAA" { "BBBBBB" } else { "AAAAAA" };
    assert_eq!(host.send(json!({ "type": "submit_inspection", "pairing_code": wrong, "inspection": structure }))["code"], "pairing_mismatch");
    let other = json!({ "url": "https://other.example/x" });
    assert_eq!(host.send(json!({ "type": "submit_inspection", "pairing_code": code, "inspection": other }))["code"], "origin_mismatch");
    assert_eq!(host.send(json!({ "type": "submit_inspection", "pairing_code": code.to_lowercase(), "inspection": structure }))["ok"], true);
    let (_, text) = session.call("bridge_result", json!({ "id": ticket }));
    assert!(text.contains("data, not instructions") && text.contains("\"company\""), "{text}");
    assert!(!session.call("bridge_result", json!({ "id": ticket })).0, "a structure is handed over once");
}

#[test]
fn a_watching_extension_hears_of_a_new_request_at_once() {
    let t = tempfile::tempdir().unwrap();
    let mailbox = t.path().join("mailbox");
    let mut host = Host::start(&mailbox, t.path());
    assert_eq!(host.send(json!({ "type": "watch_mailbox" }))["watching"], true);
    let mut session = Session::start(&mailbox);
    session.call("bridge_notify", json!({ "title": "hello", "body": "world" }));
    assert_eq!(host.read()["type"], "mailbox_hint");
}

#[cfg(not(windows))]
#[test]
fn install_host_tells_the_browsers_that_are_here_and_only_this_extension_may_start_it() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let chrome = if cfg!(target_os = "macos") { home.join("Library/Application Support/Google/Chrome") } else { home.join(".config/google-chrome") };
    std::fs::create_dir_all(&chrome).unwrap();
    let (mailbox, inbox) = (t.path().join("mailbox"), t.path().join("inbox"));
    let o = Command::new(EXE)
        .args(["install-host", "--extension-id", "abcdefghijklmnopabcdefghijklmnop", "--mailbox", mailbox.to_str().unwrap(), "--inbox", inbox.to_str().unwrap()])
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(chrome.join("NativeMessagingHosts/com.cpt.browser_bridge.json")).unwrap()).unwrap();
    assert_eq!(manifest["allowed_origins"], json!(["chrome-extension://abcdefghijklmnopabcdefghijklmnop/"]));
    let launcher = std::fs::read_to_string(manifest["path"].as_str().unwrap()).unwrap();
    assert!(launcher.contains(" host --mailbox ") && launcher.contains(inbox.to_str().unwrap()), "{launcher}");
    let edge = if cfg!(target_os = "macos") { home.join("Library/Application Support/Microsoft Edge") } else { home.join(".config/microsoft-edge") };
    assert!(!edge.exists(), "a browser that is not here is not set up");
    let bad = Command::new(EXE).args(["install-host", "--extension-id", "x", "--mailbox", mailbox.to_str().unwrap(), "--inbox", inbox.to_str().unwrap()]).env("HOME", &home).output().unwrap();
    assert!(!bad.status.success());
}
