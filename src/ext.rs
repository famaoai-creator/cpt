//! Extension points: where cpt is extended, what each extension may do, and how it is
//! trusted. One catalog ([`POINTS`]), one listing (`cpt ext list`), one check (`cpt ext check`).
//!
//! **The rule.** An extension may *narrow*, *observe*, *carry*, *compute* or *translate*;
//! it never *grants*. What a compartment's information may reach, and what is decided without
//! the person, comes only from files the person writes ([`Class::Grant`]: labels,
//! agreements, the autonomy policy). So adding an extension never widens anything by
//! itself: a connector is used only where a label allows it, a channel only carries what
//! an envelope holds and a decision released, a gate or pack can only refuse.
//!
//! **One contract shape.** Every extension that is a program or a module speaks JSON with a
//! versioned contract (`cpt.<kind>/<n>`, a schema in `schemas/` where cpt defines it), over
//! one of three transports: a WebAssembly module (ABI 1, no imports, pinned by sha256), a
//! program (one JSON request on stdin, one answer on stdout, a cleared environment), or a
//! protocol of its own that cpt speaks (MCP, an agent CLI).
//!
//! **Trust.** A WebAssembly module is loaded only with its sha256. A program may be pinned
//! (`sha256` beside its `command`); `cpt ext check` lists every one that is not, and refuses
//! a pin that does not match. Every use is in the audit log.
//!
//! **Adding a new kind.** A new extension point is added here first (its class, contract,
//! where it is declared, how it is trusted), with its schema in `schemas/` and a
//! conformance test (a fake of it, driven the way cpt drives the real one); `cpt ext list`
//! then shows it. A kind that would grant is not an extension: it belongs in a person's
//! file.

use serde::Serialize;
use serde_json::{json, Value};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Class {
    /// Written by the person: what is allowed at all. Not an extension.
    Grant,
    /// Can only refuse, or take away (a gate, a control pack, a role).
    Narrow,
    /// Reads what cpt records; changes nothing (audit follow, a program's `--ref`).
    Observe,
    /// Moves bytes cpt hands it to or from outside (connectors, channels, devices).
    Carry,
    /// Files in, files out, in a box (engines, tool runtimes).
    Compute,
    /// Turns cpt's plan into an agent's or a tool's terms (adapters, drivers): the one class
    /// whose mistake could open more than meant, so it is pinned and compared with the
    /// built-in (`cpt-eval`, tests/wasm_adapter.rs).
    Translate,
}

/// One extension point.
#[derive(Debug, Clone, Serialize)]
pub struct Point {
    pub kind: &'static str,
    pub class: Class,
    /// What it extends.
    pub extends: &'static str,
    /// Where it is declared.
    pub declared_in: &'static str,
    /// What it speaks.
    pub contract: &'static str,
    /// How cpt trusts it.
    pub trust: &'static str,
}

/// Every extension point of cpt (and the person's files that grant, for the whole picture).
pub const POINTS: &[Point] = &[
    Point { kind: "label", class: Class::Grant, extends: "what a compartment's information may reach: allow, roles, intake, recipes, channels", declared_in: "<compartment>/.label.toml", contract: "TOML, checked when read", trust: "the person's file" },
    Point { kind: "agreement", class: Class::Grant, extends: "what flows between compartments, tagged with its origin", declared_in: "<root>/agreements/", contract: "TOML, ratified", trust: "the person ratifies" },
    Point { kind: "autonomy", class: Class::Grant, extends: "what is decided without the person: rules, [[via]]", declared_in: "<config>/autonomy.toml, autonomy.cedar", contract: "TOML / Cedar (schemas/cpt-decisions.cedarschema)", trust: "the person's file; policy_sha256 on every decision" },
    Point { kind: "ledger", class: Class::Grant, extends: "what a decision needs: evidence or not, which evidence confirms, kinds, vias", declared_in: "<config>/ledger.toml", contract: "TOML ([compartment.<id>] per compartment)", trust: "the person's file; policy_sha256 on every decision recorded" },
    Point { kind: "models", class: Class::Observe, extends: "how much context each model takes (for cpt context)", declared_in: "<config>/models.toml", contract: "TOML [model.\"<id>\"] context, output", trust: "only how full a context is read; changes nothing" },
    Point { kind: "gate", class: Class::Narrow, extends: "an operator's yes/no before launches and calls", declared_in: "<config>/gate.toml, gate.cedar", contract: "cpt.gate/1 (schemas/cpt.gate-1.*), Cedar forbid", trust: "can only refuse; recorded in the launch" },
    Point { kind: "pack", class: Class::Narrow, extends: "a guideline's limits on delegated decisions", declared_in: "<config>/controls/<name>.toml|.cedar", contract: "Cedar forbid (schemas/cpt-decisions.cedarschema)", trust: "can only take away (proved: cpt autonomy verify --prove)" },
    Point { kind: "process", class: Class::Narrow, extends: "the shape a matter may take: states, edges and the cause each edge waits for", declared_in: "<config>/processes/<file>; [process.<name>] in a label, sha256 pinned", contract: "cpt.process/1 (cpt process check)", trust: "only narrows: cpt passes an edge on a cause it recorded; a declaration grants nothing" },
    Point { kind: "kit", class: Class::Narrow, extends: "a way of working, packaged (a software factory): processes, sources, and the grants it asks for", declared_in: "<dir>/kit.toml (cpt kit install); installed under <config>/kits/<name>/", contract: "cpt.kit/1, cpt.kit/2 with [requires] (cpt kit check)", trust: "installs only what narrows or computes (pinned, governed); what would grant it only requests: the person adopts it (cpt kit status)" },
    Point { kind: "filter", class: Class::Narrow, extends: "a look at what comes in and goes out, by content (secrets, personal data, injected instructions)", declared_in: "<config>/filters.toml [filter.<id>] (builtin: cpt's own checks)", contract: "cpt.filter/1 (a request file in; pass|flag|hold|refuse and findings on stdout)", trust: "sha256 pin, cpt's box, no network; can only flag, hold for the person or refuse; never rewrites content" },
    Point { kind: "judge", class: Class::Narrow, extends: "a typed judgment (bool, score, choice) a rule asks before deciding, beside its key roles", declared_in: "<config>/judges.toml [judge.<id>]; keys = [\"judge:<id>\"] in a rule", contract: "cpt.judgment/1", trust: "sha256 pin, cpt's box, no network; can only say not yet; every judgment recorded and compared with the person's later decisions" },
    Point { kind: "role", class: Class::Narrow, extends: "a narrower set for one kind of work", declared_in: "[role.<name>] in a label", contract: "TOML", trust: "only narrows the label" },
    Point { kind: "loop", class: Class::Observe, extends: "a program the OS runs again and again for one compartment (an extension's tick), and noticing when it stops", declared_in: "<config>/loops.toml [loop.<name>]", contract: "the program's own; run by cpt loop run (holds, one at a time, timeout, recorded)", trust: "the person's governed file; optional sha256 pin; the program acts only through cpt's commands; stops on a hold" },
    Point { kind: "update", class: Class::Observe, extends: "where a new build of cpt, of a kit's programs or of a tool comes from: its commit, base, checks, merge time, whether a later commit marks it bad", declared_in: "<config>/updates.toml [update.<name>] provenance", contract: "cpt.update-candidate/1 (schemas/cpt.update-candidate-1.schema.json)", trust: "sha256 pin, cleared environment; it only tells: cpt installs on a live update rule naming it, checks, and puts back" },
    Point { kind: "observer", class: Class::Observe, extends: "a program that follows what cpt records", declared_in: "the program's own", contract: "cpt audit follow (schemas/cpt.audit-follow-1), cpt.*/1 answers", trust: "reads; acts only through cpt's commands" },
    Point { kind: "connector", class: Class::Carry, extends: "an MCP server a session calls", declared_in: "<config>/connections.toml (kind = \"connector\"), reads = [...], effects = {...}", contract: "MCP", trust: "a label allows it; its reads are called freely; a write declared in effects passes cpt's one decision (inline, deferred or refused: cpt act); any other tool is refused at the bridge" },
    Point { kind: "bundle-put", class: Class::Carry, extends: "where a backup generation goes besides a plain folder (encrypted storage, a cloud bucket, a backup tool), and its removal there", declared_in: "<config>/backup.toml [put.<name>]; put = \"<name>\" in a label's [backup.<place>]", contract: "cpt.bundle-put/1 (schemas/cpt.bundle-put-1.schema.json): put, remove", trust: "sha256 pin required, cleared environment; carries a generation cpt made, decides nothing; a disposal's removal is recorded only once the worker confirms it" },
    Point { kind: "channel", class: Class::Carry, extends: "where words go out and come back (a webhook, a program; bundled: cpt-channel-<kind>, e.g. slack)", declared_in: "[channel.<name>] in a label; <config>/channels.toml [backend.<id>]", contract: "cpt.channel/1 (schemas/cpt.channel-1.schema.json)", trust: "carries envelopes cpt decided; program: cleared environment (token, env settings), sha256 pin" },
    Point { kind: "device", class: Class::Carry, extends: "input and lendable output devices", declared_in: "<config>/devices.toml [class.<name>] and [backend.<id>]", contract: "a command with {out} for capture or {file} for output", trust: "a label asks for the device; the person lends it" },
    Point { kind: "intake", class: Class::Carry, extends: "what comes into a compartment (pull, drop, routed, device)", declared_in: "[intake.<name>] in a label", contract: "TOML; pull: read-only connector tools", trust: "the receiving compartment's label" },
    Point { kind: "engine", class: Class::Compute, extends: "reading, listening, speaking, making images, video, music", declared_in: "<config>/connections.toml (kind = \"engine\")", contract: "a command with {in}/{out}/{tmp}", trust: "runs in a box; the data's label allows it; its program's sha256 logged" },
    Point { kind: "source", class: Class::Compute, extends: "a program that observes facts for matters (a CI's checks, a test run)", declared_in: "<config>/sources.toml [source.<id>]", contract: "cpt.fact/1 (a request file in, facts on stdout)", trust: "sha256 pin; runs in cpt's box, reaching only its hosts through the egress door; facts recorded as observed or computed" },
    Point { kind: "tool-runtime", class: Class::Compute, extends: "a program engines use (ffmpeg, whisper)", declared_in: "<config>/tool-runtimes/<id>.json", contract: "descriptor (version, per-OS artifacts)", trust: "artifact sha256, signer; installed by the person" },
    Point { kind: "proof-solver", class: Class::Compute, extends: "the process that answers Cedar proof queries", declared_in: "<config>/proof-solvers.toml [solvers.<name>]", contract: "interactive SMT-LIB 2 on stdin/stdout", trust: "the person accepts the exact configuration; the trusted process supplies proof verdicts outside sessions" },
    Point { kind: "adapter", class: Class::Translate, extends: "a new agent CLI", declared_in: "<config>/connections.toml adapter, adapter_sha256", contract: "WebAssembly ABI 1 (crates/cpt-adapter: describe, launch, classify, render, ask, usage)", trust: "sha256 pin, no imports, fuel; compared with the built-in" },
    Point { kind: "driver", class: Class::Translate, extends: "how an engine's tool is called and its output read", declared_in: "<config>/connections.toml driver, driver_sha256", contract: "WebAssembly ABI 1 (crates/cpt-adapter driver: describe, plan, read)", trust: "sha256 pin; every planned step checked by cpt" },
    Point { kind: "client", class: Class::Grant, extends: "a program built on cpt (projects/*): the scopes it keeps state for, whether it is a surface, its own settings", declared_in: "<config>/ext/<name>.toml ([cpt] scopes, surface)", contract: "cpt CLI + cpt.*/1 JSON (crates/cpt-client); cpt settings <name>", trust: "the person registers it; it acts only through cpt's commands" },
    Point { kind: "store", class: Class::Carry, extends: "where a client's state is kept (SQLite built in; PostgreSQL / Aurora in the contract)", declared_in: "<config>/store.toml (backend)", contract: "cpt.store/1 (schemas/cpt.store-1.schema.json)", trust: "a key-value table per client and scope, its SQL cpt's own; writes audited" },
    Point { kind: "surface", class: Class::Carry, extends: "where the person sees and answers questions (a TUI, a web page, a bot)", declared_in: "[cpt] surface = true in <config>/ext/<name>.toml", contract: "cpt.dialog/1 pending, answer (schemas/cpt.dialog-1.schema.json)", trust: "carries answers to extensions' questions of its scopes only; never decisions, person_only or another compartment's information" },
    Point { kind: "recipe", class: Class::Grant, extends: "what is done with what comes in", declared_in: "[recipe.<name>] in a label", contract: "TOML, versioned (version = n)", trust: "the person's label" },
];

/// What is installed: every extension the operator's files declare, with its pin.
pub fn installed(config: &Path) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let conns = crate::connect::Connections::load(config)?;
    for (name, k) in &conns.defs {
        match k {
            crate::connect::Kind::Llm { wasm: Some(w), .. } => {
                out.push(json!({ "kind": "adapter", "id": name, "file": w.path, "sha256": w.sha256, "pinned": true }));
            }
            crate::connect::Kind::Connector(def) => {
                let reads = conns.reads.get(name).cloned().unwrap_or_default();
                out.push(json!({ "kind": "connector", "id": name, "command": def.get("command"), "url": def.get("url"), "reads": reads, "pinned": false }));
            }
            crate::connect::Kind::Engine(e) => {
                let command_pin = e.generation_registration.as_ref().and_then(|record| record.command_sha256.as_deref());
                out.push(json!({ "kind": "engine", "id": name, "verb": format!("{:?}", e.verb).to_lowercase(), "command": e.command, "pinned": command_pin.is_some() || e.driver_sha256.is_some(), "sha256": command_pin }));
                if let Some(d) = &e.driver {
                    out.push(
                        json!({ "kind": "driver", "id": format!("{name}/driver"), "file": d, "sha256": e.driver_sha256, "pinned": e.driver_sha256.is_some() }),
                    );
                }
            }
            _ => {}
        }
    }
    for (id, p) in crate::channel::Programs::load(config)?.backend {
        // No command: the program bundled with cpt for this id.
        let command = if p.command.is_empty() { crate::channel::bundled(&id).map(|c| vec![c]).unwrap_or_default() } else { p.command };
        out.push(json!({ "kind": "channel", "id": id, "command": command, "sha256": p.sha256, "pinned": p.sha256.is_some() }));
    }
    for (id, w) in crate::backup::workers(config)? {
        out.push(json!({ "kind": "bundle-put", "id": id, "command": w.command, "sha256": w.sha256, "pinned": true }));
    }
    let devices = crate::seam::Config::load(Some(config))?;
    if let Some(audio) = devices.media {
        out.push(json!({ "kind": "driver", "id": "media", "file": audio.driver, "sha256": audio.sha256, "pinned": true }));
    }
    for b in devices.backends {
        if let crate::seam::How::Command { command, .. } = &b.how {
            out.push(json!({ "kind": "device", "id": b.id, "device": b.device, "command": command, "pinned": false }));
        }
    }
    if let Some(g) = crate::gate::load(config)? {
        if !g.command.is_empty() {
            out.push(json!({ "kind": "gate", "id": "gate", "command": g.command, "pinned": false }));
        }
        if g.cedar.is_some() {
            out.push(json!({ "kind": "gate", "id": "gate.cedar", "file": crate::gate::CEDAR_FILE, "pinned": false }));
        }
    }
    if let Ok(rd) = std::fs::read_dir(config.join("controls")) {
        let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for n in names {
            out.push(json!({ "kind": "pack", "id": n, "file": format!("controls/{n}") }));
        }
    }
    if let Ok(rd) = std::fs::read_dir(config.join(crate::runtime::DIR)) {
        let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".json")).collect();
        names.sort();
        for n in names {
            out.push(json!({ "kind": "tool-runtime", "id": n.trim_end_matches(".json"), "file": format!("{}/{n}", crate::runtime::DIR) }));
        }
    }
    for r in crate::store::all_registered(config)? {
        out.push(
            json!({ "kind": "client", "id": r.name, "file": format!("{}/{}.toml", crate::store::EXT_DIR, r.name), "scopes": r.scopes, "surface": r.surface }),
        );
    }
    out.push(json!({ "kind": "store", "id": "store", "backend": crate::store::dialect(config)?.word(), "file": crate::store::FILE }));
    for x in &mut out {
        let class = POINTS.iter().find(|p| p.kind == x["kind"]).map(|p| p.class);
        x["class"] = json!(class);
    }
    Ok(out)
}

/// What is wrong with the installed extensions (a pin that does not match: they are not
/// used) and what is only worth knowing (programs without a pin).
pub fn check(config: &Path) -> Result<(Vec<String>, Vec<String>), String> {
    let (mut wrong, mut unpinned) = (Vec::new(), Vec::new());
    for x in installed(config)? {
        let (kind, id) = (x["kind"].as_str().unwrap_or_default(), x["id"].as_str().unwrap_or_default());
        if x["pinned"] == false && x.get("command").is_some_and(|c| !c.is_null()) {
            unpinned.push(format!("{kind} '{id}': its program is not pinned (anyone who can change it changes what cpt runs)"));
        }
        if matches!(kind, "channel" | "engine" | "bundle-put") {
            if let (Some(sha), Some(prog)) = (x["sha256"].as_str(), x["command"][0].as_str()) {
                if let Err(e) = pin_holds(prog, sha) {
                    wrong.push(format!("{kind} '{id}': {e}"));
                }
            }
        }
        if let (Some(f), Some(sha)) = (x["file"].as_str(), x["sha256"].as_str()) {
            let p = config.join(f);
            match crate::runtime::sha256_file(&p) {
                Ok(h) if h.eq_ignore_ascii_case(sha) => {}
                Ok(h) => wrong.push(format!("{kind} '{id}': {} is {h}, pinned {sha}", p.display())),
                Err(e) => wrong.push(format!("{kind} '{id}': {e}")),
            }
        }
    }
    Ok((wrong, unpinned))
}

/// Whether the program `prog` (a path, or a name found on PATH) is the one pinned.
pub fn pin_holds(prog: &str, sha256: &str) -> Result<(), String> {
    let p = if prog.contains(std::path::MAIN_SEPARATOR) || prog.contains('/') {
        std::path::PathBuf::from(prog)
    } else {
        crate::platform::Facts::host().find(prog).ok_or_else(|| format!("{prog} is not found ({})", cpt_client::platform::SEARCHED))?
    };
    let h = crate::runtime::sha256_file(&p)?;
    if h.eq_ignore_ascii_case(sha256) {
        Ok(())
    } else {
        Err(format!("{} is {h}, pinned {sha256}: not run", p.display()))
    }
}

/// Whether setting variable `k` could make a program load other code than its own (as
/// engine steps may not set them either).
pub fn loads_code(k: &str) -> bool {
    let up = k.to_ascii_uppercase();
    up == "PATH" || up == "PYTHONPATH" || up.starts_with("LD_") || up.starts_with("DYLD_") || up.starts_with("CPT_") || up.starts_with("XDG_")
}

/// An operator's program's environment: cleared, then only what a program needs to run
/// (not the person's other tokens or keys). Its own settings are set on top by the caller.
pub fn program_env(c: &mut std::process::Command) {
    c.env_clear();
    for k in ["PATH", "HOME", "LANG", "TMPDIR", "SystemRoot"] {
        if let Some(v) = std::env::var_os(k) {
            c.env(k, v);
        }
    }
}

// ---- governance: the operator's files, as the person accepted them ----
//
// Adding or changing an extension is changing one of the operator's files below. cpt
// keeps the sha256 of each as the person last accepted them (`cpt ext accept`, at a
// terminal). When they differ, the change is written in the audit log (once), and cpt does
// not run anything on its own (a schedule, a watch, a program, a session's `cpt ask`) until
// the person accepts it; the person at a terminal goes on, told so. The first time cpt sees
// them, it takes them as they are ("first use", in the log).

/// The files that declare extensions (relative to cpt's config folder); `controls/` and
/// `tool-runtimes/` are taken whole.
pub const GOVERNED: &[&str] = &[
    "connections.toml",
    "channels.toml",
    "devices.toml",
    "gate.toml",
    "gate.cedar",
    "box.toml",
    "budgets.toml",
    "ledger.toml",
    "models.toml",
    "store.toml",
    "controls/",
    "tool-runtimes/",
    "sources.toml",
    "processes/",
    "kits/",
    "filters.toml",
    "loops.toml",
    "judges.toml",
    crate::backup::CONFIG_FILE,
    crate::analyze::SOLVERS_FILE,
    "ext/",
    "generation-extensions/",
    crate::update::FILE,
];

/// The operator's files that declare limits (the gate, control packs) or grants
/// (extension registrations), and what an update installs and how it is checked: a program
/// may write them through `cpt config put`, but only the person accepts a change to them. A
/// rule that accepted them could accept the change that lifts its own limit.
pub const PERSONS_TO_ACCEPT: &[&str] = &["gate.toml", "gate.cedar", "controls/", "ext/", crate::analyze::SOLVERS_FILE, crate::update::FILE];

/// Whether `file` is one of `files` (a name, or a folder written with a trailing `/`).
pub fn file_in(files: &[String], file: &str) -> bool {
    files.iter().any(|f| match f.strip_suffix('/') {
        Some(dir) => file.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/') && rest.len() > 1),
        None => f == file,
    })
}

/// Whether a `config` rule may accept changes to `file` (a name or a folder with `/`):
/// one of the governed files, not one the person accepts ([`PERSONS_TO_ACCEPT`]).
pub fn rule_may_accept(file: &str) -> Result<(), String> {
    let governed = GOVERNED.iter().any(|g| *g == file || g.strip_suffix('/').is_some_and(|d| file.strip_prefix(d).is_some_and(|r| r.starts_with('/'))));
    if !governed {
        return Err(format!("{file:?} is not one of the operator's files (cpt ext files lists them)"));
    }
    let persons: Vec<String> = PERSONS_TO_ACCEPT.iter().map(|s| s.to_string()).collect();
    let overlaps = file_in(&persons, file) || persons.iter().any(|p| p == file || (file.ends_with('/') && p.starts_with(file)));
    if overlaps {
        return Err(format!("{file:?} declares limits or grants (gate, controls, ext): the person accepts a change to it"));
    }
    Ok(())
}

const ACCEPTED: &str = "ext/accepted.json";
const NOTICED: &str = "ext/noticed";

/// The sha256 of every governed file there is.
pub fn fingerprint(config: &Path) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    for g in GOVERNED {
        if let Some(dir) = g.strip_suffix('/') {
            // Folders inside count too (an installed kit's programs), a few levels deep;
            // a link to a folder is not walked (a link to a file is hashed, as before).
            let mut todo = vec![(config.join(dir), dir.to_owned(), 0)];
            while let Some((d, rel, depth)) = todo.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let n = e.file_name().to_string_lossy().into_owned();
                    let Ok(t) = e.file_type() else { continue };
                    if t.is_dir() && depth < 4 {
                        todo.push((e.path(), format!("{rel}/{n}"), depth + 1));
                        continue;
                    }
                    if dir == crate::generation_registry::DIR && !n.ends_with(".json") {
                        continue;
                    }
                    if !t.is_dir() {
                        if let Ok(h) = crate::runtime::sha256_file(&e.path()) {
                            out.insert(format!("{rel}/{n}"), h);
                        }
                    }
                }
            }
        } else if let Ok(h) = crate::runtime::sha256_file(&config.join(g)) {
            out.insert((*g).to_owned(), h);
        }
    }
    out
}

/// A registration (`<config>/ext/<name>.toml`), as it was read for this use: what runs on its
/// own uses it only as the person accepted it (its sha256), so a change made after cpt compared
/// the operator's files at the command's start is not used either. The person at a terminal
/// goes on, as with [`require`].
pub fn registration_accepted(state: &Path, reg: &crate::store::Registered, person: bool) -> Result<(), crate::CptError> {
    if person {
        return Ok(());
    }
    require_accepted_file(state, &format!("{}/{}.toml", crate::store::EXT_DIR, reg.name), &reg.sha256)
}

/// A registered extension may run only with the exact manifest the operator accepted.
pub fn require_accepted_file(state: &Path, relative: &str, expected: &str) -> Result<(), crate::CptError> {
    let accepted = std::fs::read(state.join(ACCEPTED)).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    if accepted.as_ref().and_then(|value| value["files"][relative].as_str()) != Some(expected) {
        return Err(crate::CptError::refused(format!("{relative}: manifest is pending approval; run cpt ext accept from an operator terminal")));
    }
    Ok(())
}

fn digest(f: &std::collections::BTreeMap<String, String>) -> String {
    crate::audit::sha256_hex(serde_json::to_string(f).unwrap_or_default().as_bytes())
}

/// How the operator's files stand against what the person accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Standing {
    /// Identity of this check, including edits that leave the same paths changed.
    #[serde(skip)]
    pub fingerprint: String,
    pub accepted: bool,
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    /// Who accepted them last, and when.
    pub by: Option<String>,
    pub at: Option<String>,
}

/// Compare; the first time, take them as they are. A change is logged once.
pub fn standing(root: Option<&Path>, config: &Path, state: &Path) -> Result<Standing, String> {
    let mut now = fingerprint(config);
    let fingerprint = digest(&now);
    let path = state.join(ACCEPTED);
    let Ok(bytes) = std::fs::read(&path) else {
        // A solver controls proof verdicts and must be explicitly accepted by the operator.
        let added = now.remove(crate::analyze::SOLVERS_FILE).map(|_| crate::analyze::SOLVERS_FILE.into()).into_iter().collect::<Vec<_>>();
        record(root, state, &now, "first use")?;
        return Ok(Standing { fingerprint, accepted: added.is_empty(), added, changed: vec![], removed: vec![], by: Some("first use".into()), at: None });
    };
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let was: std::collections::BTreeMap<String, String> = serde_json::from_value(v["files"].clone()).unwrap_or_default();
    let added: Vec<String> = now.keys().filter(|k| !was.contains_key(*k)).cloned().collect();
    let removed: Vec<String> = was.keys().filter(|k| !now.contains_key(*k)).cloned().collect();
    let changed: Vec<String> = now.iter().filter(|(k, h)| was.get(*k).is_some_and(|w| w != *h)).map(|(k, _)| k.clone()).collect();
    let accepted = added.is_empty() && removed.is_empty() && changed.is_empty();
    if !accepted {
        let d = &fingerprint;
        let noticed = state.join(NOTICED);
        if std::fs::read_to_string(&noticed).ok().as_deref() != Some(d.as_str()) {
            if let Some(root) = root.filter(|r| r.join(crate::audit::AUDIT_DIR).is_dir()) {
                crate::audit::append(
                    root,
                    &json!({ "tool": "cpt ext", "access": "ext", "allowed": false, "event": "extensions-changed", "added": added, "changed": changed,
                             "removed": removed, "files_sha256": d, "by": "cpt" }),
                )?;
            }
            crate::platform::create_private_dir(&state.join("ext")).map_err(|e| format!("{}: {e}", state.join("ext").display()))?;
            std::fs::write(&noticed, d).map_err(|e| format!("{}: {e}", noticed.display()))?;
        }
    }
    Ok(Standing { fingerprint, accepted, added, changed, removed, by: v["by"].as_str().map(str::to_owned), at: v["at"].as_str().map(str::to_owned) })
}

/// The operator's files one by one: each that is there, and the single files that are not
/// (so a person may write one), with whether it changed since the person accepted them.
pub fn files(config: &Path, state: &Path) -> Vec<Value> {
    let now = fingerprint(config);
    let was: std::collections::BTreeMap<String, String> = std::fs::read(state.join(ACCEPTED))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| serde_json::from_value(v["files"].clone()).ok())
        .unwrap_or_default();
    let mut out = Vec::new();
    for (k, h) in &now {
        let st = match was.get(k) {
            None => "added",
            Some(w) if w != h => "changed",
            Some(_) => "accepted",
        };
        out.push(json!({ "file": k, "path": config.join(k), "sha256": h, "state": st }));
    }
    for k in was.keys().filter(|k| !now.contains_key(*k)) {
        out.push(json!({ "file": k, "path": config.join(k), "sha256": null, "state": "removed" }));
    }
    for g in GOVERNED.iter().filter(|g| !g.ends_with('/') && !now.contains_key(**g) && !was.contains_key(**g)) {
        out.push(json!({ "file": g, "path": config.join(g), "sha256": null, "state": "absent" }));
    }
    out.sort_by(|a, b| a["file"].as_str().cmp(&b["file"].as_str()));
    out
}

fn record(root: Option<&Path>, state: &Path, files: &std::collections::BTreeMap<String, String>, by: &str) -> Result<(), String> {
    let d = digest(files);
    if let Some(root) = root.filter(|r| r.join(crate::audit::AUDIT_DIR).is_dir() || by != "first use") {
        crate::audit::append(
            root,
            &json!({ "tool": "cpt ext", "access": "ext", "allowed": true, "event": "extensions-accepted", "files": files, "files_sha256": d, "by": by }),
        )?;
    }
    crate::channel::write_json(
        &state.join(ACCEPTED),
        &json!({ "files": files, "files_sha256": d, "by": by, "at": crate::clock::rfc3339(crate::clock::now_unix()) }),
    )
}

/// The person accepts the operator's files as they are now (`cpt ext accept`).
pub fn accept(root: Option<&Path>, config: &Path, state: &Path, by: &str) -> Result<Standing, String> {
    let before = standing(root, config, state)?;
    record(root, state, &fingerprint(config), by)?;
    Ok(before)
}

/// The person accepts one operator's file (`relative`, e.g. `ext/media.toml`) as it
/// is now, and nothing else: what `cpt ext accept` records for that file. Other files keep
/// the standing they had (a change the person has not looked at stays unaccepted). Used when
/// the person applies a proposed extension grant (`cpt ext propose`): `expected` is the sha256
/// of what the person applied; a file that is not that (changed after it was written) is not
/// accepted.
pub fn accept_file(root: Option<&Path>, config: &Path, state: &Path, relative: &str, expected: &str, by: &str, proposal: &str) -> Result<String, String> {
    // The first time, everything else is taken as it is, as `standing` does.
    standing(root, config, state)?;
    let path = state.join(ACCEPTED);
    let v: Value = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| format!("{}: cannot be read", path.display()))?;
    let mut files: std::collections::BTreeMap<String, String> = serde_json::from_value(v["files"].clone()).unwrap_or_default();
    let h = crate::runtime::sha256_file(&config.join(relative))?;
    if !h.eq_ignore_ascii_case(expected) {
        return Err(format!("{relative} changed after it was written (sha256 {h}, applied {expected}): not accepted; look at it and run cpt ext accept"));
    }
    files.insert(relative.to_owned(), h.clone());
    let d = digest(&files);
    if let Some(root) = root {
        crate::audit::append(
            root,
            &json!({ "tool": "cpt ext", "access": "ext", "allowed": true, "event": "extensions-accepted", "files": { relative: &h }, "files_sha256": d, "proposal": proposal, "by": by }),
        )?;
    }
    crate::channel::write_json(&path, &json!({ "files": files, "files_sha256": d, "by": by, "at": crate::clock::rfc3339(crate::clock::now_unix()) }))?;
    Ok(h)
}

/// The operator's files at `prefix` (a file, or a folder and what is in it), accepted as they
/// are now by `by`, and nothing else: what an update installed there (`proposal`: which).
/// One gone is no longer accepted. The files' new sha256, by path.
pub fn accept_under(
    root: Option<&Path>,
    config: &Path,
    state: &Path,
    prefix: &str,
    by: &str,
    proposal: &str,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    standing(root, config, state)?;
    let path = state.join(ACCEPTED);
    let v: Value = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| format!("{}: cannot be read", path.display()))?;
    let mut files: std::collections::BTreeMap<String, String> = serde_json::from_value(v["files"].clone()).unwrap_or_default();
    let under = |k: &str| k == prefix || k.starts_with(&format!("{prefix}/"));
    files.retain(|k, _| !under(k));
    let now: std::collections::BTreeMap<String, String> = fingerprint(config).into_iter().filter(|(k, _)| under(k)).collect();
    files.extend(now.clone());
    let d = digest(&files);
    if let Some(root) = root {
        crate::audit::append(
            root,
            &json!({ "tool": "cpt ext", "access": "ext", "allowed": true, "event": "extensions-accepted", "files": now, "under": prefix, "files_sha256": d, "proposal": proposal, "by": by }),
        )?;
    }
    crate::channel::write_json(&path, &json!({ "files": files, "files_sha256": d, "by": by, "at": crate::clock::rfc3339(crate::clock::now_unix()) }))?;
    Ok(now)
}

/// Whether what runs now may use the operator's files: always for the person at a
/// terminal; otherwise only as accepted.
pub fn require(root: Option<&Path>, config: &Path, state: &Path, person: bool) -> Result<Option<Standing>, crate::CptError> {
    let s = standing(root, config, state)?;
    if s.accepted {
        return Ok(None);
    }
    let what: Vec<String> = s
        .added
        .iter()
        .map(|x| format!("{x} (new)"))
        .chain(s.changed.iter().map(|x| format!("{x} (changed)")))
        .chain(s.removed.iter().map(|x| format!("{x} (removed)")))
        .collect();
    if person {
        return Ok(Some(s));
    }
    Err(crate::CptError::refused(format!(
        "the operator's files changed since the person accepted them ({}): nothing runs on its own until the person looks and runs cpt ext accept",
        what.join(", ")
    )))
}

// ---- the operator's files, written through cpt (`cpt config get|put`) ----
//
// A program built on cpt (a console) changes the operator's files through cpt, never by
// writing cpt's folder itself: cpt checks the path is one of the governed files, checks the
// text with the parser cpt reads that file with, and writes it whole. What is written waits
// for the person's `cpt ext accept`, as any change of these files does.

/// The largest text `cpt config put` writes.
pub const MAX_CONFIG_TEXT: usize = 1 << 20;

/// `file` (relative to the config folder) as one of the operator's governed files: a file
/// [`GOVERNED`] names, or a file in one of its folders. Never a link, never outside.
pub fn governed_path(config: &Path, file: &str) -> Result<std::path::PathBuf, crate::CptError> {
    let refused = |why: &str| crate::CptError::refused(format!("{file:?} is not one of the operator's files cpt config writes: {why}"));
    let simple = |n: &str| !n.is_empty() && !n.starts_with('.') && n.len() <= 128 && n.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let parts: Vec<&str> = file.split('/').collect();
    if file.len() > 512 || parts.len() > 5 || !parts.iter().all(|p| simple(p)) {
        return Err(refused("a path relative to the config folder, of plain names (no '..', no leading '/' or '.')"));
    }
    let listed = GOVERNED.iter().any(|g| match g.strip_suffix('/') {
        Some(dir) => parts.len() >= 2 && parts[0] == dir,
        None => *g == file,
    });
    if !listed || file == NOTICED || file == ACCEPTED {
        return Err(refused("it is not governed (cpt ext files lists them)"));
    }
    // No link on the way: a link could take the write out of the config folder.
    let mut at = config.to_path_buf();
    for p in &parts {
        at.push(p);
        if std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(refused(&format!("{} is a link", at.display())));
        }
    }
    Ok(at)
}

pub fn config_lock(state: &Path) -> Result<crate::platform::Locked, String> {
    std::fs::create_dir_all(state).map_err(|e| format!("{}: {e}", state.display()))?;
    crate::platform::lock_file(&state.join("config-put.lock"))
}

/// The gate's answer at its `config` point for a write of `file`: `Some(reason)` when a
/// forbid of `<config>/gate.cedar` stops it. A gate.cedar cpt cannot read refuses.
pub(crate) fn config_forbidden(config: &Path, file: &str, by: &str, exists: bool, was_sha256: &str, sha256: &str) -> Result<Option<String>, crate::CptError> {
    let path = config.join(crate::gate::CEDAR_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(crate::CptError::gate(format!("{}: {e}: nothing is written while the gate cannot be read", path.display()))),
    };
    let f = crate::cedar::Forbids::parse(crate::cedar::Kind::Gate, &text, &path.display().to_string())
        .map_err(|e| crate::CptError::gate(format!("{e}: nothing is written while the gate cannot be read")))?;
    let ctx = json!({ "run": "", "llm": "", "file": file, "by": by, "exists": exists, "was_sha256": was_sha256, "sha256": sha256 });
    Ok(f.check(("Cpt::Operator", "config"), "config", ("Cpt::Operator", "config"), ctx)?.map(|x| x.reason))
}

/// Check `text` as cpt reads `file`: the file's own parser where cpt has one, else its form
/// (TOML, JSON, UTF-8 text).
pub fn check_config_text(file: &str, text: &str) -> Result<(), String> {
    match file {
        crate::connect::CONNECTIONS_FILE => crate::connect::Connections::parse(text).map(|_| ()).map_err(String::from),
        crate::channel::CHANNELS_FILE => crate::channel::Programs::parse(text).map(|_| ()),
        crate::context::LIMITS_FILE => crate::context::Limits::parse(text).map(|_| ()),
        crate::gate::CEDAR_FILE => crate::cedar::Forbids::parse(crate::cedar::Kind::Gate, text, file).map(|_| ()),
        crate::analyze::SOLVERS_FILE => crate::analyze::check_solver_config(text),
        crate::backup::CONFIG_FILE => crate::backup::check_config(text),
        _ => match file.strip_prefix(&format!("{}/", crate::store::EXT_DIR)).and_then(|n| n.strip_suffix(".toml")).filter(|n| !n.contains('/')) {
            Some(name) => crate::store::parse_registration(name, text.as_bytes(), file.into()).map(|_| ()),
            None if file.ends_with(".toml") => toml::from_str::<toml::Table>(text).map(|_| ()).map_err(|e| e.to_string()),
            None if file.ends_with(".json") => serde_json::from_str::<Value>(text).map(|_| ()).map_err(|e| e.to_string()),
            None => Ok(()),
        },
    }
}

/// One operator's file as it is (`cpt config get`): its text, or that there is none.
pub fn config_get(config: &Path, file: &str) -> Result<Value, crate::CptError> {
    let p = governed_path(config, file)?;
    // Bounded as it is read: a file grown past the limit is not read whole first.
    match cpt_client::files::read_text_at_most(&p, MAX_CONFIG_TEXT as u64) {
        Ok(text) => Ok(json!({ "file": file, "path": p, "exists": true, "sha256": crate::audit::sha256_hex(text.as_bytes()), "text": text })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({ "file": file, "path": p, "exists": false, "sha256": null, "text": null })),
        Err(e) if cpt_client::files::too_large(&e).is_some() => Err(format!("{}: larger than 1 MiB", p.display()).into()),
        Err(e) => Err(e.to_string().into()),
    }
}

/// Write one operator's file whole (`cpt config put`), after checking it as cpt reads it.
/// `if_sha256` (when given) is the sha256 the file must have now (`""` for no file), so two
/// writers do not lose each other's change. The file then waits for `cpt ext accept`.
pub fn config_put(
    root: Option<&Path>,
    config: &Path,
    state: &Path,
    file: &str,
    text: &str,
    if_sha256: Option<&str>,
    by: &str,
) -> Result<Value, crate::CptError> {
    let p = governed_path(config, file)?;
    if text.len() > MAX_CONFIG_TEXT {
        return Err(crate::CptError::usage(format!("{file}: larger than 1 MiB")));
    }
    check_config_text(file, text).map_err(|e| crate::CptError::usage(format!("{file}: not written, cpt would not read it: {e}")))?;
    // One writer at a time from the check to the rename: two with the same `if_sha256`
    // would both pass the check otherwise, and the later rename would drop the earlier change.
    let _lock = config_lock(state)?;
    // A write queued before detach must not recreate the private folder.
    let mut parts = file.split('/');
    if let (Some(crate::kit::DIR), Some(name)) = (parts.next(), parts.next()) {
        crate::kit::check_install(config, name).map_err(crate::CptError::refused)?;
    }
    let was = match std::fs::read(&p) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", p.display()).into()),
    };
    let was_sha = was.as_deref().map(crate::audit::sha256_hex).unwrap_or_default();
    let sha256 = crate::audit::sha256_hex(text.as_bytes());
    // What the operator declared programs may not change: the gate's `config` point, with
    // the gate.cedar there is now (a write cannot lift the forbid that stops it).
    if let Some(reason) = config_forbidden(config, file, by, was.is_some(), &was_sha, &sha256)? {
        if let Some(root) = root {
            crate::audit::append(
                root,
                &json!({ "tool": "cpt config", "access": "ext", "allowed": false, "event": "config-refused", "file": file, "was_sha256": was_sha, "sha256": sha256, "by": by, "reason": reason }),
            )?;
        }
        return Err(crate::CptError::gate(format!("{file}: not written: the gate forbids it ({reason})")));
    }
    if let Some(want) = if_sha256 {
        let now = was_sha.clone();
        if !now.eq_ignore_ascii_case(want) {
            return Err(crate::CptError::refused(format!(
                "{file} changed since it was read (sha256 {}): not written; read it again",
                if now.is_empty() { "none" } else { &now }
            )));
        }
    }
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    // A program (kits/<k>/bin/...) keeps the mode it had: the new text is written 0600.
    let mode = was.as_ref().and_then(|_| std::fs::metadata(&p).ok()).map(|m| m.permissions());
    crate::intake::write_new(&p, text.as_bytes())?;
    if let Some(m) = mode {
        std::fs::set_permissions(&p, m).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    // Who changed which file, from what to what: in the log as every change of cpt's is.
    if let Some(root) = root {
        crate::audit::append(
            root,
            &json!({ "tool": "cpt config", "access": "ext", "allowed": true, "event": "config-written", "file": file, "was_sha256": was_sha, "sha256": sha256, "by": by }),
        )?;
    }
    let state_word =
        files(config, state).into_iter().find(|f| f["file"] == file).and_then(|f| f["state"].as_str().map(str::to_owned)).unwrap_or_else(|| "added".into());
    Ok(json!({ "file": file, "path": p, "sha256": sha256, "state": state_word, "written": true }))
}

#[cfg(test)]
mod config_tests {
    use super::*;

    #[test]
    fn only_governed_files_inside_the_config_folder_are_written() {
        let d = tempfile::tempdir().unwrap();
        for bad in ["../x.toml", "/etc/passwd", "labels.toml", "ext/../connections.toml", ".hidden", "ext/.x.toml", "ext/noticed", "", "controls"] {
            assert_eq!(governed_path(d.path(), bad).unwrap_err().kind, crate::ErrorKind::Refused, "{bad}");
        }
        for good in ["connections.toml", "models.toml", "ext/console.toml", "ext/console/panels/a.json", "controls/fin.cedar"] {
            assert_eq!(governed_path(d.path(), good).unwrap(), d.path().join(good));
        }
    }

    #[test]
    fn a_text_cpt_would_not_read_is_not_written() {
        let d = tempfile::tempdir().unwrap();
        let s = tempfile::tempdir().unwrap();
        let e = config_put(None, d.path(), s.path(), "models.toml", "[model.\"x\"]\ncontext = 0\n", None, "program").unwrap_err();
        assert_eq!(e.kind, crate::ErrorKind::Usage, "{e}");
        assert!(!d.path().join("models.toml").exists());
        let v = config_put(None, d.path(), s.path(), "models.toml", "[model.\"x\"]\ncontext = 1000\n", None, "program").unwrap();
        assert_eq!(v["written"], true);
        assert_eq!(config_get(d.path(), "models.toml").unwrap()["text"], "[model.\"x\"]\ncontext = 1000\n");
        let stale = config_put(None, d.path(), s.path(), "models.toml", "", Some(""), "program").unwrap_err();
        assert_eq!(stale.kind, crate::ErrorKind::Refused);
    }

    #[test]
    fn a_channels_file_with_a_pin_that_is_no_sha256_is_not_written() {
        let d = tempfile::tempdir().unwrap();
        let s = tempfile::tempdir().unwrap();
        let e = config_put(None, d.path(), s.path(), "channels.toml", "[backend.x]\nsha256 = \"abc\"\n", None, "program").unwrap_err();
        assert!(e.kind == crate::ErrorKind::Usage && e.to_string().contains("[backend.x] sha256"), "{e}");
        assert!(!d.path().join("channels.toml").exists());
        let pin = "A".repeat(64);
        let v = config_put(None, d.path(), s.path(), "channels.toml", &format!("[backend.x]\nsha256 = \"{pin}\"\n"), None, "program").unwrap();
        assert_eq!(v["written"], true);
        let read = crate::channel::Programs::load(d.path()).unwrap();
        assert_eq!(read.backend["x"].sha256.as_deref(), Some("a".repeat(64).as_str()));
    }

    #[test]
    fn a_file_over_the_limit_or_not_text_is_not_got() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(config_get(d.path(), "models.toml").unwrap()["exists"], false);
        std::fs::write(d.path().join("models.toml"), "#".repeat(MAX_CONFIG_TEXT)).unwrap();
        assert_eq!(config_get(d.path(), "models.toml").unwrap()["text"].as_str().map(str::len), Some(MAX_CONFIG_TEXT));
        std::fs::write(d.path().join("models.toml"), "#".repeat(MAX_CONFIG_TEXT + 1)).unwrap();
        assert!(config_get(d.path(), "models.toml").unwrap_err().to_string().contains("larger than 1 MiB"));
        std::fs::write(d.path().join("models.toml"), b"\xff").unwrap();
        assert!(config_get(d.path(), "models.toml").unwrap_err().to_string().contains("not UTF-8"));
    }
}
