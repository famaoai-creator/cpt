//! The operator's gate reads its store (cpt.store/1) with the grant cpt gives each start of
//! it: inside a session's tool calls, where every other `cpt store` is refused. It reads at
//! every point, writes only at launch, reaches only the extension gate.toml names, and the
//! grant is void once the gate has answered.
use cpt_client::{Cpt, Sql, OPERATOR};
use serde_json::json;
use std::fs;
use std::path::Path;

fn w(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

#[cfg(unix)]
#[test]
fn the_gate_reads_its_store_with_its_grant_and_writes_only_at_launch() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (root, state, config) = (base.join("tree"), base.join("state"), base.join("config"));
    w(&root.join(cpt::ROOT_FILE), "");
    w(&root.join("company-a/.label.toml"), "compartment = \"company-a\"\nallow = []\n");
    fs::create_dir_all(&state).unwrap();
    w(&config.join("ext/control.toml"), "[cpt]\nscopes = [\"operator\"]\n");
    w(&config.join("ext/other.toml"), "[cpt]\nscopes = [\"operator\"]\n");
    // This process is the hook here: cpt's folders and binary, as cpt would have them.
    unsafe {
        std::env::set_var("CPT_STATE_DIR", &state);
        std::env::set_var("CPT_CONFIG_DIR", &config);
        std::env::set_var("CPT_EXE", env!("CARGO_BIN_EXE_cpt"));
    }

    // The operator's program makes its table and records an approval.
    let cpt = Cpt::new(env!("CARGO_BIN_EXE_cpt")).in_dir(&root).env("CPT_STATE_DIR", &state).env("CPT_CONFIG_DIR", &config);
    let store = cpt.store("control", OPERATOR);
    store.migrate(&[(1, Sql::same("CREATE TABLE approvals (reference TEXT PRIMARY KEY, run TEXT)"))]).unwrap();
    store.exec(Sql::same("INSERT INTO approvals VALUES ('one', NULL)"), &[]).unwrap();

    // The gate: reads the approval, tries to consume it, and tries another extension's store.
    // It writes what each `cpt store` did, and its grant, to files beside it.
    let out = base.join("out");
    fs::create_dir_all(&out).unwrap();
    let script = base.join("gate.sh");
    let o = out.display();
    w(
        &script,
        &format!(
            r#"#!/bin/sh
req=$(cat)
grant=$(printf '%s' "$req" | sed -n 's/.*"grant":"\([0-9a-f]*\)".*/\1/p')
cpt=$(printf '%s' "$req" | sed -n 's/.*"cpt":"\([^"]*\)".*/\1/p')
point=$(printf '%s' "$req" | sed -n 's/.*"point":"\([a-z]*\)".*/\1/p')
printf '%s' "$grant" > {o}/grant
run() {{ printf '{{"schema":"cpt.store/1","ext":"%s","scope":"operator","grant":"%s",%s}}' "$1" "$grant" "$2" | "$cpt" store > /dev/null 2> {o}/$3.err; echo $? > {o}/$3; }}
run control '"op":"query","sql":"SELECT reference FROM approvals WHERE run IS NULL"' $point-read
run control '"op":"tx","statements":[{{"sql":"UPDATE approvals SET run = '"'"'r1'"'"' WHERE reference = '"'"'one'"'"' AND run IS NULL","expect":{{"changed":1}}}}]' $point-write
run control '"op":"migrate","steps":[{{"version":2,"sql":"CREATE TABLE x (y TEXT)"}}]' $point-migrate
run other '"op":"query","sql":"SELECT 1"' $point-other
echo '{{"decision":"allow"}}'
"#
        ),
    );
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let gate = cpt::gate::Gate {
        command: vec![script.display().to_string()],
        timeout_ms: 10_000,
        points: vec!["launch".into(), "tool".into()],
        cedar: None,
        store: Some("control".into()),
    };
    gate.check().unwrap();
    let read = |f: &str| fs::read_to_string(out.join(f)).unwrap().trim().to_owned();

    // A tool call: it reads, and nothing else.
    let tool = json!({ "point": "tool", "compartment": "company-a", "run": "r1", "tool": "Read", "reach": { "files": [] } });
    assert_eq!(cpt::gate::consult(&root, &gate, tool), None);
    assert_eq!(read("tool-read"), "0", "{}", read("tool-read.err"));
    for refused in ["tool-write", "tool-migrate", "tool-other"] {
        assert_eq!(read(refused), "1", "{refused}: {}", read(&format!("{refused}.err")));
        assert!(read(&format!("{refused}.err")).contains("refused"), "{refused}: {}", read(&format!("{refused}.err")));
    }
    assert_eq!(store.query(Sql::same("SELECT run FROM approvals"), &[]).unwrap()[0]["run"], json!(null), "a tool call consumed nothing");

    // At launch it consumes the approval once.
    let launch = json!({ "point": "launch", "compartment": "company-a", "run": "r1", "llm": "claude" });
    assert_eq!(cpt::gate::consult(&root, &gate, launch), None);
    assert_eq!(read("launch-write"), "0", "{}", read("launch-write.err"));
    assert_eq!(read("launch-migrate"), "1");
    assert_eq!(store.query(Sql::same("SELECT run FROM approvals"), &[]).unwrap()[0]["run"], "r1");

    // Once the gate answered, its grant is void, even to a process that read it.
    let stale = read("grant");
    let e = cpt
        .send(
            &["store"],
            &json!({ "schema": "cpt.store/1", "op": "query", "ext": "control", "scope": OPERATOR, "grant": stale, "sql": "SELECT 1" }),
            "cpt.store/1",
        )
        .unwrap_err();
    assert_eq!(e.kind, "refused", "{e}");
    assert_eq!(fs::read_dir(state.join(cpt::store::GRANTS_DIR)).unwrap().count(), 0, "no grant is left behind");
    // A made-up grant is no grant.
    let e = cpt
        .send(
            &["store"],
            &json!({ "schema": "cpt.store/1", "op": "query", "ext": "control", "scope": OPERATOR, "grant": "0".repeat(64), "sql": "SELECT 1" }),
            "cpt.store/1",
        )
        .unwrap_err();
    assert_eq!(e.kind, "refused", "{e}");

    // The audit log says which writes were the gate's.
    let log = fs::read_to_string(root.join(".cpt/audit.jsonl")).unwrap();
    assert!(log.lines().any(|l| l.contains("\"tool\":\"cpt store\"") && l.contains("\"by\":\"gate\"")), "{log}");
    assert!(!log.contains(&stale), "the grant is not recorded");
}

#[test]
fn a_store_needs_a_program_to_use_it() {
    let e = cpt::gate::Gate { command: Vec::new(), timeout_ms: 5000, points: vec!["tool".into()], cedar: Some(String::new()), store: Some("control".into()) }
        .check()
        .unwrap_err();
    assert!(e.contains("store is for the gate's program"), "{e}");
    let e = cpt::gate::Gate::parse("command = [\"g\"]\nstore = \"Bad Name\"\n").unwrap_err();
    assert!(e.contains("registered extension's name"), "{e}");
}
