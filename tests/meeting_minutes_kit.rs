//! The meeting-minutes kit (kits/meeting-minutes): it checks as a cpt.kit/2 kit, asks for
//! one minutes Work, needs the compartment's minutes format, and its programs render
//! minutes without fetching anything and report silent recording segments.
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[path = "support/tree.rs"]
mod tree;

fn kit_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("kits/meeting-minutes")
}

struct T {
    _t: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    config: PathBuf,
    state: PathBuf,
}

impl T {
    fn new() -> T {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().canonicalize().unwrap();
        let (root, config, state) = (base.join("tree"), base.join("config"), base.join("state"));
        for d in [root.join("common"), root.join("b"), config.clone(), state.clone()] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
        fs::write(root.join("common/.label.toml"), "compartment = \"common\"\n").unwrap();
        fs::write(root.join("b/.label.toml"), "compartment = \"example-co\"\n").unwrap();
        T { _t: t, base, root, config, state }
    }

    fn cpt(&self, args: &[&str]) -> (bool, Value, String) {
        let o = tree::cpt()
            .args(args)
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .env("HOME", &self.base)
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_STATE_DIR", &self.state)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        (o.status.success(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
    }
}

/// Run one of the kit's programs; its JSON answer and whether it exited 0.
fn program(name: &str, args: &[&str], stdin: Option<&str>) -> (bool, Value, String) {
    let (code, v, all) = program_code(name, args, stdin);
    (code == Some(0), v, all)
}

/// Run one of the kit's programs; its exit code, JSON answer and all it printed.
/// A program's error: exit 2, nothing on stdout, one cpt.error/1 line on stderr, no traceback.
fn error((code, v, all): (Option<i32>, Value, String)) -> String {
    assert_eq!((code, &v), (Some(2), &Value::Null), "{all}");
    assert!(all.contains("cpt.error/1") && !all.contains("Traceback"), "{all}");
    all
}

fn program_code(name: &str, args: &[&str], stdin: Option<&str>) -> (Option<i32>, Value, String) {
    use std::io::Write;
    let mut c = Command::new("python3")
        .arg(kit_dir().join("bin").join(name))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(stdin.unwrap_or("").as_bytes()).unwrap();
    let o = c.wait_with_output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    (o.status.code(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
}

#[test]
fn the_meeting_minutes_kit_checks_and_asks_for_exactly_one_minutes_work() {
    let t = T::new();
    let (ok, v, all) = t.cpt(&["kit", "check", kit_dir().to_str().unwrap()]);
    assert!(ok, "{all}");
    let need = |kind: &str| v["requires"].as_array().unwrap().iter().find(|r| r["type"] == kind).map(|r| r["need"].clone());
    assert_eq!(need("cpt.minutes-format/1"), Some(json!("required")));
    for kind in ["cpt.design/1", "cpt.glossary/1", "cpt.edition/1", "cpt.source-ledger/1"] {
        assert_eq!(need(kind), Some(json!("optional")), "{kind}");
    }
    // The label it asks for is a valid label with one recipe, whose one artifact is the minutes.
    let (k, _) = cpt::kit::load(&kit_dir()).unwrap();
    let text = format!("compartment = \"example-co\"\n{}", k.request.label.unwrap());
    let label = cpt::label::Label::parse(&text).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(label.recipe.len(), 1);
    let minutes = &label.recipe["minutes"];
    assert_eq!(minutes.artifact, ["work/minutes/{sid}.md"]);
    assert_eq!((minutes.run.as_deref(), minutes.review.as_deref()), (Some("minutes-writer"), Some("minutes-check")));
    // The person's review rounds land in a drop source no recipe reads: a review reworks the
    // one minutes Work, it never opens a second.
    assert!(label.intake.contains_key("reviews"), "{text}");
    assert!(label.recipe.values().all(|r| !r.on.iter().any(|o| o == "reviews" || o == "materials")), "{text}");
}

#[test]
fn installing_the_kit_needs_the_minutes_format_in_the_compartment_and_takes_the_example() {
    let t = T::new();
    let (ok, _, all) = t.cpt(&["kit", "install", kit_dir().to_str().unwrap()]);
    assert!(ok, "{all}");
    assert!(t.root.join("common/knowledge/skills/minutes-writer/SKILL.md").is_file());
    assert!(t.config.join("kits/meeting-minutes/bin/render-minutes.py").is_file());
    assert!(t.config.join("kits/meeting-minutes/bin/minutes-lint.py").is_file());
    let (ok, v, all) = t.cpt(&["kit", "status", "meeting-minutes", "--compartment", "example-co"]);
    assert!(!ok && v["missing_required"] == json!(["cpt.minutes-format/1"]), "{all}");
    let c = cpt::CompartmentId::new("example-co").unwrap();
    let example = fs::read_to_string(kit_dir().join("examples/minutes-format.toml")).unwrap();
    cpt::defs::put(&t.root, &c, &example, cpt::defs::Put::Add, "person:me").unwrap();
    let (_, v, all) = t.cpt(&["kit", "status", "meeting-minutes", "--compartment", "example-co"]);
    assert!(v["requires_satisfied"] == true && v["missing_required"] == json!([]), "{all}");
    // Every example definition is a definition cpt takes.
    for f in ["design", "glossary", "edition-internal", "edition-official", "source-ledger"] {
        let text = fs::read_to_string(kit_dir().join(format!("examples/{f}.toml"))).unwrap();
        cpt::defs::put(&t.root, &c, &text, cpt::defs::Put::Add, "person:me").unwrap_or_else(|e| panic!("{f}: {e}"));
    }
}

/// The plan's end-to-end: a fresh compartment adopts meeting-minutes and reaches
/// `cpt kit status`'s exit code 0 without a label edited by hand.
#[test]
fn adopting_meeting_minutes_reaches_status_zero_without_editing_toml_by_hand() {
    let t = T::new();
    let (ok, _, all) = t.cpt(&["kit", "install", kit_dir().to_str().unwrap()]);
    assert!(ok, "{all}");
    // The person adopts: the label is merged in (they may write it); nothing else is asked.
    let o = tree::cpt()
        .args(["kit", "adopt", "meeting-minutes", "--compartment", "example-co"])
        .current_dir(&t.root)
        .stdin(Stdio::null())
        .env("HOME", &t.base)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONSOLE_GRANT", tree::console_grant(&t.state, &t.root))
        .output()
        .unwrap();
    let all = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(o.status.success(), "{all}");
    let v: Value = serde_json::from_str(&String::from_utf8_lossy(&o.stdout)).unwrap_or(Value::Null);
    let reqs = v["requests"].as_array().unwrap();
    assert_eq!(reqs.len(), 1, "only the label: {all}");
    assert_eq!(reqs[0]["status"], "applied", "{all}");
    let label = fs::read_to_string(t.root.join("b/.label.toml")).unwrap();
    assert!(label.contains("[intake.transcripts]") && label.contains("[recipe.minutes]") && label.contains("compartment = \"example-co\""), "{label}");
    // The required definition (the kit's example) and the acceptance of the operator's files.
    let c = cpt::CompartmentId::new("example-co").unwrap();
    let example = fs::read_to_string(kit_dir().join("examples/minutes-format.toml")).unwrap();
    cpt::defs::put(&t.root, &c, &example, cpt::defs::Put::Add, "person:me").unwrap();
    let o = tree::cpt()
        .args(["ext", "accept"])
        .current_dir(&t.root)
        .stdin(Stdio::null())
        .env("HOME", &t.base)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONSOLE_GRANT", tree::console_grant(&t.state, &t.root))
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // Status exits 0 now.
    let (ok, v, all) = t.cpt(&["kit", "status", "meeting-minutes", "--compartment", "example-co"]);
    assert!(ok && v["all_adopted"] == true && v["requires_satisfied"] == true, "{all}");
    // And adopting again changes nothing.
    let o = tree::cpt()
        .args(["kit", "adopt", "meeting-minutes", "--compartment", "example-co"])
        .current_dir(&t.root)
        .stdin(Stdio::null())
        .env("HOME", &t.base)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .env("CPT_CONSOLE_GRANT", tree::console_grant(&t.state, &t.root))
        .output()
        .unwrap();
    let v: Value = serde_json::from_str(&String::from_utf8_lossy(&o.stdout)).unwrap_or(Value::Null);
    assert!(v["requests"][0]["status"] == "already", "{}", String::from_utf8_lossy(&o.stdout));
}

fn assert_fetches_nothing(html: &str) {
    for bad in ["http://", "https://", "<link", "<script", "src=", "href=", "@import", "url("] {
        assert!(!html.contains(bad), "the page has {bad:?}:\n{html}");
    }
}

#[test]
fn render_minutes_writes_self_contained_html_with_or_without_a_design() {
    let t = T::new();
    let minutes = t.base.join("minutes.md");
    fs::write(
        &minutes,
        format!(
            "{}\nSee [the plan](https://example.invalid/plan) ![chart](https://example.invalid/c.png)\n",
            fs::read_to_string(kit_dir().join("examples/minutes.md")).unwrap()
        ),
    )
    .unwrap();
    // Without a design: plain HTML.
    let plain = t.base.join("plain.html");
    let (ok, v, all) = program("render-minutes.py", &[minutes.to_str().unwrap(), plain.to_str().unwrap()], None);
    assert!(ok && v["schema"] == "cpt.minutes-render/1" && v["design"].is_null(), "{all}");
    let html = fs::read_to_string(&plain).unwrap();
    assert!(html.contains("<h1>週次定例 議事録（2026-01-15）</h1>") && html.contains("<table>") && html.contains("[10:12]"), "{html}");
    assert!(html.contains("the plan") && html.contains("Content-Security-Policy"), "{html}");
    assert_fetches_nothing(&html);
    // With the example design (as cpt def show prints it), plus a value that would load something.
    let design = fs::read_to_string(kit_dir().join("examples/design.toml"))
        .unwrap()
        .replace("size_base = \"15px\"", "size_base = \"15px\"\nfont_mono = \"x; src: url(https://example.invalid/f.woff)\"");
    let design = design.replace("font_mono = \"Menlo, monospace\"\n", "");
    let def = t.base.join("design.json");
    fs::write(&def, json!({"schema": "cpt.def-show/1", "content": toml::from_str::<toml::Table>(&design).unwrap()}).to_string()).unwrap();
    let styled = t.base.join("styled.html");
    let (ok, v, all) = program("render-minutes.py", &[minutes.to_str().unwrap(), styled.to_str().unwrap(), "--design", def.to_str().unwrap()], None);
    assert!(ok && v["design"] == "plain-blue" && v["ignored_tokens"] == json!(["font_mono"]), "{all}");
    let html = fs::read_to_string(&styled).unwrap();
    assert!(html.contains("--accent: #1f4e79;") && html.contains("Example Co. 社内資料"), "{html}");
    assert_fetches_nothing(&html);
    // The official edition leaves out the open questions and the internal part, and redacts.
    let official = t.base.join("official.html");
    let edition = example("edition-official.toml");
    let (ok, v, all) = program("render-minutes.py", &[minutes.to_str().unwrap(), official.to_str().unwrap(), "--edition", &edition], None);
    assert!(ok && v["edition"] == "official", "{all}");
    let html = fs::read_to_string(&official).unwrap();
    assert!(html.contains("公式版") && !html.contains("未決事項") && !html.contains("社内メモ") && !html.contains("プロジェクト青葉"), "{html}");
}

/// A 16 kHz stereo PCM16 WAV of `seconds`, both tracks at `amplitude` (a square wave).
fn wav(path: &Path, seconds: usize, amplitude: i16) {
    wav_tracks(path, seconds, amplitude, amplitude);
}

/// The same, the microphone (left) at `mic` and the loopback (right) at `loopback`.
fn wav_tracks(path: &Path, seconds: usize, mic: i16, loopback: i16) {
    wav_at(path, 16000, seconds, mic, loopback);
}

/// A stereo PCM16 WAV of `rate` samples a second.
fn wav_at(path: &Path, rate: u32, seconds: usize, mic: i16, loopback: i16) {
    let frames = seconds * rate as usize;
    let mut pcm = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        let sign = if (i / 20) % 2 == 0 { 1 } else { -1 };
        pcm.extend((sign * mic).to_le_bytes());
        pcm.extend((sign * loopback).to_le_bytes());
    }
    let mut w = Vec::new();
    w.extend(b"RIFF");
    w.extend((36 + pcm.len() as u32).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(2u16.to_le_bytes());
    w.extend(rate.to_le_bytes());
    w.extend((rate * 4).to_le_bytes());
    w.extend(4u16.to_le_bytes());
    w.extend(16u16.to_le_bytes());
    w.extend(b"data");
    w.extend((pcm.len() as u32).to_le_bytes());
    w.extend(pcm);
    fs::write(path, w).unwrap();
}

#[test]
fn the_segment_monitor_flags_a_silent_or_missing_segment_and_passes_a_normal_one() {
    let t = T::new();
    let folder = t.base.join("meetings");
    fs::create_dir_all(&folder).unwrap();
    let artifact = |slot: i64, amplitude: i16| {
        let file = format!("weekly-{slot}.wav");
        wav(&folder.join(&file), 3, amplitude);
        let sha = cpt::audit::sha256_hex(&fs::read(folder.join(&file)).unwrap());
        json!({"kind": "audio", "slot": slot, "file": file, "status": "verified", "sha256": sha})
    };
    let evidence = |artifacts: Vec<Value>, missing: Vec<i64>| {
        json!({"schema": "cpt.capture-audio/1", "event": "weekly", "folder": folder, "start_unix": 1000, "end_unix": 1240,
               "ended": false, "missing_audio_slots": missing, "artifacts": artifacts})
        .to_string()
    };
    // A normal segment passes.
    let (ok, v, all) = program("segment-monitor.py", &["--strict"], Some(&evidence(vec![artifact(1000, 8000)], vec![1060, 1120, 1180])));
    assert!(ok && v["ok"] == true && v["items"][0]["status"] == "ok", "{all}");
    assert_eq!(v["missing_slots"], json!([]), "the slots still to come are not missing: {v}");
    // A silent segment, and a slot past with nothing recorded, are flagged.
    let (ok, v, all) = program("segment-monitor.py", &["--strict"], Some(&evidence(vec![artifact(1000, 8000), artifact(1120, 0)], vec![1060, 1180])));
    assert!(!ok && v["ok"] == false, "{all}");
    assert_eq!((v["items"][1]["status"].as_str(), &v["missing_slots"]), (Some("silent"), &json!([1060])), "{v}");
    assert!(v["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("silent on both tracks")), "{v}");
    // A segment that changed since cpt verified it is not read as audio.
    let mut changed = artifact(1000, 8000);
    changed["sha256"] = json!("0".repeat(64));
    let (_, v, _) = program("segment-monitor.py", &[], Some(&evidence(vec![changed], vec![])));
    assert_eq!(v["items"][0]["status"], "changed", "{v}");
}

#[test]
fn the_segment_monitor_reports_a_silent_track_after_the_first_closed_segment() {
    let t = T::new();
    let folder = t.base.join("meetings");
    fs::create_dir_all(&folder).unwrap();
    // The meeting has just begun: one closed segment, the rest of its slots still to come.
    let first = |mic: i16, loopback: i16| {
        wav_tracks(&folder.join("weekly-1000.wav"), 3, mic, loopback);
        let sha = cpt::audit::sha256_hex(&fs::read(folder.join("weekly-1000.wav")).unwrap());
        json!({"schema": "cpt.capture-audio/1", "event": "weekly", "folder": folder, "start_unix": 1000, "end_unix": 1240,
               "ended": false, "missing_audio_slots": [1060, 1120, 1180],
               "artifacts": [{"kind": "audio", "slot": 1000, "file": "weekly-1000.wav", "status": "verified", "sha256": sha}]})
        .to_string()
    };
    // The microphone hears the room, the loopback (the meeting's sound) nothing.
    let (code, v, all) = program_code("segment-monitor.py", &["--strict"], Some(&first(8000, 0)));
    assert_eq!(code, Some(1), "{all}");
    assert_eq!(v["items"][0]["status"], "one-track-silent", "{v}");
    assert_eq!((v["items"][0]["tracks"]["loopback"]["silent"].as_bool(), v["items"][0]["tracks"]["microphone"]["silent"].as_bool()), (Some(true), Some(false)));
    assert!(v["warnings"][0].as_str().unwrap().contains("loopback"), "{v}");
    // Both silent.
    let (code, v, all) = program_code("segment-monitor.py", &["--strict"], Some(&first(0, 0)));
    assert_eq!((code, v["items"][0]["status"].as_str()), (Some(1), Some("silent")), "{all}");
    // Without --strict it reports the same and exits 0 (for a person reading it).
    let (code, v, _) = program_code("segment-monitor.py", &[], Some(&first(0, 0)));
    assert_eq!((code, v["ok"].as_bool()), (Some(0), Some(false)));
    // Both audible: nothing to report, even under --strict.
    let (code, v, all) = program_code("segment-monitor.py", &["--strict"], Some(&first(8000, 3000)));
    assert_eq!((code, v["ok"].as_bool(), v["items"][0]["status"].as_str()), (Some(0), Some(true), Some("ok")), "{all}");
}

/// A 16 kHz mono PCM16 WAV of `seconds` at `amplitude` (one track of a split segment).
fn wav_mono(path: &Path, seconds: usize, amplitude: i16) {
    let frames = seconds * 16000;
    let mut pcm = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let sign = if (i / 20) % 2 == 0 { 1 } else { -1 };
        pcm.extend((sign * amplitude).to_le_bytes());
    }
    let mut w = Vec::new();
    w.extend(b"RIFF");
    w.extend((36 + pcm.len() as u32).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(16000u32.to_le_bytes());
    w.extend(32000u32.to_le_bytes());
    w.extend(2u16.to_le_bytes());
    w.extend(16u16.to_le_bytes());
    w.extend(b"data");
    w.extend((pcm.len() as u32).to_le_bytes());
    w.extend(pcm);
    fs::write(path, w).unwrap();
}

#[test]
fn the_segment_monitor_reads_a_segment_kept_as_one_file_per_track() {
    let t = T::new();
    let folder = t.base.join("meetings");
    fs::create_dir_all(&folder).unwrap();
    let evidence = |mic: Option<i16>, loopback: Option<i16>| {
        let mut artifacts = Vec::new();
        for (track, amplitude) in [("mic", mic), ("loopback", loopback)] {
            let Some(amplitude) = amplitude else { continue };
            let file = format!("weekly-1000-{track}.wav");
            wav_mono(&folder.join(&file), 3, amplitude);
            let sha = cpt::audit::sha256_hex(&fs::read(folder.join(&file)).unwrap());
            artifacts.push(json!({"kind": "audio", "slot": 1000, "track": track, "file": file, "status": "verified", "sha256": sha}));
        }
        json!({"schema": "cpt.capture-audio/1", "event": "weekly", "folder": folder, "start_unix": 1000, "end_unix": 1240,
               "ended": false, "missing_audio_slots": [1060], "artifacts": artifacts})
        .to_string()
    };
    let (code, v, all) = program_code("segment-monitor.py", &["--strict"], Some(&evidence(Some(8000), Some(3000))));
    assert_eq!((code, v["items"][0]["status"].as_str(), v["items"][0]["layout"].as_str()), (Some(0), Some("ok"), Some("split")), "{all}");
    assert_eq!((v["items"].as_array().unwrap().len(), v["items"][0]["seconds"].as_f64()), (1, Some(3.0)), "one segment of two files: {v}");
    let (code, v, all) = program_code("segment-monitor.py", &["--strict"], Some(&evidence(Some(8000), Some(0))));
    assert_eq!((code, v["items"][0]["status"].as_str()), (Some(1), Some("one-track-silent")), "{all}");
    assert!(v["warnings"][0].as_str().unwrap().contains("loopback"), "{v}");
    // A segment with one of its tracks only is not whole.
    let (code, v, all) = program_code("segment-monitor.py", &["--strict"], Some(&evidence(Some(8000), None)));
    assert_eq!((code, v["items"][0]["status"].as_str()), (Some(1), Some("incomplete")), "{all}");
}

fn fixture(name: &str) -> String {
    kit_dir().join("eval/fixtures").join(name).to_str().unwrap().to_owned()
}

/// A kit example by name; a TOML definition is given as `cpt def show`'s JSON, as cpt
/// itself hands it over (the kit's programs take definitions only that way). Each call
/// writes a file of its own: the tests of this file run at once, and one that wrote
/// another's file again left it empty for a moment while a program read it.
fn example(name: &str) -> String {
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = kit_dir().join("examples").join(name);
    if path.extension().is_none_or(|x| x != "toml") {
        return path.to_str().unwrap().to_owned();
    }
    let content = toml::from_str::<toml::Table>(&fs::read_to_string(&path).unwrap()).unwrap();
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let out = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{call}-{name}.json", std::process::id()));
    fs::write(&out, json!({"schema": "cpt.def-show/1", "content": content}).to_string()).unwrap();
    out.to_str().unwrap().to_owned()
}

/// minutes-lint on a fixture: its exit code and the rules it found.
fn lint(minutes: &str, defs: &[&str]) -> (Option<i32>, Vec<String>, String) {
    let file = fixture(minutes);
    let mut args = vec![file.as_str()];
    args.extend(defs);
    let (code, v, all) = program_code("minutes-lint.py", &args, None);
    let rules = v["findings"].as_array().map(|f| f.iter().map(|x| x["rule"].as_str().unwrap().to_owned()).collect()).unwrap_or_default();
    (code, rules, all)
}

#[test]
fn minutes_lint_passes_good_minutes_and_refuses_a_decision_made_of_silence() {
    let format = example("minutes-format.toml");
    let (code, rules, all) = lint("minutes-good.md", &["--format", &format]);
    assert_eq!((code, rules.len()), (Some(0), 0), "{all}");
    // The kit's own example minutes pass too.
    let (code, _, all) = program_code("minutes-lint.py", &[&example("minutes.md"), "--format", &format], None);
    assert_eq!(code, Some(0), "{all}");
    // 「反対なし」 is no approval; a decision with no time and no approver is none either.
    let (code, rules, all) = lint("minutes-silent-approval.md", &["--format", &format]);
    assert_eq!(code, Some(1), "{all}");
    assert_eq!(rules, ["unstated-approval", "no-time", "no-approver"], "{all}");
}

#[test]
fn minutes_lint_flags_an_unmarked_unknown_speaker_and_a_missing_section() {
    let format = example("minutes-format.toml");
    // 佐々木 is unmarked and flagged; 小森 is marked （表記未確認） and is not.
    let (code, rules, all) = lint("minutes-unknown-speaker.md", &["--format", &format]);
    assert_eq!((code, rules), (Some(1), vec!["unknown-name".to_owned()]), "{all}");
    assert!(all.contains("佐々木") && !all.contains("小森"), "{all}");
    let (code, rules, all) = lint("minutes-missing-section.md", &["--format", &format]);
    assert_eq!((code, rules), (Some(1), vec!["section-missing".to_owned(), "header-missing".to_owned()]), "{all}");
    // Without the format the lint does not guess one.
    let (code, v, err) = program_code("minutes-lint.py", &[&fixture("minutes-good.md")], None);
    // An error: exit 2, cpt.error/1 on stderr, nothing on stdout.
    assert_eq!((code, &v), (Some(2), &Value::Null), "{err}");
    assert!(err.contains("cpt.error/1"), "{err}");
}

#[test]
fn only_optional_definitions_leave_the_kit_unsatisfied() {
    let t = T::new();
    assert!(t.cpt(&["kit", "install", kit_dir().to_str().unwrap()]).0);
    let c = cpt::CompartmentId::new("example-co").unwrap();
    for f in ["design", "glossary", "edition-official"] {
        let text = fs::read_to_string(kit_dir().join(format!("examples/{f}.toml"))).unwrap();
        cpt::defs::put(&t.root, &c, &text, cpt::defs::Put::Add, "person:me").unwrap();
    }
    let (ok, v, all) = t.cpt(&["kit", "status", "meeting-minutes", "--compartment", "example-co"]);
    assert!(!ok && v["requires_satisfied"] == false && v["missing_required"] == json!(["cpt.minutes-format/1"]), "{all}");
}

#[test]
fn the_compartments_definitions_from_cpt_def_show_drive_the_edition_and_the_lint() {
    let t = T::new();
    let c = cpt::CompartmentId::new("example-co").unwrap();
    for f in ["minutes-format", "glossary", "edition-official"] {
        let text = fs::read_to_string(kit_dir().join(format!("examples/{f}.toml"))).unwrap();
        cpt::defs::put(&t.root, &c, &text, cpt::defs::Put::Add, "person:me").unwrap();
    }
    let show = |kind: &str, name: &str| {
        let (ok, v, all) = t.cpt(&["def", "show", "example-co", kind, name]);
        assert!(ok, "{all}");
        let file = t.base.join(format!("{name}.json"));
        fs::write(&file, v.to_string()).unwrap();
        file.to_str().unwrap().to_owned()
    };
    let (format, glossary, edition) = (show("cpt.minutes-format/1", "default"), show("cpt.glossary/1", "staff"), show("cpt.edition/1", "official"));
    // The official edition leaves out the internal block (and what it drops), the internal keeps it.
    let out = t.base.join("official.html");
    let (ok, v, all) = program("render-minutes.py", &[&example("minutes.md"), out.to_str().unwrap(), "--edition", &edition], None);
    assert!(ok && v["edition"] == "official", "{all}");
    let html = fs::read_to_string(&out).unwrap();
    assert!(!html.contains("社内メモ") && !html.contains("人数は次回") && html.contains("決定事項"), "{html}");
    let internal = example("edition-internal.toml");
    let (ok, v, all) = program("render-minutes.py", &[&example("minutes.md"), out.to_str().unwrap(), "--edition", &internal], None);
    assert!(ok && v["edition"] == "internal", "{all}");
    let html = fs::read_to_string(&out).unwrap();
    assert!(html.contains("社内版") && html.contains("社内メモ") && html.contains("人数は次回") && html.contains("未決事項"), "{html}");
    // With the glossary, a person only it knows is known, and its misheard form is caught.
    let (code, rules, all) = lint("minutes-glossary.md", &["--format", &format]);
    assert_eq!((code, rules), (Some(1), vec!["unknown-name".to_owned(), "unknown-name".to_owned()]), "{all}");
    let (code, rules, all) = lint("minutes-glossary.md", &["--format", &format, "--glossary", &glossary]);
    assert_eq!((code, rules), (Some(1), vec!["glossary-spelling".to_owned()]), "{all}");
}

#[test]
fn the_segment_monitor_times_a_segment_by_its_own_rate_and_takes_one_without_a_slot() {
    let t = T::new();
    let folder = t.base.join("meetings");
    fs::create_dir_all(&folder).unwrap();
    wav_at(&folder.join("weekly-1000.wav"), 48000, 2, 8000, 3000);
    let sha = cpt::audit::sha256_hex(&fs::read(folder.join("weekly-1000.wav")).unwrap());
    let artifact = json!({"kind": "audio", "slot": 1000, "file": "weekly-1000.wav", "status": "verified", "sha256": sha});
    let mut slotless = artifact.clone();
    slotless.as_object_mut().unwrap().remove("slot");
    let evidence = json!({"schema": "cpt.capture-audio/1", "event": "weekly", "folder": folder, "start_unix": 1000, "end_unix": 1240,
                          "ended": false, "missing_audio_slots": [1060], "artifacts": [artifact, slotless]})
    .to_string();
    // 2 seconds at 48 kHz are 2 seconds, not 6.
    let (code, v, all) = program_code("segment-monitor.py", &[], Some(&evidence));
    assert_eq!(code, Some(0), "{all}");
    let timed = v["items"].as_array().unwrap().iter().find(|i| i["slot"] == 1000).expect("the segment at 1000");
    assert_eq!((timed["status"].as_str(), timed["seconds"].as_f64()), (Some("ok"), Some(2.0)), "{v}");
    // --last with an artifact that names no slot: the latest segment, not a crash.
    let (code, v, all) = program_code("segment-monitor.py", &["--last", "1"], Some(&evidence));
    assert_eq!(code, Some(0), "{all}");
    assert_eq!((v["items"].as_array().unwrap().len(), &v["items"][0]["slot"]), (1, &json!(1000)), "{v}");
}

/// Minutes may quote a command or a file: it is a code block, and the edition's rules hold in it.
#[test]
fn a_code_block_is_kept_as_written_and_leaks_nothing_an_edition_leaves_out() {
    let t = T::new();
    let (doc, out) = (t.base.join("code.md"), t.base.join("code.html"));
    let text = "# 会議\n\n## 決定事項\n\n```\n# *not* a heading プロジェクト青葉\n- <b>\n```\n\n## 未決事項\n\n```\n# a comment\n```\n\n秘密の論点\n\n## 参考\n\nおわり\n";
    fs::write(&doc, text).unwrap();
    let render = |more: &[&str]| {
        let args: Vec<&str> = [doc.to_str().unwrap(), out.to_str().unwrap()].iter().chain(more).copied().collect();
        let (ok, _, all) = program("render-minutes.py", &args, None);
        assert!(ok, "{all}");
        fs::read_to_string(&out).unwrap()
    };
    let html = render(&[]);
    assert!(html.contains("<pre><code># *not* a heading プロジェクト青葉\n- &lt;b&gt;</code></pre>") && html.contains("秘密の論点"), "{html}");
    let html = render(&["--edition", &example("edition-official.toml")]);
    assert!(html.contains("# *not* a heading （非公開）") && html.contains("おわり"), "{html}");
    assert!(!html.contains("青葉") && !html.contains("a comment") && !html.contains("秘密の論点"), "a line of the block ended the section left out: {html}");
}

#[test]
fn the_official_edition_redacts_a_term_split_by_emphasis_or_code() {
    let t = T::new();
    let minutes = t.base.join("minutes.md");
    fs::write(&minutes, "# 定例\n\n## 要旨\n\nプロジェクト**青葉**の日程。\n\n- `プロジェクト青葉` と プロジェクト*青*`葉` の件\n").unwrap();
    let out = t.base.join("official.html");
    let (ok, _, all) = program("render-minutes.py", &[minutes.to_str().unwrap(), out.to_str().unwrap(), "--edition", &example("edition-official.toml")], None);
    assert!(ok, "{all}");
    let html = fs::read_to_string(&out).unwrap();
    let body = html.split("<body>").nth(1).unwrap();
    assert!(!body.contains("青葉") && !body.contains("青<") && !body.contains(">葉"), "{html}");
    assert_eq!(body.matches("（非公開）").count(), 3, "{html}");
    assert!(body.contains("の日程") && body.contains("の件"), "the rest stays: {html}");
}

#[test]
fn the_kit_s_programs_report_bad_input_as_an_error_not_a_finding() {
    let t = T::new();
    let format = example("minutes-format.toml");
    // Minutes and definitions that are not UTF-8.
    let latin1 = t.base.join("latin1.md");
    fs::write(&latin1, b"# Minutes \xe9t\xe9\n").unwrap();
    let all = error(program_code("minutes-lint.py", &[latin1.to_str().unwrap(), "--format", &format], None));
    assert!(all.contains("not UTF-8"), "{all}");
    let all = error(program_code("minutes-lint.py", &[&fixture("minutes-good.md"), "--format", latin1.to_str().unwrap()], None));
    assert!(all.contains("not UTF-8"), "{all}");
    let out = t.base.join("out.html");
    error(program_code("render-minutes.py", &[latin1.to_str().unwrap(), out.to_str().unwrap()], None));
    // Minutes that are not there.
    error(program_code("render-minutes.py", &[t.base.join("none.md").to_str().unwrap(), out.to_str().unwrap()], None));
    // Definitions whose lists are not lists.
    let def = |name: &str, content: Value| {
        let file = t.base.join(name);
        fs::write(&file, json!({"schema": "cpt.def-show/1", "content": content}).to_string()).unwrap();
        file.to_str().unwrap().to_owned()
    };
    let bad_format = def("format.json", json!({"schema": "cpt.minutes-format/1", "name": "x", "sections": "要旨"}));
    let all = error(program_code("minutes-lint.py", &[&fixture("minutes-good.md"), "--format", &bad_format], None));
    assert!(all.contains("sections is a list"), "{all}");
    let bad_glossary = def("glossary.json", json!({"schema": "cpt.glossary/1", "name": "g", "term": {"say": "a", "means": "b"}}));
    let all = error(program_code("minutes-lint.py", &[&fixture("minutes-good.md"), "--format", &format, "--glossary", &bad_glossary], None));
    assert!(all.contains("term is a list"), "{all}");
    let bad_edition = def("edition.json", json!({"schema": "cpt.edition/1", "name": "e", "redact_terms": "青葉"}));
    error(program_code("render-minutes.py", &[&fixture("minutes-good.md"), out.to_str().unwrap(), "--edition", &bad_edition], None));
    error(program_code("meeting-hint.py", &["--out", out.to_str().unwrap(), "--glossary", &bad_glossary], None));
}

#[test]
fn a_definition_comes_only_as_cpt_def_show_s_answer_never_its_toml_file() {
    let t = T::new();
    let toml = kit_dir().join("examples/minutes-format.toml");
    let all = error(program_code("minutes-lint.py", &[&fixture("minutes-good.md"), "--format", toml.to_str().unwrap()], None));
    assert!(all.contains("cpt def show") && all.contains("cpt.def-show/1"), "{all}");
    let out = t.base.join("out.html");
    error(program_code(
        "render-minutes.py",
        &[&fixture("minutes-good.md"), out.to_str().unwrap(), "--design", kit_dir().join("examples/design.toml").to_str().unwrap()],
        None,
    ));
    error(program_code("meeting-hint.py", &["--out", out.to_str().unwrap(), "--glossary", kit_dir().join("examples/glossary.toml").to_str().unwrap()], None));
    // The bare content (no cpt.def-show/1 around it) is not taken either.
    let bare = t.base.join("bare.json");
    fs::write(&bare, json!({"schema": "cpt.minutes-format/1", "name": "x", "sections": []}).to_string()).unwrap();
    error(program_code("minutes-lint.py", &[&fixture("minutes-good.md"), "--format", bare.to_str().unwrap()], None));
    // cpt def show's answer of another type: refused, naming the type it wanted.
    let all = error(program_code("minutes-lint.py", &[&fixture("minutes-good.md"), "--format", &example("glossary.toml")], None));
    assert!(all.contains("expected a cpt.minutes-format/1 definition"), "{all}");
}

#[test]
fn minutes_lint_finds_a_review_comment_the_log_leaves_unanswered() {
    let format = example("minutes-format.toml");
    let round = fixture("review-round-001.json");
    // Every comment and edit of the round answered, the edit in the minutes: nothing found.
    let (code, rules, all) = lint("minutes-reviewed.md", &["--format", &format, "--review", &round, "--log", &fixture("review-log-answered.md")]);
    assert_eq!((code, rules.len()), (Some(0), 0), "{all}");
    // C2 has no line in the log.
    let (code, rules, all) = lint("minutes-reviewed.md", &["--review", &round, "--log", &fixture("review-log-unanswered.md")]);
    assert_eq!((code, rules), (Some(1), vec!["review-unanswered".to_owned()]), "{all}");
    assert!(all.contains("C2"), "{all}");
    // The edit answered but not in the minutes, and not marked 変えない.
    let (code, rules, all) = lint("minutes-good.md", &["--review", &round, "--log", &fixture("review-log-answered.md")]);
    assert_eq!((code, rules), (Some(1), vec!["review-edit-not-applied".to_owned()]), "{all}");
    // No log yet: the round is missing from it.
    let none = fixture("no-such-review-log.md");
    let (code, rules, all) = lint("minutes-reviewed.md", &["--review", &round, "--log", &none]);
    assert_eq!((code, rules), (Some(1), vec!["review-round-missing".to_owned()]), "{all}");
    // A file that is not a review round is refused.
    error(program_code("minutes-lint.py", &[&fixture("minutes-reviewed.md"), "--review", &fixture("cases.toml"), "--log", &none], None));
}

#[test]
fn render_minutes_shows_the_review_history_as_text_and_still_fetches_nothing() {
    let t = T::new();
    let history = t.base.join("history.json");
    fs::write(
        &history,
        json!({ "schema": "cpt.artifact-review-history/1", "rounds": [
            { "round": 1, "at": "2026-01-15T03:00:00Z", "answered": true },
            { "round": 2, "at": "2026-01-15T05:20:00Z", "answered": false, "file": "<script>x</script>" }
        ] })
        .to_string(),
    )
    .unwrap();
    let out = t.base.join("out.html");
    let (ok, v, all) = program("render-minutes.py", &[&fixture("minutes-good.md"), out.to_str().unwrap(), "--history", history.to_str().unwrap()], None);
    assert!(ok, "{all}");
    assert_eq!(v["review"], "レビュー：第2回（2026-01-15 05:20 UTC）まで・対応済み 1/2 回", "{all}");
    let page = fs::read_to_string(&out).unwrap();
    assert!(page.contains("<p class=\"meta\">レビュー：第2回"), "{page}");
    assert_fetches_nothing(&page);
    // Not a review history: refused, nothing guessed.
    let all =
        error(program_code("render-minutes.py", &[&fixture("minutes-good.md"), out.to_str().unwrap(), "--history", &fixture("review-round-001.json")], None));
    assert!(all.contains("cpt.artifact-review-history/1"), "{all}");
}

/// minutes-relay, as a timer runs it: with this tree's config and state, and none of the
/// caller's session variables.
fn relay(t: &T, args: &[&str], stdin: &str) -> (Option<i32>, Value, String) {
    use std::io::Write;
    let mut c = Command::new("python3");
    c.arg(kit_dir().join("bin/minutes-relay.py")).args(args);
    for v in ["CPT_SESSION", "CPT_RUN", "CPT_ROOT", "CPT_ROLE", "CPT_AGENT_HOME"] {
        c.env_remove(v);
    }
    let mut c = c
        .env("HOME", &t.base)
        .env("CPT_CONFIG_DIR", &t.config)
        .env("CPT_STATE_DIR", &t.state)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let o = c.wait_with_output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    (o.status.code(), serde_json::from_str(&out).unwrap_or(Value::Null), format!("{out}{}", String::from_utf8_lossy(&o.stderr)))
}

#[test]
fn minutes_relay_hands_a_finished_transcript_to_the_minutes_once_and_leaves_one_still_recorded() {
    let t = T::new();
    let (k, _) = cpt::kit::load(&kit_dir()).unwrap();
    fs::write(t.root.join("b/.label.toml"), format!("compartment = \"example-co\"\n{}", k.request.label.unwrap())).unwrap();
    for d in ["inbox/transcripts", "inbox/materials"] {
        fs::create_dir_all(t.root.join("b").join(d)).unwrap();
    }
    let voice = t.base.join("voice");
    fs::create_dir_all(&voice).unwrap();
    for (name, text) in [
        ("weekly-1-transcript.ja.md", "[10:00:01] mic: えー、始めます\n"),
        ("weekly-1-transcript.ja.clean.md", "[10:00:01] mic: 始めます\n"),
        ("weekly-1-transcript.en.md", "[10:00:01] mic: Let's begin\n"),
        ("weekly-1-transcript.en.clean.md", "[10:00:01] mic: Let's begin\n"),
    ] {
        fs::write(voice.join(name), text).unwrap();
    }
    let files = json!({
        "ja": {"raw": "weekly-1-transcript.ja.md", "clean": "weekly-1-transcript.ja.clean.md"},
        "en": {"raw": "weekly-1-transcript.en.md", "clean": "weekly-1-transcript.en.clean.md"},
    });
    let tick = json!({"schema": "cpt.meeting-tick/1", "live": true, "items": [
        {"event": "weekly-1", "status": "transcribe-eligible", "transcript": {"schema": "cpt.meeting-transcript-progress/1", "event": "weekly-1", "complete": true, "files": files}},
        {"event": "standup-2", "status": "recorded", "adhoc": true, "transcript": {"schema": "cpt.meeting-transcript-progress/1", "event": "standup-2", "complete": false}},
        {"event": "later-3", "status": "outside-calendar-window"},
        // Voice finished a recording whose capture failed: no segment, nothing to write up.
        {"event": "failed-4", "status": "up-to-date", "adhoc": true, "transcript": {"schema": "cpt.meeting-transcript-progress/1", "event": "failed-4", "complete": true,
            "files": {"ja": {"raw": "weekly-1-transcript.ja.md", "clean": "weekly-1-transcript.ja.clean.md", "segments": 0}}}},
    ]})
    .to_string();
    let cpt_exe = env!("CARGO_BIN_EXE_cpt");
    let (folder, transcripts, state) = (t.root.join("b"), voice.clone(), t.base.join("relay-state.json"));
    let args = [
        "handoff",
        cpt_exe,
        "--folder",
        folder.to_str().unwrap(),
        "--compartment",
        "example-co",
        "--transcripts",
        transcripts.to_str().unwrap(),
        "--state",
        state.to_str().unwrap(),
    ];
    let (code, v, all) = relay(&t, &args, &tick);
    assert_eq!(code, Some(0), "{all}");
    let status = |v: &Value, e: &str| v["items"].as_array().unwrap().iter().find(|i| i["event"] == e).map(|i| i["status"].clone());
    assert_eq!(status(&v, "weekly-1"), Some(json!("handed")), "{all}");
    assert_eq!(status(&v, "standup-2"), Some(json!("waiting")), "{all}");
    assert_eq!(status(&v, "later-3"), None, "a meeting with no transcript yet is not listed: {all}");
    assert_eq!(status(&v, "failed-4"), Some(json!("empty")), "{all}");
    assert!(!t.root.join("b/inbox/transcripts/failed-4.md").exists(), "an empty recording does not reach the minutes: {all}");
    // The cleaned Japanese transcript opens the minutes; the rest are materials it cites.
    let inbox = t.root.join("b/inbox");
    assert_eq!(fs::read_to_string(inbox.join("transcripts/weekly-1.md")).unwrap(), "[10:00:01] mic: 始めます\n");
    for name in ["weekly-1--transcript.ja.md", "weekly-1--transcript.en.md", "weekly-1--transcript.en.clean.md"] {
        assert!(inbox.join("materials").join(name).is_file(), "{name}: {all}");
    }
    assert!(!inbox.join("materials/weekly-1--transcript.ja.clean.md").exists());
    // Recovery must not mistake unrelated contents under the same name for a delivery.
    fs::remove_file(&state).unwrap();
    let existing = inbox.join("transcripts/weekly-1.md");
    let original = fs::read(&existing).unwrap();
    fs::write(&existing, "different transcript").unwrap();
    let (code, v, all) = relay(&t, &args, &tick);
    assert_eq!((code, status(&v, "weekly-1")), (Some(1), Some(json!("not-handed"))), "{all}");
    assert!(!state.exists());
    fs::write(&existing, original).unwrap();
    let (code, v, all) = relay(&t, &args, &tick);
    assert_eq!((code, status(&v, "weekly-1")), (Some(0), Some(json!("handed"))), "{all}");
    // Handed once: the next tick, even with the inbox item gone, hands nothing again.
    fs::remove_file(inbox.join("transcripts/weekly-1.md")).unwrap();
    let (code, v, all) = relay(&t, &args, &tick);
    assert_eq!((code, status(&v, "weekly-1")), (Some(0), Some(json!("already-handed"))), "{all}");
    assert!(!inbox.join("transcripts/weekly-1.md").exists(), "{all}");

    // A name the tick gives that is not a plain file name in Voice's folder is not read.
    let bad = json!({"schema": "cpt.meeting-tick/1", "live": true, "items": [
        {"event": "weekly-4", "status": "transcribe-eligible", "transcript": {"status": "already-transcribed", "files": {"ja": {"raw": "../secret.md", "clean": "x.md"}}}},
    ]})
    .to_string();
    let (code, v, all) = relay(&t, &args, &bad);
    assert_eq!((code, status(&v, "weekly-4")), (Some(1), Some(json!("not-handed"))), "{all}");
    assert!(fs::read_dir(inbox.join("transcripts")).unwrap().next().is_none(), "{all}");
    // What is not a meeting-tick report is an error, not a finding.
    error(relay(&t, &args, "{\"schema\":\"cpt.capture-audio/1\"}"));
    error(relay(&t, &["health", cpt_exe, "--folder", folder.to_str().unwrap(), "--event", "../x"], ""));
}

#[test]
fn a_minutes_decision_goes_to_the_ledger_only_as_a_proposal_and_one_issue_per_row() {
    let t = T::new();
    let c = cpt::CompartmentId::new("example-co").unwrap();
    // The format names the ledger case; cpt takes it as a definition and shows it.
    let example = fs::read_to_string(kit_dir().join("examples/minutes-format.toml")).unwrap();
    cpt::defs::put(&t.root, &c, &example.replace("# decision_case", "decision_case"), cpt::defs::Put::Add, "person:me").unwrap();
    let (ok, v, all) = t.cpt(&["def", "show", "example-co", "cpt.minutes-format/1", "default"]);
    assert!(ok && v["content"]["decision_case"] == "req-aoba", "{all}");
    let skill = fs::read_to_string(kit_dir().join("skills/minutes-writer/SKILL.md")).unwrap();
    assert!(skill.contains("decision_case") && skill.contains("propose_decision") && skill.contains("minutes:<sid>#<row>"));
    // The writer (a session) raises one issue per minutes row, proposes, and cannot decide.
    let p = cpt::work::Place { compartment: c, dir: t.root.join("b"), root: t.root.clone() };
    let row = Some("minutes:m-0115#1");
    let i = cpt::ledger::raise(&p, "req-aoba", "試行の対象", None, row, "agent:w1", Default::default()).unwrap();
    assert!(cpt::ledger::raise(&p, "req-aoba", "試行の対象", None, row, "agent:w1", Default::default()).is_err(), "a reworked minutes raises no second issue");
    cpt::ledger::propose(&p, "req-aoba", &i, json!("社内の3チーム"), Some("work/minutes/m-0115.md [10:12]"), "agent:w1", Default::default()).unwrap();
    let d = cpt::ledger::Decide {
        value: json!("社内の3チーム"),
        options: None,
        decided_by: cpt::ledger::Actor::parse("person:yamada", None).unwrap(),
        decided_at: "2026-01-15".into(),
        via: None,
        evidence: vec![],
        supersedes: None,
        change: None,
        reason: None,
    };
    let err = cpt::ledger::decide(&p, &cpt::ledger::Policy::default(), "req-aoba", &i, d, "agent:w1").unwrap_err();
    assert!(err.contains("person"), "{err}");
}
