//! The operator's gate: a program of the operator's (Kyberion, say) that cpt queue before a
//! launch and before each tool call the compartment's rules allow. It may refuse; it can
//! never allow what cpt refused, nor make a decision reserved for a person or delegated rule.
//!
//! ```toml
//! # <config>/gate.toml
//! command = ["kyberion", "cpt-gate"]
//! timeout_ms = 5000              # default 5000, at most 20000 (below the hook's deadline)
//! points = ["launch", "tool"]    # default both
//! store = "control"              # optional: the registered extension whose store it reads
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
//! (`PATH` and `HOME`, and cpt's `CPT_CONFIG_DIR` and `CPT_STATE_DIR` when they are set).
//! Every answer is in the audit log.
//!
//! **Its store.** A gate decides from what the operator recorded (charters, approvals), kept
//! in a store (`cpt store`). A session has no store, and the gate runs inside a session's tool
//! calls, so cpt gives each start of the gate a grant of its own: with `store = "<ext>"`, the
//! request carries `"store": {"ext", "grant", "cpt"}` (`cpt`: this cpt's path), and `cpt
//! store` answers requests with that grant for that extension, in the operator's scope and
//! the request's compartment: reads at every point, writes only at `launch`. The grant ends
//! when the gate answers. See `cpt::store::Grant`.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

pub const GATE_FILE: &str = "gate.toml";
pub const CEDAR_FILE: &str = "gate.cedar";
pub const SCHEMA: &str = "cpt.gate/1";
pub const POINTS: &[&str] = &["launch", "tool"];
const MAX_ANSWER: usize = 64 * 1024;
/// How long, after the gate's program ended, its output may stay open: short, so the gate
/// answers well within the hook's own deadline.
const ANSWER_GRACE: Duration = Duration::from_millis(500);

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
    /// The registered extension whose store the program reads (`cpt store` with a grant).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store: Option<String>,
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
        if let Some(s) = &self.store {
            if self.command.is_empty() {
                return Err("store is for the gate's program: name it in command".into());
            }
            if !crate::name::ok(s) {
                return Err(format!(
                    "store {s:?}: a registered extension's name (lowercase letters, digits, '-' and '_', a letter or digit first, at most 63)"
                ));
            }
        }
        Ok(())
    }

    pub fn at(&self, point: &str) -> bool {
        self.points.iter().any(|p| p == point)
    }

    /// Check that both launch and tool authorization use the required command.
    pub fn require_command(gate: Option<&Self>, expected: &str) -> Result<(), String> {
        let selected = gate.filter(|g| !g.command.is_empty() && g.at("launch") && g.at("tool")).ok_or("the required launch and tool gate is not configured")?;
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
        // The program on the PATH it is given (this process's): what is resolved is what runs.
        let program = cpt_client::platform::program_on_path(&self.command[0])?;
        let mut cmd = Command::new(program);
        cmd.args(&self.command[1..]).env_clear();
        for k in ["PATH", "HOME", "CPT_CONFIG_DIR", "CPT_STATE_DIR"] {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        // Its own process group, so whatever it starts ends with it, as soon as it ends.
        let bounds = crate::runtime::Bounds {
            stdin: crate::runtime::Stdin::Bytes(format!("{request}\n").into_bytes()),
            end_leftovers: true,
            grace: ANSWER_GRACE,
            ..crate::runtime::Bounds::new(Some(Duration::from_millis(self.timeout_ms)), MAX_ANSWER)
        };
        let ran = crate::runtime::run_bounded(cmd, bounds)?;
        if ran.timed_out {
            return Err(format!("no answer in {} ms", self.timeout_ms));
        }
        if !ran.output.status.success() {
            return Err(format!("it exited with {}", ran.output.status));
        }
        decision(&ran.output.stdout, ran.truncated.stdout)
    }
}

/// The gate's answer: `Ok(None)` allows, `Ok(Some(reason))` refuses, `Err` is no answer.
/// A cut answer is not read: its first part could read as a whole answer it did not give.
fn decision(out: &[u8], cut: bool) -> Result<Option<String>, String> {
    if cut {
        return Err(format!("its answer was cut: longer than {} KiB, or its output stayed open after it ended", MAX_ANSWER >> 10));
    }
    let v: Value = serde_json::from_slice(out.trim_ascii()).map_err(|e| format!("the answer is not JSON: {e}"))?;
    match v["decision"].as_str() {
        Some("allow") => Ok(None),
        Some("deny") => Ok(Some(v["reason"].as_str().unwrap_or("no reason given").to_owned())),
        _ => Err("the answer has no decision allow or deny".into()),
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
        (None, Some(c)) => Gate { command: Vec::new(), timeout_ms: five_seconds(), points: all_points(), cedar: Some(c), store: None },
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
    let optional: &[&str] = if point == "launch" { &["model", "effort", "role", "ref", "peer_of", "retention"] } else { &["role", "ref"] };
    if point == "launch" {
        if let Some(b) = request["routing"].as_bool() {
            ctx["routing"] = json!(b);
        }
    }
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
    // The request as recorded: without the grant (it is void once the gate answers anyway).
    let recorded = request.clone();
    let held = match store_grant(root, gate, &request) {
        Ok(h) => h,
        Err(e) => return refuse_unasked(root, &recorded, format!("the gate's store grant could not be given, so the call is refused: {e}")),
    };
    if let Some(h) = &held {
        let cpt = crate::boxed::exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        request["store"] = json!({ "ext": gate.store, "grant": h.token, "cpt": cpt });
    }
    let refused = gate.ask(&request);
    drop(held);
    let request = recorded;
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

/// The grant for this start of the gate, when it names a store and will be run.
fn store_grant(root: &Path, gate: &Gate, request: &Value) -> Result<Option<crate::store::Held>, String> {
    let Some(ext) = &gate.store else { return Ok(None) };
    if gate.command.is_empty() {
        return Ok(None);
    }
    let state = cpt_client::env::state_dir().ok_or("HOME is not set")?;
    let point = request["point"].as_str().unwrap_or_default();
    let until_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or_default() + u128::from(gate.timeout_ms);
    let g = crate::store::Grant {
        ext: ext.clone(),
        root: root.to_path_buf(),
        compartment: request["compartment"].as_str().unwrap_or_default().to_owned(),
        write: point == "launch",
        until_ms,
    };
    crate::store::grant(&state, &g).map(Some)
}

fn refuse_unasked(root: &Path, request: &Value, reason: String) -> Option<String> {
    let event = json!({
        "tool": "cpt gate", "access": "gate", "point": request["point"], "allowed": false,
        "run": request["run"], "session": request["compartment"], "compartment": request["compartment"],
        "asked": request["tool"], "ref": request["ref"], "task_sha256": request["task_sha256"], "request_sha256": crate::audit::sha256_hex(request.to_string().as_bytes()), "reason": reason,
    });
    // Refused either way; a refusal the log could not take is said, not dropped.
    match crate::audit::append(root, &event) {
        Ok(_) => Some(reason),
        Err(e) => {
            crate::diag::CPT.compartment(request["compartment"].as_str()).warn("gate.audit", format!("gate: a refusal is not in the audit log: {e}"));
            Some(format!("{reason} (this refusal is not in the audit log: {e})"))
        }
    }
}

// ---------------------------------------------------------------------------
// `cpt gate replay`: what the gate's policies would have decided about the
// connector calls that happened, before they are turned on.
// ---------------------------------------------------------------------------

/// One connector call as replayed: what it was and what the candidate policies say.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ReplayRow {
    pub seq: u64,
    pub time: String,
    pub run: String,
    pub connection: String,
    pub tool: String,
    /// What happened then.
    pub was_allowed: bool,
    /// What the candidate policies would have decided.
    pub now_allowed: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub by: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

#[derive(Default)]
struct RunState {
    llm: String,
    compartment: String,
    started: Option<i64>,
    reads: serde_json::Map<String, Value>,
    session_calls: u64,
    prior: std::collections::BTreeMap<(String, String), u64>,
    day: std::collections::BTreeMap<(String, String), u64>,
    events: std::collections::BTreeSet<String>,
}

/// Read the audit lines of `root` in order: the kept sealed segments, then the open one.
fn lines_in_order(root: &Path) -> Result<Vec<Value>, String> {
    let mut files = Vec::new();
    for s in crate::audit::seals(root)? {
        let p = crate::audit::segment_path(root, &s);
        if p.exists() {
            files.push(p);
        }
    }
    files.push(crate::audit::log_path(root));
    let mut out = Vec::new();
    for f in files {
        let text = match std::fs::read_to_string(&f) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("cannot read {}: {e}", f.display())),
        };
        for line in text.lines() {
            if let Ok(v) = serde_json::from_str(line) {
                out.push(v);
            }
        }
    }
    Ok(out)
}

/// Replay `cedar` (the candidate gate policies) over the connector calls recorded in
/// `root`'s audit log, at most `since_days` back. The temporal context of every call is
/// rebuilt exactly as the bridge saw it (the calls are replayed in order, and the counts
/// advance by what happened then), with one hole: the log keeps a hash of the arguments,
/// not the arguments, so `args_json` is empty here and a policy that reads it cannot be
/// replayed faithfully — `args_blind` in the report says so.
pub fn replay(root: &Path, cedar: &str, since_days: Option<i64>) -> Result<Value, String> {
    let f = crate::cedar::Forbids::parse(crate::cedar::Kind::Gate, cedar, "the candidate policies")?;
    let args_blind = cedar.contains("args_json");
    let cutoff = since_days.map(|d| crate::clock::now_unix() - d * 86_400);
    let mut runs: std::collections::BTreeMap<String, RunState> = Default::default();
    let mut rows: Vec<ReplayRow> = Vec::new();
    let mut evaluated = 0u64;
    let mut unchanged = 0u64;
    let today = crate::clock::date(crate::clock::now_unix());
    for line in lines_in_order(root)? {
        let time = line["time"].as_str().unwrap_or_default();
        let unix = crate::clock::parse(time).unwrap_or(0);
        if let Some(c) = cutoff {
            if unix < c {
                // Still learn what launches are, so later calls have their context.
                if line["access"] == "session" && line["event"] == "start" {
                    if let Some(run) = line["run"].as_str() {
                        runs.entry(run.into()).or_insert_with(|| RunState {
                            llm: line["llm"].as_str().unwrap_or_default().into(),
                            compartment: line["compartment"].as_str().unwrap_or_default().into(),
                            started: crate::clock::parse(time),
                            ..Default::default()
                        });
                    }
                }
                continue;
            }
        }
        if line["access"] == "session" && line["event"] == "start" {
            if let Some(run) = line["run"].as_str() {
                let reads = line["reads"].as_object().cloned().unwrap_or_default();
                runs.insert(
                    run.into(),
                    RunState {
                        llm: line["llm"].as_str().unwrap_or_default().into(),
                        compartment: line["compartment"].as_str().unwrap_or_default().into(),
                        started: crate::clock::parse(time),
                        reads,
                        ..Default::default()
                    },
                );
            }
            continue;
        }
        if line["access"] != "bridge" {
            continue;
        }
        let (run, connection, tool) =
            (line["run"].as_str().unwrap_or_default(), line["connection"].as_str().unwrap_or_default(), line["ctool"].as_str().unwrap_or_default());
        let was = line["allowed"] == true;
        let Some(state) = runs.get_mut(run) else {
            // A call whose launch is not in the kept log: no context to replay it with.
            continue;
        };
        let state = &*state;
        let minutes = state.started.map(|t| (unix - t).div_euclid(60)).unwrap_or(0);
        let ctx = json!({
            "run": run, "llm": state.llm, "connection": connection, "tool": tool,
            "args_json": "", "read_only": crate::connect::reads_tool(
                &[connection, connection.split(':').next().unwrap_or(connection)]
                    .iter()
                    .flat_map(|n| state.reads.get(*n).and_then(Value::as_array).cloned().unwrap_or_default())
                    .filter_map(|p| p.as_str().map(str::to_owned))
                    .collect::<Vec<_>>(),
                tool,
            ),
            "session_minutes": minutes, "session_calls": state.session_calls,
            "prior_same": state.prior.get(&(connection.into(), tool.into())).copied().unwrap_or(0),
            "day_same": state.day.get(&(connection.into(), tool.into())).copied().unwrap_or(0),
            "session_events": state.events.iter().cloned().collect::<Vec<_>>(),
        });
        let compartment = state.compartment.clone();
        let decision = f.check(("Cpt::Compartment", &compartment), "connect", ("Cpt::Compartment", &compartment), ctx);
        evaluated += 1;
        let now = match &decision {
            Ok(None) => true,
            Ok(Some(_)) => false,
            Err(_) => false, // a policy that cannot decide refuses
        };
        let state = runs.get_mut(run).expect("present");
        if was {
            state.session_calls += 1;
            *state.prior.entry((connection.into(), tool.into())).or_insert(0) += 1;
            state.events.insert(format!("{connection}:{tool}"));
            if crate::clock::date(unix) == today {
                *state.day.entry((connection.into(), tool.into())).or_insert(0) += 1;
            }
        }
        if now == was {
            unchanged += 1;
            continue;
        }
        let (by, reason) = match decision {
            Ok(Some(x)) => (x.by, x.reason),
            Ok(None) => (Vec::new(), String::new()),
            Err(e) => (Vec::new(), format!("the policy could not decide: {e}")),
        };
        rows.push(ReplayRow {
            seq: line["seq"].as_u64().unwrap_or_default(),
            time: time.into(),
            run: run.into(),
            connection: connection.into(),
            tool: tool.into(),
            was_allowed: was,
            now_allowed: now,
            by,
            reason,
        });
    }
    Ok(json!({
        "events": evaluated, "unchanged": unchanged, "changed": rows.len(), "args_blind": args_blind,
        "note": if args_blind {
            "the policies read args_json, which the log does not keep (only its hash): rows are replayed with it empty"
        } else {
            "replayed with the temporal context rebuilt as the bridge saw it"
        },
        "rows": rows,
    }))
}

#[cfg(test)]
mod cedar_tests {
    use super::*;

    #[test]
    fn a_refusal_the_log_cannot_record_stays_a_refusal_and_says_so() {
        let d = tempfile::tempdir().unwrap();
        let request = json!({ "point": "tool", "run": "r1", "compartment": "acme", "tool": "Bash" });
        assert_eq!(refuse_unasked(d.path(), &request, "no grant".into()).as_deref(), Some("no grant"));
        let line = &crate::audit::read(d.path(), None, None).unwrap()[0];
        assert_eq!((&line["allowed"], &line["reason"]), (&json!(false), &json!("no grant")));
        // The log cannot be written: a folder is where its file belongs.
        let log = crate::audit::log_path(d.path());
        std::fs::remove_file(&log).unwrap();
        std::fs::create_dir(&log).unwrap();
        let said = refuse_unasked(d.path(), &request, "no grant".into()).expect("still refused");
        assert!(said.starts_with("no grant (this refusal is not in the audit log: "), "{said}");
    }

    fn gate(policies: &str) -> Gate {
        Gate { command: Vec::new(), timeout_ms: 5000, points: all_points(), cedar: Some(policies.into()), store: None }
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
        let tool = |access: &str| {
            json!({ "point": "tool", "run": "r1", "compartment": "company-b", "llm": "claude", "tool": "Write",
                                          "reach": { "files": [{ "access": access, "path": "/t/company-b/work/final.md" }] } })
        };
        assert!(g.ask(&tool("write")).unwrap().contains("no writes under drafts/final"));
        assert_eq!(g.ask(&tool("read")), None);
        let launch =
            |model: Option<&str>| json!({ "point": "launch", "run": "r1", "compartment": "company-b", "llm": "claude", "agent": "claude", "model": model });
        assert!(g.ask(&launch(Some("claude-opus-5-5"))).unwrap().contains("no opus"));
        assert_eq!(g.ask(&launch(None)), None);
        // A broken request refuses rather than passes.
        assert!(g.ask(&json!({ "point": "tool" })).unwrap().contains("could not decide"));
    }

    #[test]
    fn a_cut_answer_is_never_read_as_the_gates_decision() {
        let allow = br#"{"decision":"allow"}"#;
        assert_eq!(decision(allow, false), Ok(None));
        // The first part of a longer answer can be a whole allow: cut, it is no answer.
        assert!(decision(allow, true).unwrap_err().contains("longer than"));
        assert_eq!(decision(br#"{"decision":"deny","reason":"no"}"#, false), Ok(Some("no".into())));
    }

    #[cfg(unix)]
    #[test]
    fn a_gate_that_answers_more_than_it_may_refuses() {
        let d = tempfile::tempdir().unwrap();
        let program = d.path().join("gate");
        // Its answer is not JSON (an allow, then more), but its first MAX_ANSWER bytes are a
        // whole allow: read cut, as before, it allowed.
        let allow = r#"{"decision":"allow"}"#;
        let pad = MAX_ANSWER - allow.len();
        std::fs::write(&program, format!("#!/bin/sh\ncat >/dev/null\nhead -c {pad} /dev/zero | tr '\\0' ' '\nprintf '%s' '{allow}'\nprintf 'and more'\n"))
            .unwrap();
        crate::platform::make_executable(&program).unwrap();
        let g = Gate { command: vec![program.display().to_string()], timeout_ms: 5000, points: all_points(), cedar: None, store: None };
        let r = g.ask(&json!({ "point": "tool" })).expect("a cut answer refuses");
        assert!(r.contains("longer than"), "{r}");
    }

    #[cfg(unix)]
    #[test]
    fn a_gate_runs_only_as_a_program_resolved_to_an_absolute_path() {
        let d = tempfile::tempdir().unwrap();
        let program = d.path().join("gate");
        std::fs::write(&program, "#!/bin/sh\ncat >/dev/null\necho '{\"decision\":\"allow\"}'\n").unwrap();
        let g = |command: &str| Gate { command: vec![command.to_owned()], timeout_ms: 5000, points: all_points(), cedar: None, store: None };
        let abs = program.display().to_string();
        // Not runnable (no execute bit): refused, not started through a shell's fallback.
        assert!(g(&abs).ask(&json!({ "point": "tool" })).unwrap().contains("execute bit"));
        crate::platform::make_executable(&program).unwrap();
        assert_eq!(g(&abs).ask(&json!({ "point": "tool" })), None);
        // The same file by a relative path, which leads to it from here: refused.
        let up: std::path::PathBuf = std::env::current_dir().unwrap().components().skip(1).map(|_| "..").collect();
        let relative = up.join(program.strip_prefix("/").unwrap());
        assert!(relative.is_file());
        let r = g(relative.to_str().unwrap()).ask(&json!({ "point": "tool" })).unwrap();
        assert!(r.contains("did not answer") && r.contains("relative path"), "{r}");
    }

    #[cfg(unix)]
    #[test]
    fn a_gate_reads_the_request_and_answers_within_its_time() {
        let d = tempfile::tempdir().unwrap();
        let program = d.path().join("gate");
        // Allows what it was asked about tools, and leaves a helper behind in its group.
        std::fs::write(
            &program,
            "#!/bin/sh\nread -r req\n(sleep 30) &\ncase $req in *'\"tool\"'*) echo '{\"decision\":\"allow\"}';; *) echo '{\"decision\":\"deny\",\"reason\":\"no\"}';; esac\n",
        )
        .unwrap();
        crate::platform::make_executable(&program).unwrap();
        let g = |timeout_ms| Gate { command: vec![program.display().to_string()], timeout_ms, points: all_points(), cedar: None, store: None };
        let started = std::time::Instant::now();
        assert_eq!(g(5000).ask(&json!({ "point": "tool" })), None);
        assert!(g(5000).ask(&json!({ "point": "launch" })).unwrap().contains("refused: no"));
        assert!(started.elapsed() < Duration::from_secs(4), "the helper it left did not hold the answer");
        std::fs::write(&program, "#!/bin/sh\nsleep 30\n").unwrap();
        let started = std::time::Instant::now();
        assert!(g(300).ask(&json!({ "point": "tool" })).unwrap().contains("no answer in 300 ms"));
        assert!(started.elapsed() < Duration::from_secs(4));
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
