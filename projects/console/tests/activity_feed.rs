//! The activity panel's feed lane, end to end with a stand-in cpt: the audit log's tail
//! is read with `cpt audit show` (JSON lines), the noise is dropped, and what the agents
//! do comes out in the person's words — newest first.
#![cfg(unix)]

use cpt_console::panels;
use cpt_console::source::Source;
use serde_json::Value;
use std::path::Path;

/// A stand-in cpt: a shell script answering the panel's commands with canned output.
fn fake_cpt(dir: &Path) -> std::path::PathBuf {
    let script = r#"#!/bin/sh
case "$1" in
  audit)
    if [ "$5" = "--compartment" ] && [ "$6" = "company-b" ]; then exit 1; fi
    # audit show -n <n>: JSON lines, oldest first. Line 2 is noise the feed must drop,
    # line 3 the newest event.
    printf '%s\n' '{"schema":"cpt.audit-show/1","line":1,"event":{"tool":"cpt run","event":"start","llm":"claude","compartment":"company-b","run":"run-1-1","time":"2026-12-24T07:59:00Z"}}'
    printf '%s\n' '{"schema":"cpt.audit-show/1","line":2,"event":{"tool":"cpt store","event":"stored","compartment":"company-b","time":"2026-12-24T07:59:30Z"}}'
    printf '%s\n' '{"schema":"cpt.audit-show/1","line":3,"event":{"tool":"Edit","path":"/t/tree/company-b/src/intake.rs","compartment":"company-b","time":"2026-12-24T08:00:00Z"}}'
    printf '%s\n' '{"schema":"cpt.audit-show/1","line":4,"event":{"tool":"Write","path":"/t/tree/other/secret-plans.md","compartment":"company-b","allowed":false,"time":"2026-12-24T08:00:30Z"}}'
    ;;
  hold) echo '{"schema":"cpt.holds/1","items":[]}' ;;
  sessions) echo '{"schema":"cpt.sessions/1","items":[]}' ;;
  context) echo '{"schema":"cpt.context/1","items":[]}' ;;
  work) echo '{"schema":"cpt.work-list/2","items":[]}' ;;
  loop) echo '{"schema":"cpt.loops/1","items":[]}' ;;
esac
"#;
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("cpt");
    cpt_client::pinned::write_program(&p, &mut script.as_bytes()).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn activity_panel(src: &Source, locale: &str) -> Value {
    let ask = panels::Ask { kind: "activity".into(), locale: locale.into(), ..Default::default() };
    serde_json::to_value(panels::build(src, &ask)).unwrap()
}

#[test]
fn the_feed_lane_shows_what_the_agents_do_newest_first() {
    let d = tempfile::tempdir().unwrap();
    let exe = fake_cpt(d.path());
    let src = Source { exe, root: d.path().to_path_buf(), compartments: vec![], person: None, person_until: None, refresh: None };
    let v = activity_panel(&src, "en");
    let lanes = v["view"]["lanes"].as_array().unwrap_or_else(|| panic!("no lanes: {v}"));
    let feed = lanes.iter().find(|l| l["key"] == "feed").unwrap_or_else(|| panic!("no feed lane: {v}"));
    let titles: Vec<&str> = feed["items"].as_array().unwrap().iter().filter_map(|i| i["title"].as_str()).collect();
    assert_eq!(
        titles,
        vec!["refused Write other/secret-plans.md", "wrote src/intake.rs", "session started (claude)"],
        "newest first, noise dropped: {titles:?}"
    );
    // A refusal is a bad-marked row.
    assert_eq!(feed["items"][0]["tone"], "bad");
    // Japanese reads as Japanese.
    let v = activity_panel(&src, "ja");
    let feed = v["view"]["lanes"].as_array().unwrap().iter().find(|l| l["key"] == "feed").unwrap().clone();
    let titles: Vec<&str> = feed["items"].as_array().unwrap().iter().filter_map(|i| i["title"].as_str()).collect();
    assert_eq!(titles[1], "書いた src/intake.rs", "{titles:?}");
}

#[test]
fn scoped_feed_failure_preserves_the_other_lanes() {
    let d = tempfile::tempdir().unwrap();
    let src = Source { exe: fake_cpt(d.path()), root: d.path().to_owned(), compartments: vec![], person: None, person_until: None, refresh: None };
    let ask = panels::Ask { kind: "activity".into(), locale: "en".into(), compartment: Some("company-b".into()), ..Default::default() };
    let v = serde_json::to_value(panels::build(&src, &ask)).unwrap();
    assert!(v.to_string().contains("Audit log unavailable"), "{v}");
    assert!(v["view"]["lanes"].as_array().unwrap().len() > 1);
}
