//! Reading at most so much, writing a file whole, copying a folder whole, and holding a
//! lock file.
use std::fs::{File, TryLockError};
use std::io::{self, BufRead, Read, Write};
use std::path::Path;

/// What was read went past its limit: nothing of it is used (it is never cut short).
/// Carried in an [`io::Error`] of kind [`io::ErrorKind::FileTooLarge`] (a stream's too);
/// [`too_large`] finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooLarge {
    /// The limit, in bytes.
    pub limit: u64,
    /// The file, when it was one.
    pub path: Option<std::path::PathBuf>,
}

impl std::fmt::Display for TooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(p) = &self.path {
            write!(f, "{}: ", p.display())?;
        }
        write!(f, "longer than the limit of {} bytes", self.limit)
    }
}

impl std::error::Error for TooLarge {}

fn over(limit: u64, path: Option<&Path>) -> io::Error {
    io::Error::new(io::ErrorKind::FileTooLarge, TooLarge { limit, path: path.map(Path::to_path_buf) })
}

/// Why an error of [`read_at_most`] or the others here failed, if it went past the limit.
pub fn too_large(e: &io::Error) -> Option<&TooLarge> {
    e.get_ref().and_then(|e| e.downcast_ref::<TooLarge>())
}

/// `cannot <verb> <path>: <why>` for an io error, to pass to `map_err`:
/// `fs::read(p).map_err(files::failed("read", p))`. The system's own text
/// (`Permission denied (os error 13)`) names neither the file nor what was tried. An error
/// that already starts with the path (a [`TooLarge`] of a file) is not given it twice.
pub fn failed<P: AsRef<Path>>(verb: &'static str, path: P) -> impl FnOnce(io::Error) -> String {
    move |e| {
        let (path, why) = (path.as_ref().display().to_string(), e.to_string());
        if why.starts_with(&path) {
            format!("cannot {verb} {why}")
        } else {
            format!("cannot {verb} {path}: {why}")
        }
    }
}

/// All of `r`, when it is at most `limit` bytes; else a [`TooLarge`] error, after reading
/// no more than `limit + 1` bytes.
pub fn read_at_most(r: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    r.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(over(limit, None));
    }
    Ok(bytes)
}

/// The file `path`, when it is at most `limit` bytes. Every error names the path.
pub fn read_file_at_most(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    File::open(path).and_then(|f| read_at_most(f, limit)).map_err(|e| match too_large(&e) {
        Some(_) => over(limit, Some(path)),
        None => io::Error::new(e.kind(), format!("{}: {e}", path.display())),
    })
}

/// All of `r` as UTF-8 text, when it is at most `limit` bytes.
pub fn read_string_at_most(r: impl Read, limit: u64) -> io::Result<String> {
    String::from_utf8(read_at_most(r, limit)?).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not UTF-8 text"))
}

/// [`read_file_at_most`] as UTF-8 text.
pub fn read_text_at_most(path: &Path, limit: u64) -> io::Result<String> {
    File::open(path).and_then(|f| read_string_at_most(f, limit)).map_err(|e| match too_large(&e) {
        Some(_) => over(limit, Some(path)),
        None if e.kind() == io::ErrorKind::InvalidData => io::Error::new(io::ErrorKind::InvalidData, format!("{}: not UTF-8 text", path.display())),
        None => io::Error::new(e.kind(), format!("{}: {e}", path.display())),
    })
}

/// The next line of `r` without its `\n` (and a `\r` before it), when the line is at most
/// `limit` bytes before the `\n`; `None` at the end. A longer line is a [`TooLarge`] error
/// after reading no more than `limit + 1` bytes of it; a line that is not UTF-8 is an
/// error of kind [`io::ErrorKind::InvalidData`].
pub fn read_line_at_most(r: &mut impl BufRead, limit: u64) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    if r.take(limit.saturating_add(1)).read_until(b'\n', &mut line)? == 0 {
        return Ok(None);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    } else if line.len() as u64 > limit {
        return Err(over(limit, None));
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    String::from_utf8(line).map(Some).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a line is not UTF-8 text"))
}

/// `text` as a plain relative path (`agreements/nda-ab`, a generation's id): one or more
/// names, with no `..`, `.`, root, drive, backslash or control character. What a worker
/// joins to its own folder from a request is checked with this, so a request names nothing
/// outside that folder.
pub fn plain_relative(text: &str) -> Result<&Path, String> {
    let p = Path::new(text);
    let plain = !text.is_empty()
        && !text.contains('\\')
        && !text.chars().any(crate::name::control)
        && p.components().all(|c| matches!(c, std::path::Component::Normal(_)))
        // `a/./b` and `a//b` have the same components as `a/b`: one spelling per path.
        && p.components().count() == text.split('/').count();
    if plain {
        Ok(p)
    } else {
        Err(format!("{text:?} is not a plain relative path"))
    }
}

/// The deepest folder [`copy_tree`] follows.
pub const MAX_TREE_DEPTH: usize = 64;

/// Copy the folder `from` to `to` whole: its regular files and folders. A link or a special
/// file is an error that names it (nothing is read through a link, and a copy that left
/// something out is not a copy), as is an entry that cannot be read or a folder deeper
/// than [`MAX_TREE_DEPTH`]. On an error `to` is left as far as it got: copy to a name
/// beside the destination and rename it.
pub fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    copy_level(from, to, 0)
}

fn copy_level(from: &Path, to: &Path, depth: usize) -> io::Result<()> {
    let at = |p: &Path, e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", p.display()));
    if depth > MAX_TREE_DEPTH {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{}: folders nested deeper than {MAX_TREE_DEPTH} are not copied", from.display())));
    }
    std::fs::create_dir_all(to).map_err(|e| at(to, e))?;
    for entry in std::fs::read_dir(from).map_err(|e| at(from, e))? {
        let entry = entry.map_err(|e| at(from, e))?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        // The entry's own kind: a link is a link, whatever it points to.
        let kind = entry.file_type().map_err(|e| at(&src, e))?;
        if kind.is_dir() {
            copy_level(&src, &dst, depth + 1)?;
        } else if kind.is_file() {
            std::fs::copy(&src, &dst).map_err(|e| at(&src, e))?;
        } else {
            let what = if kind.is_symlink() { "a link" } else { "a special file" };
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{}: {what} is not copied; remove it or put a regular file in its place", src.display()),
            ));
        }
    }
    Ok(())
}

/// Put `bytes` in place of the file `path` at once: written whole (and synced) to a new
/// file of this write's own beside it, then moved over `path` in one step. A reader sees
/// the old file or the new one, never half of one; two writes at once each publish a
/// whole file. The temporary name is a random dot-file ending in `.tmp` (intake skips
/// dot-files, cleanup removes old `.tmp` files); it is removed if the write fails.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write(path, bytes, false, true)
}

/// [`replace`], the file readable by its owner only (on Unix, mode 600).
pub fn replace_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write(path, bytes, true, true)
}

/// Put `bytes` at `path` as [`replace`] does, but only when no file is there: the
/// existence check and the publish are one filesystem step. If `path` already exists,
/// nothing is overwritten and the error's kind is [`io::ErrorKind::AlreadyExists`].
pub fn create_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write(path, bytes, false, false)
}

/// [`create_new`], the file readable by its owner only (on Unix, mode 600).
pub fn create_new_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write(path, bytes, true, false)
}

/// Keep a log that a program only ever appends to from growing for good: once `path` is
/// larger than `max_bytes` it is moved to `<path>.1`, the earlier `<path>.1` to `<path>.2`
/// and so on, and the one past `keep` is removed, so at most `keep` old files stay (about
/// `(keep + 1) * max_bytes` in all). Returns whether it was moved.
///
/// The file is moved, never emptied: a writer that has it open goes on writing into the
/// moved file and loses nothing, and the next one to open `path` starts a new file. Call it
/// before the output of one run begins. Two calls at once move the log once (the second
/// finds none to move); the old files may then move one place further than one call moves
/// them, so the oldest can go a round early.
pub fn rotate(path: &Path, max_bytes: u64, keep: usize) -> io::Result<bool> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.len() > max_bytes => {}
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    }
    let old = |n: usize| {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{n}"));
        std::path::PathBuf::from(name)
    };
    if keep == 0 {
        return std::fs::remove_file(path).map(|()| true);
    }
    for n in (1..keep).rev() {
        match std::fs::rename(old(n), old(n + 1)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    match std::fs::rename(path, old(1)) {
        Ok(()) => Ok(true),
        // Another call moved it between the look and here.
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[test]
fn a_log_over_its_size_is_moved_aside_and_only_so_many_old_ones_stay() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("x.log");
    assert!(!rotate(&log, 10, 2).unwrap(), "no log yet");
    fs::write(&log, "short").unwrap();
    assert!(!rotate(&log, 10, 2).unwrap(), "not over its size");
    for round in ["first", "second", "third"] {
        fs::write(&log, format!("{round}: more than ten bytes")).unwrap();
        assert!(rotate(&log, 10, 2).unwrap());
        assert!(!log.exists());
    }
    let read = |n: &str| fs::read_to_string(dir.path().join(n)).unwrap();
    assert!(read("x.log.1").starts_with("third") && read("x.log.2").starts_with("second"));
    let mut names: Vec<String> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["x.log.1", "x.log.2"], "the oldest is gone");
    // A writer that had it open keeps writing into the moved file.
    use std::io::Write;
    fs::write(&log, "an open log of more than ten bytes").unwrap();
    let mut open = File::options().append(true).open(&log).unwrap();
    assert!(rotate(&log, 10, 2).unwrap());
    open.write_all(b" and its end").unwrap();
    assert!(read("x.log.1").ends_with("bytes and its end"));
}

fn write(path: &Path, bytes: &[u8], private: bool, overwrite: bool) -> io::Result<()> {
    if path.file_name().is_none() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "no file name"));
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let mut build = tempfile::Builder::new();
    build.prefix(".cpt-").suffix(".tmp");
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    #[cfg(unix)]
    {
        // 666 is the ordinary file mode before umask; 600 keeps a private file private.
        build.permissions(std::fs::Permissions::from_mode(if private { 0o600 } else { 0o666 }));
    }
    #[cfg(not(unix))]
    let _ = private;
    // A replacement keeps the replaced file's Unix mode: atomically putting a new file
    // in its place must not widen a 0600 document to the umask's default. Other metadata
    // (ownership outside the writer, ACLs, xattrs) is not carried by this byte replacement.
    #[cfg(unix)]
    let replaced_mode = (!private && overwrite)
        .then(|| std::fs::symlink_metadata(path).ok().filter(|m| m.file_type().is_file()).map(|m| m.permissions().mode() & 0o777))
        .flatten();
    let mut tmp = build.tempfile_in(parent)?;
    #[cfg(unix)]
    if let Some(mode) = replaced_mode {
        tmp.as_file().set_permissions(std::fs::Permissions::from_mode(mode))?;
    }
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    // tempfile's persist replaces an existing target on Windows too; plain rename does not.
    // persist_noclobber uses a no-replace rename where the OS has one, so existence is
    // not a separate check that another writer can race.
    if overwrite {
        tmp.persist(path).map_err(|e| e.error)?;
    } else {
        tmp.persist_noclobber(path).map_err(|e| e.error)?;
    }
    Ok(())
}

/// An open file whose OS lock this holds, let go when this is dropped. The lock is taken
/// off, not only the file closed: a program this process is starting on another thread has
/// a copy of the open file until it execs, and the OS keeps a lock as long as any copy is
/// open.
#[derive(Debug)]
#[must_use = "the lock is let go when this is dropped"]
pub struct Locked(File);

// Blocking file locks have no portable cancellation. Keep a hard per-process
// bound even when callers time out while a different process holds a lock.
const MAX_LOCK_WAITERS: usize = 16;
struct WaitSlot;
static WAITERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl WaitSlot {
    fn reserve() -> Option<Self> {
        use std::sync::atomic::Ordering::Relaxed;
        WAITERS.try_update(Relaxed, Relaxed, |count| (count < MAX_LOCK_WAITERS).then_some(count + 1)).ok().map(|_| Self)
    }
}

impl Drop for WaitSlot {
    fn drop(&mut self) {
        WAITERS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Locked {
    pub const DEFAULT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

    /// For hot cross-process locks, let the OS wake waiters instead of racing
    /// new arrivals on each retry. Uncontended acquisitions use no helper.
    pub fn wait_queued_for(file: File, timeout: std::time::Duration) -> io::Result<Locked> {
        use std::sync::mpsc::{sync_channel, RecvTimeoutError};
        let start = std::time::Instant::now();
        match file.try_lock() {
            Ok(()) => return Ok(Locked(file)),
            Err(TryLockError::Error(e)) => return Err(e),
            Err(TryLockError::WouldBlock) => {}
        }
        let remaining = || timeout.saturating_sub(start.elapsed());
        let expired = || io::Error::new(io::ErrorKind::TimedOut, format!("lock busy after {timeout:?}"));
        if remaining().is_zero() {
            return Err(expired());
        }
        let Some(slot) = WaitSlot::reserve() else {
            return Self::wait_for(file, remaining());
        };
        let (tx, rx) = sync_channel(0);
        std::thread::Builder::new().name("cpt-lock".into()).spawn(move || {
            let _slot = slot;
            let result = file.lock().map(|()| Locked(file));
            // After timeout the receiver is gone. Dropping the unsent guard
            // unlocks immediately. No application code runs in this thread.
            let _ = tx.send(result);
        })?;
        match rx.recv_timeout(remaining()) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err(expired()),
            Err(RecvTimeoutError::Disconnected) => Err(io::Error::other("file lock waiter stopped")),
        }
    }

    /// Bound contention even if the owner is stalled. Never break another owner's lock.
    pub fn wait(file: File) -> io::Result<Locked> {
        Self::wait_for(file, Self::DEFAULT_TIMEOUT)
    }

    pub fn wait_for(file: File, timeout: std::time::Duration) -> io::Result<Locked> {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let mut delay = Duration::from_micros(100);
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Locked(file)),
                Err(TryLockError::Error(e)) => return Err(e),
                Err(TryLockError::WouldBlock) => {}
            }
            let left = timeout.saturating_sub(start.elapsed());
            if left.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, format!("lock busy after {timeout:?}")));
            }
            std::thread::sleep(delay.min(left));
            // Backing off immediately lets new arrivals repeatedly overtake audit
            // writers. Reserve the slower polling for unusually long holds.
            if start.elapsed() > Duration::from_millis(250) {
                delay = (delay * 2).min(Duration::from_millis(10));
            }
        }
    }

    /// Lock `file` without waiting: `None` when another holds it.
    pub fn take(file: File) -> io::Result<Option<Locked>> {
        match file.try_lock() {
            Ok(()) => Ok(Some(Locked(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }

    /// The file locked.
    pub fn file(&self) -> &File {
        &self.0
    }
}

#[test]
fn queued_timeouts_leave_the_holder_intact_and_late_grants_are_released() {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.lock");
    let open = || File::options().create(true).truncate(false).write(true).open(&path).unwrap();
    let owner = Locked::take(open()).unwrap().unwrap();
    let timeout = Duration::from_millis(10);
    let err = Locked::wait_queued_for(open(), timeout).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    assert!(Locked::take(open()).unwrap().is_none());
    drop(owner);
    let start = Instant::now();
    while WAITERS.load(std::sync::atomic::Ordering::Relaxed) != 0 {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    let _next = Locked::take(open()).unwrap().expect("late grant was unlocked");
    let _slots: Vec<_> = (0..MAX_LOCK_WAITERS).map(|_| WaitSlot::reserve().unwrap()).collect();
    assert!(WaitSlot::reserve().is_none());
    assert_eq!(Locked::wait_queued_for(open(), timeout).unwrap_err().kind(), io::ErrorKind::TimedOut);
}

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
