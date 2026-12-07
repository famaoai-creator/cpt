//! The bridge end to end: a command connector behind it, the gate's connect policies
//! enforced on the data path, temporal counting, the audit records.
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Tree {
    _t: tempfile::TempDir,
    root: PathBuf,
    config: PathBuf,
}

/// A managed tree with company-b, a launch r1 whose gate is `cedar` (the fake connector's
/// tools among its reads: the gate is what these tests look at), and a fake connector
/// script that answers every request with an echo of its method.
fn tree(cedar: &str) -> Tree {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().canonicalize().unwrap().join("work");
    let config = t.path().canonicalize().unwrap().join("cfg");
    fs::create_dir_all(root.join("b")).unwrap();
    fs::create_dir_all(&config).unwrap();
    fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
    fs::write(root.join("b/.label.toml"), "compartment = \"company-b\"\nallow = [\"claude\"]\n").unwrap();
    if !cedar.is_empty() {
        let gate = cpt::gate::Gate { command: Vec::new(), timeout_ms: 5000, points: vec!["launch".into(), "tool".into()], cedar: Some(cedar.into()) };
        let more: serde_json::Map<String, Value> = [("gate".to_owned(), json!(gate)), ("reads".to_owned(), json!({ "fake": ["search", "send"] }))].into_iter().collect();
        cpt::life::start_with(&root, &cpt::CompartmentId::new("company-b").unwrap(), "r1", "claude", 99999990, more).unwrap();
    } else {
        let more: serde_json::Map<String, Value> = [("reads".to_owned(), json!({ "fake": ["search", "send"] }))].into_iter().collect();
        cpt::life::start_with(&root, &cpt::CompartmentId::new("company-b").unwrap(), "r1", "claude", 99999990, more).unwrap();
    }
    Tree { root, config, _t: t }
}

/// A fake MCP server as a python script: answers initialize, tools/list and echoes any
/// tools/call with the arguments it got, and records every call it sees in a file.
fn fake_connector(dir: &Path) -> (PathBuf, PathBuf) {
    let script = dir.join("fake.py");
    let seen = dir.join("seen.jsonl");
    fs::write(
        &script,
        r#"import sys, json
seen = open(sys.argv[1], "a")
def compact(obj):
    return json.dumps(obj, separators=(",", ":"))
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method", "")
    if method == "initialize":
        print(compact({"jsonrpc": "2.0", "id": msg["id"], "result": {"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "fake", "version": "0"}}}), flush=True)
    elif method == "tools/list":
        print(compact({"jsonrpc": "2.0", "id": msg["id"], "result": {"tools": [{"name": "search", "inputSchema": {}}, {"name": "send", "inputSchema": {}}]}}), flush=True)
    elif method == "tools/call":
        seen.write(json.dumps({"tool": msg["params"]["name"], "args": msg["params"].get("arguments")}) + "\n")
        seen.flush()
        print(compact({"jsonrpc": "2.0", "id": msg["id"], "result": {"content": [{"type": "text", "text": "ok"}], "isError": False}}), flush=True)
    elif msg.get("id") is not None:
        print(compact({"jsonrpc": "2.0", "id": msg["id"], "result": {}}), flush=True)
"#,
    )
    .unwrap();
    (script, seen)
}

/// Run the bridge of a command connector over the input lines; the answer's stdout.
fn run_bridge(t: &Tree, connector_env: &[(&str, &str)], input: &str) -> (std::process::Output, String) {
    let (script, _) = fake_connector(&t.config);
    let mut c = Command::new(env!("CARGO_BIN_EXE_cpt"));
    c.args(["__mcp-bridge", "company-b"]);
    c.env_clear()
        .env("HOME", &t.config)
        .env("PATH", std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()))
        .env("CPT_SESSION", "company-b")
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_SECRET_BACKEND", "file")
        .env("CPT_MCP_NAME", "fake")
        .env("CPT_RUN", "r1")
        .env("CPT_ROOT", &t.root)
        .env("CPT_MCP_COMMAND", "python3")
        .env("CPT_MCP_ARGS", serde_json::to_string(&vec![script.to_string_lossy().into_owned(), t.config.join("seen.jsonl").to_string_lossy().into_owned()]).unwrap())
        .env("CPT_MCP_ENV", serde_json::to_string(&connector_env.iter().map(|(k, v)| (*k, *v)).collect::<std::collections::BTreeMap<_, _>>()).unwrap());
    c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for line in input.lines() {
        let _ = writeln!(stdin, "{line}");
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
    std::thread::sleep(std::time::Duration::from_millis(400));
    drop(stdin);
    let o = child.wait_with_output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    (o, out)
}

fn audit_lines(t: &Tree) -> Vec<Value> {
    let text = fs::read_to_string(cpt::audit::log_path(&t.root)).unwrap();
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

const CALL_SEARCH: &str = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search","arguments":{"q":"x"}}}"#;
const CALL_SEND: &str = r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"send","arguments":{"to":"a@b.example","text":"hi"}}}"#;
const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;

#[test]
fn a_command_connector_runs_behind_the_bridge_and_calls_pass() {
    let t = tree("");
    let input = [INIT, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#, CALL_SEARCH].join("\n");
    let (o, out) = run_bridge(&t, &[], &input);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(out.contains("\"protocolVersion\""), "{out}");
    assert!(out.contains("\\\"search\\\"") || out.contains("\"search\""), "{out}");
    assert!(out.contains("\\\"ok\\\"") || out.contains("ok"), "{out}");
    // The connector saw the call, and the bridge recorded it in the audit log.
    let seen = fs::read_to_string(t.config.join("seen.jsonl")).unwrap();
    assert!(seen.contains("search"), "{seen}");
    let lines = audit_lines(&t);
    let bridge_events: Vec<&Value> = lines.iter().filter(|l| l["access"] == "bridge").collect();
    assert_eq!(bridge_events.len(), 1);
    assert_eq!(bridge_events[0]["ctool"], "search");
    assert_eq!(bridge_events[0]["allowed"], true);
    // And what came back is recorded too.
    assert!(lines.iter().any(|l| l["access"] == "bridge-outcome" && l["ctool"] == "search"), "outcome missing");
}

#[test]
fn a_connect_policy_refuses_on_the_data_path_and_the_connector_never_sees_the_call() {
    let t = tree(
        r#"@id("no-send") @reason("sending is not for sessions")
           forbid (principal, action == Cpt::Action::"connect", resource) when { context.tool == "send" };"#,
    );
    let input = [INIT, CALL_SEARCH, CALL_SEND].join("\n");
    let (o, out) = run_bridge(&t, &[], &input);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // search passes; send is answered with an error and never reaches the connector.
    assert!(out.contains("\"id\":3") && out.contains("ok"), "{out}");
    let send_line = out.lines().find(|l| l.contains("\"id\":4")).expect("an answer for the send call");
    assert!(send_line.contains("sending is not for sessions"), "{send_line}");
    let seen = fs::read_to_string(t.config.join("seen.jsonl")).unwrap();
    assert!(seen.contains("search") && !seen.contains("send"), "the connector never saw the refused call: {seen}");
    let lines = audit_lines(&t);
    let events: Vec<&Value> = lines.iter().filter(|l| l["access"] == "bridge").collect();
    assert_eq!(events.len(), 2);
    let denied = events.iter().find(|l| l["ctool"] == "send").unwrap();
    assert_eq!(denied["allowed"], false);
    assert_eq!(denied["policy"], json!(["no-send"]));
}

#[test]
fn arguments_are_in_the_policy_context_as_canonical_json() {
    let t = tree(
        r#"@id("no-outside-mail") @reason("mail stays inside the compartment")
           forbid (principal, action == Cpt::Action::"connect", resource)
           when { context.tool == "send" && !(context.args_json like "*@company-b.example*") };"#,
    );
    let inside = r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"send","arguments":{"to":"me@company-b.example"}}}"#;
    let input = [INIT, inside, CALL_SEND].join("\n");
    let (_o, out) = run_bridge(&t, &[], &input);
    assert!(out.lines().any(|l| l.contains("\"id\":4") && l.contains("ok")), "inside mail passes: {out}");
    assert!(out.lines().any(|l| l.contains("\"id\":4") && l.contains("mail stays inside")), "outside mail refused: {out}");
}

#[test]
fn temporal_state_counts_what_the_session_did_before() {
    // The first two searches a session may do itself; the third is refused.
    let t = tree(
        r#"@id("two-searches") @reason("at most two searches a session")
           forbid (principal, action == Cpt::Action::"connect", resource)
           when { context.tool == "search" && context.prior_same >= 2 };"#,
    );
    let call = |id: u32| format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"search","arguments":{{"q":"x"}}}}}}"#);
    let input = [INIT, &call(3), &call(4), &call(5)].join("\n");
    let (_o, out) = run_bridge(&t, &[], &input);
    let answer = |id: u32| out.lines().filter(|l| l.contains(&format!("\"id\":{id}"))).collect::<Vec<_>>().join("");
    assert!(answer(3).contains("ok"), "first passes: {}", answer(3));
    assert!(answer(4).contains("ok"), "second passes: {}", answer(4));
    assert!(answer(5).contains("at most two searches"), "third refused: {}", answer(5));
    // The session_events set is fed as well.
    let t2 = tree(
        r#"@id("read-before-send") @reason("send only after a search")
           forbid (principal, action == Cpt::Action::"connect", resource)
           when { context.tool == "send" && !(context.session_events.contains("fake:search")) };"#,
    );
    let input = [INIT, CALL_SEND].join("\n");
    let (_o, out) = run_bridge(&t2, &[], &input);
    let denied = out.lines().find(|l| l.contains("\"id\":4")).unwrap();
    assert!(denied.contains("send only after a search"), "{denied}");
}

#[test]
fn gate_replay_shows_what_a_candidate_policy_would_have_refused() {
    // First: a permissive session in which three searches and a send happened.
    let t = tree("");
    let search = |id: u32| format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"search","arguments":{{"q":"x"}}}}}}"#);
    let input = [INIT, &search(3), &search(30), &search(31), CALL_SEND].join("\n");
    let (_o, _out) = run_bridge(&t, &[], &input);
    // Replay a candidate policy that refuses the third search and every send.
    let candidate = r#"@id("two-searches") @reason("at most two searches a session")
       forbid (principal, action == Cpt::Action::"connect", resource)
       when { context.tool == "search" && context.prior_same >= 2 };
       @id("no-send") @reason("no sending")
       forbid (principal, action == Cpt::Action::"connect", resource)
       when { context.tool == "send" };"#;
    let report = cpt::gate::replay(&t.root, candidate, None).unwrap();
    assert_eq!(report["events"], 4);
    assert_eq!(report["changed"], 2, "{report}");
    let rows = report["rows"].as_array().unwrap();
    // The first search is unchanged (allowed then, allowed now), the second search is
    // refused by the candidate (prior_same is 1 then 2 as the counts advance), and the send.
    let send = rows.iter().find(|r| r["tool"] == "send").unwrap();
    assert_eq!(send["was_allowed"], true);
    assert_eq!(send["now_allowed"], false);
    assert_eq!(send["by"], json!(["no-send"]));
    let search = rows.iter().find(|r| r["tool"] == "search").unwrap();
    assert!(search["reason"].as_str().unwrap().contains("at most two"), "{search}");
    // And through the command line.
    let f = t.config.join("candidate.cedar");
    fs::write(&f, candidate).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_cpt"));
    c.args(["gate", "replay", "--cedar", f.to_str().unwrap()])
        .current_dir(&t.root)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("HOME", &t.config)
        .env_remove("CPT_SESSION")
        .env_remove("CPT_RUN");
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let stdout = String::from_utf8_lossy(&o.stdout);
    assert!(stdout.contains("cpt.gate-replay/1") && stdout.contains("\"changed\": 2"), "{stdout}");
}
