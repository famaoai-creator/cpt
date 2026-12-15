//! `cpt ask`: give tasks to an agent in a compartment, from a program, and get back its
//! answers and what cpt recorded it doing.
//!
//! The agent is started by `cpt run`, so it runs with every rule of the compartment; this
//! module only talks to it, turn by turn, over the agent's own machine protocol:
//! * Claude Code: `-p --input-format stream-json --output-format stream-json`, one user
//!   message per turn, a `result` message closes the turn;
//! * Codex: `app-server` (JSON-RPC): `thread/start` or `thread/resume`, then `turn/start`
//!   per task, `turn/completed` closes the turn;
//! * agents that speak the Agent Client Protocol (Devin's `acp`): `session/new` or
//!   `session/load`, then `session/prompt` per task, whose response closes the turn. The
//!   client offers no file system and no terminal, so the agent uses its own tools, which
//!   its hooks see.
//!
//! A conversation continues across calls with `--resume <id>` (Claude Code's session id,
//! Codex's thread id); each call is a new `cpt run` launch.
//!
//! Requests the agent makes of its client are refused: Codex's approvals (the session runs
//! with `approvalPolicy = never`, so a command the sandbox stops simply fails), ACP
//! permission requests, and MCP elicitations. cpt never answers a question meant for a person. The client sends no
//! sandbox settings either: the compartment's own stand.
//!
//! The report's `facts` come from the audit log of the launch, not from the agent.
//!
//! The agent's lines go through [`crate::stdio_rpc::Lines`]: each line at most 64 MiB, each
//! turn within its deadline whether or not the agent reads. Ending the agent closes its
//! input, waits a grace period, then stops it with everything it started (it heads its own
//! process group, so a terminal's Ctrl-C reaches it only through cpt ask). Interrupted
//! (`cpt ask` listens, see [`crate::interrupt`]), the turn ends at once, the agent's input is
//! closed and its group asked to end (SIGTERM), it is killed at the interrupt's time, and the
//! launch's end is recorded as `cpt ask interrupted`. A session given a cancel
//! ([`Request::cancel`], how `cpt mcp` ends a talk peer) is cut the same way once it is set:
//! the wait in progress ends within [`crate::stdio_rpc::SLICE`], no turn starts after it, and
//! the session closes as usual. However a turn was cut (a cancel, an interrupt, its time),
//! the agent is first asked to cancel it in its own protocol where it has one
//! ([`cpt_adapter::ask_event::rpc::Kind::cancel`]), ahead of the close of its input.

use crate::adapter::AskProtocol;
use crate::stdio_rpc::{Cancel, Failure, Lines};
use cpt_adapter::mcp::{self, Incoming};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
pub struct Turn {
    pub task: String,
    pub answer: String,
    pub seconds: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Facts {
    /// Files the launch wrote, with the compartments whose information they carry.
    pub written: Vec<Value>,
    /// Accesses cpt refused.
    pub denied: Vec<Value>,
    /// Other compartments' files the launch read (under agreements).
    pub read_from_others: Vec<Value>,
    /// Everything of other compartments the launch took in: its answers may carry it, as
    /// what it writes does. Whoever passes the answers on decides what to do with that.
    pub derived_from: crate::origin::Origin,
}

#[derive(Debug, Clone, Serialize)]
pub struct Asked {
    pub llm: String,
    /// The id to continue the conversation with (`--resume`).
    pub conversation: Option<String>,
    /// The `cpt run` launch.
    pub run: Option<String>,
    pub turns: Vec<Turn>,
    pub facts: Facts,
}

pub use cpt_adapter::ask_event::AskEvent;
use cpt_adapter::ask_event::{self as wire, rpc::Kind as RpcKind};

/// What [`ask`] needs.
pub struct Request<'a> {
    pub cpt_exe: &'a Path,
    pub cwd: &'a Path,
    /// The LLM name; `None` for the label's first.
    pub llm: Option<&'a str>,
    /// The model and effort (`None`: the contract's default).
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    /// The role of the label to run as.
    pub role: Option<&'a str>,
    /// The caller's own id for the launch (a Kyberion task), kept in its record.
    pub ext_ref: Option<&'a str>,
    /// What the tasks carry of other compartments' information: `<owner>:<agreement>`.
    pub carries: &'a [String],
    /// The agent's adapter: how to start it for `cpt ask`, and how to talk to it.
    pub adapter: &'a dyn crate::adapter::Adapter,
    pub resume: Option<&'a str>,
    pub tasks: &'a [String],
    /// Longest wait for one turn.
    pub turn_timeout: Duration,
    /// cpt's state folder, for the last look at what shell commands wrote.
    pub state_dir: Option<&'a Path>,
    /// The launch that starts this one to talk with (a session's cpt MCP server, see
    /// [`crate::mail`]); such a launch may not start others in turn.
    pub peer_of: Option<&'a str>,
    /// The directing session that starts this one as a member of its team (see
    /// [`crate::orchestrate`]).
    pub delegated_by: Option<&'a str>,
    /// Set by another thread to cut the session: the open, the wait for its launch or the
    /// turn in progress ends within [`crate::stdio_rpc::SLICE`], and no turn starts after it.
    /// The session is then closed as usual ([`Session::close`]).
    pub cancel: Option<Cancel>,
}

/// A turn cut by the session's cancel ([`Request::cancel`]), in words.
const CANCELLED: &str = "the turn was cancelled";

/// What went wrong with the agent's lines, in words.
fn agent_failed(f: Failure) -> String {
    match f {
        Failure::Late => "the agent did not answer in time".to_owned(),
        Failure::Ended => "the agent stopped".to_owned(),
        Failure::TooLong => format!("the agent wrote a line over {} MiB", crate::stdio_rpc::LINE_LIMIT >> 20),
        Failure::Write(e) => format!("cannot write to the agent: {e}"),
        Failure::Interrupted => "cpt ask was interrupted".to_owned(),
        Failure::Cancelled => CANCELLED.to_owned(),
        Failure::Answered(e) => e,
    }
}

/// The error of a session that did not open, with what `cpt run` said on its way out
/// when it ended by itself (a refusal before the agent started: a missing secret, a role).
fn failed_to_open(lines: Lines, said: &std::sync::Arc<std::sync::Mutex<Vec<String>>>, e: String) -> String {
    let gone = lines.finish(Duration::from_secs(2)).is_some();
    let text = || said.lock().map(|s| s.join("; ")).unwrap_or_default();
    let drained = Instant::now() + Duration::from_millis(500);
    while gone && text().is_empty() && Instant::now() < drained {
        std::thread::sleep(Duration::from_millis(20));
    }
    let why = text();
    if gone && !why.is_empty() {
        format!("{e}: {why}")
    } else {
        e
    }
}

/// The most of one line of `cpt run`'s standard error that is looked at: cpt's own lines
/// are short; a longer line (the agent's) is passed over, and the pipe still drained.
const SAID_LINE: u64 = 64 << 10;

/// Collect what `cpt run` says on its standard error about refusing to start (its own
/// lines, not its notes; the agent's are dropped), draining the pipe all along: a line too
/// long or not text is passed over, never a reason to stop draining (the agent would then
/// wait on a full pipe until its turn's deadline).
fn cpt_said(err: impl Read + Send + 'static) -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
    let said = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let keep = said.clone();
    std::thread::spawn(move || {
        let mut r = BufReader::new(err);
        loop {
            let l = match cpt_client::files::read_line_at_most(&mut r, SAID_LINE) {
                Ok(Some(l)) => l,
                Ok(None) => break,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::FileTooLarge) => continue,
                Err(_) => break,
            };
            if let Some(m) = l.strip_prefix("cpt: ") {
                if !m.starts_with(' ') && !m.starts_with("starting ") {
                    if let Ok(mut k) = keep.lock() {
                        k.push(m.to_owned());
                        let n = k.len();
                        k.drain(..n.saturating_sub(3));
                    }
                }
            }
        }
    });
    said
}

/// Start the agent through `cpt run`: its lines, and its standard error.
fn start(r: &Request, agent_args: &[&str], gate: Option<&str>) -> Result<(Lines, std::io::PipeReader), String> {
    let mut cmd = Command::new(r.cpt_exe);
    cmd.arg("run").arg("--client-cpt-ask");
    if let Some(gate) = gate {
        cmd.arg("--require-gate-sha256").arg(gate);
    }
    if let [task] = r.tasks {
        if r.resume.is_none() && r.carries.is_empty() && r.peer_of.is_none() && r.delegated_by.is_none() {
            cmd.arg("--ask-task-sha256").arg(crate::audit::sha256_hex(task.as_bytes()));
        }
    }
    if let Some(p) = r.peer_of {
        // Started by a session's cpt server, not inside the session: not as the session.
        cmd.env_remove("CPT_SESSION").env_remove("CPT_RUN").env_remove(crate::life::KEY_ENV).arg("--talk-peer-of").arg(p);
    }
    if let Some(d) = r.delegated_by {
        // Started by a directing session's cpt server: as a member of its team.
        cmd.env_remove("CPT_SESSION").env_remove("CPT_RUN").env_remove(crate::life::KEY_ENV).env_remove("CPT_ROLE").arg("--delegated-by").arg(d);
    }
    if let Some(l) = r.llm {
        cmd.arg("--llm").arg(l);
    }
    if let Some(m) = r.model {
        cmd.arg("--model").arg(m);
    }
    if let Some(e) = r.effort {
        cmd.arg("--effort").arg(e);
    }
    if let Some(role) = r.role {
        cmd.arg("--role").arg(role);
    }
    if let Some(x) = r.ext_ref {
        cmd.arg("--ref").arg(x);
    }
    for c in r.carries {
        cmd.arg("--carries").arg(c);
    }
    cmd.arg("--").args(agent_args).current_dir(r.cwd);
    // The child (`cpt run`, then the agent it becomes) heads its own group, so that ending
    // it ends what the agent started too. On unix a talk peer stays in its starter's group
    // until `cpt run` has recorded its start, and only then moves into a group of its own:
    // a close of the starter either finds it still in the group it stops, or finds its
    // record once it has left. Windows stops a tree by parentage, so this ordering is not
    // needed there. A terminal's Ctrl-C now reaches cpt ask alone; the agent learns of it
    // from its input closing.
    if r.peer_of.is_none() || cfg!(not(unix)) {
        crate::platform::isolate(&mut cmd);
    }
    let (err, to_err) = std::io::pipe().map_err(|e| format!("cannot start cpt run: {e}"))?;
    cmd.stderr(to_err);
    // `cmd`, with its end of the error pipe, is gone once started: the pipe ends with the child.
    let lines = Lines::start(cmd).map_err(|e| format!("cannot start cpt run: {e}"))?;
    Ok((lines, err))
}

/// One turn over stream-json (Claude Code's): `task` in, lines out until its `result`.
fn stream_json_turn(
    lines: &mut Lines,
    conversation: &mut Option<String>,
    task: &str,
    deadline: Instant,
    on: &mut dyn FnMut(AskEvent),
) -> Result<String, String> {
    lines.send_line(&wire::stream_input(task)).map_err(agent_failed)?;
    loop {
        let line = lines.next(deadline).map_err(agent_failed)?;
        let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
        if let Some(answer) = wire::stream_line(&v, conversation, on) {
            return answer;
        }
    }
}

/// The host owns the agent process and refuses all incoming requests.
struct Rpc {
    id: u64,
    kind: RpcKind,
    /// A turn is open: its prompt was sent and its end not read. It holds the agent's
    /// response to the prompt once it came (Codex's, which comes before the turn's end),
    /// `Null` until then, kept as it is for the adapter's cancel ([`RpcKind::cancel`]).
    open: Option<Value>,
}

impl Rpc {
    fn new(kind: RpcKind) -> Rpc {
        Rpc { id: 0, kind, open: None }
    }

    /// Send a request and wait for its result. With `on`, it is a turn's prompt: the turn is
    /// open from its sending until its end is read (an error response is an end too), and
    /// what the agent does meanwhile is said to `on`.
    fn call(&mut self, lines: &mut Lines, method: &str, params: Value, deadline: Instant, mut on: Option<&mut dyn FnMut(AskEvent)>) -> Result<Value, String> {
        let turn = on.is_some();
        let until_turn_done = turn && self.kind == RpcKind::Codex;
        self.id += 1;
        let id = Value::from(self.id);
        lines.send_line(&mcp::request(self.id, method, params)).map_err(agent_failed)?;
        if turn {
            self.open = Some(Value::Null);
        }
        loop {
            let line = lines.next(deadline).map_err(agent_failed)?;
            match mcp::read(&line) {
                // A request from the agent: nobody here may answer for a person.
                Some(Incoming::Request { id: rid, message }) => {
                    lines.send_line(&wire::decline(&rid, &message["method"], &message)).map_err(agent_failed)?;
                }
                Some(Incoming::Response { id: rid, mut message }) if rid == id => {
                    if let Some(e) = message.get("error") {
                        self.open = None;
                        return Err(format!("{method}: {e}"));
                    }
                    let result = message.get_mut("result").map(Value::take).unwrap_or_default();
                    if !until_turn_done {
                        self.open = None;
                        return Ok(result);
                    }
                    self.open = Some(result);
                }
                Some(Incoming::Notification { message }) => {
                    // Discard replay during session/load without accumulating its text.
                    let Some(emit) = on.as_mut() else { continue };
                    for event in wire::of(self.kind.protocol(), &message) {
                        emit(event);
                    }
                    if until_turn_done {
                        let done = wire::done(self.kind.protocol(), &message);
                        if done != Ok(false) {
                            let response = self.open.take().unwrap_or_default();
                            done?;
                            return Ok(response);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// A turn still open (cut by a cancel, an interrupt, its time or a failed line): ask the
    /// agent, in its own protocol, to cancel it. Not waited for; a turn with no way to name it
    /// yet is left to the close. No turn is open after this.
    fn cancel_turn(&mut self, lines: &mut Lines, session: &str) {
        let Some(started) = self.open.take() else { return };
        let Some(m) = self.kind.cancel(session, Some(&started).filter(|v| !v.is_null())) else { return };
        let line = if m.request {
            self.id += 1;
            mcp::request(self.id, m.method, m.params)
        } else {
            mcp::notification_with(m.method, m.params)
        };
        // A full queue or a closed input: the close stops the agent all the same.
        let _ = lines.send_line(&line);
    }
}

/// Codex runs only hooks someone trusted, and its app-server does not take the
/// command-line flag that trusts them. cpt wrote these hooks itself (into the
/// compartment's own `CODEX_HOME`), so it trusts exactly those, by their current hash, and
/// checks: a session whose cpt hooks would not run does not start.
fn trust_cpt_hooks(rpc: &mut Rpc, lines: &mut Lines, cwd: &str, deadline: Instant) -> Result<(), String> {
    fn cpt_hooks(list: &Value) -> Vec<&Value> {
        list["data"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|d| d["hooks"].as_array().into_iter().flatten())
            .filter(|h| h["source"] == "user" && h["command"].as_str().is_some_and(is_cpt_hook))
            .collect()
    }
    // Only trust status may change. Listing order is not significant.
    fn identities<'a>(hooks: &[&'a Value]) -> Vec<[Option<&'a str>; 3]> {
        let mut ids: Vec<_> = hooks.iter().map(|h| ["command", "key", "currentHash"].map(|k| h[k].as_str())).collect();
        ids.sort_unstable();
        ids
    }
    let list = rpc.call(lines, "hooks/list", json!({ "cwd": cwd }), deadline, None)?;
    let hooks = cpt_hooks(&list);
    if hooks.is_empty() {
        return Err("Codex lists none of cpt's hooks; the session does not start".into());
    }
    let mut state = serde_json::Map::new();
    for h in hooks.iter().filter(|h| h["trustStatus"] != "trusted") {
        let (Some(key), Some(hash)) = (h["key"].as_str(), h["currentHash"].as_str()) else { continue };
        state.insert(key.to_owned(), json!({ "trusted_hash": hash }));
    }
    if !state.is_empty() {
        let edit = json!({ "keyPath": "hooks.state", "value": state, "mergeStrategy": "upsert" });
        rpc.call(lines, "config/batchWrite", json!({ "edits": [edit], "reloadUserConfig": true }), deadline, None)?;
    }
    let verified = rpc.call(lines, "hooks/list", json!({ "cwd": cwd }), deadline, None)?;
    let after = cpt_hooks(&verified);
    if identities(&hooks) != identities(&after) {
        return Err("Codex hooks changed during verification; the session does not start. Check the hook configuration and retry.".into());
    }
    if let Some(h) = after.iter().find(|h| h["trustStatus"] != "trusted") {
        return Err(format!("Codex does not trust cpt's hook {} ({}); the session does not start", h["key"], h["trustStatus"]));
    }
    Ok(())
}

/// A hook command cpt writes for Codex: its built-in adapter's, or a loaded one's
/// (`cpt hook llm <name>`).
fn is_cpt_hook(c: &str) -> bool {
    c.ends_with(" hook codex") || c.rsplit_once(" hook llm ").is_some_and(|(_, n)| crate::name::ok(n))
}

/// The launch's records, from the audit log of the tree.
pub fn facts(root: &Path, run: &str) -> Result<Facts, String> {
    let mut f = Facts::default();
    // From the launch's start on: the log before it says nothing of it.
    let from = crate::index::load(root)?.launch(run)?.and_then(|e| e.start["seq"].as_u64()).unwrap_or(0);
    let mut lines = Vec::new();
    let needle = format!("\"run\":\"{run}\"");
    crate::audit::scan(root, from, &mut |_, l| {
        if l.contains(&needle) {
            if let Ok(v) = serde_json::from_str::<Value>(l) {
                lines.push(v);
            }
        }
        Ok(true)
    })?;
    for e in lines.into_iter().filter(|e| e["run"] == run) {
        let owners: Vec<Value> = e["derived_from"].as_array().map(|a| a.iter().map(|s| s["owner"].clone()).collect()).unwrap_or_default();
        if e["allowed"] == false {
            f.denied.push(json!({ "tool": e["tool"], "path": e["path"], "connection": e["connection"], "reason": e["reason"] }));
        } else if e["access"] == "write" {
            if let Some(files) = e["files"].as_array() {
                for p in files {
                    f.written.push(json!({ "path": p["path"].as_str().or(p.as_str()), "carries": owners, "seen_by": e["seen_by"] }));
                }
            } else {
                f.written.push(json!({ "path": e["path"], "carries": owners, "seen_by": e["seen_by"] }));
            }
        } else if e["access"] == "read" && e["agreement"].is_string() {
            f.read_from_others.push(json!({ "path": e["path"], "owner": e["compartment"], "agreement": e["agreement"] }));
        }
    }
    f.derived_from = crate::origin::of_session(root, run)?;
    Ok(f)
}

/// How long a closing agent has to end by itself once its input is closed (its SessionEnd);
/// then it is stopped, with everything it started. Once cpt ask is interrupted, the
/// interrupt's time is the agent's instead ([`crate::interrupt::INTERRUPT_GRACE`]).
const CLOSE_GRACE: Duration = Duration::from_secs(10);

/// How long, once the agent was stopped, its group has to be gone before its end is recorded.
const CLOSE_GONE: Duration = Duration::from_secs(2);

// Interrupted, cpt ask stops its agent (within the interrupt's grace), waits for its group to
// be gone, and records the end: all of it well within the time a cpt that runs it (a loop,
// cpt-eval) gives it once asked, so a kill from there never comes first (stop_chain.py S2).
// Five seconds are left for the recording. `close_all` shares the grace and the gone wait
// among any number of sessions; only the recordings add up, one per session, so `cpt talk`
// stays within it for a few members (talk_close.py, N up to 4).
const _: () = assert!(crate::interrupt::INTERRUPT_GRACE.as_secs() + CLOSE_GONE.as_secs() + 5 <= crate::runtime::STOP_GRACE.as_secs());

/// How a session talks to its agent.
enum Wire {
    Claude { conversation: Option<String> },
    Rpc { rpc: Rpc, session: String },
}

/// One agent in one `cpt run` launch, spoken to a turn at a time.
pub struct Session {
    /// The child (`cpt run`, then the agent it becomes) and its lines.
    lines: Lines,
    wire: Wire,
    root: PathBuf,
    state_dir: Option<PathBuf>,
    timeout: Duration,
    pub llm: String,
    /// The agent as the person knows it.
    pub display: String,
    pub turns: Vec<Turn>,
    run: Option<String>,
    /// When the child (`cpt run`, then the agent it becomes) started, read at its spawn: its
    /// launch is the one with its pid and this start time, not an older one given the pid.
    child_started: Option<String>,
    failed: bool,
    /// Set to cut the session ([`Request::cancel`]); never set when none was given.
    cancel: Cancel,
    /// What `cpt run` said of why it stopped (its refusals: a role, the operator's gate).
    said: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl Session {
    /// Start the agent (through `cpt run`) and open its conversation. `r.tasks` is not used.
    pub fn open(r: &Request) -> Result<Self, String> {
        Self::open_with_gate(r, None)
    }

    fn open_with_gate(r: &Request, gate: Option<&str>) -> Result<Self, String> {
        let root = crate::locate::find_root(r.cwd).ok_or("not inside a managed tree")?;
        let described = r.adapter.describe();
        let llm = r.llm.unwrap_or(&described.name).to_owned();
        let (agent_args, protocol) = r.adapter.ask(r.resume).ok_or_else(|| format!("cpt ask does not drive {}", described.display))?;
        let agent_args: Vec<&str> = agent_args.iter().map(String::as_str).collect();
        let (mut lines, err) = start(r, &agent_args, gate)?;
        let cancel = r.cancel.clone().unwrap_or_default();
        lines.cancel_by(cancel.clone());
        let child_started = crate::life::process_started(lines.id());
        let said = cpt_said(err);
        let wire = match protocol {
            AskProtocol::ClaudeStreamJson => Wire::Claude { conversation: r.resume.map(str::to_owned) },
            AskProtocol::CodexAppServer | AskProtocol::Acp => {
                let kind = if protocol == AskProtocol::CodexAppServer { RpcKind::Codex } else { RpcKind::Acp };
                let mut rpc = Rpc::new(kind);
                let opened = (|| {
                    let boot = Instant::now() + Duration::from_secs(if kind == RpcKind::Codex { 60 } else { 90 });
                    let init = rpc.call(&mut lines, "initialize", kind.initialize(env!("CARGO_PKG_VERSION")), boot, None)?;
                    let cwd = r.cwd.to_string_lossy();
                    if kind == RpcKind::Codex {
                        trust_cpt_hooks(&mut rpc, &mut lines, &cwd, boot)?;
                    }
                    let (method, params) = kind.open(&cwd, r.resume, &init, &described.display)?;
                    let result = rpc.call(&mut lines, method, params, boot, None)?;
                    kind.session_id(r.resume, &result)
                })();
                match opened {
                    Ok(session) => Wire::Rpc { rpc, session },
                    Err(e) => return Err(failed_to_open(lines, &said, e)),
                }
            }
        };
        Ok(Session {
            lines,
            wire,
            root,
            state_dir: r.state_dir.map(Path::to_path_buf),
            timeout: r.turn_timeout,
            llm,
            display: described.display,
            turns: Vec::new(),
            run: None,
            child_started,
            failed: false,
            cancel,
            said,
        })
    }

    /// The `cpt run` launch the agent runs in (its start is recorded before the agent
    /// starts; this waits a little for it, and no more once cpt is interrupted or the
    /// session cancelled).
    pub fn run(&mut self) -> Option<String> {
        if self.run.is_none() {
            let pid = self.lines.id();
            let until = Instant::now() + Duration::from_secs(15);
            while self.run.is_none() && Instant::now() < until && crate::interrupt::by().is_none() && !self.cancel.is_set() {
                self.run = crate::life::runs(&self.root).ok().and_then(|rs| launch_of(rs, pid, self.child_started.as_deref())).map(|x| x.run);
                if self.run.is_none() {
                    if self.lines.ended() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
        self.run.clone()
    }

    /// What `cpt run` said of why it stopped, if it did (its last few lines).
    pub fn said(&self) -> String {
        self.said.lock().map(|s| s.join("; ")).unwrap_or_default()
    }

    /// Whether a turn has failed: the session takes no more.
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// One turn: `task` in, the agent's answer out.
    pub fn turn(&mut self, task: &str) -> Turn {
        self.turn_with(task, &mut |_| {})
    }

    /// [`Session::turn`], saying what the agent does as it does it. Once the session is
    /// cancelled, nothing is sent to the agent: the turn fails at once.
    pub fn turn_with(&mut self, task: &str, on: &mut dyn FnMut(AskEvent)) -> Turn {
        let started = Instant::now();
        let deadline = started + self.timeout;
        let result = if self.failed {
            Err("the session stopped after an earlier error".to_owned())
        } else if self.cancel.is_set() {
            Err(CANCELLED.to_owned())
        } else {
            match &mut self.wire {
                Wire::Claude { conversation } => stream_json_turn(&mut self.lines, conversation, task, deadline, on),
                Wire::Rpc { rpc, session } => (|| {
                    let mut text = String::new();
                    let (method, params) = rpc.kind.prompt(session, task);
                    let response = rpc.call(
                        &mut self.lines,
                        method,
                        params,
                        deadline,
                        Some(&mut |event| {
                            if let AskEvent::Text(delta) = &event {
                                text.push_str(delta);
                            }
                            on(event);
                        }),
                    )?;
                    rpc.kind.answer(&response, text)
                })(),
            }
        };
        let (answer, error) = match result {
            Ok(a) => (a, None),
            // Interrupted or cancelled: the agent is stopped as the session closes (within the
            // interrupt's time); nothing is waited for here.
            Err(e) if crate::interrupt::by().is_some() || self.cancel.is_set() => (String::new(), Some(e)),
            Err(e) => {
                // The output closes a moment before the process ends; what it said on its
                // way out is read after it ended (and its error stream was drained).
                let until = Instant::now() + Duration::from_secs(3);
                let mut gone = false;
                while !gone && Instant::now() < until {
                    gone = self.lines.ended();
                    if !gone {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
                let said = || self.said.lock().map(|s| s.join("; ")).unwrap_or_default();
                let drained = Instant::now() + Duration::from_millis(500);
                while gone && said().is_empty() && Instant::now() < drained {
                    std::thread::sleep(Duration::from_millis(20));
                }
                let mut why = said();
                if gone {
                    let stopped = self.run().and_then(|r| crate::life::launch(&self.root, &r).ok().flatten()).and_then(|l| l.stopped);
                    if let Some(s) = stopped {
                        why = format!("stopped from outside: {s}");
                    }
                }
                (String::new(), Some(if gone && !why.is_empty() { format!("{e}: {why}") } else { e }))
            }
        };
        self.failed |= error.is_some();
        let t = Turn { task: task.to_owned(), answer, seconds: started.elapsed().as_secs_f64(), error };
        self.turns.push(t.clone());
        t
    }

    /// The id to continue the conversation with.
    pub fn conversation(&self) -> Option<String> {
        match &self.wire {
            Wire::Claude { conversation, .. } => conversation.clone(),
            Wire::Rpc { session, .. } => Some(session.clone()),
        }
    }

    /// End the session: let the agent close (its SessionEnd), record the end, and report.
    pub fn close(self) -> Result<Asked, String> {
        close_all(vec![self]).pop().unwrap_or_else(|| Err("no session to close".into()))
    }

    /// The session in its two halves: the agent's lines, to stop it by, and what its end is
    /// recorded from once it is stopped. A turn still open is asked to cancel first, ahead of
    /// the close of the agent's input (the writer keeps the order).
    fn part(mut self) -> (Lines, Ended) {
        if let Wire::Rpc { rpc, session } = &mut self.wire {
            rpc.cancel_turn(&mut self.lines, session);
        }
        let conversation = self.conversation();
        let pid = self.lines.id();
        let ended =
            Ended { root: self.root, state_dir: self.state_dir, llm: self.llm, conversation, turns: self.turns, pid, child_started: self.child_started };
        (self.lines, ended)
    }
}

/// What is left of a session once its agent is stopped: what its end is recorded from.
struct Ended {
    root: PathBuf,
    state_dir: Option<PathBuf>,
    llm: String,
    conversation: Option<String>,
    turns: Vec<Turn>,
    /// The child's id (`cpt run`, then the agent it became), which named its group.
    pid: u32,
    child_started: Option<String>,
}

impl Ended {
    /// The launch the agent ran in: the one with its pid and start time.
    fn launch(&self) -> Result<Option<crate::life::Run>, String> {
        Ok(launch_of(crate::life::runs(&self.root)?, self.pid, self.child_started.as_deref()))
    }

    /// Record the end of `launch` (the agent's, once it was stopped) and report.
    fn record(self, launch: Option<crate::life::Run>) -> Result<Asked, String> {
        // Codex's app-server ends without its SessionEnd hook when its client goes; the
        // client knows the session ended as planned, so it records the end (after the last
        // look at what shell commands wrote).
        let reason = if crate::interrupt::by().is_some() { "cpt ask interrupted" } else { "cpt ask finished" };
        if let Some(l) = &launch {
            crate::life::record_end(&self.root, self.state_dir.as_deref(), l, reason)?;
        }
        let run = launch.map(|x| x.run);
        let facts = match &run {
            Some(id) => facts(&self.root, id)?,
            None => Facts::default(),
        };
        Ok(Asked { llm: self.llm, conversation: self.conversation, run, turns: self.turns, facts })
    }
}

/// End several sessions at once (a talk's members; one for [`Session::close`]), with shared
/// times, so the close takes as long for many as for one: every agent's input is closed, all
/// have one [`CLOSE_GRACE`] to end by themselves, the rest are stopped together (asked first
/// until the interrupt's time once cpt was interrupted, at once otherwise). Then the talk
/// peers their launches started (`talk_start` of [`crate::mcp`], each in a group of its own)
/// are stopped by their record, whatever became of the `cpt mcp` that started them (it is in
/// the agent's group, so it was just stopped, or its agent ended it before). The look for
/// them waits until the agents' groups are gone: a group sent its signal is not yet empty,
/// and a peer's `cpt run` dying in it could finish one last write after an earlier look.
/// One [`CLOSE_GONE`] covers both waits, then each end is recorded, one after another. Each
/// session's report, in their order.
pub fn close_all(sessions: Vec<Session>) -> Vec<Result<Asked, String>> {
    let (mut lines, ended): (Vec<Lines>, Vec<Ended>) = sessions.into_iter().map(Session::part).unzip();
    // Closing its input ends the agent (Claude Code, an ACP agent); Codex is stopped, with
    // what it started.
    for l in &mut lines {
        l.close_input();
    }
    crate::stdio_rpc::finish_all(lines, Instant::now() + CLOSE_GRACE);
    // No more peers start once the groups that started them are gone — but a group sent its
    // signal is not yet empty, and an unrecorded `cpt run` dying in it could finish one last
    // write of its start after the look below. The look waits for the groups, then; the
    // peers' own wait shares what is left of the same CLOSE_GONE, so a close takes it once
    // at most, however the two waits divide it.
    let gone_by = Instant::now() + CLOSE_GONE;
    let agents: Vec<u32> = ended.iter().map(|e| e.pid).collect();
    crate::life::wait_gone(&agents, gone_by);
    let launches: Vec<Result<Option<crate::life::Run>, String>> = ended.iter().map(Ended::launch).collect();
    let mut trouble = None;
    let mut peers = Vec::new();
    for (e, l) in ended.iter().zip(&launches) {
        if let Ok(Some(l)) = l {
            match peers_of(&e.root, &l.run) {
                Ok(p) => peers.extend(p.into_iter().map(|p| (e.root.clone(), e.state_dir.clone(), p))),
                Err(why) => trouble = Some(format!("cannot find the talk peers of {}: {why}", l.run)),
            }
        }
    }
    let stopped = crate::life::stop_peers(peers.iter().map(|(_, _, p)| p), crate::interrupt::by().unwrap_or_else(Instant::now));
    // What was stopped is gone a moment later; its end is recorded here, not deferred to a
    // sweep as if something of it were still writing.
    let pids: Vec<u32> = agents.iter().copied().chain(stopped).collect();
    crate::life::wait_gone(&pids, gone_by);
    for (root, state, p) in &peers {
        if let Err(why) = crate::life::record_end(root, state.as_deref(), p, "the session that started it to talk ended") {
            trouble.get_or_insert(format!("cannot record the end of the talk peer {}: {why}", p.run));
        }
    }
    let mut asked: Vec<Result<Asked, String>> = ended.into_iter().zip(launches).map(|(e, l)| l.and_then(|l| e.record(l))).collect();
    if let (Some(why), Some(first)) = (trouble, asked.first_mut()) {
        if first.is_ok() {
            *first = Err(why);
        }
    }
    asked
}

/// The launches still running that `run` started to talk with (recorded with `peer_of`).
fn peers_of(root: &Path, run: &str) -> Result<Vec<crate::life::Run>, String> {
    let mut peers = Vec::new();
    for (peer, e) in crate::index::load(root)?.running()? {
        if e.start["peer_of"].as_str() == Some(run) {
            peers.extend(crate::life::run_info(root, &peer)?);
        }
    }
    Ok(peers)
}

/// The launch of the process `pid` that started at `started`: the latest run with both. A run
/// with the pid but another (or no) start time is an older process's that had the same pid;
/// with no start time to compare, none is taken (its end is then left to the sweep).
fn launch_of(runs: Vec<crate::life::Run>, pid: u32, started: Option<&str>) -> Option<crate::life::Run> {
    let started = started?;
    runs.into_iter().rev().find(|x| x.pid == pid && x.pid_started.as_deref() == Some(started))
}

/// Run the tasks, one turn each, in one launch.
pub fn ask(r: &Request) -> Result<Asked, String> {
    ask_with_gate(r, None)
}

/// Run an ask that requires the configured launch and tool gate to match the command digest.
pub fn ask_with_gate(r: &Request, gate: Option<&str>) -> Result<Asked, String> {
    ask_streaming(r, gate, &mut |_| {})
}

/// [`ask_with_gate`], saying what happens as it happens (`cpt ask --events`): each turn's
/// start and end, the agent's text as it comes, its tool calls.
pub fn ask_streaming(r: &Request, gate: Option<&str>, on: &mut dyn FnMut(AskEvent)) -> Result<Asked, String> {
    let mut s = Session::open_with_gate(r, gate)?;
    for (index, task) in r.tasks.iter().enumerate() {
        on(AskEvent::TurnStarted { index });
        let t = s.turn_with(task, on);
        on(AskEvent::TurnEnded { index, error: t.error.clone() });
        if t.error.is_some() {
            break;
        }
    }
    let mut asked = s.close()?;
    // The agent's adapter says what a failure means and what fixes it (a sign-in, say).
    for t in &mut asked.turns {
        if let Some(e) = &t.error {
            if let Some(why) = r.adapter.explain_failure(e) {
                t.error = Some(why);
            }
        }
    }
    Ok(asked)
}

/// Where `cpt ask` finds the cpt binary: itself.
pub fn exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("cannot find the cpt binary: {e}"))
}

/// The LLM a launch in `cwd` runs, and its adapter: the label's first LLM (that `role`
/// allows), or `llm` when given.
pub fn agent_for(
    cwd: &Path,
    config: &Path,
    llm: Option<&str>,
    role: Option<&str>,
) -> Result<(String, std::sync::Arc<dyn crate::adapter::Adapter>), crate::CptError> {
    // The agent that runs the LLM: from the label's allow list and connections.toml.
    let connections = crate::connect::Connections::load(config)?;
    let here = crate::locate::locate(cwd, cwd)?;
    let crate::locate::Location::Compartment { label, .. } = here.location else {
        return Err(format!("{} is not inside a compartment", cwd.display()).into());
    };
    let allowed = connections.resolve(&label)?;
    let by_role = match role {
        Some(r) => Some(label.role(label.launch_role_name(r)?)?.clone()),
        None => None,
    };
    let chosen = allowed
        .iter()
        .find(|(n, k)| matches!(k, crate::connect::Kind::Llm { .. }) && llm.is_none_or(|w| w == n) && by_role.as_ref().is_none_or(|r| r.allows(n, true)))
        .ok_or_else(|| {
            let names: Vec<&str> = allowed
                .iter()
                .filter(|(n, k)| matches!(k, crate::connect::Kind::Llm { .. }) && by_role.as_ref().is_none_or(|r| r.allows(n, true)))
                .map(|(n, _)| n.as_str())
                .collect();
            let me = &label.compartment;
            crate::CptError::refused(match (llm, names.is_empty()) {
                (_, true) => format!(
                    "compartment '{me}' allows no LLM: add '{}' (this compartment's own sign-in) or an llm connection to allow",
                    cpt_adapter::builtin::DEFAULT
                ),
                (Some(w), false) => format!("compartment '{me}' does not allow the LLM '{w}' (it allows: {})", names.join(", ")),
                (None, false) => format!("compartment '{me}' allows no LLM"),
            })
        })?;
    let adapter = crate::adapter::resolve(&chosen.1, config)?;
    if adapter.ask(None).is_none() {
        return Err(format!("cpt ask does not drive {} yet; use cpt run --llm {} -- <its own arguments>", adapter.describe().display, chosen.0).into());
    }
    Ok((chosen.0.clone(), adapter))
}

/// Hands tasks to agents through `cpt ask`: what `cpt work run`, the classifier and a
/// directing session's `delegate` use.
pub struct Launcher {
    pub config: Option<PathBuf>,
    pub state: Option<PathBuf>,
    /// Set for a member started by a directing session.
    pub delegated_by: Option<String>,
}

impl crate::handoff::Agent for Launcher {
    fn ask(&self, dir: &Path, role: &str, resume: Option<&str>, task: &str, ext_ref: &str) -> crate::work::Handed {
        self.ask_tracked(dir, role, resume, task, ext_ref).0
    }
}

impl Launcher {
    /// Report whether a turn began, even if closing the session lost its run ID.
    pub fn ask_tracked(&self, dir: &Path, role: &str, resume: Option<&str>, task: &str, ext_ref: &str) -> (crate::work::Handed, bool) {
        let mut started = false;
        let mut h = crate::work::Handed { role: role.to_owned(), ..Default::default() };
        let mut go = || -> Result<(Asked, Option<cpt_adapter::UsageLimit>), String> {
            let config = self.config.as_deref().ok_or("cpt's config folder is not set (HOME)")?;
            let (name, adapter) = agent_for(dir, config, None, Some(role))?;
            let exe = exe()?;
            let asked = ask_streaming(
                &Request {
                    cpt_exe: &exe,
                    cwd: dir,
                    llm: Some(&name),
                    model: None,
                    effort: None,
                    role: Some(role),
                    ext_ref: Some(ext_ref),
                    carries: &[],
                    adapter: &*adapter,
                    resume,
                    tasks: &[task.to_owned()],
                    turn_timeout: Duration::from_secs(1800),
                    state_dir: self.state.as_deref(),
                    peer_of: None,
                    delegated_by: self.delegated_by.as_deref(),
                    cancel: None,
                },
                None,
                &mut |event| started |= matches!(event, AskEvent::TurnStarted { .. }),
            )?;
            // The agent's adapter says whether a failure is its plan's usage limit.
            let limit = asked.turns.iter().find_map(|t| t.error.as_deref()).and_then(|e| adapter.usage_limit(e));
            Ok((asked, limit))
        };
        match go() {
            Ok((a, limit)) => {
                h.limit = limit;
                h.error = a.turns.iter().find_map(|t| t.error.clone()).or_else(|| a.turns.is_empty().then(|| "the agent took no turn".to_owned()));
                h.answer = a.turns.iter().map(|t| t.answer.as_str()).collect::<Vec<_>>().join("\n");
                (h.llm, h.conversation, h.run) = (a.llm, a.conversation, a.run);
            }
            Err(e) => h.error = Some(e),
        }
        (h, started)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::life::{Run, RunStatus};

    fn run(id: &str, pid: u32, started: Option<&str>) -> Run {
        Run {
            run: id.into(),
            compartment: crate::label::CompartmentId::new("company-a").unwrap(),
            llm: "claude".into(),
            pid,
            pid_started: started.map(str::to_owned),
            started: String::new(),
            status: RunStatus::Running,
            reason: None,
        }
    }

    #[test]
    fn an_asks_launch_is_the_one_with_its_pid_and_start_time_not_an_older_one_given_the_pid() {
        // An older session crashed as pid 42; the ask's child got pid 42 again.
        let old = run("r-old", 42, Some("t1"));
        assert_eq!(launch_of(vec![old.clone(), run("r-new", 42, Some("t2"))], 42, Some("t2")).map(|r| r.run).as_deref(), Some("r-new"));
        // The child failed before recording its launch: the older run is not taken for it.
        assert!(launch_of(vec![old.clone()], 42, Some("t2")).is_none());
        // With no start time to compare (on either side), none is taken.
        assert!(launch_of(vec![old.clone()], 42, None).is_none());
        assert!(launch_of(vec![run("r-x", 42, None)], 42, Some("t2")).is_none());
    }
}

#[cfg(all(test, unix))]
mod lines_tests {
    use super::*;

    fn sh(script: &str) -> Lines {
        let mut c = Command::new("sh");
        c.args(["-c", script]).stderr(std::process::Stdio::null());
        Lines::start(c).unwrap()
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }

    /// A session over `lines` (no `cpt run` under it), cut by `cancel`.
    fn session(mut lines: Lines, wire: Wire, cancel: Cancel) -> Session {
        lines.cancel_by(cancel.clone());
        Session {
            lines,
            wire,
            root: std::env::temp_dir(),
            state_dir: None,
            timeout: Duration::from_secs(30),
            llm: "test".into(),
            display: "test".into(),
            turns: Vec::new(),
            run: None,
            child_started: None,
            failed: false,
            cancel,
            said: Default::default(),
        }
    }

    #[test]
    fn a_cancel_cuts_the_turn_at_once_and_no_turn_starts_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("got");
        // An agent that takes its turn and never answers it.
        let cancel = Cancel::default();
        let mut s = session(sh(&format!("cat > '{}'", got.display())), Wire::Claude { conversation: None }, cancel.clone());
        let set = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            set.set();
        });
        let t = Instant::now();
        let turn = s.turn("first");
        assert_eq!(turn.error.as_deref(), Some(CANCELLED));
        // Not at the turn's time, and without the wait for what an ended agent said.
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        // The next turn sends nothing.
        s.failed = false;
        let t = Instant::now();
        assert_eq!(s.turn("second").error.as_deref(), Some(CANCELLED));
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        // Nor does the wait for its launch wait.
        let t = Instant::now();
        assert_eq!(s.run(), None);
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        let (lines, _) = s.part();
        lines.finish(Duration::from_secs(5));
        let read = std::fs::read_to_string(&got).unwrap();
        assert!(read.contains("first") && !read.contains("second"), "{read}");
    }

    /// What an agent that ran `script` and then copied the rest of its input to `got` read
    /// there, once the session was parted (a turn still open asked to cancel) and closed.
    fn read_after_part(s: Session, got: &std::path::Path) -> Vec<Value> {
        let (lines, _) = s.part();
        lines.finish(Duration::from_secs(5));
        std::fs::read_to_string(got).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn a_cut_turn_is_cancelled_in_the_agents_protocol_before_its_input_closes() {
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("got");
        let late = || Instant::now() + Duration::from_millis(300);
        // Codex answers turn/start with its turn, and never completes it.
        let lines = sh(&format!(r#"read a; echo '{{"id":1,"result":{{"turn":{{"id":"t9"}}}}}}'; cat > '{}'"#, got.display()));
        let mut rpc = Rpc::new(RpcKind::Codex);
        let mut lines = lines;
        assert!(rpc.call(&mut lines, "turn/start", json!({}), late(), Some(&mut |_| {})).is_err());
        let s = session(lines, Wire::Rpc { rpc, session: "th1".into() }, Cancel::default());
        let read = read_after_part(s, &got);
        assert_eq!(read, [json!({ "jsonrpc": "2.0", "id": 2, "method": "turn/interrupt", "params": { "threadId": "th1", "turnId": "t9" } })]);
        // No answer to turn/start yet: no turn to name, nothing is sent; the close stops it.
        let _ = std::fs::remove_file(&got);
        let mut lines = sh(&format!("read a; cat > '{}'", got.display()));
        let mut rpc = Rpc::new(RpcKind::Codex);
        assert!(rpc.call(&mut lines, "turn/start", json!({}), late(), Some(&mut |_| {})).is_err());
        assert!(read_after_part(session(lines, Wire::Rpc { rpc, session: "th1".into() }, Cancel::default()), &got).is_empty());
        // ACP: the notification, whatever came.
        let _ = std::fs::remove_file(&got);
        let mut lines = sh(&format!("read a; cat > '{}'", got.display()));
        let mut rpc = Rpc::new(RpcKind::Acp);
        assert!(rpc.call(&mut lines, "session/prompt", json!({}), late(), Some(&mut |_| {})).is_err());
        let read = read_after_part(session(lines, Wire::Rpc { rpc, session: "s1".into() }, Cancel::default()), &got);
        assert_eq!(read, [json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": "s1" } })]);
    }

    #[test]
    fn a_turn_that_ended_is_not_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("got");
        // Codex completes the turn; ACP answers its prompt; ACP answers with an error.
        for (kind, script) in [
            (RpcKind::Codex, r#"echo '{"id":1,"result":{"turn":{"id":"t9"}}}'; echo '{"method":"turn/completed","params":{"turn":{"status":"completed"}}}'"#),
            (RpcKind::Codex, r#"echo '{"id":1,"result":{"turn":{"id":"t9"}}}'; echo '{"method":"turn/completed","params":{"turn":{"status":"failed"}}}'"#),
            (RpcKind::Acp, r#"echo '{"id":1,"result":{"stopReason":"end_turn"}}'"#),
            (RpcKind::Acp, r#"echo '{"id":1,"error":{"code":-1,"message":"no"}}'"#),
        ] {
            let _ = std::fs::remove_file(&got);
            let mut lines = sh(&format!("read a; {script}; cat > '{}'", got.display()));
            let mut rpc = Rpc::new(kind);
            let _ = rpc.call(&mut lines, "turn", json!({}), soon(), Some(&mut |_| {}));
            assert!(read_after_part(session(lines, Wire::Rpc { rpc, session: "s".into() }, Cancel::default()), &got).is_empty(), "{script}");
        }
    }

    #[test]
    fn what_cpt_run_says_is_found_past_lines_too_long_or_not_text_and_the_pipe_is_drained() {
        // Not text, a line far over the limit, then cpt's own refusal, then more than a pipe
        // holds: a reader that stopped at the first bad line would leave the writer waiting.
        let script = format!(
            r#"exec >&2; printf '\377\376 binary\n'; head -c {} /dev/zero; echo; echo 'cpt: refused: no budget'; head -c 1048576 /dev/zero"#,
            2 * SAID_LINE
        );
        let mut c = Command::new("sh");
        c.args(["-c", &script]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        let said = cpt_said(child.stderr.take().unwrap());
        let until = Instant::now() + Duration::from_secs(10);
        assert!(crate::platform::wait_until(&mut child, until).is_some(), "the pipe was drained to its end");
        while said.lock().unwrap().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(*said.lock().unwrap(), vec!["refused: no budget".to_owned()]);
    }

    #[test]
    fn a_stream_json_turn_says_what_streams_and_ends_on_its_result() {
        let mut lines = sh(r#"read a; echo 'starting'; echo '{"type":"system","session_id":"c1"}'; echo '{"type":"result","result":"done"}'; sleep 5"#);
        let mut conversation = None;
        assert_eq!(stream_json_turn(&mut lines, &mut conversation, "go", soon(), &mut |_| {}), Ok("done".into()));
        assert_eq!(conversation.as_deref(), Some("c1"));
    }

    #[test]
    fn an_agent_line_over_64_mib_fails_the_turn() {
        let mut lines = sh(&format!("read a; head -c {} /dev/zero; echo; sleep 30", crate::stdio_rpc::LINE_LIMIT + 1));
        let e = stream_json_turn(&mut lines, &mut None, "go", soon(), &mut |_| {}).unwrap_err();
        assert_eq!(e, "the agent wrote a line over 64 MiB");
    }

    #[test]
    fn an_agent_that_never_reads_its_input_still_ends_the_turn_at_the_deadline() {
        let mut lines = sh("sleep 30");
        let big = "x".repeat(4 << 20);
        let t = Instant::now();
        let e = stream_json_turn(&mut lines, &mut None, &big, Instant::now() + Duration::from_millis(500), &mut |_| {}).unwrap_err();
        assert_eq!(e, "the agent did not answer in time");
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
        // The same with Codex's protocol.
        let mut lines = sh("sleep 30");
        let mut rpc = Rpc::new(RpcKind::Codex);
        let t = Instant::now();
        let e = rpc.call(&mut lines, "turn/start", json!({ "text": big }), Instant::now() + Duration::from_millis(500), None).unwrap_err();
        assert_eq!(e, "the agent did not answer in time");
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    }

    #[test]
    fn an_approval_request_is_declined_and_the_turn_streams_to_its_end() {
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("got");
        // Codex asks for an approval before it answers, reads the decline, then streams the turn.
        let mut lines = sh(&format!(
            r#"read a; echo '{{"jsonrpc":"2.0","id":"a1","method":"item/commandExecution/requestApproval","params":{{}}}}';
               read b; printf '%s\n' "$b" > '{}';
               echo '{{"id":1,"result":{{}}}}';
               echo '{{"method":"item/started","params":{{"item":{{"type":"commandExecution","command":"ls"}}}}}}';
               echo '{{"method":"turn/completed","params":{{"turn":{{"status":"completed"}}}}}}'; sleep 5"#,
            got.display()
        ));
        let mut rpc = Rpc::new(RpcKind::Codex);
        let mut said = Vec::new();
        let response = rpc.call(&mut lines, "turn/start", json!({}), soon(), Some(&mut |e| said.push(e))).unwrap();
        assert_eq!(response, json!({}));
        assert!(matches!(said.as_slice(), [AskEvent::Tool { .. }]), "{said:?}");
        let decline: Value = serde_json::from_str(&std::fs::read_to_string(&got).unwrap()).unwrap();
        assert_eq!(decline, json!({ "jsonrpc": "2.0", "id": "a1", "result": { "decision": "decline" } }));
    }
}
