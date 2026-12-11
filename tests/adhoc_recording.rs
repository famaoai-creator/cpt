//! An ad hoc recording: a meeting no calendar scheduled and no grant names, started now
//! (`cpt capture-audio start`) under the person's ad hoc grant (`adhoc_minutes` in an
//! accepted media.toml), by the person or a live `record` rule with `adhoc_minutes`; each
//! segment is `cpt capture-audio capture`, the end `done`. FFmpeg is a stand-in script.
//! Runs where the stand-in (a shell script) runs: macOS and Linux, each under its approved
//! capture profile; `src/capture.rs` tests the rest on every system.
#![cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "support/media.rs"]
mod media;
use media::*;

const ADHOC: &str = "adhoc_minutes = 60\n";
const ADHOC_RULE: &str = "[[rule]]\ndecision = \"record\"\ncompartment = \"company-a\"\nadhoc_minutes = 30\ndaily = 2\nmode = \"live\"\n";

#[test]
fn the_person_starts_an_ad_hoc_recording_without_an_event() {
    let t = T::with(ADHOC);
    let (ok, v, err) = t.cpt(&["capture-audio", "start", "standup", "--minutes", "15"], true);
    assert!(ok, "{err}");
    assert_eq!((v["status"].as_str(), v["adhoc"].as_bool(), v["rule"].is_null()), (Some("started"), Some(true), true), "{v}");
    assert_eq!(v["until"].as_i64().unwrap() - v["from"].as_i64().unwrap(), 15 * 60);
    let start = t.log().into_iter().find(|l| l["event"] == "capture-record-start").unwrap();
    assert_eq!((start["adhoc"].as_bool(), start["event_id"].as_str(), start["minutes"].as_u64()), (Some(true), Some("standup"), Some(15)));
    assert!(start["by"].as_str().unwrap().starts_with("person:") && start["registration_sha256"].is_string(), "{start}");
    // The tick sees it, running.
    let (ok, v, err) = t.cpt(&["capture-audio", "recordings"], false);
    assert!(ok, "{err}");
    assert_eq!((v["items"][0]["event"].as_str(), v["items"][0]["running"].as_bool()), (Some("standup"), Some(true)), "{v}");
    // Its evidence is the span its start row says.
    let (ok, v, err) = t.cpt(&["capture-audio", "evidence", "standup"], false);
    assert!(ok, "{err}");
    assert_eq!(v["end_unix"].as_i64().unwrap() - v["start_unix"].as_i64().unwrap(), 15 * 60, "{v}");
    // Done: its evidence is final, it no longer runs, and the person ending it trips nothing.
    let (ok, v, err) = t.cpt(&["capture-audio", "done", "standup"], true);
    assert!(ok, "{err}");
    assert_eq!((v["status"].as_str(), v["early"].as_bool()), (Some("done"), Some(false)), "{v}");
    let (_, v, _) = t.cpt(&["capture-audio", "recordings"], false);
    assert_eq!((v["items"][0]["running"].as_bool(), v["items"][0]["stopped"].as_bool()), (Some(false), Some(true)), "{v}");
    let (_, v, _) = t.cpt(&["capture-audio", "evidence", "standup"], false);
    assert!(v["finished_unix"].is_i64() && v["ended"] == true, "{v}");
    let (ok, _, err) = t.capture("standup");
    assert!(!ok && err.contains("stopped"), "{err}");
}

#[test]
fn without_the_persons_ad_hoc_grant_nothing_starts() {
    let t = T::new(true);
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "standup"], true);
    assert!(!ok && err.contains("adhoc_minutes"), "{err}");
    let t = T::with(ADHOC);
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "standup", "--minutes", "61"], true);
    assert!(!ok && err.contains("--minutes is 1 to 60"), "{err}");
    assert_eq!(t.rows("capture-record-start"), 0);
}

#[test]
fn a_program_starts_one_only_by_a_live_ad_hoc_rule_within_its_minutes_and_daily_cap() {
    let t = T::with(ADHOC);
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "a1"], false);
    assert!(!ok && err.contains("no rule delegates it"), "{err}");
    // A calendar record rule starts no ad hoc recording.
    t.policy(RULE);
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "a1", "--minutes", "10"], false);
    assert!(!ok && err.contains("no rule delegates it"), "{err}");
    // In the shadow, it is only recorded.
    t.policy(&ADHOC_RULE.replace("mode = \"live\"\n", ""));
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "a1", "--minutes", "10"], false);
    assert!(!ok && err.contains("shadow"), "{err}");
    t.policy(ADHOC_RULE);
    // Longer than the rule says (the person's grant allows 60): not the rule's.
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "a1"], false);
    assert!(!ok && err.contains("no rule delegates it"), "{err}");
    let (ok, v, err) = t.cpt(&["capture-audio", "start", "a1", "--minutes", "30"], false);
    assert!(ok, "{err}");
    assert!(v["by"].as_str().unwrap().starts_with("policy:") && v["rule"].as_str() == Some(t.rule().as_str()), "{v}");
    assert!(t.log().iter().any(|l| l["event"] == "decided" && l["decision"] == "record" && l["what"] == "adhoc"));
    // A hold stops the rule's next segment.
    let (ok, _, err) = t.cpt(&["hold", "decision:record", "--reason", "quiet"], false);
    assert!(ok, "{err}");
    let (ok, _, err) = t.capture("a1");
    assert!(!ok && err.contains("held"), "{err}");
    // Daily: two recordings a day.
    let (ok, _, err) = t.cpt(&["capture-audio", "done", "a1"], false);
    assert!(ok, "{err}");
    let (ok, _, err) = t.cpt(&["unhold", "decision:record"], true);
    assert!(ok, "{err}");
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "a2", "--minutes", "5"], false);
    assert!(ok, "{err}");
    let (ok, _, err) = t.cpt(&["capture-audio", "done", "a2"], false);
    assert!(ok, "{err}");
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "a3", "--minutes", "5"], false);
    assert!(!ok && err.contains("daily"), "{err}");
}

#[test]
fn one_recording_at_a_time_and_an_event_id_is_one_meeting() {
    let t = T::with(&format!("{ADHOC}rule_record = true\n"));
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "first"], true);
    assert!(ok, "{err}");
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "second"], true);
    assert!(!ok && err.contains("first is being recorded"), "{err}");
    // Nor does a calendar meeting start over it.
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("the ad hoc recording first runs"), "{err}");
    let (ok, _, err) = t.cpt(&["capture-audio", "done", "first"], true);
    assert!(ok, "{err}");
    // Ended, its id is not started again; a calendar meeting's id is captured, not started.
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "first"], true);
    assert!(!ok && err.contains("recorded already"), "{err}");
    let (ok, _, err) = t.cpt(&["capture-audio", "start", &m], true);
    assert!(!ok && err.contains("on the agenda"), "{err}");
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "second"], true);
    assert!(ok, "{err}");
    // An id that is not one: refused before anything.
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "bad id"], true);
    assert!(!ok && err.contains("event id"), "{err}");
}

#[test]
fn a_session_never_starts_one() {
    let t = T::with(ADHOC);
    t.policy(ADHOC_RULE);
    let out = t.command(&["capture-audio", "start", "s1", "--minutes", "5"], false).env("CPT_SESSION", "company-a").output().unwrap();
    assert!(!out.status.success());
    assert_eq!(t.rows("capture-record-start"), 0);
}

/// The segments of an ad hoc recording, as the tick asks for them.
#[test]
fn each_segment_of_an_ad_hoc_recording_is_captured_like_the_others() {
    let t = T::with(ADHOC);
    t.policy(ADHOC_RULE);
    let (ok, _, err) = t.cpt(&["capture-audio", "start", "a1", "--minutes", "5"], false);
    assert!(ok, "{err}");
    let (ok, v, err) = t.capture("a1");
    assert!(ok, "{err}");
    assert_eq!(v["status"], "recorded", "{v}");
    let seg = t.log().into_iter().find(|l| l["event"] == "capture-audio-start").unwrap();
    assert_eq!(seg["rule"].as_str(), Some(t.rule().as_str()), "{seg}");
    assert_eq!(t.wavs(), 1);
    // The person's grant withdrawn: no next segment.
    let media = std::fs::read_to_string(t.config.join("ext/media.toml")).unwrap();
    t.w(&t.config.join("ext/media.toml"), &media.replace(ADHOC, ""));
    let (ok, _, err) = t.capture("a1");
    assert!(!ok, "{err}");
}
