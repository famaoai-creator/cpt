//! Recording segments of a granted event: up to 300 s, never past the grant's end, kept as
//! one stereo WAV or one mono WAV per track, closed early (and kept) by a stop, finalized by
//! `done`, and the machine kept awake while one is captured. FFmpeg is a stand-in script.
#![cfg(any(target_os = "macos", target_os = "linux"))]
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
#[path = "support/ffmpeg.rs"]
mod ffmpeg;
#[path = "support/tree.rs"]
mod tree;

/// The stand-in FFmpeg: lists two inputs and gives silence of the planned length; while a
/// `slow` file is next to it, it gives one second, says so (`given-<pid>`), and runs on.
const FFMPEG: &str = r#"here="$(dirname "$0")"
# When the test expects keep-awake, wait (up to 3 s) until its stand-in has noted itself,
# so a fast capture does not end it before it has run.
if [ -e "$here/expect-awake" ]; then i=0; while [ ! -e "$here/awake" ] && [ $i -lt 30 ]; do sleep 0.1; i=$((i+1)); done; fi
if [ -e "$here/slow" ]; then
  head -c $((16000 * per)) /dev/zero; touch "$here/given-$$"; exec sleep 60
fi
head -c $((n * 16000 * per)) /dev/zero
"#;

/// The stand-in keep-awake program: notes its pid and arguments, and waits to be ended.
const AWAKE: &str = include_str!("support/keep-awake.sh");

struct T {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
    bin: PathBuf,
}

impl T {
    /// A compartment whose meeting `m1` is granted from a second ago for `seconds`; `extra`
    /// goes into media.toml.
    fn new(segment: u32, seconds: i64, extra: &str) -> T {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let t = T { root: base.join("work"), state: base.join("state"), config: base.join("config"), bin: base.join("bin"), _tmp: tmp };
        fs::create_dir_all(&t.state).unwrap();
        t.w(&t.root.join(cpt::ROOT_FILE), "");
        t.w(&t.root.join("company-a/.label.toml"), "compartment = \"company-a\"\nallow = []\n");
        fs::create_dir_all(t.root.join("company-a/work/meetings")).unwrap();
        for (name, text) in [("ffmpeg", ffmpeg::script(FFMPEG)), ("awake-program", AWAKE.to_owned())] {
            t.w(&t.bin.join(name), &text);
            Command::new("chmod").arg("+x").arg(t.bin.join(name)).status().unwrap();
        }
        t.grant(segment, seconds, extra);
        t
    }
    fn grant(&self, segment: u32, seconds: i64, extra: &str) {
        let now = cpt::clock::now_unix();
        self.w(
            &self.config.join("ext/media.toml"),
            &format!(
                "folder = \"{}\"\nffmpeg = \"{}\"\noutput = \"work/meetings\"\nsegment_seconds = {segment}\nmicrophone = {{ uid = \"mic\" }}\nloopback = {{ uid = \"loop\" }}\n{extra}\n[[grants]]\nevent = \"m1\"\nstart_unix = {}\nend_unix = {}\n\n[[grants]]\nevent = \"later\"\nstart_unix = {}\nend_unix = {}\n\n[cpt]\nscopes = [\"company-a\"]\n",
                self.root.join("company-a").display(),
                self.bin.join("ffmpeg").display(),
                now - 1,
                now + seconds,
                now + 3600,
                now + 7200,
            ),
        );
        // As the person accepts it.
        cpt::ext::accept(Some(&self.root), &self.config, &self.state, "person:t").unwrap();
    }
    fn w(&self, p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = tree::cpt();
        cmd.args(args)
            .current_dir(self.root.join("company-a"))
            .env("CPT_STATE_DIR", &self.state)
            .env("CPT_CONFIG_DIR", &self.config)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }
    fn cpt(&self, args: &[&str]) -> (bool, Value, String) {
        let out = self.command(args).output().unwrap();
        (out.status.success(), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&out.stderr).into_owned())
    }
    fn capture(&self) -> (bool, Value, String) {
        self.cpt(&["capture-audio", "capture", "m1"])
    }
    fn evidence(&self) -> Value {
        let (ok, v, err) = self.cpt(&["capture-audio", "evidence", "m1"]);
        assert!(ok, "{err}");
        v
    }
    fn log(&self) -> Vec<Value> {
        cpt::audit::read(&self.root, None, None).unwrap()
    }
    /// A capture after a stop or done records nothing (its slot is kept, the next refused).
    fn nothing_more_is_recorded(&self) {
        let before = self.files();
        let (ok, v, err) = self.capture();
        assert!((ok && v["status"] == "already-present") || (!ok && err.contains("stopped")), "{err}{v}");
        assert_eq!(self.files(), before);
    }
    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(self.root.join("company-a/work/meetings")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }
    /// Start a capture in a process group of its own and wait until the stand-in has given
    /// its second (it runs on). The capture, and the pids of the stand-in's two programs.
    fn capture_given(&self) -> (std::process::Child, Vec<String>) {
        use std::os::unix::process::CommandExt;
        self.w(&self.bin.join("slow"), "");
        let child = self.command(&["capture-audio", "capture", "m1"]).process_group(0).spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let given = || -> Vec<String> {
            fs::read_dir(&self.bin).unwrap().filter_map(|e| e.unwrap().file_name().to_string_lossy().strip_prefix("given-").map(str::to_owned)).collect()
        };
        while given().len() < 2 {
            assert!(Instant::now() < deadline, "the stand-in never gave its second");
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(200));
        (child, given())
    }
    /// The capture's answer (its exit code, its report, its stderr), and how long it took
    /// after `then`.
    fn answer(&self, child: std::process::Child, then: Instant) -> ((Option<i32>, Value, String), Duration) {
        let out = child.wait_with_output().unwrap();
        let took = then.elapsed();
        fs::remove_file(self.bin.join("slow")).unwrap();
        ((out.status.code(), serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), String::from_utf8_lossy(&out.stderr).into_owned()), took)
    }
    /// Start a capture, and once the stand-in has given its second run
    /// `cpt capture-audio <verb> m1` meanwhile.
    fn capture_then(&self, verb: &str) -> ((bool, Value, String), Duration) {
        let (child, _) = self.capture_given();
        let (ok, _, err) = self.cpt(&["capture-audio", verb, "m1"]);
        assert!(ok, "{err}");
        let ((code, v, err), took) = self.answer(child, Instant::now());
        ((code == Some(0), v, err), took)
    }
    /// Start a capture, and once the stand-in has given its second send SIGTERM to cpt
    /// alone, or to its whole group (the stand-in too, as a terminal's Ctrl-C does).
    fn capture_then_signal(&self, group: bool) -> ((Option<i32>, Value, String), Duration) {
        let (child, given) = self.capture_given();
        let target = if group { format!("-{}", child.id()) } else { child.id().to_string() };
        assert!(Command::new("kill").args(["-TERM", "--", &target]).status().unwrap().success());
        let answer = self.answer(child, Instant::now());
        for pid in given {
            assert!(!Command::new("kill").args(["-0", &pid]).stderr(Stdio::null()).status().unwrap().success(), "the stand-in {pid} was left running");
        }
        answer
    }
}

fn sha256(path: &Path) -> String {
    cpt::audit::sha256_hex(&fs::read(path).unwrap())
}

#[test]
fn a_segment_may_be_300_seconds_and_not_301() {
    let t = T::new(300, 12, "");
    let (ok, v, err) = t.capture();
    assert!(ok && v["status"] == "recorded", "{err}{v}");
    t.grant(301, 12, "");
    let (ok, _, err) = t.capture();
    assert!(!ok && err.contains("3–300 seconds"), "{err}");
    t.grant(2, 12, "");
    let (ok, _, err) = t.capture();
    assert!(!ok && err.contains("3–300 seconds"), "{err}");
}

#[test]
fn a_long_segment_ends_at_the_end_of_its_grant() {
    // A 300 s segment of a meeting granted for 10 more seconds records less than 10.
    let t = T::new(300, 10, "");
    let (ok, v, err) = t.capture();
    assert!(ok, "{err}");
    let frames = v["frames"].as_u64().unwrap();
    assert!(frames > 0 && frames <= 10 * 16000, "{v}");
    let start = t.log().into_iter().find(|l| l["event"] == "capture-audio-start").unwrap();
    let grant_end = start["expires"].as_i64().unwrap();
    assert!(grant_end - start["slot"].as_i64().unwrap() <= 11, "the segment is cut at the grant's end: {start}");
}

#[test]
fn the_stereo_layout_is_unchanged_by_default() {
    let t = T::new(30, 12, "");
    let (ok, v, err) = t.capture();
    assert!(ok, "{err}");
    let slot = v["slot"].as_i64().unwrap();
    assert_eq!(t.files(), [format!("m1-{slot}.wav")]);
    let wav = fs::read(t.root.join("company-a/work/meetings").join(format!("m1-{slot}.wav"))).unwrap();
    assert_eq!(&wav[22..24], &[2, 0], "stereo");
    assert_eq!(v["channels"]["left"], "microphone");
    let ev = t.evidence();
    let audio = &ev["artifacts"][0];
    assert_eq!((audio["kind"].as_str(), audio["status"].as_str(), audio.get("track")), (Some("audio"), Some("verified"), None), "{ev}");
    assert!(!ev["missing_audio_slots"].as_array().unwrap().contains(&slot.into()));
}

#[test]
fn split_tracks_keep_one_hashed_mono_file_per_track_in_the_evidence() {
    let t = T::new(30, 12, "tracks = \"split\"\n");
    let (ok, v, err) = t.capture();
    assert!(ok, "{err}");
    let slot = v["slot"].as_i64().unwrap();
    assert_eq!(t.files(), [format!("m1-{slot}-loopback.wav"), format!("m1-{slot}-mic.wav")]);
    let dir = t.root.join("company-a/work/meetings");
    for file in v["files"].as_array().unwrap() {
        let path = Path::new(file["path"].as_str().unwrap());
        assert_eq!(file["sha256"].as_str().unwrap(), sha256(path));
        assert_eq!(&fs::read(path).unwrap()[22..24], &[1, 0], "mono");
    }
    let ev = t.evidence();
    let tracks: Vec<(String, String, String)> = ev["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["track"].as_str().unwrap().to_owned(), a["status"].as_str().unwrap().to_owned(), a["sha256"].as_str().unwrap().to_owned()))
        .collect();
    assert_eq!(
        tracks,
        [
            ("loopback".into(), "verified".into(), sha256(&dir.join(format!("m1-{slot}-loopback.wav")))),
            ("mic".into(), "verified".into(), sha256(&dir.join(format!("m1-{slot}-mic.wav")))),
        ]
    );
    assert!(!ev["missing_audio_slots"].as_array().unwrap().contains(&slot.into()), "{ev}");
    // A track file that changed is not a recorded slot.
    fs::write(dir.join(format!("m1-{slot}-loopback.wav")), b"x").unwrap();
    assert!(t.evidence()["missing_audio_slots"].as_array().unwrap().contains(&slot.into()));
}

#[test]
fn a_stop_closes_the_segment_under_way_and_keeps_what_it_recorded() {
    let t = T::new(300, 120, "");
    let ((ok, v, err), took) = t.capture_then("stop");
    assert!(ok, "{err}");
    assert!(took < Duration::from_secs(5), "closed at the next check, not at the end of the segment: {took:?}");
    assert_eq!((v["status"].as_str(), v["closed_early"].as_bool(), v["frames"].as_u64()), (Some("recorded"), Some(true), Some(16000)), "{v}");
    let ev = t.evidence();
    assert_eq!((ev["artifacts"][0]["status"].as_str(), ev["artifacts"][0]["closed_early"].as_bool()), (Some("verified"), Some(true)), "{ev}");
    // A stop is not the meeting's end: the evidence waits for the scheduled end.
    assert_eq!((ev["ended"].as_bool(), &ev["finished_unix"]), (Some(false), &Value::Null), "{ev}");
    t.nothing_more_is_recorded();
}

/// What a signal keeps: the segment closed early, as a stop does, and exit 130.
fn a_signal_keeps_the_segment(t: &T, ((code, v, err), took): ((Option<i32>, Value, String), Duration)) {
    assert_eq!(code, Some(130), "{err}{v}");
    assert!(took < Duration::from_secs(5), "closed at the signal, not at the end of the segment: {took:?}");
    assert_eq!((v["status"].as_str(), v["closed_early"].as_bool(), v["frames"].as_u64()), (Some("recorded"), Some(true), Some(16000)), "{err}{v}");
    let ev = t.evidence();
    assert_eq!((ev["artifacts"][0]["status"].as_str(), ev["artifacts"][0]["closed_early"].as_bool()), (Some("verified"), Some(true)), "{ev}");
    let row = t.log().into_iter().find(|l| l["event"] == "capture-audio-recorded").unwrap();
    assert_eq!((row["closed_early"].as_bool(), row["frames"].as_u64()), (Some(true), Some(16000)), "{row}");
}

#[test]
fn a_signal_to_a_recording_segment_keeps_what_it_recorded() {
    let t = T::new(300, 120, "");
    a_signal_keeps_the_segment(&t, t.capture_then_signal(false));
}

#[test]
fn a_signal_keeps_the_segment_also_when_the_capture_program_dies_of_it() {
    let t = T::new(300, 120, "");
    a_signal_keeps_the_segment(&t, t.capture_then_signal(true));
}

#[test]
fn done_closes_the_segment_and_makes_the_evidence_final_at_once() {
    let t = T::new(30, 600, "");
    let ((ok, v, err), _) = t.capture_then("done");
    assert!(ok && v["closed_early"] == true, "{err}{v}");
    let ev = t.evidence();
    assert_eq!(ev["ended"], true, "ended before its scheduled end: {ev}");
    let finished = ev["finished_unix"].as_i64().unwrap();
    let missing = ev["missing_audio_slots"].as_array().unwrap();
    assert!(missing.iter().all(|s| s.as_i64().unwrap() < finished), "no slot after done is missing: {ev}");
    let row = t.log().into_iter().find(|l| l["event"] == "capture-audio-done").unwrap();
    assert_eq!(row["finished_unix"].as_i64(), Some(finished));
    t.nothing_more_is_recorded();
}

#[test]
fn a_meeting_that_has_not_begun_is_not_done() {
    let t = T::new(30, 600, "");
    let (ok, _, err) = t.cpt(&["capture-audio", "done", "later"]);
    assert!(!ok && err.contains("begins at"), "{err}");
    let (ok, _, err) = t.cpt(&["capture-audio", "done", "unknown"]);
    assert!(!ok && err.contains("no calendar event or recording grant"), "{err}");
    assert!(t.log().iter().all(|l| l["event"] != "capture-audio-done"));
}

#[test]
fn the_machine_is_kept_awake_only_while_a_segment_is_captured() {
    let t = T::new(30, 12, "");
    // The person's keep_awake names the stand-in.
    t.grant(30, 12, &format!("keep_awake = \"{}\"\n", t.bin.join("awake-program").display()));
    fs::write(t.bin.join("expect-awake"), "").unwrap();
    let (ok, _, err) = t.capture();
    assert!(ok, "{err}");
    let noted = fs::read_to_string(t.bin.join("awake")).unwrap();
    let (pid, args) = noted.trim().split_once(' ').unwrap();
    // macOS: caffeinate -i -w <pid>; Linux: systemd-inhibit … tail --pid=<pid> -f /dev/null.
    let bound = if cfg!(target_os = "macos") { args.starts_with("-i -w ") } else { args.starts_with("--what=idle:sleep ") && args.contains(" tail --pid=") };
    assert!(bound, "bound to the capturing process: {args}");
    let alive = Command::new("kill").args(["-0", pid]).stderr(Stdio::null()).status().unwrap().success();
    assert!(!alive, "the keep-awake program ended with the segment");
    let rows: Vec<(bool, String)> = t
        .log()
        .into_iter()
        .filter(|l| l["event"] == "capture-audio-keep-awake")
        .map(|l| (l["on"].as_bool().unwrap(), l["status"].as_str().unwrap().to_owned()))
        .collect();
    assert_eq!(rows, [(true, "on".to_owned()), (false, "off".to_owned())]);
    // Without keep_awake, nothing keeps it awake.
    let t = T::new(30, 12, "");
    assert!(t.capture().0);
    assert!(!t.bin.join("awake").exists());
    assert!(t.log().iter().all(|l| l["event"] != "capture-audio-keep-awake"));
    // A keep_awake that is not an absolute program is refused before anything opens.
    t.grant(30, 12, "keep_awake = \"caffeinate\"\n");
    let (ok, _, err) = t.capture();
    assert!(!ok && err.contains("keep_awake"), "{err}");
}
