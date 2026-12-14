//! Run a pinned program itself, not whatever its path holds at the time. The pin
//! (sha256) is checked on the bytes that execute: the program is copied to a private
//! folder, the copy is hashed, and only the copy runs — replacing or rewriting the
//! original afterwards, or in the middle of a slow read, changes nothing.

use crate::files::Locked;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// Keep the verified file until the child exits: an interpreter may still need
/// to open a script after spawn, and Windows can lock a running executable.
#[derive(Debug)]
pub struct Pinned {
    dir: Option<PathBuf>,
    /// The copy that was hashed and runs (the program itself, for an anchored one).
    pub program: PathBuf,
}

impl Drop for Pinned {
    fn drop(&mut self) {
        if let Some(dir) = &self.dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// The program `prog` (an absolute path, or a name found on PATH) as a file:
/// [`crate::platform::program`] with this process's PATH, which a pinned program keeps.
fn resolve(prog: &str) -> Result<PathBuf, String> {
    crate::platform::program_on_path(prog)
}

/// The program `prog`, resolved as [`pinned_command`] resolves it, when it is the one
/// pinned by `sha256` (read now: to run it, use [`pinned_command`]).
pub fn holds(prog: &str, sha256: &str) -> Result<PathBuf, String> {
    let p = resolve(prog)?;
    holds_at(&p, &p, sha256)?;
    Ok(p)
}

/// Whether the bytes of `file` are the program pinned by `sha256`: the one comparison of a
/// pin. `shown` names the program in the error (the original, when `file` is its copy).
pub fn holds_at(file: &Path, shown: &Path, sha256: &str) -> Result<(), String> {
    let h = crate::sha256_file(file)?;
    if h.eq_ignore_ascii_case(sha256) {
        Ok(())
    } else {
        Err(format!("{} is not the program that was pinned (sha256 {h}, pinned {sha256}): not run", shown.display()))
    }
}

fn command(path: &Path, original: &str) -> Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut cmd = Command::new(path);
        cmd.arg0(original);
        cmd
    }
    #[cfg(not(unix))]
    {
        let _ = original;
        Command::new(path)
    }
}

/// How long a copy may stay open for writing in children that have not exec'd yet. A fork
/// reaches its exec in milliseconds; the rest is for a machine that is very busy.
const WRITERS_GONE: Duration = Duration::from_secs(10);

/// A new file at `path`, open for writing and locked. The OS keeps the lock until every copy
/// of this open file is closed, the ones in children being started on other threads too:
/// [`wait_for_writers`] sees them by it. So it is not a [`Locked`], which unlocks at once.
fn writer(path: &Path) -> io::Result<File> {
    let file = File::options().write(true).create_new(true).open(path)?;
    file.lock()?;
    Ok(file)
}

/// Wait until no copy of the open file [`writer`] made for `path` is left, at most `limit`.
fn wait_for_writers(path: &Path, limit: Duration) -> io::Result<()> {
    let until = Instant::now() + limit;
    while Locked::take(File::open(path)?)?.is_none() {
        if Instant::now() >= until {
            return Err(io::Error::new(io::ErrorKind::TimedOut, format!("still open for writing after {limit:?}; try again")));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

/// Write what `from` reads as the new file `path` (it must not exist), which can be executed
/// when this returns: the one way to write a program and then run it. Linux refuses to
/// execute a file that anyone has open for writing ("Text file busy"), and a child started on
/// another thread has a copy of our open file until it execs. The wait is here and not a
/// retry at the spawn, because a sandbox may be what executes the file. The caller makes it
/// executable (its mode is the caller's choice).
pub fn write_program(path: &Path, from: &mut dyn io::Read) -> Result<(), String> {
    let mut to = writer(path).map_err(|e| format!("{}: {e}", path.display()))?;
    io::copy(from, &mut to).map_err(|e| format!("{}: {e}", path.display()))?;
    drop(to);
    wait_for_writers(path, WRITERS_GONE).map_err(|e| format!("{}: {e}", path.display()))
}

/// Copy `src` to the new file `copy`, which can be executed when this returns ([`write_program`]).
fn copy_to_run(src: &Path, copy: &Path) -> Result<(), String> {
    // The fault was not seen on these, and the system's own copy keeps what it notes beside
    // the bytes (macOS: quarantine), which a copy of the bytes alone would drop.
    if cfg!(any(windows, target_os = "macos")) {
        return std::fs::copy(src, copy).map(|_| ()).map_err(|e| format!("{}: {e}", src.display()));
    }
    let mut from = File::open(src).map_err(|e| format!("{}: {e}", src.display()))?;
    write_program(copy, &mut from)
}

/// The pinned program as a command that runs its own bytes: `prog` is copied to a private
/// folder, the copy is hashed against `sha256`, and the command runs that copy — what the
/// pin was checked on. Selected macOS system programs on the read-only OS volume
/// run in place. Keep the returned [`Pinned`] until the child has exited.
/// On Unix the program is given its original path as argument
/// zero; a script that looks for its helpers beside its own file finds them beside the
/// copy instead — pin the helpers with it, or use absolute paths inside the program.
pub fn pinned_command(prog: &str, sha256: &str) -> Result<(Command, Pinned), String> {
    let src = resolve(prog)?;
    if let Some(src) = crate::platform::system_program(&src) {
        // Not writable, not replaceable: the pin is checked all the same (the file is
        // read now, and what is read is what runs — nothing can switch it after).
        holds_at(&src, &src, sha256)?;
        return Ok((command(&src, prog), Pinned { dir: None, program: src }));
    }
    let dir = crate::platform::fresh_private_dir("cpt-pinned").map_err(|e| format!("no private folder for the pinned program: {e}"))?;
    let copy = dir.join(src.file_name().unwrap_or_else(|| std::ffi::OsStr::new("program")));
    let pinned = Pinned { dir: Some(dir.clone()), program: copy.clone() };
    copy_to_run(&src, &copy)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Never inherit special bits or broader write permissions.
        std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o500)).map_err(|e| e.to_string())?;
    }
    holds_at(&copy, &src, sha256)?;
    Ok((command(&copy, prog), pinned))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Write;

    fn script(dir: &tempfile::TempDir, body: &str) -> (PathBuf, String) {
        let p = dir.path().join("prog.sh");
        std::fs::write(&p, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let h = crate::sha256_hex(std::fs::read(&p).unwrap());
        (p, h)
    }

    #[test]
    fn the_program_that_runs_is_the_one_that_was_pinned() {
        let dir = tempfile::tempdir().unwrap();
        let (p, h) = script(&dir, "#!/bin/sh\necho original\n");
        let (mut c, pinned) = pinned_command(p.to_str().unwrap(), &h).unwrap();
        // Replacing the program after the command was made changes nothing: the copy
        // that was hashed is what runs.
        std::fs::write(&p, "#!/bin/sh\necho replaced\n").unwrap();
        let out = c.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "original");
        let place = pinned.program.clone();
        drop(pinned);
        assert!(!pinned_dir_remains(&place));
    }

    #[test]
    fn a_copy_is_ready_only_when_nobody_has_it_open_for_writing() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("copy");
        let file = writer(&p).unwrap();
        // What a child that has not exec'd yet holds: the same open file.
        let in_child = file.try_clone().unwrap();
        drop(file);
        let e = wait_for_writers(&p, Duration::from_millis(20)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut, "{e}");
        drop(in_child);
        wait_for_writers(&p, WRITERS_GONE).unwrap();
    }

    #[test]
    fn a_read_only_user_script_is_copied_into_a_private_directory() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (p, h) = script(&dir, "#!/bin/sh\nexit 0\n");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o555)).unwrap();
        assert!(crate::platform::system_program(&dir.path().join("missing")).is_none());
        let (_, pinned) = pinned_command(p.to_str().unwrap(), &h).unwrap();
        assert_ne!(pinned.program, p);
        assert_eq!(pinned.program.parent().unwrap().metadata().unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(pinned.program.metadata().unwrap().permissions().mode() & 0o777, 0o500);
    }

    #[test]
    fn a_written_program_runs_at_once_and_an_existing_file_is_not_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("prog.sh");
        write_program(&p, &mut "#!/bin/sh\necho written\n".as_bytes()).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = Command::new(&p).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "written");
        assert!(write_program(&p, &mut "#!/bin/sh\necho other\n".as_bytes()).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "#!/bin/sh\necho written\n");
    }

    fn pinned_dir_remains(p: &Path) -> bool {
        p.parent().is_some_and(|d| d.exists())
    }

    #[test]
    fn a_program_that_no_longer_matches_the_pin_does_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let (p, h) = script(&dir, "#!/bin/sh\necho original\n");
        // Rewritten before the command is made: the copy is not the pinned one.
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        writeln!(f).unwrap();
        drop(f);
        let e = pinned_command(p.to_str().unwrap(), &h).unwrap_err();
        assert!(e.contains("pinned"), "{e}");
    }

    #[test]
    fn the_copy_of_a_matching_program_still_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (p, h) = script(&dir, "#!/bin/sh\necho hi\n");
        let (mut c, _pinned) = pinned_command(p.to_str().unwrap(), &h).unwrap();
        let out = c.output().unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hi");
    }

    #[test]
    fn a_program_sees_its_pinned_path_as_argument_zero() {
        // A direct binary (here sh itself, pinned) is given the path the operator wrote
        // as its argument zero. Scripts see the copy's path instead: the interpreter
        // takes the script's place from the kernel, not from argument zero.
        let h = crate::sha256_hex(std::fs::read("/bin/sh").unwrap());
        let (mut c, _pinned) = pinned_command("/bin/sh", &h).unwrap();
        let out = c.args(["-c", "echo \"$0\""]).output().unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "/bin/sh");
    }

    #[test]
    fn a_pinned_program_is_resolved_as_every_program_cpt_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (p, h) = script(&dir, "#!/bin/sh\nexit 0\n");
        assert_eq!(holds(p.to_str().unwrap(), &h), Ok(p.clone()));
        // A relative path is not run, even where it leads to the pinned program.
        let here = std::env::current_dir().unwrap();
        let up: PathBuf = here.components().skip(1).map(|_| "..").collect();
        let relative = up.join(p.strip_prefix("/").unwrap());
        assert!(relative.is_file());
        let e = pinned_command(relative.to_str().unwrap(), &h).unwrap_err();
        assert!(e.contains("relative path"), "{e}");
        assert!(holds(relative.to_str().unwrap(), &h).is_err());
        assert!(holds(p.to_str().unwrap(), &"0".repeat(64)).unwrap_err().contains("pinned"));
    }
}
