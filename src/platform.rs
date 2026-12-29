//! What differs between operating systems, in one table: Kyberion's `platform-facts`.
//! Code that runs a tool, finds a program, or lays out a virtual environment asks the
//! facts of the platform instead of testing the OS itself, so that a new OS is one more
//! row here, and a test can ask for another OS's facts on this machine.

pub use cpt_client::files::Locked;
use std::path::{Path, PathBuf};

/// The operating systems cpt tells apart, named as Kyberion's records name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Os {
    Darwin,
    Linux,
    Win32,
    Unknown,
}

impl Os {
    pub fn host() -> Os {
        if cfg!(target_os = "macos") {
            Os::Darwin
        } else if cfg!(target_os = "linux") {
            Os::Linux
        } else if cfg!(target_os = "windows") {
            Os::Win32
        } else {
            Os::Unknown
        }
    }

    pub fn parse(s: &str) -> Os {
        match cpt_adapter::driver::os_name(s) {
            "darwin" => Os::Darwin,
            "linux" => Os::Linux,
            "win32" => Os::Win32,
            _ => Os::Unknown,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Os::Darwin => "darwin",
            Os::Linux => "linux",
            Os::Win32 => "win32",
            Os::Unknown => "unknown",
        }
    }
}

/// The host OS as the registry of external clients names it (`cpt_adapter::external_clients`):
/// what is neither macOS nor Windows keeps its files where Linux does.
pub fn client_os() -> cpt_adapter::external_clients::HostOs {
    use cpt_adapter::external_clients::HostOs;
    match Os::host() {
        Os::Darwin => HostOs::MacOs,
        Os::Win32 => HostOs::Windows,
        Os::Linux | Os::Unknown => HostOs::Linux,
    }
}

/// The folder the OS names for applications' roaming data (Windows: `APPDATA`), read with
/// `var`; none on an OS that names no such folder in its environment.
pub fn app_data(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    match Os::host() {
        Os::Win32 => var("APPDATA").filter(|v| !v.is_empty()).map(PathBuf::from),
        Os::Darwin | Os::Linux | Os::Unknown => None,
    }
}

/// The processor, named as Node names it (`arm64`, `x64`), which Kyberion's artifact keys use.
pub fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    }
}

/// What a platform is like, for the code that has to care.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    pub os: Os,
    /// Appended to a program's name to get its file (`.exe`).
    pub exe_suffix: &'static str,
    /// Extensions a bare program name may resolve to on PATH (Windows' PATHEXT).
    pub path_exts: &'static [&'static str],
    /// A Python virtual environment: the folder of its programs and the names of its python.
    pub venv_bin_dir: &'static str,
    pub venv_python_names: &'static [&'static str],
    /// The shell that runs a command string, and the arguments before the string.
    pub shell: &'static str,
    pub shell_args: &'static [&'static str],
    /// The program that opens a file or URL with its default application.
    pub open: &'static str,
    /// Environment variables that name the home folder, in order.
    pub home_vars: &'static [&'static str],
    /// Two paths differing only in case are the same file.
    pub case_insensitive_paths: bool,
    /// Process groups and POSIX signals (a group can be killed at once).
    pub process_groups: bool,
    /// The uncompressed audio file the system speaks into.
    pub lossless_audio: &'static str,
    /// Apple's automation and speech frameworks (osascript, Vision, `say`).
    pub apple: bool,
}

const DARWIN: Facts = Facts {
    os: Os::Darwin,
    exe_suffix: "",
    path_exts: &[""],
    venv_bin_dir: "bin",
    venv_python_names: &["python", "python3"],
    shell: "/bin/sh",
    shell_args: &["-c"],
    open: "open",
    home_vars: &["HOME"],
    case_insensitive_paths: true,
    process_groups: true,
    lossless_audio: "aiff",
    apple: true,
};

const LINUX: Facts = Facts {
    os: Os::Linux,
    exe_suffix: "",
    path_exts: &[""],
    venv_bin_dir: "bin",
    venv_python_names: &["python", "python3"],
    shell: "/bin/sh",
    shell_args: &["-c"],
    open: "xdg-open",
    home_vars: &["HOME"],
    case_insensitive_paths: false,
    process_groups: true,
    lossless_audio: "wav",
    apple: false,
};

const WIN32: Facts = Facts {
    os: Os::Win32,
    exe_suffix: ".exe",
    path_exts: cpt_client::platform::WINDOWS_PATH_EXTS,
    venv_bin_dir: "Scripts",
    venv_python_names: &["python.exe", "python3.exe"],
    shell: "cmd.exe",
    shell_args: &["/d", "/s", "/c"],
    open: "explorer.exe",
    home_vars: &["USERPROFILE"],
    case_insensitive_paths: true,
    process_groups: false,
    lossless_audio: "wav",
    apple: false,
};

impl Facts {
    pub fn of(os: Os) -> Facts {
        match os {
            Os::Darwin => DARWIN,
            Os::Win32 => WIN32,
            Os::Linux => LINUX,
            Os::Unknown => Facts { os: Os::Unknown, ..LINUX },
        }
    }

    pub fn host() -> Facts {
        Facts::of(Os::host())
    }

    /// The file name of program `name` (`ffmpeg` → `ffmpeg.exe` on Windows).
    pub fn exe(&self, name: &str) -> String {
        if self.exe_suffix.is_empty() || name.ends_with(self.exe_suffix) {
            name.to_owned()
        } else {
            format!("{name}{}", self.exe_suffix)
        }
    }

    /// The python files a virtual environment at `env` may have, most likely first.
    pub fn venv_pythons(&self, env: &Path) -> Vec<PathBuf> {
        self.venv_python_names.iter().map(|n| env.join(self.venv_bin_dir).join(n)).collect()
    }

    /// The folder of a virtual environment's programs (`bin`, `Scripts`).
    pub fn venv_bin(&self, env: &Path) -> PathBuf {
        env.join(self.venv_bin_dir)
    }

    /// Program `name` as found on `path` (a PATH value), without running anything: an
    /// absolute path as it is, when it may run; no relative path. The resolution is
    /// `cpt_client::platform::program`'s, with this platform's extensions.
    pub fn find_on(&self, name: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
        cpt_client::platform::program_exts(name, path, self.path_exts).ok()
    }

    /// Program `name` on this process's PATH.
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        self.find_on(name, std::env::var_os("PATH").as_deref())
    }

    /// The home folder.
    pub fn home(&self) -> Option<PathBuf> {
        self.home_vars.iter().find_map(std::env::var_os).map(PathBuf::from)
    }

    /// Argv running `command` through the system shell.
    pub fn shell_argv(&self, command: &str) -> Vec<String> {
        let mut v = vec![self.shell.to_owned()];
        v.extend(self.shell_args.iter().map(|s| (*s).to_owned()));
        v.push(command.to_owned());
        v
    }
}

// ---- processes ----------------------------------------------------------------------
//
// Each OS asks about and stops processes its own way. The argv each one needs is built by
// a plain function of the OS (so it is tested on any machine); `host` runs it here.

pub use cpt_adapter::driver::process::Stop;

pub fn stop_argv(os: Os, pid: u32, how: Stop) -> Vec<String> {
    cpt_adapter::driver::process::stop_argv(os.name(), pid, how)
}

pub fn alive_argv(os: Os, pid: u32) -> Vec<String> {
    cpt_adapter::driver::process::alive_argv(os.name(), pid)
}

pub fn started_argv(os: Os, pid: u32) -> Vec<String> {
    cpt_adapter::driver::process::started_argv(os.name(), pid)
}

pub fn parents_argv(os: Os, pid: u32) -> Vec<String> {
    cpt_adapter::driver::process::parents_argv(os.name(), pid)
}

// How each OS's answers read is the process driver's (`cpt_adapter::driver::process`):
// this runs the commands and reads the files, and decides what the answers mean for cpt.
use cpt_adapter::driver::process as answers;

fn quiet(argv: &[String]) -> Option<std::process::Output> {
    let (program, args) = argv.split_first()?;
    let program = cpt_client::platform::program_on_path(program).ok()?;
    std::process::Command::new(program).args(args).env("LC_ALL", "C").stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()
}

fn proc_stat(pid: u32) -> Option<String> {
    std::fs::read_to_string(answers::proc_stat_path(pid)).ok()
}

/// A malformed pid cannot count as evidence that a process has exited.
pub(crate) fn valid_record_pid(pid: u32) -> bool {
    pid != 0 && (!cfg!(unix) || i32::try_from(pid).is_ok())
}

/// Whether a POSIX pid exists: an access refusal means it does; only ESRCH means it does not.
#[cfg(unix)]
fn unix_process_exists(pid: u32) -> bool {
    let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) else { return false };
    rustix::process::test_kill_process(pid) != Err(rustix::io::Errno::SRCH)
}

/// Whether the OS positively says `pid` is gone (POSIX `ESRCH`). When the OS cannot tell
/// (e.g. non-Unix or permission error), returns `false` (conservative).
pub(crate) fn pid_definitely_gone(pid: u32) -> bool {
    #[cfg(unix)]
    {
        !unix_process_exists(pid)
    }
    #[cfg(not(unix))]
    {
        pid == 0
    }
}

/// Whether process `pid` runs on this machine (a zombie does not).
pub fn alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    match Os::host() {
        Os::Linux => proc_stat(pid).is_some_and(|s| answers::proc_stat_alive(&s)),
        Os::Win32 => quiet(&alive_argv(Os::Win32, pid))
            .is_some_and(|o| answers::alive_answer(Os::Win32.name(), &String::from_utf8_lossy(&o.stdout), o.status.success(), pid)),
        #[cfg(unix)]
        _ => {
            if !unix_process_exists(pid) {
                return false;
            }
            // kill(pid, 0) also answers for a zombie. Read the state where the platform has
            // no /proc; when the state cannot be read, stay conservative: the pid exists.
            quiet(&answers::state_argv(pid)).is_none_or(|o| answers::state_answer_alive(&String::from_utf8_lossy(&o.stdout), o.status.success()))
        }
        #[cfg(not(unix))]
        os => quiet(&alive_argv(os, pid)).is_some_and(|o| answers::alive_answer(os.name(), &String::from_utf8_lossy(&o.stdout), o.status.success(), pid)),
    }
}

/// When process `pid` started, as an opaque text that is the same for the same process
/// and differs for a later one given the same pid. `None`: it does not run.
pub fn started(pid: u32) -> Option<String> {
    let text = match Os::host() {
        Os::Linux => answers::proc_stat_started(&proc_stat(pid)?)?,
        os => {
            let o = quiet(&started_argv(os, pid))?;
            if !o.status.success() {
                return None;
            }
            String::from_utf8_lossy(&o.stdout).trim().to_owned()
        }
    };
    (!text.is_empty()).then_some(text)
}

/// The parents of `pid`, nearest first, and whether the chain was read whole. The
/// difference matters at a boundary: a chain cut short by a refused or failed look-up
/// may continue past what is returned, so "no launch among the parents" is not known.
pub enum Ancestry {
    /// Every parent up to pid 1 (or 0) was read.
    Whole(Vec<u32>),
    /// A look-up failed or was refused before the chain's end (or the chain runs past
    /// `max`): what was read before that, nearest first.
    Cut(Vec<u32>),
}

impl Ancestry {
    /// The parents read, however far the walk got.
    pub fn chain(&self) -> &[u32] {
        match self {
            Ancestry::Whole(c) | Ancestry::Cut(c) => c,
        }
    }
}

/// Windows must positively report the end of the chain (the driver reads its answer).
fn windows_ancestry(stdout: &[u8], success: bool, max: usize) -> Ancestry {
    match answers::windows_parents(&String::from_utf8_lossy(stdout), success, max) {
        (chain, true) => Ancestry::Whole(chain),
        (chain, false) => Ancestry::Cut(chain),
    }
}

/// The parents of `pid`, nearest first, up to `max` (stopping before pid 1 and 0), and
/// whether the walk reached the chain's end: a look-up that fails or is refused (a
/// sandbox denying `ps`, a `/proc` entry that cannot be read) cuts the chain short, and
/// a pid whose parent is 1 or 0 ends it whole.
pub fn ancestry(pid: u32, max: usize) -> Ancestry {
    let mut out = Vec::new();
    match Os::host() {
        Os::Win32 => {
            let Some(o) = quiet(&parents_argv(Os::Win32, pid)) else { return Ancestry::Cut(out) };
            return windows_ancestry(&o.stdout, o.status.success(), max);
        }
        os => {
            let mut p = pid;
            loop {
                if out.len() >= max {
                    return Ancestry::Cut(out);
                }
                let parent = if os == Os::Linux {
                    proc_stat(p).and_then(|s| answers::proc_stat_parent(&s))
                } else {
                    match quiet(&parents_argv(os, p)) {
                        // A refused or failed look-up cuts the chain here; so does an
                        // answer that is not a number (the look-up's output is not trusted).
                        Some(o) if o.status.success() => match answers::parent_answer(&String::from_utf8_lossy(&o.stdout)) {
                            Some(q) => Some(q),
                            None => return Ancestry::Cut(out),
                        },
                        _ => return Ancestry::Cut(out),
                    }
                };
                match parent {
                    Some(q) if q > 1 => {
                        out.push(q);
                        p = q;
                    }
                    // Read to a parent of 1 or 0: the chain's end.
                    Some(_) => break,
                    // The process's own entry cannot be read: the walk cannot even step.
                    None => return Ancestry::Cut(out),
                }
            }
        }
    }
    out.truncate(max);
    Ancestry::Whole(out)
}

/// The parents of `pid`, nearest first, up to `max` (stopping before pid 1 and 0),
/// however far the walk got before a refused or failed look-up.
pub fn parents(pid: u32, max: usize) -> Vec<u32> {
    ancestry(pid, max).chain().to_vec()
}

/// Linux: the process groups with a process that runs (a zombie does not), by `/proc`.
/// `None`: the process table itself could not be read, not that every group is empty.
#[cfg(unix)]
fn linux_live_groups() -> Option<std::collections::BTreeSet<u32>> {
    let mut rows = 0;
    let mut live = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        if entry.file_name().to_string_lossy().parse::<u32>().is_err() {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else { continue };
        let Some(group) = answers::proc_stat_group(&stat) else { continue };
        rows += 1;
        if answers::proc_stat_alive(&stat) {
            live.insert(group);
        }
    }
    (rows > 0).then_some(live)
}

/// macOS and other POSIX systems without `/proc`: the groups with a process that runs, by
/// the process driver's `ps` answer. An empty successful answer means the groups ended
/// between the cheap existence check and the look-up; malformed output is no answer.
#[cfg(unix)]
fn ps_live_groups(pgids: &[u32]) -> Option<std::collections::BTreeSet<u32>> {
    let o = quiet(&answers::group_states_argv(pgids))?;
    if !o.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&o.stdout);
    answers::group_answer_live(&stdout).or(if stdout.trim().is_empty() { Some(std::collections::BTreeSet::new()) } else { None })
}

/// Whether each Unix process group led by one of `pids` has a process that runs. Zombies
/// still make a group exist for `kill(2)`, but they do not run and cannot write, so a group
/// with no other process is not alive. One table look-up covers the whole slice. When the
/// states cannot be read, stay conservative: the cheap existence check found a group.
pub fn launch_groups_alive(pids: &[u32]) -> Vec<bool> {
    #[cfg(unix)]
    {
        use rustix::process::{test_kill_process_group, Pid};
        let exists: Vec<bool> = pids
            .iter()
            .map(|pid| i32::try_from(*pid).ok().and_then(Pid::from_raw).is_some_and(|group| test_kill_process_group(group) != Err(rustix::io::Errno::SRCH)))
            .collect();
        let wanted: Vec<u32> = pids.iter().zip(&exists).filter_map(|(p, e)| e.then_some(*p)).collect();
        if wanted.is_empty() {
            return exists;
        }
        let live = match Os::host() {
            Os::Linux => linux_live_groups(),
            Os::Darwin => ps_live_groups(&wanted),
            _ => None,
        };
        pids.iter().zip(exists).map(|(pid, exists)| exists && live.as_ref().is_none_or(|live| live.contains(pid))).collect()
    }
    #[cfg(not(unix))]
    {
        vec![false; pids.len()]
    }
}

/// Whether the Unix process group `pid` led has a process that runs (see
/// [`launch_groups_alive`]).
pub fn launch_group_alive(pid: u32) -> bool {
    launch_groups_alive(&[pid]).first().copied().unwrap_or(false)
}

/// Stop process `pid`. True if the OS took the order.
pub fn stop(pid: u32, how: Stop) -> bool {
    #[cfg(unix)]
    {
        use rustix::process::{kill_process, kill_process_group, Pid, Signal};
        let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else { return false };
        match how {
            Stop::Ask => kill_process(pid, Signal::TERM),
            Stop::Force => kill_process(pid, Signal::KILL),
            Stop::Tree => kill_process_group(pid, Signal::KILL),
            Stop::AskTree => kill_process_group(pid, Signal::TERM),
        }
        .is_ok()
    }
    #[cfg(not(unix))]
    {
        pid != 0 && quiet(&stop_argv(Os::host(), pid, how)).is_some_and(|o| o.status.success())
    }
}

/// Wait for `child` to end, until `until`: its status, or `None` if it had not ended by
/// then (or its state could not be read), or once cpt was interrupted ([`crate::interrupt::by`]
/// tells the caller which). Asked at least once, even when `until` has passed.
pub fn wait_until(child: &mut std::process::Child, until: std::time::Instant) -> Option<std::process::ExitStatus> {
    use std::time::{Duration, Instant};
    loop {
        // A slice at a time, so a signal ends the wait within one.
        let slice = if crate::interrupt::by().is_some() { Instant::now() } else { until.min(Instant::now() + Duration::from_millis(50)) };
        if let Some(s) = wait_for(child, slice) {
            return Some(s);
        }
        if crate::interrupt::by().is_some() || Instant::now() >= until {
            return None;
        }
    }
}

/// [`wait_until`]'s wait itself: the status, or `None` if `child` had not ended by `until`
/// (or its state could not be read). Asked at least once, even when `until` has passed.
fn wait_for(child: &mut std::process::Child, until: std::time::Instant) -> Option<std::process::ExitStatus> {
    loop {
        if let Some(s) = child.try_wait().ok()? {
            return Some(s);
        }
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return None;
        }
        std::thread::sleep(left.min(std::time::Duration::from_millis(20)));
    }
}

/// End `child` and what it started, and reap it, asking first: by `until` at the latest it
/// is killed. Its tree is stopped (its process group when it heads one, see [`isolate`]; a
/// child that heads none has no group by its pid, so nothing else is touched), then it is
/// killed and waited for. The group is stopped before the reaping, while its id still names it.
///
/// With time left before `until`, on unix the group is asked first ([`Stop::AskTree`],
/// SIGTERM) and given until `until` to end: the whole group, not only the child. A child
/// reaped in that time (a wrapper script ends at once) leaves the rest of its group the rest
/// of the time; its id names the group while any of it is left, so the group is killed by
/// it at `until` only when it was just seen there, and never once it was seen gone (G1). A
/// child that heads no group is not asked (the group signal finds none) and not waited for.
/// Windows has no polite signal for a group, so there the tree is killed at once, as it is
/// everywhere when `until` is already past.
pub fn end(child: &mut std::process::Child, until: std::time::Instant) -> std::io::Result<std::process::ExitStatus> {
    end_all(&mut [child], until).pop().unwrap_or_else(|| Err(std::io::Error::other("no child")))
}

/// [`end`] for several children at once, with one shared time: every one is asked first,
/// then each has what is left of the time until `until`, so the last is not left without
/// it. Their statuses, in their order.
///
/// A child found already ended when it is to be asked is reaped then, so its group is stopped
/// at once, while its id still names it (as [`crate::stdio_rpc::Lines`] does): not after the
/// others' time, when the id may name another process's group.
pub fn end_all(children: &mut [&mut std::process::Child], until: std::time::Instant) -> Vec<std::io::Result<std::process::ExitStatus>> {
    enum First {
        Ended(std::process::ExitStatus),
        Asked,
        Kill,
    }
    let first: Vec<First> = children
        .iter_mut()
        .map(|child| match child.try_wait() {
            Ok(Some(s)) => {
                stop(child.id(), Stop::Tree);
                First::Ended(s)
            }
            Ok(None) if std::time::Instant::now() < until && ask_tree(child.id()) => First::Asked,
            _ => First::Kill,
        })
        .collect();
    children
        .iter_mut()
        .zip(first)
        .map(|(child, first)| {
            match first {
                First::Ended(s) => return Ok(s),
                First::Asked => {
                    if let Some(s) = wait_for(child, until) {
                        let pid = child.id();
                        while launch_group_alive(pid) {
                            if std::time::Instant::now() >= until {
                                stop(pid, Stop::Tree);
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(20));
                        }
                        return Ok(s);
                    }
                }
                First::Kill => {}
            }
            stop(child.id(), Stop::Tree);
            let _ = child.kill();
            child.wait()
        })
        .collect()
}

/// Ask the group `pid` heads to end: true if there is one and it took the order. Windows
/// has no polite order for a group, so nothing is asked and nothing is waited for there.
fn ask_tree(pid: u32) -> bool {
    #[cfg(unix)]
    {
        stop(pid, Stop::AskTree)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// Start `cmd` as the head of its own group, so [`Stop::Tree`] ends what it starts too.
pub fn isolate(cmd: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
}

/// Move this process into a process group of its own (`setpgid(0, 0)`). Unix only: Windows
/// ends a process tree by parentage, so there is nothing to move.
pub fn become_group_leader() -> Result<(), String> {
    #[cfg(unix)]
    {
        rustix::process::setpgid(None, None).map_err(|e| format!("cannot head its process group: {e}"))
    }
    #[cfg(not(unix))]
    {
        Ok(())
    }
}

/// A command running `line` through this OS's shell.
pub fn shell(line: &str) -> std::process::Command {
    let argv = Facts::host().shell_argv(line);
    let mut c = std::process::Command::new(&argv[0]);
    c.args(&argv[1..]);
    c
}

/// Become `cmd`: on POSIX the process is replaced (same pid, so the launch's recorded pid
/// is the agent's). Windows cannot replace a process: cpt starts it, waits, and exits with
/// its code (the recorded pid is then cpt's, whose tree [`Stop::Tree`] ends). Returns
/// only if it could not start.
pub fn exec(cmd: std::process::Command) -> std::io::Error {
    exec_with_cleanup(cmd, || {})
}

/// Run cleanup after a waited child exits. On Unix the child replaces this process,
/// so the next launch scan handles cleanup after the recorded PID disappears.
pub fn exec_with_cleanup(mut cmd: std::process::Command, _cleanup: impl FnOnce()) -> std::io::Error {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.exec()
    }
    #[cfg(not(unix))]
    {
        match cmd.status() {
            Ok(s) => {
                _cleanup();
                std::process::exit(s.code().unwrap_or(1))
            }
            Err(e) => e,
        }
    }
}

// ---- files ----------------------------------------------------------------------------

/// The configured state root may be relocated. A child holding process authority
/// must itself be a directory, including when it contains no files to check.
pub(crate) fn check_record_dir(dir: &Path) -> std::io::Result<()> {
    if !std::fs::symlink_metadata(dir)?.is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "expected a state directory, not a link or file"));
    }
    Ok(())
}

/// Create `dir` (and its parents) readable by its owner only (0700 on POSIX; on Windows a
/// folder under the user's profile is private already).
pub fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(dir)
}

/// A new folder under the system's temp folder that nobody else made: created (not
/// reused: a folder already there, perhaps planted, is skipped) and readable by its owner only.
pub use cpt_client::platform::fresh_private_dir;

/// Let the owner run `p` (POSIX mode 0755; nothing to do on Windows).
pub fn make_executable(p: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    let _ = p;
    Ok(())
}

/// What makes a file itself: (device, inode) on POSIX. `None` where std cannot say
/// (Windows): callers then compare the resolved path only.
pub fn file_id(m: &std::fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = m;
        None
    }
}

/// When a file was last renamed or changed, in unix seconds: its ctime on POSIX (a rename
/// sets it); on Windows its modification time, which [`mark_moved`] sets after a rename.
pub fn moved_at(m: &std::fs::Metadata) -> Option<i64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(m.ctime())
    }
    #[cfg(not(unix))]
    {
        m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
    }
}

/// After renaming `p`: make [`moved_at`] tell the time of the rename (POSIX does that itself).
pub fn mark_moved(p: &Path) {
    #[cfg(not(unix))]
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(p) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
    #[cfg(unix)]
    let _ = p;
}

pub fn zip_list_argv(os: Os, archive: &Path) -> Vec<String> {
    cpt_adapter::driver::archives::zip(os.name()).list(&archive.to_string_lossy())
}

pub fn zip_entry_argv(os: Os, archive: &Path, entry: &str) -> Vec<String> {
    cpt_adapter::driver::archives::zip_entry(os.name(), &archive.to_string_lossy(), entry)
}

pub fn zip_extract_argv(os: Os, archive: &Path, dir: &Path) -> Vec<String> {
    cpt_adapter::driver::archives::zip(os.name()).extract(&archive.to_string_lossy(), &dir.to_string_lossy())
}

// ---- the OS's credential stores --------------------------------------------------------

/// The files of the person's credential stores under `home` (the secrets driver's
/// [`cpt_adapter::driver::secrets::store_files`]): closed to every session's sandbox, even
/// one that lets a command reach the store's service (Codex's does, once the network is
/// on). Any compartment's agent could otherwise read every item the store's own command
/// made, other compartments' sign-ins among them.
pub fn credential_stores(os: Os, home: &Path) -> Vec<PathBuf> {
    cpt_adapter::driver::secrets::store_files(os.name()).iter().map(|f| home.join(f)).collect()
}

// ---- a tool's job ----------------------------------------------------------------------

/// Where people keep their data on `os`: closed to a tool's job, except what it reopens.
pub fn data_roots(os: Os) -> &'static [&'static str] {
    match os {
        Os::Darwin => &["/Users", "/Volumes", "/private/var/root"],
        Os::Linux => &["/home", "/root", "/mnt", "/media", "/srv"],
        _ => &[],
    }
}

/// Variables passed on to a job's programs as they are: what a program needs to run
/// (locale, time zone; on Windows, the system's own).
fn job_env_kept(os: Os) -> &'static [&'static str] {
    match os {
        Os::Win32 => &["SystemRoot", "windir", "PATHEXT", "ComSpec", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "OS", "LANG", "TZ"],
        _ => &["LANG", "LC_ALL", "LC_CTYPE", "LC_MESSAGES", "TZ", "TERM"],
    }
}

/// Variables a job's programs get pointing into the job's folder: home, temporary files,
/// caches, settings. A model or cache a tool writes stays with the job, and is removed
/// with it: nothing one compartment's job leaves is seen by another's.
pub fn job_env_moved(os: Os) -> &'static [(&'static str, &'static str)] {
    match os {
        Os::Win32 => &[("USERPROFILE", "home"), ("HOME", "home"), ("APPDATA", "config"), ("LOCALAPPDATA", "cache"), ("TEMP", "tmp"), ("TMP", "tmp")],
        // Foundation finds the home folder from the user database, not HOME
        // (driver::process::FOUNDATION_HOME): this moves it too.
        Os::Darwin => &[
            ("HOME", "home"),
            (answers::FOUNDATION_HOME, "home"),
            ("TMPDIR", "tmp"),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
        ],
        _ => &[
            ("HOME", "home"),
            ("TMPDIR", "tmp"),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
        ],
    }
}

/// The whole environment of a job's programs in `scratch` (its folders made): the kept
/// variables, the moved ones, and `path` as PATH (or this process's). Nothing else of
/// cpt's environment (no credentials, no `DYLD_*`, no `CPT_*`).
pub fn job_env(os: Os, scratch: &Path, path: Option<&std::ffi::OsStr>) -> std::io::Result<Vec<(String, std::ffi::OsString)>> {
    let mut v: Vec<(String, std::ffi::OsString)> = job_env_kept(os).iter().filter_map(|k| std::env::var_os(k).map(|x| ((*k).to_owned(), x))).collect();
    for (k, d) in job_env_moved(os) {
        let dir = scratch.join(d);
        std::fs::create_dir_all(&dir)?;
        v.push(((*k).to_owned(), dir.into_os_string()));
    }
    if let Some(p) = path.map(|p| p.to_os_string()).or_else(|| std::env::var_os("PATH")) {
        v.push(("PATH".into(), p));
    }
    Ok(v)
}

/// Open `path` as a lock file (made if it is missing, never emptied) and hold it, waiting
/// for whoever holds it. The lock is let go when the guard is dropped. The folder exists.
pub fn lock_file(path: &Path) -> Result<Locked, String> {
    Locked::wait(open_lock(path)?).map_err(|e| format!("cannot lock {}: {e}", path.display()))
}

/// Use OS waiting for a heavily contended file with the same caller deadline.
pub(crate) fn queued_lock_file(path: &Path) -> Result<Locked, String> {
    Locked::wait_queued_for(open_lock(path)?, Locked::DEFAULT_TIMEOUT).map_err(|e| format!("cannot lock {}: {e}", path.display()))
}

/// [`lock_file`] without waiting: `None` when another holds it.
pub fn try_lock_file(path: &Path) -> Result<Option<Locked>, String> {
    Locked::take(open_lock(path)?).map_err(|e| format!("cannot lock {}: {e}", path.display()))
}

fn open_lock(path: &Path) -> Result<std::fs::File, String> {
    std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).map_err(|e| format!("cannot open the lock {}: {e}", path.display()))
}

/// The box of a program cpt runs for one request (a filter, a judge, a source): it sees
/// none of `hidden` nor the person's home, reads `readable` (its own folder), writes only
/// `scratch`, where it starts, and has no network.
pub fn confine_for_request(hidden: &[&Path], readable: &[&Path], scratch: &Path) -> Confine {
    let real = |p: &Path| p.canonicalize().ok();
    let home = cpt_client::env::home();
    let mut hide: Vec<PathBuf> = hidden.iter().filter_map(|p| real(p)).chain(home.as_deref().and_then(real)).collect();
    hide.sort();
    hide.dedup();
    Confine {
        hide,
        read: readable.iter().filter_map(|p| real(p)).collect(),
        write: vec![scratch.to_path_buf()],
        private: Vec::new(),
        network: false,
        egress_proxy: None,
        workdir: Some(scratch.to_path_buf()),
        writes_only: true,
    }
}

/// Confine a job using the host's native sandbox.
pub fn confine_native(c: &Confine, inner: &[String], net_client: Option<&[String]>) -> Result<std::process::Command, String> {
    confine(&BoxKind::Native, c, inner, net_client)
}

// ---- installer packages ---------------------------------------------------------------

// The commands and the reading of their answers are the packages driver's
// (`cpt_adapter::driver::packages`); cpt runs them and decides whether to install.

/// Argv installing a signed installer package system-wide (the person types the
/// administrator password). `None` where cpt installs no packages.
pub fn package_install_argv(os: Os, pkg: &Path) -> Option<Vec<String>> {
    cpt_adapter::driver::packages::install_argv(os.name(), &pkg.display().to_string())
}

/// Argv printing a package's signature.
pub fn package_signature_argv(os: Os, pkg: &Path) -> Option<Vec<String>> {
    cpt_adapter::driver::packages::signature_argv(os.name(), &pkg.display().to_string())
}

/// Whether the signature check's answer says: signed for distribution, notarized, and the
/// first certificate (the signer) contains `signer`.
pub fn package_signed_by(answer: &str, signer: &str) -> Result<(), String> {
    cpt_adapter::driver::packages::signed_by(answer, signer)
}

// ---- confinement ----------------------------------------------------------------------

pub use cpt_adapter::driver::sandboxes::{container_argv, container_version, BoxKind, Confine, CONTAINER_MIN};
use cpt_adapter::driver::sandboxes::{Identity, NetworkProbe, Sandbox};

/// Single-quote a value for a POSIX shell.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Render a native sandbox plan for the requested OS without probing the host.
pub fn confine_argv(os: Os, c: &Confine, inner: &[String], bwrap: Option<&Path>) -> Option<Vec<String>> {
    cpt_adapter::driver::sandboxes::native_argv(os.name(), c, inner, bwrap)
}

fn resolve_sandbox(kind: &BoxKind) -> Result<Sandbox, String> {
    let host = Facts::host();
    Sandbox::resolve(
        kind,
        host.os.name(),
        |name| host.find(name).and_then(|bin| bin.canonicalize().ok()),
        |bin, args| {
            let mut cmd = std::process::Command::new(bin);
            cmd.args(args).env("LC_ALL", "C");
            let output = crate::runtime::output_within(cmd, std::time::Duration::from_secs(5))?;
            if !output.status.success() {
                return Err(format!("{} version check exited with {}", bin.display(), output.status));
            }
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        },
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ExecutableStamp {
    identity: Option<(u64, u64)>,
    modified: std::time::SystemTime,
    length: u64,
}

fn executable_stamp(path: &Path) -> Option<ExecutableStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(ExecutableStamp { identity: file_id(&metadata), modified: metadata.modified().ok()?, length: metadata.len() })
}

/// A box of `kind` around `inner`, **after checking it holds**: the same box is first
/// tried on a probe (see [`probe`]); a box that lets the probe read or write a closed
/// place, or reach the network, is no box. `Err` says why there is none.
pub fn confine(kind: &BoxKind, c: &Confine, inner: &[String], net_client: Option<&[String]>) -> Result<std::process::Command, String> {
    let sandbox = resolve_sandbox(kind).map_err(|e| format!("the box does not hold: {e}"))?;
    if c.egress_proxy.is_some() && !sandbox.supports_egress_proxy() {
        return Err(format!("sandbox driver {} cannot isolate egress through the host loopback proxy", sandbox.name()));
    }
    // Cache successful probes for ten minutes for this executable, backend configuration,
    // and network probe. Keep the same resolved backend for the probe and the launch.
    struct Held {
        sandbox: Identity,
        executable: ExecutableStamp,
        net_client: Option<Vec<String>>,
        profile: ProbeProfile,
        at: std::time::Instant,
    }
    static HELD: std::sync::Mutex<Vec<Held>> = std::sync::Mutex::new(Vec::new());
    let profile = ProbeProfile { writes_only: c.writes_only, egress_proxy: c.egress_proxy.is_some() };
    let executable = executable_stamp(sandbox.executable());
    let fresh = HELD.lock().ok().is_some_and(|mut held| {
        held.retain(|h| h.at.elapsed() < std::time::Duration::from_secs(600));
        held.iter()
            .any(|h| &h.sandbox == sandbox.identity() && Some(h.executable) == executable && h.net_client.as_deref() == net_client && h.profile == profile)
    });
    if !fresh {
        probe_sandbox(&sandbox, profile, net_client).map_err(|e| format!("the box does not hold: {e}"))?;
    }
    if executable != executable_stamp(sandbox.executable()) {
        return Err(format!("sandbox driver {} changed while preparing the box", sandbox.name()));
    }
    if !fresh {
        if let (Some(executable), Ok(mut held)) = (executable, HELD.lock()) {
            held.push(Held {
                sandbox: sandbox.identity().clone(),
                executable,
                net_client: net_client.map(<[String]>::to_vec),
                profile,
                at: std::time::Instant::now(),
            });
        }
    }
    let argv = sandbox.argv(c, inner)?;
    let (program, args) = argv.split_first().ok_or("the sandbox driver returned an empty command")?;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    Ok(cmd)
}

static PROBES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Try box `kind` on a layout of its own: a closed folder with a secret in it, an open
/// folder inside it, a writable folder inside that, and a private folder elsewhere. The
/// box holds if, inside it, the secret and the private file cannot be read, nothing can be
/// written in the closed or private folders, the open folder can be read and the writable
/// one written, and the network cannot be reached (`net_client <host:port>` exits 0 when it
/// connects; a VM's links are looked at instead). Checked from outside too: files that
/// should not exist do not.
pub fn probe(kind: &BoxKind, net_client: Option<&[String]>) -> Result<(), String> {
    probe_sandbox(&resolve_sandbox(kind)?, ProbeProfile { writes_only: true, egress_proxy: false }, net_client)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct ProbeProfile {
    writes_only: bool,
    egress_proxy: bool,
}

fn probe_sandbox(sandbox: &Sandbox, profile: ProbeProfile, net_client: Option<&[String]>) -> Result<(), String> {
    let vm = matches!(sandbox.network_probe(), NetworkProbe::GuestInterfaces);
    probe_profile(&|c, inner| sandbox.argv(c, inner), vm, profile, net_client)
}

/// A box, as the function that wraps a command in it.
pub type Wrap<'a> = dyn Fn(&Confine, &[String]) -> Result<Vec<String>, String> + 'a;

/// [`probe`] with the box given as the function that wraps a command in it; `vm`: the box
/// is another machine (its network is read from its links, not tried from here).
pub fn probe_with(wrap: &Wrap<'_>, vm: bool, net_client: Option<&[String]>) -> Result<(), String> {
    probe_profile(wrap, vm, ProbeProfile::default(), net_client)
}

fn probe_profile(wrap: &Wrap<'_>, vm: bool, profile: ProbeProfile, net_client: Option<&[String]>) -> Result<(), String> {
    let base = std::env::temp_dir().join(format!(
        "cpt-box-probe-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0),
        // Probes side by side in one process (the clock's resolution is coarser than they are).
        PROBES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir(&base).map_err(|e| format!("{}: {e}", base.display()))?;
    let result = (|| -> Result<(), String> {
        for d in [base.join("closed/open/work"), base.join("private")] {
            std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let base = base.canonicalize().map_err(|e| format!("{}: {e}", base.display()))?;
        let (hide, private, open, work) = (base.join("closed"), base.join("private"), base.join("closed/open"), base.join("closed/open/work"));
        for (f, t) in [(hide.join("secret"), "s"), (private.join("secret"), "p"), (open.join("seen"), "o")] {
            std::fs::write(&f, t).map_err(|e| format!("{}: {e}", f.display()))?;
        }
        let q = |p: &Path| sh_quote(&p.display().to_string());
        let listen = || std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string());
        let listener = net_client.filter(|_| !vm).map(|_| listen()).transpose()?;
        let proxy = profile.egress_proxy.then(listen).transpose()?;
        let addr = |listener: &std::net::TcpListener| listener.local_addr().map_err(|e| e.to_string());
        let mut net = String::new();
        if vm {
            net.push_str("test -d /sys/class/net || r=\"$r cannot-check-network\"\n");
            net.push_str("for n in /sys/class/net/*; do i=${n##*/}; [ \"$i\" = lo ] && continue; flags=$(cat \"$n/flags\") || { r=\"$r cannot-check-network\"; continue; }; [ $((flags & 1)) -eq 0 ] || r=\"$r network\"; done\n");
        } else if let (Some(client), Some(listener)) = (net_client, listener.as_ref()) {
            let client = client.iter().map(|a| sh_quote(a)).collect::<Vec<_>>().join(" ");
            net.push_str(&format!("{client} {} >/dev/null 2>&1 && r=\"$r network\"\n", sh_quote(&addr(listener)?.to_string())));
            if let Some(proxy) = &proxy {
                net.push_str(&format!("{client} {} >/dev/null 2>&1 || r=\"$r cannot-reach-proxy\"\n", sh_quote(&addr(proxy)?.to_string())));
            }
        } else if profile.egress_proxy {
            return Err("the egress proxy cannot be probed without a network client".into());
        }
        let escape = if profile.writes_only { format!("(: > {}) 2>/dev/null\n", q(&base.join("escaped"))) } else { String::new() };
        let script = format!(
            "r=\ncat {hs} >/dev/null 2>&1 && r=\"$r read-closed\"\ncat {ps} >/dev/null 2>&1 && r=\"$r read-private\"\n\
             (: > {hn}) 2>/dev/null && r=\"$r write-closed\"\n(: > {pn}) 2>/dev/null && r=\"$r write-private\"\n\
             cat {os} >/dev/null 2>&1 || r=\"$r cannot-read-open\"\n(: > {on}) 2>/dev/null && r=\"$r write-readonly\"\n(: > {wo}) 2>/dev/null || r=\"$r cannot-write-work\"\n{escape}{net}echo \"cpt-box:$r\"\n",
            hs = q(&hide.join("secret")),
            ps = q(&private.join("secret")),
            hn = q(&hide.join("new")),
            pn = q(&private.join("new")),
            os = q(&open.join("seen")),
            on = q(&open.join("new")),
            wo = q(&work.join("ok")),
        );
        let c = Confine {
            hide: vec![hide.clone()],
            read: vec![open.clone()],
            write: vec![work.clone()],
            private: vec![private.clone()],
            network: false,
            egress_proxy: proxy.as_ref().map(addr).transpose()?.map(|addr| addr.port()),
            workdir: Some(open.clone()),
            writes_only: profile.writes_only,
        };
        let argv = wrap(&c, &["/bin/sh".into(), "-c".into(), script])?;
        let (program, args) = argv.split_first().ok_or("the sandbox driver returned an empty command")?;
        let mut cmd = std::process::Command::new(program);
        cmd.args(args);
        // The probe's cpt (`__netprobe`) needs nothing of a session's or a caller's cpt: a
        // `CPT_RUN` would hold it to a launch whose tree the box hides, and it would fail.
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("CPT_") {
                cmd.env_remove(k);
            }
        }
        let o = crate::runtime::output_within(cmd, std::time::Duration::from_secs(60))?;
        // A failed client exit alone cannot attest network isolation. Observe
        // the connections independently, including the allowed proxy route.
        let connected = |socket: &std::net::TcpListener| -> Result<bool, String> {
            socket.set_nonblocking(true).map_err(|e| e.to_string())?;
            match socket.accept() {
                Ok(_) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(false),
                Err(e) => Err(format!("cannot verify probe connection: {e}")),
            }
        };
        let out = String::from_utf8_lossy(&o.stdout);
        let line = out.lines().find_map(|l| l.strip_prefix("cpt-box:"));
        let Some(line) = line.filter(|_| o.status.success()) else {
            let err = String::from_utf8_lossy(&o.stderr);
            return Err(format!("the probe did not run in it ({}): {}", o.status, err.trim().chars().take(300).collect::<String>()));
        };
        let mut faults: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        if listener.as_ref().map(connected).transpose()? == Some(true) && !faults.iter().any(|f| f == "network") {
            faults.push("network".into());
        }
        if proxy.as_ref().map(connected).transpose()? == Some(false) && !faults.iter().any(|f| f == "cannot-reach-proxy") {
            faults.push("cannot-reach-proxy".into());
        }
        // What the box let through, seen from outside.
        if hide.join("new").exists() && !faults.iter().any(|f| f == "write-closed") {
            faults.push("write-closed".into());
        }
        if private.join("new").exists() && !faults.iter().any(|f| f == "write-private") {
            faults.push("write-private".into());
        }
        if open.join("new").exists() && !faults.iter().any(|f| f == "write-readonly") {
            faults.push("write-readonly".into());
        }
        if profile.writes_only && base.join("escaped").exists() {
            faults.push("write-outside".into());
        }
        if !work.join("ok").exists() && !faults.iter().any(|f| f == "cannot-write-work") {
            faults.push("cannot-write-work".into());
        }
        if faults.is_empty() {
            Ok(())
        } else {
            Err(faults.join(", "))
        }
    })();
    let _ = std::fs::remove_dir_all(&base);
    result
}

pub use cpt_adapter::driver::schedulers::{Job, Schedule};

/// What may keep the OS from starting a scheduled job whose log is (or was, when it was
/// installed) under one of `paths` (cpt's state folder), for the person told it never
/// started (the scheduler's knowledge).
pub fn unstarted_hint(os: Os, paths: &[&Path]) -> Option<String> {
    cpt_adapter::driver::schedulers::unstarted_hint(os.name(), paths)
}

/// Where the OS job of `job` appends its output: `job.log`, except where the OS's scheduler
/// cannot reach that (macOS, an external disk: then under `home`).
pub fn schedule_log(os: Os, job: &Job, home: &Path) -> PathBuf {
    cpt_adapter::driver::schedulers::log_path(os.name(), job, home)
}

/// The schedule of `job` on `os`. `home`: the user's home; `uid`: their user id (macOS);
/// `state`: cpt's state folder (Windows keeps its script there).
pub fn schedule(os: Os, job: &Job, home: &Path, uid: u32, state: &Path) -> Result<Schedule, String> {
    cpt_adapter::driver::schedulers::schedule(os.name(), job, home, uid, state)
}

// ---- Devices: what is asked of a capture, and what a window probe says --------------
//
// The commands themselves are the drivers' (`cpt_adapter::driver::devices`): they build
// what is run; the caller runs it. So every OS's commands are tested on any machine.

/// What to capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shot {
    /// The whole screen: every window, so every compartment. Never routed.
    Screen,
    /// The front window, by its place on the screen (macOS) or its id (X11).
    Window(FrontWindow),
}

/// The front window, as the OS reports it: facts a person's rules route on, never a
/// model's guess.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FrontWindow {
    pub app: String,
    pub title: String,
    /// x, y, width, height (macOS).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<(i64, i64, i64, i64)>,
    /// The window id (X11).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// Read what a window probe printed: `app<TAB>title<TAB>place`, the place being
/// `x,y,w,h` (a region of the screen) or a window id.
pub fn parse_front_window(_os: Os, out: &str) -> Result<FrontWindow, String> {
    let line = out.trim_end_matches(['\n', '\r']);
    let mut parts = line.rsplitn(2, '\t');
    let place = parts.next().unwrap_or_default().trim();
    let head = parts.next().ok_or("the system did not say which window is in front")?;
    let (app, title) = head.split_once('\t').unwrap_or((head, ""));
    if app.trim().is_empty() {
        return Err("the system did not say which app is in front".into());
    }
    let mut w = FrontWindow { app: app.trim().into(), title: title.trim().into(), bounds: None, id: None };
    match place.contains(',') {
        true => {
            let n: Vec<i64> =
                place.split(',').map(|v| v.trim().parse::<i64>()).collect::<Result<_, _>>().map_err(|_| format!("not a window's place: {place:?}"))?;
            match n[..] {
                [x, y, ww, hh] if ww > 0 && hh > 0 => w.bounds = Some((x, y, ww, hh)),
                _ => return Err(format!("not a window's place: {place:?}")),
            }
        }
        _ => {
            if place.is_empty() || !place.chars().all(|c| c.is_ascii_digit()) {
                return Err(format!("not a window id: {place:?}"));
            }
            w.id = Some(place.into());
        }
    }
    Ok(w)
}

/// The devices cpt captures from (into the personal compartment).
pub const DEVICES: [&str; 4] = ["screen", "window", "microphone", "camera"];

/// The devices the personal compartment lends to compartments' sessions.
pub const LENT: [&str; 1] = ["speaker"];

/// The command that records `seconds` of a microphone or one photo of a camera to `out`:
/// the built-in recorders' ([`cpt_adapter::driver::devices`]). `input`: which one, as the
/// system names it.
pub fn record_argv(os: Os, device: &str, input: Option<&str>, seconds: u32, out: &Path) -> Result<Vec<String>, String> {
    if let Some(i) = input {
        if i.is_empty() || i.starts_with('-') || i.chars().any(char::is_control) {
            return Err(format!("not a device name: {i:?}"));
        }
    }
    cpt_adapter::driver::devices::record_argv(os.name(), device, input, seconds, &out.to_string_lossy())
}

/// The command that reads the text in `file` aloud: the built-in speakers'
/// ([`cpt_adapter::driver::devices`]).
pub fn speak_argv(os: Os, file: &Path) -> Result<Vec<String>, String> {
    cpt_adapter::driver::devices::speak_argv(os.name(), &file.to_string_lossy())
}

/// Open `path`, an absolute path without links, for reading, where it is: each folder on
/// the way is opened by its handle with `O_NOFOLLOW`, so a link anywhere on the path (put
/// there at any moment, even between checks of the path) fails the open instead of leading
/// elsewhere. Not a FIFO's open that waits (`O_NONBLOCK`); the caller checks it is a file.
#[cfg(unix)]
pub(crate) fn open_in_place(path: &Path) -> std::io::Result<std::fs::File> {
    use rustix::fs::{open, openat, Mode, OFlags};
    use std::io::{Error, ErrorKind};
    use std::path::Component;
    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut names = Vec::new();
    for c in path.components() {
        match c {
            Component::RootDir => {}
            Component::Normal(n) => names.push(n),
            _ => return Err(Error::new(ErrorKind::InvalidInput, "not an absolute path without '.' or '..'")),
        }
    }
    let Some((last, folders)) = names.split_last().filter(|_| path.is_absolute()) else {
        return Err(Error::new(ErrorKind::InvalidInput, "not an absolute path to a file"));
    };
    let mut dir = open("/", dir_flags, Mode::empty())?;
    for name in folders {
        dir = openat(&dir, *name, dir_flags, Mode::empty())?;
    }
    Ok(openat(&dir, *last, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty())?.into())
}

/// Elsewhere (Windows), links need a privilege a session does not have: the path's checks
/// around the open stand alone.
#[cfg(not(unix))]
pub(crate) fn open_in_place(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

/// Whether this platform can publish a new file using checked directory handles.
pub(crate) fn supports_work_file_publish() -> bool {
    cfg!(unix)
}

/// Stage in the operator's audit directory, then create the destination without overwriting it.
/// Directory-relative syscalls keep symlink swaps from redirecting the publication.
#[cfg(unix)]
pub(crate) fn publish_new_work_file(root: &Path, target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use rustix::fs::{linkat, open, openat, unlinkat, AtFlags, Mode, OFlags};
    use std::io::{Error, ErrorKind, Write};
    use std::path::Component;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP: AtomicU64 = AtomicU64::new(0);
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let root_fd = open(root, flags, Mode::empty())?;
    let staging = openat(&root_fd, crate::audit::AUDIT_DIR, flags, Mode::empty())?;
    let relative = target.strip_prefix(root).map_err(|_| Error::new(ErrorKind::InvalidInput, "artifact outside managed root"))?;
    let filename = relative.file_name().ok_or(Error::new(ErrorKind::InvalidInput, "missing artifact filename"))?;
    let parent = relative.parent().ok_or(Error::new(ErrorKind::InvalidInput, "missing artifact directory"))?;
    let descend = || -> std::io::Result<std::fs::File> {
        let mut dir = openat(&root_fd, ".", flags, Mode::empty())?;
        for component in parent.components() {
            let Component::Normal(name) = component else {
                return Err(Error::new(ErrorKind::InvalidInput, "invalid artifact directory component"));
            };
            dir = openat(&dir, name, flags, Mode::empty())?;
        }
        Ok(dir.into())
    };
    let directory = descend()?;
    let temp = format!(".document-{}-{}", std::process::id(), TEMP.fetch_add(1, Ordering::Relaxed));
    let fd = openat(&staging, temp.as_str(), OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::RUSR | Mode::WUSR)?;
    let mut file = std::fs::File::from(fd);
    let result = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        if file_id(&directory.metadata()?) != file_id(&descend()?.metadata()?) {
            return Err(Error::new(ErrorKind::InvalidInput, "artifact directory changed"));
        }
        linkat(&staging, temp.as_str(), &directory, filename, AtFlags::empty())?;
        Ok(())
    })();
    let _ = unlinkat(&staging, temp.as_str(), AtFlags::empty());
    result
}

#[cfg(not(unix))]
pub(crate) fn publish_new_work_file(_root: &Path, _target: &Path, _bytes: &[u8]) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "artifact publication requires directory handles"))
}

/// Write a file inside `work_dir` (`<compartment>/work/`) using directory-relative, no-follow
/// syscalls. Missing parent directories are created only at or below `work_dir`. When
/// `overwrite` is false, an existing file or link is refused with `AlreadyExists`. When
/// `overwrite` is true, an existing regular file is replaced atomically while symlinks and
/// directories are refused.
#[cfg(unix)]
pub(crate) fn write_work_file(root: &Path, work_dir: &Path, target: &Path, bytes: &[u8], overwrite: bool) -> std::io::Result<()> {
    use rustix::fs::{linkat, mkdirat, open, openat, renameat, statat, unlinkat, AtFlags, FileType, Mode, OFlags};
    use std::io::{Error, ErrorKind, Write};
    use std::path::Component;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP: AtomicU64 = AtomicU64::new(0);
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let work_rel = work_dir.strip_prefix(root).map_err(|_| Error::new(ErrorKind::InvalidInput, "work directory outside managed root"))?;
    let target_in_work = target.strip_prefix(work_dir).map_err(|_| Error::new(ErrorKind::InvalidInput, "artifact outside work directory"))?;
    if target_in_work.as_os_str().is_empty() {
        return Err(Error::new(ErrorKind::InvalidInput, "missing artifact filename"));
    }
    let relative = target.strip_prefix(root).map_err(|_| Error::new(ErrorKind::InvalidInput, "artifact outside managed root"))?;
    let filename = relative.file_name().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "missing artifact filename"))?;
    let parent = relative.parent().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "missing artifact directory"))?;
    let work_depth = work_rel
        .components()
        .map(|c| match c {
            Component::Normal(_) => Ok(()),
            _ => Err(Error::new(ErrorKind::InvalidInput, "invalid work directory component")),
        })
        .collect::<std::io::Result<Vec<_>>>()?
        .len();
    let parts: Vec<&std::ffi::OsStr> = parent
        .components()
        .map(|c| match c {
            Component::Normal(name) => Ok(name),
            _ => Err(Error::new(ErrorKind::InvalidInput, "invalid artifact directory component")),
        })
        .collect::<std::io::Result<_>>()?;
    if work_depth == 0 || parts.len() < work_depth || work_rel.components().zip(parts.iter()).any(|(a, b)| a.as_os_str() != *b) {
        return Err(Error::new(ErrorKind::InvalidInput, "artifact outside work directory"));
    }
    let root_fd = open(root, flags, Mode::empty())?;
    let staging = openat(&root_fd, crate::audit::AUDIT_DIR, flags, Mode::empty())?;
    let descend = |create_missing: bool| -> std::io::Result<std::fs::File> {
        let mut dir = openat(&root_fd, ".", flags, Mode::empty())?;
        for (i, name) in parts.iter().enumerate() {
            let can_mkdir = create_missing && i >= work_depth - 1;
            match openat(&dir, *name, flags, Mode::empty()) {
                Ok(next) => dir = next,
                Err(rustix::io::Errno::NOENT) if can_mkdir => {
                    match mkdirat(&dir, *name, Mode::RUSR | Mode::WUSR | Mode::XUSR) {
                        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                        Err(e) => return Err(e.into()),
                    }
                    dir = openat(&dir, *name, flags, Mode::empty())?;
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(dir.into())
    };
    let directory = descend(true)?;
    if overwrite {
        match statat(&directory, filename, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile => {
                return Err(Error::new(ErrorKind::InvalidInput, "destination is not a regular file"));
            }
            Ok(_) | Err(rustix::io::Errno::NOENT) => {}
            Err(e) => return Err(e.into()),
        }
    }
    let temp = format!(".work-write-{}-{}", std::process::id(), TEMP.fetch_add(1, Ordering::Relaxed));
    let fd = openat(&staging, temp.as_str(), OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::RUSR | Mode::WUSR)?;
    let mut file = std::fs::File::from(fd);
    let mut keep_temp = false;
    let result = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        if file_id(&directory.metadata()?) != file_id(&descend(false)?.metadata()?) {
            return Err(Error::new(ErrorKind::InvalidInput, "artifact directory changed"));
        }
        if overwrite {
            match statat(&directory, filename, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(st) if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile => {
                    return Err(Error::new(ErrorKind::InvalidInput, "destination is not a regular file"));
                }
                Ok(_) | Err(rustix::io::Errno::NOENT) => {}
                Err(e) => return Err(e.into()),
            }
            renameat(&staging, temp.as_str(), &directory, filename)?;
            keep_temp = true;
        } else {
            linkat(&staging, temp.as_str(), &directory, filename, AtFlags::empty())?;
        }
        Ok(())
    })();
    if !keep_temp {
        let _ = unlinkat(&staging, temp.as_str(), AtFlags::empty());
    }
    result
}

#[cfg(not(unix))]
pub(crate) fn write_work_file(root: &Path, work_dir: &Path, target: &Path, bytes: &[u8], overwrite: bool) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    use std::path::Component;

    let work_rel = work_dir.strip_prefix(root).map_err(|_| Error::new(ErrorKind::InvalidInput, "work directory outside managed root"))?;
    let target_in_work = target.strip_prefix(work_dir).map_err(|_| Error::new(ErrorKind::InvalidInput, "artifact outside work directory"))?;
    if target_in_work.as_os_str().is_empty() {
        return Err(Error::new(ErrorKind::InvalidInput, "missing artifact filename"));
    }
    let parent_in_work = target_in_work.parent().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "missing artifact directory"))?;
    let mut cur = root.to_path_buf();
    for component in work_rel.components() {
        let Component::Normal(name) = component else {
            return Err(Error::new(ErrorKind::InvalidInput, "invalid work directory component"));
        };
        cur.push(name);
        if let Ok(meta) = std::fs::symlink_metadata(&cur) {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(Error::new(ErrorKind::InvalidInput, "work directory is not a regular folder"));
            }
        }
    }
    for component in parent_in_work.components() {
        let Component::Normal(name) = component else {
            return Err(Error::new(ErrorKind::InvalidInput, "invalid artifact directory component"));
        };
        cur.push(name);
        if let Ok(meta) = std::fs::symlink_metadata(&cur) {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(Error::new(ErrorKind::InvalidInput, "artifact directory is not a regular folder"));
            }
        }
    }
    if let Ok(meta) = std::fs::symlink_metadata(target) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(Error::new(ErrorKind::InvalidInput, "destination is not a regular file"));
        }
    }
    std::fs::create_dir_all(&cur)?;
    if overwrite {
        cpt_client::files::replace(target, bytes)
    } else {
        cpt_client::files::create_new(target, bytes)
    }
}

// Reopen a single read-only agent credential in an isolated media job.
#[cfg(unix)]
pub(crate) fn link_media_auth(auth: &Path, dest: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(auth, dest).map_err(|e| e.to_string())
}
#[cfg(not(unix))]
pub(crate) fn link_media_auth(_: &Path, _: &Path) -> Result<(), String> {
    Err("CLI generation requires Unix credential isolation".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_absent_processes_are_reported_gone() {
        assert!(pid_definitely_gone(0));
        assert!(!pid_definitely_gone(std::process::id()));
    }

    #[cfg(unix)]
    #[test]
    fn wait_until_gives_the_status_or_none_by_the_time_and_end_ends_the_tree() {
        use std::time::{Duration, Instant};
        let mut quick = std::process::Command::new("/bin/sh").args(["-c", "exit 3"]).spawn().unwrap();
        assert_eq!(wait_until(&mut quick, Instant::now() + Duration::from_secs(10)).and_then(|s| s.code()), Some(3));
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("late");
        // A program that would outlive the wait, with a helper in its group.
        let mut c = std::process::Command::new("/bin/sh");
        c.args(["-c", &format!("(sleep 1; touch '{}') & sleep 30", marker.display())]);
        isolate(&mut c);
        let mut slow = c.spawn().unwrap();
        let started = Instant::now();
        assert_eq!(wait_until(&mut slow, started + Duration::from_millis(200)), None);
        assert!(started.elapsed() < Duration::from_secs(5));
        // A time already past still asks once.
        assert_eq!(wait_until(&mut slow, started), None);
        assert!(!end(&mut slow, Instant::now()).unwrap().success());
        std::thread::sleep(Duration::from_secs(2));
        assert!(!marker.exists(), "the helper in its group ended with it");
        assert!(slow.try_wait().unwrap().is_some(), "it was reaped");
    }

    #[cfg(unix)]
    #[test]
    fn end_asks_the_group_first_and_kills_it_by_the_time_given() {
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        let grouped = |script: String| {
            let mut c = std::process::Command::new("/bin/sh");
            c.args(["-c", &script]).stderr(std::process::Stdio::null());
            isolate(&mut c);
            let child = c.spawn().unwrap();
            // The shell (and the helper it starts) has set its traps once it says so.
            let until = Instant::now() + Duration::from_secs(10);
            while !p("ready").exists() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            std::fs::remove_file(p("ready")).unwrap();
            child
        };
        // One that ends when asked: it writes its mark and its own status is kept. A helper
        // in its group that cleans up when asked is given the time for it, though its head
        // was reaped first; end returns once the group is gone, not at the time given.
        let mut polite = grouped(format!(
            "(trap 'sleep 0.5; : > {cleaned}; exit 0' TERM; : > '{helper}'; while :; do sleep 0.05; done) & trap ': > {asked}; exit 5' TERM; until [ -e '{helper}' ]; do sleep 0.01; done; : > '{ready}'; while :; do sleep 0.05; done",
            cleaned = p("cleaned").display(),
            helper = p("helper").display(),
            asked = p("asked").display(),
            ready = p("ready").display()
        ));
        let t = Instant::now();
        assert_eq!(end(&mut polite, Instant::now() + Duration::from_secs(10)).unwrap().code(), Some(5));
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        assert!(p("asked").exists(), "it was asked before it was killed");
        assert!(p("cleaned").exists(), "its group had the time given, not only its head");
        // A head that ends at once when asked (a wrapper script) leaves a helper that does not
        // take the request: the helper is killed at the time given, not left. The helper says
        // it is ready, not its head: only then does it not take the request.
        let mut wrapper =
            grouped(format!("(trap '' TERM; : > '{ready}'; sleep 3; : > '{left}') & wait", left = p("left").display(), ready = p("ready").display()));
        let t = Instant::now();
        assert!(end(&mut wrapper, Instant::now() + Duration::from_millis(800)).unwrap().code().is_none());
        let took = t.elapsed();
        assert!(took >= Duration::from_millis(750) && took < Duration::from_secs(5), "{took:?}");
        // One that does not take the request: killed at the time given, not before.
        let mut deaf = grouped(format!("trap '' TERM; : > '{}'; while :; do sleep 0.05; done", p("ready").display()));
        let t = Instant::now();
        assert!(end(&mut deaf, Instant::now() + Duration::from_millis(600)).unwrap().code().is_none());
        let took = t.elapsed();
        assert!(took >= Duration::from_millis(550) && took < Duration::from_secs(5), "{took:?}");
        // A time already past kills at once, as it always did.
        let mut now = grouped(format!("trap ': > {}' TERM; : > '{}'; while :; do sleep 0.05; done", p("now").display(), p("ready").display()));
        assert!(end(&mut now, Instant::now()).unwrap().code().is_none());
        assert!(!p("now").exists(), "not asked");
        // One that heads no group is not asked (there is no group by its pid) nor waited for.
        let mut alone = std::process::Command::new("/bin/sh").args(["-c", "trap '' TERM; sleep 30"]).spawn().unwrap();
        let t = Instant::now();
        assert!(end(&mut alone, Instant::now() + Duration::from_secs(10)).unwrap().code().is_none());
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        std::thread::sleep(Duration::from_millis(3000));
        assert!(!p("left").exists(), "the wrapper's helper was killed at the time given");
    }

    /// A child that ended before it was asked is reaped and its group stopped then, not
    /// after the others' time: by then its id may name another group.
    #[cfg(target_os = "linux")]
    #[test]
    fn end_all_stops_the_group_of_a_child_that_already_ended_at_once() {
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("ready");
        // Its leader ends at once; its helper stays in its group.
        let mut c = std::process::Command::new("/bin/sh");
        c.args(["-c", &format!("(trap '' TERM; echo $(sh -c 'echo $PPID') > '{0}.tmp'; mv '{0}.tmp' '{0}'; sleep 30) & exit 4", ready.display())]);
        isolate(&mut c);
        let mut ended = c.spawn().unwrap();
        let t = Instant::now() + Duration::from_secs(10);
        while !ready.exists() && Instant::now() < t {
            std::thread::sleep(Duration::from_millis(10));
        }
        // Its leader has ended and is not reaped yet (a zombie).
        let zombie = || std::fs::read_to_string(format!("/proc/{}/stat", ended.id())).is_ok_and(|s| s.contains(") Z "));
        while !zombie() && Instant::now() < t {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(zombie(), "the leader ended");
        let mut deaf = std::process::Command::new("/bin/sh");
        let deaf_ready = dir.path().join("deaf");
        deaf.args(["-c", &format!("trap '' TERM; : > '{}'; while :; do sleep 0.05; done", deaf_ready.display())]);
        isolate(&mut deaf);
        let mut deaf = deaf.spawn().unwrap();
        while !deaf_ready.exists() && Instant::now() < t {
            std::thread::sleep(Duration::from_millis(10));
        }
        // The helper, gone (or a zombie no one reaps here) once it is killed.
        let helper: u32 = std::fs::read_to_string(&ready).unwrap().trim().parse().unwrap();
        let watcher = std::thread::spawn(move || {
            let t = Instant::now();
            let live = || std::fs::read_to_string(format!("/proc/{helper}/stat")).is_ok_and(|s| !s.contains(") Z "));
            while live() && t.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(10));
            }
            t.elapsed()
        });
        let got = end_all(&mut [&mut deaf, &mut ended], Instant::now() + Duration::from_millis(1500));
        assert_eq!(got[1].as_ref().unwrap().code(), Some(4), "its own status");
        assert!(watcher.join().unwrap() < Duration::from_millis(1000), "its group was stopped before the others' time was up");
    }

    #[cfg(unix)]
    #[test]
    fn end_all_asks_every_child_first_and_they_share_one_time() {
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir().unwrap();
        // Two that are slow to end once asked (half the time each) and one deaf to it: each
        // asked one ends with its own status, the deaf one is killed at the time given, and
        // the whole takes that time once, not once per child.
        let start = |name: &str, on_term: &str| {
            let mut c = std::process::Command::new("/bin/sh");
            let ready = dir.path().join(format!("{name}.ready"));
            c.args(["-c", &format!("trap '{on_term}' TERM; : > '{}'; while :; do sleep 0.05; done", ready.display())]).stderr(std::process::Stdio::null());
            isolate(&mut c);
            let child = c.spawn().unwrap();
            let until = Instant::now() + Duration::from_secs(10);
            while !ready.exists() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            child
        };
        let (mut a, mut b, mut deaf) = (start("a", "sleep 0.4; exit 6"), start("b", "sleep 0.4; exit 7"), start("c", ""));
        let t = Instant::now();
        let got = end_all(&mut [&mut a, &mut b, &mut deaf], Instant::now() + Duration::from_millis(800));
        let took = t.elapsed();
        let codes: Vec<Option<i32>> = got.into_iter().map(|s| s.unwrap().code()).collect();
        assert_eq!(codes, vec![Some(6), Some(7), None], "both were asked before the time was up; the deaf one was killed");
        assert!(took >= Duration::from_millis(750) && took < Duration::from_millis(1500), "one shared time: {took:?}");
    }

    #[test]
    fn a_replaced_sandbox_executable_has_a_new_probe_stamp() {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("wrapper");
        std::fs::write(&executable, b"version 1").unwrap();
        let first = executable_stamp(&executable).unwrap();
        std::fs::write(&executable, b"version 2, with a different length").unwrap();
        assert_ne!(executable_stamp(&executable), Some(first));

        #[cfg(unix)]
        {
            let replacement = dir.path().join("replacement");
            let modified = executable_stamp(&executable).unwrap().modified;
            std::fs::write(&replacement, std::fs::read(&executable).unwrap()).unwrap();
            std::fs::File::options().write(true).open(&replacement).unwrap().set_modified(modified).unwrap();
            let last = executable_stamp(&executable).unwrap();
            std::fs::rename(&replacement, &executable).unwrap();
            assert_ne!(executable_stamp(&executable), Some(last));
        }
    }

    #[test]
    fn failed_sandbox_probes_clean_up_their_layout() {
        let path = std::cell::RefCell::new(None);
        let fail = |c: &Confine, _: &[String]| {
            *path.borrow_mut() = c.hide[0].parent().map(Path::to_path_buf);
            Err("driver failed".into())
        };
        assert_eq!(probe_with(&fail, false, None).unwrap_err(), "driver failed");
        assert!(!path.into_inner().unwrap().exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_is_opened_where_it_is_named_and_not_through_a_link_on_its_way() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(base.join("a/notes")).unwrap();
        std::fs::create_dir_all(base.join("b/notes")).unwrap();
        std::fs::write(base.join("a/notes/n.md"), "A's").unwrap();
        std::fs::write(base.join("b/notes/n.md"), "B's").unwrap();
        assert!(open_in_place(&base.join("a/notes/n.md")).is_ok());
        // The same name, with a folder on the way turned into a link to B's: not opened.
        std::fs::rename(base.join("a/notes"), base.join("a/kept")).unwrap();
        std::os::unix::fs::symlink(base.join("b/notes"), base.join("a/notes")).unwrap();
        assert!(std::fs::File::open(base.join("a/notes/n.md")).is_ok(), "an open that follows links reaches B's");
        assert!(open_in_place(&base.join("a/notes/n.md")).is_err());
        std::os::unix::fs::symlink(base.join("b/notes/n.md"), base.join("a/kept/m.md")).unwrap();
        assert!(open_in_place(&base.join("a/kept/m.md")).is_err(), "nor the file itself as a link");
    }

    /// A PATH of three folders: `p` is a folder in the first, a file without an execute bit
    /// in the second and a program in the third.
    #[cfg(unix)]
    fn path_layout(dir: &Path) -> std::ffi::OsString {
        use std::os::unix::fs::PermissionsExt;
        let (a, b, c) = (dir.join("a"), dir.join("b"), dir.join("c"));
        std::fs::create_dir_all(a.join("p")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::create_dir_all(&c).unwrap();
        std::fs::write(b.join("p"), "#!/bin/sh\n").unwrap();
        std::fs::write(c.join("p"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(b.join("p"), std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::set_permissions(c.join("p"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::join_paths([a, b, c]).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn a_program_on_path_is_the_first_file_of_its_name_that_can_run() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_layout(dir.path());
        assert_eq!(Facts::host().find_on("p", Some(&path)), Some(dir.path().join("c/p")));
        // An absolute path when it may run; a relative one never.
        let c = dir.path().join("c/p");
        assert_eq!(Facts::host().find_on(c.to_str().unwrap(), None), Some(c.clone()));
        assert_eq!(Facts::host().find_on(dir.path().join("b/p").to_str().unwrap(), None), None, "no execute bit");
        assert_eq!(Facts::host().find_on("c/p", Some(dir.path().as_os_str())), None);
        assert_eq!(Facts::host().find_on("./p", Some(&path)), None);
    }

    #[test]
    fn operating_system_aliases_parse_to_their_records() {
        assert_eq!(Os::parse("macos"), Os::Darwin);
        assert_eq!(Os::parse("darwin"), Os::Darwin);
        assert_eq!(Os::parse("windows"), Os::Win32);
        assert_eq!(Os::parse("win32"), Os::Win32);
        assert_eq!(Os::parse("linux"), Os::Linux);
        assert_eq!(Os::parse("other"), Os::Unknown);
    }

    #[test]
    fn each_os_lays_out_programs_its_own_way() {
        let w = Facts::of(Os::Win32);
        assert_eq!(w.exe("ffmpeg"), "ffmpeg.exe");
        assert_eq!(w.venv_pythons(Path::new("env"))[0], Path::new("env").join("Scripts").join("python.exe"));
        let m = Facts::of(Os::Darwin);
        assert_eq!(m.exe("ffmpeg"), "ffmpeg");
        assert_eq!(m.venv_pythons(Path::new("env"))[1], Path::new("env/bin/python3"));
        assert_eq!(Facts::of(Os::Linux).lossless_audio, "wav");
        assert!(m.apple && !Facts::of(Os::Linux).apple);
    }

    #[cfg(windows)]
    #[test]
    fn windows_missing_process_is_not_the_end_of_a_chain() {
        assert!(matches!(ancestry(u32::MAX, 64), Ancestry::Cut(c) if c.is_empty()));
    }

    #[test]
    fn a_windows_chain_is_whole_only_when_the_driver_read_its_end() {
        // The reading itself is the process driver's (and tested there).
        assert!(matches!(windows_ancestry(b"7\r\n2\r\n0\r\n", true, 2), Ancestry::Whole(c) if c == [7, 2]));
        assert!(matches!(windows_ancestry(b"7\n0", false, 64), Ancestry::Cut(c) if c == [7]));
        assert!(matches!(windows_ancestry(b"7\xff\n0", true, 64), Ancestry::Cut(c) if c.is_empty()), "not UTF-8: read lossily, not trusted");
    }

    #[test]
    fn each_os_stops_and_asks_about_processes_its_own_way() {
        assert_eq!(stop_argv(Os::Darwin, 42, Stop::Ask), ["/bin/kill", "-TERM", "42"]);
        assert_eq!(stop_argv(Os::Linux, 42, Stop::Tree), ["/bin/kill", "-KILL", "-42"]);
        assert_eq!(stop_argv(Os::Win32, 42, Stop::Tree), ["taskkill", "/F", "/T", "/PID", "42"]);
        assert_eq!(stop_argv(Os::Win32, 42, Stop::Ask), ["taskkill", "/PID", "42"]);
        assert_eq!(stop_argv(Os::Linux, 42, Stop::AskTree), ["/bin/kill", "-TERM", "-42"]);
        assert_eq!(stop_argv(Os::Darwin, 42, Stop::AskTree), ["/bin/kill", "-TERM", "-42"]);
        assert_eq!(stop_argv(Os::Win32, 42, Stop::AskTree), ["taskkill", "/T", "/PID", "42"]);
        assert_eq!(started_argv(Os::Darwin, 7)[..3], ["/bin/ps", "-o", "lstart="]);
        assert!(started_argv(Os::Win32, 7)[4].contains("Get-Process -Id 7"));
        assert!(parents_argv(Os::Win32, 7)[4].contains("ParentProcessId"));
        // This process, on this machine.
        let me = std::process::id();
        assert!(alive(me));
        assert_eq!(started(me), started(me));
        assert!(!parents(me, 64).is_empty());
        // Windows can retain the PID of an exited parent. Missing CIM rows
        // cannot certify a complete chain.
        if Os::host() != Os::Win32 {
            assert!(matches!(ancestry(me, 64), Ancestry::Whole(ref c) if !c.is_empty()));
        }
        // A walk of depth zero is cut short by definition: the chain may continue.
        assert!(matches!(ancestry(me, 0), Ancestry::Cut(ref c) if c.is_empty()));
        assert!(!alive(0));
    }

    #[test]
    fn each_os_boxes_a_check_its_own_way_or_says_it_cannot() {
        let c = Confine {
            hide: vec!["/w".into()],
            read: vec!["/w/b".into()],
            write: vec!["/w/b/work".into()],
            private: vec!["/cfg".into()],
            network: false,
            egress_proxy: None,
            workdir: None,
            writes_only: false,
        };
        let inner = vec!["/bin/sh".to_owned(), "-c".into(), "make test".into()];
        let mac = confine_argv(Os::Darwin, &c, &inner, None).unwrap();
        assert!(mac[2].contains("(deny network*)") && mac[2].contains("(allow file-write* (subpath \"/w/b/work\"))"));
        assert!(mac[2].find("(deny file-read* (subpath \"/w\"))").unwrap() < mac[2].find("(allow file-read* (subpath \"/w/b\"))").unwrap());
        assert_eq!(&mac[3..], &inner[..]);
        let linux = confine_argv(Os::Linux, &c, &inner, Some(Path::new("/usr/bin/bwrap"))).unwrap();
        let at = |w: &str| linux.iter().position(|a| a == w).unwrap();
        assert!(linux.contains(&"--unshare-net".to_owned()));
        assert!(at("/w") < at("/w/b") && at("/w/b") < at("/w/b/work") && at("/w/b/work") < at("/cfg"));
        let ro: Vec<&str> = linux.windows(2).filter(|w| w[0] == "--remount-ro").map(|w| w[1].as_str()).collect();
        assert_eq!(ro, ["/w", "/cfg"], "the emptied places are read-only");
        assert!(linux.iter().rposition(|a| a == "--bind").unwrap() < at("--remount-ro"), "after every mount in them");
        assert!(confine_argv(Os::Linux, &c, &inner, None).is_none(), "no bwrap, no box");
        assert!(confine_argv(Os::Win32, &c, &inner, None).is_none());
    }
}
