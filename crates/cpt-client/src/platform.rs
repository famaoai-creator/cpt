//! OS-specific helpers shared with the CLI.
use std::path::PathBuf;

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
        if meta.uid() != 0 || meta.dev() != root || meta.is_symlink()
            || !statvfs(entry).ok()?.f_flag.contains(StatVfsMountFlags::RDONLY)
        {
            return None;
        }
    }
    Some(path)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn system_program(_: &std::path::Path) -> Option<PathBuf> {
    None
}
