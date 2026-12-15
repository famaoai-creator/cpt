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

#[test]
fn every_kit_s_copy_of_the_python_client_is_the_canonical_file_and_installed_with_it() {
    let want = fs::read(canonical()).unwrap();
    let kits = Path::new(env!("CARGO_MANIFEST_DIR")).join("kits");
    let mut copies = 0;
    for kit in fs::read_dir(&kits).unwrap().flatten().map(|e| e.path()) {
        let bin = kit.join("bin");
        let copy = bin.join("cpt_client.py");
        let uses =
            fs::read_dir(&bin).into_iter().flatten().flatten().any(|e| {
                e.path().extension().is_some_and(|x| x == "py") && fs::read_to_string(e.path()).unwrap_or_default().contains("from cpt_client import")
            });
        if !copy.exists() {
            assert!(!uses, "{}: its programs import cpt_client, so it carries bin/cpt_client.py", kit.display());
            continue;
        }
        copies += 1;
        assert!(fs::read(&copy).unwrap() == want, "{} differs from {}: copy the canonical file over it", copy.display(), canonical().display());
        let manifest: toml::Table = toml::from_str(&fs::read_to_string(kit.join("kit.toml")).unwrap()).unwrap();
        let programs = manifest["programs"].as_array().unwrap();
        assert!(
            programs.iter().any(|p| p.as_str() == Some("bin/cpt_client.py")),
            "{}: programs must list bin/cpt_client.py so install places it",
            kit.display()
        );
    }
    assert!(copies >= 1, "the meeting-minutes kit carries the client");
}
