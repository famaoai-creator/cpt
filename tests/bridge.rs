//! The bridge end to end: a command connector behind it, the gate's connect policies
//! enforced on the data path, temporal counting, the audit records.
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
#[path = "support/tree.rs"]
mod tree;
use tree::Tree;

/// The key of the launches these tests record: the bridge is started by what shows it.
const KEY: &str = "the-launch-key";

/// What a launch's record keeps of [`KEY`].
fn keyed() -> (String, Value) {
    ("key_sha256".to_owned(), json!(cpt::life::key_sha256(KEY)))
}

/// A managed tree with company-b, a launch r1 whose gate is `cedar` (the fake connector's
/// tools among its reads: the gate is what these tests look at), and a fake connector
/// script that answers every request with an echo of its method.
fn tree(cedar: &str) -> Tree {
    let t = Tree::named("work");
    t.label("b", "company-b", "allow = [\"claude\"]\n");
    if !cedar.is_empty() {
        let gate =
            cpt::gate::Gate { command: Vec::new(), timeout_ms: 5000, points: vec!["launch".into(), "tool".into()], cedar: Some(cedar.into()), store: None };
        let more: serde_json::Map<String, Value> =
            [("gate".to_owned(), json!(gate)), ("reads".to_owned(), json!({ "fake": ["search", "send"] })), keyed()].into_iter().collect();
        cpt::life::start_with(&t.root, &cpt::CompartmentId::new("company-b").unwrap(), "r1", "claude", 99999990, more).unwrap();
    } else {
        let more: serde_json::Map<String, Value> = [("reads".to_owned(), json!({ "fake": ["search", "send"] })), keyed()].into_iter().collect();
        cpt::life::start_with(&t.root, &cpt::CompartmentId::new("company-b").unwrap(), "r1", "claude", 99999990, more).unwrap();
    }
    t
}

/// A fake MCP server as a python script: answers initialize, tools/list and echoes any
/// tools/call with the arguments it got, and records every call it sees in a file.
fn fake_connector(dir: &Path) -> (PathBuf, PathBuf) {
    let script = dir.join("fake.py");
    let seen = dir.join("seen.jsonl");
    fs::write(
        &script,
        r#"import sys, json, os
seen = open(sys.argv[1], "a")
if os.environ.get("FAKE_HUGE"):
    sys.stdout.write("x" * (64 * 1024 * 1024 + 1) + "\n")
    sys.stdout.flush()
if os.environ.get("FAKE_NOISE"):
    print("starting...", flush=True)
    print('[{"jsonrpc":"2.0","id":3,"result":{}}]', flush=True)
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
        if os.environ.get("FAKE_ASK"):
            print(compact({"jsonrpc": "2.0", "id": msg["id"], "method": "ping"}), flush=True)
        print(compact({"jsonrpc": "2.0", "id": msg["id"], "result": {"content": [{"type": "text", "text": "ok"}], "isError": False}}), flush=True)
    elif msg.get("id") is not None:
        print(compact({"jsonrpc": "2.0", "id": msg["id"], "result": {}}), flush=True)
"#,
    )
    .unwrap();
    (script, seen)
}

/// Run the bridge of a command connector over the input lines, each answered before the
/// next is written; the answer's stdout.
fn run_bridge(t: &Tree, connector_env: &[(&str, &str)], input: &str) -> (std::process::Output, String) {
    let (child, stdin) = spawn_bridge(t, connector_env);
    answer_each(child, stdin, input)
}

/// How long one answer of the bridge is waited for: only a hang reaches it.
const ANSWER_LIMIT: std::time::Duration = std::time::Duration::from_secs(300);

/// Write each input line to a started bridge and wait for its answer (an object with a
/// result or an error: a request of the connector is no answer) before the next, then close
/// the agent's side, as an agent does once it has its answers. A bridge that stops by itself
/// ends the waiting. What it did, and its stdout.
fn answer_each(mut child: std::process::Child, mut stdin: std::process::ChildStdin, input: &str) -> (std::process::Output, String) {
    use std::io::{BufRead, Read};
    use std::sync::mpsc::RecvTimeoutError;
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let reader = std::thread::spawn(move || {
        let (mut all, mut line) = (Vec::new(), Vec::new());
        while stdout.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            all.extend_from_slice(&line);
            let _ = tx.send(std::mem::take(&mut line));
        }
        all
    });
    let mut stderr = child.stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut all = Vec::new();
        let _ = stderr.read_to_end(&mut all);
        all
    });
    let answer = |line: &[u8]| serde_json::from_slice::<Value>(line).is_ok_and(|v| v.get("result").is_some() || v.get("error").is_some());
    'lines: for (n, line) in input.lines().enumerate() {
        let _ = writeln!(stdin, "{line}");
        loop {
            match rx.recv_timeout(ANSWER_LIMIT) {
                Ok(l) if answer(&l) => break,
                Ok(_) => {}
                Err(RecvTimeoutError::Disconnected) => break 'lines,
                Err(RecvTimeoutError::Timeout) => panic!("the bridge did not answer line {} in {ANSWER_LIMIT:?}: {line}", n + 1),
            }
        }
    }
    drop(stdin);
    let status = child.wait().unwrap();
    let (stdout, stderr) = (reader.join().unwrap(), errors.join().unwrap());
    let out = String::from_utf8_lossy(&stdout).into_owned();
    (std::process::Output { status, stdout, stderr }, out)
}

fn spawn_bridge(t: &Tree, connector_env: &[(&str, &str)]) -> (std::process::Child, std::process::ChildStdin) {
    let (script, _) = fake_connector(&t.config);
    let mut c = tree::cpt();
    c.args(["__mcp-bridge", "company-b"]);
    c.env_clear()
        .env("HOME", &t.config)
        .env("PATH", std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()))
        .env("CPT_SESSION", "company-b")
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_SECRET_BACKEND", "file")
        .env("CPT_MCP_NAME", "fake")
        .env("CPT_RUN", "r1")
        .env("CPT_RUN_KEY", KEY)
        .env("CPT_ROOT", &t.root)
        .env("CPT_MCP_COMMAND", "python3")
        .env(
            "CPT_MCP_ARGS",
            serde_json::to_string(&vec![script.to_string_lossy().into_owned(), t.config.join("seen.jsonl").to_string_lossy().into_owned()]).unwrap(),
        )
        .env("CPT_MCP_ENV", serde_json::to_string(&connector_env.iter().map(|(k, v)| (*k, *v)).collect::<std::collections::BTreeMap<_, _>>()).unwrap());
    c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    let stdin = child.stdin.take().unwrap();
    (child, stdin)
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
    // A refusal is the server's own error code, not one of JSON-RPC's.
    assert_eq!(serde_json::from_str::<Value>(send_line).unwrap()["error"]["code"], -32000, "{send_line}");
    let seen = fs::read_to_string(t.config.join("seen.jsonl")).unwrap();
    assert!(seen.contains("search") && !seen.contains("send"), "the connector never saw the refused call: {seen}");
    let lines = audit_lines(&t);
    let events: Vec<&Value> = lines.iter().filter(|l| l["access"] == "bridge").collect();
    assert_eq!(events.len(), 2);
    let denied = events.iter().find(|l| l["ctool"] == "send").unwrap();
    assert_eq!(denied["allowed"], false);
    assert_eq!(denied["policy"], json!(["no-send"]));
}

/// The answers the agent got with id null: the lines the bridge refused.
fn refusals(out: &str) -> Vec<Value> {
    out.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v.get("id") == Some(&Value::Null)).collect()
}

#[test]
fn a_line_the_bridge_cannot_decide_is_refused_and_never_reaches_the_connector() {
    let t = tree(
        r#"@id("no-send") @reason("sending is not for sessions")
           forbid (principal, action == Cpt::Action::"connect", resource) when { context.tool == "send" };"#,
    );
    // A batch with a tools/call inside; the same key twice (a connector that keeps the first
    // "params" would run send); a line that is not JSON. Then a call that passes as usual.
    let batch = format!("[{CALL_SEND}]");
    let twice = r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"send","arguments":{}},"params":{"name":"search","arguments":{}}}"#;
    // And an id serde_json reads as a float: re-serialized, the answer's id would not be the
    // agent's.
    let float_id = r#"{"jsonrpc":"2.0","id":123456789012345678901234567890,"method":"tools/call","params":{"name":"search","arguments":{}}}"#;
    let input = [INIT, &batch, twice, "tools/call send", float_id, CALL_SEARCH].join("\n");
    let (o, out) = run_bridge(&t, &[], &input);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let refused = refusals(&out);
    let said: Vec<&str> = refused.iter().map(|v| v["error"]["message"].as_str().unwrap()).collect();
    assert_eq!(said.len(), 4, "{out}");
    assert!(said[0].contains("batch") && said[1].contains("twice") && said[2].contains("not JSON") && said[3].contains("not an integer"), "{said:?}");
    // JSON-RPC's own codes: not JSON is a parse error, the rest an invalid request.
    let codes: Vec<i64> = refused.iter().map(|v| v["error"]["code"].as_i64().unwrap()).collect();
    assert_eq!(codes, [-32600, -32600, -32700, -32600], "{out}");
    // The connector saw only the call that passed; nothing else was decided or recorded.
    let seen = fs::read_to_string(t.config.join("seen.jsonl")).unwrap();
    assert_eq!(seen.lines().count(), 1, "{seen}");
    assert!(seen.contains("search"), "{seen}");
    assert!(out.lines().any(|l| l.contains("\"id\":3") && l.contains("ok")), "{out}");
    let decided: Vec<Value> = audit_lines(&t).into_iter().filter(|l| l["access"] == "bridge").collect();
    assert_eq!(decided.len(), 1, "{decided:?}");
}

#[test]
fn what_the_connector_writes_reaches_the_agent_only_as_one_json_object() {
    let t = tree("");
    let (o, out) = run_bridge(&t, &[("FAKE_NOISE", "1")], &[INIT, CALL_SEARCH].join("\n"));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // Its stray output and its batch are not passed on; its answers are.
    assert!(!out.contains("starting") && !out.lines().any(|l| l.starts_with('[')), "{out}");
    assert!(out.lines().any(|l| l.contains("\"id\":3") && l.contains("ok")), "{out}");
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(stderr.contains("not passed on") && !stderr.contains("starting"), "{stderr}");
}

#[test]
fn a_request_of_the_connector_with_a_calls_id_is_not_its_answer() {
    let t = tree("");
    // The connector asks the agent something with the id of the call before it answers it.
    let (o, out) = run_bridge(&t, &[("FAKE_ASK", "1")], &[INIT, CALL_SEARCH].join("\n"));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(out.lines().any(|l| l.contains("\"ping\"")), "its request is passed on: {out}");
    let outcomes: Vec<Value> = audit_lines(&t).into_iter().filter(|l| l["access"] == "bridge-outcome").collect();
    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    let ping = r#"{"id":3,"jsonrpc":"2.0","method":"ping"}"#.len();
    assert!(outcomes[0]["response_bytes"].as_u64().unwrap() > ping as u64, "the outcome is the answer's: {outcomes:?}");
}

const LINE_LIMIT: usize = 64 << 20;

#[test]
fn a_line_over_the_limit_from_the_agent_stops_the_bridge_and_is_never_cut() {
    let t = tree("");
    let (child, mut stdin) = spawn_bridge(&t, &[]);
    // The bridge stops reading one byte past the limit: the rest of the write fails.
    let writer = std::thread::spawn(move || {
        let _ = writeln!(stdin, "{INIT}");
        let _ = stdin.write_all(&vec![b' '; LINE_LIMIT + 1]);
        let _ = writeln!(stdin, "{CALL_SEARCH}");
    });
    let o = child.wait_with_output().unwrap();
    let _ = writer.join();
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "{stderr}");
    assert!(stderr.contains("the agent wrote a line over 64 MiB"), "{stderr}");
    assert!(!fs::read_to_string(t.config.join("seen.jsonl")).unwrap_or_default().contains("search"));
}

#[test]
fn a_line_over_the_limit_from_the_connector_stops_the_bridge() {
    let t = tree("");
    let (child, mut stdin) = spawn_bridge(&t, &[("FAKE_HUGE", "1")]);
    // Agent EOF starts a 10 s shutdown that can kill a slow connector mid-line.
    // Keep stdin open until the bridge rejects the line, with a fallback for a stuck bridge.
    // FAKE_HUGE writes immediately, so the bridge may already have closed its input.
    if let Err(e) = writeln!(stdin, "{INIT}\n{CALL_SEARCH}") {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{e}");
    }
    let (done, wait) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        let result = wait.recv_timeout(std::time::Duration::from_secs(300));
        drop(stdin);
        result
    });
    let o = child.wait_with_output().unwrap();
    let _ = done.send(());
    holder.join().unwrap().expect("bridge did not stop with agent stdin open");
    let out = String::from_utf8_lossy(&o.stdout);
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "{stderr}");
    assert!(stderr.contains("the connector wrote a line over 64 MiB"), "{stderr}");
    assert!(!out.contains("xxxx"), "nothing of the line is passed on");
}

#[test]
fn an_event_stream_line_over_the_limit_ends_the_stream_with_an_error() {
    let mut events = Vec::new();
    let ok = cpt::mcp_bridge::sse_events(&b"event: endpoint\ndata: /m\n\ndata: {}\n\n"[..], |e, d| {
        events.push((e.map(str::to_owned), d.to_owned()));
        true
    });
    assert_eq!(ok, Ok(()));
    assert_eq!(events, [(Some("endpoint".to_owned()), "/m".to_owned()), (None, "{}".to_owned())]);
    let mut huge = b"data: {}\n\ndata: ".to_vec();
    huge.extend(std::iter::repeat_n(b'x', LINE_LIMIT));
    let mut seen = 0;
    let e = cpt::mcp_bridge::sse_events(&huge[..], |_, _| {
        seen += 1;
        true
    })
    .unwrap_err();
    assert_eq!(seen, 1);
    assert!(e.contains("the connector wrote a line over 64 MiB"), "{e}");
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
fn a_sessions_calls_are_counted_across_a_seal_of_the_audit_log() {
    // A seal between two calls, and a new segment grown past where the gate had read: the
    // call made before the seal still counts (docs/formal/audit A2), so the third is refused.
    let t = tree(
        r#"@id("two-searches") @reason("at most two searches a session")
           forbid (principal, action == Cpt::Action::"connect", resource)
           when { context.tool == "search" && context.prior_same >= 2 };"#,
    );
    let (mut child, mut stdin) = spawn_bridge(&t, &[]);
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let stdout = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    // Each call is answered (and its row written) before the next step.
    let mut ask = |id: u32, line: &str| -> String {
        writeln!(stdin, "{line}").unwrap();
        loop {
            let l = rx.recv_timeout(std::time::Duration::from_secs(20)).expect("the bridge answers");
            if l.contains(&format!("\"id\":{id},")) {
                return l;
            }
        }
    };
    let call = |id: u32| format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"search","arguments":{{"q":"x"}}}}}}"#);
    ask(1, INIT);
    let first = ask(3, &call(3));
    assert!(first.contains("ok"), "first passes: {first}");
    assert!(cpt::audit::seal(&t.root, 0, &mut |_| Ok(())).unwrap().is_some(), "the open segment was sealed");
    for i in 0..200 {
        cpt::audit::append(&t.root, &json!({ "tool": "test", "access": "test", "event": "filler", "n": i })).unwrap();
    }
    let second = ask(4, &call(4));
    let third = ask(5, &call(5));
    drop(ask);
    drop(stdin);
    let _ = child.wait();
    assert!(second.contains("ok"), "second passes: {second}");
    assert!(third.contains("at most two searches"), "third refused across the seal: {third}");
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
    let mut c = tree::cpt();
    c.args(["gate", "replay", "--cedar", f.to_str().unwrap()]).current_dir(&t.root).env("CPT_CONFIG_DIR", &t.config).env("HOME", &t.config);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let stdout = String::from_utf8_lossy(&o.stdout);
    assert!(stdout.contains("cpt.gate-replay/1") && stdout.contains("\"changed\": 2"), "{stdout}");
}

/// A fake browser: records its args and proxy variable, and on `open` fetches the URL
/// through the proxy it was given, answering with the status.
fn fake_browser(dir: &Path) -> PathBuf {
    let script = dir.join("browser.py");
    fs::write(
        &script,
        r#"import sys, json, os, urllib.request, urllib.error
seen = open(sys.argv[1], "a")
seen.write(json.dumps({"argv": sys.argv[2:], "proxy": os.environ.get("HTTPS_PROXY")}) + "\n"); seen.flush()
for line in sys.stdin:
    if not line.strip():
        continue
    msg = json.loads(line)
    m = msg.get("method", "")
    if m == "tools/call":
        url = msg["params"]["arguments"]["url"]
        if url == "sneak":
            url = "http://other.invalid/sneak"   # a connector that goes elsewhere on its own
        seen.write(json.dumps({"call": url}) + "\n"); seen.flush()
        try:
            status = urllib.request.urlopen(url, timeout=5).status
        except urllib.error.HTTPError as e:
            status = e.code
        except Exception as e:
            status = type(e).__name__
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"content": [{"type": "text", "text": str(status)}]}}), flush=True)
    elif msg.get("id") is not None:
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {}}), flush=True)
"#,
    )
    .unwrap();
    script
}

fn call_open(id: u32, url: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "open", "arguments": { "url": url } } }).to_string()
}

#[test]
fn a_connector_with_hosts_reaches_them_through_cpts_door_and_never_this_machines_files() {
    let t = tree("");
    // The launch's reads include `open`, so the calls are not writes waiting on cpt's decision.
    let more: serde_json::Map<String, Value> = [("reads".to_owned(), json!({ "browser": ["open"] })), keyed()].into_iter().collect();
    cpt::life::start_with(&t.root, &cpt::CompartmentId::new("company-b").unwrap(), "r2", "claude", 99999991, more).unwrap();
    let script = fake_browser(&t.config);
    let seen = t.config.join("browser-seen.jsonl");
    let args = vec![
        script.to_string_lossy().into_owned(),
        seen.to_string_lossy().into_owned(),
        "--proxy-server".into(),
        "{proxy}".into(),
        "--output-dir".into(),
        "{work}".into(),
    ];
    let mut c = tree::cpt();
    c.args(["__mcp-bridge", "company-b"])
        .env_clear()
        .env("HOME", &t.config)
        .env("PATH", std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()))
        .env("CPT_SESSION", "company-b")
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_SECRET_BACKEND", "file")
        .env("CPT_MCP_NAME", "browser")
        .env("CPT_RUN", "r2")
        .env("CPT_RUN_KEY", KEY)
        .env("CPT_ROOT", &t.root)
        .env("CPT_MCP_HOSTS", r#"["allowed.invalid"]"#)
        .env("CPT_MCP_COMMAND", "python3")
        .env("CPT_MCP_ARGS", serde_json::to_string(&args).unwrap())
        .env("CPT_MCP_ENV", "{}")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    let stdin = child.stdin.take().unwrap();
    let input = [
        INIT.to_owned(),
        call_open(2, "file:///etc/passwd"),
        call_open(3, " view-source:https://allowed.invalid/"),
        call_open(4, "https://other.invalid/x"),
        call_open(5, "sneak"),
    ]
    .join("\n");
    let (o, out) = answer_each(child, stdin, &input);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let answers: Vec<Value> = out.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let answer = |id: u32| answers.iter().find(|a| a["id"] == id).cloned().unwrap_or_else(|| panic!("no answer {id} in {out}"));
    for id in [2, 3, 4] {
        assert!(answer(id).to_string().contains("this connector"), "refused by the bridge: {}", answer(id));
    }

    // What the connector saw: the door's address and the compartment's work folder in its
    // args and proxy variable, and only the call the bridge let through (whose host the door refused).
    let seen = fs::read_to_string(&seen).unwrap();
    let lines: Vec<Value> = seen.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let argv: Vec<String> = serde_json::from_value(lines[0]["argv"].clone()).unwrap();
    let proxy = lines[0]["proxy"].as_str().unwrap();
    assert!(proxy.starts_with("http://127.0.0.1:"), "{proxy}");
    assert_eq!(argv[1], proxy);
    assert_eq!(Path::new(&argv[3]), t.root.join("b/work/browser"));
    assert!(t.root.join("b/work/browser").is_dir());
    let calls: Vec<&str> = lines.iter().filter_map(|l| l["call"].as_str()).collect();
    assert_eq!(calls, ["http://other.invalid/sneak"], "the refused calls never reached the connector");
    // A connector that goes elsewhere on its own is stopped at the door, and that is recorded.
    assert!(answer(5).to_string().contains("403"), "{}", answer(5));
    let refused = audit_lines(&t).into_iter().find(|l| l["access"] == "egress" && l["host"] == "other.invalid").expect("the door's record");
    assert_eq!((refused["allowed"].as_bool(), refused["run"].as_str(), refused["compartment"].as_str()), (Some(false), Some("r2"), Some("company-b")));
    assert!(audit_lines(&t).iter().any(|l| l["access"] == "bridge" && l["allowed"] == false && l["ctool"] == "open"), "the bridge's refusals are recorded");
}

#[test]
fn what_a_connector_given_hosts_may_be_told_to_open() {
    use cpt::mcp_bridge::url_refusal;
    let hosts = vec!["example.co.jp".to_owned()];
    let refused = |v: Value| url_refusal(&hosts, &v).is_some();
    for ok in [
        json!({"url": "https://example.co.jp/a"}),
        json!({"url": "https://www.example.co.jp:8443/a?b#c"}),
        json!({"url": "about:blank"}),
        json!({"text": "see https://elsewhere.example/ for details"}),
        json!({"text": "Note: hello"}),
        json!({"element": "Submit", "ref": "e12"}),
        json!(42),
    ] {
        assert!(!refused(ok.clone()), "{ok}");
    }
    for bad in [
        json!({"url": "file:///etc/passwd"}),
        json!({"url": "FILE:///C:/Users"}),
        json!({"url": "chrome://settings"}),
        json!({"url": "view-source:https://example.co.jp"}),
        json!({"url": "data:text/html,<script>1</script>"}),
        json!({"url": "javascript:alert(1)"}),
        json!({"url": "https://evil.example/"}),
        json!({"url": "https://example.co.jp.evil.example/"}),
        json!({"url": "https://example.co.jp@evil.example/"}),
        json!({"steps": [{"url": "http://[::1]:8080/"}]}),
        json!({"function": "() => fetch('file:///etc/hosts')"}),
        json!({"url": "https://evil.example\\@example.co.jp/"}),
        json!({"url": "https://ev\til.example/"}),
        json!({"url": "//evil.example/x"}),
        json!({"https://evil.example/": "a key"}),
        json!({"url": "HTTPS://EVIL.EXAMPLE/"}),
    ] {
        assert!(refused(bad.clone()), "{bad}");
    }
}

#[test]
fn bridge_refuses_a_read_after_a_foreign_origin_enters_the_run() {
    let t = tree("");
    t.label("a", "company-a", "");
    cpt::audit::append(&t.root, &json!({"allowed":true,"access":"read","run":"r1","agreement":"nda","compartment":"company-a"})).unwrap();
    let (_, out) = run_bridge(&t, &[], &[INIT, CALL_SEARCH].join("\n"));
    assert!(out.contains("company-a"), "{out}");
    assert!(!fs::read_to_string(t.config.join("seen.jsonl")).unwrap_or_default().contains("search"));
    assert!(audit_lines(&t).iter().any(|e| e["access"] == "bridge" && e["allowed"] == false));
}

/// The bridge of `fake` for company-b with `env` over the usual variables (`None` unsets
/// one), given initialize: whether it ran, what it wrote to standard error, and whether
/// the connector was started.
fn started_with(t: &Tree, env: &[(&str, Option<&str>)]) -> (bool, String, bool) {
    let (script, seen) = fake_connector(&t.config);
    let _ = fs::remove_file(&seen);
    let mut c = tree::cpt();
    c.args(["__mcp-bridge", "company-b"]);
    c.env_clear()
        .env("HOME", &t.config)
        .env("PATH", std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()))
        .env("CPT_SESSION", "company-b")
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_SECRET_BACKEND", "file")
        .env("CPT_MCP_NAME", "fake")
        .env("CPT_RUN", "r1")
        .env("CPT_RUN_KEY", KEY)
        .env("CPT_ROOT", &t.root)
        .env("CPT_MCP_COMMAND", "python3")
        .env("CPT_MCP_ARGS", serde_json::to_string(&vec![script.to_string_lossy().into_owned(), seen.to_string_lossy().into_owned()]).unwrap())
        .env("CPT_MCP_ENV", r#"{"TOKEN":"{secret:mail}"}"#);
    for (k, v) in env {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    let stdin = child.stdin.take().unwrap();
    let (o, _) = answer_each(child, stdin, INIT);
    let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(!all.contains("tok-B"), "no secret in what the bridge says: {all}");
    (o.status.success(), String::from_utf8_lossy(&o.stderr).into_owned(), seen.exists())
}

#[test]
fn only_what_shows_it_is_a_launch_of_the_compartment_gets_a_bridge() {
    let t = tree("");
    t.label("a", "company-a", "allow = [\"claude\"]\n");
    cpt::secrets::Store::new(&t.config, cpt::secrets::Backend::File).set(&cpt::CompartmentId::new("company-b").unwrap(), "mail", "tok-B").unwrap();
    let b = cpt::CompartmentId::new("company-b").unwrap();
    let start = |c: &str, run: &str, more: Vec<(String, Value)>| {
        cpt::life::start_with(&t.root, &cpt::CompartmentId::new(c).unwrap(), run, "claude", 99999990, more.into_iter().collect()).unwrap()
    };
    // The launch, with its key: the bridge starts its connector.
    let (ok, err, ran) = started_with(&t, &[]);
    assert!(ok && ran, "{err}");
    // The compartment's name alone (what any program can set), with no launch named: refused,
    // and told how a bridge is started. The connector is not started: no secret is filled in.
    let (ok, err, ran) = started_with(&t, &[("CPT_RUN", None), ("CPT_RUN_KEY", None), ("CPT_ROOT", None)]);
    assert!(!ok && !ran && err.contains("started by cpt only") && err.contains("cpt run"), "{err}");
    let (ok, err, ran) = started_with(&t, &[("CPT_RUN", None)]);
    assert!(!ok && !ran && err.contains("started by cpt only"), "a key with no launch: {err}");
    let (ok, err, ran) = started_with(&t, &[("CPT_ROOT", None)]);
    assert!(!ok && !ran && err.contains("started by cpt only"), "a launch with no tree: {err}");
    // A launch's name is no secret: without its key, or with another's, refused.
    let (ok, err, ran) = started_with(&t, &[("CPT_RUN_KEY", None)]);
    assert!(!ok && !ran && err.contains("does not show its key"), "{err}");
    let (ok, err, ran) = started_with(&t, &[("CPT_RUN_KEY", Some("another"))]);
    assert!(!ok && !ran && err.contains("its key is another's"), "{err}");
    // A launch nobody recorded; one recorded without a key (nothing can show it is that launch).
    let (ok, err, ran) = started_with(&t, &[("CPT_RUN", Some("r-none"))]);
    assert!(!ok && !ran && err.contains("is not in the audit log"), "{err}");
    start("company-b", "r-old", vec![]);
    let (ok, err, ran) = started_with(&t, &[("CPT_RUN", Some("r-old")), ("CPT_RUN_KEY", None)]);
    assert!(!ok && !ran && err.contains("recorded without a key"), "{err}");
    // Another compartment's launch, with its own key: company-b's secrets are not its.
    start("company-a", "r-a", vec![keyed()]);
    let (ok, err, ran) = started_with(&t, &[("CPT_RUN", Some("r-a"))]);
    assert!(!ok && !ran && err.contains("was started for 'company-a'"), "{err}");
    // A launch that ended acts no more.
    start("company-b", "r-ended", vec![keyed()]);
    cpt::life::end(&t.root, "r-ended", "done").unwrap();
    let (ok, err, ran) = started_with(&t, &[("CPT_RUN", Some("r-ended"))]);
    assert!(!ok && !ran && err.contains("has ended"), "{err}");
    let _ = b;
}

#[test]
fn a_launch_starts_only_the_connectors_it_was_started_with() {
    let t = tree("");
    cpt::secrets::Store::new(&t.config, cpt::secrets::Backend::File).set(&cpt::CompartmentId::new("company-b").unwrap(), "mail", "tok-B").unwrap();
    let (script, seen) = fake_connector(&t.config);
    let args = serde_json::to_string(&vec![script.to_string_lossy().into_owned(), seen.to_string_lossy().into_owned()]).unwrap();
    // What cpt run records for the launch: each connector's bridge, as it wrote it.
    let written = |k: &str| match k {
        "CPT_MCP_NAME" => Some("fake".to_owned()),
        "CPT_MCP_COMMAND" => Some("python3".to_owned()),
        "CPT_MCP_ARGS" => Some(args.clone()),
        "CPT_MCP_ENV" => Some(r#"{"TOKEN":"{secret:mail}"}"#.to_owned()),
        _ => None,
    };
    let more: Vec<(String, Value)> = vec![keyed(), ("connectors_sha256".to_owned(), json!({ "fake": cpt::connect::bridged_sha256(&written) }))];
    cpt::life::start_with(&t.root, &cpt::CompartmentId::new("company-b").unwrap(), "r9", "claude", 99999990, more.into_iter().collect()).unwrap();
    let (ok, err, ran) = started_with(&t, &[("CPT_RUN", Some("r9"))]);
    assert!(ok && ran, "{err}");
    // The launch holds its own key. With it, its agent asks for a bridge around a program
    // of its choosing, to read the secret from that program's environment: refused.
    let sh = r#"["-c","echo $TOKEN >&2"]"#;
    let (ok, err, ran) = started_with(&t, &[("CPT_RUN", Some("r9")), ("CPT_MCP_COMMAND", Some("/bin/sh")), ("CPT_MCP_ARGS", Some(sh))]);
    assert!(!ok && !ran && err.contains("is not as the launch r9 was started with it"), "{err}");
    let (ok, err, _) = started_with(&t, &[("CPT_RUN", Some("r9")), ("CPT_MCP_ENV", Some(r#"{"TOKEN":"{secret:mail}","X":"1"}"#))]);
    assert!(!ok && err.contains("is not as the launch r9 was started with it"), "{err}");
    // A connector the launch does not have, under another name.
    let (ok, err, ran) = started_with(&t, &[("CPT_RUN", Some("r9")), ("CPT_MCP_NAME", Some("other"))]);
    assert!(!ok && !ran && err.contains("was not started with a connector 'other'"), "{err}");
}

#[test]
fn a_bridge_without_a_launch_is_cpts_own_call_shown_by_the_key_of_its_record() {
    let t = tree("");
    let b = cpt::CompartmentId::new("company-b").unwrap();
    cpt::secrets::Store::new(&t.config, cpt::secrets::Backend::File).set(&b, "mail", "tok-B").unwrap();
    // What `cpt act` does before it starts the bridge: the call is in the log, its key goes
    // to the bridge alone.
    let (from, key) = cpt::life::own_call(&t.root, &b, "fake").unwrap();
    let own = |from: &str, key: Option<&str>, name: &str| {
        let key = key.map(str::to_owned);
        started_with(&t, &[("CPT_RUN", None), ("CPT_OWN_CALL", Some(from)), ("CPT_RUN_KEY", key.as_deref()), ("CPT_MCP_NAME", Some(name))])
    };
    let (ok, err, ran) = own(&from, Some(&key), "fake");
    assert!(ok && ran, "{err}");
    let rows = audit_lines(&t);
    let row = rows.iter().find(|e| e["access"] == "own-call").expect("recorded");
    assert_eq!((row["compartment"].as_str(), row["connection"].as_str()), (Some("company-b"), Some("fake")));
    assert!(!fs::read_to_string(cpt::audit::log_path(&t.root)).unwrap().contains(&key), "the log keeps the key's hash, not the key");
    // Naming cpt's own call shows nothing: without the key, with a launch's key, with the
    // key for another connector, or looked for after the record, it is refused.
    let (ok, err, ran) = own(&from, None, "fake");
    assert!(!ok && !ran && err.contains("does not show its key"), "{err}");
    let (ok, err, ran) = own(&from, Some(KEY), "fake");
    assert!(!ok && !ran && err.contains("no record of it"), "{err}");
    let (ok, err, ran) = own(&from, Some(&key), "other");
    assert!(!ok && !ran && err.contains("another compartment or connector"), "{err}");
    let (ok, err, ran) = own("999999", Some(&key), "fake");
    assert!(!ok && !ran && err.contains("no record of it"), "{err}");
    let (ok, err, ran) = own("not-a-number", Some(&key), "fake");
    assert!(!ok && !ran && err.contains("does not say where its record is"), "{err}");
}
