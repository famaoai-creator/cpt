//! The device seam: how a device is driven on this system, separate from who may use it.
//!
//! Like Kyberion's `screen.capture-backend` and voice seams, each device (screen, window,
//! microphone, camera, speaker) has backends: an id, the systems it runs on, the programs
//! it needs, what a person grants it, a priority, and how it builds the command to run.
//! cpt picks one per device: the one `<config>/devices.toml` names under `[use]`, else
//! the available one of highest priority (an operator's backends before the built-in ones).
//!
//! Kept out of the seam, in cpt itself: who may use a device, where what it captured
//! goes, lending, the one-user lock and the audit record. A backend gets no compartment
//! and no focus; changing backends changes none of the rules.
//!
//! Unlike Kyberion there is one seam, and backends come from two places only: the
//! driver's built-in table (`cpt_adapter::driver::devices`) and the operator's
//! `devices.toml`. No runtime registration.
pub mod audio;

use crate::platform::{record_argv, speak_argv, FrontWindow, Os, Shot};
use cpt_adapter::driver::devices;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// The devices, and what each backend is asked for.
/// `app-window`: a chosen app's window, in front or not (an event's window while the
/// person works in another). No built-in backend: the operator adds one in `devices.toml`.
pub const DEVICES: [&str; 6] = ["screen", "window", "app-window", "microphone", "camera", "speaker"];

/// What a backend builds a command for.
pub enum Req<'a> {
    /// Which window is in front (a window backend's first step): prints
    /// `app<TAB>title<TAB>x,y,w,h` or `app<TAB>title<TAB>window-id`.
    Probe,
    Shot(&'a Shot),
    /// A window of the app `app` (its identifier, a bundle id on macOS) whose title holds
    /// `title` (any, when empty), whether in front or not. The backend writes its picture and
    /// prints the window it took: `app<TAB>title<TAB>window-id`.
    ShotOf {
        app: &'a str,
        title: &'a str,
    },
    Record {
        input: Option<&'a str>,
        seconds: u32,
    },
    Speak {
        file: &'a Path,
    },
}

#[derive(Clone)]
pub enum How {
    /// A built-in capturer, recorder or speaker: the driver (`cpt_adapter::driver::devices`)
    /// builds its command.
    Builtin,
    /// An operator's command, with placeholders.
    Command { command: Vec<String>, probe: Option<Vec<String>> },
}

#[derive(Clone)]
pub struct Backend {
    pub id: String,
    pub device: String,
    pub os: Vec<Os>,
    pub needs: Vec<String>,
    /// Set in the environment for it to work (`WAYLAND_DISPLAY`).
    pub when_env: Option<String>,
    pub grant: Option<String>,
    pub priority: i32,
    /// The file it writes: png, wav, jpg; none for the speaker.
    pub ext: String,
    pub how: How,
    pub builtin: bool,
}

impl Backend {
    /// The command for `req`, writing to `out`.
    pub fn plan(&self, req: &Req, out: &Path) -> Result<Vec<String>, String> {
        match &self.how {
            How::Builtin => self.builtin_plan(req, out),
            How::Command { command, probe } => {
                let template = match req {
                    Req::Probe => probe.as_ref().ok_or_else(|| format!("backend '{}' has no probe", self.id))?,
                    _ => command,
                };
                fill(template, req, out)
            }
        }
    }

    /// A built-in backend's command, built by its driver from the tool-neutral request.
    fn builtin_plan(&self, req: &Req, out: &Path) -> Result<Vec<String>, String> {
        let os = self.os.first().copied().unwrap_or(Os::Unknown);
        match (self.device.as_str(), req) {
            ("speaker", Req::Speak { file }) => speak_argv(os, file),
            ("speaker", _) => Err("not speech".into()),
            ("microphone" | "camera", Req::Record { input, seconds }) => record_argv(os, &self.device, *input, *seconds, out),
            ("microphone" | "camera", _) => Err("not a recording".into()),
            (_, Req::Shot(s)) => {
                let shot = match s {
                    Shot::Screen => devices::Shot::Screen,
                    Shot::Window(FrontWindow { bounds, id, .. }) => devices::Shot::Window { bounds: *bounds, id: id.as_deref() },
                };
                devices::capture_argv(&self.id, &shot, &out.to_string_lossy())
            }
            (_, Req::Probe) => devices::window_probe(&self.id),
            _ => Err("not a capture".into()),
        }
    }

    /// Whether it can run here: its programs are found, its environment is set.
    pub fn missing(&self, have: &dyn Fn(&str) -> bool, env: &dyn Fn(&str) -> bool) -> Vec<String> {
        let mut m: Vec<String> = self.needs.iter().filter(|p| !have(p)).map(|p| format!("{p} on this machine")).collect();
        if let Some(e) = &self.when_env {
            if !env(e) {
                m.push(format!("{e} set (the session it needs)"));
            }
        }
        m
    }
}

const PLACEHOLDERS: [&str; 11] = ["{out}", "{seconds}", "{input}", "{x}", "{y}", "{w}", "{h}", "{window_id}", "{file}", "{app}", "{title}"];

fn placeholders_of(device: &str) -> &'static [&'static str] {
    match device {
        "screen" => &["{out}"],
        "window" => &["{out}", "{x}", "{y}", "{w}", "{h}", "{window_id}"],
        "app-window" => &["{out}", "{app}", "{title}"],
        "microphone" => &["{out}", "{seconds}", "{input}"],
        "camera" => &["{out}", "{input}"],
        "speaker" => &["{file}"],
        _ => &[],
    }
}

/// An operator's template, filled. Every word is one argument: nothing goes through a shell.
fn fill(template: &[String], req: &Req, out: &Path) -> Result<Vec<String>, String> {
    let mut values: Vec<(&str, String)> = vec![("{out}", out.to_string_lossy().into_owned())];
    match req {
        Req::Probe => {}
        Req::Shot(Shot::Screen) => {}
        Req::ShotOf { app, title } => values.extend([("{app}", (*app).to_owned()), ("{title}", (*title).to_owned())]),
        Req::Shot(Shot::Window(FrontWindow { bounds, id, .. })) => {
            if let Some((x, y, w, h)) = bounds {
                values.extend([("{x}", x.to_string()), ("{y}", y.to_string()), ("{w}", w.to_string()), ("{h}", h.to_string())]);
            }
            if let Some(i) = id {
                values.push(("{window_id}", i.clone()));
            }
        }
        Req::Record { input, seconds } => {
            values.push(("{seconds}", (*seconds).clamp(1, 60).to_string()));
            if let Some(i) = input {
                values.push(("{input}", (*i).to_owned()));
            }
        }
        Req::Speak { file } => values.push(("{file}", file.to_string_lossy().into_owned())),
    }
    template
        .iter()
        .map(|word| {
            let mut w = word.clone();
            for p in PLACEHOLDERS {
                if w.contains(p) {
                    let v = values.iter().find(|(k, _)| *k == p).map(|(_, v)| v.as_str()).ok_or_else(|| format!("{p}: this capture gives no value for it"))?;
                    w = w.replace(p, v);
                }
            }
            Ok(w)
        })
        .collect()
}

/// The built-in backends: the driver's capturers, recorders and speakers
/// (`cpt_adapter::driver::devices`), each on the system it names.
pub fn builtins() -> Vec<Backend> {
    devices::capturers()
        .into_iter()
        .chain(devices::recorders())
        .chain(devices::speakers())
        .filter_map(|r| {
            let os = Some(Os::parse(&r.os)).filter(|o| *o != Os::Unknown)?;
            Some(Backend {
                id: r.id,
                device: r.device,
                os: vec![os],
                needs: r.needs,
                when_env: r.when_env,
                grant: r.grant,
                priority: r.priority,
                ext: r.ext,
                how: How::Builtin,
                builtin: true,
            })
        })
        .collect()
}

/// `<config>/devices.toml`: the operator's backends and choices.
#[derive(Clone, Default)]
pub struct Config {
    pub use_: BTreeMap<String, String>,
    pub backends: Vec<Backend>,
    pub media: Option<audio::Definition>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default, rename = "use")]
    use_: BTreeMap<String, String>,
    #[serde(default)]
    backend: BTreeMap<String, Def>,
    media: Option<audio::Definition>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Def {
    device: String,
    os: Vec<String>,
    command: Vec<String>,
    #[serde(default)]
    probe: Option<Vec<String>>,
    #[serde(default)]
    ext: Option<String>,
    #[serde(default)]
    needs: Option<Vec<String>>,
    #[serde(default)]
    grant: Option<String>,
}

pub const CONFIG_FILE: &str = "devices.toml";

fn ext_of(device: &str) -> &'static str {
    match device {
        "screen" | "window" | "app-window" => "png",
        "microphone" => "wav",
        "camera" => "jpg",
        _ => "",
    }
}

impl Config {
    pub fn load(config_dir: Option<&Path>) -> Result<Config, String> {
        let Some(dir) = config_dir else { return Ok(Config::default()) };
        let p = dir.join(CONFIG_FILE);
        match std::fs::read_to_string(&p) {
            Ok(t) => Config::parse(&t).map_err(|e| format!("{}: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        let f: File = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut backends = Vec::new();
        for (id, d) in f.backend {
            let bad = |why: String| Err(format!("backend '{id}': {why}"));
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
                return bad("use lowercase letters, digits, '-' and '_' in its name".into());
            }
            if !DEVICES.contains(&d.device.as_str()) {
                return bad(format!("device '{}': one of {}", d.device, DEVICES.join(", ")));
            }
            if builtins().iter().any(|x| x.id == id && x.device == d.device) {
                return bad("a built-in backend has this name: choose another".into());
            }
            let os: Vec<Os> =
                d.os.iter()
                    .map(|o| match o.as_str() {
                        "darwin" | "macos" => Ok(Os::Darwin),
                        "linux" => Ok(Os::Linux),
                        "win32" | "windows" => Ok(Os::Win32),
                        _ => Err(format!("backend '{id}': os '{o}': darwin, linux or win32")),
                    })
                    .collect::<Result<_, _>>()?;
            if os.is_empty() {
                return bad("os names the systems it runs on".into());
            }
            let want = ext_of(&d.device);
            if d.ext.as_deref().is_some_and(|e| e != want) {
                return bad(format!("a {} backend writes {}", d.device, if want.is_empty() { "nothing" } else { want }));
            }
            let allowed = placeholders_of(&d.device);
            for (what, t) in std::iter::once(("command", &d.command)).chain(d.probe.iter().map(|p| ("probe", p))) {
                let Some(program) = t.first() else { return bad(format!("{what} is empty")) };
                if program.contains('{') {
                    return bad(format!("{what}: the program is a plain name or path"));
                }
                for w in t {
                    let mut rest = w.as_str();
                    while let Some(i) = rest.find('{') {
                        let tail = &rest[i..];
                        let Some(p) = PLACEHOLDERS.iter().find(|p| tail.starts_with(**p)).filter(|p| what == "command" && allowed.contains(*p)) else {
                            return bad(format!(
                                "{what} {w:?}: a {} backend's placeholders are {}",
                                d.device,
                                if what == "probe" { "none".to_owned() } else { allowed.join(", ") }
                            ));
                        };
                        rest = &tail[p.len()..];
                    }
                }
            }
            if (d.device == "window") != d.probe.is_some() {
                return bad("a window backend has a probe (it prints app, title and place of the front window); others have none".into());
            }
            if want == "png" || want == "wav" || want == "jpg" {
                if !d.command.iter().any(|w| w.contains("{out}")) {
                    return bad("command writes {out}".into());
                }
            } else if !d.command.iter().any(|w| w.contains("{file}")) {
                return bad("command reads {file} (the text)".into());
            }
            let needs = d.needs.unwrap_or_else(|| d.command.first().into_iter().chain(d.probe.iter().flat_map(|p| p.first())).cloned().collect());
            backends.push(Backend {
                id: id.clone(),
                device: d.device,
                os,
                needs,
                when_env: None,
                grant: d.grant,
                priority: 100,
                ext: want.into(),
                how: How::Command { command: d.command, probe: d.probe },
                builtin: false,
            });
        }
        for (dev, id) in &f.use_ {
            if !DEVICES.contains(&dev.as_str()) {
                return Err(format!("use: '{dev}' is not a device ({})", DEVICES.join(", ")));
            }
            if !builtins().iter().chain(&backends).any(|x| &x.id == id && &x.device == dev) {
                return Err(format!("use {dev} = '{id}': no {dev} backend has that name"));
            }
        }
        Ok(Config { use_: f.use_, backends, media: f.media })
    }

    /// Every backend of `device` for `os`: the operator's first, then by priority.
    pub fn candidates(&self, os: Os, device: &str) -> Vec<Backend> {
        let mut v: Vec<Backend> = self.backends.iter().cloned().chain(builtins()).filter(|x| x.device == device && x.os.contains(&os)).collect();
        v.sort_by_key(|x| -x.priority);
        v
    }

    /// The backend `device` runs on here.
    pub fn choose(&self, os: Os, device: &str, have: &dyn Fn(&str) -> bool, env: &dyn Fn(&str) -> bool) -> Result<Backend, String> {
        let all = self.candidates(os, device);
        if let Some(id) = self.use_.get(device) {
            let x =
                all.into_iter().find(|x| &x.id == id).ok_or_else(|| format!("devices.toml uses '{id}' for the {device}, which does not run on this system"))?;
            let m = x.missing(have, env);
            return if m.is_empty() { Ok(x) } else { Err(format!("the {device} backend '{id}' needs {}", m.join(", "))) };
        }
        if all.is_empty() {
            return Err(format!("no {device} backend runs on this system (devices.toml can add one)"));
        }
        let why: Vec<String> = all.iter().map(|x| format!("{} needs {}", x.id, x.missing(have, env).join(", "))).collect();
        all.into_iter().find(|x| x.missing(have, env).is_empty()).ok_or_else(|| format!("no {device} backend can run here: {}", why.join("; ")))
    }

    /// `choose` on this machine.
    pub fn here(&self, device: &str) -> Result<Backend, String> {
        let facts = crate::platform::Facts::host();
        self.choose(Os::host(), device, &|p| facts.find(p).is_some(), &|e| std::env::var_os(e).is_some_and(|v| !v.is_empty()))
    }
}

impl std::fmt::Debug for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Backend").field("id", &self.id).field("device", &self.device).field("os", &self.os).field("builtin", &self.builtin).finish()
    }
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config").field("use", &self.use_).field("backends", &self.backends).finish()
    }
}
