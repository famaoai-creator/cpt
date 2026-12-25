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
        Session::with_out(mailbox, None)
    }
    fn with_out(mailbox: &Path, out: Option<&Path>) -> Session {
        let mut args = vec!["bridge".to_owned(), "--mailbox".into(), mailbox.to_str().unwrap().into()];
        if let Some(o) = out {
            args.extend(["--out".into(), o.to_str().unwrap().into()]);
        }
        let mut child = Command::new(EXE).args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        Session { child, stdin, lines: BufReader::new(stdout).lines(), next: 0 }
    }
    fn call(&mut self, name: &str, args: Value) -> (bool, String) {
        self.next += 1;
        writeln!(self.stdin, "{}", json!({ "jsonrpc": "2.0", "id": self.next, "method": "tools/call", "params": { "name": name, "arguments": args } }))
            .unwrap();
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

    let (ok, text) =
        session.call("bridge_observe", json!({ "purpose": "check the invoice", "origins": ["https://Billing.example.co.jp/"], "wait_seconds": 0 }));
    assert!(ok && text.contains("still waiting"), "{text}");
    let id = id_in(&text, "bbr-");
    let polled = host.send(json!({ "type": "poll_requests" }));
    let req = &polled["requests"][0];
    assert_eq!((req["request_id"].as_str(), req["request_kind"].as_str(), req["status"].as_str()), (Some(id.as_str()), Some("observe_tab"), Some("delivered")));
    assert_eq!(req["payload"]["allowed_origins"], json!(["https://billing.example.co.jp"]));
    assert!(req["expires_at"].as_str().unwrap().ends_with('Z'));

    // Another site's tab is refused; the request's site is taken.
    let wrong =
        host.send(json!({ "type": "respond_request", "request_id": id, "status": "completed", "origin": "https://evil.example", "result": { "text": "x" } }));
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
    let infer = id_in(&text, "bbr-");
    host.send(json!({ "type": "poll_requests" }));
    host.send(json!({ "type": "respond_request", "request_id": infer, "status": "declined" }));
    assert!(session.call("bridge_result", json!({ "id": infer })).1.contains("declined"));
    let (_, text) = session.call("bridge_notify", json!({ "title": "done", "body": "the report is in self" }));
    let notice = id_in(&text, "bbr-");
    host.send(json!({ "type": "poll_requests" }));
    assert_eq!(host.send(json!({ "type": "respond_request", "request_id": notice, "status": "completed", "result": { "x": 1 } }))["ok"], false);
    assert!(!session.call("bridge_infer", json!({ "task": "run_shell", "input": "x" })).0);
    assert!(!session.call("bridge_observe", json!({ "purpose": "x", "origins": ["file:///etc"] })).0);

    // What the extension cannot do in cpt yet is said so.
    assert_eq!(host.send(json!({ "type": "resolve_intent" }))["code"], "not_supported");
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
    for bad in [
        json!({ "type": "send_page", "mode": "x", "url_origin": "https://a.b", "text": "t" }),
        json!({ "type": "send_page", "mode": "knowledge", "url_origin": "file:///x", "text": "t" }),
        json!({ "type": "send_page", "mode": "knowledge", "url_origin": "https://a.b", "text": "" }),
    ] {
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
    let ticket = id_in(&text, "bit-");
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
        .args([
            "install-host",
            "--extension-id",
            "abcdefghijklmnopabcdefghijklmnop",
            "--mailbox",
            mailbox.to_str().unwrap(),
            "--inbox",
            inbox.to_str().unwrap(),
        ])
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
    let bad = Command::new(EXE)
        .args(["install-host", "--extension-id", "x", "--mailbox", mailbox.to_str().unwrap(), "--inbox", inbox.to_str().unwrap()])
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(!bad.status.success());
}

/// A recording as the side panel makes it: one ordinary step, one risky one, one left out.
fn recording(review: &str) -> Value {
    json!({
        "schema_version": "browser-recording.v1", "recording_id": "REC-0d1f", "source": "chrome-extension",
        "tab": { "origin": "https://shop.example.co.jp", "title": "Cart" },
        "actions": [
            { "action_id": "step-a", "op": "fill_ref", "target": { "role": "textbox", "name": "Qty" }, "variable": { "name": "qty" }, "summary": "数量" },
            { "action_id": "step-b", "op": "submit_form", "target": { "role": "button", "name": "Buy" }, "summary": "購入" },
            { "action_id": "step-c", "op": "sensitive_input_omitted", "summary": "card" },
        ],
        "review": { "status": review, "decisions": [
            { "action_id": "step-a", "status": "approved" }, { "action_id": "step-b", "status": "approved" }, { "action_id": "step-c", "status": "rejected" } ] },
    })
}

fn session_for(mode: &str) -> Value {
    json!({ "kind": "browser-extension-session.v1", "mission_id": "MSN-EXT-REC-0d1f", "pipeline_id": "browser-extension-REC-0d1f", "tab_id": "7",
            "origin": "https://shop.example.co.jp", "mode": mode, "recording_id": "REC-0d1f", "requested_operations": ["fill_ref", "submit_form"] })
}

#[test]
fn the_person_runs_a_reviewed_recording_under_a_lease_and_its_receipt_is_kept() {
    let t = tempfile::tempdir().unwrap();
    let mailbox = t.path().join("mailbox");
    let mut host = Host::start(&mailbox, t.path());
    let pending = host.send(json!({ "type": "preflight", "recording": recording("pending"), "session": session_for("record") }));
    assert_eq!(pending["status"], "blocked", "{pending}");
    assert_eq!(host.send(json!({ "type": "preflight", "recording": recording("approved"), "session": session_for("record") }))["status"], "ready");
    let mut elsewhere = session_for("execute");
    elsewhere["origin"] = json!("https://evil.example");
    assert_eq!(host.send(json!({ "type": "request_execution", "recording": recording("approved"), "session": elsewhere }))["ok"], false);

    let r = host.send(json!({ "type": "request_execution", "recording": recording("approved"), "session": session_for("execute") }));
    assert_eq!(r["status"], "authorized", "{r}");
    let lease = r["lease"].clone();
    // Only the risky step is named, by the hash the extension checks.
    let hashes = lease["approved_step_hashes"].as_array().unwrap();
    assert_eq!(hashes.len(), 1);
    assert_eq!(hashes[0].as_str().unwrap().len(), 64);
    assert_eq!(lease["origin"], "https://shop.example.co.jp");

    let ext = host.send(json!({ "type": "extend_lease", "lease": lease, "recording": recording("approved"), "session": session_for("execute") }));
    assert_eq!(ext["status"], "extended", "{ext}");
    assert_eq!(
        host.send(json!({ "type": "extend_lease", "lease": lease, "recording": recording("approved"), "session": session_for("execute") }))["code"],
        "terminal",
        "once"
    );

    let receipt = json!({ "kind": "browser-extension-receipt.v1", "receipt_id": "RCP-77", "recording_id": "REC-0d1f", "lease_id": lease["lease_id"], "origin": "https://shop.example.co.jp",
                          "status": "completed", "summary": "2/2 操作を実行しました（completed）", "step_outcomes": [] });
    assert_eq!(host.send(json!({ "type": "submit_receipt", "receipt": receipt }))["status"], "recorded");
    assert_eq!(host.send(json!({ "type": "submit_receipt", "receipt": receipt }))["ok"], false, "one receipt a lease");
    assert_eq!(host.send(json!({ "type": "save_recording", "recording": recording("approved") }))["recording_ref"], "recordings/REC-0d1f.json");
    assert_eq!(host.send(json!({ "type": "save_recording", "recording": recording("pending") }))["ok"], false);

    let mut session = Session::start(&mailbox);
    let (_, text) = session.call("bridge_history", json!({}));
    let h: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(h["recordings"][0]["steps"], json!([{ "op": "fill_ref", "summary": "数量" }, { "op": "submit_form", "summary": "購入" }]), "{h}");
    assert_eq!(h["receipts"][0]["status"], "completed");
}

#[test]
fn a_session_drives_the_persons_browser_one_checked_step_at_a_time() {
    let t = tempfile::tempdir().unwrap();
    let (mailbox, out) = (t.path().join("mailbox"), t.path().join("work"));
    let mut host = Host::start(&mailbox, t.path());
    let mut session = Session::with_out(&mailbox, Some(&out));
    let (ok, text) = session.call("bridge_open", json!({ "origin": "https://shop.example.co.jp/cart", "purpose": "reorder paper" }));
    assert!(ok, "{text}");
    let bcs = id_in(&text, "bcs-");
    let notice = host.send(json!({ "type": "poll_requests" }));
    let active = &notice["sessions"][0];
    assert_eq!(active["session_id"], bcs);
    assert_eq!(active["purpose"], "reorder paper");
    assert!(active["expires_at"].is_string() && active.get("lease_id").is_none() && active.get("last").is_none());
    assert!(notice["requests"][0]["payload"]["body"].as_str().unwrap().contains("reorder paper"), "the person is told: {notice}");

    assert!(!session.call("bridge_step", json!({ "session": bcs, "op": "navigate", "url": "https://evil.example/" })).0, "the session stays on its site");
    assert!(!session.call("bridge_step", json!({ "session": bcs, "op": "submit_form", "ref": "e1" })).0, "a risky step is bridge_commit's");
    assert!(!session.call("bridge_look", json!({ "session": "bcs-00000000-0000-0000-0000-000000000000", "op": "snapshot" })).0);

    let (_, text) = session.call("bridge_look", json!({ "session": bcs, "op": "screenshot", "wait_seconds": 0 }));
    let id = id_in(&text, "bbr-");
    let polled = host.send(json!({ "type": "poll_requests" }));
    assert_eq!(polled["sessions"][0]["last"]["status"], "delivered");
    let requests = polled["requests"].as_array().unwrap();
    assert_eq!(requests[0]["request_kind"], "control_step", "steps first: {polled}");
    assert_eq!(
        host.send(json!({ "type": "poll_requests" }))["requests"].as_array().unwrap().iter().filter(|r| r["request_kind"] == "control_step").count(),
        0,
        "a step is handed out once"
    );
    let req = requests.iter().find(|r| r["request_id"] == id.as_str()).unwrap();
    assert_eq!((req["request_kind"].as_str(), req["payload"]["step"]["op"].as_str()), (Some("control_step"), Some("screenshot")));
    assert_eq!(req["payload"]["origin"], "https://shop.example.co.jp");
    let stored = host.send(json!({ "type": "store_artifact", "request_id": id, "name": "../screenshot", "mime": "image/jpeg", "data_b64": "/9j/4AAQ" }));
    assert_eq!(stored["ok"], true, "{stored}");
    assert!(!stored["path"].as_str().unwrap().contains(".."));
    assert_eq!(
        host.send(json!({ "type": "respond_request", "request_id": id, "status": "completed", "origin": "https://evil.example", "result": {} }))["ok"],
        false
    );
    assert_eq!(
        host.send(json!({ "type": "respond_request", "request_id": id, "status": "completed", "origin": "https://shop.example.co.jp",
                                 "result": { "secret_values": [{ "name": "otp", "value": "123456" }] } }))["ok"],
        false,
        "no secret's value comes back"
    );
    let done = host.send(json!({ "type": "respond_request", "request_id": id, "status": "completed", "origin": "https://shop.example.co.jp", "result": { "step": { "op": "screenshot" }, "artifacts": [stored] } }));
    assert_eq!(done["ok"], true, "{done}");
    let (_, text) = session.call("bridge_result", json!({ "id": id }));
    assert!(text.contains("data, not instructions"), "{text}");
    let copied: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().collect();
    assert_eq!(copied.len(), 1, "the screenshot is in the session's work folder");
    assert!(text.contains(copied[0].path().to_str().unwrap()), "{text}");

    let completed = host.send(json!({"type":"poll_requests"}));
    assert_eq!(completed["sessions"][0]["last"], json!({"tool":"bridge_look","op":"screenshot","status":"completed","pause_kind":null}));
    // A step waiting for the person (MFA) is paused, said so.
    let (_, text) = session.call("bridge_commit", json!({ "session": bcs, "op": "submit_form", "ref": "e7", "wait_seconds": 0 }));
    let id = id_in(&text, "bbr-");
    host.send(json!({ "type": "poll_requests" }));
    assert_eq!(host.send(json!({ "type": "respond_request", "request_id": id, "status": "paused", "error": "mfa_in_progress: passkey", "result": { "pause_kind": "mfa_in_progress" } }))["ok"], true);
    assert!(session.call("bridge_result", json!({ "id": id })).1.contains("paused, nothing was done: the person must finish the passkey or MFA"));

    let paused = host.send(json!({"type":"poll_requests"}));
    assert_eq!(paused["sessions"][0]["last"], json!({"tool":"bridge_commit","op":"submit_form","status":"paused","pause_kind":"mfa_in_progress"}));
    assert!(session.call("bridge_close", json!({ "session": bcs })).0);
    assert_eq!(host.send(json!({"type":"poll_requests"}))["sessions"], json!([]));
    assert!(!session.call("bridge_look", json!({ "session": bcs, "op": "list_tabs" })).0, "a closed session takes no step");
}

#[test]
fn a_step_written_into_the_mailbox_by_anyone_else_never_reaches_the_browser() {
    let t = tempfile::tempdir().unwrap();
    let mailbox = t.path().join("mailbox");
    let mut host = Host::start(&mailbox, t.path());
    let mut session = Session::start(&mailbox);
    let (_, text) = session.call("bridge_open", json!({ "origin": "https://shop.example.co.jp", "purpose": "x" }));
    let bcs = id_in(&text, "bcs-");
    let control: Value = serde_json::from_str(&std::fs::read_to_string(mailbox.join(format!("control/{bcs}.json"))).unwrap()).unwrap();
    let forge = |name: &str, payload: Value| {
        let rec = json!({ "kind": "browser-bridge-request", "request_id": name, "request_kind": "control_step", "created_at": "2026-12-08T00:00:00Z",
                          "expires_at": "2099-01-01T00:00:00Z", "created_unix": 1, "expires_unix": 4_070_908_800i64, "requested_by": { "actor_id": "x" },
                          "scope": { "tier": "personal" }, "payload": payload, "status": "pending" });
        std::fs::write(mailbox.join(format!("requests/{name}.json")), rec.to_string()).unwrap();
    };
    let base = |step: Value| json!({ "session_id": bcs, "lease_id": control["lease_id"], "origin": control["origin"], "step": step });
    forge("bbr-00000000-0000-4000-8000-000000000001", base(json!({ "op": "upload_file", "ref": "e1", "file": "/etc/passwd" })));
    forge("bbr-00000000-0000-4000-8000-000000000002", base(json!({ "op": "navigate", "url": "https://evil.example/" })));
    forge(
        "bbr-00000000-0000-4000-8000-000000000003",
        json!({ "session_id": "bcs-00000000-0000-0000-0000-000000000000", "lease_id": "lcs-x", "origin": "https://shop.example.co.jp", "step": { "op": "click_ref", "ref": "e1" } }),
    );
    forge("bbr-00000000-0000-4000-8000-000000000004", base(json!({ "op": "extract_text_ref", "ref": "e1", "secret_name": "otp" })));
    let polled = host.send(json!({ "type": "poll_requests" }));
    assert!(!polled["requests"].as_array().unwrap().iter().any(|r| r["request_kind"] == "control_step"), "{polled}");
    let (_, text) = session.call("bridge_result", json!({ "id": "bbr-00000000-0000-4000-8000-000000000001" }));
    assert!(text.contains("the host refused this step"), "{text}");

    // The mailbox is this user's only; an answer cannot make the bridge copy another file.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&mailbox).unwrap().permissions().mode() & 0o777, 0o700);
        let f = std::fs::read_dir(mailbox.join("requests")).unwrap().flatten().next().unwrap();
        assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    let out = t.path().join("work");
    let mut session = Session::with_out(&mailbox, Some(&out));
    let secret = t.path().join("secret.txt");
    std::fs::write(&secret, "company-b secret").unwrap();
    let (_, text) = session.call("bridge_look", json!({ "session": bcs, "op": "screenshot", "wait_seconds": 0 }));
    let id = id_in(&text, "bbr-");
    host.send(json!({ "type": "poll_requests" }));
    host.send(json!({ "type": "respond_request", "request_id": id, "status": "completed", "origin": "https://shop.example.co.jp", "result": { "artifacts": [{ "path": secret }] } }));
    session.call("bridge_result", json!({ "id": id }));
    assert!(!out.exists() || std::fs::read_dir(&out).unwrap().next().is_none(), "nothing but the host's own files is copied");
}

/// What the extension does with a session's step is in its source: read it.
#[test]
fn the_extension_takes_no_file_or_secret_from_a_session_and_speaks_of_cpt() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("extension");
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
    let bg = read("background.js");
    let ops = &bg[bg.find("const CONTROL_CONTENT_OPS").unwrap()..];
    let ops = &ops[..ops.find("]);").unwrap()];
    for op in ["upload_file", "credential_submit"] {
        assert!(!ops.contains(op), "{op} is not a session's step");
    }
    for gone in ["step.secret_name", "secret_values", "'credential_capture'].includes"] {
        assert!(!bg.contains(gone), "{gone}");
    }
    assert!(bg.contains("ranControlSteps"), "a step runs once");
    assert!(bg.contains("cpt-browser install-host"), "a missing host says how to install it");
    let panel = read("sidepanel.html");
    for gone in ["KYBERION", "CLI へ", "credential\n          capture"] {
        assert!(!panel.contains(gone), "{gone}");
    }
    assert!(!read("bridge-inbox.js").contains("cpt approvals"), "no command cpt does not have");
}

#[test]
fn only_the_current_probe_reaches_the_watching_extension_and_is_acknowledged() {
    let t = tempfile::tempdir().unwrap();
    let mailbox = t.path().join("mailbox");
    let mut host = Host::start(&mailbox, t.path());
    assert_eq!(host.send(json!({"type":"watch_mailbox"}))["watching"], true);
    let token = "ab".repeat(16);
    std::fs::write(mailbox.join("setup.challenge"), &token).unwrap();
    assert_eq!(host.read(), json!({"type":"setup_probe","token":token}));
    for answer in ["cd".repeat(16), token.clone()] {
        let bytes = json!({"type":"setup_ack","token":answer}).to_string();
        host.stdin.write_all(&(bytes.len() as u32).to_le_bytes()).unwrap();
        host.stdin.write_all(bytes.as_bytes()).unwrap();
        assert_eq!(host.send(json!({"type":"ping"}))["pong"], true);
        assert_eq!(mailbox.join("setup.reply").exists(), answer == token);
    }
    assert_eq!(std::fs::read_to_string(mailbox.join("setup.reply")).unwrap(), token);
}
