#![cfg(unix)]
//! The Python client (crates/cpt-client/python/cpt_client.py): the same contract as the Rust
//! cpt_client — an absolute cpt, a small environment, the answer's schema checked, cpt's
//! errors raised with their kind, bounded output — and the conventions of a kit's programs
//! (exit 2 with one cpt.error/1 line). Kits carry a copy, which must be this file.
use serde_json::{json, Value};
use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
#[path = "support/tree.rs"]
mod tree;

fn canonical() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/cpt-client/python/cpt_client.py")
}

/// Run `script` with the canonical client importable; its exit code, stdout as JSON, and all
/// it printed.
fn python(script: &str, args: &[&str], envs: &[(&str, &str)]) -> (Option<i32>, Value, String) {
    let mut c = Command::new("python3");
    // Only what the test gives: a developer's own CPT_* (or a session's) does not leak in.
    c.arg("-c").arg(script).args(args).env_clear().env("PYTHONPATH", canonical().parent().unwrap());
    for k in ["PATH", "HOME", "TMPDIR", "LANG"] {
        if let Some(v) = std::env::var_os(k) {
            c.env(k, v);
        }
    }
    for (k, v) in envs {
        c.env(k, v);
    }
    let o = c.output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    // A child ended by a signal has no exit code: say which signal, so a failure names it.
    let signal = o.status.signal().map(|s| format!("\n(python3 ended by signal {s})")).unwrap_or_default();
    (o.status.code(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}{signal}", String::from_utf8_lossy(&o.stderr)))
}

#[test]
fn python_reports_the_signal_and_preserves_stdout() {
    let (code, value, all) = python("import os, signal\nprint(42, flush=True)\nos.kill(os.getpid(), signal.SIGKILL)", &[], &[]);
    assert_eq!(code, None, "{all}");
    assert_eq!(value, json!(42), "{all}");
    assert!(all.contains("python3 ended by signal 9"), "{all}");
}

/// Calls `cpt <args>` for `schema` through the client; prints what came back.
const CALL: &str = r#"
import json, os, sys
from cpt_client import Cpt, CptError
exe, schema, limit, args = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4:]
try:
    a = Cpt(exe, cwd=os.environ.get("TREE")).call(args, schema, limit)
    print(json.dumps({"held": a.held, "value": a.value}))
except CptError as e:
    print(json.dumps({"kind": e.kind, "message": e.message}))
"#;

/// Calls any executable through the client with a timeout; prints the outcome and elapsed seconds.
const CALL_TIMEOUT: &str = r#"
import json, sys, time
from cpt_client import Cpt, CptError
exe, timeout = sys.argv[1], float(sys.argv[2])
start = time.monotonic()
try:
    a = Cpt(exe).call([], "cpt.x/1", timeout=timeout)
    print(json.dumps({"held": a.held, "value": a.value, "elapsed": time.monotonic() - start}))
except CptError as e:
    print(json.dumps({"kind": e.kind, "message": e.message, "elapsed": time.monotonic() - start}))
"#;

fn call(exe: &str, schema: &str, args: &[&str], envs: &[(&str, &str)]) -> Value {
    call_limit(exe, schema, 1 << 20, args, envs)
}

fn call_limit(exe: &str, schema: &str, limit: usize, args: &[&str], envs: &[(&str, &str)]) -> Value {
    let limit = limit.to_string();
    let mut a = vec![exe, schema, limit.as_str()];
    a.extend(args);
    let (code, v, all) = python(CALL, &a, envs);
    assert_eq!(code, Some(0), "{all}");
    v
}

struct Tree {
    _t: tempfile::TempDir,
    base: PathBuf,
}

impl Tree {
    fn new() -> Tree {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let root = base.join("tree");
        for d in [root.join("common"), root.join("b"), base.join("config"), base.join("state")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        fs::write(root.join("common/.label.toml"), "compartment = \"common\"\n").unwrap();
        fs::write(root.join("b/.label.toml"), "compartment = \"example-co\"\n").unwrap();
        Tree { _t: t, base }
    }

    fn envs(&self) -> Vec<(&'static str, String)> {
        vec![
            ("HOME", self.base.display().to_string()),
            ("CPT_CONFIG_DIR", self.base.join("config").display().to_string()),
            ("CPT_STATE_DIR", self.base.join("state").display().to_string()),
        ]
    }

    /// A stand-in for cpt: a shell script at an absolute path.
    fn fake(&self, name: &str, body: &str) -> String {
        let p = self.base.join(name);
        tree::program(&p, &format!("#!/bin/sh\n{body}\n"));
        p.display().to_string()
    }
}

/// The client calling the real cpt in the tree (`Cpt(exe, cwd=<tree>)`).
fn call_in(t: &Tree, schema: &str, args: &[&str]) -> Value {
    let limit = (1 << 20).to_string();
    let mut a = vec![env!("CARGO_BIN_EXE_cpt"), schema, limit.as_str()];
    a.extend(args);
    let tree = t.base.join("tree").display().to_string();
    let envs = t.envs();
    let mut e: Vec<(&str, &str)> = envs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    e.push(("TREE", &tree));
    let (code, v, all) = python(CALL, &a, &e);
    assert_eq!(code, Some(0), "{all}");
    v
}

#[test]
fn the_python_client_returns_cpt_s_answer_of_the_schema_it_asked_for_and_refuses_another() {
    let t = Tree::new();
    let v = call_in(&t, "cpt.def-list/1", &["def", "list", "example-co"]);
    assert!(v["held"] == true && v["value"]["schema"] == "cpt.def-list/1" && v["value"]["items"].is_array(), "{v}");
    // The same answer asked for as another schema: refused, not guessed.
    let v = call_in(&t, "cpt.agenda/1", &["def", "list", "example-co"]);
    assert_eq!(v["kind"], "protocol", "{v}");
    assert!(v["message"].as_str().unwrap().contains("expected cpt.agenda/1"), "{v}");
}

#[test]
fn the_python_client_raises_cpt_s_error_with_its_kind_and_message_not_the_human_line() {
    let t = Tree::new();
    let v = call_in(&t, "cpt.def-show/1", &["def", "show", "example-co", "cpt.glossary/1", "none"]);
    assert_eq!(v["kind"], "not_found", "{v}");
    let m = v["message"].as_str().unwrap();
    assert!(m.starts_with("no definition cpt.glossary/1 'none'") && !m.contains("cpt:") && !m.contains("{"), "{v}");
    // A stand-in that writes a human line, then cpt.error/1: the kind and message are the JSON's.
    let fake = t.fake(
        "refuses",
        r#"echo "cpt: some human words" >&2; echo '{"schema":"cpt.error/1","error":"the label does not allow it ","kind":"refused"}' >&2; exit 1"#,
    );
    let v = call(&fake, "cpt.act-read/1", &[], &[]);
    assert_eq!(v, json!({"kind": "refused", "message": "the label does not allow it"}));
    // No cpt.error/1 and no answer: an error with what cpt said.
    let fake = t.fake("crashes", "echo boom >&2; exit 3");
    let v = call(&fake, "cpt.x/1", &[], &[]);
    assert!(v["kind"] == "error" && v["message"].as_str().unwrap().contains("boom"), "{v}");
    // Not JSON.
    let fake = t.fake("chatty", "echo hello");
    assert_eq!(call(&fake, "cpt.x/1", &[], &[])["kind"], "protocol");
}

#[test]
fn the_python_client_tells_an_answer_that_did_not_hold_from_an_error() {
    let t = Tree::new();
    let fake = t.fake("no", r#"echo '{"schema":"cpt.act-read/1","outcome":"filtered"}'; exit 1"#);
    let v = call(&fake, "cpt.act-read/1", &[], &[]);
    assert_eq!(v, json!({"held": false, "value": {"schema": "cpt.act-read/1", "outcome": "filtered"}}));
}

#[test]
fn the_python_client_needs_an_absolute_cpt_and_reads_a_bounded_answer() {
    let t = Tree::new();
    let v = call("cpt", "cpt.def-list/1", &["def", "list"], &[]);
    assert_eq!(v["kind"], "usage", "{v}");
    let v = call(&t.base.join("none").display().to_string(), "cpt.x/1", &[], &[]);
    assert_eq!(v["kind"], "spawn", "{v}");
    // More than the limit: refused, and cpt is not waited on to finish writing.
    let fake = t.fake("floods", r#"printf '{"schema":"cpt.x/1","pad":"'; yes x | head -c 200000 | tr -d '\n'; printf '"}'"#);
    let v = call_limit(&fake, "cpt.x/1", 1000, &[], &[]);
    assert!(v["kind"] == "protocol" && v["message"].as_str().unwrap().contains("1000 bytes"), "{v}");
    assert_eq!(call_limit(&fake, "cpt.x/1", 1 << 20, &[], &[])["held"], true);
}

#[test]
fn the_python_client_timeout_kills_cpt_and_does_not_wait_for_a_pipe_holder() {
    let t = Tree::new();
    let slow = t.fake("slow-cpt", "exec sleep 5");
    let (code, v, all) = python(CALL_TIMEOUT, &[slow.as_str(), "0.2"], &[]);
    assert_eq!(code, Some(0), "{all}");
    assert_eq!(v["kind"], "timeout", "{v}");
    assert!(v["elapsed"].as_f64().unwrap() < 2.0, "{v}");

    // The direct child has exited, but its child keeps the answer pipe open. The timeout is
    // for the whole exchange, so the client does not wait for that pipe holder.
    let holder = t.fake("pipe-holder-cpt", "sleep 2 &\nexit 0");
    let (code, v, all) = python(CALL_TIMEOUT, &[holder.as_str(), "0.15"], &[]);
    assert_eq!(code, Some(0), "{all}");
    assert_eq!(v["kind"], "timeout", "{v}");
    assert!(v["elapsed"].as_f64().unwrap() < 1.5, "{v}");

    let script = "import json\nfrom cpt_client import Cpt, CptError\ntry:\n    Cpt(sys.argv[1]).call([], \"cpt.x/1\", timeout=0)\nexcept CptError as e:\n    print(json.dumps({\"kind\": e.kind}))";
    let (code, v, all) = python(&format!("import sys\n{script}"), &[slow.as_str()], &[]);
    assert_eq!(code, Some(0), "{all}");
    assert_eq!(v["kind"], "usage", "{v}");
}

#[test]
fn the_python_client_gives_cpt_only_the_kept_environment() {
    let t = Tree::new();
    let fake =
        t.fake("env", r#"printf '{"schema":"cpt.env/1","config":"%s","secret":"%s","session":"%s"}' "$CPT_CONFIG_DIR" "$NOT_KEPT_TOKEN" "$CPT_SESSION""#);
    let v = call(&fake, "cpt.env/1", &[], &[("CPT_CONFIG_DIR", "/c"), ("NOT_KEPT_TOKEN", "s3cret"), ("CPT_SESSION", "s1")]);
    assert_eq!(v["value"], json!({"schema": "cpt.env/1", "config": "/c", "secret": "", "session": "s1"}));
    // A program started for cpt's sake keeps cpt's folders but not the session's variables.
    let (code, v, all) = python(
        "import json, cpt_client; print(json.dumps(cpt_client.kept_env()))",
        &[],
        &[("CPT_CONFIG_DIR", "/c"), ("NOT_KEPT_TOKEN", "s3cret"), ("CPT_SESSION", "s1")],
    );
    assert_eq!(code, Some(0), "{all}");
    assert!(v["CPT_CONFIG_DIR"] == "/c" && v.get("NOT_KEPT_TOKEN").is_none() && v.get("CPT_SESSION").is_none(), "{v}");
}

#[test]
fn a_program_s_error_is_one_cpt_error_line_with_a_kind_the_schema_knows() {
    // An uncaught CptError keeps cpt's kind; this side's protocol and timeout are written as error.
    for (kind, written) in [("refused", "refused"), ("protocol", "error"), ("timeout", "error")] {
        let script = format!("from cpt_client import CptError, run\ndef main():\n    raise CptError('{kind}', 'nope')\nrun(main)");
        let (code, v, all) = python(&script, &[], &[]);
        assert_eq!((code, &v), (Some(2), &Value::Null), "{all}");
        let line: Value = serde_json::from_str(all.trim()).unwrap();
        assert_eq!(line, json!({"schema": "cpt.error/1", "kind": written, "error": "cpt: nope"}));
    }
    // Anything else unexpected: an error, never a traceback; a finding is exit 1.
    let (code, _, all) = python("from cpt_client import run\nrun(lambda: 1 / 0)", &[], &[]);
    assert!(code == Some(2) && all.contains("cpt.error/1") && all.contains("ZeroDivisionError") && !all.contains("Traceback"), "{all}");
    let (code, _, all) = python("from cpt_client import run, FOUND\nrun(lambda: FOUND)", &[], &[]);
    assert_eq!(code, Some(1), "{all}");
}

/// The files a kit carries copies of, by module name.
fn shared() -> Vec<String> {
    let mut names: Vec<String> =
        fs::read_dir(canonical().parent().unwrap()).unwrap().flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".py").map(str::to_owned)).collect();
    names.sort();
    names
}

#[test]
fn every_kit_carries_and_installs_the_shared_files_its_programs_import() {
    let shared = shared();
    assert_eq!(shared, ["cpt_client", "cpt_connector", "cpt_external_mcp", "cpt_https", "cpt_lint", "cpt_operator", "cpt_page"]);
    let kits = Path::new(env!("CARGO_MANIFEST_DIR")).join("kits");
    let mut copies = 0;
    for kit in fs::read_dir(&kits).unwrap().flatten().map(|e| e.path()).filter(|k| k.join("bin").is_dir()) {
        let bin = kit.join("bin");
        let manifest: toml::Table = toml::from_str(&fs::read_to_string(kit.join("kit.toml")).unwrap()).unwrap();
        let listed = |file: &str| manifest["programs"].as_array().is_some_and(|p| p.iter().any(|p| p.as_str() == Some(file)));
        // The copies' own imports count too: cpt_page needs cpt_client.
        let sources: Vec<String> = fs::read_dir(&bin)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "py"))
            .map(|e| fs::read_to_string(e.path()).unwrap())
            .collect();
        for name in &shared {
            let (from, import, file) = (format!("from {name} import"), format!("import {name}"), format!("{name}.py"));
            let used = sources.iter().any(|s| s.lines().any(|l| l.starts_with(&from) || l.starts_with(&import)));
            assert_eq!(used, bin.join(&file).is_file(), "{}: bin/{file} is there exactly when a program imports it", kit.display());
            if used {
                copies += 1;
                assert!(
                    fs::read(bin.join(&file)).unwrap() == fs::read(canonical().with_file_name(&file)).unwrap(),
                    "{}: bin/{file} differs from the canonical file: copy it over",
                    kit.display()
                );
                assert!(listed(&format!("bin/{file}")), "{}: programs must list bin/{file} so install places it", kit.display());
            }
        }
    }
    assert!(copies >= 1, "the meeting-minutes kit carries the client");
}

#[test]
fn an_operators_program_starts_only_with_an_absolute_cpt_and_outside_a_session() {
    let d = tempfile::tempdir().unwrap();
    let cpt = |name: &str, session: bool| {
        let p = d.path().join(name);
        tree::program(&p, &format!("#!/bin/sh\nprintf '{{\"schema\":\"cpt.caller/1\",\"session\":{session}}}'\n"));
        p.display().to_string()
    };
    let script = "import json, sys\nfrom cpt_operator import operator_client\n\
        try: print(json.dumps(operator_client(sys.argv[1], sys.argv[2], 'mail intake') is not None))\n\
        except ValueError as e: print(json.dumps(str(e)))";
    let folder = d.path().to_str().unwrap();
    for (exe, want) in [
        (cpt("person", false), json!(true)),
        (cpt("agent", true), json!("run mail intake as an operator, outside CPT sessions")),
        ("cpt".into(), json!("the cpt executable must be an absolute path")),
    ] {
        let (_, v, all) = python(script, &[&exe, folder], &[]);
        assert_eq!(v, want, "{all}");
    }
}

#[test]
fn a_lint_reads_one_plain_file_and_exits_by_its_findings() {
    let d = tempfile::tempdir().unwrap();
    let file = |name: &str, text: &str| {
        fs::write(d.path().join(name), text).unwrap();
        d.path().join(name).display().to_string()
    };
    let script = "from cpt_client import run\nfrom cpt_lint import Artifact, answer, command, strings\n\
        def lint(path, policy=None):\n    a = Artifact(path, 1024)\n\
        \x20   return answer('t/1', a.missing_sections(strings({'s': ['Scope', 'Facts']}, 's', 'policy', some=True)) + a.unnamed(['Logs'], 'term', 'not named'), a, policy)\n\
        run(lambda: command(lint, 'lint.py <file>'))";
    let good = file("good.md", "# Scope of work\n\n## Facts\n\nsee the LOGS\n");
    let (code, v, all) = python(script, &[&good], &[]);
    assert_eq!((code, &v), (Some(0), &json!({ "schema": "t/1", "ok": true, "findings": [], "artifact": good, "policy": null })), "{all}");
    let (code, v, all) = python(script, &[&file("bad.md", "# Scope\n\nFacts\n")], &[]);
    let found = json!([{ "rule": "required-section", "message": "missing section: Facts" }, { "rule": "term", "message": "not named: Logs" }]);
    assert_eq!((code, &v["findings"]), (Some(1), &found), "{all}");
    std::os::unix::fs::symlink(&good, d.path().join("link.md")).unwrap();
    let link = d.path().join("link.md").display().to_string();
    for args in [vec![link.as_str()], vec![], vec![file("long.md", &"x".repeat(1025)).leak()]] {
        let (code, v, all) = python(script, &args, &[]);
        assert!(code == Some(2) && v.is_null() && all.contains("cpt.error/1"), "{args:?}: {all}");
    }
    let (_, v, all) = python(
        "import json\nfrom cpt_lint import strings\nout = [strings({}, 'k', 'p', optional=True)]\n\
        for d, o in [({}, {}), ({'k': ['']}, {}), ({'k': 'x'}, {}), ({'k': []}, {'some': True})]:\n\
        \x20   try: out.append(strings(d, 'k', 'p', **o))\n\x20   except ValueError as e: out.append(str(e))\nprint(json.dumps(out))",
        &[],
        &[],
    );
    let list = "p k must be a list of strings";
    assert_eq!(v, json!([[], list, list, list, "p k must be a non-empty list"]), "{all}");
}

/// `serve` with one tool `echo` and one that raises, given `lines` on its stdin.
fn connector(lines: &str) -> (Option<i32>, Vec<Value>, String) {
    let script = "from cpt_connector import serve, text, failure, unknown_tool\n\
        def call(name, a):\n    if name == 'echo': return text(str(a.get('say')), a)\n    if name == 'fails': return failure('no\\nluck')\n    if name == 'raises': raise OSError('half done')\n    raise unknown_tool()\n\
        serve('t', '1', [{'name': 'echo'}], call)";
    let mut child = Command::new("python3")
        .args(["-c", script])
        .env("PYTHONPATH", canonical().parent().unwrap())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let lines = lines.to_owned();
    let feed = std::thread::spawn(move || std::io::Write::write_all(&mut stdin, lines.as_bytes()));
    let o = child.wait_with_output().unwrap();
    let _ = feed.join().unwrap();
    let said = String::from_utf8(o.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    (o.status.code(), said, String::from_utf8_lossy(&o.stderr).into_owned())
}

#[test]
fn a_python_connector_answers_as_the_rust_one_does() {
    let lines = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":"p","method":"ping"}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"echo","arguments":{"say":"青葉"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"fails"}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"other"}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"echo","arguments":[1]}}),
        json!({"jsonrpc":"2.0","id":9,"method":"resources/list"}),
    ];
    let (code, said, err) = connector(&lines.map(|v| v.to_string()).join("\n"));
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert_eq!(
        said.iter().map(|v| v["id"].clone()).collect::<Vec<_>>(),
        [json!(1), json!(2), json!("p"), json!(4), json!(5), json!(6), json!(7), json!(8), json!(9)]
    );
    assert_eq!(said[0]["result"]["protocolVersion"], cpt_adapter::mcp::MCP_PROTOCOL_VERSION);
    assert_eq!(said[1]["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(said[2]["result"], json!({}));
    assert_eq!(said[3]["result"]["tools"], json!([{"name": "echo"}]));
    assert_eq!(said[4]["result"], json!({"content": [{"type": "text", "text": "青葉"}], "structuredContent": {"say": "青葉"}, "isError": false}));
    assert_eq!((&said[5]["result"]["isError"], &said[5]["result"]["content"][0]["text"]), (&json!(true), &json!("no luck")));
    assert_eq!([6, 7, 8].map(|i| said[i]["error"]["code"].as_i64().unwrap()), [-32602, -32602, -32601]);
}

#[test]
fn a_python_connector_refuses_what_is_no_request_and_reads_on() {
    let long = json!({"jsonrpc":"2.0","id":1,"method":"ping","pad":"x".repeat(3 << 20)});
    let half = r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"echo","arguments":{"say":"\ud800"}}}"#;
    let ping = json!({"jsonrpc":"2.0","id":6,"method":"ping"});
    let (code, said, err) = connector(&format!("{long}\nnot json\n[]\n\n{{\"id\":1.5,\"method\":\"ping\"}}\n{half}\n{ping}\n"));
    assert_eq!((code, err.as_str(), said.len()), (Some(0), "", 6), "{said:?}");
    assert_eq!(
        [0, 1, 2, 3].map(|i| (said[i]["id"].is_null(), said[i]["error"]["code"].as_i64().unwrap())),
        [(true, -32600), (true, -32700), (true, -32600), (true, -32600)]
    );
    assert_eq!((&said[4]["result"]["content"][0]["text"], &said[5]["id"]), (&json!("?"), &json!(6)));
}

/// What a tool did before it raised is not known, so it is never answered as a failure: an
/// asker such as cpt-payment would read that as "not started" and ask again.
#[test]
fn a_python_connector_does_not_answer_for_a_tool_that_raised() {
    let calls = [json!({"id":1,"method":"tools/call","params":{"name":"raises"}}), json!({"id":2,"method":"ping"})];
    let (code, said, err) = connector(&calls.map(|v| v.to_string()).join("\n"));
    assert!(code == Some(1) && said.is_empty() && err.contains("half done"), "{code:?} {said:?} {err}");
}

/// An installed kit's folder is the operator's: a file a program leaves there is a change to
/// accept, and until then nothing runs on its own. So no program leaves its imports' bytecode.
#[test]
fn a_program_writes_nothing_beside_itself() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut ran = 0;
    for holder in ["kits", "projects"] {
        for bin in fs::read_dir(root.join(holder)).unwrap().flatten().map(|e| e.path().join("bin")).filter(|b| b.is_dir()) {
            let t = tree::Tree::new();
            let mut programs = Vec::new();
            for from in fs::read_dir(&bin).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "py")) {
                let to = t.root.join(from.file_name().unwrap());
                fs::copy(&from, &to).unwrap();
                if fs::read_to_string(&from).unwrap().contains("__main__") {
                    programs.push(to);
                }
            }
            let names = || fs::read_dir(&t.root).unwrap().flatten().map(|e| e.file_name()).collect::<std::collections::BTreeSet<_>>();
            let before = names();
            for p in &programs {
                // With no arguments it says how it is used, or serves an empty input; its imports are done by then.
                let o = Command::new("python3")
                    .arg(p)
                    .current_dir(&t.base)
                    .env_remove("PYTHONDONTWRITEBYTECODE")
                    .stdin(std::process::Stdio::null())
                    .output()
                    .unwrap();
                let err = String::from_utf8_lossy(&o.stderr);
                assert!(!err.contains("ImportError") && !err.contains("ModuleNotFoundError"), "{}: {err}", p.display());
                assert_eq!(names(), before, "{} ({}): set sys.dont_write_bytecode before the first import of a file next to it", p.display(), bin.display());
                ran += 1;
            }
        }
    }
    assert!(ran > 30, "{ran}");
}

#[test]
fn a_definition_is_read_only_as_cpt_showed_it_and_for_its_own_compartment() {
    let t = tree::Tree::new();
    let file = t.base.join("def.json");
    let path = file.to_str().unwrap();
    let load = |text: &str, compartment: &str| {
        fs::write(&file, text).unwrap();
        python(
            "import json, sys\nfrom cpt_client import load_def, run\nrun(lambda: print(json.dumps(load_def(sys.argv[1], 'cpt.x/1', sys.argv[2] or None))))",
            &[path, compartment],
            &[],
        )
    };
    let shown = json!({"schema": "cpt.def-show/1", "compartment": "a", "content": {"schema": "cpt.x/1", "n": 1}}).to_string();
    for c in ["a", ""] {
        let (code, v, all) = load(&shown, c);
        assert_eq!((code, &v["n"]), (Some(0), &json!(1)), "{all}");
    }
    let long = format!("{shown}{}", " ".repeat(1 << 20));
    for (text, c, why) in [
        (shown.as_str(), "b", "not 'b'"),
        (&shown.replace("cpt.x/1", "cpt.y/1"), "a", "cpt def show"),
        ("schema = \"cpt.x/1\"", "a", "cpt def show"),
        ("[]", "a", "cpt def show"),
        (&long, "a", "1024 KiB"),
    ] {
        let (code, v, all) = load(text, c);
        assert!(code == Some(2) && v.is_null() && all.contains("cpt.error/1") && all.contains(why), "{why}: {code:?} {all}");
    }
}

/// The token goes to the host the connector named and nowhere else, and no error tells it.
#[test]
fn a_python_connector_s_token_follows_no_redirect_and_is_in_no_error() {
    let script = r#"
import email.message, io, json, sys, urllib.request, urllib.response
import cpt_https
asked = []
class Net(urllib.request.BaseHandler):
    handler_order = 100
    def __init__(self, code, body, to=None):
        self.code, self.body, self.to = code, body, to
    def https_open(self, req):
        asked.append(req.host)
        h = email.message.Message()
        if self.to: h["Location"] = self.to
        r = urllib.response.addinfourl(io.BytesIO(self.body), h, req.full_url, self.code)
        r.msg = "x"
        return r
out = []
for net, host, path, token in [
    (Net(200, b'{"a": 1}'), "api.example.com", "/x", "tok-1"),
    (Net(302, b"", "https://evil.example/"), "api.example.com", "/x", "tok-1"),
    (Net(307, b"", "https://evil.example/"), "api.example.com", "/x", "tok-1"),
    (Net(200, b"tok-1 is not json"), "api.example.com", "/x", "tok-1"),
    (Net(200, b" " * 200), "api.example.com", "/x", "tok-1"),
    (Net(200, b"{}"), "api.example.com", "@evil.example/", "tok-1"),
    (Net(200, b"{}"), "api.example.com@evil.example", "/", "tok-1"),
    (Net(200, b"{}"), "api.example.com", "/x", "tok-1\n"),
    (Net(200, b"{}"), "api.example.com", "/x", ""),
]:
    cpt_https._OPENER = urllib.request.build_opener(cpt_https._NoRedirect, net)
    try: out.append(cpt_https.ask("mail", host, path, token, "MAIL_TOKEN", limit=100))
    except ValueError as e: out.append(str(e))
print(json.dumps({"out": out, "asked": asked}))
"#;
    let (code, v, all) = python(script, &[], &[]);
    assert_eq!(code, Some(0), "{all}");
    let bad_place = "mail service: a host name and a path from its root are needed";
    assert_eq!(
        v["out"],
        json!([
            {"a": 1},
            "mail service answered HTTP 302",
            "mail service answered HTTP 307",
            "mail service answered something else than JSON",
            "mail response exceeded 100 bytes",
            bad_place,
            bad_place,
            "MAIL_TOKEN contains invalid characters",
            "MAIL_TOKEN is not configured"
        ])
    );
    assert_eq!(v["asked"], json!(vec!["api.example.com"; 5]), "{all}");
}
