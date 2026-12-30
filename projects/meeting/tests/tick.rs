//! One tick of the program against a cpt and a Voice that answer as the real ones do and
//! write down what they were asked. (eval/solo-business-pilot.py runs it on the real cpt.)
#![cfg(unix)]

use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

struct World {
    dir: tempfile::TempDir,
    now: i64,
}

impl World {
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn script(&self, name: &str, body: &str) {
        let path = self.path(name);
        std::fs::write(&path, format!("#!/bin/sh\necho \"{name} $*\" >> '{}'\n{body}", self.path("log").display())).unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
    }

    fn events(&self, events: Value) {
        let text = json!({ "schema": "cpt.calendar-events/1", "generated_at_unix": self.now, "events": events }).to_string();
        std::fs::write(self.path("calendar.json"), text).unwrap();
    }

    /// The cpt: `evidence` is the span it recorded of any event.
    fn cpt(&self, scopes: Value, session: bool, evidence: (i64, i64)) {
        self.cpt_with(scopes, session, evidence, &json!({ "voice": { "command": self.path("voice"), "provider": "local" } }), &json!([]), &Value::Null);
    }

    /// The same, `more` in the settings, `uses` declared, and `resolved` what `cpt ext resolve` says.
    fn cpt_with(&self, scopes: Value, session: bool, evidence: (i64, i64), more: &Value, uses: &Value, resolved: &Value) {
        let folder = self.dir.path().to_str().unwrap();
        let mut settings = json!({ "schema": "cpt.settings/1", "ext": "meeting", "scopes": scopes, "uses": uses, "settings": {
            "folder": folder, "calendar_snapshot": self.path("calendar.json"), "events": ["granted"] } });
        settings["settings"].as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let mut resolution = json!({ "schema": "cpt.ext-resolve/1", "ext": "meeting", "use": "transcribe", "compartment": "company-a" });
        resolution.as_object_mut().unwrap().extend(resolved.as_object().cloned().unwrap_or_default());
        let resolve_exit = i32::from(resolution["state"] != "ready");
        let evidence = json!({ "schema": "cpt.capture-audio/1", "event": "EVENT", "start_unix": evidence.0, "end_unix": evidence.1, "compartment": "company-a", "folder": folder });
        self.script(
            "cpt",
            &format!(
                r#"case "$*" in
caller) echo '{}' ;;
"settings meeting") echo '{settings}' ;;
"which .") echo '{}' ;;
"ext resolve meeting transcribe --compartment company-a") echo '{resolution}'; exit {resolve_exit} ;;
"capture-audio capture refused"*) echo '{{"schema":"cpt.capture-audio/1","status":"no"}}'; exit 1 ;;
"capture-audio capture "*) echo '{{"schema":"cpt.capture-audio/1","status":"recorded"}}' ;;
"capture-audio evidence "*) echo '{evidence}' | sed "s/EVENT/$3/" ;;
"intake put "*) cat "$8" >> "{folder}/put"; echo '{{"schema":"cpt.intake-put/1","compartment":"company-a","source":"transcripts","sha256":"x"}}' ;;
*) echo '{{"schema":"cpt.error/1","kind":"usage","error":"unexpected"}}' >&2; exit 2 ;;
esac"#,
                json!({ "schema": "cpt.caller/1", "session": session }),
                json!({ "schema": "cpt.which/1", "compartment": "company-a", "label_dir": folder }),
            ),
        );
    }

    fn tick(&self, live: bool) -> (Option<i32>, Value, String) {
        let _ = std::fs::remove_file(self.path("log"));
        let mut c = Command::new(env!("CARGO_BIN_EXE_cpt-meeting"));
        for (k, _) in std::env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("CPT_")) {
            c.env_remove(k);
        }
        let out = c.arg(self.path("cpt")).arg("tick").args(live.then_some("--live")).output().unwrap();
        (out.status.code(), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), String::from_utf8(out.stderr).unwrap())
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.path("log")).unwrap_or_default()
    }
}

fn statuses(report: &Value) -> Vec<(&str, &str)> {
    report["items"].as_array().unwrap().iter().map(|i| (i["event"].as_str().unwrap(), i["status"].as_str().unwrap())).collect()
}

// One test: a script written while another test starts a program could not be run (ETXTBSY).
#[test]
fn a_tick_records_transcribes_and_puts_the_transcript_in() {
    let w = World { dir: tempfile::tempdir().unwrap(), now: cpt_client::now_unix() };
    let now = w.now;
    let event = |id: &str, start: i64, end: i64, confirmed: bool| json!({ "id": id, "start_unix": start, "end_unix": end, "confirmed": confirmed });
    std::fs::write(w.path("clean.md"), "transcript").unwrap();
    let voice = |complete: bool| {
        // Voice answers for the start it is given (--window <start> <end> come last).
        w.script(
            "voice",
            &format!(
                r#"echo '{{"schema":"cpt.meeting-transcript-progress/1","event":"'$4'","start_unix":'$7',"status":"added","complete":{complete},"files":{{"ja":{{"clean":"clean.md","clean_sha256":"{}"}}}}}}'"#,
                cpt_client::sha256_hex("transcript")
            ),
        )
    };
    voice(false);
    w.cpt(json!(["company-a"]), false, (now - 10, now + 600));

    // Without --live: what is due, and nothing is asked but what is looked up.
    w.events(json!([
        event("cancelled", now, now + 60, false),
        event("lead", now + 300, now + 900, true),
        event("granted", now + 301, now + 900, true),
        event("later", now + 3600, now + 7200, true),
        event("over", now - 7200, now - 3600, true),
    ]));
    let (code, report, err) = w.tick(false);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(
        (&report["schema"], &report["compartment"], &report["source"]),
        (&json!("cpt.meeting-orchestration-tick/1"), &json!("company-a"), &json!("transcripts"))
    );
    assert_eq!(
        statuses(&report),
        [
            ("over", "ended"),
            ("cancelled", "not-confirmed"),
            ("lead", "capture-due"),
            ("granted", "outside-calendar-window"),
            ("later", "outside-calendar-window")
        ],
        "a rule may start early, a grant names its times"
    );
    assert!(!w.log().contains("capture-audio") && !w.log().contains("voice"), "{}", w.log());

    // An overrun stops where the next confirmed meeting starts.
    w.events(json!([event("first", now - 3600, now - 60, true), event("next", now - 1, now + 600, true)]));
    assert_eq!(statuses(&w.tick(false).1), [("first", "ended"), ("next", "capture-due")]);
    w.events(json!([event("first", now - 3600, now - 60, true), event("next", now - 1, now + 600, false)]));
    assert_eq!(statuses(&w.tick(false).1), [("first", "capture-due"), ("next", "not-confirmed")]);

    // Live: recorded as segments, transcribed as they close, put in only when complete.
    w.events(json!([event("m1", now, now + 600, true)]));
    let (_, report, err) = w.tick(true);
    let item = &report["items"][0];
    assert_eq!(
        (&item["status"], &item["transcript"]["status"], &item["transcript"]["complete"]),
        (&json!("recorded"), &json!("added"), &json!(false)),
        "{item}{err}"
    );
    assert!(item.get("intake").is_none() && w.log().contains(&format!("transcribe-progress m1 local --window {} {}", now - 10, now + 600)), "{}", w.log());
    voice(true);
    let item = w.tick(true).1["items"][0].clone();
    assert_eq!((&item["intake"]["status"], &item["intake"]["name"]), (&json!("published"), &json!(format!("m1-{now}.md"))), "{item}");
    assert_eq!(std::fs::read_to_string(w.path("put")).unwrap(), "transcript");

    // A grant's evidence has its exact times; cpt's no is an answer, not a failure.
    w.events(json!([event("granted", now, now + 600, true), event("refused", now, now + 600, true)]));
    let report = w.tick(true).1;
    assert_eq!(statuses(&report), [("granted", "recorded"), ("refused", "not-authorized")]);
    assert!(report["items"][0]["transcript"]["error"].as_str().unwrap().contains("does not match"), "{report}");
    assert!(w.log().contains(&format!("capture granted --window {now} {}", now + 600)) && w.log().lines().any(|l| l == "cpt capture-audio capture refused"));

    // By whoever the person lets ([cpt.uses.transcribe]): the same transcript is put in.
    let provider = |start: i64| {
        let answer = json!({ "schema": "cpt.meeting-transcribe/1", "compartment": "company-a", "event": "m1", "start_unix": start, "status": "transcribed",
            "complete": true, "files": { "ja": { "clean": "clean.md", "clean_sha256": cpt_client::sha256_hex("transcript") } } });
        w.script("provider", &format!("cat > '{}'\necho '{answer}'", w.path("request").display()));
        json!({ "state": "ready", "need": "optional", "provider": "voice", "contract": "cpt.meeting-transcribe/1",
            "command": [w.path("provider"), "local"], "sha256": cpt_client::sha256_file(&w.path("provider")).unwrap() })
    };
    let used = |more: Value, resolved: &Value| {
        w.cpt_with(json!(["company-a"]), false, (now - 10, now + 600), &more, &json!(["transcribe"]), resolved);
        w.tick(true)
    };
    w.events(json!([event("m1", now, now + 600, true)]));
    std::fs::remove_file(w.path("put")).unwrap();
    let (_, report, err) = used(json!({ "transcript": { "prompt_file": "hint.txt" } }), &provider(now - 10));
    let item = &report["items"][0];
    assert_eq!((&item["transcript"]["status"], &item["intake"]["status"]), (&json!("transcribed"), &json!("published")), "{item}{err}");
    assert_eq!(std::fs::read_to_string(w.path("put")).unwrap(), "transcript");
    let request: Value = serde_json::from_slice(&std::fs::read(w.path("request")).unwrap()).unwrap();
    assert_eq!(
        request,
        json!({ "schema": "cpt.meeting-transcribe/1", "compartment": "company-a", "event": "m1", "start_unix": now - 10, "end_unix": now + 600, "hint": "hint.txt" })
    );
    assert!(w.log().contains("provider local cpt.meeting-transcribe/1"), "{}", w.log());
    let transcript = |t: (Option<i32>, Value, String)| t.1["items"][0]["transcript"].clone();
    assert!(transcript(used(json!({}), &provider(now))).to_string().contains("another meeting or occurrence"));
    // Without one, the meeting is recorded all the same, and what is the matter is said.
    let v = transcript(used(json!({}), &json!({ "state": "absent", "need": "optional" })));
    assert_eq!((&v["status"], &v["complete"]), (&json!("no-provider"), &json!(false)), "{v}");
    let v = transcript(used(json!({}), &json!({ "state": "changed", "need": "optional", "provider": "voice" })));
    assert!(v["status"] == "not-transcribed" && v["error"].as_str().unwrap().contains("changed"), "{v}");
    // A required one that cannot be had stops the tick before anything is recorded; and so do both settings.
    let (code, _, err) = used(json!({}), &json!({ "state": "absent", "need": "required" }));
    assert!(code == Some(2) && err.contains("unavailable") && !w.log().contains("capture-audio"), "{err}");
    let (code, _, err) = used(json!({ "voice": { "command": w.path("voice"), "provider": "local" } }), &provider(now - 10));
    assert!(code == Some(2) && err.contains("remove [voice]") && !w.log().contains("capture-audio"), "{err}");

    // Not for a compartment the settings were not accepted for, and not inside a session.
    w.cpt(json!(["company-b"]), false, (now, now + 600));
    let (code, _, err) = w.tick(true);
    assert!(code == Some(2) && err.contains("scopes"), "{err}");
    w.cpt(json!(["*"]), true, (now, now + 600));
    let (code, _, err) = w.tick(true);
    assert!(code == Some(1) && err.contains("people_only") && !w.log().contains("capture"), "{err}");
}

#[test]
fn the_old_program_says_what_to_run_instead() {
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin/cpt-meeting.py");
    let Ok(out) = Command::new("python3").arg(old).args(["/x/cpt", "tick", "--live"]).output() else { return };
    let error: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!((out.status.code(), &error["schema"]), (Some(2), &json!("cpt.error/1")));
    assert!(error["error"].as_str().unwrap().contains("cpt-meeting <absolute cpt> tick"));
}
