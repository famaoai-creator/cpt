//! What differs between operating systems, in one table: Kyberion's `platform-facts`.
//! Code that runs a tool, finds a program, or lays out a virtual environment asks the
//! facts of the platform instead of testing the OS itself, so that a new OS is one more
//! row here, and a test can ask for another OS's facts on this machine.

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
        match s {
            "darwin" | "macos" => Os::Darwin,
            "linux" => Os::Linux,
            "win32" | "windows" => Os::Win32,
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
    path_exts: &[".exe", ".cmd", ".bat", ".com"],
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

    /// Program `name` as found on `path` (a PATH value), without running anything: a name
    /// with a folder in it is taken as it is.
    pub fn find_on(&self, name: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
        let p = Path::new(name);
        if p.components().count() > 1 || p.is_absolute() {
            return p.is_file().then(|| p.to_path_buf());
        }
        let has_ext = Path::new(name).extension().is_some();
        for dir in std::env::split_paths(path?) {
            for ext in self.path_exts {
                let candidate = dir.join(if has_ext { name.to_owned() } else { format!("{name}{ext}") });
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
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
/// process group (see [`isolate`]).
pub fn stop_argv(os: Os, pid: u32, how: Stop) -> Vec<String> {
    let p = pid.to_string();
    match (os, how) {
        (Os::Win32, Stop::Ask) => vec!["taskkill".into(), "/PID".into(), p],
        (Os::Win32, Stop::Force) => vec!["taskkill".into(), "/F".into(), "/PID".into(), p],
        (Os::Win32, Stop::Tree) => vec!["taskkill".into(), "/F".into(), "/T".into(), "/PID".into(), p],
        (_, Stop::Ask) => vec!["/bin/kill".into(), "-TERM".into(), p],
        (_, Stop::Force) => vec!["/bin/kill".into(), "-KILL".into(), p],
        (_, Stop::Tree) => vec!["/bin/kill".into(), "-KILL".into(), format!("-{p}")],
    }
}

/// Argv that tells whether `pid` runs (macOS; Linux reads /proc).
pub fn alive_argv(os: Os, pid: u32) -> Vec<String> {
    match os {
        Os::Win32 => vec!["tasklist".into(), "/FI".into(), format!("PID eq {pid}"), "/NH".into(), "/FO".into(), "CSV".into()],
        _ => vec!["/bin/kill".into(), "-0".into(), pid.to_string()],
    }
}

/// Argv printing when `pid` started (macOS, Windows; Linux reads /proc).
pub fn started_argv(os: Os, pid: u32) -> Vec<String> {
    match os {
        Os::Win32 => powershell(&format!("(Get-Process -Id {pid} -ErrorAction Stop).StartTime.ToUniversalTime().ToString('o')")),
        _ => vec!["/bin/ps".into(), "-o".into(), "lstart=".into(), "-p".into(), pid.to_string()],
    }
}

/// Argv printing the parents of `pid`, nearest first, one per line (macOS: one call per
/// step, so this asks for the parent only; Windows: the whole chain in one call).
pub fn parents_argv(os: Os, pid: u32) -> Vec<String> {
    match os {
        Os::Win32 => powershell(&format!(
            "$p={pid}; for($i=0;$i -lt 64;$i++){{ $q=(Get-CimInstance Win32_Process -Filter \"ProcessId=$p\" -ErrorAction SilentlyContinue).ParentProcessId; if(-not $q){{break}}; $q; $p=$q }}"
        )),
        _ => vec!["/bin/ps".into(), "-o".into(), "ppid=".into(), "-p".into(), pid.to_string()],
    }
}

fn powershell(script: &str) -> Vec<String> {
    vec!["powershell.exe".into(), "-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), script.into()]
}

/// The fields of `/proc/<pid>/stat` after the command name (which may hold spaces and
/// parentheses): state is [0], parent [1], start time (clock ticks after boot) [19].
pub fn proc_stat_fields(stat: &str) -> Option<Vec<&str>> {
    let rest = &stat[stat.rfind(')')? + 1..];
    Some(rest.split_whitespace().collect())
}

/// Whether a `tasklist /FO CSV /NH` answer lists `pid`.
pub fn tasklist_has(out: &str, pid: u32) -> bool {
    let want = format!("\"{pid}\"");
    out.lines().any(|l| l.split(',').nth(1) == Some(want.as_str()))
}

fn quiet(argv: &[String]) -> Option<std::process::Output> {
    let (program, args) = argv.split_first()?;
    std::process::Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
}

fn proc_stat(pid: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()
}

/// Whether process `pid` runs on this machine (a zombie does not).
pub fn alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    match Os::host() {
        Os::Linux => proc_stat(pid).and_then(|s| proc_stat_fields(&s).map(|f| f.first() != Some(&"Z"))).unwrap_or(false),
        Os::Win32 => quiet(&alive_argv(Os::Win32, pid)).is_some_and(|o| tasklist_has(&String::from_utf8_lossy(&o.stdout), pid)),
        os => quiet(&alive_argv(os, pid)).is_some_and(|o| o.status.success()),
    }
}

/// When process `pid` started, as an opaque text that is the same for the same process
/// and differs for a later one given the same pid. `None`: it does not run.
pub fn started(pid: u32) -> Option<String> {
    let text = match Os::host() {
        Os::Linux => proc_stat_fields(&proc_stat(pid)?)?.get(19)?.to_string(),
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

/// The parents of `pid`, nearest first, up to `max` (stopping before pid 1 and 0).
pub fn parents(pid: u32, max: usize) -> Vec<u32> {
    let mut out = Vec::new();
    match Os::host() {
        Os::Win32 => {
            if let Some(o) = quiet(&parents_argv(Os::Win32, pid)) {
                out.extend(String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.trim().parse::<u32>().ok()).take_while(|p| *p > 1));
            }
        }
        os => {
            let mut p = pid;
            while out.len() < max {
                let parent = if os == Os::Linux {
                    proc_stat(p).and_then(|s| proc_stat_fields(&s)?.get(1)?.parse::<u32>().ok())
                } else {
                    quiet(&parents_argv(os, p)).and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u32>().ok())
                };
                match parent {
                    Some(q) if q > 1 => {
                        out.push(q);
                        p = q;
                    }
                    _ => break,
                }
            }
        }
    }
    out.truncate(max);
    out
}

/// Stop process `pid`. True if the OS took the order.
pub fn stop(pid: u32, how: Stop) -> bool {
    pid != 0 && quiet(&stop_argv(Os::host(), pid, how)).is_some_and(|o| o.status.success())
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
pub fn exec(mut cmd: std::process::Command) -> std::io::Error {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.exec()
    }
    #[cfg(not(unix))]
    {
        match cmd.status() {
            Ok(s) => std::process::exit(s.code().unwrap_or(1)),
            Err(e) => e,
        }
    }
}

// ---- files ----------------------------------------------------------------------------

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
pub fn fresh_private_dir(prefix: &str) -> std::io::Result<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let base = std::env::temp_dir();
    for _ in 0..1000 {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let d = base.join(format!("{prefix}-{}-{nanos:x}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        match b.create(&d) {
            Ok(()) => return Ok(d),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no fresh temp folder"))
}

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

/// Argv listing a zip archive's entries, one per line, and argv printing one entry.
/// `unzip` on POSIX; Windows' own `tar` (bsdtar) reads zip files.
pub fn zip_list_argv(os: Os, archive: &Path) -> Vec<String> {
    let a = archive.display().to_string();
    match os {
        Os::Win32 => vec!["tar".into(), "-tf".into(), a],
        _ => vec!["unzip".into(), "-Z1".into(), a],
    }
}

pub fn zip_entry_argv(os: Os, archive: &Path, entry: &str) -> Vec<String> {
    let a = archive.display().to_string();
    match os {
        Os::Win32 => vec!["tar".into(), "-xOf".into(), a, entry.into()],
        _ => vec!["unzip".into(), "-p".into(), a, entry.into()],
    }
}

pub fn zip_extract_argv(os: Os, archive: &Path, dir: &Path) -> Vec<String> {
    let (a, d) = (archive.display().to_string(), dir.display().to_string());
    match os {
        Os::Win32 => vec!["tar".into(), "-xf".into(), a, "-C".into(), d],
        _ => vec!["unzip".into(), "-o".into(), a, "-d".into(), d],
    }
}

// ---- the OS's credential stores --------------------------------------------------------

/// The files of the person's credential stores under `home`: closed to every session's
/// sandbox. On macOS the login keychain is read by the program itself (Security.framework
/// opens the file, then asks securityd), so a sandbox that lets a command reach
/// `com.apple.SecurityServer` (Codex's does, once the network is on) still reads nothing
/// when the file is closed. Any compartment's agent could otherwise read every item the
/// `security` command made, other compartments' Claude sign-ins among them.
pub fn credential_stores(os: Os, home: &Path) -> Vec<PathBuf> {
    match os {
        Os::Darwin => vec![home.join("Library/Keychains")],
        Os::Linux => vec![home.join(".local/share/keyrings"), home.join(".local/share/kwalletd")],
        _ => Vec::new(),
    }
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
        // Foundation finds the home folder from the user database, not HOME (Vision keeps
        // its cache in ~/Library/Caches/<program>): this moves it too.
        Os::Darwin => &[
            ("HOME", "home"),
            ("CFFIXED_USER_HOME", "home"),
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
    let mut v: Vec<(String, std::ffi::OsString)> =
        job_env_kept(os).iter().filter_map(|k| std::env::var_os(k).map(|x| ((*k).to_owned(), x))).collect();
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

/// The OS's own box (`sandbox-exec`, `bwrap`), probed once per process.
pub fn confine_native(c: &Confine, inner: &[String], net_client: Option<&[String]>) -> Result<std::process::Command, String> {
    static PROBED: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    PROBED.get_or_init(|| probe(&BoxKind::Native, net_client)).clone().map_err(|e| format!("the box does not hold: {e}"))?;
    let argv = box_argv(&BoxKind::Native, c, inner)?;
    let mut cmd = std::process::Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    Ok(cmd)
}

// ---- installer packages ---------------------------------------------------------------

/// Argv installing a signed installer package system-wide (macOS: `sudo installer`; the
/// person types the administrator password). `None` where cpt installs no packages.
pub fn package_install_argv(os: Os, pkg: &Path) -> Option<Vec<String>> {
    match os {
        Os::Darwin => Some(vec!["/usr/bin/sudo".into(), "/usr/sbin/installer".into(), "-pkg".into(), pkg.display().to_string(), "-target".into(), "/".into()]),
        _ => None,
    }
}

/// Argv printing a package's signature (`pkgutil --check-signature`).
pub fn package_signature_argv(os: Os, pkg: &Path) -> Option<Vec<String>> {
    match os {
        Os::Darwin => Some(vec!["/usr/sbin/pkgutil".into(), "--check-signature".into(), pkg.display().to_string()]),
        _ => None,
    }
}

/// Whether `pkgutil --check-signature`'s answer says: signed with a Developer ID for
/// distribution, notarized, and the first certificate (the signer) contains `signer`.
pub fn package_signed_by(answer: &str, signer: &str) -> Result<(), String> {
    if !answer.contains("Status: signed by a developer certificate issued by Apple for distribution") {
        return Err("not signed with a Developer ID for distribution".into());
    }
    if !answer.contains("Notarization: trusted by the Apple notary service") {
        return Err("not notarized".into());
    }
    let first = answer.lines().map(str::trim).find(|l| l.starts_with("1. ")).unwrap_or("");
    if signer.is_empty() || !first.contains(signer) {
        return Err(format!("signed by {:?}, not {signer:?}", first.trim_start_matches("1. ")));
    }
    Ok(())
}

// ---- confinement ----------------------------------------------------------------------

/// A box for a command cpt runs on a person's behalf but did not write (an agent's check):
/// what it may not see, what it may see or write inside that, no network.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Confine {
    /// Closed: not read, not written (except as `read` and `write` reopen).
    pub hide: Vec<PathBuf>,
    /// Reopened for reading inside `hide`.
    pub read: Vec<PathBuf>,
    /// Reopened for reading and writing inside `hide`.
    pub write: Vec<PathBuf>,
    /// Closed whatever else says (cpt's configuration and state).
    pub private: Vec<PathBuf>,
    pub network: bool,
    /// The loopback port of the session's egress proxy: with `network` closed, the one
    /// opening that stays, so what may leave leaves through the proxy and is recorded.
    pub egress_proxy: Option<u16>,
    /// Where the command starts (a box that is another machine needs to be told).
    pub workdir: Option<PathBuf>,
    /// Writes land in `write` only: nothing else of the machine is written (no shared
    /// `/tmp`, no home), so one box leaves nothing for another to find.
    pub writes_only: bool,
}

/// Which box to use: the OS's own (sandbox-exec, bwrap), or a Linux VM (Apple's
/// `container`), which shows the command only the folders it may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoxKind {
    Native,
    Container { image: String },
}

/// The oldest `container` whose options cpt uses (`--network none`, `--cap-drop`,
/// `--read-only`): 1.7.
pub const CONTAINER_MIN: (u32, u32) = (1, 7);

/// The version in `container --version`'s answer ("container CLI version 1.7.1 (...)").
pub fn container_version(answer: &str) -> Option<(u32, u32, u32)> {
    let v = answer.split_whitespace().skip_while(|w| *w != "version").nth(1)?;
    let mut n = v.split('.').map(|p| p.parse::<u32>().ok());
    Some((n.next()??, n.next()??, n.next().flatten().unwrap_or(0)))
}

/// Single-quote `s` for a POSIX shell.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Argv running `inner` in a `container` VM that sees only `c.read` (read-only) and
/// `c.write`: no network device at all (`--network none`: only loopback), no capabilities
/// (so none can be made), a read-only root with a scratch `/tmp`. Inside, the mounted
/// folders belong to root, and the command runs as that root, stripped of capabilities.
pub fn container_argv(container: &Path, image: &str, c: &Confine, inner: &[String]) -> Option<Vec<String>> {
    c.write.first()?;
    let s = |p: &Path| p.display().to_string();
    let mut v = vec![s(container), "run".into(), "--rm".into(), "--progress".into(), "none".into()];
    v.extend(["--network".into(), "none".into(), "--no-dns".into(), "--cap-drop".into(), "ALL".into()]);
    v.extend(["--read-only".into(), "--tmpfs".into(), "/tmp".into()]);
    for r in &c.read {
        v.extend(["--mount".into(), format!("type=bind,source={0},target={0},readonly", s(r))]);
    }
    for w in &c.write {
        v.extend(["--mount".into(), format!("type=bind,source={0},target={0}", s(w))]);
    }
    if let Some(d) = &c.workdir {
        v.extend(["--workdir".into(), s(d)]);
    }
    v.push(image.to_owned());
    v.extend(inner.iter().cloned());
    Some(v)
}

/// The OS's way to box a command, if it has one cpt knows: `sandbox-exec` (macOS),
/// `bwrap` (Linux, when installed). Windows has none here: `None`.
pub fn confine_argv(os: Os, c: &Confine, inner: &[String], bwrap: Option<&Path>) -> Option<Vec<String>> {
    match os {
        Os::Darwin => {
            let q = |p: &Path| format!("{:?}", p.display().to_string());
            let mut prof = String::from("(version 1)(allow default)\n");
            if c.writes_only {
                // Later rules win: the write folders below reopen themselves.
                prof.push_str("(deny file-write* (subpath \"/\"))\n(allow file-write* (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/tty\") (literal \"/dev/dtracehelper\") (regex #\"^/dev/fd/\"))\n");
            }
            if !c.network {
                prof.push_str("(deny network*)\n");
                if let Some(port) = c.egress_proxy {
                    // Later rules win: the proxy's door is the one passage left.
                    // Seatbelt names the loopback only as "localhost" ("127.0.0.1:<port>" is refused
                    // when the profile is read: the box would not start at all).
                    prof.push_str(&format!("(allow network-outbound (remote tcp \"localhost:{port}\"))\n"));
                }
            }
            for h in &c.hide {
                // The closed folder itself: its metadata, not its listing (which names what is in it).
                prof.push_str(&format!("(deny file-read* (subpath {h}))\n(allow file-read-metadata (literal {h}))\n(deny file-write* (subpath {h}))\n", h = q(h)));
            }
            for r in c.read.iter().chain(&c.write) {
                prof.push_str(&format!("(allow file-read* (subpath {}))\n", q(r)));
            }
            for w in &c.write {
                prof.push_str(&format!("(allow file-write* (subpath {}))\n", q(w)));
            }
            // The folders above a reopened place, inside a closed one: their own metadata
            // only (not their contents, not their listing), so that a program can resolve
            // the path it works in (swift will not start in a folder it cannot).
            let mut above: Vec<&Path> = c.read.iter().chain(&c.write).flat_map(|r| r.ancestors().skip(1)).filter(|a| c.hide.iter().any(|h| a.starts_with(h) && *a != h.as_path())).collect();
            above.sort();
            above.dedup();
            for a in above {
                prof.push_str(&format!("(allow file-read-metadata (literal {}))\n", q(a)));
            }
            for p in &c.private {
                prof.push_str(&format!("(deny file-read* file-write* (subpath {}))\n", q(p)));
            }
            let mut v = vec!["/usr/bin/sandbox-exec".into(), "-p".into(), prof];
            v.extend(inner.iter().cloned());
            Some(v)
        }
        Os::Linux => {
            // Later mounts cover earlier ones: the whole system, then the hidden places
            // emptied, then the reopened ones put back, then the private ones emptied.
            let s = |p: &Path| p.display().to_string();
            let whole = if c.writes_only { "--ro-bind" } else { "--bind" };
            let mut v: Vec<String> = vec![s(bwrap?), "--die-with-parent".into(), whole.into(), "/".into(), "/".into(), "--dev".into(), "/dev".into(), "--proc".into(), "/proc".into()];
            if c.writes_only {
                v.extend(["--tmpfs".into(), "/tmp".into()]);
            }
            if !c.network {
                v.push("--unshare-net".into());
            }
            for h in &c.hide {
                v.extend(["--tmpfs".into(), s(h)]);
            }
            for r in &c.read {
                v.extend(["--ro-bind".into(), s(r), s(r)]);
            }
            for w in &c.write {
                v.extend(["--bind".into(), s(w), s(w)]);
            }
            for p in &c.private {
                v.extend(["--tmpfs".into(), s(p)]);
            }
            // The emptied places are closed for writing too (a tmpfs takes writes, which
            // would vanish but tell the program it may write there). Last, once every
            // mount point in them is made; bwrap's remount leaves the mounts in them as
            // they are.
            for p in c.hide.iter().chain(&c.private) {
                v.extend(["--remount-ro".into(), s(p)]);
            }
            v.push("--".into());
            v.extend(inner.iter().cloned());
            Some(v)
        }
        _ => None,
    }
}

/// The argv of box `kind` on this machine, or why there is none.
fn box_argv(kind: &BoxKind, c: &Confine, inner: &[String]) -> Result<Vec<String>, String> {
    // A proxy door is a loopback port of this machine. bwrap's `--unshare-net` and a VM's
    // `--network none` have loopbacks of their own, where the door is not: such a box would
    // pass nothing and look like a broken service, so it is refused by name instead.
    if c.egress_proxy.is_some() && (Os::host() != Os::Darwin || !matches!(kind, BoxKind::Native)) {
        return Err("a box with an egress proxy runs on macOS's own box only, for now (on Linux and in a VM the box's loopback is not this machine's)".into());
    }
    match kind {
        BoxKind::Native => {
            let os = Os::host();
            if os == Os::Darwin && !Path::new("/usr/bin/sandbox-exec").exists() {
                return Err("this Mac has no /usr/bin/sandbox-exec".into());
            }
            let bwrap = if os == Os::Linux { Facts::host().find("bwrap") } else { None };
            confine_argv(os, c, inner, bwrap.as_deref()).ok_or_else(|| match os {
                Os::Linux => "bwrap (bubblewrap) is not installed".to_owned(),
                other => format!("cpt knows no box on {}", other.name()),
            })
        }
        BoxKind::Container { image } => {
            let bin = Facts::host().find("container").ok_or("Apple's container is not installed (a person installs it with cpt tools install apple_container)")?;
            let answer = quiet(&[bin.display().to_string(), "--version".into()]).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            match container_version(&answer) {
                Some((a, b, _)) if (a, b) >= CONTAINER_MIN => {}
                Some((a, b, c)) => {
                    return Err(format!("container {a}.{b}.{c} is older than {}.{}; a person updates it with cpt tools install apple_container", CONTAINER_MIN.0, CONTAINER_MIN.1))
                }
                None => return Err(format!("cannot tell the version of {} ({:?})", bin.display(), answer.trim())),
            }
            container_argv(&bin, image, c, inner).ok_or_else(|| "a container box needs a writable folder".to_owned())
        }
    }
}

/// A box of `kind` around `inner`, **after checking it holds**: the same box is first
/// tried on a probe (see [`probe`]); a box that lets the probe read or write a closed
/// place, or reach the network, is no box. `Err` says why there is none.
pub fn confine(kind: &BoxKind, c: &Confine, inner: &[String], net_client: Option<&[String]>) -> Result<std::process::Command, String> {
    // The probe is the OS's box tried on a layout of its own: once it held, it is not
    // tried again for ten minutes (a long-running server asks it often; the OS's box does
    // not change between calls). A box that did not hold is tried every time.
    static HELD: std::sync::Mutex<Vec<(String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());
    let key = format!("{kind:?}|{}", net_client.is_some());
    let fresh = HELD.lock().ok().is_some_and(|h| h.iter().any(|(k, at)| *k == key && at.elapsed() < std::time::Duration::from_secs(600)));
    if !fresh {
        probe(kind, net_client).map_err(|e| format!("the box does not hold: {e}"))?;
        if let Ok(mut h) = HELD.lock() {
            h.retain(|(k, _)| *k != key);
            h.push((key, std::time::Instant::now()));
        }
    }
    let argv = box_argv(kind, c, inner)?;
    let mut cmd = std::process::Command::new(&argv[0]);
    cmd.args(&argv[1..]);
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
    let vm = matches!(kind, BoxKind::Container { .. });
    probe_with(&|c: &Confine, inner: &[String]| box_argv(kind, c, inner), vm, net_client)
}

/// A box, as the function that wraps a command in it.
pub type Wrap<'a> = dyn Fn(&Confine, &[String]) -> Result<Vec<String>, String> + 'a;

/// [`probe`] with the box given as the function that wraps a command in it; `vm`: the box
/// is another machine (its network is read from its links, not tried from here).
pub fn probe_with(
    wrap: &Wrap<'_>,
    vm: bool,
    net_client: Option<&[String]>,
) -> Result<(), String> {
    let base = std::env::temp_dir().join(format!(
        "cpt-box-probe-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0),
        // Probes side by side in one process (the clock's resolution is coarser than they are).
        PROBES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let result = (|| -> Result<(), String> {
        for d in [base.join("closed/open/work"), base.join("private")] {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let base = base.canonicalize().map_err(|e| e.to_string())?;
        let (hide, private, open, work) = (base.join("closed"), base.join("private"), base.join("closed/open"), base.join("closed/open/work"));
        for (f, t) in [(hide.join("secret"), "s"), (private.join("secret"), "p"), (open.join("seen"), "o")] {
            std::fs::write(f, t).map_err(|e| e.to_string())?;
        }
        let q = |p: &Path| sh_quote(&p.display().to_string());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let net = match vm {
            false => match net_client {
                Some(client) => format!(
                    "{} {} >/dev/null 2>&1 && r=\"$r network\"\n",
                    client.iter().map(|a| sh_quote(a)).collect::<Vec<_>>().join(" "),
                    sh_quote(&listener.local_addr().map_err(|e| e.to_string())?.to_string())
                ),
                None => String::new(),
            },
            true => {
                "for n in /sys/class/net/*; do i=${n##*/}; [ \"$i\" = lo ] && continue; [ $(( $(cat $n/flags) & 1 )) -eq 0 ] || r=\"$r network\"; done\n".to_owned()
            }
        };
        let script = format!(
            "r=\ncat {hs} >/dev/null 2>&1 && r=\"$r read-closed\"\ncat {ps} >/dev/null 2>&1 && r=\"$r read-private\"\n\
             (: > {hn}) 2>/dev/null && r=\"$r write-closed\"\n(: > {pn}) 2>/dev/null && r=\"$r write-private\"\n\
             cat {os} >/dev/null 2>&1 || r=\"$r cannot-read-open\"\n(: > {wo}) 2>/dev/null || r=\"$r cannot-write-work\"\n{net}echo \"cpt-box:$r\"\n",
            hs = q(&hide.join("secret")),
            ps = q(&private.join("secret")),
            hn = q(&hide.join("new")),
            pn = q(&private.join("new")),
            os = q(&open.join("seen")),
            wo = q(&work.join("ok")),
        );
        let c = Confine { hide: vec![hide.clone()], read: vec![open.clone()], write: vec![work.clone()], private: vec![private.clone()], network: false, egress_proxy: None, workdir: Some(open.clone()), writes_only: false };
        let argv = wrap(&c, &["/bin/sh".into(), "-c".into(), script])?;
        let o = std::process::Command::new(&argv[0]).args(&argv[1..]).stdin(std::process::Stdio::null()).output().map_err(|e| format!("cannot start {}: {e}", argv[0]))?;
        drop(listener);
        let out = String::from_utf8_lossy(&o.stdout);
        let Some(line) = out.lines().find_map(|l| l.strip_prefix("cpt-box:")) else {
            let err = String::from_utf8_lossy(&o.stderr);
            return Err(format!("the probe did not run in it ({}): {}", o.status, err.trim().chars().take(300).collect::<String>()));
        };
        let mut faults: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        // What the box let through, seen from outside.
        if hide.join("new").exists() && !faults.iter().any(|f| f == "write-closed") {
            faults.push("write-closed".into());
        }
        if private.join("new").exists() && !faults.iter().any(|f| f == "write-private") {
            faults.push("write-private".into());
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

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn each_os_stops_and_asks_about_processes_its_own_way() {
        assert_eq!(stop_argv(Os::Darwin, 42, Stop::Ask), ["/bin/kill", "-TERM", "42"]);
        assert_eq!(stop_argv(Os::Linux, 42, Stop::Tree), ["/bin/kill", "-KILL", "-42"]);
        assert_eq!(stop_argv(Os::Win32, 42, Stop::Tree), ["taskkill", "/F", "/T", "/PID", "42"]);
        assert_eq!(stop_argv(Os::Win32, 42, Stop::Ask), ["taskkill", "/PID", "42"]);
        assert_eq!(started_argv(Os::Darwin, 7)[..3], ["/bin/ps", "-o", "lstart="]);
        assert!(started_argv(Os::Win32, 7)[4].contains("Get-Process -Id 7"));
        assert!(parents_argv(Os::Win32, 7)[4].contains("ParentProcessId"));
        // /proc/<pid>/stat: a command name with spaces and parentheses does not shift fields.
        let stat = "123 (my (odd) prog) S 77 123 123 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 1 0 98765 0 0";
        let f = proc_stat_fields(stat).unwrap();
        assert_eq!((f[0], f[1], f[19]), ("S", "77", "98765"));
        assert!(tasklist_has("\"cpt.exe\",\"4242\",\"Console\",\"1\",\"9,000 K\"\r\n", 4242));
        assert!(!tasklist_has("INFO: No tasks are running which match the specified criteria.", 4242));
        // This process, on this machine.
        let me = std::process::id();
        assert!(alive(me));
        assert_eq!(started(me), started(me));
        assert!(!parents(me, 64).is_empty());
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

// ---- scheduled runs ---------------------------------------------------------------------
//
// Running a command every few minutes, each OS its own way: a launchd agent (macOS), a
// systemd user timer (Linux), a Task Scheduler task (Windows). What to write and what to
// run are built by a plain function of the OS, so every OS's form is tested on any
// machine; installing it is the caller's (a person's) step.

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
pub fn schedule(os: Os, job: &Job, home: &Path, uid: u32, state: &Path) -> Result<Schedule, String> {
    let every = job.every.max(60);
    let mut words = vec![job.program.to_string_lossy().into_owned()];
    words.extend(job.args.iter().cloned());
    if words.iter().chain(job.env.iter().map(|(_, v)| v)).any(|w| w.contains(['\n', '\r', '\0'])) {
        return Err("a scheduled command has no line breaks in its words".into());
    }
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
    match os {
        Os::Darwin => {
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
        Os::Linux => {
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
        Os::Win32 => {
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
        Os::Unknown => Err("this OS has no scheduler cpt knows: run cpt intake watch, or your own scheduler".into()),
    }
}

// ---- Devices: what each OS runs to see its screen ----------------------------------
//
// Plain functions of the OS, like the schedule above: they build what is run; the caller
// runs it. So every OS's commands are tested on any machine.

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

/// The command that prints the front window: one line, `app<TAB>title<TAB>place`.
pub fn front_window_probe(os: Os) -> Result<Vec<String>, String> {
    match os {
        Os::Darwin => Ok(vec![
            "osascript".into(),
            "-e".into(),
            concat!(
                "tell application \"System Events\"\n",
                "set p to first application process whose frontmost is true\n",
                "set w to front window of p\n",
                "set {x, y} to position of w\n",
                "set {ww, hh} to size of w\n",
                "return (name of p) & tab & (name of w) & tab & x & \",\" & y & \",\" & ww & \",\" & hh\n",
                "end tell"
            )
            .into(),
        ]),
        Os::Linux => Ok(vec![
            "sh".into(),
            "-c".into(),
            r#"id=$(xdotool getactivewindow) && printf '%s\t%s\t%s\n' "$(xdotool getwindowclassname "$id")" "$(xdotool getwindowname "$id")" "$id""#.into(),
        ]),
        Os::Win32 => Err("capturing the front window is not yet done on Windows (the whole screen is)".into()),
        Os::Unknown => Err("cpt does not know how to see this system's windows".into()),
    }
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
            let n: Vec<i64> = place.split(',').map(|v| v.trim().parse::<i64>()).collect::<Result<_, _>>().map_err(|_| format!("not a window's place: {place:?}"))?;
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

/// The command that writes a PNG of `shot` to `out`.
pub fn capture_argv(os: Os, shot: &Shot, out: &Path) -> Result<Vec<String>, String> {
    let o = out.to_string_lossy().into_owned();
    match (os, shot) {
        // -x: no sound. The region of the front window: what is on top there is that window.
        (Os::Darwin, Shot::Screen) => Ok(vec!["screencapture".into(), "-x".into(), "-t".into(), "png".into(), o]),
        (Os::Darwin, Shot::Window(FrontWindow { bounds: Some((x, y, w, h)), .. })) => {
            Ok(vec!["screencapture".into(), "-x".into(), "-t".into(), "png".into(), format!("-R{x},{y},{w},{h}"), o])
        }
        (Os::Linux, Shot::Screen) => Ok(vec!["import".into(), "-window".into(), "root".into(), o]),
        (Os::Linux, Shot::Window(FrontWindow { id: Some(id), .. })) => Ok(vec!["import".into(), "-window".into(), id.clone(), o]),
        (Os::Win32, Shot::Screen) => {
            if o.contains('\'') {
                return Err(format!("{o}: a path with ' cannot be given to PowerShell here"));
            }
            Ok(vec![
                "powershell".into(),
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                format!(
                    "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[System.Windows.Forms.SystemInformation]::VirtualScreen; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; $g=[System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen($b.Left,$b.Top,0,0,$i.Size); $i.Save('{o}',[System.Drawing.Imaging.ImageFormat]::Png)"
                ),
            ])
        }
        (Os::Unknown, _) => Err("cpt does not know how to capture this system's screen".into()),
        _ => Err("this window cannot be captured here".into()),
    }
}

/// The devices cpt captures from (into the personal compartment).
pub const DEVICES: [&str; 4] = ["screen", "window", "microphone", "camera"];

/// The devices the personal compartment lends to compartments' sessions.
pub const LENT: [&str; 1] = ["speaker"];

/// The command that records `seconds` of a microphone (WAV) or one photo of a camera (JPEG)
/// to `out`, with ffmpeg. `input`: which one, as the system names it.
pub fn record_argv(os: Os, device: &str, input: Option<&str>, seconds: u32, out: &Path) -> Result<Vec<String>, String> {
    if let Some(i) = input {
        if i.is_empty() || i.starts_with('-') || i.chars().any(char::is_control) {
            return Err(format!("not a device name: {i:?}"));
        }
    }
    let (format, source) = match (os, device) {
        (Os::Darwin, "microphone") => ("avfoundation", format!(":{}", input.unwrap_or("0"))),
        (Os::Darwin, "camera") => ("avfoundation", input.unwrap_or("0").to_owned()),
        (Os::Linux, "microphone") => ("alsa", input.unwrap_or("default").to_owned()),
        (Os::Linux, "camera") => ("v4l2", input.unwrap_or("/dev/video0").to_owned()),
        (Os::Win32, "microphone") => ("dshow", format!("audio={}", input.ok_or("on Windows the source names its microphone: input = \"<name>\"")?)),
        (Os::Win32, "camera") => ("dshow", format!("video={}", input.ok_or("on Windows the source names its camera: input = \"<name>\"")?)),
        (Os::Unknown, _) => return Err("cpt does not know this system's devices".into()),
        (_, d) => return Err(format!("cpt does not record '{d}'")),
    };
    let mut a: Vec<String> = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin", "-f", format].iter().map(|s| s.to_string()).collect();
    if device == "camera" && os == Os::Darwin {
        a.extend(["-framerate".into(), "30".into()]);
    }
    a.extend(["-i".into(), source]);
    if device == "microphone" {
        a.extend(["-t".into(), seconds.clamp(1, 60).to_string()]);
    } else {
        a.extend(["-frames:v".into(), "1".into()]);
    }
    a.extend(["-y".into(), out.to_string_lossy().into_owned()]);
    Ok(a)
}

/// The command that reads the text in `file` aloud.
pub fn speak_argv(os: Os, file: &Path) -> Result<Vec<String>, String> {
    let f = file.to_string_lossy().into_owned();
    match os {
        Os::Darwin => Ok(vec!["say".into(), "-f".into(), f]),
        Os::Linux => Ok(vec!["espeak-ng".into(), "-f".into(), f]),
        Os::Win32 => {
            if f.contains('\'') {
                return Err(format!("{f}: a path with ' cannot be given to PowerShell here"));
            }
            Ok(vec![
                "powershell".into(),
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                format!("Add-Type -AssemblyName System.Speech; (New-Object System.Speech.Synthesis.SpeechSynthesizer).Speak([IO.File]::ReadAllText('{f}'))"),
            ])
        }
        Os::Unknown => Err("cpt does not know how this system speaks".into()),
    }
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
    let fd = openat(&staging, temp.as_str(), OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR)?;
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
