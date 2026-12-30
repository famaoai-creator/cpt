//! Extension panels: a program, pinned by its SHA-256, writes cpt.panel/1.
#![cfg(unix)]

use cpt_console::extension::{sha256_file, Extensions};
use cpt_console::model::View;
use cpt_console::source::Source;
use serde_json::json;
use std::path::Path;

/// Writes an executable script, the way cpt writes a program it runs next
/// (`cpt_client::pinned::write_program`): no child another test forks keeps it busy.
fn program(dir: &Path, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(name);
    cpt_client::pinned::write_program(&p, &mut format!("#!/bin/sh\n{body}\n").as_bytes()).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.to_string_lossy().into_owned()
}

fn ext(panels: serde_json::Value) -> Extensions {
    Extensions::from_settings(&json!({ "schema": "cpt.settings/1", "surface": false, "settings": { "panel": panels } }))
}

#[test]
fn a_pinned_program_draws_a_panel() {
    let d = tempfile::tempdir().unwrap();
    let src = Source { exe: "/nonexistent/cpt".into(), root: d.path().to_path_buf(), compartments: vec![], person: None, person_until: None, refresh: None };
    // It reads the request and answers with what it was asked for.
    let crm = program(
        d.path(),
        "crm",
        r#"read req
case "$req" in *'"compartment":"company-a"'*) who=a ;; *) who=all ;; esac
printf '{"schema":"cpt.panel/1","title":"","view":{"type":"table","columns":[{"key":"n","label":"N"}],"rows":[{"key":"1","compartment":"company-a","cells":{"n":"%s"}},{"key":"2","compartment":"company-b","cells":{"n":"b"}}]}}' "$who""#,
    );
    let x = ext(json!([{ "name": "crm", "title": "CRM", "command": [crm], "sha256": sha256_file(Path::new(&crm)).unwrap() }]));
    assert!(x.problems.is_empty(), "{:?}", x.problems);
    let p = x.run_panel(&src, "crm", &json!({ "compartment": "company-a" })).unwrap();
    assert_eq!(p.title, "CRM", "the declared title when the program gives none");
    let View::Table { rows, .. } = &p.view else { panic!("{p:?}") };
    assert_eq!(rows[0].cells["n"], "a", "the request reached the program");
    let only = p.clone().only("company-a");
    let View::Table { rows, .. } = &only.view else { panic!() };
    assert_eq!(rows.len(), 1, "rows of another compartment are not shown when one is chosen");

    // Changed after it was pinned: it does not run.
    std::fs::write(&crm, "#!/bin/sh\necho '{}'\n").unwrap();
    let e = x.run_panel(&src, "crm", &json!({})).unwrap_err();
    assert!(e.contains("not the program that was pinned"), "{e}");
}

#[test]
fn what_a_program_writes_is_checked() {
    let d = tempfile::tempdir().unwrap();
    let src = Source { exe: "/nonexistent/cpt".into(), root: d.path().to_path_buf(), compartments: vec![], person: None, person_until: None, refresh: None };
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
        { "name": "relative", "command": ["crm"], "sha256": "0000000000000000000000000000000000000000000000000000000000000000" },
    ]));
    assert_eq!(x.panels.len(), 3);
    assert!(x.problems.iter().any(|p| p.contains("relative")), "{:?}", x.problems);
    assert!(x.run_panel(&src, "bad", &json!({})).unwrap_err().contains("tone"));
    let e = x.run_panel(&src, "shell", &json!({})).unwrap_err();
    assert!(e.contains("does not hold") && e.contains("shell"), "no kind of action but the console's: {e}");
    assert!(x.run_panel(&src, "slow", &json!({})).unwrap_err().contains("longer than"));
}

#[test]
fn a_static_panel_loads_through_the_pinned_file_extension() {
    let dir = tempfile::tempdir().unwrap();
    let src = Source { exe: "/nonexistent/cpt".into(), root: dir.path().into(), compartments: vec![], person: None, person_until: None, refresh: None };
    let file = dir.path().join("panel.json");
    std::fs::write(&file, r#"{"schema":"cpt.panel/1","title":"Documents","view":{"type":"list","items":[{"title":"Extract"}]}}"#).unwrap();
    let x = ext(json!([{
        "name": "project-documents",
        "file": file,
        // As Windows' Get-FileHash prints it: the same pin.
        "sha256": sha256_file(&file).unwrap().to_uppercase(),
    }]));
    assert!(x.problems.is_empty(), "{:?}", x.problems);
    let panel = x.run_panel(&src, "project-documents", &json!({})).unwrap();
    assert!(matches!(panel.view, View::List { items, .. } if !items.is_empty()));

    std::fs::write(&file, "{}").unwrap();
    assert!(x.run_panel(&src, "project-documents", &json!({})).unwrap_err().contains("changed since it was pinned"));
}

#[test]
fn a_relative_static_panel_is_resolved_beside_the_registration() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("ext");
    std::fs::create_dir_all(base.join("console/panels")).unwrap();
    let file = base.join("console/panels/documents.json");
    std::fs::write(&file, r#"{"schema":"cpt.panel/1","title":"Documents","view":{"type":"list","items":[{"title":"Extract"}]}}"#).unwrap();
    let x = Extensions::from_settings_at(
        &json!({ "settings": { "panel": [{
            "name": "project-documents",
            "file": "console/panels/documents.json",
            "sha256": sha256_file(&file).unwrap(),
        }] } }),
        Some(&base),
    );
    assert!(x.problems.is_empty(), "{:?}", x.problems);
    assert_eq!(x.panels[0].file.as_deref(), Some(file.as_path()));

    let bad = Extensions::from_settings_at(
        &json!({ "settings": { "panel": [{
            "name": "escape",
            "file": "../outside.json",
            "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
        }] } }),
        Some(&base),
    );
    assert!(bad.panels.is_empty());
    assert!(bad.problems.iter().any(|p| p.contains("inside")), "{:?}", bad.problems);

    let no_base = Extensions::from_settings(&json!({ "settings": { "panel": [{
            "name": "relative",
            "file": "console/panels/documents.json",
            "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
        }] } }));
    assert!(no_base.panels.is_empty());
    assert!(no_base.problems.iter().any(|p| p.contains("registration file's location")));

    let wrong_shape = Extensions::from_settings_at(
        &json!({ "settings": { "panel": [
            { "name": "neither", "sha256": "0000000000000000000000000000000000000000000000000000000000000000" },
            { "name": "both", "file": "x.json", "command": ["/bin/x"], "sha256": "0000000000000000000000000000000000000000000000000000000000000000" },
        ] } }),
        Some(&base),
    );
    assert!(wrong_shape.panels.is_empty());
    assert!(wrong_shape.problems.iter().any(|p| p.contains("file or command")));
    assert!(wrong_shape.problems.iter().any(|p| p.contains("alternatives")));
}

#[test]
fn a_static_panel_pin_is_of_the_whole_file_and_the_size_limit_still_holds() {
    let dir = tempfile::tempdir().unwrap();
    let src = Source { exe: "/nonexistent/cpt".into(), root: dir.path().into(), compartments: vec![], person: None, person_until: None, refresh: None };
    let file = dir.path().join("too-large.json");
    std::fs::write(&file, vec![b'0'; (1 << 20) + 1]).unwrap();
    let x = ext(json!([{
        "name": "large",
        "file": file,
        "sha256": sha256_file(dir.path().join("too-large.json").as_path()).unwrap(),
    }]));
    let e = x.run_panel(&src, "large", &json!({})).unwrap_err();
    assert!(e.contains("exceeds 1 MiB"), "{e}");
}

#[test]
fn a_malformed_pin_is_a_settings_problem_before_anything_runs() {
    let x = ext(json!([{ "name": "bad-pin", "command": ["/bin/x"], "sha256": "00" }]));
    assert!(x.panels.is_empty());
    assert!(x.problems.iter().any(|p| p.contains("bad-pin") && p.contains("64 hexadecimal digits")), "{:?}", x.problems);
    // Uppercase is the same pin, kept lowercase.
    let pin = cpt_client::sha256_hex(b"x");
    let x = ext(json!([{ "name": "upper-pin", "command": ["/bin/x"], "sha256": pin.to_uppercase() }]));
    assert!(x.problems.is_empty(), "{:?}", x.problems);
    assert_eq!(x.panels.iter().map(|p| p.sha256.as_str()).collect::<Vec<_>>(), [pin.as_str()]);
}

#[test]
fn a_program_panel_over_one_mib_is_refused_before_it_is_read_as_a_panel() {
    let dir = tempfile::tempdir().unwrap();
    let src = Source { exe: "/nonexistent/cpt".into(), root: dir.path().into(), compartments: vec![], person: None, person_until: None, refresh: None };
    let large = program(dir.path(), "large-output", "yes x | head -c 1048577");
    let pin = sha256_file(Path::new(&large)).unwrap();
    let x = ext(json!([{
        "name": "large-output",
        "command": [large],
        "sha256": pin,
    }]));
    let e = x.run_panel(&src, "large-output", &json!({})).unwrap_err();
    assert!(e.contains("exceeds 1 MiB"), "{e}");
}

#[test]
fn a_program_panel_s_own_action_runs_only_as_the_panel_offers_it_now() {
    use cpt_console::model::Action;
    let d = tempfile::tempdir().unwrap();
    let src = Source { exe: "/nonexistent/cpt".into(), root: d.path().to_path_buf(), compartments: vec![], person: None, person_until: None, refresh: None };
    let log = d.path().join("asked.log");
    // It offers "say" (one required text field) and writes down every request it reads.
    let desk = program(
        d.path(),
        "desk",
        &format!(
            r#"read -r req
printf '%s\n' "$req" >> '{}'
case "$req" in *'"action"'*) hint=said ;; *) hint=open ;; esac
printf '{{"schema":"cpt.panel/1","title":"Desk","hint":"%s","view":{{"type":"text","text":"x"}},"actions":[{{"kind":"program","label":"Say","panel":"desk","name":"say:d","fields":[{{"name":"text","label":"Text","kind":"textarea","required":true}}]}}]}}' "$hint""#,
            log.display()
        ),
    );
    let x = ext(json!([{ "name": "desk", "command": [desk], "sha256": sha256_file(Path::new(&desk)).unwrap() }]));
    assert!(x.problems.is_empty(), "{:?}", x.problems);
    let say =
        |name: &str| Action::Program { label: "Say".into(), panel: "desk".into(), name: name.into(), fields: vec![], confirm: None, tone: None, brief: None };
    let act = |a: &Action, input: serde_json::Value| cpt_console::actions::act(&src, &x, None, a, &input, "en");
    // What the page sends is not trusted: the panel's offer now decides the name and the fields.
    let e = act(&say("close:d:t1"), json!({})).unwrap_err();
    assert!(e.contains("does not offer"), "{e}");
    let e = act(&say("say:d"), json!({ "text": "hi", "argv": "rm" })).unwrap_err();
    assert!(e.contains("argv"), "{e}");
    let e = act(&say("say:d"), json!({})).unwrap_err();
    assert!(e.contains("needed"), "a required field: {e}");
    let r = act(&say("say:d"), json!({ "text": "hello\nthere" })).unwrap();
    assert_eq!(r["message"], "said");
    let asked = std::fs::read_to_string(&log).unwrap();
    let last: serde_json::Value = serde_json::from_str(asked.lines().last().unwrap()).unwrap();
    assert_eq!(last["action"], json!({ "name": "say:d", "input": { "text": "hello\nthere" } }));
}

#[test]
fn push_to_talk_runs_only_the_pinned_voice_program_and_takes_only_its_answer() {
    let d = tempfile::tempdir().unwrap();
    let src = Source { exe: "/nonexistent/cpt".into(), root: d.path().to_path_buf(), compartments: vec![], person: None, person_until: None, refresh: None };
    // It reads the WAV on its standard input and says how many bytes it heard.
    let ok = program(d.path(), "voice", r#"n=$(wc -c | tr -d ' '); printf '{"schema":"cpt.voice-utterance/1","text":"heard %s","duration_ms":1}' "$n""#);
    let with = |command: &str, sha256: &str| {
        Extensions::from_settings(&json!({ "schema": "cpt.settings/1", "settings": { "voice": { "command": [command], "sha256": sha256 } } }))
    };
    let x = with(&ok, &sha256_file(Path::new(&ok)).unwrap());
    assert_eq!(x.transcribe(&src, b"RIFF1234", None).unwrap()["text"], "heard 8");
    // Another program than the pinned one does not run.
    assert!(with(&ok, &"0".repeat(64)).transcribe(&src, b"x", None).unwrap_err().contains("not the program that was pinned"));
    // An answer that is not an utterance is refused.
    let other = program(d.path(), "other", r#"cat >/dev/null; printf '{"schema":"cpt.panel/1"}'"#);
    assert!(with(&other, &sha256_file(Path::new(&other)).unwrap()).transcribe(&src, b"x", None).unwrap_err().contains("cpt.voice-utterance/1"));
    // By whoever the person lets: for a compartment of the tree, and not together with [voice].
    let used = |settings: serde_json::Value| Extensions::from_settings(&json!({ "schema": "cpt.settings/1", "settings": settings, "uses": ["dictate"] }));
    let x = used(json!({}));
    assert!(x.dictate && x.problems.is_empty());
    assert!(x.transcribe(&src, b"x", None).unwrap_err().contains("choose a compartment"));
    assert!(x.transcribe(&src, b"x", Some("company-z")).unwrap_err().contains("no compartment"));
    let x = used(json!({ "voice": { "command": [ok], "sha256": sha256_file(Path::new(&ok)).unwrap() } }));
    assert!(!x.dictate && x.voice.is_none() && x.problems[0].contains("remove [voice]"), "{:?}", x.problems);
    // A relative program is a settings problem, not a program run.
    let x = with("voice", &"0".repeat(64));
    assert!(x.voice.is_none() && x.problems.iter().any(|p| p.contains("voice")));
}

#[test]
fn a_forms_check_is_the_projects_and_runs_only_as_pinned() {
    let d = tempfile::tempdir().unwrap();
    let src = Source { exe: "/nonexistent/cpt".into(), root: d.path().to_path_buf(), compartments: vec![], person: None, person_until: None, refresh: None };
    let form = d.path().join("form.json");
    std::fs::write(&form, r#"{"file":"ext/voice.toml","title":"Voice","schema":{"type":"object","properties":{"folder":{"type":"string"}}}}"#).unwrap();
    let form_pin = sha256_file(&form).unwrap();
    // It refuses a relative folder, and says which key.
    let check = program(
        d.path(),
        "check",
        r#"req=$(cat); case "$req" in *'"folder":"/'*) printf '{"schema":"cpt.settings-check/1","ok":true,"problems":[]}' ;; *) printf '{"schema":"cpt.settings-check/1","ok":false,"problems":[{"key":"folder","message":"an absolute path"}]}' ;; esac"#,
    );
    let with = |pin: &str| {
        Extensions::from_settings(&json!({ "schema": "cpt.settings/1", "settings": { "form": [
            { "name": "project-voice", "file": form.to_string_lossy(), "sha256": form_pin, "check": [check], "check_sha256": pin } ] } }))
    };
    let x = with(&sha256_file(Path::new(&check)).unwrap());
    assert_eq!(x.forms().len(), 1);
    assert!(x.check_form(&src, "project-voice", "ext/voice.toml", &json!({ "folder": "/rec" }), "folder = \"/rec\"\n").unwrap().is_empty());
    assert_eq!(x.check_form(&src, "project-voice", "ext/voice.toml", &json!({ "folder": "rec" }), "folder = \"rec\"\n").unwrap(), ["folder: an absolute path"]);
    // Another program than the pinned one is not asked: nothing is saved.
    assert!(with(&"0".repeat(64)).check_form(&src, "project-voice", "ext/voice.toml", &json!({}), "").unwrap_err().contains("not the program that was pinned"));
    // A check without its pin is a settings problem.
    let half = Extensions::from_settings(&json!({ "schema": "cpt.settings/1", "settings": { "form": [
        { "name": "project-voice", "file": form.to_string_lossy(), "sha256": form_pin, "check": [check] } ] } }));
    assert!(half.forms.is_empty() && half.problems.iter().any(|p| p.contains("check_sha256")));
}
