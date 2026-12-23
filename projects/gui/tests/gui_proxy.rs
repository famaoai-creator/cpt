#![cfg(unix)]

use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

fn write_mock_driver(dir: &std::path::Path, crash_on_action: bool) -> std::path::PathBuf {
    let path = dir.join("mock-cua-driver");
    let script = format!(
        r#"#!/usr/bin/env python3
import json, os, sys
# As cua-driver 0.85.0 does, it takes no other option with --pid.
assert sys.argv[1:4] == ["mcp", "--pid", "4242"] and sys.argv[4:] in ([], ["--foreground"]), f"bad argv: {{sys.argv}}"
print("argv", sys.argv[4:], file=sys.stderr)
crash = {crash}
assert os.environ["DO_NOT_TRACK"] == "1" and os.environ["CUA_DRIVER_RS_TELEMETRY_ENABLED"] == "false"
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    print(json.dumps(msg), file=sys.stderr)
    if mid is None:
        continue
    method = msg.get("method")
    if method == "initialize":
        res = {{"protocolVersion": "2025-06-18", "capabilities": {{"tools": {{}}}}, "serverInfo": {{"name": "cua-driver"}}, "instructions": "drive app"}}
        print(json.dumps({{"jsonrpc": "2.0", "id": mid, "result": res}}), flush=True)
    elif method == "tools/call":
        print(json.dumps({{"jsonrpc": "2.0", "method": "notifications/progress", "params": {{"for": mid}}}}), flush=True)
        print(json.dumps({{"jsonrpc": "2.0", "id": 900, "method": "roots/list"}}), flush=True)
        print(json.dumps({{"jsonrpc": "2.0", "id": 901, "result": {{}}}}), flush=True)
        if msg["params"]["arguments"].get("query") == "capture" and os.environ.get("CUA_DRIVER_ALLOW_CAPTURE_CONSENT_ALERT") != "1":
            print(json.dumps({{"jsonrpc": "2.0", "id": mid, "result": {{"content": [{{"type": "text", "text": "missing driver data. Observe again."}}], "isError": True}}}}), flush=True)
            continue
        if crash and msg.get("params", {{}}).get("arguments", {{}}).get("actions"):
            sys.exit(1)
        print(json.dumps({{"jsonrpc": "2.0", "id": mid, "result": {{"content": [{{"type": "text", "text": f"ok {{mid}}"}}], "isError": False}}}}), flush=True)
    else:
        print(json.dumps({{"jsonrpc": "2.0", "id": mid, "result": {{"ok": True}}}}), flush=True)
"#,
        crash = if crash_on_action { "True" } else { "False" }
    );
    std::fs::write(&path, script).unwrap();
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    path
}

fn run_session(args: &[String], messages: &[Value]) -> (std::process::ExitStatus, Vec<Value>, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cpt-gui")).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        for m in messages {
            writeln!(stdin, "{m}").unwrap();
        }
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    // Without the driver's notifications, which one test counts by itself.
    let replies =
        String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).filter(|v: &Value| v.get("method").is_none()).collect();
    (out.status, replies, String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn proxy_enforces_read_only_foreground_and_action_budget() {
    let d = tempfile::tempdir().unwrap();
    let driver = write_mock_driver(d.path(), false);
    let args = vec!["--pid".into(), "4242".into(), "--driver".into(), driver.display().to_string(), "--read-only".into()];
    let (status, replies, stderr) = run_session(
        &args,
        &[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
            // Observation allowed
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "computer", "arguments": {} } }),
            // Mutating action refused in read-only
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "computer", "arguments": { "actions": [{ "kind": "click" }] } } }),
            // Foreground focus refused by default
            json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "apps", "arguments": { "select": 4242, "focus": true } } }),
        ],
    );
    assert!(status.success(), "{stderr}");
    assert_eq!(replies.len(), 4, "{replies:?}");
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "cpt-gui");
    assert!(replies[0]["result"]["instructions"].as_str().unwrap().contains("pid=4242"));
    assert_eq!(replies[1]["result"]["isError"], false);
    assert_eq!(replies[2]["result"]["isError"], true);
    assert!(replies[2]["result"]["content"][0]["text"].as_str().unwrap().contains("--read-only"));
    assert_eq!(replies[3]["result"]["isError"], true);
    assert!(replies[3]["result"]["content"][0]["text"].as_str().unwrap().contains("--allow-foreground"));

    // Action budget enforces max-actions=1.
    let budget_args = vec!["--pid".into(), "4242".into(), "--driver".into(), driver.display().to_string(), "--max-actions".into(), "1".into()];
    let (status, replies, stderr) = run_session(
        &budget_args,
        &[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "computer", "arguments": { "actions": [{ "kind": "click" }] } } }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "computer", "arguments": { "actions": [{ "kind": "click" }] } } }),
        ],
    );
    assert!(status.success(), "{stderr}");
    assert_eq!(replies[0]["result"]["isError"], false);
    assert_eq!(replies[1]["result"]["isError"], true);
    assert!(replies[1]["result"]["content"][0]["text"].as_str().unwrap().contains("budget exceeded"));
}

#[test]
fn proxy_never_replays_when_driver_disconnects_mid_call() {
    let d = tempfile::tempdir().unwrap();
    let driver = write_mock_driver(d.path(), true);
    let args = vec!["--pid".into(), "4242".into(), "--driver".into(), driver.display().to_string()];
    let (status, replies, stderr) = run_session(
        &args,
        &[json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "computer", "arguments": { "actions": [{ "kind": "click" }] } } })],
    );
    // No answer: cpt records the outcome of the click as unknown, not as an error.
    assert!(!status.success() && replies.is_empty(), "{replies:?}");
    assert!(stderr.contains("may have changed the app"), "{stderr}");
}

fn call(id: u64, tool: &str, args: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": tool, "arguments": args } })
}

#[test]
fn a_call_without_an_id_never_reaches_the_driver() {
    let d = tempfile::tempdir().unwrap();
    let driver = write_mock_driver(d.path(), false);
    let args = ["--pid", "4242", "--read-only", "--driver", driver.to_str().unwrap()].map(str::to_owned);
    let click = json!({ "name": "computer", "arguments": { "actions": [{ "kind": "click" }] } });
    let (status, replies, stderr) = run_session(
        &args,
        &[
            json!({ "jsonrpc": "2.0", "method": "tools/call", "params": click }),
            json!({ "jsonrpc": "2.0", "id": null, "method": "tools/call", "params": click }),
            json!({ "jsonrpc": "2.0", "id": 7, "result": {} }),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            call(1, "click", json!({ "x": 1, "y": 2 })),
            call(2, "type_text", json!({ "text": "hi" })),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }),
        ],
    );
    assert!(status.success(), "{stderr}");
    assert!(!stderr.contains("tools/call") && stderr.contains("notifications/initialized"), "{stderr}");
    let codes: Vec<&Value> = replies.iter().map(|r| &r["error"]["code"]).collect();
    assert_eq!(codes[..2], [&json!(-32600), &json!(-32600)]);
    assert!(replies[2..4].iter().all(|r| r["result"]["isError"] == true), "{replies:?}");
    assert_eq!((replies.len(), &replies[4]["id"]), (5, &json!(3)));
}

#[test]
fn each_answer_goes_to_its_own_request() {
    let d = tempfile::tempdir().unwrap();
    let driver = write_mock_driver(d.path(), false);
    let args = ["--pid", "4242", "--driver", driver.to_str().unwrap()].map(str::to_owned);
    let (status, replies, stderr) = run_session(&args, &[call(1, "computer", json!({})), call(2, "computer", json!({}))]);
    assert!(status.success(), "{stderr}");
    assert_eq!(replies.len(), 2, "{replies:?}");
    for (r, id) in replies.iter().zip([1, 2]) {
        assert_eq!((&r["id"], &r["result"]["content"][0]["text"]), (&json!(id), &json!(format!("ok {id}"))));
    }
    assert_eq!(stderr.matches("answers no requests").count(), 2, "the driver's own requests are declined: {stderr}");
}

#[test]
fn a_count_file_caps_every_process_together() {
    let d = tempfile::tempdir().unwrap();
    let driver = write_mock_driver(d.path(), false);
    let count = d.path().join("count.json");
    let args = ["--pid", "4242", "--driver", driver.to_str().unwrap(), "--max-actions", "3", "--count-file", count.to_str().unwrap()].map(str::to_owned);
    let two = call(1, "computer", json!({ "actions": [{ "kind": "click" }, { "kind": "click" }] }));
    let refused = |msgs: &[Value]| run_session(&args, msgs).1.iter().map(|r| r["result"]["isError"] == true).collect::<Vec<_>>();
    assert_eq!(refused(std::slice::from_ref(&two)), [false]);
    assert_eq!(refused(&[two, call(2, "click", json!({}))]), [true, false], "a second process goes on counting");
    assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(&count).unwrap()).unwrap(), json!({ "pid": 4242, "used": 3 }));
    // Another process id is another app: it starts at none. What is no count refuses.
    std::fs::write(&count, r#"{"pid":1,"used":3}"#).unwrap();
    assert_eq!(refused(&[call(1, "click", json!({}))]), [false]);
    std::fs::write(&count, "lost").unwrap();
    assert_eq!(refused(&[call(1, "click", json!({}))]), [true]);
}

#[test]
fn proxy_rejects_zero_pid_and_batch_arrays() {
    let out = Command::new(env!("CARGO_BIN_EXE_cpt-gui")).args(["--pid", "0"]).output().unwrap();
    assert!(!out.status.success());

    let d = tempfile::tempdir().unwrap();
    let driver = write_mock_driver(d.path(), false);
    let args = vec!["--pid".into(), "4242".into(), "--driver".into(), driver.display().to_string()];
    let (status, replies, _) = run_session(&args, &[json!([{ "jsonrpc": "2.0", "id": 1, "method": "ping" }])]);
    assert!(status.success());
    assert_eq!(replies[0]["error"]["code"], -32600);
}

#[test]
fn the_driver_that_cpt_manages_is_run_and_a_changed_one_is_not() {
    let d = tempfile::tempdir().unwrap();
    let driver = write_mock_driver(d.path(), false);
    let cpt = d.path().join("cpt");
    let answer = |item: Value| {
        let listed = json!({ "schema": "cpt.tools/1", "items": [{ "tool_id": "ffmpeg", "stage": "trial", "path": "/bin/false" }, item] });
        std::fs::write(&cpt, format!("#!/bin/sh\n[ \"$*\" = tools ] || exit 2\ncat <<'EOF'\n{listed}\nEOF\n")).unwrap();
        std::fs::set_permissions(&cpt, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let args: Vec<String> = ["--pid", "4242", "--cpt", cpt.to_str().unwrap()].map(String::from).into();
    let ask = [json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })];

    answer(json!({ "tool_id": "cua_driver", "stage": "pinned", "path": driver }));
    let (status, replies, stderr) = run_session(&args, &ask);
    assert!(status.success() && replies.len() == 1, "{stderr}");

    answer(json!({ "tool_id": "cua_driver", "stage": "changed", "path": driver, "reason": "it has changed since it was pinned" }));
    let out = Command::new(env!("CARGO_BIN_EXE_cpt-gui")).args(&args).stdin(Stdio::null()).output().unwrap();
    assert!(!out.status.success() && out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("changed since it was pinned"));

    let both = Command::new(env!("CARGO_BIN_EXE_cpt-gui")).args(&args).args(["--driver", driver.to_str().unwrap()]).output().unwrap();
    assert_eq!(both.status.code(), Some(2));
}

#[test]
fn foreground_is_permitted_to_the_driver_only_when_it_is_allowed() {
    let d = tempfile::tempdir().unwrap();
    let driver = write_mock_driver(d.path(), false);
    let ask = [json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })];
    for (flag, argv) in [(None, "argv []"), (Some("--allow-foreground"), "argv ['--foreground']")] {
        let mut args: Vec<String> = ["--pid", "4242", "--driver", driver.to_str().unwrap()].map(String::from).into();
        args.extend(flag.map(String::from));
        let (status, _, stderr) = run_session(&args, &ask);
        assert!(status.success() && stderr.contains(argv), "{flag:?}: {stderr}");
    }
}

#[test]
fn a_missing_picture_says_what_to_do_and_the_flag_permits_the_capture() {
    let d = tempfile::tempdir().unwrap();
    let driver = write_mock_driver(d.path(), false);
    let mut args: Vec<String> = ["--pid", "4242", "--driver", driver.to_str().unwrap()].map(String::from).into();
    let ask = [json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "computer", "arguments": { "query": "capture" } } })];
    let (_, replies, stderr) = run_session(&args, &ask);
    assert!(replies[0]["result"]["content"][1]["text"].as_str().is_some_and(|t| t.contains("--allow-capture-prompt")), "{replies:?} {stderr}");
    args.push("--allow-capture-prompt".into());
    let (_, replies, _) = run_session(&args, &ask);
    assert_eq!(replies[0]["result"]["isError"], false, "{replies:?}");
}
