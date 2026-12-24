//! Terminals: long-running commands in cpt's box, for the sessions whose shell cpt
//! mediates (see `mcp::Server::shell`). A one-shot `shell` command must end within its
//! timeout; a terminal stays (a dev server, a REPL, a watch, a prompt that asks): the
//! session starts it, reads what it printed since, types into it, and stops it.
//!
//! The box is the one `shell` uses (`boxed::prepare`): the compartment and common to read,
//! `work/` to write, the compartment's hosts through the door, nothing else. On macOS and
//! Linux the command gets a pseudo-terminal, so programs that ask "is this a terminal?"
//! prompt and echo as they would for a person; on Windows it gets pipes.
//!
//! Each terminal lives an hour at most and at most [`MAX_OPEN`] are open; all end with the
//! session's MCP server. On macOS and Linux they also end when the server is killed, and at
//! their hour though no call comes, in every box (`boxed::Prepared::spawn`'s watcher); on
//! Windows only when the server ends by itself. Output kept unread is capped ([`KEEP`], oldest dropped and said
//! so). The start, each input and the end are recorded in the audit log by hash only (what
//! is typed can be a secret).
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const MAX_OPEN: usize = 4;
pub const LIFETIME: Duration = Duration::from_secs(3600);
/// The most output kept unread.
pub const KEEP: usize = 1 << 20;
/// The most output one read answers with.
pub const READ_MAX: usize = 100 * 1024;

#[derive(Default)]
struct Out {
    unread: Vec<u8>,
    dropped: usize,
    /// Readers still reading (one on a pseudo-terminal, two on Windows' pipes).
    reading: usize,
    /// Every reader saw the end (the program closed its side).
    closed: bool,
}

/// Output as it comes, and a bell for whoever waits on it.
#[derive(Default)]
struct Pipe {
    out: Mutex<Out>,
    bell: Condvar,
}

impl Pipe {
    fn push(&self, b: &[u8]) {
        let mut o = self.out.lock().unwrap_or_else(|e| e.into_inner());
        o.unread.extend_from_slice(b);
        if o.unread.len() > KEEP {
            let cut = o.unread.len() - KEEP;
            o.unread.drain(..cut);
            o.dropped += cut;
        }
        self.bell.notify_all();
    }

    fn close(&self) {
        let mut o = self.out.lock().unwrap_or_else(|e| e.into_inner());
        o.reading = o.reading.saturating_sub(1);
        o.closed = o.reading == 0;
        self.bell.notify_all();
    }
}

fn reader(mut r: impl Read + Send + 'static, pipe: Arc<Pipe>) {
    pipe.out.lock().unwrap_or_else(|e| e.into_inner()).reading += 1;
    std::thread::spawn(move || {
        let mut buf = [0u8; 16 << 10];
        loop {
            match r.read(&mut buf) {
                // A pseudo-terminal answers EIO once the program has closed its side.
                Ok(0) | Err(_) => break,
                Ok(n) => pipe.push(&buf[..n]),
            }
        }
        pipe.close();
    });
}

struct Term {
    child: Child,
    /// The box (its door and scratch) lives as long as the command.
    prepared: crate::boxed::Prepared,
    /// What is typed, to the thread that writes it (a program that does not read its input
    /// would block a write: never the server's).
    input: mpsc::SyncSender<Vec<u8>>,
    pipe: Arc<Pipe>,
    started: Instant,
    command_sha256: String,
    exit: Option<Option<i32>>,
}

/// The most typed input waiting to be written: then the program is not reading.
const INPUT_QUEUE: usize = 16;

fn writer(mut w: impl Write + Send + 'static) -> mpsc::SyncSender<Vec<u8>> {
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(INPUT_QUEUE);
    std::thread::spawn(move || {
        for b in rx {
            if w.write_all(&b).and_then(|_| w.flush()).is_err() {
                return;
            }
        }
    });
    tx
}

impl Term {
    /// Whether it still runs; its exit once it has ended. The command is not reaped until
    /// it is ended (`Prepared::end`): its pid, and so its process group's id, stays its own
    /// until the group is killed.
    fn poll(&mut self) -> Option<Option<i32>> {
        if self.exit.is_none() {
            self.exit = exited(&mut self.child);
        }
        self.exit
    }
}

#[cfg(unix)]
fn exited(child: &mut Child) -> Option<Option<i32>> {
    use rustix::process::{waitid, Pid, WaitId, WaitIdOptions};
    let s = waitid(WaitId::Pid(Pid::from_child(child)), WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT).ok().flatten()?;
    Some(s.exit_status())
}

#[cfg(not(unix))]
fn exited(child: &mut Child) -> Option<Option<i32>> {
    child.try_wait().ok().flatten().map(|s| s.code())
}

/// Who a terminal belongs to, for the records.
pub struct Owner<'a> {
    pub root: &'a Path,
    pub run: &'a str,
    pub compartment: &'a str,
}

fn note(o: &Owner, event: &str, id: &str, sha: &str, exit: Option<Option<i32>>) -> Result<(), String> {
    crate::audit::append(
        o.root,
        &json!({
            "tool": "terminal", "access": "note", "event": event, "terminal": id,
            "run": o.run, "compartment": o.compartment, "session": o.compartment,
            "note": format!("terminal {id} in cpt's box: {event}"),
            "input_sha256": sha, "exit": exit.flatten(),
        }),
    )
    .map(|_| ())
    .map_err(String::from)
}

/// The terminals of one session.
#[derive(Default)]
pub struct Terminals {
    open: Mutex<BTreeMap<String, Term>>,
    started: Mutex<u32>,
}

impl Drop for Terminals {
    fn drop(&mut self) {
        let open = std::mem::take(&mut *self.open.lock().unwrap_or_else(|e| e.into_inner()));
        for (_, mut t) in open {
            t.prepared.end(&mut t.child);
        }
    }
}

/// Output for the agent: escape sequences (colours, cursor moves) out, `\r\n` as `\n`.
pub fn clean(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.peek() {
                // CSI: parameters, then one final byte in @..~.
                Some('[') => {
                    it.next();
                    while let Some(&n) = it.peek() {
                        it.next();
                        if ('@'..='~').contains(&n) {
                            break;
                        }
                    }
                }
                // OSC: up to BEL or ESC \.
                Some(']') => {
                    it.next();
                    while let Some(n) = it.next() {
                        if n == '\u{7}' || (n == '\u{1b}' && it.peek() == Some(&'\\')) {
                            if n == '\u{1b}' {
                                it.next();
                            }
                            break;
                        }
                    }
                }
                _ => {
                    it.next();
                }
            },
            '\r' if it.peek() == Some(&'\n') => {}
            '\r' => out.push('\n'),
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// What a read answers: the output since, and the state.
pub struct Seen {
    pub text: String,
    pub dropped: usize,
    pub running: bool,
    pub exit: Option<i32>,
}

impl Terminals {
    pub fn count(&self) -> usize {
        self.open.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Start `command` in `prepared`'s box; its id (`t1`, `t2`, ...).
    pub fn start(&self, owner: &Owner, mut prepared: crate::boxed::Prepared, command: &str) -> Result<String, String> {
        self.expire(owner);
        if self.count() >= MAX_OPEN {
            return Err(format!("{MAX_OPEN} terminals are open: stop one (terminal_stop) first"));
        }
        let id = {
            let mut n = self.started.lock().unwrap_or_else(|e| e.into_inner());
            *n += 1;
            format!("t{n}")
        };
        let sha = crate::audit::sha256_hex(command.as_bytes());
        note(owner, "started", &id, &sha, None).map_err(|e| format!("audit log unavailable, so the terminal does not start: {e}"))?;
        let pipe = Arc::new(Pipe::default());
        let (child, input) = attach(&mut prepared, &pipe)?;
        let t = Term { child, prepared, input: writer(input), pipe, started: Instant::now(), command_sha256: sha, exit: None };
        self.open.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), t);
        Ok(id)
    }

    /// End the terminals past their hour.
    fn expire(&self, owner: &Owner) {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let old: Vec<String> = open.iter().filter(|(_, t)| t.started.elapsed() > LIFETIME).map(|(k, _)| k.clone()).collect();
        for id in old {
            if let Some(mut t) = open.remove(&id) {
                t.prepared.end(&mut t.child);
                let _ = note(owner, "expired", &id, &t.command_sha256, Some(t.child.try_wait().ok().flatten().and_then(|s| s.code())));
            }
        }
    }

    fn with<T>(&self, owner: &Owner, id: &str, f: impl FnOnce(&mut Term) -> Result<T, String>) -> Result<T, String> {
        self.expire(owner);
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        let t = open.get_mut(id).ok_or_else(|| format!("no terminal {id} (stopped, or past its hour)"))?;
        f(t)
    }

    /// Type `text` into the terminal.
    pub fn write(&self, owner: &Owner, id: &str, text: &str) -> Result<(), String> {
        let sha = crate::audit::sha256_hex(text.as_bytes());
        note(owner, "input", id, &sha, None).map_err(|e| format!("audit log unavailable, so nothing is typed: {e}"))?;
        self.with(owner, id, |t| {
            if t.poll().is_some() {
                return Err(format!("terminal {id} has ended"));
            }
            t.input.try_send(text.as_bytes().to_vec()).map_err(|e| match e {
                mpsc::TrySendError::Full(_) => format!("terminal {id} is not reading what is typed: wait for it, or stop it"),
                mpsc::TrySendError::Disconnected(_) => format!("terminal {id} no longer takes input"),
            })
        })
    }

    /// The output since the last read: waits up to `wait` for some (or for `until` to
    /// appear, or for the end).
    pub fn read(&self, owner: &Owner, id: &str, wait: Duration, until: Option<&str>) -> Result<Seen, String> {
        let pipe = self.with(owner, id, |t| Ok(t.pipe.clone()))?;
        let deadline = Instant::now() + wait;
        {
            let mut o = pipe.out.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                let seen = match until {
                    // The tail only: a prompt is what came last.
                    Some(u) => clean(&o.unread[o.unread.len().saturating_sub(64 << 10)..]).contains(u),
                    None => !o.unread.is_empty(),
                };
                let now = Instant::now();
                if seen || o.closed || now >= deadline {
                    break;
                }
                o = pipe.bell.wait_timeout(o, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
            }
        }
        // A little more of what is still coming, so a line is not cut in two.
        std::thread::sleep(Duration::from_millis(50));
        let (bytes, dropped, closed) = {
            let mut o = pipe.out.lock().unwrap_or_else(|e| e.into_inner());
            let take = o.unread.len().min(READ_MAX);
            let b: Vec<u8> = o.unread.drain(..take).collect();
            (b, std::mem::take(&mut o.dropped), o.closed && o.unread.is_empty())
        };
        let exit = self.with(owner, id, |t| {
            if closed {
                // The output has ended: give the program a moment to be reaped.
                for _ in 0..20 {
                    if t.poll().is_some() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            Ok(t.poll())
        })?;
        Ok(Seen { text: clean(&bytes), dropped, running: exit.is_none(), exit: exit.flatten() })
    }

    /// Stop the terminal and everything it started; what it printed last.
    pub fn stop(&self, owner: &Owner, id: &str) -> Result<String, String> {
        self.expire(owner);
        let mut t = self.open.lock().unwrap_or_else(|e| e.into_inner()).remove(id).ok_or_else(|| format!("no terminal {id}"))?;
        let exit = t.poll();
        t.prepared.end(&mut t.child);
        let _ = note(owner, "stopped", id, &t.command_sha256, Some(exit.flatten()));
        let rest = std::mem::take(&mut t.pipe.out.lock().unwrap_or_else(|e| e.into_inner()).unread);
        let mut text = clean(&rest[rest.len().saturating_sub(READ_MAX)..]);
        if text.trim().is_empty() {
            text = "(no output)".into();
        }
        Ok(text)
    }

    /// One line per terminal: id, running or its exit, age.
    pub fn list(&self) -> Vec<String> {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        open.iter_mut()
            .map(|(id, t)| {
                let state = match t.poll() {
                    None => "running".to_owned(),
                    Some(Some(c)) => format!("ended, exit {c}"),
                    Some(None) => "ended, killed".to_owned(),
                };
                format!("{id}: {state}, {} s", t.started.elapsed().as_secs())
            })
            .collect()
    }
}

type Attached = (Child, Box<dyn Write + Send>);

/// Start the boxed command on a pseudo-terminal (it becomes its controlling terminal, see
/// `boxed::sessioned`): its input, and one reader.
#[cfg(unix)]
fn attach(prepared: &mut crate::boxed::Prepared, pipe: &Arc<Pipe>) -> Result<Attached, String> {
    use rustix::pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags};
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).map_err(|e| format!("no pseudo-terminal: {e}"))?;
    // Not for the program, nor for anything else started meanwhile (macOS has no flag for it).
    rustix::io::fcntl_setfd(&master, rustix::io::FdFlags::CLOEXEC).map_err(|e| format!("no pseudo-terminal: {e}"))?;
    grantpt(&master).map_err(|e| format!("no pseudo-terminal: {e}"))?;
    unlockpt(&master).map_err(|e| format!("no pseudo-terminal: {e}"))?;
    let name = ptsname(&master, Vec::new()).map_err(|e| format!("no pseudo-terminal: {e}"))?;
    let name = std::path::PathBuf::from(std::ffi::OsStr::new(std::str::from_utf8(name.as_bytes()).map_err(|e| e.to_string())?));
    let side = rustix::fs::open(&name, rustix::fs::OFlags::RDWR | rustix::fs::OFlags::NOCTTY | rustix::fs::OFlags::CLOEXEC, rustix::fs::Mode::empty())
        .map_err(|e| format!("no pseudo-terminal: {e}"))?;
    let _ = rustix::termios::tcsetwinsize(&side, rustix::termios::Winsize { ws_row: 40, ws_col: 120, ws_xpixel: 0, ws_ypixel: 0 });
    let side = std::fs::File::from(side);
    let io = |f: &std::fs::File| f.try_clone().map(Stdio::from).map_err(|e| e.to_string());
    let child = prepared.spawn(io(&side)?, io(&side)?, io(&side)?)?;
    // Only the program holds its side now: when it ends, the reader sees the end.
    drop(side);
    let master = std::fs::File::from(master);
    reader(master.try_clone().map_err(|e| e.to_string())?, pipe.clone());
    Ok((child, Box::new(master)))
}

/// Windows: pipes (stdout and stderr into the one output).
#[cfg(not(unix))]
fn attach(prepared: &mut crate::boxed::Prepared, pipe: &Arc<Pipe>) -> Result<Attached, String> {
    let mut child = prepared.spawn(Stdio::piped(), Stdio::piped(), Stdio::piped())?;
    let input = child.stdin.take().ok_or("no input")?;
    reader(child.stdout.take().ok_or("no output")?, pipe.clone());
    reader(child.stderr.take().ok_or("no output")?, pipe.clone());
    Ok((child, Box::new(input)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_comes_without_escapes() {
        assert_eq!(clean(b"\x1b[1;32mok\x1b[0m\r\n>>> \x1b]0;title\x07x\r"), "ok\n>>> x\n");
        assert_eq!(clean(b"a\x08b\tc"), "ab\tc");
    }

    #[test]
    fn unread_output_is_capped_oldest_first() {
        let p = Pipe::default();
        p.push(&vec![b'a'; KEEP]);
        p.push(b"tail");
        let o = p.out.lock().unwrap();
        assert_eq!((o.unread.len(), o.dropped), (KEEP, 4));
        assert!(o.unread.ends_with(b"tail"));
    }
}
