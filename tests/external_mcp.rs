//! External-client MCP bridge (`cpt mcp --external`): one person-issued grant supports
//! both Bridge 2 (destination-gated scoped tools) and Bridge 1 (confined delegation via
//! `cpt run`), while never granting person authority.

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::process::Stdio;
#[path = "support/tree.rs"]
mod tree;
use tree::Tree as T;

fn server(t: &T, token: &str) -> cpt::mcp::ExternalServer {
    cpt::mcp::ExternalServer { token: token.to_owned(), config_dir: Some(t.config.clone()), state_dir: t.state.clone() }
}

fn tool_names(s: &cpt::mcp::ExternalServer) -> Vec<String> {
    let reply = s.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).unwrap();
    reply["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
}

fn call(s: &cpt::mcp::ExternalServer, name: &str, args: Value) -> (bool, String) {
    let reply = s.handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap();
    let r = &reply["result"];
    (!r["isError"].as_bool().unwrap_or(true), r["content"][0]["text"].as_str().unwrap_or("").to_owned())
}

fn setup_tree() -> T {
    let t = T::new();
    t.write(
        cpt::AGREEMENTS_FILE,
        concat!(
            "[[agreement]]\nid = \"nda-secret\"\nowner = \"secret-co\"\nreader = \"dev\"\npath = \"share/dev\"\n",
            "[[agreement]]\nid = \"nda-open\"\nowner = \"open-co\"\nreader = \"dev\"\npath = \"share/dev\"\n",
        ),
    );
    t.label(
        "dev",
        "dev",
        concat!(
            "allow = [\"agy\", \"local-llm\"]\n\n",
            "[role.reader]\nllms = [\"agy\"]\nwrite = []\nshell = false\n\n",
            "[role.local]\nllms = [\"local-llm\"]\n\n",
            "[role.scoped]\nllms = [\"agy\"]\nwrite = [\"work/allowed\"]\nshell = false\n\n",
            "[channel.slack]\nkind = \"slack\"\ntoken = \"slack-tok\"\nto = [\"general\"]\n",
        ),
    );
    t.label("common", "common", "allow = []\n");
    t.label("secret-co", "secret-co", "allow = [\"local-llm\"]\n");
    t.label("open-co", "open-co", "allow = [\"agy\"]\n");
    t.write("common/defs/cpt.glossary/1/shared.toml", "schema = \"cpt.glossary/1\"\nname = \"shared\"\n[[entry]]\nterm = \"org\"\nmeaning = \"common\"\n");
    t.write("dev/work/notes.md", "hello external bridge\nneedle-line\n");
    t.write("dev/work/allowed/ok.md", "inside allowed\n");
    t.write("dev/work/blocked/no.md", "outside allowed\n");
    t.write("dev/defs/cpt.glossary/1/terms.toml", "schema = \"cpt.glossary/1\"\nname = \"terms\"\n[[entry]]\nterm = \"cpt\"\nmeaning = \"compartment\"\n");
    t.write("secret-co/share/dev/confidential.md", "secret from secret-co\n");
    t.write("open-co/share/dev/public.md", "shared from open-co\n");
    t
}

#[test]
fn grant_lifecycle_and_live_revocation() {
    let t = setup_tree();
    let dev = cpt::CompartmentId::new("dev").unwrap();
    let (g, token) = cpt::external::grant(&t.root, &t.state, &dev, "agy", None, cpt::external::Mode::Both, 1, "person:test").unwrap();
    let s = server(&t, &token);

    let names = tool_names(&s);
    for expected in ["scope_status", "do_plan", "delegate", "read", "list", "search", "inspect", "decisions", "work_open", "act_request"] {
        assert!(names.iter().any(|n| n == expected), "missing {expected} in {names:?}");
    }
    for forbidden in ["shell", "terminal_start", "talk_send", "propose_label_change", "propose_extension_grant"] {
        assert!(!names.iter().any(|n| n == forbidden), "forbidden {forbidden} exposed in {names:?}");
    }

    let (ok, text) = call(&s, "scope_status", json!({}));
    assert!(ok, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["compartment"], "dev");
    assert_eq!(v["destination"], "agy");
    assert_eq!(v["direct_egress_allowed"], true);
    assert_eq!(v["delegate_allowed"], true);

    // Revoking takes effect immediately on the next call using the same server instance.
    assert!(cpt::external::revoke(Some(&t.root), &t.state, &g.id, "person:test").unwrap());
    let (ok, text) = call(&s, "scope_status", json!({}));
    assert!(!ok);
    assert!(text.contains("invalid, expired, or revoked"), "{text}");

    let init = s.handle(&json!({ "jsonrpc": "2.0", "id": 3, "method": "initialize", "params": {} })).unwrap();
    assert!(init.get("error").is_some(), "{init}");
}

#[test]
fn external_grant_never_acts_as_person_and_refuses_under_session() {
    let t = setup_tree();
    let dev = cpt::CompartmentId::new("dev").unwrap();
    let (_g, token) = cpt::external::grant(&t.root, &t.state, &dev, "agy", None, cpt::external::Mode::Both, 1, "person:test").unwrap();

    // Cannot pass people_only commands.
    for args in [&["ext", "accept"][..], &["mcp", "grant", "dev", "--destination", "agy"][..]] {
        let out = t.cpt("").args(args).env(cpt::external::ENV, &token).stdin(Stdio::null()).output().unwrap();
        assert!(!out.status.success(), "{args:?} unexpectedly succeeded");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("for a person"), "{args:?}: {err}");
    }

    // `cpt mcp --external` refuses inside CPT_SESSION or CPT_RUN.
    for (k, v) in [("CPT_SESSION", "dev"), ("CPT_RUN", "run-1")] {
        let out = t.cpt("").args(["mcp", "--external"]).env(cpt::external::ENV, &token).env(k, v).stdin(Stdio::null()).output().unwrap();
        assert!(!out.status.success(), "{k}={v} should be refused");
    }

    // `cpt mcp --external` works via stdio outside any session.
    let mut child = t
        .cpt("")
        .args(["mcp", "--external"])
        .env(cpt::external::ENV, &token)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.as_mut().unwrap(), "{}", json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })).unwrap();
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let reply: Value = serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).unwrap();
    assert_eq!(reply["id"], 1);
    assert!(reply["result"].is_object());
}

#[test]
fn bridge2_tools_enforce_egress_provenance_and_role_and_audit() {
    let t = setup_tree();
    let dev = cpt::CompartmentId::new("dev").unwrap();
    let (g, token) = cpt::external::grant(&t.root, &t.state, &dev, "agy", None, cpt::external::Mode::Tools, 1, "person:test").unwrap();
    let s = server(&t, &token);

    // Mode `tools` omits and refuses `delegate`.
    assert!(!tool_names(&s).contains(&"delegate".to_owned()));
    let (ok, text) = call(&s, "delegate", json!({ "task": "hi" }));
    assert!(!ok && text.contains("does not allow delegate"), "{text}");

    // Read-only do_plan stays locked to `dev`.
    let (ok, text) = call(&s, "do_plan", json!({ "what": "something", "lang": "en" }));
    assert!(ok, "{text}");
    let plan: Value = serde_json::from_str(&text).unwrap();
    assert!(plan.get("stage").is_some(), "{plan}");

    // Own files succeed.
    let (ok, text) = call(&s, "read", json!({ "path": "work/notes.md" }));
    assert!(ok && text.contains("hello external bridge"), "{text}");
    let (ok, text) = call(&s, "list", json!({ "path": "work" }));
    assert!(ok && text.contains("notes.md"), "{text}");
    let (ok, text) = call(&s, "search", json!({ "path": "work", "query": "needle-line" }));
    assert!(ok && text.contains("needle-line"), "{text}");
    let (ok, text) = call(&s, "inspect", json!({ "path": "work/notes.md" }));
    assert!(ok && text.contains("\"sha256\""), "{text}");
    let (ok, text) = call(&s, "definitions", json!({}));
    assert!(ok && text.contains("terms"), "{text}");
    let (ok, text) = call(&s, "knowledge_health", json!({}));
    assert!(ok && text.contains("hygiene"), "{text}");

    // Decisions & Work lifecycle attributed to external:<id>:agy.
    let (ok, text) = call(&s, "raise_issue", json!({ "case": "c1", "title": "Choose format" }));
    assert!(ok && text.starts_with("raised "), "{text}");
    let issue_id = text.trim_start_matches("raised ").trim().to_owned();
    let (ok, text) = call(&s, "propose_decision", json!({ "case": "c1", "issue": issue_id, "value": "pdf", "reason": "standard" }));
    assert!(ok && text.starts_with("proposed as "), "{text}");
    let (ok, text) = call(&s, "decisions", json!({ "case": "c1" }));
    assert!(ok && text.contains("Choose format"), "{text}");

    let (ok, text) = call(&s, "work_open", json!({ "goal": "review note", "artifacts": ["work/notes.md"] }));
    assert!(ok && text.starts_with("opened "), "{text}");
    let wid = text.trim_start_matches("opened ").trim().to_owned();
    let (ok, text) = call(&s, "work_evidence", json!({ "id": wid, "criterion": 0, "note": "checked" }));
    assert!(ok && text.contains("sha256"), "{text}");
    let (ok, text) = call(&s, "work_deliver", json!({ "id": wid, "note": "ready" }));
    assert!(ok && text.contains("delivered"), "{text}");

    // Cross-compartment agreement file: allowed owner passes, disallowed owner is refused.
    let (ok, text) = call(&s, "read", json!({ "path": "../open-co/share/dev/public.md" }));
    assert!(ok && text.contains("shared from open-co"), "{text}");
    let (ok, text) = call(&s, "read", json!({ "path": "../secret-co/share/dev/confidential.md" }));
    assert!(!ok && text.contains("secret-co"), "{text}");

    // Audit log records grant attribution.
    let log = fs::read_to_string(t.root.join(".cpt/audit.jsonl")).unwrap();
    assert!(log.contains(&format!("\"grant\":\"{}\"", g.id)) || log.contains(&format!("\"grant\": \"{}\"", g.id)), "{log}");

    // `list` enforces provenance egress on agreement directories (no filename leak).
    let (ok, text) = call(&s, "list", json!({ "path": "../open-co/share/dev" }));
    assert!(ok && text.contains("public.md"), "{text}");
    let (ok, text) = call(&s, "list", json!({ "path": "../secret-co/share/dev" }));
    assert!(!ok && text.contains("secret-co") && !text.contains("confidential.md"), "{text}");

    // `definitions(compartment = "common")` checks egress against `dev`, not `common`'s allow = [].
    let (ok, text) = call(&s, "definitions", json!({ "compartment": "common" }));
    assert!(ok && text.contains("shared"), "{text}");

    // `agenda` works when egress is allowed.
    cpt::agenda::add(
        &t.root,
        "dev",
        &cpt::agenda::Spec { title: Some("Ship bridge".into()), at: Some("2026-12-30".into()), ..Default::default() },
        "person:test",
    )
    .unwrap();
    let (ok, text) = call(&s, "agenda", json!({}));
    assert!(ok && text.contains("Ship bridge"), "{text}");

    // `send` drafts an envelope without sending immediately.
    let (ok, text) = call(&s, "send", json!({ "channel": "slack", "to": "general", "text": "hello draft" }));
    assert!(ok && text.contains("not sent yet"), "{text}");

    // `read` bounds output to 256 KiB on a valid UTF-8 boundary.
    let big = "あ".repeat(120_000); // 360 KiB UTF-8
    t.write("dev/work/big.md", &big);
    let (ok, text) = call(&s, "read", json!({ "path": "work/big.md" }));
    assert!(ok && text.contains("[... truncated at 256 KiB]") && text.len() < 270 * 1024, "len={}", text.len());

    // Role `reader` (`write = []`) blocks writes, send, and act_request.
    let (_gr, rtok) = cpt::external::grant(&t.root, &t.state, &dev, "agy", Some("reader"), cpt::external::Mode::Tools, 1, "person:t").unwrap();
    let rs = server(&t, &rtok);
    assert!(!tool_names(&rs).contains(&"send".to_owned()));
    let (ok, text) = call(&rs, "read", json!({ "path": "work/notes.md" }));
    assert!(ok, "{text}");
    let (ok, text) = call(&rs, "work_open", json!({ "goal": "blocked" }));
    assert!(!ok && text.contains("read-only"), "{text}");
    let (ok, text) = call(&rs, "raise_issue", json!({ "case": "c1", "title": "blocked" }));
    assert!(!ok && text.contains("read-only"), "{text}");
    let (ok, text) = call(&rs, "send", json!({ "channel": "slack", "to": "general", "text": "nope" }));
    assert!(!ok && text.contains("read-only"), "{text}");
    let (ok, text) = call(&rs, "act_request", json!({ "connection": "x", "tool": "y" }));
    assert!(!ok && text.contains("read-only"), "{text}");

    // Role `scoped` (`write = ["work/allowed"]`) refuses work_evidence outside its write folder.
    let (_gs, stok) = cpt::external::grant(&t.root, &t.state, &dev, "agy", Some("scoped"), cpt::external::Mode::Tools, 1, "person:t").unwrap();
    let ss = server(&t, &stok);
    let place = cpt::work::Place { compartment: dev.clone(), dir: t.root.join("dev"), root: t.root.clone() };
    let scoped_wid = cpt::work::open(&place, "check scoped", vec![cpt::work::Criterion::Artifact("work/blocked/no.md".into())], "person:t").unwrap();
    let (ok, text) = call(&ss, "work_evidence", json!({ "id": scoped_wid, "criterion": 0 }));
    assert!(!ok && text.contains("role does not allow writing"), "{text}");
    let ok_wid = cpt::work::open(&place, "check ok", vec![cpt::work::Criterion::Artifact("work/allowed/ok.md".into())], "person:t").unwrap();
    let (ok, text) = call(&ss, "work_evidence", json!({ "id": ok_wid, "criterion": 0 }));
    assert!(ok && text.contains("sha256"), "{text}");

    let (_gl, ltok) = cpt::external::grant(&t.root, &t.state, &dev, "agy", Some("local"), cpt::external::Mode::Tools, 1, "person:t").unwrap();
    let ls = server(&t, &ltok);
    let (ok, text) = call(&ls, "read", json!({ "path": "work/notes.md" }));
    assert!(!ok && text.contains("does not allow egress"), "{text}");
}

#[test]
fn confidential_compartment_refuses_direct_egress_and_guides_to_delegate() {
    let t = setup_tree();
    let secret = cpt::CompartmentId::new("secret-co").unwrap();
    let (_g, token) = cpt::external::grant(&t.root, &t.state, &secret, "agy", None, cpt::external::Mode::Both, 1, "person:test").unwrap();
    let s = server(&t, &token);

    t.write("secret-co/work/private.md", "top secret\n");
    for (tool, args) in [
        ("read", json!({ "path": "work/private.md" })),
        ("list", json!({ "path": "work" })),
        ("search", json!({ "path": "work", "query": "top" })),
        ("agenda", json!({})),
        ("decisions", json!({})),
    ] {
        let (ok, text) = call(&s, tool, args);
        assert!(!ok, "{tool} should refuse: {text}");
        assert!(text.contains("use delegate"), "{tool}: {text}");
    }
}

#[test]
fn scope_status_reports_phase_hold_role_expiry_and_channels() {
    let t = setup_tree();
    let dev = cpt::CompartmentId::new("dev").unwrap();
    let (_g, token) = cpt::external::grant(&t.root, &t.state, &dev, "agy", Some("reader"), cpt::external::Mode::Both, 2, "person:test").unwrap();
    let s = server(&t, &token);

    cpt::autonomy::hold(&t.root, &t.state, "compartment:dev", "review pending", "person:test").unwrap();
    let (ok, text) = call(&s, "scope_status", json!({}));
    assert!(ok, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["phase"], "open", "{v}");
    assert_eq!(v["held"], "review pending", "{v}");
    assert_eq!(v["read_only_role"], true, "{v}");
    assert!(v["expires_in_seconds"].as_u64().is_some_and(|n| n > 0), "{v}");
    assert_eq!(v["channels"], json!(["slack"]), "{v}");
}

#[cfg(unix)]
#[test]
fn bridge1_delegate_runs_confined_strips_grant_env_and_filters_secrets() {
    let t = setup_tree();
    let agent = t.base.join("bin/fake-claude");
    let script = r#"
import json, os, sys
sid = "fake-%d" % os.getpid()
print(json.dumps({"type": "system", "subtype": "init", "session_id": sid}), flush=True)
for line in sys.stdin:
    msg = json.loads(line)["message"]["content"]
    if "LEAK-SECRET" in msg:
        answer = "found key AKIAIOSFODNN7EXAMPLE in config"
    else:
        has_grant = "CPT_EXTERNAL_GRANT" in os.environ
        session = os.environ.get("CPT_SESSION", "")
        answer = f"session={session};has_grant={has_grant}"
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": answer, "session_id": sid}), flush=True)
"#;
    tree::program(&agent, &format!("#!/bin/sh\nexec python3 -c '{}' \"$@\"\n", script.replace('\'', "'\\''")));
    fs::write(t.config.join("connections.toml"), "[local-llm]\nkind = \"llm\"\nagent = \"claude\"\n").unwrap();

    // Update secret-co label to allow local-llm (already set in setup_tree).
    let secret = cpt::CompartmentId::new("secret-co").unwrap();
    let (_g, token) = cpt::external::grant(&t.root, &t.state, &secret, "agy", None, cpt::external::Mode::Delegate, 1, "person:test").unwrap();

    // Mode `delegate` omits and refuses Bridge 2 tools.
    let s = server(&t, &token);
    assert!(!tool_names(&s).contains(&"read".to_owned()));
    let (ok, text) = call(&s, "read", json!({ "path": "work/private.md" }));
    assert!(!ok && text.contains("does not allow tool"), "{text}");

    // Ensure CPT_EXTERNAL_GRANT is NOT inherited by the inner `cpt run` agent even if set in parent env.
    // Run via subprocess `cpt mcp --external` so we control env cleanly without mutating test process env.
    let run_delegate = |task: &str| -> Value {
        let mut child = t
            .cpt("")
            .args(["mcp", "--external"])
            .env(cpt::external::ENV, &token)
            .env("CPT_CLAUDE", &agent)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "delegate", "arguments": { "task": task, "llm": "local-llm" } }
        });
        writeln!(child.stdin.as_mut().unwrap(), "{req}").unwrap();
        drop(child.stdin.take());
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let reply: Value = serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).unwrap();
        assert_eq!(reply["result"]["isError"], false, "{reply}");
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };

    let clean = run_delegate("say hello");
    assert_eq!(clean["answer_withheld"], false, "{clean}");
    assert_eq!(clean["answer"], "session=secret-co;has_grant=False", "{clean}");
    assert!(clean["run"].as_str().is_some_and(|r| r.starts_with("run-")), "{clean}");

    let leaked = run_delegate("LEAK-SECRET");
    assert_eq!(leaked["answer_withheld"], true, "{leaked}");
    assert!(leaked["answer"].is_null(), "{leaked}");
    assert!(matches!(leaked["filter_verdict"].as_str(), Some("hold" | "refuse")), "{leaked}");
}
