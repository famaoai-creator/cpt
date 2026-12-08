//! Connectors an agent's own sign-in reaches, hosted by its vendor, read through that
//! sign-in: the host side of [`cpt_adapter::hosted`]. The adapter says how the program is
//! asked; this starts it in an empty folder of its own (without the environment's LLM
//! settings, with the compartment's sign-in), runs the steps, reads back a spilled answer
//! only inside the sign-in's folder, and removes what a run leaves there.
//!
//! Nothing here decides: whether a connector is allowed, and that only tools that read are
//! called, is the caller's ([`crate::mcp`], [`crate::intake`]).

use crate::adapter::Adapter;
pub use cpt_adapter::hosted::{text_of, Answer, Called, Connector, Hosted, Op, Step, Tool};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// At most this many steps for one op: an adapter cannot keep cpt asking.
const MAX_STEPS: usize = 16;

/// The built-in adapters whose sign-in reaches hosted connectors, with how. A loaded adapter
/// does not take a built-in's `allow` names, so only built-ins are asked.
pub fn all() -> Vec<(&'static dyn Adapter, Hosted)> {
    crate::adapter::all().into_iter().filter_map(|a| a.hosted().map(|h| (a, h))).collect()
}

/// The `allow` names of every sign-in's connectors, all of them (`claude-ai`, `chatgpt`);
/// `<kind>:<name>` names one.
pub fn kinds() -> Vec<String> {
    all().into_iter().map(|(_, h)| h.kind).collect()
}

/// The kind `name` is or names one connector of (`claude-ai` for `claude-ai:Gmail`).
pub fn kind_of(name: &str) -> Option<String> {
    kinds().into_iter().find(|k| name == k || name.strip_prefix(k.as_str()).is_some_and(|r| r.starts_with(':')))
}

/// The sign-in whose connectors `allow` names: the kind (`claude-ai`) or one of them
/// (`claude-ai:Gmail`).
pub fn of_allow(allow: &str) -> Option<(&'static dyn Adapter, Hosted)> {
    all().into_iter().find(|(_, h)| allow == h.kind || allow.strip_prefix(h.kind.as_str()).is_some_and(|r| r.starts_with(':')))
}

/// The sign-in's folder of `compartment`: the agent's folder under cpt's state.
pub fn home(adapter: &dyn Adapter, state_dir: &Path, compartment: &crate::CompartmentId) -> PathBuf {
    state_dir.join("agents").join(format!("{compartment}{}", adapter.describe().home_suffix))
}

/// Whether a person signed in to the agent for `compartment`.
pub fn signed_in(adapter: &dyn Adapter, h: &Hosted, state_dir: &Path, compartment: &crate::CompartmentId) -> bool {
    let home = home(adapter, state_dir, compartment);
    if h.signed_in.is_empty() {
        home.is_dir()
    } else {
        home.join(&h.signed_in).exists()
    }
}

/// Why the sign-in's folder does not let the program start, if it does not: each of the
/// adapter's guard files there, as the adapter reads it.
pub fn guard(adapter: &dyn Adapter, h: &Hosted, home: &Path) -> Result<(), String> {
    for name in &h.guard {
        let f = home.join(name);
        // A file that is not there has nothing to check; one that is there but cannot be
        // read (or is not text) is not taken as safe.
        let text = match std::fs::read(&f) {
            Ok(bytes) => String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8 text, so cpt cannot check it", f.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{}: {e}; cpt checks it before each use, so a person makes it readable or removes it", f.display())),
        };
        if let Some(why) = adapter.hosted_guard(name, &f.display().to_string(), &home.display().to_string(), &text) {
            return Err(why);
        }
    }
    Ok(())
}

/// One use of a compartment's sign-in: its program, its folder, the empty folder it runs in,
/// and its session if it keeps one. Dropping it ends the session and removes what the runs
/// left.
pub struct Use {
    adapter: &'static dyn Adapter,
    pub hosted: Hosted,
    program: PathBuf,
    home: PathBuf,
    run_dir: PathBuf,
    session: Option<Rpc>,
}

impl Use {
    /// Ready to use `adapter`'s sign-in of `compartment`: the program is installed, a person
    /// signed in, and the folder passes the adapter's guard.
    pub fn open(adapter: &'static dyn Adapter, state_dir: &Path, compartment: &crate::CompartmentId) -> Result<Use, String> {
        let h = adapter.hosted().ok_or("this agent's sign-in reaches no connectors cpt can use")?;
        let d = adapter.describe();
        let program = crate::adapter::program_path(adapter).ok_or_else(|| format!("{} ({}) is not installed on this machine", d.display, d.program))?;
        if !signed_in(adapter, &h, state_dir, compartment) {
            return Err(format!(
                "'{compartment}' has not signed in to {} here: a person adds '{}' to its label's allow if needed, runs cpt run --llm {} in it and signs in",
                d.display, d.name, d.name
            ));
        }
        let home = home(adapter, state_dir, compartment);
        guard(adapter, &h, &home)?;
        let run_dir = crate::platform::fresh_private_dir(&format!("cpt-{}", h.kind)).map_err(|e| format!("cannot make a temp folder: {e}"))?;
        let until = Instant::now() + Duration::from_secs(h.limit_secs);
        let mut u = Use { adapter, hosted: h, program, home, run_dir, session: None };
        if let Some(s) = u.hosted.session.clone() {
            let mut c = u.command(&s.argv);
            c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
            crate::platform::isolate(&mut c);
            let mut rpc = Rpc::start(c, &d.program, until)?;
            for m in &s.open {
                if m.notify {
                    rpc.notify(&m.method)?;
                } else {
                    rpc.call(&m.method, m.params.clone())?;
                }
            }
            u.session = Some(rpc);
        }
        Ok(u)
    }

    /// The program in the run folder, with the sign-in and without the environment's LLM settings.
    fn command(&self, argv: &[String]) -> Command {
        let mut c = Command::new(&self.program);
        c.args(argv).current_dir(&self.run_dir);
        let inherited = crate::run::inherited_prefixes();
        for (k, _) in std::env::vars() {
            if inherited.iter().any(|p| k.starts_with(p.as_str())) {
                c.env_remove(&k);
            }
        }
        c.env(&self.hosted.home_var, &self.home);
        for (k, v) in &self.hosted.env {
            c.env(k, v);
        }
        c
    }

    /// Do `op`, step by step as the adapter says.
    pub fn run(&mut self, op: &Op) -> Result<Answer, String> {
        let mut so_far: Vec<Value> = Vec::new();
        let dir = self.run_dir.display().to_string();
        for _ in 0..MAX_STEPS {
            let got = match self.adapter.hosted_step(op, &so_far, &dir)? {
                Step::Done { answer } => return Ok(answer),
                Step::Run { argv } => {
                    if self.session.is_some() {
                        return Err("the adapter asked for a run in a session".into());
                    }
                    // Each run has the whole limit: a run per step.
                    // What the run left (an answer it saved to a file among it) stays until
                    // the exchange ends: a later step may read it back (`Drop` removes it).
                    let o = crate::runtime::output_within(self.command(&argv), Duration::from_secs(self.hosted.limit_secs))?;
                    json!({ "stdout": String::from_utf8_lossy(&o.stdout), "stderr": String::from_utf8_lossy(&o.stderr), "code": o.status.code() })
                }
                Step::Request { method, params } => self.session.as_mut().ok_or("the adapter asked for a request without a session")?.call(&method, params)?,
                // Only what this exchange's runs left is read: the note is the connector's
                // answer, so it may name any file, the sign-in's own among them.
                Step::ReadSpilled { text } => {
                    let named = self.adapter.spilled_result(&text).and_then(|n| Path::new(&n).canonicalize().ok());
                    let within = named.and_then(|n| self.runs_left().into_iter().find(|d| d.canonicalize().is_ok_and(|d| n.starts_with(d))));
                    match within {
                        Some(within) => crate::adapter::read_spilled(self.adapter, &text, &within)?.map_or(Value::Null, Value::String),
                        None if self.adapter.spilled_result(&text).is_some() => {
                            return Err("the agent says its answer is in a file this exchange's runs did not leave: not read".into())
                        }
                        None => Value::Null,
                    }
                }
            };
            so_far.push(got);
        }
        Err(format!("the {} exchange did not end in {MAX_STEPS} steps", self.hosted.kind))
    }

    /// What runs in the run folder left in the sign-in's folder: entries named after it.
    fn runs_left(&self) -> Vec<PathBuf> {
        let Some(mark) = self.run_dir.file_name().and_then(|n| n.to_str()) else { return Vec::new() };
        let mut left = Vec::new();
        for l in &self.hosted.leftovers {
            let Ok(dirs) = std::fs::read_dir(self.home.join(l)) else { continue };
            for d in dirs.flatten() {
                let real_dir = d.file_type().is_ok_and(|t| t.is_dir());
                if real_dir && d.file_name().to_str().is_some_and(|n| n.ends_with(mark)) {
                    left.push(d.path());
                }
            }
        }
        left
    }

    fn forget_runs(&self) {
        for d in self.runs_left() {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

impl Drop for Use {
    fn drop(&mut self) {
        drop(self.session.take());
        self.forget_runs();
        let _ = std::fs::remove_dir_all(&self.run_dir);
    }
}

/// A JSON-RPC session on a program's stdio.
struct Rpc {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
    next: u64,
    until: Instant,
    name: String,
}

impl Rpc {
    fn start(mut c: Command, name: &str, until: Instant) -> Result<Rpc, String> {
        let mut child = c.spawn().map_err(|e| format!("cannot start {name}: {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        Ok(Rpc { child, stdin, lines, next: 0, until, name: name.to_owned() })
    }

    fn notify(&mut self, method: &str) -> Result<(), String> {
        writeln!(self.stdin, "{}", json!({ "method": method })).map_err(|e| format!("{}: {e}", self.name))
    }

    /// One request; its result, or its error as text.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        writeln!(self.stdin, "{}", json!({ "id": id, "method": method, "params": params })).map_err(|e| format!("{}: {e}", self.name))?;
        loop {
            let left = self.until.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).map_err(|_| format!("{} did not answer {method} in time", self.name))?;
            let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
            // A request of the program's (an approval, a question): nobody is here to answer it.
            if m.get("method").is_some() && m.get("id").is_some() {
                let no = json!({ "id": m["id"], "error": { "code": -32601, "message": "cpt answers no requests" } });
                writeln!(self.stdin, "{no}").map_err(|e| format!("{}: {e}", self.name))?;
                continue;
            }
            if m["id"] != id {
                continue;
            }
            if let Some(e) = m.get("error") {
                return Err(format!("{method}: {}", e["message"].as_str().unwrap_or("failed")));
            }
            return Ok(m["result"].clone());
        }
    }
}

impl Drop for Rpc {
    fn drop(&mut self) {
        crate::platform::stop(self.child.id(), crate::platform::Stop::Tree);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
