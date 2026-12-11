//! The device seam: backends chosen per system and by the operator; the rules of who may
//! use a device stay outside it.
use cpt::platform::{FrontWindow, Os, Shot};
use cpt::seam::{Config, Req};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
#[path = "support/tree.rs"]
mod tree;

fn pick(c: &Config, os: Os, device: &str, have: &[&str], env: &[&str]) -> Result<String, String> {
    c.choose(os, device, &|p| have.contains(&p), &|e| env.contains(&e)).map(|b| b.id)
}

#[test]
fn each_system_has_its_backends_and_the_one_that_can_run_is_chosen() {
    let c = Config::default();
    assert_eq!(pick(&c, Os::Darwin, "screen", &["screencapture"], &[]).unwrap(), "macos-screencapture");
    assert_eq!(pick(&c, Os::Linux, "screen", &["import", "grim"], &["DISPLAY"]).unwrap(), "x11-import");
    assert_eq!(pick(&c, Os::Linux, "screen", &["import", "grim"], &["DISPLAY", "WAYLAND_DISPLAY"]).unwrap(), "wayland-grim", "Wayland first");
    let e = pick(&c, Os::Linux, "screen", &[], &[]).unwrap_err();
    assert!(e.contains("wayland-grim needs grim") && e.contains("x11-import needs import"), "{e}");
    assert_eq!(pick(&c, Os::Win32, "speaker", &["powershell"], &[]).unwrap(), "windows-sapi");
    let win = c.choose(Os::Win32, "window", &|p| p == "powershell", &|_| false).unwrap();
    assert_eq!(win.id, "windows-window");
    assert!(win.plan(&Req::Probe, Path::new("C:/o.png")).unwrap()[4].contains("GetForegroundWindow"));
    let w = FrontWindow { app: "Teams".into(), title: "t".into(), bounds: Some((1, 2, 3, 4)), id: None };
    assert!(win.plan(&Req::Shot(&Shot::Window(w)), Path::new("C:/o.png")).unwrap()[4].contains("CopyFromScreen(1,2,0,0"));
    assert!(pick(&c, Os::Win32, "window", &[], &[]).unwrap_err().contains("needs powershell"));
    let mac = c.choose(Os::Darwin, "window", &|_| true, &|_| true).unwrap();
    assert_eq!(mac.plan(&Req::Probe, Path::new("/o.png")).unwrap()[0], "osascript");
    let w = FrontWindow { app: "a".into(), title: "t".into(), bounds: Some((1, 2, 3, 4)), id: None };
    assert!(mac.plan(&Req::Shot(&Shot::Window(w)), Path::new("/o.png")).unwrap().contains(&"-R1,2,3,4".to_owned()));
}

const OPS: &str = r#"
[use]
camera = "imagesnap"

[backend.imagesnap]
device = "camera"
os = ["darwin"]
command = ["imagesnap", "-q", "-d", "{input}", "{out}"]

[backend.sox]
device = "microphone"
os = ["darwin", "linux"]
command = ["rec", "-q", "{out}", "trim", "0", "{seconds}"]
ext = "wav"

[backend.wl-window]
device = "window"
os = ["linux"]
probe = ["wl-front"]
command = ["grim", "-g", "{x},{y} {w}x{h}", "{out}"]
"#;

#[test]
fn an_operator_adds_backends_and_chooses_among_them() {
    let c = Config::parse(OPS).unwrap();
    // Named under [use]: that one, or why it cannot run.
    assert_eq!(pick(&c, Os::Darwin, "camera", &["imagesnap", "ffmpeg"], &[]).unwrap(), "imagesnap");
    assert!(pick(&c, Os::Darwin, "camera", &["ffmpeg"], &[]).unwrap_err().contains("'imagesnap' needs imagesnap"));
    // Defined, not named: before the built-in ones when it can run.
    assert_eq!(pick(&c, Os::Linux, "microphone", &["rec", "ffmpeg"], &[]).unwrap(), "sox");
    assert_eq!(pick(&c, Os::Linux, "microphone", &["ffmpeg"], &[]).unwrap(), "ffmpeg-alsa");
    let sox = c.choose(Os::Darwin, "microphone", &|_| true, &|_| true).unwrap();
    assert_eq!(sox.plan(&Req::Record { input: None, seconds: 99 }, Path::new("/r.wav")).unwrap().join(" "), "rec -q /r.wav trim 0 60");
    let cam = c.choose(Os::Darwin, "camera", &|_| true, &|_| true).unwrap();
    assert!(cam.plan(&Req::Record { input: None, seconds: 0 }, Path::new("/p.jpg")).unwrap_err().contains("{input}"));
    assert_eq!(
        cam.plan(&Req::Record { input: Some("FaceTime HD; rm -rf ~"), seconds: 0 }, Path::new("/p.jpg")).unwrap()[3],
        "FaceTime HD; rm -rf ~",
        "one argument: no shell"
    );
    let wl = c.choose(Os::Linux, "window", &|_| true, &|_| true).unwrap();
    let w = FrontWindow { app: "a".into(), title: "t".into(), bounds: Some((5, 6, 70, 80)), id: None };
    assert_eq!(wl.plan(&Req::Shot(&Shot::Window(w)), Path::new("/w.png")).unwrap()[2], "5,6 70x80");
}

#[test]
fn a_backend_definition_says_only_what_its_device_takes() {
    let bad = |t: &str| Config::parse(t).unwrap_err();
    let one = |extra: &str| format!("[backend.x]\ndevice = \"screen\"\nos = [\"linux\"]\n{extra}");
    assert!(bad(&one("command = [\"grim\", \"{seconds}\", \"{out}\"]")).contains("placeholders are {out}"));
    assert!(bad(&one("command = [\"{out}\"]")).contains("plain name"));
    assert!(bad(&one("command = [\"grim\"]")).contains("writes {out}"));
    assert!(bad(&one("command = [\"grim\", \"{out}\"]\nprobe = [\"p\"]")).contains("probe"));
    assert!(bad(&one("command = [\"grim\", \"{out}\"]\next = \"jpg\"")).contains("writes png"));
    assert!(bad("[backend.x]\ndevice = \"window\"\nos = [\"linux\"]\ncommand = [\"grim\", \"{out}\"]\n").contains("probe"));
    assert!(bad("[backend.x]\ndevice = \"keyboard\"\nos = [\"linux\"]\ncommand = [\"k\"]\n").contains("device"));
    assert!(bad("[backend.macos-say]\ndevice = \"speaker\"\nos = [\"darwin\"]\ncommand = [\"say\", \"{file}\"]\n").contains("built-in"));
    assert!(bad("[use]\nscreen = \"nope\"\n").contains("no screen backend"));
    assert!(bad(&one("command = [\"grim\", \"{out}\"]\nos2 = 1")).contains("unknown field"));
    assert!(bad(&one("command = [\"grim\", \"{out}\"]").replace("linux", "beos")).contains("os"));
}

#[test]
fn an_app_window_backend_is_the_operators_and_takes_the_app_and_a_title_part() {
    // No built-in: a system takes a background window only through the operator's program.
    assert!(pick(&Config::default(), Os::Darwin, "app-window", &["screencapture", "osascript"], &[]).unwrap_err().contains("no app-window backend"));
    let c = Config::parse("[backend.sck]\ndevice = \"app-window\"\nos = [\"darwin\"]\ncommand = [\"/opt/w\", \"{app}\", \"{title}\", \"{out}\"]\n").unwrap();
    let b = c.choose(Os::Darwin, "app-window", &|_| true, &|_| false).unwrap();
    let argv = b.plan(&Req::ShotOf { app: "com.microsoft.teams2", title: "" }, Path::new("/tmp/o.png")).unwrap();
    assert_eq!(argv, ["/opt/w", "com.microsoft.teams2", "", "/tmp/o.png"]);
    // It names the app; it is given no place or id of a front window, and needs no probe.
    let bad = Config::parse("[backend.sck]\ndevice = \"app-window\"\nos = [\"darwin\"]\ncommand = [\"/opt/w\", \"{window_id}\", \"{out}\"]\n").unwrap_err();
    assert!(bad.contains("placeholders are {out}, {app}, {title}"), "{bad}");
}

#[cfg(unix)]
#[test]
fn the_operators_speaker_backend_is_what_a_lent_session_speaks_through() {
    use std::io::Write;
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let root = base.join("tree");
    for (c, l) in [("self", "personal = true\n[lend]\nspeaker = [\"company-b\"]\n"), ("company-b", "devices = [\"speaker\"]\n")] {
        fs::create_dir_all(root.join(c)).unwrap();
        fs::write(root.join(c).join(".label.toml"), format!("compartment = \"{c}\"\n{l}")).unwrap();
    }
    fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
    let cfg = base.join("cfg");
    fs::create_dir_all(&cfg).unwrap();
    let said = base.join("said.txt");
    fs::write(
        cfg.join("devices.toml"),
        format!(
            "[use]\nspeaker = \"copy\"\n[backend.copy]\ndevice = \"speaker\"\nos = [\"darwin\", \"linux\"]\ncommand = [\"cp\", \"{{file}}\", \"{}\"]\n",
            said.display()
        ),
    )
    .unwrap();
    let mut cmd = tree::cpt();
    cmd.arg("mcp").current_dir(root.join("company-b")).env("PATH", "/usr/bin:/bin");
    cmd.env("CPT_SESSION", "company-b").env("CPT_RUN", "r1").env("CPT_STATE_DIR", base.join("state")).env("CPT_CONFIG_DIR", &cfg).env_remove("CPT_ROLE");
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "device_speak", "arguments": { "text": "via the operator's backend" } } })).unwrap();
    drop(stdin);
    let o = child.wait_with_output().unwrap();
    let r: Value = serde_json::from_str(String::from_utf8_lossy(&o.stdout).lines().next().unwrap()).unwrap();
    assert_ne!(r["result"]["isError"], true, "{r}");
    assert_eq!(fs::read_to_string(&said).unwrap(), "via the operator's backend");
    // cpt device list shows the choice.
    let o = tree::cpt().args(["device", "list"]).env("CPT_CONFIG_DIR", &cfg).output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let speaker = v["items"].as_array().unwrap().iter().find(|d| d["device"] == "speaker").unwrap().clone();
    assert_eq!(speaker["backend"], "copy");
}

#[test]
fn device_classes_define_their_direction_and_permitted_arguments() {
    let classes = "
[class.scanner]
kind = \"input\"
ext = \"png\"
[class.notice]
kind = \"output\"
";
    let input = "[backend.in]\ndevice = \"scanner\"\nos = [\"linux\"]\ncommand = [\"capture\", \"{out}\"]\n";
    let output = "[backend.out]\ndevice = \"notice\"\nos = [\"linux\"]\ncommand = [\"notify\", \"{file}\"]\n";
    let config = Config::parse(&format!("{classes}{input}{output}")).unwrap();
    assert_eq!(config.capture_ext("scanner"), Some("png"));
    assert_eq!(config.capture_ext("notice"), None);
    assert_eq!(config.outputs().collect::<Vec<_>>(), ["speaker", "notice"]);
    assert!(Config::parse(&classes.replace("notice", "speaker")).is_err());
    assert!(Config::parse(&classes.replace("png", "../png")).is_err());
    assert!(Config::parse(&classes.replace("kind = \"output\"", "kind = \"output\"\next = \"png\"")).is_err());
    assert!(Config::parse(&format!("{classes}{}", input.replace("{out}", "{file}"))).is_err());
    assert!(Config::parse(&format!("{classes}{}", output.replace("{file}", "{out}"))).is_err());
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_declared_output_requires_the_accepted_backend_lending_and_the_sessions_role() {
    use std::io::Write;
    use std::process::Stdio;
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let root = base.join("tree");
    let cfg = base.join("cfg");
    let state = base.join("state");
    fs::create_dir(&cfg).unwrap();
    for (name, label) in [
        ("self", "personal = true\n[lend]\nnotice = [\"allowed\"]\n"),
        ("allowed", "devices = [\"notice\"]\n[role.quiet]\ndevices = []\n"),
        ("unlent", "devices = [\"notice\"]\n"),
    ] {
        fs::create_dir_all(root.join(name)).unwrap();
        fs::write(root.join(name).join(".label.toml"), format!("compartment = \"{name}\"\n{label}")).unwrap();
    }
    fs::write(root.join(cpt::ROOT_FILE), "").unwrap();
    let delivered = base.join("delivered.txt");
    let file = cfg.join("devices.toml");
    let manifest = format!(
        "[class.notice]\nkind = \"output\"\n[backend.fixture]\ndevice = \"notice\"\nos = [\"darwin\", \"linux\"]\n         command = [\"/bin/cp\", \"{{file}}\", \"{}\"]\n",
        delivered.display()
    );
    fs::write(&file, &manifest).unwrap();
    let invoke = |session: &str, role: Option<&str>| {
        let mut cmd = tree::cpt();
        cmd.arg("mcp").current_dir(root.join(session)).env("CPT_CONFIG_DIR", &cfg).env("CPT_STATE_DIR", &state);
        cmd.env("CPT_SESSION", session).env("CPT_RUN", "r1").env_remove("CPT_ROLE");
        if let Some(role) = role {
            cmd.env("CPT_ROLE", role);
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"device_output","arguments":{"device":"notice","text":"fixture payload"}}})
        )
        .unwrap();
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let rows = String::from_utf8(output.stdout).unwrap().lines().map(|line| serde_json::from_str::<Value>(line).unwrap()).collect::<Vec<_>>();
        let shown = rows[0]["result"]["tools"].as_array().unwrap().iter().any(|tool| tool["name"] == "device_output");
        let delivered = rows[1]["result"]["isError"] != true;
        (shown, delivered)
    };
    assert_eq!(invoke("allowed", None), (false, false));
    cpt::ext::accept(Some(&root), &cfg, &state, "person:test").unwrap();
    assert_eq!(invoke("unlent", None), (false, false));
    assert_eq!(invoke("allowed", Some("quiet")), (false, false));
    assert!(!delivered.exists());
    assert_eq!(invoke("allowed", None), (true, true));
    assert_eq!(fs::read_to_string(&delivered).unwrap(), "fixture payload");
    fs::remove_file(&delivered).unwrap();
    fs::write(&file, manifest.replace("/bin/cp", "/usr/bin/false")).unwrap();
    cpt::ext::accept(Some(&root), &cfg, &state, "person:test").unwrap();
    assert_eq!(invoke("allowed", None), (true, false));
    fs::write(file, format!("{manifest}\n# changed after acceptance\n")).unwrap();
    assert_eq!(invoke("allowed", None), (false, false));
    assert!(!delivered.exists());
    let log = serde_json::to_string(&cpt::audit::read(&root, None, None).unwrap()).unwrap();
    assert!(log.contains("\"device\":\"notice\"") && log.contains("cpt device doctor notice") && !log.contains("fixture payload"));
}
