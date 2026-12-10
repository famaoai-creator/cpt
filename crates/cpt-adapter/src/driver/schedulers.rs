//! Built-in host scheduler plans. The caller authorizes and applies each plan.
use std::path::{Path, PathBuf};

/// Inspect registration through the same scheduler that owns the job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistrationProbe {
    Launchd { service: String },
    Systemd { timer: String },
    TaskScheduler { name: String },
}

impl RegistrationProbe {
    pub fn argv(&self) -> Vec<String> {
        match self {
            Self::Launchd { service } => vec!["launchctl".into(), "print".into(), service.clone()],
            Self::Systemd { timer } => {
                vec!["systemctl".into(), "--user".into(), "show".into(), "--property=LoadState,UnitFileState,ActiveState".into(), timer.clone()]
            }
            Self::TaskScheduler { name } => {
                // GetTask distinguishes a missing task from an inaccessible scheduler by HRESULT,
                // regardless of the display language.
                let script = format!("$ErrorActionPreference='Stop'; try {{ $s=New-Object -ComObject Schedule.Service; $s.Connect(); $f=$s.GetFolder('\\'); try {{ $null=$f.GetTask('{}') }} catch {{ $e=$_.Exception; while ($e.InnerException) {{ $e=$e.InnerException }}; if ($e.HResult -eq -2147024894) {{ exit 3 }}; throw }} }} catch {{ exit 1 }}; exit 0",name.replace("'", "''"));
                vec!["powershell.exe".into(), "-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), script]
            }
        }
    }

    /// None means the query failed or returned a state the driver cannot interpret.
    pub fn registered(&self, code: Option<i32>, stdout: &str, stderr: &str) -> Option<bool> {
        match self {
            Self::Launchd { .. } if code == Some(0) => Some(true),
            Self::Launchd { .. } if code == Some(113) && stderr.contains("Could not find service") => Some(false),
            Self::TaskScheduler { .. } if code == Some(0) => Some(true),
            Self::TaskScheduler { .. } if code == Some(3) => Some(false),
            Self::Systemd { .. } if matches!(code, Some(0 | 4)) => {
                let field = |name: &str| stdout.lines().find_map(|l| l.split_once('=').and_then(|(k, v)| (k == name).then_some(v)));
                match (field("LoadState"), field("UnitFileState"), field("ActiveState")) {
                    (Some("not-found"), _, Some("inactive")) => Some(false),
                    _ if code != Some(0) => None,
                    (Some("loaded"), Some("enabled" | "enabled-runtime"), _) | (Some("loaded"), _, Some("active" | "activating")) => Some(true),
                    (Some("loaded"), Some("disabled" | "static"), Some("inactive" | "failed")) => Some(false),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// One scheduled command, as the OS keeps it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Schedule {
    /// The OS's name for it (launchd label, systemd unit, task name).
    pub name: String,
    #[serde(skip)]
    pub probe: RegistrationProbe,
    /// Files to write (path, text).
    pub files: Vec<(PathBuf, String)>,
    /// Commands that put it in place, in order (after the files are written).
    pub install: Vec<Vec<String>>,
    /// Commands that take it away, in order (before the files are removed).
    pub remove: Vec<Vec<String>>,
    /// Commands to run after the files are removed.
    pub after_remove: Vec<Vec<String>>,
}

/// What to schedule: `program args...` every `every` seconds, with `env`, its output
/// appended to `log`.
#[derive(Debug, Clone)]
pub struct Job<'a> {
    pub key: &'a str,
    pub program: &'a Path,
    pub args: &'a [String],
    pub env: &'a [(String, String)],
    pub every: u64,
    pub log: &'a Path,
    pub workdir: &'a Path,
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A word for a systemd unit line: quoted, with `\`, `"`, `%` and `$` escaped.
fn systemd_word(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$"))
}

/// A word for a Windows batch line: quoted; `%` doubled, `"` refused by the caller.
fn cmd_word(s: &str) -> String {
    format!("\"{}\"", s.replace('%', "%%"))
}

/// What may keep the OS (`darwin`, `linux`, `win32`) from starting a scheduled job that
/// uses `paths` (its programs, its folders), for the person told it never started. macOS: a
/// background job may not read an external disk (`/Volumes/...`) without Full Disk Access
/// for its program (launchd then ends it with exit 78 before it runs).
pub fn unstarted_hint(os: &str, paths: &[&Path]) -> Option<String> {
    match os {
        "darwin" => paths.iter().find(|p| p.starts_with("/Volumes")).map(|p| {
            format!(
                "{} is on an external disk: macOS lets a background job read it only with Full Disk Access for the program (System Settings > Privacy & Security > Full Disk Access: add the cpt that runs the loops)",
                p.display()
            )
        }),
        _ => None,
    }
}

/// The schedule of `job` on `os`. `home`: the user's home; `uid`: their user id (macOS);
/// `state`: cpt's state folder (Windows keeps its script there).
pub fn schedule(os: &str, job: &Job, home: &Path, uid: u32, state: &Path) -> Result<Schedule, String> {
    let every = job.every.max(60);
    let mut words = vec![job.program.to_string_lossy().into_owned()];
    words.extend(job.args.iter().cloned());
    if words.iter().chain(job.env.iter().map(|(_, v)| v)).any(|w| w.contains(['\n', '\r', '\0'])) {
        return Err("a scheduled command has no line breaks in its words".into());
    }
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
    match os {
        "darwin" => {
            let label = format!("com.cpt.{}", job.key);
            let plist = home.join("Library/LaunchAgents").join(format!("{label}.plist"));
            let args: String = words.iter().map(|w| format!("    <string>{}</string>\n", xml(w))).collect();
            let env: String = job.env.iter().map(|(k, v)| format!("    <key>{}</key><string>{}</string>\n", xml(k), xml(v))).collect();
            let text = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
                 <plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{}</string>\n  <key>ProgramArguments</key>\n  <array>\n{args}  </array>\n\
                 \x20 <key>EnvironmentVariables</key>\n  <dict>\n{env}  </dict>\n  <key>WorkingDirectory</key><string>{}</string>\n\
                 \x20 <key>StartInterval</key><integer>{every}</integer>\n  <key>RunAtLoad</key><true/>\n\
                 \x20 <key>StandardOutPath</key><string>{log}</string>\n  <key>StandardErrorPath</key><string>{log}</string>\n</dict>\n</plist>\n",
                xml(&label),
                xml(&job.workdir.to_string_lossy()),
                log = xml(&job.log.to_string_lossy()),
            );
            let p = plist.to_string_lossy().into_owned();
            Ok(Schedule {
                probe: RegistrationProbe::Launchd { service: format!("gui/{uid}/{label}") },
                name: label.clone(),
                files: vec![(plist, text)],
                install: vec![vec!["launchctl".into(), "bootstrap".into(), format!("gui/{uid}"), p]],
                remove: vec![vec!["launchctl".into(), "bootout".into(), format!("gui/{uid}/{label}")]],
                after_remove: vec![],
            })
        }
        "linux" => {
            let name = format!("cpt-{}", job.key);
            let dir = home.join(".config/systemd/user");
            let env: String = job.env.iter().map(|(k, v)| format!("Environment={}\n", systemd_word(&format!("{k}={v}")))).collect();
            let log = job.log.to_string_lossy();
            let service = format!(
                "[Unit]\nDescription=cpt: {}\n\n[Service]\nType=oneshot\nWorkingDirectory={}\n{env}ExecStart={}\nStandardOutput=append:{log}\nStandardError=append:{log}\n",
                job.args.join(" "),
                systemd_word(&job.workdir.to_string_lossy()),
                words.iter().map(|w| systemd_word(w)).collect::<Vec<_>>().join(" "),
            );
            let timer = format!("[Unit]\nDescription=cpt: every {every}s\n\n[Timer]\nOnBootSec=2min\nOnUnitActiveSec={every}s\nUnit={name}.service\n\n[Install]\nWantedBy=timers.target\n");
            Ok(Schedule {
                probe: RegistrationProbe::Systemd { timer: format!("{name}.timer") },
                name: name.clone(),
                files: vec![(dir.join(format!("{name}.service")), service), (dir.join(format!("{name}.timer")), timer)],
                install: vec![s(&["systemctl", "--user", "daemon-reload"]), s(&["systemctl", "--user", "enable", "--now", &format!("{name}.timer")])],
                remove: vec![s(&["systemctl", "--user", "disable", "--now", &format!("{name}.timer")])],
                after_remove: vec![s(&["systemctl", "--user", "daemon-reload"])],
            })
        }
        "win32" => {
            let name = format!("cpt-{}", job.key);
            if words.iter().chain(job.env.iter().map(|(_, v)| v)).any(|w| w.contains('"')) {
                return Err("a scheduled command on Windows has no '\"' in its words".into());
            }
            let script = state.join("schedule").join(format!("{name}.cmd"));
            let env: String = job.env.iter().map(|(k, v)| format!("set \"{k}={}\"\r\n", v.replace('%', "%%"))).collect();
            let text = format!(
                "@echo off\r\n{env}cd /d {}\r\n{} >> {} 2>&1\r\n",
                cmd_word(&job.workdir.to_string_lossy()),
                words.iter().map(|w| cmd_word(w)).collect::<Vec<_>>().join(" "),
                cmd_word(&job.log.to_string_lossy()),
            );
            let minutes = (every / 60).clamp(1, 1439).to_string();
            let tr = format!("\"{}\"", script.to_string_lossy());
            Ok(Schedule {
                name: name.clone(),
                probe: RegistrationProbe::TaskScheduler { name: name.clone() },
                files: vec![(script, text)],
                install: vec![s(&["schtasks", "/Create", "/F", "/TN", &name, "/SC", "MINUTE", "/MO", &minutes, "/TR", &tr])],
                remove: vec![s(&["schtasks", "/Delete", "/F", "/TN", &name])],
                after_remove: vec![],
            })
        }
        _ => Err("this OS has no scheduler cpt knows: run cpt intake watch, or your own scheduler".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::RegistrationProbe;

    #[test]
    fn only_a_known_absence_is_reported_as_unregistered() {
        let mac = RegistrationProbe::Launchd { service: "gui/501/com.cpt.test".into() };
        assert_eq!(mac.registered(Some(113), "", "Could not find service"), Some(false));
        assert_eq!(mac.registered(Some(113), "", "Could not find domain"), None);
        let linux = RegistrationProbe::Systemd { timer: "cpt-test.timer".into() };
        assert_eq!(linux.registered(Some(4), "LoadState=not-found\nActiveState=inactive\n", ""), Some(false));
        assert_eq!(linux.registered(Some(1), "", "Failed to connect to bus"), None);
        assert_eq!(linux.registered(Some(0), "LoadState=loaded\nUnitFileState=disabled\nActiveState=active\n", ""), Some(true));
        let windows = RegistrationProbe::TaskScheduler { name: "cpt-test".into() };
        assert_eq!(windows.registered(Some(3), "", ""), Some(false));
        assert_eq!(windows.registered(Some(1), "", ""), None);
    }
}
