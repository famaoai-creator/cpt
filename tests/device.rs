//! The person's devices: captured into the personal compartment and routed on to the
//! compartment the person's focus and rules agree on; the whole screen stays.
use cpt::intake::{self, Capture, Compartment, Ctx, Reader, Source};
use cpt::platform::{parse_front_window, FrontWindow, Os, Shot};
use cpt::CompartmentId;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
#[path = "support/tree.rs"]
mod tree;
use tree::Tree as T;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake";

const SELF: &str = r#"personal = true
[intake.screen]
kind = "device"
device = "screen"
[intake.win]
kind = "device"
device = "window"
[[intake.win.route]]
to = "company-a"
field = "/app"
any = ["Figma"]
"#;

const ACCEPTS: &str = r#"[intake.screen-in]
kind = "routed"
from = "self/win"
[recipe.notes]
on = ["screen-in"]
goal = "Write down what {path} shows"
artifact = ["work/notes/{sid}.md"]
"#;

fn tree(labels: &[(&str, &str)]) -> T {
    let t = T::new();
    t.labels(labels);
    t
}

/// A screen whose front window is `app`.
struct Screen(&'static str);

impl Reader for Screen {
    fn read(&self, _c: &Compartment, _s: &Source) -> Result<Value, String> {
        Err("no".into())
    }
    fn capture(&self, s: &Source) -> Result<Capture, String> {
        let device = s.device.as_deref().unwrap();
        let window =
            (device == "window").then(|| FrontWindow { app: self.0.into(), title: "Q3 plan — secret".into(), bounds: Some((0, 0, 10, 10)), id: None });
        let (bytes, ext) = match device {
            "microphone" => (b"RIFF\0\0\0\0WAVEfmt ".to_vec(), "wav"),
            "camera" => (vec![0xFF, 0xD8, 0xFF, 0xE0], "jpg"),
            _ => (PNG.to_vec(), "png"),
        };
        Ok(Capture { bytes, ext, window })
    }
}

impl T {
    fn capture(&self, source: &str, now: i64, app: &'static str) -> intake::Outcome {
        let ctx = Ctx { root: &self.root, state: &self.state, now, force: true };
        intake::capture_now(&ctx, source, &Screen(app)).unwrap()
    }
    fn focus(&self, c: Option<&str>) {
        intake::set_focus(&self.root, &self.state, c.map(|c| CompartmentId::new(c).unwrap()).as_ref(), 1, 7200, "person:test").unwrap();
    }
    fn pngs(&self, c: &str) -> Vec<String> {
        let mut v = Vec::new();
        let Ok(rd) = fs::read_dir(self.root.join(c).join("inbox")) else { return v };
        for d in rd.flatten() {
            for f in fs::read_dir(d.path()).unwrap().flatten() {
                let n = f.file_name().to_string_lossy().into_owned();
                if [".png", ".wav", ".jpg"].iter().any(|e| n.ends_with(e)) {
                    v.push(format!("{}/{n}", d.file_name().to_string_lossy()));
                }
            }
        }
        v
    }
}

#[test]
fn a_window_goes_to_the_focused_compartment_that_accepts_it_and_nowhere_else() {
    let t = tree(&[("self", SELF), ("company-a", ACCEPTS), ("company-b", ACCEPTS), ("company-c", "")]);
    // No focus, no rule: it stays with the person.
    assert_eq!(t.capture("win", 100, "Mail").landed, 1);
    assert_eq!(t.pngs("self").len(), 1);
    // Focus on B: B's inbox, not self's; B's recipe opens a work.
    t.focus(Some("company-b"));
    let o = t.capture("win", 101, "Mail");
    assert_eq!(o.routed.get("company-b"), Some(&1), "{o:?}");
    assert_eq!(t.pngs("company-b").len(), 1);
    assert_eq!(t.pngs("self").len(), 1);
    let w = cpt::work::load(&t.root, &CompartmentId::new("company-b").unwrap()).unwrap();
    assert!(w.values().next().unwrap().goal.starts_with("Write down what inbox/screen-in/"));
    // Beside the picture, what the system said of the window.
    let side = fs::read_dir(t.root.join("company-b/inbox/screen-in")).unwrap().flatten().find(|f| f.path().extension().is_some_and(|e| e == "json")).unwrap();
    let meta: Value = serde_json::from_slice(&fs::read(side.path()).unwrap()).unwrap();
    assert_eq!((meta["app"].clone(), meta["focus"].clone()), (json!("Mail"), json!("company-b")));
    // The focus on B, a rule for A (Figma): they disagree, it stays.
    let o = t.capture("win", 102, "Figma");
    assert_eq!(o.ambiguous, 1);
    assert_eq!(t.pngs("company-a").len(), 0);
    // The rule alone: A.
    t.focus(None);
    assert_eq!(t.capture("win", 103, "Figma").routed.get("company-a"), Some(&1));
    // Focus on C, which does not accept: it stays.
    t.focus(Some("company-c"));
    assert_eq!(t.capture("win", 104, "Mail").refused_routes.get("company-c"), Some(&1));
    assert!(!t.root.join("company-c/inbox").exists());
    // The audit log has where it landed and its hash, not the window's title.
    let all = serde_json::to_string(&cpt::audit::read(&t.root, None, None).unwrap()).unwrap();
    assert!(all.contains("\"event\":\"routed\"") && !all.contains("Q3 plan"));
}

#[test]
fn the_whole_screen_stays_with_the_person_whatever_the_focus() {
    let t = tree(&[("self", SELF), ("company-b", ACCEPTS)]);
    t.focus(Some("company-b"));
    let o = t.capture("screen", 100, "Mail");
    assert!(o.ok && o.landed == 1 && o.routed.is_empty(), "{o:?}");
    assert_eq!(t.pngs("self").len(), 1);
    assert!(t.pngs("company-b").is_empty());
}

#[test]
fn devices_are_captured_on_a_poll_only_when_the_label_says_how_often() {
    let t = tree(&[("self", &SELF.replace("device = \"screen\"", "device = \"screen\"\nevery = \"5m\""))]);
    let poll = |now| intake::poll(&Ctx { root: &t.root, state: &t.state, now, force: false }, None, &Screen("Mail")).unwrap();
    let out = poll(1000);
    assert_eq!(out.len(), 1, "win has no every: not on a poll");
    assert_eq!(out[0].landed, 1);
    assert_eq!(poll(1100)[0].landed, 0, "not due");
    assert_eq!(poll(1300)[0].landed, 1);
}

#[test]
fn focus_and_labels_keep_devices_with_one_person() {
    let t = tree(&[("self", SELF), ("company-b", ACCEPTS)]);
    assert!(intake::set_focus(&t.root, &t.state, Some(&CompartmentId::new("self").unwrap()), 1, 7200, "p").is_err());
    assert!(intake::set_focus(&t.root, &t.state, Some(&CompartmentId::new("nobody").unwrap()), 1, 7200, "p").is_err());
    let parse = |l: &str| cpt::label::Label::parse(&format!("compartment = \"x\"\n{l}"));
    assert!(parse(&SELF.replace("personal = true", "")).unwrap_err().contains("personal compartment"));
    assert!(parse(&SELF.replace("device = \"window\"", "device = \"camera\"")).is_err());
    assert!(parse(&SELF.replace("[intake.win]\nkind = \"device\"\ndevice = \"window\"", "[intake.win]\nkind = \"device\"\ndevice = \"screen\""))
        .unwrap_err()
        .contains("whole screen"));
    assert!(parse("[intake.d]\nkind = \"drop\"\ndevice = \"screen\"\n").is_err());
    // Two personal compartments: captures fail rather than pick one.
    fs::write(t.root.join("company-b/.label.toml"), format!("compartment = \"company-b\"\npersonal = true\n{ACCEPTS}")).unwrap();
    let ctx = Ctx { root: &t.root, state: &t.state, now: 1, force: true };
    let all = intake::compartments(&t.root).unwrap();
    assert_eq!(all.iter().filter(|c| c.label.personal).count(), 2);
    let o = intake::poll(&ctx, Some(&CompartmentId::new("self").unwrap()), &Screen("Mail")).unwrap();
    assert!(o.iter().all(|o| o.error.as_deref().is_some_and(|e| e.contains("one compartment collects"))), "{o:?}");
}

#[test]
fn each_os_sees_its_screen_its_own_way() {
    let mac = parse_front_window(Os::Darwin, "Google Chrome\tB社 — Inbox\t-20,25,1440,900\n").unwrap();
    assert_eq!((mac.app.as_str(), mac.title.as_str(), mac.bounds), ("Google Chrome", "B社 — Inbox", Some((-20, 25, 1440, 900))));
    assert!(parse_front_window(Os::Darwin, "Finder\t\t0,0,0,0").is_err());
    assert!(parse_front_window(Os::Darwin, "").is_err());
    let x = parse_front_window(Os::Linux, "firefox\ta\ttab\t41943047\n").unwrap();
    assert_eq!((x.app.as_str(), x.title.as_str(), x.id.as_deref()), ("firefox", "a\ttab", Some("41943047")));
    assert!(parse_front_window(Os::Linux, "x\ty\t1; rm -rf ~").is_err());
    // The built-in backend of each system builds the command from what the probe said.
    let out = Path::new("/tmp/c.png");
    let plan = |id: &str, shot: &Shot, out: &Path| cpt::seam::builtins().into_iter().find(|b| b.id == id).unwrap().plan(&cpt::seam::Req::Shot(shot), out);
    assert_eq!(plan("macos-window", &Shot::Window(mac), out).unwrap(), vec!["screencapture", "-x", "-t", "png", "-R-20,25,1440,900", "/tmp/c.png"]);
    assert_eq!(plan("x11-window", &Shot::Window(x), out).unwrap(), vec!["import", "-window", "41943047", "/tmp/c.png"]);
    assert_eq!(plan("x11-import", &Shot::Screen, out).unwrap(), vec!["import", "-window", "root", "/tmp/c.png"]);
    assert!(plan("windows-gdi", &Shot::Screen, out).unwrap()[4].contains("CopyFromScreen"));
    assert!(plan("windows-gdi", &Shot::Screen, Path::new("C:/it's.png")).is_err());
    let probe = |id: &str| cpt::seam::builtins().into_iter().find(|b| b.id == id).unwrap().plan(&cpt::seam::Req::Probe, out);
    assert!(probe("windows-gdi").is_err());
    assert_eq!(probe("macos-window").unwrap()[0], "osascript");
}

#[test]
fn the_commands_are_the_persons() {
    let t = tree(&[("self", SELF), ("company-b", ACCEPTS)]);
    let cpt = |args: &[&str], session: Option<&str>| {
        let mut c = tree::cpt();
        c.args(args).current_dir(&t.root).env("CPT_STATE_DIR", &t.state);
        if let Some(s) = session {
            c.env("CPT_SESSION", s);
        }
        c.output().unwrap()
    };
    assert!(!cpt(&["focus", "company-b"], Some("company-b")).status.success());
    assert!(!cpt(&["device", "capture", "win"], Some("self")).status.success());
    // Without a terminal, capturing is refused too (a person asks for it).
    assert!(String::from_utf8_lossy(&cpt(&["device", "capture", "win"], None).stderr).contains("for a person"));
    let o = cpt(&["focus", "company-b"], None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&cpt(&["device", "status"], None).stdout).unwrap();
    assert_eq!((v["personal"].clone(), v["focus"]["compartment"].clone()), (json!(["self"]), json!("company-b")));
    assert!(v["sources"].as_array().unwrap().iter().any(|s| s["source"] == "screen-in" && s["armed"] == true));
    let v: Value = serde_json::from_slice(&cpt(&["device", "list"], None).stdout).unwrap();
    // screen, window, app-window (a meeting's window, in front or not), microphone, camera, speaker.
    assert_eq!(v["items"].as_array().unwrap().len(), 6);
}

const MIC: &str = r#"personal = true
[intake.mic]
kind = "device"
device = "microphone"
seconds = 5
[intake.cam]
kind = "device"
device = "camera"
input = "1"
[lend]
speaker = ["company-b"]
"#;

const MIC_IN: &str = r#"devices = ["speaker"]
[intake.voice]
kind = "routed"
from = "self/mic"
[intake.photo]
kind = "routed"
from = "self/cam"
"#;

#[test]
fn a_recording_and_a_photo_go_where_the_person_focuses() {
    let t = tree(&[("self", MIC), ("company-b", MIC_IN)]);
    assert_eq!(t.capture("mic", 100, "-").landed, 1);
    let got = t.pngs("self");
    assert!(got.len() == 1 && got[0].starts_with("mic/mic-100-") && got[0].ends_with(".wav"), "{got:?}");
    t.focus(Some("company-b"));
    assert_eq!(t.capture("mic", 101, "-").routed.get("company-b"), Some(&1));
    assert_eq!(t.capture("cam", 102, "-").routed.get("company-b"), Some(&1));
    let mut got = t.pngs("company-b");
    got.sort();
    assert!(got.len() == 2 && got[0].starts_with("photo/cam-102-") && got[0].ends_with(".jpg") && got[1].starts_with("voice/mic-101-"), "{got:?}");
    let side_path = t.root.join("company-b/inbox").join(got[1].replace(".wav", ".json"));
    let side: Value = serde_json::from_slice(&fs::read(side_path).unwrap()).unwrap();
    assert_eq!(side["seconds"], 5);
    // Never on a poll: it is asked for (cpt device capture).
    assert!(intake::poll(&Ctx { root: &t.root, state: &t.state, now: 9999, force: false }, None, &Screen("-")).unwrap().is_empty());
    let parse = |l: &str| cpt::label::Label::parse(&format!("compartment = \"self\"\n{l}"));
    assert!(parse(&MIC.replace("seconds = 5", "seconds = 5\nevery = \"5m\"")).unwrap_err().contains("only when asked for"));
    assert!(parse(&MIC.replace("seconds = 5", "seconds = 90")).is_err());
    assert!(parse(&MIC.replace("input = \"1\"", "input = \"-f lavfi\"")).is_err());
    assert!(parse(&MIC.replace("input = \"1\"", "seconds = 3")).unwrap_err().contains("for a microphone"));
    assert!(parse(&format!("{MIC}[[intake.mic.route]]\nto = \"company-b\"\nfield = \"/at\"\nany = [\"1\"]\n")).unwrap_err().contains("focus"));
}

#[test]
fn the_speaker_is_lent_by_the_person_and_taken_by_the_compartment_one_at_a_time() {
    use cpt::device::{holder, lock, may_use, speak};
    let t = tree(&[("self", MIC), ("company-b", MIC_IN), ("company-a", "devices = [\"speaker\"]\n[role.quiet]\ndevices = []\n"), ("company-c", "")]);
    let id = |c: &str| CompartmentId::new(c).unwrap();
    assert!(may_use(&t.root, &id("company-b"), None, "speaker").is_ok());
    assert!(may_use(&t.root, &id("company-a"), None, "speaker").unwrap_err().message.contains("does not lend"));
    assert!(may_use(&t.root, &id("company-c"), None, "speaker").unwrap_err().message.contains("does not take"));
    assert!(may_use(&t.root, &id("self"), None, "speaker").is_err(), "self takes it too, by its devices");
    // Refused uses are recorded too, with the text's length and hash, not the text.
    assert!(speak(&t.root, &t.state, &id("company-a"), None, "the merger closes friday", "agent:r1").is_err());
    let log = serde_json::to_string(&cpt::audit::read(&t.root, None, None).unwrap()).unwrap();
    assert!(log.contains("\"device\":\"speaker\"") && !log.contains("merger"));
    // One at a time: while B holds it, nobody else speaks.
    let held = lock(&t.state, "speaker", &id("company-b")).unwrap();
    assert_eq!(holder(&t.state, "speaker").as_deref(), Some("company-b"));
    assert!(lock(&t.state, "speaker", &id("self")).unwrap_err().contains("in use (company-b)"));
    drop(held);
    assert_eq!(holder(&t.state, "speaker"), None);
    let parse = |c: &str, l: &str| cpt::label::Label::parse(&format!("compartment = \"{c}\"\n{l}"));
    assert!(parse("x", "[lend]\nspeaker = [\"company-b\"]\n").unwrap_err().contains("personal"));
    assert!(parse("x", "devices = [\"camera\"]\n").is_err(), "inputs are collected, not lent");
    assert!(parse("x", "devices = []\n[role.r]\ndevices = [\"speaker\"]\n").unwrap_err().contains("does not"));
    let a = std::fs::read_to_string(t.root.join("company-a/.label.toml")).unwrap();
    assert!(parse("company-a", a.trim_start_matches("compartment = \"company-a\"\n")).is_ok());
    assert!(may_use(&t.root, &id("company-a"), Some("quiet"), "speaker").unwrap_err().message.contains("role"));
}

/// A program that another thread is starting has a copy of the lock's open file until it
/// execs, and the OS keeps a file lock as long as any copy is open: the speaker is free
/// when its holder lets go, not when that copy closes.
#[cfg(unix)]
#[test]
fn a_program_being_started_does_not_keep_the_speaker_held() {
    use cpt::device::{holder, lock};
    use std::io::{Read, Write};
    use std::os::unix::process::CommandExt;
    let t = tree(&[("self", MIC), ("company-b", MIC_IN)]);
    let held = lock(&t.state, "speaker", &CompartmentId::new("company-b").unwrap()).unwrap();
    let (mut forked, mut says_forked) = std::io::pipe().unwrap();
    let (mut may_exec, mut go) = std::io::pipe().unwrap();
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.args(["-c", ":"]);
    // SAFETY: between fork and exec the child only writes one byte and reads one byte.
    unsafe {
        cmd.pre_exec(move || {
            says_forked.write_all(b"1")?;
            may_exec.read_exact(&mut [0u8])
        });
    }
    let starting = std::thread::spawn(move || cmd.status());
    // The child is forked (it has its copy of the lock's file) and has not exec'd.
    forked.read_exact(&mut [0u8]).unwrap();
    drop(held);
    let after = holder(&t.state, "speaker");
    go.write_all(b"1").unwrap();
    assert!(starting.join().unwrap().unwrap().success());
    assert_eq!(after, None);
}

#[test]
fn each_os_records_and_speaks_its_own_way() {
    use cpt::platform::{record_argv, speak_argv};
    let out = Path::new("/tmp/r.wav");
    assert_eq!(
        record_argv(Os::Darwin, "microphone", None, 5, out).unwrap().join(" "),
        "ffmpeg -hide_banner -loglevel error -nostdin -f avfoundation -i :0 -t 5 -y /tmp/r.wav"
    );
    assert_eq!(
        record_argv(Os::Darwin, "camera", Some("1"), 0, Path::new("/tmp/p.jpg")).unwrap().join(" "),
        "ffmpeg -hide_banner -loglevel error -nostdin -f avfoundation -framerate 30 -i 1 -frames:v 1 -y /tmp/p.jpg"
    );
    assert!(record_argv(Os::Linux, "microphone", None, 600, out).unwrap().join(" ").contains("-f alsa -i default -t 60"));
    assert!(record_argv(Os::Linux, "camera", None, 0, out).unwrap().join(" ").contains("-f v4l2 -i /dev/video0"));
    assert!(record_argv(Os::Win32, "microphone", None, 5, out).is_err(), "Windows needs the device's name");
    assert!(record_argv(Os::Win32, "camera", Some("USB Camera"), 0, out).unwrap().contains(&"video=USB Camera".to_owned()));
    assert!(record_argv(Os::Darwin, "microphone", Some("-i x"), 5, out).is_err());
    let f = Path::new("/tmp/t.txt");
    assert_eq!(speak_argv(Os::Darwin, f).unwrap(), vec!["say", "-f", "/tmp/t.txt"]);
    assert_eq!(speak_argv(Os::Linux, f).unwrap(), vec!["espeak-ng", "-f", "/tmp/t.txt"]);
    assert!(speak_argv(Os::Win32, f).unwrap()[4].contains("SpeechSynthesizer"));
    assert!(speak_argv(Os::Unknown, f).is_err());
}

#[cfg(unix)]
#[test]
fn a_session_says_things_only_where_the_speaker_is_lent() {
    use std::io::Write;
    let t = tree(&[("self", MIC), ("company-b", MIC_IN), ("company-a", "")]);
    let bin = t.root.parent().unwrap().join("bin");
    fs::create_dir_all(&bin).unwrap();
    for name in ["say", "espeak-ng"] {
        tree::program(&bin.join(name), "#!/bin/sh\ncat \"$2\" > \"$(dirname \"$0\")/said\"\n");
    }
    let mcp = |c: &str, calls: &[Value]| -> Vec<Value> {
        let mut cmd = tree::cpt();
        cmd.arg("mcp").current_dir(t.root.join(c)).env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
        cmd.env("CPT_SESSION", c).env("CPT_RUN", "r1").env("CPT_STATE_DIR", &t.state).env("CPT_CONFIG_DIR", t.state.join("cfg")).env_remove("CPT_ROLE");
        cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        for m in calls {
            writeln!(stdin, "{m}").unwrap();
        }
        drop(stdin);
        let o = child.wait_with_output().unwrap();
        String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    };
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let say = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "device_speak", "arguments": { "text": "Build finished" } } });
    let names = |r: &Value| r["result"]["tools"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let b = mcp("company-b", &[list.clone(), say.clone()]);
    assert!(names(&b[0]).contains(&"device_speak".to_owned()));
    assert_ne!(b[1]["result"]["isError"], true, "{}", b[1]);
    assert_eq!(fs::read_to_string(bin.join("said")).unwrap(), "Build finished");
    let a = mcp("company-a", &[list, say]);
    assert!(!names(&a[0]).contains(&"device_speak".to_owned()));
    assert_eq!(a[1]["result"]["isError"], true);
}

#[test]
fn a_focus_ends_by_itself_and_alone_routes_only_what_a_person_captures() {
    let periodic = SELF.replace("device = \"window\"", "device = \"window\"\nevery = \"5m\"");
    let t = tree(&[("self", &periodic), ("company-b", ACCEPTS)]);
    t.focus(Some("company-b"));
    assert!(intake::focus(&t.state, &t.root, 100).is_some());
    // A periodic capture with no rule for the window: the focus alone does not send it.
    let out = intake::poll(&Ctx { root: &t.root, state: &t.state, now: 100, force: false }, None, &Screen("Mail")).unwrap();
    let win = out.iter().find(|o| o.source == "win").unwrap();
    assert!(win.landed == 1 && win.routed.is_empty(), "{win:?}");
    assert!(t.pngs("company-b").is_empty());
    // Asked by the person: it goes.
    assert_eq!(t.capture("win", 101, "Mail").routed.get("company-b"), Some(&1));
    // Two hours on, the focus is over: it stays with the person.
    assert!(intake::focus(&t.state, &t.root, 7201).is_none());
    assert!(t.capture("win", 7201, "Mail").routed.is_empty());
    // No focus lasts past 12 hours.
    assert!(intake::set_focus(&t.root, &t.state, Some(&CompartmentId::new("company-b").unwrap()), 1, 13 * 3600, "p").is_err());
    // Two captures in one second are two items.
    assert_eq!(t.capture("screen", 9000, "-").landed, 1);
    assert_eq!(t.capture("win", 9000, "Other").landed, 1);
    // A poll, even forced, never records the microphone or the camera.
    let t = tree(&[("self", MIC)]);
    assert!(intake::poll(&Ctx { root: &t.root, state: &t.state, now: 1, force: true }, None, &Screen("-")).unwrap().is_empty());
}

/// Which program records a microphone or a camera, and how, is the built-in recorders' to
/// say (`cpt_adapter::driver::devices`): the seam lists one backend per recorder, in their
/// order, and asks only for a device, its input, seconds and the file. The meeting media
/// profile approved for a system is the adapter crate's too.
#[test]
fn the_recorders_and_their_arguments_are_the_drivers() {
    use cpt::adapter::driver::{devices, media};
    let rows: Vec<(String, String, Vec<String>)> = cpt::seam::builtins()
        .into_iter()
        .filter(|b| ["microphone", "camera", "speaker"].contains(&b.device.as_str()))
        .map(|b| (b.id, b.device, b.needs))
        .collect();
    let declared: Vec<(String, String, Vec<String>)> = devices::recorders().into_iter().chain(devices::speakers()).map(|r| (r.id, r.device, r.needs)).collect();
    assert_eq!(rows, declared);
    assert_eq!(cpt::platform::speak_argv(Os::Linux, Path::new("/tmp/t.txt")).unwrap(), devices::speak_argv("linux", "/tmp/t.txt").unwrap());
    assert_eq!(
        cpt::platform::record_argv(Os::Linux, "microphone", Some("hw:1"), 3, Path::new("/tmp/a.wav")).unwrap(),
        devices::record_argv("linux", "microphone", Some("hw:1"), 3, "/tmp/a.wav").unwrap()
    );
    assert!(devices::record_argv("plan9", "microphone", None, 3, "/x").unwrap_err().contains("this system"));
    for os in ["darwin", "linux", "win32"] {
        assert_eq!(media::approved(os).unwrap().describe().platforms, [os]);
    }
    assert!(media::approved("plan9").is_none());
}

/// Which program takes a picture of the screen or the front window, and how, is the built-in
/// capturers' to say (`cpt_adapter::driver::devices`): the seam lists one backend per
/// capturer, in their order, with the environment it needs and its priority, and asks only
/// for the screen or a window and the file.
#[test]
fn the_capturers_and_their_arguments_are_the_drivers() {
    use cpt::adapter::driver::devices;
    type Row = (String, String, Vec<String>, Option<String>, i32);
    let rows: Vec<Row> = cpt::seam::builtins()
        .into_iter()
        .filter(|b| ["screen", "window"].contains(&b.device.as_str()))
        .map(|b| (b.id, b.device, b.needs, b.when_env, b.priority))
        .collect();
    let declared: Vec<Row> = devices::capturers().into_iter().map(|r| (r.id, r.device, r.needs, r.when_env, r.priority)).collect();
    assert_eq!(rows, declared);
    let screen = cpt::seam::builtins().into_iter().find(|b| b.id == "x11-import").unwrap();
    assert_eq!(
        screen.plan(&cpt::seam::Req::Shot(&Shot::Screen), Path::new("/tmp/c.png")).unwrap(),
        devices::capture_argv("x11-import", &devices::Shot::Screen, "/tmp/c.png").unwrap()
    );
}

/// The capture-audio settings give each program the approved device driver runs under its
/// tool's name; the one its inventory runs is required, and the core names no tool itself.
#[cfg(unix)]
#[test]
fn the_capture_settings_name_their_programs_by_the_drivers_tools() {
    let e = cpt::seam::audio::programs(&json!({ "folder": "/x" })).unwrap_err();
    assert!(e.contains("absolute path of ffmpeg"), "{e}");
    let p = cpt::seam::audio::programs(&json!({ "ffmpeg": "/bin/sh", "ffplay": "/bin/sh", "other": "/bin/sh" })).unwrap();
    assert_eq!(p.keys().map(String::as_str).collect::<Vec<_>>(), ["ffmpeg", "ffplay"]);
    assert_eq!(cpt::seam::audio::program_settings(), ["ffmpeg", "ffplay"]);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_declared_input_lands_only_after_a_person_captures_it() {
    use rustix::pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags};

    let personal = "personal = true\n[intake.scan]\nkind = \"device\"\ndevice = \"scanner\"\nfocus = true\n";
    let accepts = "[intake.scans]\nkind = \"routed\"\nfrom = \"self/scan\"\n";
    let t = tree(&[("self", personal), ("company-b", accepts)]);
    let base = t.root.parent().unwrap();
    let config = base.join("cfg");
    fs::create_dir(&config).unwrap();
    let picture = base.join("image.png");
    image::GrayImage::new(2, 2).save(&picture).unwrap();
    fs::write(
        config.join("devices.toml"),
        format!(
            "[class.scanner]\nkind = \"input\"\next = \"png\"\n[backend.fixture]\ndevice = \"scanner\"\n             os = [\"darwin\", \"linux\"]\ncommand = [\"/bin/cp\", \"{}\", \"{{out}}\"]\n",
            picture.display()
        ),
    )
    .unwrap();
    let caller = |args: &[&str]| {
        let mut c = tree::cpt();
        c.args(args).current_dir(&t.root).env("CPT_CONFIG_DIR", &config).env("CPT_STATE_DIR", &t.state);
        c
    };
    let out = |args: &[&str]| caller(args).output().unwrap();
    assert!(out(&["focus", "company-b"]).status.success());
    let denied = out(&["device", "capture", "scan"]);
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("for a person"));
    let poll = out(&["intake", "poll", "--no-run"]);
    assert!(poll.status.success(), "{}", String::from_utf8_lossy(&poll.stderr));
    assert!(t.pngs("self").is_empty());
    assert!(t.pngs("company-b").is_empty());

    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&master).unwrap();
    unlockpt(&master).unwrap();
    let terminal = ptsname(&master, Vec::new()).unwrap();
    let captured = caller(&["device", "capture", "scan"]).stdin(fs::File::open(terminal.to_str().unwrap()).unwrap()).output().unwrap();
    assert!(captured.status.success(), "{}", String::from_utf8_lossy(&captured.stderr));
    let paths = t.pngs("company-b");
    assert_eq!(paths.len(), 1);
    assert_eq!(fs::read(t.root.join("company-b/inbox").join(&paths[0])).unwrap(), fs::read(&picture).unwrap());

    fs::write(t.root.join("self/.label.toml"), format!("compartment = \"self\"\n{personal}every = \"5m\"\n")).unwrap();
    let rejected = out(&["which", "self"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("only when asked for"));
}

#[test]
fn identical_captures_in_the_same_second_have_distinct_files_and_work() {
    let t = tree(&[("self", SELF), ("company-b", ACCEPTS)]);
    t.focus(Some("company-b"));
    let a = t.capture("win", 100, "Mail");
    let b = t.capture("win", 100, "Mail");
    assert!(a.ok && b.ok && a.landed == 1 && b.landed == 1);
    let files = t.pngs("company-b");
    assert_eq!(files.len(), 2);
    assert_ne!(a.works, b.works);
    for f in files {
        assert!(t.root.join("company-b/inbox").join(f).with_extension("json").is_file());
    }
}

#[test]
fn intake_distinguishes_a_manual_recipe_from_a_role_and_a_plain_inbox() {
    let t = tree(&[("self", SELF), ("company-a", ACCEPTS)]);
    let rows = intake::status(&t.root, &t.state, 100).unwrap();
    let item = rows.iter().find(|s| s["source"] == "screen-in").unwrap();
    assert_eq!(item["armed"], true);
    assert_eq!(item["manual_recipes"], json!(["notes"]));
    assert!(item["notes"].to_string().contains("--role"));
    assert_eq!(rows.iter().find(|s| s["source"] == "win").unwrap()["manual_recipes"], json!([]));
}
