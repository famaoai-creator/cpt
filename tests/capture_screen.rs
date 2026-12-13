//! Screenshots of a meeting's window (`cpt capture-audio screen`): a window of an app the
//! person's grant names (`[screen] apps` in media.toml), taken whether it is in front
//! or not, through the `app-window` seam; on its own cadence (`interval_seconds`, 10–600 s),
//! dropping a picture near-identical to the last one kept; of a meeting a `record` rule
//! started only when the person's grant says `rule_screenshots = true`. The window backend is
//! a stand-in script (no screen in tests): it holds a list of windows, the first in front.
#![cfg(any(target_os = "macos", target_os = "linux"))]
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[path = "support/ffmpeg.rs"]
mod ffmpeg;
#[path = "support/tree.rs"]
mod tree;

/// The stand-in app-window backend: `<app> <title> <out>`. Picks the first window of `windows`
/// (`app<TAB>title` lines; the first is the one in front) of that app whose title holds
/// `title`, copies `frame.png` to `<out>`, and says which window it took.
const WINDOW: &str = r#"#!/bin/sh
dir=$(dirname "$0")
printf '%s\n' "$1" >> "$dir/calls"
line=$(awk -F '\t' -v app="$1" -v t="$2" '$1 == app && index($2, t) > 0 { print; exit }' "$dir/windows")
[ -n "$line" ] || { echo "no window of $1" >&2; exit 3; }
cp "$dir/frame.png" "$3"
printf '%s\t42\n' "$line"
"#;

/// The stand-in FFmpeg of tests/rule_recording.rs: two inputs, silence of the planned length.
const FFMPEG: &str = r#"head -c $((n * 16000 * per)) /dev/zero
"#;

const TEAMS: &str = "com.microsoft.teams2";
const RULE: &str = "[[rule]]\ndecision = \"record\"\ncompartment = \"company-a\"\nsource = \"company-a/cal\"\ndaily = 2\nlead_minutes = 5\ngrace_minutes = 5\nmode = \"live\"\n";

struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
    bin: PathBuf,
}

/// A picture: a left-to-right ramp, rising or falling (two different slides).
fn png(rising: bool) -> Vec<u8> {
    let img = image::GrayImage::from_fn(64, 48, |x, _| image::Luma([if rising { (x * 4) as u8 } else { 255 - (x * 4) as u8 }]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

impl T {
    /// `grant`: a per-event grant for `e1` (now..+1h); `screen`: the `[screen]` table.
    fn new(grant: bool, screen: &str) -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = T { root: base.join("work"), state: base.join("state"), config: base.join("config"), bin: base.join("bin"), _tmp: tmp };
        t.w(&t.root.join(cpt::ROOT_FILE), "");
        t.w(
            &t.root.join("company-a/.label.toml"),
            "compartment = \"company-a\"\nallow = []\n[intake.cal]\nkind = \"drop\"\n[intake.cal.agenda]\nzone = \"+00:00\"\n",
        );
        fs::create_dir_all(t.root.join("company-a/work/meetings")).unwrap();
        for (name, text) in [("window", WINDOW.to_owned()), ("ffmpeg", ffmpeg::script(FFMPEG))] {
            t.w(&t.bin.join(name), &text);
            Command::new("chmod").arg("+x").arg(t.bin.join(name)).status().unwrap();
        }
        // In front: a browser; behind it, the meeting.
        t.w(&t.bin.join("windows"), &format!("com.apple.Safari\tQuarterly plan - Docs\n{TEAMS}\tWeekly sync | Microsoft Teams\n"));
        fs::write(t.bin.join("frame.png"), png(true)).unwrap();
        t.w(
            &t.config.join("devices.toml"),
            &format!(
                "[backend.stub-window]\ndevice = \"app-window\"\nos = [\"darwin\", \"linux\"]\ncommand = [\"{}\", \"{{app}}\", \"{{title}}\", \"{{out}}\"]\n",
                t.bin.join("window").display()
            ),
        );
        let now = cpt::clock::now_unix();
        let start = now - now % 10;
        let grants = if grant { format!("[[grants]]\nevent = \"e1\"\nstart_unix = {start}\nend_unix = {}\n", start + 3600) } else { String::new() };
        t.w(
            &t.config.join("ext/media.toml"),
            &format!(
                "folder = \"{}\"\nffmpeg = \"{}\"\noutput = \"work/meetings\"\nsegment_seconds = 60\nrule_record = true\nmicrophone = {{ uid = \"mic\" }}\nloopback = {{ uid = \"loop\" }}\n{}\n{grants}\n[cpt]\nscopes = [\"company-a\"]\n",
                t.root.join("company-a").display(),
                t.bin.join("ffmpeg").display(),
                if grant { "" } else { "grants = []" },
            )
            .replace("[cpt]", &format!("{screen}\n[cpt]")),
        );
        fs::create_dir_all(&t.state).unwrap();
        t
    }
    fn w(&self, p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn cpt(&self, args: &[&str]) -> (bool, Value, String) {
        let out = tree::cpt()
            .args(args)
            .current_dir(self.root.join("company-a"))
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        (out.status.success(), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&out.stderr).into_owned())
    }
    fn screen(&self, event: &str, extra: &[&str]) -> (bool, Value, String) {
        let mut args = vec!["capture-audio", "screen", event];
        args.extend(extra);
        self.cpt(&args)
    }
    fn calls(&self) -> String {
        fs::read_to_string(self.bin.join("calls")).unwrap_or_default()
    }
    fn pictures(&self) -> usize {
        fs::read_dir(self.root.join("company-a/work/meetings"))
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with("-screen.png"))
            .count()
    }
    fn log(&self) -> Vec<Value> {
        cpt::audit::read(&self.root, None, None).unwrap()
    }
    /// A meeting the calendar scheduled now, accepted onto the agenda: its event id.
    fn meeting(&self, uid: &str) -> String {
        let now = cpt::clock::now_unix();
        let ics_time = |t: i64| cpt::clock::rfc3339(now + t).replace(['-', ':'], "");
        let ics = format!(
            "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:{uid}\nSUMMARY:Weekly\nDTSTART:{}\nDTEND:{}\nEND:VEVENT\nEND:VCALENDAR\n",
            ics_time(-1),
            ics_time(1800)
        );
        let id = cpt::CompartmentId::new("company-a").unwrap();
        let map = cpt::agenda_in::Map { zone: Some("+00:00".into()), ..Default::default() };
        cpt::agenda_in::propose(&self.root, &self.state, &id, &self.root.join("company-a"), "cal", uid, Some(ics.as_bytes()), "x.ics", &map, now).unwrap();
        for p in cpt::agenda_in::waiting(&self.state, std::slice::from_ref(&id)).unwrap() {
            cpt::agenda_in::accept(&self.root, &self.state, &p.id, &cpt::agenda::Spec::default(), "person:t").unwrap();
        }
        self.w(&self.config.join("autonomy.toml"), &format!("owner = \"P\"\n{RULE}\n[breaker]\nfailures = 2\n"));
        cpt::intake::sid(uid)
    }
}

/// Sleep into the next 10-second slot (grants start on a multiple of 10).
fn next_slot() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(10_000 - (now.as_millis() % 10_000) as u64 + 300));
}

#[test]
fn the_meetings_window_is_taken_by_its_app_though_another_is_in_front() {
    let t = T::new(true, &format!("[screen]\napps = [\"{TEAMS}\"]\ninterval_seconds = 10\n"));
    let (ok, v, err) = t.screen("e1", &[]);
    assert!(ok, "{err}");
    assert_eq!(v["status"], "recorded", "{v}");
    assert_eq!(t.calls().trim(), TEAMS, "the backend was asked for the granted app's window");
    assert_eq!(t.pictures(), 1);
    // A title that only the browser in front has: not this app's window, nothing kept.
    next_slot();
    let (ok, _, err) = t.screen("e1", &["--title", "Quarterly plan"]);
    assert!(!ok && err.contains("no window of"), "{err}");
    assert_eq!(t.pictures(), 1);
}

#[test]
fn an_app_the_grant_does_not_name_is_refused_before_anything_is_taken() {
    let t = T::new(true, &format!("[screen]\napps = [\"{TEAMS}\"]\n"));
    let (ok, _, err) = t.screen("e1", &["--app", "com.apple.Safari"]);
    assert!(!ok && err.contains("not among the apps"), "{err}");
    assert_eq!((t.calls().as_str(), t.pictures()), ("", 0));
    // No [screen] at all: no screenshots.
    let t = T::new(true, "");
    let (ok, _, err) = t.screen("e1", &[]);
    assert!(!ok && err.contains("[screen] apps"), "{err}");
    assert_eq!((t.calls().as_str(), t.pictures()), ("", 0));
}

#[test]
fn the_screenshot_cadence_and_the_dedupe_distance_stay_in_their_bounds() {
    for (screen, why) in [
        ("interval_seconds = 9", "interval_seconds must be 10–600"),
        ("interval_seconds = 601", "interval_seconds must be 10–600"),
        ("dedupe_distance = 17", "dedupe_distance must be 0–16"),
    ] {
        let t = T::new(true, &format!("[screen]\napps = [\"{TEAMS}\"]\n{screen}\n"));
        let (ok, _, err) = t.screen("e1", &[]);
        assert!(!ok && err.contains(why), "{screen}: {err}");
        assert_eq!(t.calls(), "");
    }
    // Its own cadence, not the audio segment's (60 s): a second call in the slot takes nothing.
    let t = T::new(true, &format!("[screen]\napps = [\"{TEAMS}\"]\ninterval_seconds = 600\n"));
    assert!(t.screen("e1", &[]).0);
    let (ok, v, err) = t.screen("e1", &[]);
    assert!(ok, "{err}");
    assert_eq!((v["status"].as_str(), t.calls().lines().count()), (Some("already-taken"), 1), "{v}");
}

#[test]
fn a_frame_like_the_last_kept_one_is_dropped_a_changed_one_kept_and_the_audit_has_hashes_only() {
    let t = T::new(true, &format!("[screen]\napps = [\"{TEAMS}\"]\ninterval_seconds = 10\n"));
    assert_eq!(t.screen("e1", &[]).1["status"], "recorded");
    next_slot();
    let (ok, v, err) = t.screen("e1", &[]);
    assert!(ok, "{err}");
    assert_eq!((v["status"].as_str(), v["distance"].as_u64()), (Some("unchanged"), Some(0)), "{v}");
    fs::write(t.bin.join("frame.png"), png(false)).unwrap();
    next_slot();
    assert_eq!(t.screen("e1", &[]).1["status"], "recorded");
    assert_eq!(t.pictures(), 2);

    // The evidence lists the kept pictures with their times, and counts the dropped one.
    let (ok, ev, err) = t.cpt(&["capture-audio", "evidence", "e1"]);
    assert!(ok, "{err}");
    assert_eq!((ev["screens"]["kept"].as_u64(), ev["screens"]["skipped"].as_u64()), (Some(2), Some(1)), "{ev}");
    let shots: Vec<&Value> = ev["artifacts"].as_array().unwrap().iter().filter(|a| a["kind"] == "screen").collect();
    assert!(shots.iter().all(|a| a["status"] == "verified" && a["captured_unix"].is_i64() && a["file"].as_str().unwrap().ends_with("-screen.png")), "{ev}");

    // The audit log: hashes and fingerprints, never the picture or the window's title.
    let rows: Vec<Value> = t.log().into_iter().filter(|r| r["event"].as_str().is_some_and(|e| e.starts_with("capture-screen"))).collect();
    assert_eq!(rows.iter().filter(|r| r["event"] == "capture-screen-skipped").count(), 1);
    for r in rows.iter().filter(|r| r["event"] != "capture-screen-start") {
        assert!(r["sha256"].as_str().is_some_and(|h| h.len() == 64) && r["fingerprint"].as_str().is_some_and(|f| f.len() == 16), "{r}");
    }
    let text = serde_json::to_string(&rows).unwrap();
    assert!(!text.contains("Weekly sync") && !text.contains("iVBOR") && !text.contains("PNG"), "{text}");
}
#[test]
fn a_rules_recording_takes_no_screenshots_unless_the_persons_grant_allows_it() {
    let t = T::new(false, &format!("[screen]\napps = [\"{TEAMS}\"]\n"));
    let m = t.meeting("weekly@a");
    let (ok, v, err) = t.cpt(&["capture-audio", "capture", &m]);
    assert!(ok && v["status"] == "recorded", "{err}");
    let (ok, _, err) = t.screen(&m, &[]);
    assert!(!ok && err.contains("rule_screenshots"), "{err}");
    assert_eq!((t.calls().as_str(), t.pictures()), ("", 0));

    // The person allows it: the rule's recording now takes them.
    let file = t.config.join("ext/media.toml");
    t.w(&file, &fs::read_to_string(&file).unwrap().replace("[screen]\n", "[screen]\nrule_screenshots = true\n"));
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:t").unwrap();
    let (ok, v, err) = t.screen(&m, &[]);
    assert!(ok, "{err}");
    assert_eq!(v["status"], "recorded", "{v}");
    let row = t.log().into_iter().find(|r| r["event"] == "capture-screen-recorded").unwrap();
    assert!(row["rule"].as_str().is_some_and(|r| r.starts_with("r-")), "{row}");

    // A hold on the rule stops its screenshots too.
    let rule = row["rule"].as_str().unwrap().to_owned();
    cpt::autonomy::hold(&t.root, &t.state, &format!("rule:{rule}"), "pause", "person:t").unwrap();
    let (ok, _, err) = t.screen(&m, &[]);
    assert!(!ok && err.contains("held"), "{err}");
}

#[test]
fn the_grants_title_narrows_which_window_of_the_app_is_taken() {
    // Without a title, any window of the app: the report says so.
    let t = T::new(true, &format!("[screen]\napps = [\"{TEAMS}\"]\ninterval_seconds = 10\n"));
    let (ok, v, err) = t.screen("e1", &[]);
    assert!(ok, "{err}");
    assert_eq!(v["any_window"], true, "{v}");
    // The person's [screen] title: only a window whose title holds it.
    let t = T::new(true, &format!("[screen]\napps = [\"{TEAMS}\"]\ninterval_seconds = 10\ntitle = \"Weekly sync\"\n"));
    let (ok, v, err) = t.screen("e1", &[]);
    assert!(ok, "{err}");
    assert_eq!((v["status"].as_str(), v["any_window"].as_bool()), (Some("recorded"), Some(false)), "{v}");
    let t = T::new(true, &format!("[screen]\napps = [\"{TEAMS}\"]\ninterval_seconds = 10\ntitle = \"Board meeting\"\n"));
    let (ok, _, err) = t.screen("e1", &[]);
    assert!(!ok && err.contains("no window of"), "{err}");
    assert_eq!(t.pictures(), 0);
    // A blank title is refused.
    let t = T::new(true, &format!("[screen]\napps = [\"{TEAMS}\"]\ntitle = \" \"\n"));
    let (ok, _, err) = t.screen("e1", &[]);
    assert!(!ok && err.contains("[screen] title"), "{err}");
}

#[cfg(unix)]
#[test]
fn the_window_is_taken_only_inside_the_grant_and_a_slow_backend_is_stopped_at_its_end() {
    let slow = |seconds: u32| WINDOW.replacen("dir=$(dirname \"$0\")", &format!("sleep {seconds}\ndir=$(dirname \"$0\")"), 1);
    let screen = format!("[screen]\napps = [\"{TEAMS}\"]\ninterval_seconds = 10\n");
    // Inside the grant, with time to spare: a slow backend's window is taken.
    let t = T::new(true, &screen);
    t.w(&t.bin.join("window"), &slow(2));
    let (ok, v, err) = t.screen("e1", &[]);
    assert!(ok && v["status"] == "recorded", "{v} {err}");
    // The grant ends in 2 seconds and the backend takes 6: it is stopped at the grant's end.
    let t = T::new(true, &screen);
    let now = cpt::clock::now_unix();
    let file = t.config.join("ext/media.toml");
    let text = fs::read_to_string(&file).unwrap();
    let grant = text.lines().skip_while(|l| !l.starts_with("start_unix")).take(2).collect::<Vec<_>>().join("\n");
    t.w(&file, &text.replace(&grant, &format!("start_unix = {}\nend_unix = {}", now - 10, now + 2)));
    t.w(&t.bin.join("window"), &slow(6));
    let began = std::time::Instant::now();
    let (ok, v, err) = t.screen("e1", &[]);
    assert!(!ok, "{v}");
    assert!(began.elapsed() < std::time::Duration::from_millis(4500), "the backend ran past the grant's end: {err}");
    assert_eq!(t.pictures(), 0);
}

#[test]
fn a_truncated_window_picture_does_not_consume_the_slot() {
    let t = T::new(true, &format!("[screen]\napps = [\"{TEAMS}\"]\n"));
    let mut frame = png(true);
    frame.pop();
    fs::write(t.bin.join("frame.png"), frame).unwrap();
    let (ok, _, err) = t.screen("e1", &[]);
    assert!(!ok && err.contains("incomplete png"), "{err}");
    assert_eq!(t.pictures(), 0);
    fs::write(t.bin.join("frame.png"), png(true)).unwrap();
    let (ok, v, err) = t.screen("e1", &[]);
    assert!(ok, "{err}");
    assert_eq!(v["status"], "recorded");
}
