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
//! one of three transports: a WebAssembly module (versioned ABI, no imports, pinned by sha256), a
//! program (one JSON request on stdin, one answer on stdout, a cleared environment), or a
//! protocol of its own that cpt speaks (MCP, an agent CLI).
//!
//! **Trust.** A WebAssembly module is loaded only with its sha256. A program may be pinned
//! when its contract supports it. `cpt ext check` distinguishes unsupported and absent pins, and refuses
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

mod catalog;
pub use catalog::{points, Class, Point, POINTS};

/// What is installed: every extension the operator's files declare, with its pin.
pub fn installed(config: &Path) -> Result<Vec<Value>, String> {
    installed_from(config, &crate::connect::Connections::load(config)?)
}

fn installed_from(config: &Path, conns: &crate::connect::Connections) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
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
                let pin = command_pin.or(e.driver_sha256.as_deref());
                out.push(json!({ "kind": "engine", "id": name, "verb": format!("{:?}", e.verb).to_lowercase(), "command": e.command, "pinned": pin.is_some(), "sha256": pin }));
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
    for (id, f) in crate::filter::load(config)? {
        if id != "builtin" {
            out.push(json!({ "kind": "filter", "id": id, "command": f.command, "sha256": f.sha256, "stages": f.stages, "pinned": f.sha256.is_some() }));
        }
    }
    for (id, j) in crate::judgment::load(config)? {
        out.push(json!({"kind":"judge","id":id,"command":j.command,"sha256":j.sha256,"pinned":true}));
    }
    for l in crate::loops::read(config)? {
        out.push(json!({"kind":"loop","id":l.name,"command":[l.program],"sha256":l.sha256,"pinned":l.sha256.is_some()}));
    }
    for (id, s) in crate::matter::sources(config)? {
        out.push(json!({"kind":"source","id":id,"command":s.command,"sha256":s.sha256,"pinned":true}));
    }
    for u in crate::update::read(config)? {
        out.push(json!({"kind":"update","id":u.name,"command":u.provenance,"sha256":u.provenance_sha256,"pinned":true}));
    }
    for (id, w) in crate::backup::workers(config)? {
        out.push(json!({ "kind": "bundle-put", "id": id, "command": w.command, "sha256": w.sha256, "pinned": true }));
    }
    for (id, w) in crate::kit::index::workers(config)? {
        out.push(json!({ "kind": "kit-index", "id": id, "command": w.command, "sha256": w.sha256, "pinned": true }));
    }
    if let Some((clients, _)) = crate::mcp_clients::read(config)? {
        out.extend(clients.iter().map(|c| json!({ "kind": "mcp-client", "id": c.id, "file": crate::mcp_clients::FILE })));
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
    // The operator's process declarations (a kit's own are in the kit).
    if let Ok(rd) = std::fs::read_dir(config.join("processes")) {
        let mut names: Vec<String> =
            rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for n in names {
            out.push(json!({ "kind": "process", "id": n, "file": format!("processes/{n}") }));
        }
    }
    for k in crate::kit::list(config) {
        let name = k["kit"].as_str().unwrap_or_default();
        out.push(json!({ "kind": "kit", "id": name, "file": format!("{}/{name}/kit.toml", crate::kit::DIR), "version": k["version"], "sha256": k["sha256"] }));
    }
    for (id, command) in crate::analyze::declared_solvers(config)? {
        out.push(json!({ "kind": "proof-solver", "id": id, "command": command, "pinned": false }));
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
        // Configuration status only. Verification belongs to ext check.
        if let Some(pinned) = x["pinned"].as_bool() {
            let command = x.get("command").is_some_and(|c| c.is_string() || c.as_array().is_some_and(|a| !a.is_empty()));
            x["pin_status"] = json!(if pinned {
                "pinned"
            } else if !command {
                "not_applicable"
            } else if matches!(x["kind"].as_str(), Some("channel" | "loop")) {
                "unpinned"
            } else {
                "unsupported"
            });
        }
    }
    Ok(out)
}

/// What is wrong with the installed extensions (a pin that does not match: they are not
/// used) and what is only worth knowing (programs without a pin).
pub fn check(config: &Path) -> Result<(Vec<String>, Vec<String>), String> {
    let (mut wrong, mut unpinned) = (Vec::new(), Vec::new());
    let conns = crate::connect::Connections::load(config)?;
    let items = installed_from(config, &conns)?;
    wrong.extend(crate::adapter::module_errors(config, &conns).map(|e| format!("adapter {e}")));
    wrong.extend(crate::adapter::module_notes(config, &conns).0.into_iter().map(|e| format!("adapter {e}")));
    for x in items {
        let (kind, id) = (x["kind"].as_str().unwrap_or_default(), x["id"].as_str().unwrap_or_default());
        if kind == "adapter" {
            continue;
        }
        match x["pin_status"].as_str() {
            Some("unsupported") => unpinned.push(format!("{kind} '{id}': command pinning unsupported; protect the program and its directory")),
            Some("unpinned") => {
                let file = if kind == "loop" { "loops.toml" } else { "channels.toml" };
                unpinned.push(format!("{kind} '{id}': its program is not pinned; set sha256 in {file} after verifying the program"));
            }
            _ => (),
        }
        if let (Some(sha), Some(prog)) = (x["sha256"].as_str(), x["command"][0].as_str()) {
            if let Err(e) = pin_holds(prog, sha) {
                wrong.push(format!("{kind} '{id}': pin check failed: {e}"));
            }
        }
        // The driver loader hashes its own bounded input. Do not stream the
        // same file a second time, especially before enforcing its size limit.
        if kind == "driver" {
            if let (Some(f), Some(sha)) = (x["file"].as_str(), x["sha256"].as_str()) {
                if let Err(e) = crate::adapter::wasm::WasmDriver::load(&config.join(f), sha) {
                    wrong.push(format!("{kind} '{id}': {e}"));
                }
            }
        }
    }
    Ok((wrong, unpinned))
}

/// What is worth knowing of the loaded adapters and not wrong: what each publishes that cpt
/// reads from built-in adapters only (`cpt ext check` shows it under `warnings`).
pub fn adapter_notes(config: &Path) -> Result<Vec<String>, String> {
    Ok(crate::adapter::module_notes(config, &crate::connect::Connections::load(config)?).1)
}

/// Whether the program `prog` (a path, or a name found on PATH) is the one pinned.
pub fn pin_holds(prog: &str, sha256: &str) -> Result<(), String> {
    cpt_client::pinned::holds(prog, sha256).map(drop)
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
    "kits-local/",
    "filters.toml",
    "loops.toml",
    "judges.toml",
    crate::doubtful::CONFIG_FILE,
    crate::backup::CONFIG_FILE,
    crate::kit::index::CONFIG_FILE,
    crate::mcp_clients::FILE,
    crate::analyze::SOLVERS_FILE,
    "ext/",
    "generation-extensions/",
    crate::update::FILE,
];

/// The operator's files that declare limits (the gate, control packs) or grants
/// (extension registrations), and what an update installs and how it is checked: a program
/// may write them through `cpt config put`, but only the person accepts a change to them. A
/// rule that accepted them could accept the change that lifts its own limit.
pub const PERSONS_TO_ACCEPT: &[&str] = &[
    "gate.toml",
    "gate.cedar",
    "controls/",
    // Silencing a safety notice requires the operator.
    crate::doubtful::CONFIG_FILE,
    // Filters guard secrets, cards, and prompt injections.
    crate::filter::FILE,
    // These files register programs the host can run.
    "ext/",
    "generation-extensions/",
    crate::analyze::SOLVERS_FILE,
    // Rules must not replace the program that verifies updates.
    crate::update::FILE,
];

/// Whether `file` holds limits, or says how an update is checked: what only the person accepts
/// ([`PERSONS_TO_ACCEPT`]), but for `ext/`, where every extension's own settings are too.
pub fn guards(file: &str) -> bool {
    let files: Vec<String> = PERSONS_TO_ACCEPT.iter().filter(|f| **f != "ext/").map(|s| s.to_string()).collect();
    file_in(&files, file)
}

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

pub mod changes;
pub mod uses;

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
    check_registration(&accepted_manifest(state), reg)
}

fn check_registration(manifest: &Value, reg: &crate::store::Registered) -> Result<(), crate::CptError> {
    check_accepted_file(manifest, &format!("{}/{}.toml", crate::store::EXT_DIR, reg.name), &reg.sha256)
}

/// A registered extension may run only with the exact manifest the operator accepted.
pub fn require_accepted_file(state: &Path, relative: &str, expected: &str) -> Result<(), crate::CptError> {
    check_accepted_file(&accepted_manifest(state), relative, expected)
}

/// Whether the person accepted a file `relative`, as it is or as it was.
pub fn knows_file(state: &Path, relative: &str) -> bool {
    accepted_manifest(state)["files"][relative].is_string()
}

fn check_accepted_file(manifest: &Value, relative: &str, expected: &str) -> Result<(), crate::CptError> {
    if manifest["files"][relative].as_str() != Some(expected) {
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

fn accepted_lock(state: &Path) -> Result<crate::platform::Locked, String> {
    let dir = state.join("ext");
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    crate::platform::lock_file(&dir.join("accepted.lock"))
}

/// Compare; the first time, take them as they are. A change is logged once.
pub fn standing(root: Option<&Path>, config: &Path, state: &Path) -> Result<Standing, String> {
    let _lock = accepted_lock(state)?;
    standing_unlocked(root, config, state)
}

fn standing_unlocked(root: Option<&Path>, config: &Path, state: &Path) -> Result<Standing, String> {
    compare_files(root, config, state, true)
}

/// Inspect the same fingerprint without taking a first-use baseline or recording a notice.
pub fn preview(config: &Path, state: &Path) -> Result<Standing, String> {
    compare_files(None, config, state, false)
}

fn compare_files(root: Option<&Path>, config: &Path, state: &Path, record_changes: bool) -> Result<Standing, String> {
    let mut now = fingerprint(config);
    let fingerprint = digest(&now);
    let path = state.join(ACCEPTED);
    let bytes = match cpt_client::files::read_file_at_most(&path, MAX_CONFIG_TEXT as u64) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if !record_changes {
                return Ok(Standing {
                    fingerprint,
                    accepted: now.is_empty(),
                    added: now.into_keys().collect(),
                    changed: vec![],
                    removed: vec![],
                    by: None,
                    at: None,
                });
            }
            // A solver controls proof verdicts, and a frame says what need not be asked: each
            // must be explicitly accepted by the operator.
            let added: Vec<String> = now.keys().filter(|f| *f == crate::analyze::SOLVERS_FILE || crate::frame::compartment_of(f).is_some()).cloned().collect();
            now.retain(|f, _| !added.contains(f));
            record(root, config, state, &now, "first use")?;
            return Ok(Standing { fingerprint, accepted: added.is_empty(), added, changed: vec![], removed: vec![], by: Some("first use".into()), at: None });
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let was: std::collections::BTreeMap<String, String> = serde_json::from_value(v["files"].clone()).unwrap_or_default();
    let added: Vec<String> = now.keys().filter(|k| !was.contains_key(*k)).cloned().collect();
    let removed: Vec<String> = was.keys().filter(|k| !now.contains_key(*k)).cloned().collect();
    let changed: Vec<String> = now.iter().filter(|(k, h)| was.get(*k).is_some_and(|w| w != *h)).map(|(k, _)| k.clone()).collect();
    let accepted = added.is_empty() && removed.is_empty() && changed.is_empty();
    if record_changes && !accepted {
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
    if record_changes && accepted {
        // Accepted before cpt kept copies: they are what is there now.
        changes::keep(config, state, &was);
    }
    Ok(Standing { fingerprint, accepted, added, changed, removed, by: v["by"].as_str().map(str::to_owned), at: v["at"].as_str().map(str::to_owned) })
}

fn accepted_manifest(state: &Path) -> Value {
    cpt_client::files::read_file_at_most(&state.join(ACCEPTED), MAX_CONFIG_TEXT as u64)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or_default()
}

/// The operator's files one by one: each that is there, and the single files that are not
/// (so a person may write one), with whether it changed since the person accepted them.
pub fn files(config: &Path, state: &Path) -> Vec<Value> {
    let now = fingerprint(config);
    let was: std::collections::BTreeMap<String, String> = serde_json::from_value(accepted_manifest(state)["files"].clone()).unwrap_or_default();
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

/// Prepare the exact bytes before logging acceptance. All three writers hold
/// accepted_lock, which also creates the private parent directory.
fn approval_bytes(files: &std::collections::BTreeMap<String, String>, hash: &str, by: &str) -> Result<Vec<u8>, String> {
    let bytes =
        cpt_adapter::pretty(&json!({ "files": files, "files_sha256": hash, "by": by, "at": crate::clock::rfc3339(crate::clock::now_unix()) })).into_bytes();
    if bytes.len() > MAX_CONFIG_TEXT {
        return Err(format!("extension approval exceeds {MAX_CONFIG_TEXT} bytes; reduce the registered files before accepting"));
    }
    Ok(bytes)
}

fn record(root: Option<&Path>, config: &Path, state: &Path, files: &std::collections::BTreeMap<String, String>, by: &str) -> Result<(), String> {
    let d = digest(files);
    let bytes = approval_bytes(files, &d, by)?;
    if let Some(root) = root.filter(|r| r.join(crate::audit::AUDIT_DIR).is_dir() || by != "first use") {
        crate::audit::append(
            root,
            &json!({ "tool": "cpt ext", "access": "ext", "allowed": true, "event": "extensions-accepted", "files": files, "files_sha256": d, "by": by }),
        )?;
    }
    crate::intake::write_whole(&state.join(ACCEPTED), &bytes)?;
    changes::keep(config, state, files);
    Ok(())
}

/// The person accepts the operator's files as they are now (`cpt ext accept`).
pub fn accept(root: Option<&Path>, config: &Path, state: &Path, by: &str) -> Result<Standing, String> {
    accept_shown(root, config, state, None, by).map_err(|e| e.message)
}

/// [`accept`], of what the person was shown: `shown` is the fingerprint [`changes::changes`]
/// gave with it. Files that are not that any more are not accepted. What is recorded is what
/// was compared, not a later read (model: docs/formal/boundaries/c14_accept_what_was_shown.py).
pub fn accept_shown(root: Option<&Path>, config: &Path, state: &Path, shown: Option<&str>, by: &str) -> Result<Standing, crate::CptError> {
    let _lock = accepted_lock(state)?;
    let before = standing_unlocked(root, config, state)?;
    let now = fingerprint(config);
    if shown.is_some_and(|s| !s.eq_ignore_ascii_case(&digest(&now))) {
        return Err(crate::CptError::refused("the operator's files changed after they were shown: nothing is accepted; look at them again (cpt ext changes)"));
    }
    record(root, config, state, &now, by)?;
    Ok(before)
}

/// The person accepts one operator's file (`relative`, e.g. `ext/media.toml`) as it
/// is now, and nothing else: what `cpt ext accept` records for that file. Other files keep
/// the standing they had (a change the person has not looked at stays unaccepted). Used when
/// the person applies a proposed extension grant (`cpt ext propose`): `expected` is the sha256
/// of what the person applied; a file that is not that (changed after it was written) is not
/// accepted.
pub fn accept_file(root: Option<&Path>, config: &Path, state: &Path, relative: &str, expected: &str, by: &str, proposal: &str) -> Result<String, String> {
    let _lock = accepted_lock(state)?;
    // The first time, everything else is taken as it is, as `standing` does.
    standing_unlocked(root, config, state)?;
    let path = state.join(ACCEPTED);
    let bytes = cpt_client::files::read_file_at_most(&path, MAX_CONFIG_TEXT as u64).map_err(|e| format!("{}: {e}", path.display()))?;
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut files: std::collections::BTreeMap<String, String> = serde_json::from_value(v["files"].clone()).unwrap_or_default();
    let h = crate::runtime::sha256_file(&config.join(relative))?;
    if !h.eq_ignore_ascii_case(expected) {
        return Err(format!("{relative} changed after it was written (sha256 {h}, applied {expected}): not accepted; look at it and run cpt ext accept"));
    }
    files.insert(relative.to_owned(), h.clone());
    let d = digest(&files);
    let bytes = approval_bytes(&files, &d, by)?;
    if let Some(root) = root {
        crate::audit::append(
            root,
            &json!({ "tool": "cpt ext", "access": "ext", "allowed": true, "event": "extensions-accepted", "files": { relative: &h }, "files_sha256": d, "proposal": proposal, "by": by }),
        )?;
    }
    crate::intake::write_whole(&path, &bytes)?;
    changes::keep(config, state, &files);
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
    let _lock = accepted_lock(state)?;
    standing_unlocked(root, config, state)?;
    let path = state.join(ACCEPTED);
    let bytes = cpt_client::files::read_file_at_most(&path, MAX_CONFIG_TEXT as u64).map_err(|e| format!("{}: {e}", path.display()))?;
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut files: std::collections::BTreeMap<String, String> = serde_json::from_value(v["files"].clone()).unwrap_or_default();
    let under = |k: &str| k == prefix || k.starts_with(&format!("{prefix}/"));
    files.retain(|k, _| !under(k));
    let now: std::collections::BTreeMap<String, String> = fingerprint(config).into_iter().filter(|(k, _)| under(k)).collect();
    files.extend(now.clone());
    let d = digest(&files);
    let bytes = approval_bytes(&files, &d, by)?;
    if let Some(root) = root {
        crate::audit::append(
            root,
            &json!({ "tool": "cpt ext", "access": "ext", "allowed": true, "event": "extensions-accepted", "files": now, "under": prefix, "files_sha256": d, "proposal": proposal, "by": by }),
        )?;
    }
    crate::intake::write_whole(&path, &bytes)?;
    changes::keep(config, state, &files);
    Ok(now)
}

/// The operator's files were compared with what the person accepted, and what runs now may use
/// them. Only [`require`] makes one. What starts a program those files declare (a worker, a
/// matter's source, a connector cpt calls itself) takes one, so a new command that reaches it
/// without the check does not compile.
#[derive(Debug)]
pub struct Accepted {
    pending: Option<Standing>,
}

impl Accepted {
    /// What still waits for the person's accept: only when the person themselves goes on.
    pub fn pending(&self) -> Option<&Standing> {
        self.pending.as_ref()
    }
}

/// Whether what runs now may use the operator's files: always for the person at a
/// terminal; otherwise only as accepted.
pub fn require(root: Option<&Path>, config: &Path, state: &Path, person: bool) -> Result<Accepted, crate::CptError> {
    let s = standing(root, config, state)?;
    if s.accepted {
        return Ok(Accepted { pending: None });
    }
    let what: Vec<String> = s
        .added
        .iter()
        .map(|x| format!("{x} (new)"))
        .chain(s.changed.iter().map(|x| format!("{x} (changed)")))
        .chain(s.removed.iter().map(|x| format!("{x} (removed)")))
        .collect();
    if person {
        return Ok(Accepted { pending: Some(s) });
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
        crate::kit::index::CONFIG_FILE => crate::kit::index::check_config(text),
        crate::mcp_clients::FILE => crate::mcp_clients::parse(text).map(|_| ()),
        _ => match file.strip_prefix(&format!("{}/", crate::store::EXT_DIR)).and_then(|n| n.strip_suffix(".toml")).filter(|n| !n.contains('/')) {
            Some(name) => crate::store::parse_registration(name, text.as_bytes(), file.into()).map(|_| ()),
            None if file.starts_with("controls/") && file.ends_with(".cedar") => crate::cedar::Forbids::parse(crate::cedar::Kind::Pack, text, file).map(|_| ()),
            None if crate::frame::compartment_of(file).is_some() => crate::frame::check(crate::frame::compartment_of(file).unwrap_or_default(), text),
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
    // What is not a governed file is refused before the text is even read, as it always was.
    let _ = governed_path(config, file)?;
    if text.len() > MAX_CONFIG_TEXT {
        return Err(crate::CptError::usage(format!("{file}: larger than 1 MiB")));
    }
    check_config_text(file, text).map_err(|e| crate::CptError::usage(format!("{file}: not written, cpt would not read it: {e}")))?;
    let text = text.to_owned();
    config_write(root, config, state, file, if_sha256, by, move |_| Ok((text.clone(), None)))
}

/// Change one operator's file by parts (`cpt config put` given `merge` and `remove` instead
/// of `text`): the fragment merged into what the file says now — computed under the file's
/// lock, so a change made since the caller read it is merged with, not lost — and the keys
/// or array entries the removals name taken away. Add-only and idempotent; what the file
/// already says differently is never overwritten but comes back in `conflicts` (the write
/// stands for the rest), unless `if_no_conflict`: then nothing at all is written while there
/// is one, so a caller never leaves a file half changed. Same check, gate, sha256 and acceptance as the whole-text write.
#[allow(clippy::too_many_arguments)] // as config_put, whose write path it is
pub fn config_merge(
    root: Option<&Path>,
    config: &Path,
    state: &Path,
    file: &str,
    fragment: Option<&str>,
    removals: &[crate::merge::Removal],
    if_sha256: Option<&str>,
    if_no_conflict: bool,
    by: &str,
) -> Result<Value, crate::CptError> {
    let fragment = fragment.map(str::to_owned);
    let removals = removals.to_vec();
    config_write(root, config, state, file, if_sha256, by, move |current| {
        let current = std::str::from_utf8(current).map_err(|_| "it is not UTF-8 text now, so nothing merges into it: write it whole".to_owned())?;
        let mut outcome = crate::merge::edit(current, fragment.as_deref(), &removals)?;
        if if_no_conflict && !outcome.conflicts.is_empty() {
            outcome = crate::merge::Outcome { text: current.to_owned(), conflicts: outcome.conflicts, ..Default::default() };
        }
        if outcome.text.len() > MAX_CONFIG_TEXT {
            return Err("larger than 1 MiB merged: shorten it".to_owned());
        }
        let text = std::mem::take(&mut outcome.text);
        Ok((text, Some(outcome)))
    })
}

/// The write every change of an operator's file through cpt shares: under the one lock, the
/// file's bytes as they are read now (none: no file) are given to `make` for the new text (the whole text as given, or
/// the merge computed here), which is checked as cpt reads the file, gated, and written.
fn config_write(
    root: Option<&Path>,
    config: &Path,
    state: &Path,
    file: &str,
    if_sha256: Option<&str>,
    by: &str,
    make: impl FnOnce(&[u8]) -> Result<(String, Option<crate::merge::Outcome>), String>,
) -> Result<Value, crate::CptError> {
    let _ = governed_path(config, file)?;
    // One writer at a time from the read to the rename: two with the same `if_sha256`
    // would both pass the check otherwise, and the later rename would drop the earlier change.
    let _lock = config_lock(state)?;
    let p = governed_path(config, file)?;
    // A write queued before detach must not recreate the private folder.
    let mut parts = file.split('/');
    if let (Some(crate::kit::DIR), Some(name)) = (parts.next(), parts.next()) {
        crate::kit::check_install(config, name).map_err(crate::CptError::refused)?;
    }
    let was = match cpt_client::files::read_file_at_most(&p, MAX_CONFIG_TEXT as u64) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", p.display()).into()),
    };
    let (text, outcome) = make(was.as_deref().unwrap_or_default()).map_err(|e| crate::CptError::usage(format!("{file}: not written: {e}")))?;
    if text.len() > MAX_CONFIG_TEXT {
        return Err(crate::CptError::usage(format!("{file}: larger than 1 MiB")));
    }
    check_config_text(file, &text).map_err(|e| crate::CptError::usage(format!("{file}: not written, cpt would not read it: {e}")))?;
    let was_sha = was.as_deref().map(crate::audit::sha256_hex).unwrap_or_default();
    // A merge that changes nothing writes nothing (idempotent: no write, no audit line, and
    // no file made where there is none); the whole-text write stands as given, as it always has.
    let merged_away = outcome.as_ref().is_some_and(|o| !o.changed);
    let sha256 = if merged_away { was_sha.clone() } else { crate::audit::sha256_hex(text.as_bytes()) };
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
    if !merged_away {
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        // A program (kits/<k>/bin/...) keeps the mode it had: the new text is written 0600.
        let mode = was.as_ref().and_then(|_| std::fs::symlink_metadata(&p).ok().filter(|m| !m.file_type().is_symlink())).map(|m| m.permissions());
        crate::intake::write_whole(&p, text.as_bytes())?;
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
    }
    let state_word =
        files(config, state).into_iter().find(|f| f["file"] == file).and_then(|f| f["state"].as_str().map(str::to_owned)).unwrap_or_else(|| "added".into());
    let mut answer = json!({ "file": file, "path": p, "sha256": sha256, "state": state_word, "written": !merged_away });
    if let Some(o) = outcome {
        answer["added"] = json!(o.added);
        answer["removed"] = json!(o.removed);
        answer["conflicts"] = json!(o.conflicts);
    }
    Ok(answer)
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

    #[test]
    fn person_only_files_controls_cedar_and_standing_errors() {
        assert!(rule_may_accept("filters.toml").is_err());
        assert!(rule_may_accept("generation-extensions/foo.json").is_err());
        assert!(check_config_text("controls/bad.cedar", "permit(principal, action, resource);").is_err());
        assert!(check_config_text("controls/good.cedar", "forbid(principal, action, resource);").is_ok());

        let config = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(state.path().join(ACCEPTED)).unwrap();
        assert!(standing(None, config.path(), state.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn filter_extensions_are_listed_and_pin_checked() {
        use std::os::unix::fs::PermissionsExt;
        let config = tempfile::tempdir().unwrap();
        let prog = config.path().join("my-filter.sh");
        std::fs::write(&prog, "#!/bin/sh\necho '{\"verdict\":\"pass\"}'\n").unwrap();
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        let good_sha = cpt_client::sha256_file(&prog).unwrap();
        std::fs::write(
            config.path().join("filters.toml"),
            format!("[filter.custom]\ncommand = [\"{}\"]\nsha256 = \"{good_sha}\"\nstages = [\"send\"]\n", prog.display()),
        )
        .unwrap();
        let items = installed(config.path()).unwrap();
        assert!(items.iter().any(|x| x["kind"] == "filter" && x["id"] == "custom" && x["pinned"] == true));
        let (wrong, _) = check(config.path()).unwrap();
        assert!(wrong.is_empty(), "{wrong:?}");

        std::fs::write(&prog, "#!/bin/sh\necho changed\n").unwrap();
        let (wrong, _) = check(config.path()).unwrap();
        assert_eq!(wrong.len(), 1, "{wrong:?}");
        assert!(wrong[0].contains("filter 'custom'"), "{wrong:?}");
    }
}
