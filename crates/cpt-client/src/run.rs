//! One way to run a program with bounds, for the programs built on cpt: a time limit, a
//! limit on what it may answer, its diagnostics kept short, and no pipe that fills.

use std::io::{self, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// The bounds of one run ([`run_bounded`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// How long the program may take, from its start to its end and the end of its output.
    /// `None` waits for as long as it takes: for a caller that has its own way to stop it.
    pub within: Option<Duration>,
    /// The most bytes of standard output: one more and the program is stopped.
    pub stdout: u64,
    /// The bytes of standard error that are kept (the first ones); the rest is read and
    /// dropped, so a program with long diagnostics is not blocked by them.
    pub stderr: u64,
    /// Start the program in a process group of its own and stop the whole group, so that
    /// what it started does not outlive it (Unix; elsewhere only the program is stopped).
    /// A program in a group of its own does not get the terminal's Ctrl-C: use it for
    /// programs that run on their own, not for a person's command.
    pub own_group: bool,
}

/// A program that ran to its end within its [`Limits`], whatever its exit status.
#[derive(Debug)]
pub struct Ran {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    /// The first [`Limits::stderr`] bytes of its diagnostics.
    pub stderr: Vec<u8>,
    /// Whether it wrote more diagnostics than were kept.
    pub stderr_cut: bool,
}

/// Why a run has no result. In every case but [`Stopped::Spawn`] the program was stopped.
#[derive(Debug)]
pub enum Stopped {
    /// It did not start.
    Spawn(io::Error),
    /// It, or something holding its output open, was still there after [`Limits::within`].
    TimedOut(Duration),
    /// It wrote more than [`Limits::stdout`] bytes.
    TooLarge(u64),
    /// Its output or its end could not be read.
    Io(io::Error),
}

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Stopped::Spawn(e) => write!(f, "it did not start: {e}"),
            Stopped::TimedOut(d) => write!(f, "it took longer than {} s and was stopped", d.as_secs_f64()),
            Stopped::TooLarge(max) => write!(f, "it wrote more than {max} bytes and was stopped"),
            Stopped::Io(e) => write!(f, "its output could not be read: {e}"),
        }
    }
}

impl std::error::Error for Stopped {}

fn apart<T: Send + 'static>(name: &str, work: impl FnOnce() -> T + Send + 'static) -> Result<Receiver<T>, Stopped> {
    let (send, receive) = mpsc::channel();
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = send.send(work());
        })
        .map_err(Stopped::Io)?;
    Ok(receive)
}

fn take<T>(from: &Receiver<T>, deadline: Option<(Instant, Duration)>) -> Result<T, Stopped> {
    let gone = || Stopped::Io(io::Error::other("the reader of the program's output stopped"));
    match deadline {
        None => from.recv().map_err(|_| gone()),
        Some((at, within)) => from.recv_timeout(at.saturating_duration_since(Instant::now())).map_err(|e| match e {
            RecvTimeoutError::Timeout => Stopped::TimedOut(within),
            RecvTimeoutError::Disconnected => gone(),
        }),
    }
}

fn end(child: &mut Child, deadline: Option<(Instant, Duration)>) -> Result<ExitStatus, Stopped> {
    let Some((at, within)) = deadline else { return child.wait().map_err(Stopped::Io) };
    let mut pause = Duration::from_millis(1);
    loop {
        if let Some(status) = child.try_wait().map_err(Stopped::Io)? {
            return Ok(status);
        }
        if Instant::now() >= at {
            return Err(Stopped::TimedOut(within));
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

fn stop(child: &mut Child, own_group: bool) {
    #[cfg(unix)]
    if own_group {
        // What it started may hold its pipes open after it ends.
        let _ = rustix::process::kill_process_group(rustix::process::Pid::from_child(child), rustix::process::Signal::KILL);
    }
    #[cfg(not(unix))]
    let _ = own_group;
    let _ = child.kill();
    let _ = child.wait();
}

/// Run `command` to its end within `limits`, `input` on its standard input (none when
/// `None`). The caller sets the program, its arguments, environment and folder; the three
/// standard streams are set here. A program that goes past a limit is stopped and is an
/// error; one that ends is [`Ran`], and its exit status is the caller's to judge.
pub fn run_bounded(command: &mut Command, input: Option<Vec<u8>>, limits: &Limits) -> Result<Ran, Stopped> {
    command.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    if limits.own_group {
        std::os::unix::process::CommandExt::process_group(command, 0);
    }
    let mut child = command.spawn().map_err(Stopped::Spawn)?;
    let deadline = limits.within.map(|d| (Instant::now() + d, d));
    let (max_out, max_err) = (limits.stdout, limits.stderr);
    let result = (|| {
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (stdin, Some(out), Some(mut err)) = pipes else { return Err(Stopped::Io(io::Error::other("the program's pipes are missing"))) };
        // Written apart, so that a program that answers before reading all of it never blocks us.
        if let (Some(input), Some(mut stdin)) = (input, stdin) {
            let _ = apart("run-input", move || stdin.write_all(&input))?;
        }
        let answer = apart("run-output", move || crate::files::read_at_most(out, max_out))?;
        let diagnostics = apart("run-diagnostics", move || {
            let mut kept = Vec::new();
            err.by_ref().take(max_err).read_to_end(&mut kept)?;
            let more = io::copy(&mut err, &mut io::sink())?;
            Ok::<_, io::Error>((kept, more > 0))
        })?;
        let stdout = take(&answer, deadline)?.map_err(|e| match crate::files::too_large(&e) {
            Some(_) => Stopped::TooLarge(max_out),
            None => Stopped::Io(e),
        })?;
        let (stderr, stderr_cut) = take(&diagnostics, deadline)?.map_err(Stopped::Io)?;
        let status = end(&mut child, deadline)?;
        Ok(Ran { status, stdout, stderr, stderr_cut })
    })();
    if result.is_err() {
        stop(&mut child, limits.own_group);
    }
    result
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        c
    }

    fn limits(ms: u64) -> Limits {
        Limits { within: Some(Duration::from_millis(ms)), stdout: 1024, stderr: 16, own_group: true }
    }

    #[test]
    fn a_program_that_ends_gives_its_status_and_what_it_wrote() {
        let ran = run_bounded(&mut sh("cat; echo 0123456789abcdefXYZ >&2; exit 3"), Some(b"hello".to_vec()), &limits(10_000)).unwrap();
        assert_eq!((ran.status.code(), ran.stdout.as_slice()), (Some(3), b"hello".as_slice()));
        // The first bytes of its diagnostics, and that there were more.
        assert_eq!((ran.stderr.as_slice(), ran.stderr_cut), (b"0123456789abcdef".as_slice(), true));
        let quiet = run_bounded(&mut sh("true"), None, &limits(10_000)).unwrap();
        assert!(quiet.status.success() && quiet.stdout.is_empty() && !quiet.stderr_cut);
    }

    #[test]
    fn long_diagnostics_do_not_block_a_program() {
        // More than a pipe holds, on both streams, with a small limit on what is kept.
        let ran = run_bounded(&mut sh("head -c 300000 /dev/zero >&2; echo done"), None, &limits(20_000)).unwrap();
        assert_eq!((ran.stdout.as_slice(), ran.stderr.len(), ran.stderr_cut), (b"done\n".as_slice(), 16, true));
    }

    #[test]
    fn a_program_past_its_time_is_stopped_with_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("late");
        // The child of the program holds the output open and would write the mark later.
        let script = format!("(sleep 2; echo late > {}) & sleep 30", mark.display());
        let started = Instant::now();
        let e = run_bounded(&mut sh(&script), None, &limits(300)).unwrap_err();
        assert!(matches!(e, Stopped::TimedOut(_)), "{e}");
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(2500));
        assert!(!mark.exists(), "what the program started outlived it");
        // It ended, and what it started still holds its output: the limit holds there too.
        let e = run_bounded(&mut sh("sleep 30 & exit 0"), None, &limits(300)).unwrap_err();
        assert!(matches!(e, Stopped::TimedOut(_)), "{e}");
    }

    #[test]
    fn a_program_that_writes_too_much_is_stopped() {
        let started = Instant::now();
        let e = run_bounded(&mut sh("head -c 300000 /dev/zero; sleep 30"), None, &limits(20_000)).unwrap_err();
        assert!(matches!(e, Stopped::TooLarge(1024)), "{e}");
        assert!(started.elapsed() < Duration::from_secs(10));
        // At the limit is within it.
        let ran = run_bounded(&mut sh("head -c 1024 /dev/zero"), None, &limits(20_000)).unwrap();
        assert_eq!(ran.stdout.len(), 1024);
    }

    #[test]
    fn a_program_that_does_not_start_says_so() {
        let e = run_bounded(&mut Command::new("/nonexistent/cpt-run-test"), None, &limits(1000)).unwrap_err();
        assert!(matches!(e, Stopped::Spawn(_)), "{e}");
    }
}
