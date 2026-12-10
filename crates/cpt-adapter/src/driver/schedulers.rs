//! Built-in host scheduler plans. The caller authorizes and applies each plan.
use std::path::{Path, PathBuf};

/// One scheduled command, as the OS keeps it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Schedule {
    /// The OS's name for it (launchd label, systemd unit, task name).
    pub name: String,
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
                files: vec![(script, text)],
                install: vec![s(&["schtasks", "/Create", "/F", "/TN", &name, "/SC", "MINUTE", "/MO", &minutes, "/TR", &tr])],
                remove: vec![s(&["schtasks", "/Delete", "/F", "/TN", &name])],
                after_remove: vec![],
            })
        }
        _ => Err("this OS has no scheduler cpt knows: run cpt intake watch, or your own scheduler".into()),
    }
}
