//! Extension panels: a program, pinned by its SHA-256, writes cpt.panel/1.
#![cfg(unix)]

use cpt_console::extension::{sha256_file, Extensions};
use cpt_console::model::View;
use cpt_console::source::Source;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn program(dir: &Path, name: &str, body: &str) -> String {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.to_string_lossy().into_owned()
}

fn ext(panels: serde_json::Value) -> Extensions {
    Extensions::from_settings(
        &json!({ "schema": "cpt.settings/1", "surface": false, "settings": { "panel": panels } }),
    )
}

#[test]
fn a_pinned_program_draws_a_panel() {
    let d = tempfile::tempdir().unwrap();
    let src = Source {
        exe: "/nonexistent/cpt".into(),
        root: d.path().to_path_buf(),
        compartments: vec![],
        person: None,
    };
    // It reads the request and answers with what it was asked for.
    let crm = program(
        d.path(),
        "crm",
        r#"read req
case "$req" in *'"compartment":"company-a"'*) who=a ;; *) who=all ;; esac
printf '{"schema":"cpt.panel/1","title":"","view":{"type":"table","columns":[{"key":"n","label":"N"}],"rows":[{"key":"1","compartment":"company-a","cells":{"n":"%s"}},{"key":"2","compartment":"company-b","cells":{"n":"b"}}]}}' "$who""#,
    );
    let x = ext(
        json!([{ "name": "crm", "title": "CRM", "command": [crm], "sha256": sha256_file(Path::new(&crm)).unwrap() }]),
    );
    assert!(x.problems.is_empty(), "{:?}", x.problems);
    let p = x
        .run_panel(&src, "crm", &json!({ "compartment": "company-a" }))
        .unwrap();
    assert_eq!(
        p.title, "CRM",
        "the declared title when the program gives none"
    );
    let View::Table { rows, .. } = &p.view else {
        panic!("{p:?}")
    };
    assert_eq!(rows[0].cells["n"], "a", "the request reached the program");
    let only = p.clone().only("company-a");
    let View::Table { rows, .. } = &only.view else {
        panic!()
    };
    assert_eq!(
        rows.len(),
        1,
        "rows of another compartment are not shown when one is chosen"
    );

    // Changed after it was pinned: it does not run.
    std::fs::write(&crm, "#!/bin/sh\necho '{}'\n").unwrap();
    let e = x.run_panel(&src, "crm", &json!({})).unwrap_err();
    assert!(e.contains("not the program that was pinned"), "{e}");
}

#[test]
fn what_a_program_writes_is_checked() {
    let d = tempfile::tempdir().unwrap();
    let src = Source {
        exe: "/nonexistent/cpt".into(),
        root: d.path().to_path_buf(),
        compartments: vec![],
        person: None,
    };
    let bad = program(
        d.path(),
        "bad",
        r#"echo '{"schema":"cpt.panel/1","title":"x","view":{"type":"table","columns":[],"rows":[{"key":"1","cells":{},"tone":"neon"}]}}'"#,
    );
    let shell = program(
        d.path(),
        "shell",
        r#"echo '{"schema":"cpt.panel/1","title":"x","view":{"type":"list","items":[{"title":"t","actions":[{"kind":"shell","label":"x","argv":["rm"]}]}]}}'"#,
    );
    let slow = program(d.path(), "slow", "sleep 5");
    let x = ext(json!([
        { "name": "bad", "command": [bad], "sha256": sha256_file(Path::new(&bad)).unwrap() },
        { "name": "shell", "command": [shell], "sha256": sha256_file(Path::new(&shell)).unwrap() },
        { "name": "slow", "command": [slow], "sha256": sha256_file(Path::new(&slow)).unwrap(), "timeout": 1 },
        { "name": "relative", "command": ["crm"], "sha256": "00" },
    ]));
    assert_eq!(x.panels.len(), 3);
    assert!(
        x.problems.iter().any(|p| p.contains("relative")),
        "{:?}",
        x.problems
    );
    assert!(x
        .run_panel(&src, "bad", &json!({}))
        .unwrap_err()
        .contains("tone"));
    let e = x.run_panel(&src, "shell", &json!({})).unwrap_err();
    assert!(
        e.contains("does not hold") && e.contains("shell"),
        "no kind of action but the console's: {e}"
    );
    assert!(x
        .run_panel(&src, "slow", &json!({}))
        .unwrap_err()
        .contains("longer than"));
}
