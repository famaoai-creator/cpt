//! The operator's gate: a program of the operator's (Kyberion, say) that cpt queue before a
//! launch and before each tool call the compartment's rules allow. It may refuse; it can
//! never allow what cpt refused, nor stand in for a person (`cpt release`, `cpt work review`).
//!
//! ```toml
//! # <config>/gate.toml
//! command = ["kyberion", "cpt-gate"]
//! timeout_ms = 5000              # default 5000, at most 20000 (below the hook's deadline)
//! points = ["launch", "tool"]    # default both
//! ```
//!
//! cpt writes one JSON request (`"schema": "cpt.gate/1"`) to the program's standard input
//! and reads one JSON answer from its standard output: `{"decision": "allow"}` or
//! `{"decision": "deny", "reason": "..."}`. Anything else refuses: no answer in time, a
//! failed start, a non-zero exit, output that is not that JSON. The request names the
//! compartment, the launch, the tool and where it reaches (paths, a connection), never
//! what the tool reads or writes: the gate runs outside every compartment.
//!
//! The gate may also be, or include, Cedar policies in `<config>/gate.cedar`: forbid only,
//! checked against `schemas/cpt-gate.cedarschema`, asked in cpt's own process before the
//! program (if there is one). See `cpt::cedar`.
//!
//! The gate a launch uses is recorded in its start event; the hook reads it there, so a
//! session cannot drop it from its own settings. The program runs with a bare environment
//! (`PATH` and `HOME` only). Every answer is in the audit log.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const GATE_FILE: &str = "gate.toml";
pub const CEDAR_FILE: &str = "gate.cedar";
pub const SCHEMA: &str = "cpt.gate/1";
pub const POINTS: &[&str] = &["launch", "tool"];
const MAX_ANSWER: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gate {
    /// The operator's program; may be left out when `<config>/gate.cedar` decides alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    #[serde(default = "five_seconds")]
    pub timeout_ms: u64,
    #[serde(default = "all_points")]
    pub points: Vec<String>,
    /// The text of `<config>/gate.cedar`: forbid policies, asked before the program. Kept in
    /// the launch's record with the rest, so a session cannot change what its hook asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cedar: Option<String>,
}

fn five_seconds() -> u64 {
    5000
}
fn all_points() -> Vec<String> {
    POINTS.iter().map(|p| p.to_string()).collect()
}

impl Gate {
    /// A gate.toml on its own: it must name a program.
    pub fn parse(text: &str) -> Result<Self, String> {
        let g = Self::parse_raw(text)?;
        g.check()?;
        Ok(g)
    }

    /// A gate.toml that gate.cedar may complete (checked after).
    fn parse_raw(text: &str) -> Result<Self, String> {
        let g: Gate = toml::from_str(text).map_err(|e| e.to_string())?;
        if g.cedar.is_some() {
            return Err("cedar is not written here: put the policies in gate.cedar".into());
        }
        Ok(g)
    }

    pub fn check(&self) -> Result<(), String> {
        if self.command.is_empty() && self.cedar.is_none() {
            return Err("command names a program (or write gate.cedar)".into());
        }
        if self.command.first().is_some_and(|c| c.is_empty()) {
            return Err("command names a program".into());
        }
        // Below the hook's own deadline (see `cpt hook`), so the gate's refusal is heard.
        if self.timeout_ms == 0 || self.timeout_ms > 20_000 {
            return Err("timeout_ms: from 1 to 20000".into());
        }
        if let Some(p) = self.points.iter().find(|p| !POINTS.contains(&p.as_str())) {
            return Err(format!("point '{p}': use {}", POINTS.join(" or ")));
        }
        Ok(())
    }

    pub fn at(&self, point: &str) -> bool {
        self.points.iter().any(|p| p == point)
    }

    /// Check that both launch and tool authorization use the required command.
    pub fn require_command(gate: Option<&Self>, expected: &str) -> Result<(), String> {
        let selected = gate
            .filter(|g| !g.command.is_empty() && g.at("launch") && g.at("tool"))
            .ok_or("the required launch and tool gate is not configured")?;
        let command = serde_json::to_vec(&selected.command).map_err(|e| e.to_string())?;
        if crate::audit::sha256_hex(&command) != expected {
            return Err("the configured gate command does not match the required SHA-256".into());
        }
        Ok(())
    }

    /// Ask the gate. `Ok(None)`: it allows; `Ok(Some(reason))`: it refuses (for any
    /// failure too).
    pub fn ask(&self, request: &Value) -> Option<String> {
        if let Some(text) = &self.cedar {
            match cedar_answer(text, request) {
                Ok(None) => {}
                Ok(Some(r)) => return Some(format!("the operator's gate policy refused: {r}")),
                Err(e) => return Some(format!("the operator's gate policy could not decide, so the call is refused: {e}")),
            }
        }
        if self.command.is_empty() {
            return None;
        }
        match self.answer(request) {
            Ok(None) => None,
            Ok(Some(r)) => Some(format!("the operator's gate refused: {r}")),
            Err(e) => Some(format!("the operator's gate did not answer, so the call is refused: {e}")),
        }
    }

    fn answer(&self, request: &Value) -> Result<Option<String>, String> {
        let mut cmd = Command::new(&self.command[0]);
        cmd.args(&self.command[1..]).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // Its own process group, so whatever it starts ends with it.
        crate::platform::isolate(&mut cmd);
        for k in ["PATH", "HOME"] {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        let mut child = cmd.spawn().map_err(|e| format!("cannot start {}: {e}", self.command[0]))?;
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let text = request.to_string();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
            let _ = stdin.write_all(b"\n");
        });
        let mut stdout = child.stdout.take().ok_or("no stdout")?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = (&mut stdout).take(MAX_ANSWER).read_to_end(&mut out);
            let _ = tx.send(out);
        });
        let deadline = Instant::now() + Duration::from_millis(self.timeout_ms);
        let group = child.id();
        let kill_all = || {
            crate::platform::stop(group, crate::platform::Stop::Tree);
        };
        let status = loop {
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(s) => break s,
                None if Instant::now() >= deadline => {
                    kill_all();
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("no answer in {} ms", self.timeout_ms));
                }
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        let _ = writer.join();
        // A program it started may still hold its output open: wait no longer than the rest.
        let left = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(50));
        let out = match rx.recv_timeout(left) {
            Ok(o) => o,
            Err(_) => {
                kill_all();
                return Err(format!("its output stayed open past {} ms", self.timeout_ms));
            }
        };
        if !status.success() {
            return Err(format!("it exited with {status}"));
        }
        let v: Value = serde_json::from_slice(out.trim_ascii()).map_err(|e| format!("the answer is not JSON: {e}"))?;
        match v["decision"].as_str() {
            Some("allow") => Ok(None),
            Some("deny") => Ok(Some(v["reason"].as_str().unwrap_or("no reason given").to_owned())),
            _ => Err("the answer has no decision allow or deny".into()),
        }
    }
}

fn read_optional(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// The operator's gate, if `<config>/gate.toml` or `<config>/gate.cedar` defines one.
pub fn load(config_dir: &Path) -> Result<Option<Gate>, String> {
    let path = config_dir.join(GATE_FILE);
    let cpath = config_dir.join(CEDAR_FILE);
    let toml = read_optional(&path)?.map(|t| Gate::parse_raw(&t).map_err(|e| format!("{}: {e}", path.display()))).transpose()?;
    let cedar = read_optional(&cpath)?;
    if let Some(c) = &cedar {
        crate::cedar::Forbids::parse(crate::cedar::Kind::Gate, c, &cpath.display().to_string())?;
    }
    let g = match (toml, cedar) {
        (None, None) => return Ok(None),
        (Some(mut g), c) => {
            g.cedar = c;
            g
        }
        (None, Some(c)) => Gate { command: Vec::new(), timeout_ms: five_seconds(), points: all_points(), cedar: Some(c) },
    };
    g.check().map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Some(g))
}

/// The gate's Cedar policies on one request: what it reaches as the context.
fn cedar_answer(text: &str, request: &Value) -> Result<Option<String>, String> {
    let f = crate::cedar::Forbids::parse(crate::cedar::Kind::Gate, text, CEDAR_FILE)?;
    let point = request["point"].as_str().ok_or("the request has no point")?;
    let c = request["compartment"].as_str().ok_or("the request names no compartment")?;
    let s = |k: &str| request[k].as_str().unwrap_or_default().to_owned();
    let mut ctx = match point {
        "launch" => json!({ "run": s("run"), "llm": s("llm"), "agent": s("agent") }),
        "tool" => {
            let files = request["reach"]["files"].as_array().cloned().unwrap_or_default();
            let of = |want: bool| -> Vec<String> {
                files.iter().filter(|f| (f["access"] == "read") == want).filter_map(|f| f["path"].as_str().map(str::to_owned)).collect()
            };
            let mut t = json!({ "run": s("run"), "llm": s("llm"), "tool": s("tool"), "reads": of(true), "writes": of(false),
                                "shell": request["reach"]["shell"] == true });
            if let Some(n) = request["reach"]["connection"].as_str() {
                t["connection"] = json!(n);
            }
            t
        }
        other => return Err(format!("no point {other:?}")),
    };
    let optional: &[&str] = if point == "launch" { &["model", "effort", "role", "ref", "peer_of"] } else { &["role", "ref"] };
    for k in optional {
        if let Some(v) = request[*k].as_str() {
            ctx[*k] = json!(v);
        }
    }
    Ok(f.check(("Cpt::Compartment", c), point, ("Cpt::Compartment", c), ctx)?.map(|x| x.reason))
}

/// Ask `gate` at `point` and record its answer. `Some(reason)`: refused.
pub fn consult(root: &Path, gate: &Gate, mut request: Value) -> Option<String> {
    request["schema"] = json!(SCHEMA);
    request["managed_root"] = json!(root);
    let refused = gate.ask(&request);
    let event = json!({
        "tool": "cpt gate", "access": "gate", "point": request["point"], "allowed": refused.is_none(),
        "run": request["run"], "session": request["compartment"], "compartment": request["compartment"],
        "asked": request["tool"], "ref": request["ref"], "task_sha256": request["task_sha256"], "request_sha256": crate::audit::sha256_hex(request.to_string().as_bytes()), "reason": refused,
    });
    match crate::audit::append(root, &event) {
        Ok(_) => refused,
        Err(e) => Some(refused.unwrap_or_else(|| format!("audit log unavailable, so the call is refused: {e}"))),
    }
}

#[cfg(test)]
mod cedar_tests {
    use super::*;

    fn gate(policies: &str) -> Gate {
        Gate { command: Vec::new(), timeout_ms: 5000, points: all_points(), cedar: Some(policies.into()) }
    }

    #[test]
    fn the_gate_in_cedar_forbids_where_a_call_reaches() {
        let g = gate(
            r#"@reason("no writes under drafts/final")
               forbid (principal, action == Cpt::Action::"tool", resource) when { context.writes.contains("/t/company-b/work/final.md") };
               @reason("company-b runs no opus")
               forbid (principal, action == Cpt::Action::"launch", resource == Cpt::Compartment::"company-b")
               when { context has model && context.model like "*opus*" };"#,
        );
        let tool = |access: &str| json!({ "point": "tool", "run": "r1", "compartment": "company-b", "llm": "claude", "tool": "Write",
                                          "reach": { "files": [{ "access": access, "path": "/t/company-b/work/final.md" }] } });
        assert!(g.ask(&tool("write")).unwrap().contains("no writes under drafts/final"));
        assert_eq!(g.ask(&tool("read")), None);
        let launch = |model: Option<&str>| json!({ "point": "launch", "run": "r1", "compartment": "company-b", "llm": "claude", "agent": "claude", "model": model });
        assert!(g.ask(&launch(Some("claude-opus-5-5"))).unwrap().contains("no opus"));
        assert_eq!(g.ask(&launch(None)), None);
        // A broken request refuses rather than passes.
        assert!(g.ask(&json!({ "point": "tool" })).unwrap().contains("could not decide"));
    }

    #[test]
    fn a_cedar_gate_alone_needs_no_program_and_permits_are_refused() {
        let d = std::env::temp_dir().join(format!("cpt-gate-cedar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(CEDAR_FILE), "forbid (principal, action, resource) when { context.llm == \"x\" };").unwrap();
        let g = load(&d).unwrap().unwrap();
        assert!(g.command.is_empty() && g.cedar.is_some());
        std::fs::write(d.join(CEDAR_FILE), "permit (principal, action, resource);").unwrap();
        assert!(load(&d).unwrap_err().contains("only forbid"));
        std::fs::write(d.join(CEDAR_FILE), "forbid (principal, action, resource) when { context.minute == 1 };").unwrap();
        assert!(load(&d).unwrap_err().contains("schema"));
    }
}
