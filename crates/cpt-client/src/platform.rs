//! OS-specific helpers shared with the CLI.
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

/// Find cpt for an interactive client. An explicit path is authoritative. Only
/// when omitted do we try beside this program and finally the system PATH.
pub fn find_cpt(named: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(p) = named {
        return if p.is_absolute() && p.is_file() {
            Ok(p.to_path_buf())
        } else {
            Err(format!("--cpt {}: must be an absolute path to an existing cpt binary", p.display()))
        };
    }
    let exe = if cfg!(windows) { "cpt.exe" } else { "cpt" };
    if let Some(beside) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(exe))).filter(|p| p.is_file()) {
        return Ok(beside);
    }
    std::env::var_os("PATH")
        .and_then(|p| find_on(exe, &p))
        .ok_or_else(|| format!("cpt was not found: pass --cpt /absolute/path/cpt or put it on PATH ({})", SEARCHED))
}

/// Minimal environment for a restricted worker. Never inherit a search path.
pub fn restricted_env(scratch: &Path) -> Vec<(String, std::ffi::OsString)> {
    let mut vars = vec![("HOME".into(), scratch.into()), ("TMPDIR".into(), scratch.into()), ("LANG".into(), "C.UTF-8".into())];
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot").map(PathBuf::from).filter(|p| p.is_absolute());
        let path = root.as_ref().map(|p| p.join("System32")).unwrap_or_default();
        if let Some(root) = root {
            vars.push(("SystemRoot".into(), root.into()));
        }
        vars.extend([("PATH".into(), path.into()), ("TEMP".into(), scratch.into()), ("TMP".into(), scratch.into()), ("USERPROFILE".into(), scratch.into())]);
    }
    #[cfg(not(windows))]
    vars.push(("PATH".into(), "/usr/bin:/bin".into()));
    vars
}

/// The extensions Windows tries for a bare program name on PATH (its PATHEXT, as cpt reads it).
pub const WINDOWS_PATH_EXTS: &[&str] = &[".exe", ".cmd", ".bat", ".com"];

/// The extensions this OS tries for a bare program name on PATH (`""`: the name as it is).
pub const PATH_EXTS: &[&str] = if cfg!(windows) { WINDOWS_PATH_EXTS } else { &[""] };

/// Where [`find_on`] looks, for a message that says a program is not found: PATH's folders
/// given relative (`.`, an empty entry) were searched before and are not now.
pub const SEARCHED: &str =
    "cpt looks only in PATH's absolute folders, for a file it may run (on Unix, one with an execute bit): put a program's folder on PATH as an absolute path";

/// Program `name` on `path` (a PATH value), as this OS runs it: [`find_on_exts`] with
/// [`PATH_EXTS`]. The one PATH lookup for cpt and the programs built on it, so that what a
/// check finds is what is started.
pub fn find_on(name: &str, path: &OsStr) -> Option<PathBuf> {
    find_on_exts(name, path, PATH_EXTS)
}

/// Program `name` on `path`, trying `exts` after a name without an extension. Only a bare
/// name is searched (one component, no separator: a path is not a PATH lookup), only in
/// absolute folders (a relative one would lead wherever the caller runs), and only a regular
/// file is taken, on Unix one with an execute bit, as the OS would run it.
pub fn find_on_exts(name: &str, path: &OsStr, exts: &[&str]) -> Option<PathBuf> {
    let mut parts = Path::new(name).components();
    let bare = matches!((parts.next(), parts.next()), (Some(Component::Normal(n)), None) if n == OsStr::new(name));
    if !bare || name.contains('/') || name.contains(std::path::MAIN_SEPARATOR) {
        return None;
    }
    let exts = if Path::new(name).extension().is_some() { &[""][..] } else { exts };
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| exts.iter().map(move |ext| dir.join(format!("{name}{ext}"))))
        .find(|p| runnable(p))
}

/// The program cpt starts for `name_or_path`, as an absolute path: the one resolution for
/// every program cpt runs, so that what is checked is what is started. `path` is the PATH
/// the child gets (its own, when its environment sets one; else this process's).
/// - A bare name is looked up with [`find_on`]: PATH's absolute folders only, a file the OS
///   may run, on Windows with [`PATH_EXTS`] (`npx` is `npx.cmd`).
/// - An absolute path is taken as it is, when it is a file the OS may run (on Windows,
///   without an extension, the first of [`PATH_EXTS`] that is).
/// - Any other path (`./x`, `bin/x`) is refused: it would lead wherever cpt runs.
pub fn program(name_or_path: &str, path: Option<&OsStr>) -> Result<PathBuf, String> {
    program_exts(name_or_path, path, PATH_EXTS)
}

/// [`program`] with this process's PATH, for a child that keeps it.
pub fn program_on_path(name_or_path: &str) -> Result<PathBuf, String> {
    program(name_or_path, std::env::var_os("PATH").as_deref())
}

/// [`program`], trying `exts` (another platform's, in a test or for a description).
pub fn program_exts(name_or_path: &str, path: Option<&OsStr>, exts: &[&str]) -> Result<PathBuf, String> {
    if name_or_path.is_empty() {
        return Err("no program is named".into());
    }
    let p = Path::new(name_or_path);
    if p.is_absolute() {
        let with_ext = |ext: &&str| PathBuf::from(format!("{name_or_path}{ext}"));
        let tries: Vec<PathBuf> = if p.extension().is_some() { vec![p.to_path_buf()] } else { exts.iter().map(with_ext).collect() };
        return tries
            .into_iter()
            .find(|p| runnable(p))
            .ok_or_else(|| format!("{name_or_path} is not a program cpt may run: it is missing, is not a file, or (on Unix) has no execute bit"));
    }
    let mut parts = p.components();
    let bare = matches!((parts.next(), parts.next()), (Some(Component::Normal(n)), None) if n == OsStr::new(name_or_path));
    if !bare || name_or_path.contains('/') || name_or_path.contains(std::path::MAIN_SEPARATOR) {
        return Err(format!(
            "{name_or_path} is a relative path, which would lead wherever cpt runs: write the program's absolute path, or a bare name found on PATH"
        ));
    }
    let Some(path) = path else {
        return Err(format!("{name_or_path} is not found: PATH is not set; write the program's absolute path"));
    };
    let shows = if cfg!(windows) { "where.exe" } else { "command -v" };
    find_on_exts(name_or_path, path, exts)
        .ok_or_else(|| format!("{name_or_path} is not found ({SEARCHED}); or write the program's absolute path (`{shows} {name_or_path}` shows it)"))
}

/// A regular file (through links) the OS may run: on Unix, with an execute bit.
fn runnable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// Create a new, owner-only (on Unix) temporary directory without reusing existing names.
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

// Some macOS system binaries cannot be run from a copy. Only trust canonical
// system paths on the read-only OS volume. Any lookup error selects a copy.
#[cfg(target_os = "macos")]
pub(crate) fn system_program(src: &std::path::Path) -> Option<PathBuf> {
    use rustix::fs::{statvfs, StatVfsMountFlags};
    use std::os::unix::fs::MetadataExt;
    let path = src.canonicalize().ok()?;
    if !matches!(path.parent()?.to_str()?, "/bin" | "/sbin" | "/usr/bin" | "/usr/sbin") {
        return None;
    }
    let root = std::fs::metadata("/").ok()?.dev();
    for entry in path.ancestors() {
        let meta = entry.symlink_metadata().ok()?;
        if meta.uid() != 0 || meta.dev() != root || meta.is_symlink() || !statvfs(entry).ok()?.f_flag.contains(StatVfsMountFlags::RDONLY) {
            return None;
        }
    }
    Some(path)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn system_program(_: &std::path::Path) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_cpt_never_falls_back() {
        let exe = std::env::current_exe().unwrap();
        assert_eq!(find_cpt(Some(&exe)).unwrap(), exe);
        assert!(find_cpt(Some(Path::new("cpt"))).is_err());
        assert!(find_cpt(exe.parent()).is_err());
        assert!(find_cpt(Some(&exe.join("missing"))).is_err());
    }

    #[test]
    fn restricted_workers_only_get_scratch_and_system_paths() {
        let scratch = std::env::temp_dir().join("worker");
        let vars = restricted_env(&scratch).into_iter().collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(Path::new(&vars["HOME"]), scratch);
        assert_eq!(Path::new(&vars["TMPDIR"]), scratch);
        #[cfg(unix)]
        assert_eq!(vars["PATH"], "/usr/bin:/bin");
        #[cfg(windows)]
        assert_eq!(Path::new(&vars["PATH"]), Path::new(&vars["SystemRoot"]).join("System32"));
        assert!(!vars.contains_key("USER"));
    }

    fn write(p: &Path, mode: u32) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        #[cfg(not(unix))]
        let _ = mode;
    }

    #[test]
    fn a_program_is_the_first_runnable_file_of_its_name_in_an_absolute_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        std::fs::create_dir_all(d.join("a/p")).unwrap();
        write(&d.join("b/p"), 0o644);
        write(&d.join("c/p"), 0o755);
        write(&d.join("d/p"), 0o755);
        let path = std::env::join_paths([d.join("missing"), d.join("a"), d.join("b"), d.join("c"), d.join("d")]).unwrap();
        // A folder is no program, nor (on Unix) a file without an execute bit.
        let first = if cfg!(unix) { d.join("c/p") } else { d.join("b/p") };
        assert_eq!(find_on_exts("p", &path, &[""]), Some(first));
        assert_eq!(find_on_exts("q", &path, &[""]), None);
        assert_eq!(find_on_exts("p", OsStr::new(""), &[""]), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_program_is_that_program() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        write(&d.join("real/p"), 0o755);
        std::fs::create_dir_all(d.join("bin")).unwrap();
        std::os::unix::fs::symlink(d.join("real/p"), d.join("bin/p")).unwrap();
        std::os::unix::fs::symlink(d.join("nowhere"), d.join("bin/q")).unwrap();
        assert_eq!(find_on("p", d.join("bin").as_os_str()), Some(d.join("bin/p")));
        assert_eq!(find_on("q", d.join("bin").as_os_str()), None, "a dangling link");
    }

    #[test]
    fn a_name_with_a_folder_in_it_is_not_searched() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        write(&d.join("x/p"), 0o755);
        for name in ["x/p", "./p", "../x/p", "x/", "", ".", ".."] {
            assert_eq!(find_on(name, d.as_os_str()), None, "{name:?}");
        }
        assert_eq!(find_on(d.join("x/p").to_str().unwrap(), d.as_os_str()), None, "an absolute path");
    }

    #[cfg(unix)]
    #[test]
    fn a_relative_folder_on_path_is_not_searched() {
        let tmp = tempfile::tempdir().unwrap();
        write(&tmp.path().join("bin/p"), 0o755);
        // The same folder, relative to the current one.
        let here = std::env::current_dir().unwrap();
        let up: PathBuf = here.components().skip(1).map(|_| "..").collect();
        let relative = up.join(tmp.path().strip_prefix("/").unwrap()).join("bin");
        assert!(relative.join("p").is_file());
        assert_eq!(find_on("p", relative.as_os_str()), None);
        assert_eq!(find_on("p", tmp.path().join("bin").as_os_str()), Some(tmp.path().join("bin/p")));
    }

    #[test]
    fn windows_tries_its_extensions_after_a_bare_name_and_none_after_a_name_with_one() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        write(&d.join("a/p.cmd"), 0o755);
        write(&d.join("b/p.exe"), 0o755);
        write(&d.join("b/p"), 0o755);
        let path = std::env::join_paths([d.join("a"), d.join("b")]).unwrap();
        assert_eq!(find_on_exts("p", &path, WINDOWS_PATH_EXTS), Some(d.join("a/p.cmd")), "PATH order first, then the extensions");
        assert_eq!(find_on_exts("p.exe", &path, WINDOWS_PATH_EXTS), Some(d.join("b/p.exe")));
        assert_eq!(find_on_exts("p.cmd.exe", &path, WINDOWS_PATH_EXTS), None);
        assert_eq!(find_on_exts("p", &path, &[""]), Some(d.join("b/p")));
    }

    #[test]
    fn a_program_is_a_bare_name_on_the_given_path_or_an_absolute_path_and_nothing_else() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        write(&d.join("bin/p"), 0o755);
        write(&d.join("child/p"), 0o755);
        write(&d.join("bin/plain"), 0o644);
        let bin = d.join("bin");
        let abs = d.join("bin/p");
        // A bare name: on the PATH given, which is the child's when it sets one.
        assert_eq!(program_exts("p", Some(bin.as_os_str()), &[""]), Ok(abs.clone()));
        assert_eq!(program_exts("p", Some(d.join("child").as_os_str()), &[""]), Ok(d.join("child/p")));
        let e = program_exts("q", Some(bin.as_os_str()), &[""]).unwrap_err();
        assert!(e.contains(SEARCHED) && e.contains(if cfg!(windows) { "where.exe q" } else { "command -v q" }), "{e}");
        assert!(program_exts("p", None, &[""]).unwrap_err().contains("PATH is not set"));
        // An absolute path: as it is, when it may run.
        assert_eq!(program_exts(abs.to_str().unwrap(), None, &[""]), Ok(abs.clone()));
        assert!(program_exts(d.join("bin/none").to_str().unwrap(), None, &[""]).is_err());
        assert!(program_exts(bin.to_str().unwrap(), None, &[""]).is_err(), "a folder");
        if cfg!(unix) {
            assert!(program_exts(d.join("bin/plain").to_str().unwrap(), None, &[""]).is_err(), "no execute bit");
            assert!(program_exts("plain", Some(bin.as_os_str()), &[""]).is_err(), "no execute bit");
        }
        // Any other path is refused, even when it leads to a program from here.
        for name in ["./p", "bin/p", "../p", ".", "..", "p/"] {
            let e = program_exts(name, Some(bin.as_os_str()), &[""]).unwrap_err();
            assert!(e.contains("relative path"), "{name}: {e}");
        }
        assert_eq!(program_exts("", Some(bin.as_os_str()), &[""]), Err("no program is named".into()));
    }

    #[test]
    fn windows_finds_a_program_by_its_extensions_bare_or_absolute() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        write(&d.join("bin/npx.cmd"), 0o755);
        let bin = d.join("bin");
        assert_eq!(program_exts("npx", Some(bin.as_os_str()), WINDOWS_PATH_EXTS), Ok(d.join("bin/npx.cmd")));
        let abs = d.join("bin/npx");
        assert_eq!(program_exts(abs.to_str().unwrap(), None, WINDOWS_PATH_EXTS), Ok(d.join("bin/npx.cmd")));
        assert!(program_exts(abs.to_str().unwrap(), None, &[""]).is_err());
    }
}
