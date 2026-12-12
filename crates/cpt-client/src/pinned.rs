//! Run a pinned program itself, not whatever its path holds at the time. The pin
//! (sha256) is checked on the bytes that execute: the program is copied to a private
//! folder, the copy is hashed, and only the copy runs — replacing or rewriting the
//! original afterwards, or in the middle of a slow read, changes nothing.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The private folder a pinned program was copied into. Dropping it removes the copy;
/// a program already started does not need it (its bytes are the process's own — on
/// Windows the file is locked while it runs and the removal fails, which is harmless).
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

/// The program `prog` (a path, or a name found on PATH) as a file.
fn resolve(prog: &str) -> Result<PathBuf, String> {
    if prog.contains('/') || prog.contains(std::path::MAIN_SEPARATOR) {
        return Ok(PathBuf::from(prog));
    }
    let ext = if cfg!(windows) { ".exe" } else { "" };
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        let p = dir.join(format!("{prog}{ext}"));
        if p.is_file() {
            return Ok(p);
        }
        let bare = dir.join(prog);
        if bare.is_file() {
            return Ok(bare);
        }
    }
    Err(format!("{prog} is not found"))
}

fn sha256_file(p: &Path) -> Result<String, String> {
    Ok(crate::sha256_hex(std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?))
}

/// A unique private folder for one copy.
fn private_dir() -> Result<PathBuf, String> {
    for n in 0..100u32 {
        let dir = std::env::temp_dir().join(format!("cpt-pinned-{}-{n}", std::process::id()));
        match std::fs::create_dir(&dir) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
                }
                return Ok(dir);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("no private folder for the pinned program: {e}")),
        }
    }
    Err("no private folder for the pinned program".into())
}

/// Whether the process's own user can write `p` — the file's bytes, or, for a folder,
/// what its names mean. Asked of the real user, as access(2) asks: what a process of the
/// operator's session could do, it answers.
#[cfg(unix)]
fn writable(p: &Path) -> bool {
    rustix::fs::access(p, rustix::fs::Access::WRITE_OK).is_ok()
}

/// Whether nothing the process's user can do changes what `p` means: the file is not
/// writable, and no folder above it is either (a writable folder's entries can be
/// replaced though the file in them cannot). The system's own programs are so, being the
/// sealed system's files. They run where they are — a copy of some of them would not even
/// start — and no harm comes of it: what cannot be written cannot be switched, so the
/// bytes the pin was checked on are the bytes that run without a copy.
#[cfg(unix)]
fn anchored(p: &Path) -> bool {
    let mut at = Some(p);
    while let Some(q) = at {
        if writable(q) {
            return false;
        }
        at = q.parent();
    }
    true
}

/// The pinned program as a command that runs its own bytes: `prog` is copied to a private
/// folder, the copy is hashed against `sha256`, and the command runs that copy — what the
/// pin was checked on and nothing else. What cannot be written or replaced at all (the
/// system's own programs) runs where it is instead. Keep the returned [`Pinned`] until
/// the program has started. On unix the program is given its original path as argument
/// zero; a script that looks for its helpers beside its own file finds them beside the
/// copy instead — pin the helpers with it, or use absolute paths inside the program.
pub fn pinned_command(prog: &str, sha256: &str) -> Result<(Command, Pinned), String> {
    let src = resolve(prog)?;
    #[cfg(unix)]
    if anchored(&src) {
        // Not writable, not replaceable: the pin is checked all the same (the file is
        // read now, and what is read is what runs — nothing can switch it after).
        let h = sha256_file(&src)?;
        if !h.eq_ignore_ascii_case(sha256) {
            return Err(format!("{} is not the program that was pinned (sha256 {h}, pinned {sha256}): not run", src.display()));
        }
        let mut c = Command::new(&src);
        std::os::unix::process::CommandExt::arg0(&mut c, prog);
        return Ok((c, Pinned { dir: None, program: src }));
    }
    let dir = private_dir()?;
    let copy = dir.join(src.file_name().unwrap_or_else(|| std::ffi::OsStr::new("program")));
    let pinned = Pinned { dir: Some(dir.clone()), program: copy.clone() };
    std::fs::copy(&src, &copy).map_err(|e| format!("{}: {e}", src.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // fs::copy keeps the source's mode; be sure the copy can execute.
        let mode = std::fs::metadata(&copy).map_err(|e| e.to_string())?.permissions().mode();
        std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(mode | 0o700)).map_err(|e| e.to_string())?;
    }
    let h = sha256_file(&copy)?;
    if !h.eq_ignore_ascii_case(sha256) {
        return Err(format!("{} is not the program that was pinned (sha256 {h}, pinned {sha256}): not run", src.display()));
    }
    let mut c = Command::new(&copy);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::arg0(&mut c, prog);
    Ok((c, pinned))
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
}
