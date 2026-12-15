//! A JSON-RPC session with a program on its stdio, one JSON message a line: how cpt talks
//! to an MCP server (its agent's servers, a connector through its bridge) and to an agent's
//! own JSON-RPC server (a sign-in's hosted connectors). The messages are
//! [`cpt_adapter::mcp`]'s; this owns the process, the lines and the time. Its line layer,
//! [`Lines`], is also how `cpt ask` talks to its agent, in the agent's own protocol.
//!
//! What it holds to, for every caller:
//! * a line is at most [`LINE_LIMIT`] bytes: a longer one is not cut, the session fails;
//! * at most [`READ_QUEUE`] lines read from the program wait for the caller: a program that
//!   writes more than that while nobody reads (between requests) is held back by its full
//!   pipe, not kept in memory;
//! * every request has a deadline: an answer not there by then fails the session, however
//!   many other lines keep coming before it. Lines are written by a thread of their own,
//!   so a program that does not read what cpt writes holds only that thread, never the
//!   deadline; one that lets [`WRITE_QUEUE`] lines pile up unread fails the session at once;
//! * a request of the program's own is declined (`-32601`): nobody here answers for a person;
//! * a session that failed (too long, too late, the program ended, a write failed, cpt was
//!   interrupted) has its program stopped, with what it started, and takes no more requests;
//! * once cpt is interrupted ([`crate::interrupt`]) a wait ends within [`SLICE`] with
//!   [`Failure::Interrupted`], and stopping the program asks it first (its input closed,
//!   SIGTERM to its group) until the interrupt's time;
//! * once a [`Cancel`] given to the lines is set, a wait ends within [`SLICE`] with
//!   [`Failure::Cancelled`], and every wait after it too;
//! * dropping the session stops the program.

use cpt_adapter::mcp::{self, Incoming};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The most bytes of one line read from the program (a tool's whole answer is one line).
pub const LINE_LIMIT: usize = 64 << 20;

/// The most lines read from the program that wait for the caller to take them. More: the
/// reader waits, and the program with it once its pipe is full.
pub const READ_QUEUE: usize = 16;

/// The most lines written to the program that may wait for it to read them (cpt's own
/// requests and its declines of the program's). More: the program is not reading.
pub const WRITE_QUEUE: usize = 64;

/// The longest [`Lines::next`] waits before it looks again whether cpt was interrupted (or
/// the wait cancelled).
pub const SLICE: Duration = Duration::from_millis(50);

/// A cancel one thread sets for waits on another: every wait of the lines it was given to
/// ([`Lines::cancel_by`]) ends within [`SLICE`] with [`Failure::Cancelled`] once it is set.
/// It stays set: a cancel is never lost, whenever it comes.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// Cancel every wait, now and later.
    pub fn set(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether it was set.
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Why a request got no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The program answered with an error: its message.
    Answered(String),
    /// No answer by the deadline.
    Late,
    /// The program ended (or closed its output) before it answered.
    Ended,
    /// The program wrote a line over [`LINE_LIMIT`].
    TooLong,
    /// The request could not be written.
    Write(String),
    /// cpt was interrupted ([`crate::interrupt`]) while it waited.
    Interrupted,
    /// The wait was cancelled ([`Cancel`]).
    Cancelled,
}

impl Failure {
    /// The failure in words: `who` names the program, `method` the request.
    pub fn text(&self, who: &str, method: &str) -> String {
        match self {
            Failure::Answered(m) => format!("{who}: {method}: {m}"),
            Failure::Late => format!("{who} did not answer {method} in time"),
            Failure::Ended => format!("{who} ended before it answered {method}"),
            Failure::TooLong => format!("{who} wrote a line over {} MiB, so cpt stopped it", LINE_LIMIT >> 20),
            Failure::Write(e) => format!("{who}: {e}"),
            Failure::Interrupted => format!("cpt was interrupted while {who} had not answered {method}"),
            Failure::Cancelled => format!("the wait for {who}'s answer to {method} was cancelled"),
        }
    }

    /// The failure of a line read from cpt's own standard input ([`Reader::stdin`]), in words.
    pub fn input_text(&self) -> String {
        match self {
            Failure::TooLong => format!("a line over {} MiB on standard input", LINE_LIMIT >> 20),
            Failure::Interrupted => "cpt was interrupted while it read its standard input".to_owned(),
            Failure::Cancelled => "reading standard input was cancelled".to_owned(),
            Failure::Ended | Failure::Late => "standard input ended".to_owned(),
            Failure::Answered(e) | Failure::Write(e) => format!("standard input: {e}"),
        }
    }
}

enum Line {
    Text(Vec<u8>),
    TooLong,
}

/// Lines read from one source by a thread of their own, each at most [`LINE_LIMIT`] bytes,
/// at most a queue's worth read ahead of the caller: a source that writes more than that
/// while nobody reads is held back (its pipe fills), not kept in memory.
pub struct Reader {
    lines: Receiver<Line>,
    /// Ends every wait once set, as an interrupt does.
    cancel: Option<Cancel>,
}

impl Reader {
    /// Read `from` on a thread of its own, at most `queue` lines ahead of the caller.
    pub(crate) fn new(from: impl Read + Send + 'static, queue: usize) -> Reader {
        let (tx, lines) = mpsc::sync_channel(queue);
        std::thread::spawn(move || read_lines(from, &tx));
        Reader { lines, cancel: None }
    }

    /// Read `from` (a program's output) on a thread of its own, at most [`READ_QUEUE`] lines
    /// ahead of the caller.
    pub fn of(from: impl Read + Send + 'static) -> Reader {
        Reader::new(from, READ_QUEUE)
    }

    /// cpt's own standard input, for a command a program drives a line at a time (`cpt mcp`,
    /// `cpt talk --stdin`, `cpt agent`): each line at most [`LINE_LIMIT`] bytes, a longer one
    /// refused, not cut. One line at most is read ahead (a queue of one), so what waits in
    /// memory stays within two lines. Make one per process: its thread reads stdin to its end.
    pub fn stdin() -> Reader {
        Reader::new(std::io::stdin(), 1)
    }

    /// The next line, however long it takes: [`Failure::Ended`] at the end of the source,
    /// [`Failure::TooLong`], or [`Failure::Interrupted`] within [`SLICE`] of cpt's interrupt.
    /// (No deadline is made up for it: an `Instant` far ahead may overflow.)
    pub fn wait(&mut self) -> Result<Vec<u8>, Failure> {
        loop {
            if let Some(got) = self.take(SLICE) {
                return got;
            }
        }
    }

    /// Why no wait may go on: cpt was interrupted, or the wait cancelled.
    fn stopped(&self) -> Option<Failure> {
        if crate::interrupt::by().is_some() {
            Some(Failure::Interrupted)
        } else if self.cancel.as_ref().is_some_and(Cancel::is_set) {
            Some(Failure::Cancelled)
        } else {
            None
        }
    }

    /// A line, an end, an interrupt or a cancel within `slice`; `None` if none came.
    fn take(&mut self, slice: Duration) -> Option<Result<Vec<u8>, Failure>> {
        if let Some(why) = self.stopped() {
            return Some(Err(why));
        }
        match self.lines.recv_timeout(slice) {
            Ok(Line::Text(l)) => Some(Ok(l)),
            Ok(Line::TooLong) => Some(Err(Failure::TooLong)),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Err(Failure::Ended)),
        }
    }

    /// The next line (without its newline), waiting until `until` at most:
    /// [`Failure::Late`] then, [`Failure::Ended`] once the source is closed,
    /// [`Failure::TooLong`] for a line over [`LINE_LIMIT`] (and no more lines after it),
    /// [`Failure::Interrupted`] within [`SLICE`] of cpt's interrupt ([`crate::interrupt`]),
    /// [`Failure::Cancelled`] within [`SLICE`] of its cancel.
    /// Past `until` it is late even with lines waiting: a source that never stops writing
    /// cannot hold the caller past its deadline.
    pub fn next(&mut self, until: Instant) -> Result<Vec<u8>, Failure> {
        loop {
            if let Some(why) = self.stopped() {
                return Err(why);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Failure::Late);
            }
            if let Some(got) = self.take(left.min(SLICE)) {
                return got;
            }
        }
    }
}

/// One program on its stdio, a line at a time: what [`Session`] speaks JSON-RPC over.
///
/// It holds the process, a thread that reads the program's lines (each at most
/// [`LINE_LIMIT`] bytes) and a thread that writes cpt's (at most [`WRITE_QUEUE`] waiting).
/// Neither [`Lines::send_line`] nor [`Lines::next`] waits on the program past the caller's
/// deadline. Dropping it stops the program.
pub struct Lines {
    child: Child,
    /// To the thread that writes the program's stdin; `None` once the input is closed.
    writes: Option<SyncSender<Vec<u8>>>,
    lines: Reader,
    /// The program was reaped (and its group stopped then): its id may name another
    /// process now, so nothing is signalled by it any more.
    stopped: bool,
    /// Its exit status, when it ended by itself.
    status: Option<ExitStatus>,
}

impl Lines {
    /// Start `cmd` with its stdin and stdout piped here (its stderr and the rest as the
    /// caller set them).
    ///
    /// It is not put in a process group of its own: that is the caller's choice
    /// ([`crate::platform::isolate`] before this), and it stays one. `cpt ask`'s agent and a
    /// sign-in's hosted server are isolated by their callers, so that stopping them stops what
    /// they started. `cpt agent`'s MCP servers and `cpt act`'s bridge are not: they must stay
    /// in the group of the `cpt` that started them, which is what `cpt ask` (or a loop's
    /// timeout) ends as a whole; isolated, they would leave that group and outlive a kill of
    /// their `cpt`. The cost: what such a program starts itself (`npx`, then node) outlives
    /// [`Lines::stop`] until that group ends.
    pub fn start(mut cmd: Command) -> std::io::Result<Lines> {
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = crate::platform::end(&mut child, Instant::now());
            return Err(std::io::Error::other("the program's stdio is not piped"));
        };
        let lines = Reader::new(stdout, READ_QUEUE);
        let (writes, queue) = mpsc::sync_channel(WRITE_QUEUE);
        std::thread::spawn(move || write_lines(stdin, queue));
        Ok(Lines { child, writes: Some(writes), lines, stopped: false, status: None })
    }

    /// The program's process id.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// End every wait on the program's lines within [`SLICE`] once `cancel` is set
    /// ([`Failure::Cancelled`]). What is written and the stop are as before.
    pub fn cancel_by(&mut self, cancel: Cancel) {
        self.lines.cancel = Some(cancel);
    }

    /// Hand `v`, as one line, to the writer: never waits for the program to read it. A
    /// full queue (the program is not reading) or a closed input is a [`Failure::Write`];
    /// the program is left as it is.
    pub fn send_line(&mut self, v: &Value) -> Result<(), Failure> {
        let writes = self.writes.as_ref().ok_or(Failure::Ended)?;
        let mut line = v.to_string().into_bytes();
        line.push(b'\n');
        match writes.try_send(line) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err(Failure::Write(format!("it left {WRITE_QUEUE} lines unread, so cpt stopped it"))),
            Err(TrySendError::Disconnected(_)) => Err(Failure::Write("its input is closed".into())),
        }
    }

    /// The program's next line: see [`Reader::next`].
    pub fn next(&mut self, until: Instant) -> Result<Vec<u8>, Failure> {
        self.lines.next(until)
    }

    /// Whether the program has ended (or was stopped). One found ended is reaped here, and
    /// what it started is stopped at once, while its id still names its group: not later,
    /// when the id may name another process's.
    pub fn ended(&mut self) -> bool {
        if !self.stopped {
            if let Some(s) = self.child.try_wait().ok().flatten() {
                self.reaped(s);
            }
        }
        self.stopped
    }

    /// The program ended by itself with `s` and was just reaped: what it started ends with
    /// it (its group outlives it, and its id names the group while any of the group is
    /// left), and its id is not used again.
    fn reaped(&mut self, s: ExitStatus) {
        crate::platform::stop(self.child.id(), crate::platform::Stop::Tree);
        self.stopped = true;
        self.status = Some(s);
    }

    /// End the program as one asks it to: close its input (once what waits is written), give
    /// it `grace` to end by itself, then stop it, with what it started, and reap it. Its exit
    /// status when it ended by itself; `None` when cpt stopped it.
    pub fn finish(mut self, grace: Duration) -> Option<ExitStatus> {
        self.close_input();
        self.finish_by(Instant::now() + grace)
    }

    /// Close the program's input, once what waits is written: a program that ends at the end
    /// of its input begins to end now. Nothing more is written.
    pub fn close_input(&mut self) {
        self.writes = None;
    }

    /// Give the program until `until` to end by itself (its input closed or not), then stop
    /// it, with what it started, and reap it. Its exit status when it ended by itself; `None`
    /// when cpt stopped it.
    pub fn finish_by(self, until: Instant) -> Option<ExitStatus> {
        finish_all(vec![self], until).pop().flatten()
    }

    /// Stop the program, with what it started, and reap it; no more is written. Once only.
    /// Once cpt was interrupted, its input is closed and its group asked to end first, and
    /// it is killed at the interrupt's time ([`crate::interrupt::by`]); otherwise at once.
    pub fn stop(&mut self) {
        // The writer ends once its queue is gone, or (blocked on a full pipe) once the
        // program is stopped below and the pipe breaks.
        self.writes = None;
        if !std::mem::replace(&mut self.stopped, true) {
            let _ = crate::platform::end(&mut self.child, crate::interrupt::by().unwrap_or_else(Instant::now));
        }
    }
}

/// [`Lines::finish_by`] for several programs at once, with shared times: each has until
/// `until` to end by itself, then those left are stopped together through
/// [`crate::platform::end_all`] (asked first, all at once, and killed at the interrupt's time
/// once cpt was interrupted; at once otherwise). Their exit statuses, in their order: `None`
/// for one cpt stopped.
pub fn finish_all(mut all: Vec<Lines>, until: Instant) -> Vec<Option<ExitStatus>> {
    for l in &mut all {
        if !l.stopped {
            // Once interrupted, this only looks: the interrupt's time is for the stop below.
            if let Some(s) = crate::platform::wait_until(&mut l.child, until) {
                l.reaped(s);
            }
        }
    }
    let mut left: Vec<&mut Child> = all
        .iter_mut()
        .filter(|l| !l.stopped)
        .map(|l| {
            l.writes = None;
            l.stopped = true;
            &mut l.child
        })
        .collect();
    let _ = crate::platform::end_all(&mut left, crate::interrupt::by().unwrap_or_else(Instant::now));
    all.iter().map(|l| l.status).collect()
}

impl Drop for Lines {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One program and its session. See the module's notes.
pub struct Session {
    lines: Lines,
    next: u64,
}

impl Session {
    /// Start `cmd` with its stdin and stdout piped to the session (its stderr and the rest
    /// as the caller set them).
    pub fn start(cmd: Command) -> std::io::Result<Session> {
        Ok(Session { lines: Lines::start(cmd)?, next: 0 })
    }

    /// The program's process id.
    pub fn id(&self) -> u32 {
        self.lines.id()
    }

    /// Hand `v` to the writer: never waits for the program to read it.
    fn send(&mut self, v: &Value) -> Result<(), Failure> {
        self.lines.send_line(v).map_err(|why| self.fail(why))
    }

    /// The session is over: the program is stopped and no more is written.
    fn fail(&mut self, why: Failure) -> Failure {
        self.lines.stop();
        why
    }

    /// Send a notification.
    pub fn notify(&mut self, method: &str) -> Result<(), Failure> {
        self.send(&mcp::notification(method))
    }

    /// Send a request and wait until `until` for its answer: the whole response message, an
    /// error from the program among them.
    pub fn request(&mut self, method: &str, params: Value, until: Instant) -> Result<Value, Failure> {
        self.next += 1;
        let id = Value::from(self.next);
        self.send(&mcp::request(self.next, method, params))?;
        loop {
            let line = self.lines.next(until).map_err(|why| self.fail(why))?;
            match mcp::read(&line) {
                Some(Incoming::Response { id: got, message }) if got == id => return Ok(message),
                Some(Incoming::Request { id, .. }) => self.send(&mcp::no_such_method(&id))?,
                _ => {}
            }
        }
    }

    /// Send a request and wait until `until` for its result.
    pub fn call(&mut self, method: &str, params: Value, until: Instant) -> Result<Value, Failure> {
        mcp::result(&self.request(method, params, until)?).map_err(Failure::Answered)
    }

    /// MCP's handshake as `client`: `initialize`, then, unless the server answered it with
    /// an error, `notifications/initialized`. The server's whole answer to `initialize`.
    pub fn initialize(&mut self, client: &str, until: Instant) -> Result<Value, Failure> {
        let init = self.request("initialize", mcp::initialize(client, env!("CARGO_PKG_VERSION")), until)?;
        if init.get("error").is_none() {
            self.notify(mcp::INITIALIZED)?;
        }
        Ok(init)
    }
}

/// Write each line handed over to the program's stdin, until the session drops its end or a
/// write fails (the program closed its input or ended). Only this thread waits on the pipe.
fn write_lines(mut stdin: ChildStdin, queue: Receiver<Vec<u8>>) {
    for line in queue {
        if stdin.write_all(&line).and_then(|()| stdin.flush()).is_err() {
            return;
        }
    }
}

/// The source's lines, each at most [`LINE_LIMIT`] bytes; a longer one ends the reading.
/// Each waits for room in the queue: the source is held back while the caller does not read.
fn read_lines(out: impl Read, tx: &SyncSender<Line>) {
    let mut r = BufReader::new(out);
    loop {
        let mut buf = Vec::new();
        match r.by_ref().take(LINE_LIMIT as u64 + 1).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let line = if buf.last() == Some(&b'\n') {
            buf.pop();
            Line::Text(buf)
        } else if buf.len() > LINE_LIMIT {
            Line::TooLong
        } else {
            Line::Text(buf)
        };
        let over = matches!(line, Line::TooLong);
        if tx.send(line).is_err() || over {
            return;
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    fn sh(script: &str) -> Session {
        let mut c = Command::new("sh");
        c.args(["-c", script]).stderr(Stdio::null());
        Session::start(c).unwrap()
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }

    #[test]
    fn the_answer_is_found_past_noise_and_the_programs_own_requests_are_declined() {
        let dir = std::env::temp_dir().join(format!("cpt-stdio-rpc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let got = dir.join("got");
        // The server reads the initialize, asks one of its own (id 1, as ours), says
        // something that is not JSON, answers; then reads the decline of its request, the
        // notification and the call, and answers that with an error.
        let mut s = sh(&format!(
            r#"read a; echo '{{"jsonrpc":"2.0","id":1,"method":"roots/list"}}'; echo 'booting'; echo '{{"jsonrpc":"2.0","method":"notifications/message"}}';
               echo '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"x"}}}}';
               read b; read c; read d; printf '%s\n%s\n%s\n%s\n' "$a" "$b" "$c" "$d" > '{}';
               echo '{{"jsonrpc":"2.0","id":2,"error":{{"code":-1,"message":"nope"}}}}'; sleep 5"#,
            got.display()
        ));
        assert_eq!(mcp::result(&s.initialize("cpt-test", soon()).unwrap()), Ok(json!({ "protocolVersion": "x" })));
        let whole = s.request("tools/call", mcp::tools_call("t", &json!({})), soon()).unwrap();
        assert_eq!(mcp::result(&whole), Err("nope".into()));
        let lines: Vec<Value> = std::fs::read_to_string(&got).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines[0]["method"], "initialize");
        assert_eq!(lines[0]["params"]["protocolVersion"], mcp::MCP_PROTOCOL_VERSION);
        assert_eq!(lines[0]["params"]["clientInfo"]["name"], "cpt-test");
        // The decline goes out as the request is read, before the answer it came ahead of.
        assert_eq!(lines[1], mcp::no_such_method(&json!(1)));
        assert_eq!(lines[2], mcp::notification(mcp::INITIALIZED));
        assert_eq!(lines[3]["method"], "tools/call");
        assert_eq!(lines[3]["id"], 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_refused_handshake_is_not_followed_by_initialized() {
        // The server answers initialize with an error, then echoes the next line it reads.
        let mut s = sh(r#"read a; echo '{"jsonrpc":"2.0","id":1,"error":{"code":-1,"message":"no"}}'; read b; echo "{\"id\":2,\"result\":$b}"; sleep 5"#);
        assert_eq!(mcp::result(&s.initialize("cpt-test", soon()).unwrap()), Err("no".into()));
        // The next line it read is the request, not the notification.
        assert_eq!(s.call("tools/list", json!({}), soon()).unwrap()["method"], "tools/list");
    }

    #[test]
    fn a_late_answer_stops_the_program_and_the_session() {
        let mut s = sh("read a; sleep 30");
        let t = Instant::now();
        assert_eq!(s.call("initialize", json!({}), Instant::now() + Duration::from_millis(300)), Err(Failure::Late));
        assert!(t.elapsed() < Duration::from_secs(5));
        assert!(s.lines.child.try_wait().unwrap().is_some(), "the program was stopped");
        assert_eq!(s.call("tools/list", json!({}), soon()), Err(Failure::Ended), "no more requests");
    }

    #[test]
    fn a_program_that_ends_without_answering_is_known_at_once() {
        let mut s = sh("read a; exit 0");
        let t = Instant::now();
        assert_eq!(s.call("initialize", json!({}), Instant::now() + Duration::from_secs(30)), Err(Failure::Ended));
        assert!(t.elapsed() < Duration::from_secs(10));
        assert_eq!(Failure::Ended.text("MCP server 'x'", "tools/list"), "MCP server 'x' ended before it answered tools/list");
    }

    #[test]
    fn a_program_that_does_not_read_cannot_hold_a_request_past_its_deadline() {
        // A request far over a pipe's buffer, to a program that never reads.
        let mut s = sh("sleep 30");
        let t = Instant::now();
        let big = json!({ "text": "x".repeat(4 << 20) });
        assert_eq!(s.call("tools/call", big, Instant::now() + Duration::from_millis(500)), Err(Failure::Late));
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        assert!(s.lines.child.try_wait().unwrap().is_some(), "the program was stopped");
        // One that asks requests of its own without reading the declines: stopped at once
        // when they pile up, not at the deadline.
        let mut s =
            sh(r#"while :; do echo '{"jsonrpc":"2.0","id":"r","method":"roots/list","params":{"pad":"0123456789012345678901234567890123456789"}}'; done"#);
        let t = Instant::now();
        let e = s.call("initialize", json!({}), Instant::now() + Duration::from_secs(60)).unwrap_err();
        assert!(matches!(&e, Failure::Write(w) if w.contains("unread")), "{e:?}");
        assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
        assert!(e.text("MCP server 'x'", "initialize").contains("cpt stopped it"));
    }

    #[test]
    fn a_program_that_never_stops_writing_cannot_hold_a_request_past_its_deadline() {
        // Notifications without end, faster than they are read, and no answer: there is
        // always a line waiting.
        let mut s = sh(r#"read a; exec yes '{"jsonrpc":"2.0","method":"notifications/progress"}'"#);
        let t = Instant::now();
        assert_eq!(s.call("initialize", json!({}), Instant::now() + Duration::from_millis(500)), Err(Failure::Late));
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        assert!(s.lines.child.try_wait().unwrap().is_some(), "the program was stopped");
    }

    #[test]
    fn what_the_program_writes_while_nobody_reads_waits_in_its_pipe_not_in_memory() {
        let dir = std::env::temp_dir().join(format!("cpt-stdio-rpc-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let done = dir.join("done");
        // Far more than the queue, the reader's buffer and a pipe hold together.
        let n = 20_000;
        let mut c = Command::new("sh");
        c.args([
            "-c",
            &format!(r#"i=0; while [ $i -lt {n} ]; do echo '{{"jsonrpc":"2.0","method":"n"}}'; i=$((i+1)); done; : > '{}'; sleep 30"#, done.display()),
        ])
        .stderr(Stdio::null());
        let mut lines = Lines::start(c).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!done.exists(), "the program was held back while nobody read");
        // The queue is full, and the caller's time is up: it is late, lines or not.
        assert_eq!(lines.next(Instant::now()), Err(Failure::Late));
        let mut read = 0;
        // Read, it goes on to its end.
        let until = soon();
        while read < n {
            lines.next(until).unwrap();
            read += 1;
        }
        while !done.exists() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(done.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn finish_closes_the_input_then_stops_the_program_and_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        // One that ends once its input is closed: its own status.
        let mut c = Command::new("sh");
        c.args(["-c", "cat > /dev/null; exit 3"]).stderr(Stdio::null());
        assert_eq!(Lines::start(c).unwrap().finish(Duration::from_secs(10)).and_then(|s| s.code()), Some(3));
        // One that does not: its input is closed, then at the grace it is stopped, with what
        // it started (it heads its group).
        let (closed, left) = (dir.path().join("closed"), dir.path().join("left"));
        let mut c = Command::new("sh");
        c.args(["-c", &format!("(sleep 1; : > '{}') & cat > /dev/null; : > '{}'; sleep 30", left.display(), closed.display())]).stderr(Stdio::null());
        crate::platform::isolate(&mut c);
        let t = Instant::now();
        assert_eq!(Lines::start(c).unwrap().finish(Duration::from_millis(500)), None);
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        assert!(closed.exists(), "its input was closed first");
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!left.exists(), "what it started was stopped with it");
    }

    #[test]
    fn a_program_found_ended_has_what_it_started_stopped_then_and_keeps_its_status() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left");
        let mut c = Command::new("sh");
        c.args(["-c", &format!("(sleep 1; : > '{}') & exit 4", left.display())]).stderr(Stdio::null());
        crate::platform::isolate(&mut c);
        let mut lines = Lines::start(c).unwrap();
        let until = soon();
        while !lines.ended() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(lines.ended());
        // Its group was stopped when it was reaped, not later by an id that may be another's.
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!left.exists(), "what it started was stopped when it was found ended");
        assert_eq!(lines.finish(Duration::ZERO).and_then(|s| s.code()), Some(4), "its own status");
    }

    #[test]
    fn a_reader_with_no_deadline_takes_lines_to_the_end_and_refuses_one_over_the_limit() {
        let input = format!("one\r\ntwo\n{}\nthree\n", "x".repeat(LINE_LIMIT + 1));
        let mut r = Reader::new(std::io::Cursor::new(input.into_bytes()), 1);
        assert_eq!(r.wait(), Ok(b"one\r".to_vec()));
        assert_eq!(r.wait(), Ok(b"two".to_vec()));
        assert_eq!(r.wait(), Err(Failure::TooLong), "refused, not cut");
        assert_eq!(r.wait(), Err(Failure::Ended), "nothing is read past it");
        assert_eq!(Failure::TooLong.input_text(), "a line over 64 MiB on standard input");
        let mut r = Reader::new(std::io::Cursor::new(b"last".to_vec()), 1);
        assert_eq!(r.wait(), Ok(b"last".to_vec()), "a last line without its newline");
        assert_eq!(r.wait(), Err(Failure::Ended));
    }

    #[test]
    fn a_program_is_started_in_its_callers_group_unless_the_caller_isolates_it() {
        use rustix::process::{getpgid, Pid};
        let group = |pid: u32| getpgid(Pid::from_raw(pid as i32)).unwrap();
        let mine = getpgid(None).unwrap();
        let mut c = Command::new("sleep");
        c.arg("30");
        let lines = Lines::start(c).unwrap();
        assert_eq!(group(lines.id()), mine, "not grouped by Lines::start");
        let mut c = Command::new("sleep");
        c.arg("30");
        crate::platform::isolate(&mut c);
        let lines = Lines::start(c).unwrap();
        assert_eq!(group(lines.id()), Pid::from_raw(lines.id() as i32).unwrap(), "the caller's choice holds");
    }

    #[test]
    fn a_line_over_the_limit_is_refused_not_cut() {
        let mut s = sh(&format!("read a; head -c {} /dev/zero; echo; sleep 30", LINE_LIMIT + 1));
        assert_eq!(s.call("initialize", json!({}), soon()), Err(Failure::TooLong));
        assert!(s.lines.child.try_wait().unwrap().is_some(), "the program was stopped");
        assert!(Failure::TooLong.text("p", "m").contains("64 MiB"));
    }

    #[test]
    fn a_cancel_ends_a_wait_within_a_slice_and_every_wait_after_it() {
        let mut lines = Lines::start({
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        })
        .unwrap();
        let cancel = Cancel::default();
        lines.cancel_by(cancel.clone());
        let set = cancel.clone();
        let t = Instant::now();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            set.set();
        });
        assert_eq!(lines.next(Instant::now() + Duration::from_secs(30)), Err(Failure::Cancelled));
        let took = t.elapsed();
        assert!(took >= Duration::from_millis(300) && took < Duration::from_secs(3), "not at the deadline: {took:?}");
        // Set before the wait: seen at once, and it stays set.
        let t = Instant::now();
        assert_eq!(lines.next(Instant::now() + Duration::from_secs(30)), Err(Failure::Cancelled));
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
        // Lines given no cancel are not cancelled by another's.
        let mut other = Lines::start({
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        })
        .unwrap();
        assert_eq!(other.next(Instant::now() + Duration::from_millis(200)), Err(Failure::Late));
        let said = Failure::Cancelled.text("the agent", "turn");
        assert!(said.contains("cancelled") && !said.contains("in time"), "{said}");
    }

    #[test]
    fn an_interrupt_is_said_as_such_not_as_a_late_answer() {
        // The interrupt itself is tested on the real binary (tests/interrupt.rs): a unit test
        // never sets the process's interrupt.
        assert_ne!(Failure::Interrupted, Failure::Late);
        let said = Failure::Interrupted.text("MCP server 'x'", "tools/call");
        assert!(said.contains("interrupted") && !said.contains("in time"), "{said}");
    }
}
