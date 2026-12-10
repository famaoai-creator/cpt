//! A `record` rule starts recording a meeting its compartment's calendar put on the agenda:
//! only in its start window, under the person's standing grant (`rule_record` in an accepted
//! media.toml), within its daily cap, and stopped by the shadow, holds, Cedar
//! forbids, its breaker, and the person. FFmpeg is a stand-in script (no microphone opens).
#![cfg(target_os = "macos")]
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The stand-in FFmpeg: lists two inputs, and gives silence of the planned length (or fails
/// while a `fail` file is next to it, or records on without giving anything while a `slow`
/// file is).
const FFMPEG: &str = r#"#!/bin/sh
case "$*" in *list_devices*)
  printf '[av] AVFoundation audio devices:\n[av] [0] Mic [uid:mic]\n[av] [1] Loop [uid:loop]\n' >&2; exit 1;;
esac
[ -e "$(dirname "$0")/fail" ] && exit 1
[ -e "$(dirname "$0")/slow" ] && exec sleep 60
n=0; prev=""; per=4
for a in "$@"; do [ "$prev" = "-t" ] && n=$a; [ "$a" = "-ac" ] && per=2; prev=$a; done
head -c $((n * 16000 * per)) /dev/zero
"#;

struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
    ffmpeg: PathBuf,
}

const RULE: &str = "[[rule]]\ndecision = \"record\"\ncompartment = \"company-a\"\nsource = \"company-a/cal\"\ndaily = 2\nlead_minutes = 5\ngrace_minutes = 5\nmode = \"live\"\n";

impl T {
    fn new(rule_record: bool) -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = T { root: base.join("work"), state: base.join("state"), config: base.join("config"), ffmpeg: base.join("bin/ffmpeg"), _tmp: tmp };
        t.w(&t.root.join(cpt::ROOT_FILE), "");
        for c in ["company-a", "company-b"] {
            t.w(
                &t.root.join(c).join(".label.toml"),
                &format!("compartment = \"{c}\"\nallow = []\n[intake.cal]\nkind = \"drop\"\n[intake.cal.agenda]\nzone = \"+00:00\"\n"),
            );
        }
        fs::create_dir_all(t.root.join("company-a/work/meetings")).unwrap();
        t.w(&t.ffmpeg, FFMPEG);
        Command::new("chmod").arg("+x").arg(&t.ffmpeg).status().unwrap();
        t.w(
            &t.config.join("ext/media.toml"),
            &format!(
                "folder = \"{}\"\nffmpeg = \"{}\"\noutput = \"work/meetings\"\nsegment_seconds = 60\n{}grants = []\nmicrophone = {{ uid = \"mic\" }}\nloopback = {{ uid = \"loop\" }}\n\n[cpt]\nscopes = [\"company-a\"]\n",
                t.root.join("company-a").display(),
                t.ffmpeg.display(),
                if rule_record { "rule_record = true\n" } else { "" }
            ),
        );
        fs::create_dir_all(&t.state).unwrap();
        t
    }
    fn w(&self, p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn policy(&self, text: &str) {
        self.w(&self.config.join("autonomy.toml"), &format!("owner = \"P\"\n{text}\n[breaker]\nfailures = 2\n"));
    }
    /// A meeting the calendar of `c` scheduled `start`..`end` seconds from now, accepted by the
    /// person onto the agenda. Its event id.
    fn meeting(&self, c: &str, uid: &str, start: i64, end: i64) -> String {
        self.meeting_by(c, uid, start, end, "person:t")
    }
    /// The same, accepted onto the agenda by `by`.
    fn meeting_by(&self, c: &str, uid: &str, start: i64, end: i64, by: &str) -> String {
        let now = cpt::clock::now_unix();
        let ics_time = |t: i64| cpt::clock::rfc3339(now + t).replace(['-', ':'], "");
        let ics = format!(
            "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:{uid}\nSUMMARY:Weekly\nDTSTART:{}\nDTEND:{}\nEND:VEVENT\nEND:VCALENDAR\n",
            ics_time(start),
            ics_time(end)
        );
        let id = cpt::CompartmentId::new(c).unwrap();
        let map = cpt::agenda_in::Map { zone: Some("+00:00".into()), ..Default::default() };
        let dir = self.root.join(c);
        cpt::agenda_in::propose(&self.root, &self.state, &id, &dir, "cal", uid, Some(ics.as_bytes()), "x.ics", &map, now).unwrap();
        for p in cpt::agenda_in::waiting(&self.state, std::slice::from_ref(&id)).unwrap() {
            cpt::agenda_in::accept(&self.root, &self.state, &p.id, &cpt::agenda::Spec::default(), by).unwrap();
        }
        cpt::intake::sid(uid)
    }
    fn cpt(&self, args: &[&str], person: bool) -> (bool, Value, String) {
        let out = self.command(args, person).output().unwrap();
        (out.status.success(), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&out.stderr).into_owned())
    }
    fn command(&self, args: &[&str], person: bool) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_cpt"));
        cmd.args(args)
            .current_dir(self.root.join("company-a"))
            .env_remove("CPT_SESSION")
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if person {
            // The person's console: a grant for this test process (no terminal in tests).
            let now = cpt::clock::now_unix();
            let g = serde_json::json!({ "id": "g-0a1b", "sha256": cpt::audit::sha256_hex(b"s3cret"), "pid": std::process::id(),
                "pid_started": cpt::life::process_started(std::process::id()), "root": self.root, "by": "person:t", "created": now, "expires": now + 600 });
            self.w(&self.state.join("console-grants/g-0a1b.json"), &g.to_string());
            cmd.env("CPT_CONSOLE_GRANT", "g-0a1b.s3cret");
        }
        cmd
    }
    fn capture(&self, event: &str) -> (bool, Value, String) {
        self.cpt(&["capture-audio", "capture", event], false)
    }
    fn log(&self) -> Vec<Value> {
        cpt::audit::read(&self.root, None, None).unwrap()
    }
    fn rows(&self, event: &str) -> usize {
        self.log().iter().filter(|l| l["event"] == event).count()
    }
    fn wavs(&self) -> usize {
        fs::read_dir(self.root.join("company-a/work/meetings")).unwrap().count()
    }
    #[cfg(target_os = "macos")]
    fn rule(&self) -> String {
        cpt::autonomy::load(&self.config).unwrap().rules[0].id.clone()
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_record_rule_starts_a_calendar_meeting_in_its_window_announced_like_the_persons() {
    let t = T::new(true);
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    let (ok, v, err) = t.capture(&m);
    assert!(ok, "{err}");
    assert_eq!(v["status"], "recorded", "{v}");
    let log = t.log();
    let start = log.iter().find(|l| l["event"] == "capture-record-start").expect("the start is in the log");
    assert_eq!((start["rule"].as_str(), start["event_id"].as_str()), (Some(t.rule().as_str()), Some(m.as_str())));
    assert!(start["policy_sha256"].is_string() && start["registration_sha256"].is_string() && start["entry"].is_string());
    let seg = log.iter().find(|l| l["event"] == "capture-audio-start").unwrap();
    assert!(seg["by"].as_str().unwrap().starts_with("policy:r-"), "{seg}");
    assert!(log.iter().any(|l| l["event"] == "decided" && l["decision"] == "record"));
    // The next segment goes on without a new decision: daily counts meetings.
    let (ok, _, err) = t.capture(&m);
    assert!(ok, "{err}");
    let live = cpt::autonomy::ledger(&t.state).unwrap().iter().filter(|d| d.decision == "record").count();
    assert_eq!((live, t.rows("capture-record-start")), (1, 1));
}

#[test]
fn a_rule_does_not_start_it_outside_the_start_window_or_once_it_is_over() {
    let t = T::new(true);
    t.policy(RULE);
    for (uid, start, end) in [("early@a", 600, 3600), ("late@a", -600, 3600), ("over@a", -120, -30)] {
        let m = t.meeting("company-a", uid, start, end);
        let (ok, _, err) = t.capture(&m);
        assert!(!ok && (err.contains("outside the start window") || err.contains("over")), "{uid}: {err}");
    }
    assert_eq!((t.wavs(), t.rows("capture-audio-start")), (0, 0));
}

#[test]
fn no_record_rule_or_a_rule_of_another_compartment_starts_nothing() {
    let t = T::new(true);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("no rule delegates it"), "{err}");
    t.policy(&RULE.replace("company-a", "company-b"));
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("no rule delegates it"), "{err}");
    assert_eq!(t.wavs(), 0);
}

#[test]
fn without_the_persons_standing_grant_no_rule_starts_it() {
    let t = T::new(false);
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("rule_record"), "{err}");
    assert!(cpt::autonomy::ledger(&t.state).unwrap().is_empty(), "nothing was decided");
}

#[test]
fn a_meeting_not_from_the_calendar_or_moved_by_hand_is_not_a_rules_to_start() {
    let t = T::new(true);
    t.policy(RULE);
    // An entry that names a calendar event but came from no calendar proposal.
    let now = cpt::clock::now_unix();
    let spec = cpt::agenda::Spec {
        kind: Some("event".into()),
        title: Some("ad hoc".into()),
        at: Some(cpt::clock::rfc3339(now)),
        end: Some(cpt::clock::rfc3339(now + 600)),
        refs: Some(vec!["intake:cal/adhoc-0000".into()]),
        note: None,
    };
    cpt::agenda::add(&t.root, "company-a", &spec, "program").unwrap();
    let (ok, _, err) = t.capture("adhoc-0000");
    assert!(!ok && err.contains("was not accepted from its calendar"), "{err}");
    // A calendar meeting moved by hand on the agenda.
    let m = t.meeting("company-a", "weekly@a", 3600, 7200);
    let entry =
        cpt::agenda::list(&t.root, None, &cpt::agenda::Window::default()).unwrap().into_iter().find(|i| i.refs.iter().any(|r| r.ends_with(&m))).unwrap();
    let moved = cpt::agenda::Spec { at: Some(cpt::clock::rfc3339(now)), end: Some(cpt::clock::rfc3339(now + 600)), ..Default::default() };
    cpt::agenda::change(&t.root, &entry.id, &moved, "program").unwrap();
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("does not keep the time its calendar proposed"), "{err}");
}

#[test]
fn the_daily_cap_counts_the_meetings_a_rule_starts() {
    let t = T::new(true);
    t.policy(&RULE.replace("daily = 2", "daily = 1"));
    let first = t.meeting("company-a", "one@a", -1, 1800);
    let second = t.meeting("company-a", "two@a", -1, 1800);
    let _ = t.capture(&first);
    let (ok, _, err) = t.capture(&second);
    assert!(!ok && err.contains("daily"), "{err}");
}

#[test]
fn a_shadow_record_rule_records_what_it_would_start_and_starts_nothing() {
    let t = T::new(true);
    t.policy(&RULE.replace("mode = \"live\"\n", ""));
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("shadow"), "{err}");
    let l = cpt::autonomy::ledger(&t.state).unwrap();
    assert_eq!((l.len(), l[0].decision.as_str(), l[0].mode), (1, "record", cpt::autonomy::Mode::Shadow));
    assert_eq!((t.wavs(), t.rows("capture-audio-start"), t.rows("capture-record-start")), (0, 0, 0));
}

#[test]
fn a_hold_or_a_cedar_forbid_stops_a_rule_from_starting_it() {
    let t = T::new(true);
    // The operator's files, as the person accepted them (before cpt first runs).
    t.w(
        &t.config.join("controls/no-rec.cedar"),
        "@id(\"no-recording-a\")\nforbid (principal, action == Cpt::Action::\"record\", resource == Cpt::Compartment::\"company-a\");\n",
    );
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    cpt::autonomy::hold(&t.root, &t.state, "all", "away", "person:t").unwrap();
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("held"), "{err}");
    cpt::autonomy::unhold(&t.root, &t.state, "all", "person:t").unwrap();
    t.policy(&format!("packs = [\"no-rec\"]\n{RULE}"));
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("no-recording-a"), "{err}");
    assert_eq!(t.rows("capture-audio-start"), 0);
}

#[cfg(target_os = "macos")]
#[test]
fn the_person_stopping_a_rules_recording_early_trips_its_breaker() {
    let t = T::new(true);
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    assert!(t.capture(&m).0);
    let (ok, v, err) = t.cpt(&["capture-audio", "stop", &m], true);
    assert!(ok, "{err}");
    assert_eq!((v["rule"].as_str(), v["early"].as_bool()), (Some(t.rule().as_str()), Some(true)));
    // The stopped meeting is not recorded again, and the rule is held until the person lifts it.
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("stopped"), "{err}");
    let other = t.meeting("company-a", "other@a", -1, 1800);
    let (ok, _, err) = t.capture(&other);
    assert!(!ok && err.contains("held") && err.contains("breaker"), "{err}");
}

#[cfg(target_os = "macos")]
#[test]
fn the_person_saying_a_rules_meeting_is_done_does_not_trip_its_breaker() {
    let t = T::new(true);
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    assert!(t.capture(&m).0);
    // The meeting ended before its scheduled end: that is not the rule's mistake.
    let (ok, v, err) = t.cpt(&["capture-audio", "done", &m], true);
    assert!(ok, "{err}");
    assert_eq!((v["status"].as_str(), v["rule"].as_str(), v["early"].as_bool()), (Some("done"), Some(t.rule().as_str()), Some(true)));
    assert!(cpt::autonomy::holds(&t.state).unwrap().is_empty(), "the rule is not held");
    let (ok, ev, err) = t.cpt(&["capture-audio", "evidence", &m], false);
    assert!(ok && ev["ended"] == true && ev["finished_unix"].is_i64(), "{err}{ev}");
    let other = t.meeting("company-a", "other@a", -1, 1800);
    let (ok, _, err) = t.capture(&other);
    assert!(ok, "the rule goes on starting meetings: {err}");
}

#[cfg(target_os = "macos")]
#[test]
fn failures_in_a_row_of_what_a_rule_started_hold_the_rule() {
    let t = T::new(true);
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    t.w(&t.ffmpeg.with_file_name("fail"), "");
    assert!(!t.capture(&m).0);
    assert!(!t.capture(&m).0);
    let holds = cpt::autonomy::holds(&t.state).unwrap();
    assert_eq!(holds[0].scope, format!("rule:{}", t.rule()));
    fs::remove_file(t.ffmpeg.with_file_name("fail")).unwrap();
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("held"), "{err}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_rules_recording_stops_at_the_scheduled_end_and_its_overrun() {
    let t = T::new(true);
    t.policy(RULE);
    // Ends in 20 s, no overrun: the segment is cut there, not at its 60 s.
    let m = t.meeting("company-a", "short@a", -1, 20);
    let (ok, v, err) = t.capture(&m);
    assert!(ok, "{err}");
    assert!(v["frames"].as_u64().unwrap() <= 20 * 16000, "{v}");
    let (_, end) = scheduled(&t, &m);
    assert_eq!(started_span(&t, &m).unwrap().1, end);
    // With a minute's overrun: past the scheduled end, and stopped a minute after it.
    let t = T::new(true);
    t.policy(&RULE.replace(
        "mode = ",
        "overrun_minutes = 1
mode = ",
    ));
    let m = t.meeting("company-a", "short@a", -1, 20);
    let (ok, v, err) = t.capture(&m);
    assert!(ok, "{err}");
    assert!(v["frames"].as_u64().unwrap() > 40 * 16000, "{v}");
    let (_, end) = scheduled(&t, &m);
    assert_eq!(started_span(&t, &m).unwrap().1, end + 60);
}

#[cfg(target_os = "macos")]
#[test]
fn a_hold_on_record_decisions_stops_a_rules_segment_while_it_records() {
    let t = T::new(true);
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    t.w(&t.ffmpeg.with_file_name("slow"), "");
    let mut child = t.command(&["capture-audio", "capture", &m], false).spawn().unwrap();
    let waited = std::time::Instant::now();
    while t.rows("capture-audio-start") == 0 {
        assert!(waited.elapsed() < std::time::Duration::from_secs(20), "the segment did not start");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // It records: nothing stops it on its own.
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(child.try_wait().unwrap().is_none(), "the segment goes on while nothing holds the rule");
    cpt::autonomy::hold(&t.root, &t.state, "decision:record", "not today", "person:t").unwrap();
    let held = std::time::Instant::now();
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && err.contains("held (decision:record)"), "{err}");
    assert!(held.elapsed() < std::time::Duration::from_secs(10), "stopped within the segment, not at its end");
    assert_eq!(t.wavs(), 0, "a revoked segment keeps nothing");
}

#[cfg(target_os = "macos")]
#[test]
fn a_record_rule_starts_a_meeting_a_rule_accepted_only_when_it_says_rule_accepted() {
    let t = T::new(true);
    t.policy(&format!("{RULE}[[rule]]\ndecision = \"agenda\"\ncompartment = \"company-a\"\nmode = \"live\"\n"));
    let agenda_rule = cpt::autonomy::load(&t.config).unwrap().rules.iter().find(|e| e.rule.decision == "agenda").unwrap().id.clone();
    let by = format!("policy:{agenda_rule} (owner P)");
    let m = t.meeting_by("company-a", "weekly@a", -1, 1800, &by);
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("rule_accepted = true"), "{err}");
    assert_eq!((t.wavs(), t.rows("capture-record-start")), (0, 0));
    assert!(cpt::autonomy::ledger(&t.state).unwrap().iter().all(|d| d.decision != "record"), "nothing was decided");
    // The person writes that the record rule follows the agenda rule's accepts too.
    t.policy(&format!(
        "{}[[rule]]\ndecision = \"agenda\"\ncompartment = \"company-a\"\nmode = \"live\"\n",
        RULE.replace("mode = ", "rule_accepted = true\nmode = ")
    ));
    let (ok, v, err) = t.capture(&m);
    assert!(ok, "{err}");
    assert_eq!(v["status"], "recorded", "{v}");
}

#[cfg(target_os = "macos")]
#[test]
fn the_evidence_of_a_rules_recording_follows_its_audited_start_under_the_standing_grant() {
    let t = T::new(true);
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    assert!(t.capture(&m).0);
    let (ok, v, err) = t.cpt(&["capture-audio", "evidence", &m], false);
    assert!(ok, "{err}");
    let start = t.log().into_iter().find(|l| l["event"] == "capture-record-start").unwrap();
    assert_eq!((&v["start_unix"], &v["end_unix"]), (&start["from"], &start["until"]), "{v}");
    assert_eq!(v["artifacts"][0]["status"], "verified", "{v}");
    // The person withdraws the standing grant: the evidence is no longer given.
    let file = t.config.join("ext/media.toml");
    t.w(&file, &fs::read_to_string(&file).unwrap().replace("rule_record = true\n", ""));
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:t").unwrap();
    let (ok, _, err) = t.cpt(&["capture-audio", "evidence", &m], false);
    assert!(!ok && err.contains("no recording grant"), "{err}");
}

#[test]
fn a_calendar_meeting_nobody_started_has_no_evidence_without_a_grant() {
    let t = T::new(true);
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    let (ok, _, err) = t.cpt(&["capture-audio", "evidence", &m], false);
    assert!(!ok && err.contains("no recording of it was started"), "{err}");
}

/// The scheduled start and end of a calendar meeting, as cpt reads its agenda.
#[cfg(target_os = "macos")]
fn scheduled(t: &T, event: &str) -> (i64, i64) {
    let c = cpt::agenda_in::calendared(&t.root, &t.state, &cpt::CompartmentId::new("company-a").unwrap(), event).unwrap();
    (c.start_unix, c.end_unix)
}

/// The span `capture-record-start` gave `event`: (from, until).
#[cfg(target_os = "macos")]
fn started_span(t: &T, event: &str) -> Option<(i64, i64)> {
    t.log().iter().find(|l| l["event"] == "capture-record-start" && l["event_id"] == event).map(|l| (l["from"].as_i64().unwrap(), l["until"].as_i64().unwrap()))
}

#[cfg(target_os = "macos")]
#[test]
fn back_to_back_meetings_are_two_recordings_the_overrun_stopping_at_the_next_start() {
    let t = T::new(true);
    t.policy(&RULE.replace("mode = ", "overrun_minutes = 30\nmode = "));
    let first = t.meeting("company-a", "first@a", -1, 30);
    let second = t.meeting("company-a", "second@a", 120, 1800);
    let (next_start, _) = scheduled(&t, &second);
    assert!(t.capture(&first).0);
    let (_, until) = started_span(&t, &first).unwrap();
    assert_eq!(until, next_start, "the 30-minute overrun stops where the next meeting is scheduled");
    let (ok, v, err) = t.cpt(&["capture-audio", "evidence", &first], false);
    assert!(ok && v["end_unix"].as_i64() == Some(next_start), "{err}{v}");
    // In the second's lead, while the first's recording runs: refused before any decision.
    let (ok, _, err) = t.capture(&second);
    assert!(!ok && err.contains("the event before it"), "{err}");
    let decided = cpt::autonomy::ledger(&t.state).unwrap().iter().filter(|d| d.decision == "record").count();
    assert_eq!((decided, t.rows("capture-record-start"), started_span(&t, &second)), (1, 1, None));
}

#[cfg(target_os = "macos")]
#[test]
fn a_rules_lead_does_not_reach_back_into_the_meeting_before() {
    let t = T::new(true);
    t.policy(RULE);
    let before = t.meeting("company-a", "before@a", -600, -10);
    let next = t.meeting("company-a", "next@a", 120, 1800);
    let (_, before_end) = scheduled(&t, &before);
    let (ok, _, err) = t.capture(&next);
    assert!(ok, "{err}");
    let (from, _) = started_span(&t, &next).unwrap();
    assert_eq!(from, before_end, "the 5-minute lead starts where the meeting before was scheduled to end");
}

#[cfg(target_os = "macos")]
#[test]
fn without_margins_a_conversation_between_two_meetings_is_in_neither_recording() {
    let t = T::new(true);
    t.policy(&RULE.replace("lead_minutes = 5\ngrace_minutes = 5\n", ""));
    let first = t.meeting("company-a", "first@a", -1, 30);
    // A conversation nobody scheduled, from just before the first ends until just before the
    // second (someone noted it on the agenda by hand).
    let now = cpt::clock::now_unix();
    let chat = cpt::agenda::Spec {
        kind: Some("event".into()),
        title: Some("hallway".into()),
        at: Some(cpt::clock::rfc3339(now + 29)),
        end: Some(cpt::clock::rfc3339(now + 119)),
        refs: Some(vec!["hallway".into()]),
        note: None,
    };
    cpt::agenda::add(&t.root, "company-a", &chat, "program").unwrap();
    let second = t.meeting("company-a", "second@a", 120, 1800);
    assert!(t.capture(&first).0);
    assert_eq!(started_span(&t, &first), Some(scheduled(&t, &first)), "the first is recorded for its scheduled time only");
    // The second is not started early either: the conversation is noted before it.
    let (ok, _, err) = t.capture(&second);
    assert!(!ok && err.contains("the event before it"), "{err}");
    let (ok, _, err) = t.capture("hallway");
    assert!(!ok && err.contains("no open entry"), "{err}");
    assert_eq!(t.rows("capture-record-start"), 1);
}

#[test]
fn the_calendar_time_governs_not_the_time_the_person_remembered() {
    let t = T::new(true);
    t.policy(RULE);
    // The person remembered the review as now; the calendar has it in 30 minutes.
    let m = t.meeting("company-a", "review@a", 1800, 5400);
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("outside the start window"), "{err}");
    assert_eq!((t.wavs(), t.rows("capture-record-start")), (0, 0));
    assert!(cpt::autonomy::ledger(&t.state).unwrap().is_empty(), "nothing was decided");
}

#[cfg(target_os = "macos")]
#[test]
fn the_person_capturing_a_meeting_a_rule_started_goes_on_with_its_recording() {
    let t = T::new(true);
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    assert!(t.capture(&m).0);
    let span = started_span(&t, &m).expect("the rule's start");
    let (ok, _, err) = t.cpt(&["capture-audio", "capture", &m], true);
    assert!(ok, "{err}");
    // The rule's span (its lead) stands: no second start, no second decision.
    assert_eq!((started_span(&t, &m), t.rows("capture-record-start")), (Some(span), 1));
    assert_eq!(cpt::autonomy::ledger(&t.state).unwrap().iter().filter(|d| d.decision == "record").count(), 1);
}

#[cfg(target_os = "macos")]
#[test]
fn the_person_stopping_a_rules_recording_is_told_the_rule_is_held() {
    let t = T::new(true);
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    assert!(t.capture(&m).0);
    let (ok, v, err) = t.cpt(&["capture-audio", "stop", &m], true);
    assert!(ok, "{err}");
    assert_eq!(v["held"], format!("rule:{}", t.rule()), "{v}");
    assert!(err.contains("cpt unhold rule:"), "{err}");
}

#[test]
fn a_meeting_no_recording_can_span_spends_no_decision() {
    let t = T::new(true);
    t.policy(RULE);
    let m = t.meeting("company-a", "long@a", -1, 12 * 3600);
    let (ok, _, err) = t.capture(&m);
    assert!(!ok && err.contains("does not record"), "{err}");
    assert!(cpt::autonomy::ledger(&t.state).unwrap().iter().all(|d| d.decision != "record"));
}

#[test]
fn a_rule_does_not_bring_back_or_move_a_calendar_meeting_the_person_cancelled() {
    let t = T::new(true);
    t.policy("[[rule]]\ndecision = \"agenda\"\ncompartment = \"company-a\"\nmode = \"live\"\n");
    let m = t.meeting("company-a", "weekly@a", 3600, 7200);
    let entry =
        cpt::agenda::list(&t.root, None, &cpt::agenda::Window::default()).unwrap().into_iter().find(|i| i.refs.iter().any(|r| r.ends_with(&m))).unwrap();
    cpt::agenda::mark(&t.root, &entry.id, "cancelled", Some("not this week"), "person:t").unwrap();
    let (ok, _, err) = t.cpt(&["agenda", "reopen", &entry.id], false);
    assert!(!ok && err.contains("its calendar made"), "{err}");
    let (ok, _, err) = t.cpt(&["agenda", "change", &entry.id, "--title", "x"], false);
    assert!(!ok && err.contains("its calendar made"), "{err}");
    // Nor does it make an entry look calendared.
    let (ok, _, err) = t.cpt(
        &["agenda", "add", "--compartment", "company-a", "--kind", "event", "--title", "x", "--at", "2026-12-08T10:00+09:00", "--ref", "intake:cal/x-0000"],
        false,
    );
    assert!(!ok && err.contains("calendar reference"), "{err}");
}

#[test]
fn expire_removes_only_what_cpt_recorded_longer_ago_than_keep_days() {
    let t = T::new(true);
    // The person's grant keeps recordings 7 days (written before cpt first runs: accepted).
    let reg = t.config.join("ext/media.toml");
    let text = fs::read_to_string(&reg).unwrap().replacen("grants = []\n", "grants = []\nkeep_days = 7\n", 1);
    t.w(&reg, &text);
    let now = cpt::clock::now_unix();
    let dir = t.root.join("company-a/work/meetings");
    let recorded = |name: &str, slot: i64| {
        let path = dir.join(name);
        t.w(&path, "pcm");
        cpt::audit::append(
            &t.root,
            &serde_json::json!({"tool":"cpt capture-audio","access":"write","event":"capture-audio-recorded","event_id":"m","compartment":"company-a",
            "slot":slot,"path":path,"sha256":"x"}),
        )
        .unwrap();
        path
    };
    let old = recorded("m-1-old.wav", now - 8 * 86_400);
    let young = recorded("m-2-young.wav", now - 86_400);
    // A file cpt did not record, of the same age, stays.
    let other = dir.join("notes.txt");
    t.w(&other, "mine");
    let (ok, v, err) = t.cpt(&["capture-audio", "expire"], true);
    assert!(ok, "{err}");
    assert_eq!(v["removed"].as_array().unwrap().len(), 1, "{v}");
    assert!(!old.exists() && young.exists() && other.exists());
    assert_eq!(t.rows("capture-artifact-expired"), 1);
    // Again: nothing more to remove.
    let (ok, v, _) = t.cpt(&["capture-audio", "expire"], true);
    assert!(ok && v["removed"].as_array().unwrap().is_empty(), "{v}");
}

#[test]
fn stop_and_done_run_while_the_operators_files_wait_for_accept() {
    let t = T::new(true);
    t.policy(RULE);
    let m = t.meeting("company-a", "weekly@a", -1, 1800);
    // The first run takes what the person accepted; then a file changes.
    let _ = t.cpt(&["capture-audio", "evidence", &m], false);
    t.w(&t.config.join("ext/other.toml"), "x = 1\n");
    let (ok, _, err) = t.capture(&m);
    assert!(!ok, "a program does not record while files wait: {err}");
    // Stopping only narrows: a program may.
    let (ok, v, err) = t.cpt(&["capture-audio", "stop", &m], false);
    assert!(ok, "{err}");
    assert_eq!(v["status"], "stopped", "{v}");
}
