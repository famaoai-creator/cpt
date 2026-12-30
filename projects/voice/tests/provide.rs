//! `cpt-voice provide`, started as another extension's program starts it, against a cpt that
//! answers as the real one does.
#![cfg(unix)]

use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const TRANSCRIBE: &str = "cpt.meeting-transcribe/1";
const EXPIRE: &str = "cpt.meeting-transcripts-expire/1";

struct World {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    cpt: PathBuf,
}

impl World {
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let (folder, cpt) = (base.join("recordings"), base.join("cpt"));
        std::fs::create_dir(&folder).unwrap();
        let settings = json!({ "schema": "cpt.settings/1", "ext": "voice", "settings": { "folder": folder,
            "providers": { "local": { "adapter": "command", "language": "ja" } }, "meeting_transcript": { "utc_offset_minutes": 540 } } });
        let evidence = json!({ "schema": "cpt.capture-audio/1", "event": "m1", "start_unix": 100, "end_unix": 200, "ended": true,
            "compartment": "company-a", "folder": folder, "artifacts": [] });
        let body = format!(
            "#!/bin/sh\ncase \"$*\" in\n\"settings voice\") echo '{settings}' ;;\n\"capture-audio evidence m1\") echo '{evidence}' ;;\n\"which .\") echo '{}' ;;\n\"def list \"*) echo '{}' ;;\n*) echo '{}' >&2; exit 2 ;;\nesac\n",
            json!({ "schema": "cpt.which/1", "compartment": "company-a" }),
            json!({ "schema": "cpt.def-list/1", "items": [] }),
            json!({ "schema": "cpt.error/1", "kind": "not_found", "error": "no such recording" }),
        );
        std::fs::write(&cpt, body).unwrap();
        std::fs::set_permissions(&cpt, PermissionsExt::from_mode(0o755)).unwrap();
        World { _dir: dir, folder, cpt }
    }

    /// The answer, or the `cpt.error/1`.
    fn provide(&self, contract: &str, request: &Value) -> Result<Value, Value> {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cpt-voice"));
        c.arg("--settings").arg(&self.cpt).args(["provide", "local", contract]);
        let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        // A contract it does not know is refused before the request is read.
        let _ = child.stdin.take().unwrap().write_all(request.to_string().as_bytes());
        let out = child.wait_with_output().unwrap();
        if out.status.success() {
            Ok(serde_json::from_slice(&out.stdout).unwrap())
        } else {
            assert!(out.stdout.is_empty());
            Err(serde_json::from_slice(&out.stderr).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr))))
        }
    }
}

// One test: a script written while another test starts a program could not be run (ETXTBSY).
#[test]
fn voice_answers_what_was_asked_of_the_compartments_own_recording() {
    let w = World::new();
    let ask = json!({ "schema": TRANSCRIBE, "compartment": "company-a", "event": "m1", "start_unix": 100, "end_unix": 200 });
    let with = |key: &str, value: Value| {
        let mut v = ask.clone();
        v[key] = value;
        v
    };
    let v = w.provide(TRANSCRIBE, &ask).unwrap();
    assert_eq!((&v["schema"], &v["compartment"], &v["event"], &v["start_unix"]), (&json!(TRANSCRIBE), &json!("company-a"), &json!("m1"), &json!(100)));
    assert_eq!((&v["status"], &v["complete"]), (&json!("up-to-date"), &json!(true)), "{v}");
    let clean = v["files"]["ja"]["clean"].as_str().unwrap();
    assert_eq!(v["files"]["ja"]["clean_sha256"], cpt_client::sha256_hex(std::fs::read(w.folder.join(clean)).unwrap()));

    for (bad, said) in [
        (with("compartment", json!("company-b")), "another compartment"),
        (with("start_unix", json!(101)), "occurrence"),
        (with("event", json!("m2")), "no such recording"),
        (with("event", json!("--help")), "not the id"),
        (with("folder", json!("/x")), "unknown field"),
        (with("schema", json!(EXPIRE)), "not a cpt.meeting-transcribe/1"),
        (with("hint", json!("../x.txt")), "filename"),
        (json!({}), "missing field"),
        (with("event", json!("m".repeat(70_000))), ""),
    ] {
        let e = w.provide(TRANSCRIBE, &bad).unwrap_err();
        assert!(e["schema"] == "cpt.error/1" && e["error"].as_str().unwrap().contains(said), "{said}: {e}");
    }
    assert_eq!(w.provide(TRANSCRIBE, &with("event", json!("m2"))).unwrap_err()["kind"], "not_found", "cpt's kind is kept");
    assert!(w.provide("cpt.voice-utterance/1", &ask).unwrap_err()["error"].as_str().unwrap().contains("does not provide"));

    // What is older than the days goes, in the compartment's own folder only.
    let old = w.folder.join("m0-1-transcript.ja.md");
    let file = std::fs::File::create(&old).unwrap();
    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400)).unwrap();
    let expire = |c: &str, days: u64| w.provide(EXPIRE, &json!({ "schema": EXPIRE, "compartment": c, "keep_days": days }));
    assert!(expire("company-b", 2).is_err() && expire("company-a", 0).is_err() && old.exists());
    let v = expire("company-a", 2).unwrap();
    assert_eq!((&v["schema"], &v["compartment"], &v["removed"]), (&json!(EXPIRE), &json!("company-a"), &json!(["m0-1-transcript.ja.md"])));
    assert!(!old.exists() && w.folder.join(clean).exists());
}
