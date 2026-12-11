//! Revocable invocations of continuous audio I/O: begun for one bounded slot, checked by the
//! same tuple, ended without waiting for the client, and never a permission of their own.
#![cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "support/media.rs"]
mod media;
use media::*;
use serde_json::Value;
use std::time::{Duration, Instant};

fn fixture() -> (T, String) {
    let t = T::new(false);
    let now = cpt::clock::now_unix();
    t.w(
        &t.root.join("company-a/.label.toml"),
        "compartment = \"company-a\"\nallow = [\"audio.example\"]\n[intake.cal]\nkind = \"drop\"\n[intake.cal.agenda]\nzone = \"+00:00\"\n",
    );
    t.w(
        &t.config.join("ext/media.toml"),
        &format!(
            "folder = \"{}\"\nffmpeg = \"{}\"\noutput = \"work/meetings\"\nsegment_seconds = 60\nmicrophone = {{ uid = \"mic\" }}\nloopback = {{ uid = \"loop\" }}\n\n[[grants]]\nevent = \"pilot\"\nstart_unix = {}\nend_unix = {}\nstream = true\nplayback = true\ndestinations = [\"audio.example\"]\nreplay_files = [\"work/meetings/replay.wav\", \"work/meetings/other.wav\"]\n\n[cpt]\nscopes = [\"company-a\"]\n",
            t.root.join("company-a").display(),
            t.ffmpeg.display(),
            now - 1,
            now + 600,
        ),
    );
    cpt::ext::accept(Some(&t.root), &t.config, &t.state, "person:test").unwrap();
    let (ok, _, err) = t.cpt(&["capture-audio", "select", "pilot", "uid:mic", "uid:loop"], true);
    assert!(ok, "{err}");
    t.w(&t.root.join("company-a/work/meetings/replay.wav"), "not really a wav: authorization does not read it");
    t.w(&t.root.join("company-a/work/meetings/other.wav"), "another authorized replay");
    (t, "pilot".to_owned())
}

fn begin(t: &T, event: &str) -> Value {
    let (ok, v, err) = t.cpt(&["capture-audio", "begin-stream", event, "--to", "audio.example"], false);
    assert!(ok, "{err}");
    assert_eq!((v["authorized"].as_bool(), v["invocation"].is_string()), (Some(true), true), "{v}");
    v
}

fn check(t: &T, event: &str, invocation: &str) -> (bool, Value, String) {
    t.cpt(&["capture-audio", "check-stream", event, "--to", "audio.example", "--invocation", invocation], false)
}

#[test]
fn a_live_invocation_is_begun_checked_and_ended() {
    let (t, event) = fixture();
    let v = begin(&t, &event);
    let invocation = v["invocation"].as_str().unwrap();
    let (ok, again, err) = check(&t, &event, invocation);
    assert!(ok, "{err}");
    assert_eq!(again["invocation"], invocation);
    assert_eq!((&again["slot"], &again["expires"], &again["registration_sha256"]), (&v["slot"], &v["expires"], &v["registration_sha256"]));

    let (ok, ended, err) = t.cpt(&["capture-audio", "end-io", invocation], false);
    assert!(ok, "{err}");
    assert_eq!((ended["invocation"].as_str(), ended["status"].as_str()), (Some(invocation), Some("ended")), "{ended}");
    let (ok, _, err) = check(&t, &event, invocation);
    assert!(!ok && err.contains("capture invocation ended or expired"), "{err}");
    // Ending is narrowing, so repeating it is not a failure while the bounded record remains.
    let (ok, again, err) = t.cpt(&["capture-audio", "end-io", invocation], false);
    assert!(ok && again["status"] == "ended", "{err}{again}");

    let log = t.log();
    assert!(log.iter().any(|row| row["event"] == "capture-io-begin" && row["invocation"] == invocation));
    assert!(log.iter().any(|row| row["event"] == "capture-io-end" && row["invocation"] == invocation));
}

#[test]
fn an_invocation_does_not_fit_another_event_operation_or_authorization_tuple() {
    let (t, event) = fixture();
    let v = begin(&t, &event);
    let invocation = v["invocation"].as_str().unwrap();
    let (ok, _, err) = t.cpt(&["capture-audio", "check-stream", "other", "--to", "audio.example", "--invocation", invocation], false);
    assert!(!ok && err.contains("no recording grant"), "{err}");

    // A replay invocation is not live device I/O, even for the same event and destination.
    let replay = t.root.join("company-a/work/meetings/replay.wav");
    let replay = replay.to_str().unwrap();
    let (ok, v2, err) = t.cpt(&["capture-audio", "begin-replay", &event, "--to", "audio.example", "--file", replay], false);
    assert!(ok, "{err}");
    let replay_invocation = v2["invocation"].as_str().unwrap();
    let (ok, _, err) = check(&t, &event, replay_invocation);
    assert!(!ok && err.contains("does not match"), "{err}");

    // A replay invocation also names its one authorized file, not every file the event allows.
    let other = t.root.join("company-a/work/meetings/other.wav");
    let other = other.to_str().unwrap();
    let (ok, _, err) = t.cpt(&["capture-audio", "check-replay", &event, "--to", "audio.example", "--file", other, "--invocation", replay_invocation], false);
    assert!(!ok && err.contains("does not match"), "{err}");

    // The slot, expiry and registration are part of the invocation, not only CLI input.
    let mut shifted = invocation.to_owned();
    shifted.replace_range(..2, if shifted.starts_with("00") { "01" } else { "00" });
    let (ok, _, err) = check(&t, &event, &shifted);
    assert!(!ok && (err.contains("invalid capture invocation") || err.contains("no such capture invocation")), "{err}");
}

#[test]
fn a_continuous_command_rejects_an_ended_invocation_before_opening_the_device() {
    let (t, event) = fixture();
    let v = begin(&t, &event);
    let invocation = v["invocation"].as_str().unwrap().to_owned();
    let slot = v["slot"].as_i64().unwrap().to_string();
    let expires = v["expires"].as_i64().unwrap().to_string();
    let registration = v["registration_sha256"].as_str().unwrap().to_owned();
    let (ok, _, err) = t.cpt(&["capture-audio", "end-io", &invocation], false);
    assert!(ok, "{err}");

    let args = ["capture-audio", "stream", &event, "--to", "audio.example", "--authorization", &slot, &expires, &registration, &invocation];
    let out = t.command(&args, false).output().unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("capture invocation ended or expired"), "{err}");
}

#[test]
fn ending_an_invocation_stops_a_stream_while_the_device_is_open() {
    let (t, event) = fixture();
    let v = begin(&t, &event);
    let invocation = v["invocation"].as_str().unwrap().to_owned();
    let slot = v["slot"].as_i64().unwrap().to_string();
    let expires = v["expires"].as_i64().unwrap().to_string();
    let registration = v["registration_sha256"].as_str().unwrap().to_owned();
    // The stand-in backend opens and then runs on without giving PCM, so the test controls
    // when the invocation ends instead of racing a fast finite input.
    t.w(&t.ffmpeg.with_file_name("slow"), "");
    let args = ["capture-audio", "stream", &event, "--to", "audio.example", "--authorization", &slot, &expires, &registration, &invocation];
    let mut child = t.command(&args, false).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while t.rows("capture-audio-stream-start") == 0 {
        assert!(Instant::now() < deadline, "the stream never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(150));
    assert!(child.try_wait().unwrap().is_none(), "the slow backend ended before the test ended its invocation");
    let (ok, _, err) = t.cpt(&["capture-audio", "end-io", &invocation], false);
    assert!(ok, "{err}");

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "ending the invocation did not stop the stream");
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("capture authorization expired or was revoked"), "{err}");
}

#[test]
fn a_replay_invocation_is_begun_checked_and_ended() {
    let (t, event) = fixture();
    let replay = t.root.join("company-a/work/meetings/replay.wav");
    let replay = replay.to_str().unwrap();
    let (ok, v, err) = t.cpt(&["capture-audio", "begin-replay", &event, "--to", "audio.example", "--file", replay], false);
    assert!(ok, "{err}");
    let invocation = v["invocation"].as_str().unwrap();
    assert_eq!(
        v["expires"].as_i64().unwrap() - v["slot"].as_i64().unwrap(),
        601,
        "the replay invocation covers the whole grant, not one 60-second segment: {v}"
    );
    let (ok, again, err) = t.cpt(&["capture-audio", "check-replay", &event, "--to", "audio.example", "--file", replay, "--invocation", invocation], false);
    assert!(ok && again["invocation"] == invocation, "{err}{again}");
    let (ok, _, err) = t.cpt(&["capture-audio", "end-io", invocation], false);
    assert!(ok, "{err}");
    let (ok, _, err) = t.cpt(&["capture-audio", "check-replay", &event, "--to", "audio.example", "--file", replay, "--invocation", invocation], false);
    assert!(!ok && err.contains("capture invocation ended or expired"), "{err}");
    assert!(t.log().iter().any(|row| row["event"] == "capture-replay-start" && row["invocation"] == invocation));
}
