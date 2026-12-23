use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

fn write_mock_driver(dir: &std::path::Path, crash_on_action: bool) -> std::path::PathBuf {
    let path = dir.join("mock-cua-driver");
    let script = format!(
        r#"#!/usr/bin/env python3
import json, sys
assert sys.argv[1:4] == ["mcp", "--pid", "4242"], f"bad argv: {{sys.argv}}"
crash = {crash}
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    if mid is None:
        continue
    method = msg.get("method")
    if method == "initialize":
        res = {{"protocolVersion": "2025-06-18", "capabilities": {{"tools": {{}}}}, "serverInfo": {{"name": "cua-driver"}}, "instructions": "drive app"}}
        print(json.dumps({{"jsonrpc": "2.0", "id": mid, "result": res}}), flush=True)
    elif method == "tools/call":
        if crash and msg.get("params", {{}}).get("arguments", {{}}).get("actions"):
            sys.exit(1)
        print(json.dumps({{"jsonrpc": "2.0", "id": mid, "result": {{"content": [{{"type": "text", "text": "ok"}}], "isError": False}}}}), flush=True)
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
    let replies = String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    (out.status, replies, String::from_utf8_lossy(&out.stderr).into_owned())
}

#[cfg(unix)]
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

#[cfg(unix)]
#[test]
fn proxy_never_replays_when_driver_disconnects_mid_call() {
    let d = tempfile::tempdir().unwrap();
    let driver = write_mock_driver(d.path(), true);
    let args = vec!["--pid".into(), "4242".into(), "--driver".into(), driver.display().to_string()];
    let (status, replies, stderr) = run_session(
        &args,
        &[json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "computer", "arguments": { "actions": [{ "kind": "click" }] } } })],
    );
    assert!(status.success(), "{stderr}");
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0]["error"]["code"], -32002);
    assert!(replies[0]["error"]["message"].as_str().unwrap().contains("do not replay blindly"));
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
