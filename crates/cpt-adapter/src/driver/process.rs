//! Host command plans for process control, and how each OS's answers about processes
//! read (`/proc/<pid>/stat`, `tasklist`, `ps`, the PowerShell parent walk). Pure: cpt runs
//! the commands and reads the files, with its own time and size bounds, and decides what to
//! do; UNIX execution uses native signals.
/// How to stop a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// Ask it to end (SIGTERM; a plain `taskkill` on Windows).
    Ask,
    /// End it now (SIGKILL; `taskkill /F`).
    Force,
    /// End it and everything it started (its process group; `taskkill /F /T`).
    Tree,
    /// Ask it and everything it started to end (SIGTERM to its process group; a plain
    /// `taskkill /T` on Windows, which a console program does not take).
    AskTree,
}

/// Argv that stops `pid` on `os`. For [`Stop::Tree`] and [`Stop::AskTree`] on POSIX, `pid` leads its own
/// process group.
pub fn stop_argv(os: &str, pid: u32, how: Stop) -> Vec<String> {
    let p = pid.to_string();
    match (os, how) {
        ("win32", Stop::Ask) => vec!["taskkill".into(), "/PID".into(), p],
        ("win32", Stop::Force) => vec!["taskkill".into(), "/F".into(), "/PID".into(), p],
        ("win32", Stop::Tree) => vec!["taskkill".into(), "/F".into(), "/T".into(), "/PID".into(), p],
        ("win32", Stop::AskTree) => vec!["taskkill".into(), "/T".into(), "/PID".into(), p],
        (_, Stop::Ask) => vec!["/bin/kill".into(), "-TERM".into(), p],
        (_, Stop::Force) => vec!["/bin/kill".into(), "-KILL".into(), p],
        (_, Stop::Tree) => vec!["/bin/kill".into(), "-KILL".into(), format!("-{p}")],
        (_, Stop::AskTree) => vec!["/bin/kill".into(), "-TERM".into(), format!("-{p}")],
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

/// macOS: the variable Foundation takes the home folder from (it reads the user database,
/// not `HOME`; Vision keeps its cache in `~/Library/Caches/<program>`).
pub const FOUNDATION_HOME: &str = "CFFIXED_USER_HOME";

/// The variables besides `HOME` a program on `os` takes its home folder from: a program
/// given a home of its own needs them pointed there too.
pub fn home_aliases(os: &str) -> &'static [&'static str] {
    match os {
        "darwin" => &[FOUNDATION_HOME],
        _ => &[],
    }
}

/// The file that tells about `pid` on Linux: `/proc/<pid>/stat`.
pub fn proc_stat_path(pid: u32) -> String {
    format!("/proc/{pid}/stat")
}

/// The fields of `/proc/<pid>/stat` after the command name (which may hold spaces and
/// parentheses): state is [0], parent [1], start time (clock ticks after boot) [19].
pub fn proc_stat_fields(stat: &str) -> Option<Vec<&str>> {
    let rest = &stat[stat.rfind(')')? + 1..];
    Some(rest.split_whitespace().collect())
}

/// Whether a `/proc/<pid>/stat` says the process runs (a zombie does not; an unreadable
/// answer does not).
pub fn proc_stat_alive(stat: &str) -> bool {
    proc_stat_fields(stat).map(|f| f.first() != Some(&"Z")).unwrap_or(false)
}

/// The parent a `/proc/<pid>/stat` names.
pub fn proc_stat_parent(stat: &str) -> Option<u32> {
    proc_stat_fields(stat)?.get(1)?.parse::<u32>().ok()
}

/// When the process started, as a `/proc/<pid>/stat` says (clock ticks after boot).
pub fn proc_stat_started(stat: &str) -> Option<String> {
    Some(proc_stat_fields(stat)?.get(19)?.to_string())
}

/// Whether a `tasklist /FO CSV /NH` answer lists `pid`.
pub fn tasklist_has(out: &str, pid: u32) -> bool {
    let want = format!("\"{pid}\"");
    out.lines().any(|l| l.split(',').nth(1) == Some(want.as_str()))
}

/// Whether the answer of [`alive_argv`] on `os` says `pid` runs: Windows lists it; elsewhere
/// the command succeeds.
pub fn alive_answer(os: &str, stdout: &str, success: bool, pid: u32) -> bool {
    match os {
        "win32" => tasklist_has(stdout, pid),
        _ => success,
    }
}

/// The parent a successful [`parents_argv`] printed on POSIX (`ps -o ppid=`). `None`: not a
/// number (the look-up's output is not trusted).
pub fn parent_answer(stdout: &str) -> Option<u32> {
    stdout.trim().parse::<u32>().ok()
}

/// What Windows' [`parents_argv`] printed, read: the parents, nearest first, up to `max`, and
/// whether the chain's end was reached. Windows must positively report the end (a zero as
/// the last line of a successful run); any complete prefix is kept even on failure, since a
/// launch in it is sufficient evidence.
pub fn windows_parents(stdout: &str, success: bool, max: usize) -> (Vec<u32>, bool) {
    let mut out = Vec::new();
    let mut lines = stdout.lines();
    while let Some(line) = lines.next() {
        let Ok(pid) = line.trim().parse::<u32>() else { break };
        if pid == 0 {
            if success && lines.next().is_none() {
                return (out, true);
            }
            break;
        }
        if out.len() == max {
            break;
        }
        out.push(pid);
    }
    (out, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proc_stat_reads_past_a_command_name_with_spaces_and_parentheses() {
        let stat = "123 (my (odd) prog) S 77 123 123 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 1 0 98765 0 0";
        let f = proc_stat_fields(stat).unwrap();
        assert_eq!((f[0], f[1], f[19]), ("S", "77", "98765"));
        assert!(proc_stat_alive(stat));
        assert_eq!(proc_stat_parent(stat), Some(77));
        assert_eq!(proc_stat_started(stat).as_deref(), Some("98765"));
        let zombie = "9 (z) Z 1 9 9 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 5 0 0";
        assert!(!proc_stat_alive(zombie));
        assert!(!proc_stat_alive("") && !proc_stat_alive("no parenthesis S 1"), "an unreadable answer is not a process");
        for bad in ["", "no parenthesis S 1", "1 (cut) S"] {
            assert_eq!(proc_stat_parent(bad), None);
            assert_eq!(proc_stat_started(bad), None);
        }
        assert_eq!(proc_stat_parent("1 (x) S notanumber"), None);
        assert_eq!(proc_stat_path(42), "/proc/42/stat");
    }

    #[test]
    fn a_tasklist_answer_lists_a_pid_only_in_its_column() {
        assert!(tasklist_has("\"cpt.exe\",\"4242\",\"Console\",\"1\",\"9,000 K\"\r\n", 4242));
        assert!(!tasklist_has("INFO: No tasks are running which match the specified criteria.", 4242));
        assert!(!tasklist_has("\"4242\",\"7\",\"Console\"\r\n", 4242), "the image name is not the pid");
        assert!(!tasklist_has("\"cpt.exe\",\"42420\",\"Console\"\r\n", 4242));
        assert!(alive_answer("win32", "\"cpt.exe\",\"4242\",\"Console\"", false, 4242), "Windows reads the list, not the status");
        assert!(!alive_answer("win32", "", true, 4242));
        assert!(alive_answer("darwin", "", true, 4242) && !alive_answer("darwin", "\"x\",\"4242\"", false, 4242));
    }

    #[test]
    fn a_ps_parent_is_a_number_or_nothing() {
        assert_eq!(parent_answer("  77\n"), Some(77));
        assert_eq!(parent_answer(""), None);
        assert_eq!(parent_answer("77 88"), None);
        assert_eq!(parent_answer("-1"), None);
    }

    #[test]
    fn windows_requires_a_successful_explicit_end_and_keeps_the_valid_prefix() {
        assert_eq!(windows_parents("7\r\n2\r\n0\r\n", true, 2), (vec![7, 2], true));
        assert_eq!(windows_parents("", true, 64), (vec![], false));
        for (output, success) in [("7", true), ("7\nbad\n0", true), ("7\n0\n3", true), ("7\n0", false), ("7", false)] {
            assert_eq!(windows_parents(output, success, 64), (vec![7], false), "{output:?} {success}");
        }
        assert_eq!(windows_parents("7\n2\n0", true, 1), (vec![7], false));
    }

    #[test]
    fn only_macos_takes_its_home_from_another_variable_too() {
        assert_eq!(home_aliases("darwin"), ["CFFIXED_USER_HOME"]);
        assert!(home_aliases("linux").is_empty() && home_aliases("win32").is_empty());
    }
}
