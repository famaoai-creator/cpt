//! Extension entry points of the console, declared in `<config>/ext/console.toml` — a file
//! of the operator's that cpt governs (`cpt ext status | accept`): nothing here runs until
//! the person accepted it, and every program and script is pinned by its SHA-256.
//!
//! ```toml
//! [[panel]]                     # a panel a program writes (cpt.panel/1): use = "ext:crm"
//! name = "crm"
//! title = "CRM"
//! command = ["/opt/crm/bin/crm-panel", "--json"]
//! sha256 = "…"                  # of the program (command[0])
//! timeout = 10                  # seconds
//!
//! [[panel]]                     # or a static panel file (it gets no request):
//! name = "project-documents"
//! file = "console/panels/documents.json"  # relative to ext/console.toml, or absolute
//! sha256 = "…"                            # of the panel file
//!
//! [[view]]                      # a view type the GUI draws with a script: view.type = "gantt"
//! name = "gantt"
//! script = "/opt/crm/gantt.js"
//! sha256 = "…"
//!
//! [terminal]                    # how a terminal is opened (else the OS's own)
//! command = ["/usr/bin/open", "-a", "iTerm", "{script}"]
//!
//! [cpt]
//! surface = true                # answer extensions' questions (cpt dialog) of these scopes
//! scopes = ["*"]
//! ```
//!
//! A panel program gets one JSON request on its standard input
//! (`{"schema":"cpt.panel-request/1","panel":"crm","filter":{...},"options":{...},"locale":"ja"}`),
//! runs in the tree's folder with a cleared environment, and writes one `cpt.panel/1`.

use crate::model::Panel;
use crate::source::Source;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelExt {
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub file: Option<PathBuf>,
    pub sha256: String,
    #[serde(default = "timeout_default")]
    pub timeout: u64,
}
fn timeout_default() -> u64 {
    10
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewExt {
    pub name: String,
    pub script: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalExt {
    pub command: Vec<String>,
}

/// What ext/console.toml declares, as cpt gave it.
#[derive(Debug, Clone, Default)]
pub struct Extensions {
    pub registered: bool,
    pub surface: bool,
    pub panels: Vec<PanelExt>,
    pub views: Vec<ViewExt>,
    pub terminal: Option<TerminalExt>,
    /// Why some of it is not used.
    pub problems: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default)]
    panel: Vec<PanelExt>,
    #[serde(default)]
    view: Vec<ViewExt>,
    #[serde(default)]
    terminal: Option<TerminalExt>,
}

/// Resolve a static panel's file. An absolute path is used as it is; a relative one is
/// beside `<config>/ext/console.toml` and may not contain `.`/`..` or a root/prefix.
fn resolve_panel_file(file: &Path, base: Option<&Path>) -> Result<PathBuf, String> {
    if file.is_absolute() {
        return Ok(file.to_path_buf());
    }
    if !file.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!(
            "panel file {}: a relative path inside the extension's folder",
            file.display()
        ));
    }
    let base = base.ok_or_else(|| {
        format!(
            "panel file {}: relative paths need the registration file's location",
            file.display()
        )
    })?;
    Ok(base.join(file))
}

fn valid_pin(pin: &str) -> bool {
    pin.len() == 64 && pin.bytes().all(|b| b.is_ascii_hexdigit())
}

fn settings_file_base(v: &Value) -> Option<PathBuf> {
    v["file"]
        .as_str()
        .and_then(|file| Path::new(file).parent())
        .map(Path::to_path_buf)
}

pub fn sha256_file(p: &Path) -> Result<String, String> {
    let mut f = std::fs::File::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Read a static panel once, hashing exactly the bytes that will be parsed. Reading and
/// hashing separately would let a changed file pass the pin but supply different bytes.
fn read_static_panel(p: &Path) -> Result<(Vec<u8>, String), String> {
    let mut f = std::fs::File::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut h = Sha256::new();
    let mut bytes = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("{}: {e}", p.display()))?;
        if n == 0 {
            break;
        }
        if bytes.len() + n > 1 << 20 {
            return Err(format!("{} exceeds 1 MiB", p.display()));
        }
        h.update(&buf[..n]);
        bytes.extend_from_slice(&buf[..n]);
    }
    Ok((
        bytes,
        h.finalize().iter().map(|b| format!("{b:02x}")).collect(),
    ))
}

impl Extensions {
    /// Read the registration through cpt (`cpt settings console`); none is no extensions.
    pub fn load(src: &Source, name: &str) -> Extensions {
        let v = match src.json(None, &["settings", name], "cpt.settings/1") {
            Ok(v) => v,
            Err(e) if e.contains("not registered") => return Extensions::default(),
            Err(e) => {
                return Extensions {
                    problems: vec![format!("ext/{name}.toml: {e}")],
                    ..Extensions::default()
                }
            }
        };
        let base = settings_file_base(&v);
        Extensions::from_settings_at(&v, base.as_deref())
    }

    pub fn from_settings(v: &Value) -> Extensions {
        Self::from_settings_at(v, None)
    }

    /// Read the settings cpt gave, resolving a static panel's relative `file` beside the
    /// registration file (`<config>/ext`). Relative paths may not climb out of it.
    pub fn from_settings_at(v: &Value, base: Option<&Path>) -> Extensions {
        let mut x = Extensions {
            registered: true,
            surface: v["surface"] == true,
            ..Extensions::default()
        };
        let s: Settings = match serde_json::from_value(v["settings"].clone()) {
            Ok(s) => s,
            Err(e) => {
                x.problems.push(format!("ext/console.toml: {e}"));
                return x;
            }
        };
        for mut p in s.panel {
            let source: Result<Option<PathBuf>, String> = match (&p.file, p.command.first()) {
                (Some(file), None) => resolve_panel_file(file, base).map(Some),
                (None, Some(command)) if Path::new(command).is_absolute() => Ok(None),
                (None, Some(_)) => Err(format!("panel {}: command[0] is an absolute path", p.name)),
                (None, None) => Err(format!("panel {}: file or command is needed", p.name)),
                (Some(_), Some(_)) => Err(format!(
                    "panel {}: file and command are alternatives, not both",
                    p.name
                )),
            };
            if !crate::config::valid_name(&p.name) {
                x.problems
                    .push(format!("panel {:?}: a name of a-z, 0-9, -", p.name));
                continue;
            }
            if !valid_pin(&p.sha256) {
                x.problems
                    .push(format!("panel {}: sha256 is 64 hexadecimal digits", p.name));
                continue;
            }
            match source {
                Ok(file) => {
                    if let Some(file) = file {
                        p.file = Some(file);
                    }
                    x.panels.push(p);
                }
                Err(e) => x.problems.push(e),
            }
        }
        for w in s.view {
            if !valid_pin(&w.sha256) {
                x.problems
                    .push(format!("view {}: sha256 is 64 hexadecimal digits", w.name));
            } else if !crate::config::valid_name(&w.name)
                || crate::model::VIEWS.contains(&w.name.as_str())
            {
                x.problems.push(format!(
                    "view {:?}: a new type's name (a-z, 0-9, -), not one the console draws",
                    w.name
                ));
            } else if !w.script.is_absolute() {
                x.problems
                    .push(format!("view {}: script is an absolute path", w.name));
            } else {
                x.views.push(w);
            }
        }
        x.terminal = s.terminal.filter(|t| {
            t.command
                .first()
                .is_some_and(|c| Path::new(c).is_absolute())
        });
        x
    }

    pub fn view_names(&self) -> Vec<String> {
        self.views.iter().map(|v| v.name.clone()).collect()
    }

    /// A view script's bytes, if it still is what was pinned.
    pub fn view_script(&self, name: &str) -> Result<Vec<u8>, String> {
        let v = self
            .views
            .iter()
            .find(|v| v.name == name)
            .ok_or(format!("no view {name}"))?;
        let bytes = std::fs::read(&v.script).map_err(|e| format!("{}: {e}", v.script.display()))?;
        let h: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if !h.eq_ignore_ascii_case(&v.sha256) {
            return Err(format!(
                "view {name}: {} changed since it was pinned (sha256 {h})",
                v.script.display()
            ));
        }
        Ok(bytes)
    }

    /// Run panel `name`'s program for this request.
    pub fn run_panel(&self, src: &Source, name: &str, request: &Value) -> Result<Panel, String> {
        let p = self
            .panels
            .iter()
            .find(|p| p.name == name)
            .ok_or(format!(
                "no extension panel {name}: register it in <config>/ext/console.toml ([[panel]] name = \"{name}\", its command or file and sha256), then run cpt ext accept at a terminal (the extension's README says what to write)"
            ))?;
        let bytes = match &p.file {
            Some(path) => {
                let (bytes, digest) = read_static_panel(path)?;
                if !digest.eq_ignore_ascii_case(&p.sha256) {
                    return Err(format!(
                        "panel {name}: {} changed since it was pinned (sha256 {digest})",
                        path.display()
                    ));
                }
                bytes
            }
            None => Self::run_program(src, p, request)?,
        };
        if bytes.len() > 1 << 20 {
            return Err(format!("panel {name} exceeds 1 MiB"));
        }
        let mut panel: Panel = serde_json::from_slice(&bytes)
            .map_err(|e| format!("panel {name}: not cpt.panel/1: {e}"))?;
        panel
            .check(&self.view_names())
            .map_err(|e| format!("panel {name}: {e}"))?;
        if panel.title.trim().is_empty() {
            panel.title = p.title.clone().unwrap_or_else(|| name.to_owned());
        }
        Ok(panel)
    }

    fn run_program(src: &Source, p: &PanelExt, request: &Value) -> Result<Vec<u8>, String> {
        let name = &p.name;
        let exe = Path::new(&p.command[0]);
        let h = sha256_file(exe)?;
        if !h.eq_ignore_ascii_case(&p.sha256) {
            return Err(format!(
                "{} is not the program that was pinned (sha256 {h}): it does not run",
                exe.display()
            ));
        }
        let mut cmd = Command::new(exe);
        cmd.args(&p.command[1..])
            .current_dir(&src.root)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // What a program for cpt keeps (so it may call cpt in the same configuration).
        cmd.envs(cpt_client::kept_env());
        let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        let mut req = request.clone();
        req["schema"] = json!("cpt.panel-request/1");
        req["panel"] = json!(name);
        if let Some(mut i) = child.stdin.take() {
            let _ = i.write_all(req.to_string().as_bytes());
        }
        let mut out = child.stdout.take().ok_or("no output")?;
        let reader = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = out.by_ref().take((1 << 20) + 1).read_to_end(&mut b);
            b
        });
        let until = Instant::now() + Duration::from_secs(p.timeout.clamp(1, 120));
        let status = loop {
            if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
                break s;
            }
            if Instant::now() > until {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("panel {name} took longer than {} s", p.timeout));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let bytes = reader.join().map_err(|_| "the output could not be read")?;
        if !status.success() {
            return Err(format!("panel {name} exited {status}"));
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_panel_file_is_based_on_the_registration_files_folder() {
        assert_eq!(
            settings_file_base(&json!({ "file": "/config/ext/console.toml" })),
            Some(PathBuf::from("/config/ext"))
        );
        assert_eq!(settings_file_base(&json!({})), None);
    }
}
