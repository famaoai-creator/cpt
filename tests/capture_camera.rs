//! End-to-end tests for multi-compartment `ext/media.toml`, symmetric `cpt capture-camera`
//! commands (`status`, `probe --device`, `start`, `recordings`, `capture`, `snapshot`,
//! `stop`, `done`, `evidence`), default camera fallback, and the unified camera lock.
#![cfg(any(target_os = "macos", target_os = "linux"))]
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
#[path = "support/tree.rs"]
mod tree;

/// Stand-in camera backend compatible with both AVFoundation (macOS) and Pulse/V4L2 (Linux)
/// inventory parsing, outputting `frame.jpg` on stdout for single-frame requests.
const FAKE_MEDIA: &str = r#"#!/bin/sh
dir=$(dirname "$0")
for arg in "$@"; do
  case "$arg" in
    -list_devices)
      printf '[av] AVFoundation video devices:\n[av] [0] Studio Cam  [uid:cam-studio]\n[av] [1] Desk Cam  [uid:cam-desk]\n[av] AVFoundation audio devices:\n' >&2
      exit 1
      ;;
    -sources)
      printf 'Auto-detected sources for video4linux2,v4l2:\n* /dev/video0 [Studio Cam]\n  /dev/video1 [Desk Cam]\n'
      exit 0
      ;;
  esac
done
cat "$dir/frame.jpg"
"#;

fn jpeg(rising: bool) -> Vec<u8> {
    let img = image::GrayImage::from_fn(64, 48, |x, _| image::Luma([if rising { (x * 4) as u8 } else { 255 - (x * 4) as u8 }]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

fn default_cam_selector() -> &'static str {
    if cfg!(target_os = "macos") {
        "uid:cam-studio"
    } else {
        "uid:/dev/video0"
    }
}

fn desk_cam_selector() -> &'static str {
    if cfg!(target_os = "macos") {
        "uid:cam-desk"
    } else {
        "uid:/dev/video1"
    }
}

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: PathBuf,
    bin: PathBuf,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let e = Self { root: base.join("work"), state: base.join("state"), config: base.join("config"), bin: base.join("bin"), _tmp: tmp };
        e.write(&e.root.join(cpt::ROOT_FILE), "");
        for comp in ["company-a", "company-b"] {
            e.write(&e.root.join(format!("{comp}/.label.toml")), &format!("compartment = \"{comp}\"\nallow = []\n"));
            fs::create_dir_all(e.root.join(format!("{comp}/work/clips"))).unwrap();
        }
        e.write_bytes(&e.bin.join("frame.jpg"), &jpeg(true));
        let backend = e.bin.join("fake-media");
        e.write(&backend, FAKE_MEDIA);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&backend, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::create_dir_all(e.config.join("ext")).unwrap();
        // Allow camera capture rules naming <compartment>/camera for non-TTY calls in tests.
        e.write(
            &e.config.join("autonomy.toml"),
            "owner = \"test-owner\"\n\n\
             [[rule]]\ndecision = \"capture\"\ncompartment = \"company-a\"\nsource = \"company-a/camera\"\nmode = \"live\"\n\n\
             [[rule]]\ndecision = \"capture\"\ncompartment = \"company-a\"\nmode = \"live\"\n\n\
             [[rule]]\ndecision = \"capture\"\ncompartment = \"company-b\"\nsource = \"company-b/camera\"\nmode = \"live\"\n",
        );
        e
    }

    fn write(&self, path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn write_bytes(&self, path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn accept(&self) {
        cpt::ext::accept(Some(&self.root), &self.config, &self.state, "person:test").unwrap();
    }

    fn write_media(&self, text: &str) {
        self.write(&self.config.join("ext/media.toml"), text);
        self.accept();
    }

    fn run(&self, comp: &str, args: &[&str]) -> (i32, Value, String) {
        let mut cmd = tree::cpt();
        cmd.args(args)
            .current_dir(self.root.join(comp))
            .env_remove("CPT_RUN")
            .env("CPT_CONFIG_DIR", &self.config)
            .env("CPT_STATE_DIR", &self.state)
            .stdin(Stdio::null());
        let out = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        let json = serde_json::from_str(&stdout).unwrap_or(Value::Null);
        (out.status.code().unwrap_or(-1), json, stderr)
    }

    fn ok(&self, comp: &str, args: &[&str]) -> Value {
        let (code, v, err) = self.run(comp, args);
        assert_eq!(code, 0, "args={args:?} comp={comp} stderr={err} out={v}");
        v
    }
}

#[test]
fn multi_compartment_camera_workflow_and_unified_lock() {
    let e = Env::new();
    let backend = e.bin.join("fake-media");
    let dir_a = e.root.join("company-a");
    let dir_b = e.root.join("company-b");
    let def_cam = default_cam_selector();
    let desk_cam = desk_cam_selector();
    let now = cpt::clock::now_unix();

    let media = format!(
        "ffmpeg = \"{backend}\"\n\
         camera_fps = 30\n\
         video_preset = \"720p\"\n\
         video_fps = 15\n\
         camera = {{ uid = \"{uid}\" }}\n\
         [compartments.company-a]\n\
         folder = \"{dir_a}\"\n\
         output = \"work/clips\"\n\
         segment_seconds = 60\n\
         adhoc_camera_minutes = 15\n\
         adhoc_camera_video = true\n\
         [compartments.company-a.camera_snapshot]\n\
         interval_seconds = 10\n\
         dedupe_distance = 4\n\
         still_max_width = 640\n\
         [[compartments.company-a.grants]]\n\
         event = \"ev-a\"\n\
         start_unix = {start}\n\
         end_unix = {end}\n\
         camera = true\n\
         camera_video = true\n\
         [compartments.company-b]\n\
         folder = \"{dir_b}\"\n\
         output = \"work/clips\"\n\
         segment_seconds = 60\n\
         grants = []\n\
         [cpt]\n\
         scopes = [\"company-a\", \"company-b\"]\n",
        backend = backend.display(),
        uid = def_cam.strip_prefix("uid:").unwrap(),
        dir_a = dir_a.display(),
        dir_b = dir_b.display(),
        start = now - 60,
        end = now + 3600,
    );
    e.write_media(&media);

    // Status works without opening the camera.
    let status = e.ok("company-a", &["capture-camera", "status", "ev-a"]);
    assert_eq!(status["compartment"], "company-a");
    assert_eq!(status["default_camera"], def_cam);
    assert_eq!(status["video_preset"], "720p");
    assert_eq!(status["video_fps"], 15);
    assert!(status["camera_lock_holder"].is_null());
    assert_eq!(status["active_grants"].as_array().unwrap().len(), 1);

    // Probe --device returns dimensions and saves nothing.
    let probe = e.ok("company-a", &["capture-camera", "probe", "--device", def_cam]);
    assert_eq!(probe["status"], "ready");
    assert_eq!(probe["width"], 64);
    assert_eq!(probe["height"], 48);
    assert_eq!(probe["selector"], def_cam);

    // Select a camera for ev-a in company-a.
    let sel_a = e.ok("company-a", &["capture-camera", "select", "ev-a", desk_cam]);
    assert_eq!(sel_a["status"], "selected");

    // Editing compartment B must NOT invalidate compartment A's selection.
    let media_b_edited = media.replace("segment_seconds = 60\ngrants = []", "segment_seconds = 120\ngrants = []");
    assert_ne!(media, media_b_edited);
    e.write_media(&media_b_edited);
    let status_after_b = e.ok("company-a", &["capture-camera", "status", "ev-a"]);
    assert_eq!(status_after_b["selected_camera"], desk_cam, "editing company-b must keep company-a selection");

    // Editing shared camera_fps MUST invalidate compartment A's selection.
    let media_shared_edited = media_b_edited.replace("camera_fps = 30", "camera_fps = 24");
    e.write_media(&media_shared_edited);
    let status_after_shared = e.ok("company-a", &["capture-camera", "status", "ev-a"]);
    assert!(status_after_shared["selected_camera"].is_null(), "editing shared camera_fps must invalidate selection");

    // Stale explicit selection fails closed (never silently switches to a different camera).
    let (code, _, err) = e.run("company-a", &["capture-camera", "capture", "ev-a"]);
    assert_ne!(code, 0);
    assert!(err.contains("select the devices again"), "{err}");

    // Ad hoc camera session with NO explicit selection uses default camera fallback.
    let started = e.ok("company-a", &["capture-camera", "start", "adhoc-cam-1", "--minutes", "5", "--video"]);
    assert_eq!(started["media"], "camera");
    assert_eq!(started["video"], true);
    let recs = e.ok("company-a", &["capture-camera", "recordings"]);
    assert_eq!(recs["items"][0]["event"], "adhoc-cam-1");
    assert_eq!(recs["items"][0]["running"], true);

    let cap = e.ok("company-a", &["capture-camera", "capture", "adhoc-cam-1"]);
    assert_eq!(cap["status"], "recorded");
    assert_eq!(cap["selector"], def_cam);
    assert_eq!(cap["width"], 64);
    assert_eq!(cap["height"], 48);

    let done = e.ok("company-a", &["capture-camera", "done", "adhoc-cam-1"]);
    assert_eq!(done["status"], "done");

    let ev = e.ok("company-a", &["capture-camera", "evidence", "adhoc-cam-1"]);
    assert_eq!(ev["cameras"]["kept"], 1);
    assert_eq!(ev["ended"], true);

    // Separate ad hoc camera session tests snapshot recording & same-slot dedupe deterministically.
    e.ok("company-a", &["capture-camera", "start", "adhoc-cam-2", "--minutes", "5"]);
    let snap = e.ok("company-a", &["capture-camera", "snapshot", "adhoc-cam-2"]);
    assert_eq!(snap["status"], "recorded");
    assert_eq!(snap["width"], 64);
    let snap2 = e.ok("company-a", &["capture-camera", "snapshot", "adhoc-cam-2"]);
    assert_eq!(snap2["status"], "already-taken");
    let done2 = e.ok("company-a", &["capture-camera", "done", "adhoc-cam-2"]);
    assert_eq!(done2["status"], "done");
    let ev2 = e.ok("company-a", &["capture-camera", "evidence", "adhoc-cam-2"]);
    assert_eq!(ev2["cameras"]["kept"], 1);
    assert_eq!(ev2["ended"], true);

    // Company-b cannot start ad hoc camera because it did not set adhoc_camera_minutes.
    let (code, _, err) = e.run("company-b", &["capture-camera", "start", "adhoc-b"]);
    assert_ne!(code, 0);
    assert!(err.contains("adhoc_camera_minutes"), "{err}");

    // Unified camera lock: holding device/camera.lock blocks capture-camera and shows holder in status.
    let guard = cpt::device::lock_with(&e.state, "camera", "company-b (cpt device capture cam)").unwrap();
    let busy_status = e.ok("company-a", &["capture-camera", "status", "ev-a"]);
    assert_eq!(busy_status["camera_lock_holder"], "company-b (cpt device capture cam)");
    let busy_probe = e.ok("company-a", &["capture-camera", "probe", "--device", def_cam]);
    assert_eq!(busy_probe["status"], "busy");
    assert_eq!(busy_probe["holder"], "company-b (cpt device capture cam)");
    drop(guard);

    // Mixing top-level folder and [compartments] is rejected.
    e.write_media(&format!("folder = \"{}\"\n{media_shared_edited}", dir_a.display()));
    let (code, _, err) = e.run("company-a", &["capture-camera", "status"]);
    assert_ne!(code, 0);
    assert!(err.contains("not both"), "{err}");
}

#[test]
fn camera_review_hardening_invariants() {
    let e = Env::new();
    let backend = e.bin.join("fake-media");
    let dir_a = e.root.join("company-a");
    let def_cam = default_cam_selector();
    let now = cpt::clock::now_unix();

    let media_with_video = format!(
        "ffmpeg = \"{backend}\"\n\
         camera = {{ uid = \"{uid}\" }}\n\
         [compartments.company-a]\n\
         folder = \"{dir_a}\"\n\
         output = \"work/clips\"\n\
         segment_seconds = 60\n\
         adhoc_camera_minutes = 15\n\
         adhoc_camera_video = true\n\
         [[compartments.company-a.grants]]\n\
         event = \"ev-grant-stop\"\n\
         start_unix = {start}\n\
         end_unix = {end}\n\
         camera = true\n\
         camera_video = true\n\
         [cpt]\n\
         scopes = [\"company-a\"]\n",
        backend = backend.display(),
        uid = def_cam.strip_prefix("uid:").unwrap(),
        dir_a = dir_a.display(),
        start = now - 60,
        end = now + 3600,
    );
    e.write_media(&media_with_video);

    // Flag-first argument order (as generated by Console Action::Person).
    let s1 = e.ok("company-a", &["capture-camera", "start", "--video", "--minutes", "5", "ev-flag-first"]);
    assert_eq!(s1["media"], "camera");
    assert_eq!(s1["video"], true);

    // Revoke adhoc_camera_video mid-session: record MUST fail, still capture continues to work.
    let media_video_revoked = media_with_video.replace("adhoc_camera_video = true", "adhoc_camera_video = false");
    e.write_media(&media_video_revoked);
    let (code, _, err) = e.run("company-a", &["capture-camera", "record", "ev-flag-first", "--seconds", "2"]);
    assert_ne!(code, 0);
    assert!(err.contains("adhoc_camera_video"), "{err}");
    let cap = e.ok("company-a", &["capture-camera", "capture", "ev-flag-first"]);
    assert_eq!(cap["status"], "recorded");
    let ev = e.ok("company-a", &["capture-camera", "evidence", "ev-flag-first"]);
    assert_eq!(ev["artifacts"][0]["width"], 64);
    assert_eq!(ev["artifacts"][0]["height"], 48);
    e.ok("company-a", &["capture-camera", "done", "ev-flag-first"]);

    // Flag-first without --video also works.
    let s2 = e.ok("company-a", &["capture-camera", "start", "--minutes", "5", "ev-still-first"]);
    assert_eq!(s2["video"], false);
    e.ok("company-a", &["capture-camera", "done", "ev-still-first"]);

    // Stopping a grant moves it from active_grants to recent_grants.
    e.ok("company-a", &["capture-camera", "stop", "ev-grant-stop"]);
    let st = e.ok("company-a", &["capture-camera", "status"]);
    assert!(st["active_grants"].as_array().unwrap().is_empty(), "stopped grant must leave active_grants: {st}");
    assert_eq!(st["recent_grants"][0]["event"], "ev-grant-stop");
    assert_eq!(st["recent_grants"][0]["stopped"], true);

    // Empty selector table is rejected eagerly on load.
    let bad_sel = media_video_revoked.replace(&format!("uid = \"{}\"", def_cam.strip_prefix("uid:").unwrap()), "");
    e.write_media(&bad_sel);
    let (code, _, err) = e.run("company-a", &["capture-camera", "status"]);
    assert_ne!(code, 0);
    assert!(err.contains("selector"), "{err}");
}

#[test]
fn snapshot_region_delta_detects_isoluminant_color_change() {
    let e = Env::new();
    let backend = e.bin.join("fake-media");
    let dir_a = e.root.join("company-a");
    let def_cam = default_cam_selector();
    let media = format!(
        "ffmpeg = \"{backend}\"\n\
         camera = {{ uid = \"{uid}\" }}\n\
         [compartments.company-a]\n\
         folder = \"{dir_a}\"\n\
         output = \"work/clips\"\n\
         segment_seconds = 60\n\
         adhoc_camera_minutes = 15\n\
         grants = []\n\
         [compartments.company-a.camera_snapshot]\n\
         interval_seconds = 10\n\
         dedupe_distance = 4\n\
         region_delta = 0.12\n\
         [cpt]\n\
         scopes = [\"company-a\"]\n",
        backend = backend.display(),
        uid = def_cam.strip_prefix("uid:").unwrap(),
        dir_a = dir_a.display(),
    );
    let encode_rgb = |rgb: [u8; 3]| {
        let img = image::RgbImage::from_fn(64, 48, |_, _| image::Rgb(rgb));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
        out.into_inner()
    };
    e.write_media(&media);
    e.ok("company-a", &["capture-camera", "start", "ev-color", "--minutes", "5"]);

    e.write_bytes(&e.bin.join("frame.jpg"), &encode_rgb([180, 50, 50]));
    let s1 = e.ok("company-a", &["capture-camera", "snapshot", "ev-color"]);
    assert_eq!(s1["status"], "recorded", "{s1}");

    // Advance past the 10s snapshot slot (slots are aligned to the session start), then emit green.
    std::thread::sleep(std::time::Duration::from_secs(11));
    e.write_bytes(&e.bin.join("frame.jpg"), &encode_rgb([50, 180, 50]));
    let s2 = e.ok("company-a", &["capture-camera", "snapshot", "ev-color"]);
    assert_eq!(s2["status"], "recorded", "color shift must not be skipped as unchanged: {s2}");
    e.ok("company-a", &["capture-camera", "done", "ev-color"]);
}
