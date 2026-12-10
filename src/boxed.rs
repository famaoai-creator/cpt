//! A command run in cpt's own box, for the commands cpt itself executes: a reviewer's
//! checks, the shell of an agent whose own shell cannot be trusted.
//!
//! The box hides the tree but the compartment (and common, read-only), writes land only in
//! the compartment's work/, and the network — when the compartment's label allows hosts —
//! is closed but for one door: an egress proxy spawned for the command's lifetime, which
//! checks every destination against the compartment's hosts on the data path and records
//! every passage in the audit log. The command never learns a credential; it only learns
//! the proxy's loopback port.

use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// The most of a boxed command's output (stdout and stderr each) that is kept; the rest is
/// read and dropped, so a command that writes without end cannot fill the memory.
pub const OUTPUT_CAP: usize = 4 << 20;

/// A command ready in its box, the proxy child beside it (dropping kills the proxy).
pub struct Prepared {
    pub cmd: Command,
    proxy: Option<crate::egress::Door>,
    /// The hosts the box's door passes, empty when the box has no network at all.
    pub hosts: Vec<String>,
    /// The box's own scratch (its TMPDIR), removed when the command ends.
    scratch: Option<PathBuf>,
    /// The command makes its own session (`cpt __session`): no process group is set for it
    /// here, or it could not.
    #[cfg_attr(not(unix), allow(dead_code))]
    sessioned: bool,
}

/// Read `r` to its end, keeping at most [`OUTPUT_CAP`] bytes.
fn read_capped(mut r: impl std::io::Read) -> Vec<u8> {
    let mut v = Vec::new();
    let mut buf = [0u8; 64 << 10];
    loop {
        match r.read(&mut buf) {
            Ok(0) | Err(_) => return v,
            Ok(n) => {
                let room = OUTPUT_CAP.saturating_sub(v.len());
                v.extend_from_slice(&buf[..n.min(room)]);
            }
        }
    }
}

impl Prepared {
    /// Run the boxed command to completion; the proxy's work ends with it.
    pub fn output(self) -> Result<std::process::Output, String> {
        self.output_within(None)
    }

    /// Run the boxed command with at most `secs` seconds. A command that does not end is
    /// killed with everything it started (its process group) and its partial output
    /// returned; the proxy's work ends either way.
    pub fn output_within(mut self, secs: Option<u64>) -> Result<std::process::Output, String> {
        #[cfg(unix)]
        if !self.sessioned {
            use std::os::unix::process::CommandExt;
            // Its own process group: what it leaves running in the background ends with it.
            self.cmd.process_group(0);
        }
        let mut child =
            self.cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("cannot start the boxed command: {e}"))?;
        // stdout and stderr are read on threads so a full pipe cannot hold the command.
        let out = child.stdout.take().expect("piped");
        let err = child.stderr.take().expect("piped");
        let stdout = std::thread::spawn(move || read_capped(out));
        let stderr = std::thread::spawn(move || read_capped(err));
        let deadline = secs.map(|s| std::time::Instant::now() + std::time::Duration::from_secs(s));
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break Ok(s),
                Ok(None) if deadline.is_some_and(|d| std::time::Instant::now() > d) => {
                    kill_group(&mut child);
                    break child.wait().map_err(|e| e.to_string());
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
                Err(e) => break Err(e.to_string()),
            }
        };
        // Whatever it left behind in its group ends now: nothing outlives the call, and the
        // pipes close so the readers finish.
        kill_group(&mut child);
        let stdout = stdout.join().unwrap_or_default();
        let stderr = stderr.join().unwrap_or_default();
        self.stop_proxy();
        Ok(std::process::Output { status: status?, stdout, stderr })
    }

    /// Start the boxed command and leave it running (a terminal), in its own process group,
    /// with `stdin`, `stdout` and `stderr`. The `Prepared` (its door, its scratch) must live
    /// as long as the command: end both with [`Prepared::end`].
    pub fn spawn(&mut self, stdin: Stdio, stdout: Stdio, stderr: Stdio) -> Result<Child, String> {
        #[cfg(unix)]
        if !self.sessioned {
            use std::os::unix::process::CommandExt;
            self.cmd.process_group(0);
        }
        let child = self.cmd.stdin(stdin).stdout(stdout).stderr(stderr).spawn().map_err(|e| format!("cannot start the boxed command: {e}"))?;
        // The command keeps what it was given until it is told otherwise: let go of the
        // child's ends here, so its output ends when it does.
        self.cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        Ok(child)
    }

    /// End a command started with [`Prepared::spawn`] and everything it started, then the
    /// box (door and scratch).
    pub fn end(&mut self, child: &mut Child) {
        kill_group(child);
        let _ = child.wait();
        self.stop_proxy();
    }

    fn stop_proxy(&mut self) {
        // Dropping the door stops the proxy.
        drop(self.proxy.take());
        if let Some(s) = self.scratch.take() {
            let _ = std::fs::remove_dir_all(s);
        }
    }
}

/// End `child` and its process group.
fn kill_group(child: &mut Child) {
    #[cfg(unix)]
    {
        // The group's id is the child's pid (process_group(0), or `cpt __session`'s setsid
        // where the box execs it, as on macOS); a negative pid names it. Under bwrap the
        // session is bwrap's child's: killing bwrap ends that child (--die-with-parent), and
        // its watcher then ends the rest of its group.
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

impl Drop for Prepared {
    fn drop(&mut self) {
        self.stop_proxy();
    }
}

/// Which box the operator configured (`<config>/box.toml`, default the OS's own).
pub fn box_kind(config: &Path) -> Result<crate::platform::BoxKind, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct BoxFile {
        kind: String,
        image: Option<String>,
    }
    let path = config.join("box.toml");
    if !path.is_file() {
        return Ok(crate::platform::BoxKind::Native);
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let f: BoxFile = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    match (f.kind.as_str(), f.image) {
        ("native", None) => Ok(crate::platform::BoxKind::Native),
        ("container", Some(image)) if !image.trim().is_empty() => Ok(crate::platform::BoxKind::Container { image }),
        ("container", _) => Err(format!("{}: a container box needs image (pin it: name@sha256:...)", path.display())),
        (k, _) => Err(format!("{}: kind {k:?}: use native or container", path.display())),
    }
}

/// The cpt binary to run helpers with: `CPT_EXE` when set (tests, where the running
/// binary is the test harness), else this very executable.
pub fn exe() -> Result<PathBuf, String> {
    if let Some(e) = std::env::var_os("CPT_EXE") {
        return Ok(PathBuf::from(e));
    }
    std::env::current_exe().map_err(|e| e.to_string())
}

/// How the box's probe reaches the network: this cpt, `__netprobe <host:port>`.
fn net_client() -> Option<Vec<String>> {
    exe().ok().map(|e| vec![e.display().to_string(), "__netprobe".into()])
}

/// The hosts a compartment's shell commands may reach: the host connections its label allows.
pub fn shell_hosts(root: &Path, dir: &Path, config: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(dir.join(crate::label::LABEL_FILE)).map_err(|e| format!("cannot read the compartment's label: {e}"))?;
    let label = crate::label::Label::parse(&text)?;
    let connections = crate::connect::Connections::load(config)?;
    let _ = root;
    Ok(connections.resolve(&label)?.into_iter().filter(|(_, k)| *k == crate::connect::Kind::Host).map(|(n, _)| n).collect())
}

/// Prepare `shell_cmd` boxed for the compartment at `dir` in `root`: the Confine as the
/// compartment's own, plus the egress door when the compartment allows hosts. `run` names
/// the launch for the records, empty outside a session.
///
/// * The tree is hidden but the compartment and common (read only); the person's home is
///   hidden too (keys, tokens, other tools' settings).
/// * Writes land in the compartment's `work/` only, and in the box's own scratch (its
///   TMPDIR and HOME), removed when the command ends: no shared `/tmp`.
/// * The command gets a clean environment: PATH, LANG, TERM, its HOME and TMPDIR, and the
///   door's address. Nothing of the caller's (no keys).
/// * With no hosts the box has no network at all. With hosts, the door is the one passage;
///   a box that cannot carry a door (Linux, a VM, for now) is refused by name rather than
///   run with the network silently closed.
pub fn prepare(root: &Path, dir: &Path, shell_cmd: &str, config: &Path, state: &Path, run: &str) -> Result<Prepared, String> {
    prepare_as(root, dir, shell_cmd, config, state, run, false, 24 * 3600)
}

/// `'…'` for sh.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The command as the box runs it (macOS and Linux). `cpt __session` gives it a session of
/// its own, so no terminal of the person's is its controlling terminal (nothing it runs can
/// type into the person's terminal, TIOCSTI) and, with `tty`, makes its pseudo-terminal the
/// controlling one (Ctrl-C reaches it). A watcher (`cpt __watch`) runs in its process group
/// as a background job (so Ctrl-C does not reach it either) and ends the group when the
/// process that started it is gone (even killed), when the command itself has ended (what it
/// left in the background goes with it), or after `lifetime` seconds. The command then runs
/// in a fresh shell that does not know the watcher (its `wait` waits for its own jobs).
pub fn sessioned(exe: &Path, command: &str, tty: bool, lifetime: u64) -> String {
    let cpt = sh_quote(&exe.display().to_string());
    let inner = format!("( {cpt} __watch {} {lifetime} ) & exec /bin/sh -c {}", std::process::id(), sh_quote(command));
    format!("exec {cpt} __session{} -- /bin/sh -c {}", if tty { " --tty" } else { "" }, sh_quote(&inner))
}

/// [`prepare`] for a terminal (`tty`: its input will be a pseudo-terminal) or with a lifetime
/// other than a day.
#[allow(clippy::too_many_arguments)]
pub fn prepare_as(root: &Path, dir: &Path, shell_cmd: &str, config: &Path, state: &Path, run: &str, tty: bool, lifetime: u64) -> Result<Prepared, String> {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let work = ensure_work(dir)?;
    let scratch = work.join(".box").join(format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default()
    ));
    std::fs::create_dir_all(&scratch).map_err(|e| format!("cannot create {}: {e}", scratch.display()))?;
    let exe = exe()?;
    let mut read = vec![real(dir)];
    read.extend(crate::run::compartments(root)?.into_iter().filter(|(c, _)| c.is_common()).map(|(_, d)| real(&d)));
    // cpt itself (the box's probe runs it), wherever it is installed.
    read.extend(exe.parent().map(real));
    let mut hide = vec![real(root)];
    hide.extend(std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_dir()).map(|h| real(&h)));
    let hosts = shell_hosts(root, dir, config)?;
    let mut c = crate::platform::Confine {
        hide,
        read,
        write: vec![work.clone()],
        private: [Some(config.to_path_buf()), Some(state.to_path_buf())].into_iter().flatten().map(|p| real(&p)).collect(),
        network: false,
        egress_proxy: None,
        workdir: Some(real(dir)),
        writes_only: true,
    };
    let kind = box_kind(config)?;
    let door = if hosts.is_empty() {
        None
    } else {
        let compartment = crate::label::Label::parse(&std::fs::read_to_string(dir.join(crate::label::LABEL_FILE)).unwrap_or_default())
            .map(|l| l.compartment.to_string())
            .unwrap_or_default();
        Some(crate::egress::Door::open_with(&exe, &hosts, root, run, &compartment)?)
    };
    c.egress_proxy = door.as_ref().map(|d| d.port);
    // confine probes the box once and refuses one that cannot carry the door.
    let session = cfg!(unix) && matches!(kind, crate::platform::BoxKind::Native);
    let shell_cmd = if session { sessioned(&exe, shell_cmd, tty, lifetime) } else { shell_cmd.to_owned() };
    let mut cmd = crate::platform::confine(&kind, &c, &crate::platform::Facts::host().shell_argv(&shell_cmd), net_client().as_deref())?;
    // sandbox-exec does not cd: the box's working folder is the command's, as the
    // container's --workdir already does inside.
    if let Some(d) = &c.workdir {
        cmd.current_dir(d);
    }
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into()))
        .env("LANG", std::env::var_os("LANG").unwrap_or_else(|| "C.UTF-8".into()))
        .env("TERM", "dumb")
        .env("HOME", &scratch)
        .env("TMPDIR", &scratch);
    if let Some(d) = &door {
        cmd.envs(d.env());
    }
    Ok(Prepared { cmd, proxy: door, hosts: if c.egress_proxy.is_some() { hosts } else { Vec::new() }, scratch: Some(scratch), sessioned: session })
}

/// Record a boxed command in the audit log (the proxy records its own passages): `ended`
/// `None` as it starts, `Some(exit code)` once it ended (`Some(None)`: killed). The command
/// itself is not written — it can carry secrets; its hash is, as the hook does.
pub fn audit(root: &Path, run: &str, compartment: &str, command: &str, ended: Option<Option<i32>>) -> Result<(), String> {
    crate::audit::append(
        root,
        &json!({
            "tool": "boxed",
            "access": "note",
            "event": if ended.is_some() { "ended" } else { "started" },
            "run": run,
            "compartment": compartment,
            "session": compartment,
            "note": if ended.is_some() { "a command ran in cpt's box" } else { "a command starts in cpt's box" },
            "exit": ended.flatten(),
            "input_sha256": crate::audit::sha256_hex(command.as_bytes()),
        }),
    )
    .map(|_| ())
}

/// Where boxed commands write: the compartment's work/ (created for them), as its real
/// path. A `work` that is a link, or leads outside the compartment, is refused: the box
/// would write wherever it points.
pub fn ensure_work(dir: &Path) -> Result<PathBuf, String> {
    let w = dir.join("work");
    if std::fs::symlink_metadata(&w).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("{} is a link: boxed commands write only in the compartment's own work/", w.display()));
    }
    std::fs::create_dir_all(&w).map_err(|e| format!("cannot create {}: {e}", w.display()))?;
    let (rw, rd) = (w.canonicalize().map_err(|e| e.to_string())?, dir.canonicalize().map_err(|e| e.to_string())?);
    if !rw.starts_with(&rd) {
        return Err(format!("{} leads outside the compartment", w.display()));
    }
    Ok(rw)
}

/// Flush anything still buffered (the proxy's stdout reader is dropped with its child).
pub fn flush() {
    let _ = std::io::stdout().flush();
}

/// `cpt __session [--tty] -- <program> <args…>`: the start of a boxed command (see
/// [`sessioned`]): a session of its own, its standard input as controlling terminal with
/// `--tty`, then the program in its place.
#[cfg(unix)]
pub fn session_main(tty: bool, argv: &[String]) -> String {
    use std::os::unix::process::CommandExt;
    if let Err(e) = rustix::process::setsid() {
        return format!("cpt __session: setsid: {e}");
    }
    if tty {
        if let Err(e) = rustix::process::ioctl_tiocsctty(std::io::stdin()) {
            return format!("cpt __session: no controlling terminal: {e}");
        }
    }
    let Some((program, args)) = argv.split_first() else { return "cpt __session: no program".into() };
    // Only returns if it could not run.
    let e = Command::new(program).args(args).exec();
    format!("cpt __session: {program}: {e}")
}

/// `cpt __watch <pid> <seconds>`: in a boxed command's process group, end the group when
/// the process `pid` (the one that started the command) is gone, when the group's leader
/// (the command) has ended, or after `seconds`.
#[cfg(unix)]
pub fn watch_main(starter: i32, seconds: u64) {
    use rustix::process::{getpgid, kill_process_group, setpgid, test_kill_process, Pid, Signal};
    let until = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    let alive = |p: Option<Pid>| p.is_some_and(|p| test_kill_process(p).is_ok());
    let leader = getpgid(None).ok();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if !alive(Pid::from_raw(starter)) || !alive(leader) || std::time::Instant::now() >= until {
            // Leave the group before ending it: a SIGKILL to one's own group ends the
            // sender first, and macOS then stops delivering it to the rest of the group.
            let _ = setpgid(None, None);
            if let Some(group) = leader {
                let _ = kill_process_group(group, Signal::KILL);
            }
            return;
        }
    }
}
