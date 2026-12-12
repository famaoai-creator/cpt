//! Host command plans for process control. UNIX execution uses native signals.
/// How to stop a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// Ask it to end (SIGTERM; a plain `taskkill` on Windows).
    Ask,
    /// End it now (SIGKILL; `taskkill /F`).
    Force,
    /// End it and everything it started (its process group; `taskkill /F /T`).
    Tree,
}

/// Argv that stops `pid` on `os`. For [`Stop::Tree`] on POSIX, `pid` leads its own
/// process group.
pub fn stop_argv(os: &str, pid: u32, how: Stop) -> Vec<String> {
    let p = pid.to_string();
    match (os, how) {
        ("win32", Stop::Ask) => vec!["taskkill".into(), "/PID".into(), p],
        ("win32", Stop::Force) => vec!["taskkill".into(), "/F".into(), "/PID".into(), p],
        ("win32", Stop::Tree) => vec!["taskkill".into(), "/F".into(), "/T".into(), "/PID".into(), p],
        (_, Stop::Ask) => vec!["/bin/kill".into(), "-TERM".into(), p],
        (_, Stop::Force) => vec!["/bin/kill".into(), "-KILL".into(), p],
        (_, Stop::Tree) => vec!["/bin/kill".into(), "-KILL".into(), format!("-{p}")],
    }
}

/// Argv that tells whether `pid` runs (macOS; Linux reads /proc).
pub fn alive_argv(os: &str, pid: u32) -> Vec<String> {
    match os {
        "win32" => vec!["tasklist".into(), "/FI".into(), format!("PID eq {pid}"), "/NH".into(), "/FO".into(), "CSV".into()],
        _ => vec!["/bin/kill".into(), "-0".into(), pid.to_string()],
    }
}

/// Argv printing when `pid` started (macOS, Windows; Linux reads /proc).
pub fn started_argv(os: &str, pid: u32) -> Vec<String> {
    match os {
        "win32" => powershell(&format!("(Get-Process -Id {pid} -ErrorAction Stop).StartTime.ToUniversalTime().ToString('o')")),
        _ => vec!["/bin/ps".into(), "-o".into(), "lstart=".into(), "-p".into(), pid.to_string()],
    }
}

/// Argv printing the parents of `pid`, nearest first, one per line (macOS: one call per
/// step, so this asks for the parent only; Windows: the chain followed by an explicit zero on completion).
pub fn parents_argv(os: &str, pid: u32) -> Vec<String> {
    match os {
        "win32" => powershell(&format!(
            r#"$p={pid}
try {{
    for ($i=0; $i -le 64; $i++) {{
        $row=Get-CimInstance Win32_Process -Filter "ProcessId=$p" -ErrorAction Stop
        if ($null -eq $row.ParentProcessId) {{ exit 1 }}
        $p=$row.ParentProcessId
        $p
        if ($p -eq 0) {{ exit 0 }}
    }}
}} catch {{ exit 1 }}
exit 1"#
        )),
        _ => vec!["/bin/ps".into(), "-o".into(), "ppid=".into(), "-p".into(), pid.to_string()],
    }
}

fn powershell(script: &str) -> Vec<String> {
    vec!["powershell.exe".into(), "-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), script.into()]
}
