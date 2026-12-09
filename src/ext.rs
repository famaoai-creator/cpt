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
    Point { kind: "observer", class: Class::Observe, extends: "a program that follows what cpt records", declared_in: "the program's own", contract: "cpt audit follow (schemas/cpt.audit-follow-1), cpt.*/1 answers", trust: "reads; acts only through cpt's commands" },
    Point { kind: "connector", class: Class::Carry, extends: "an MCP server a session calls", declared_in: "<config>/connections.toml (kind = \"connector\"), reads = [...], effects = {...}", contract: "MCP", trust: "a label allows it; its reads are called freely; a write declared in effects passes cpt's one decision (inline, deferred or refused: cpt act); any other tool is refused at the bridge" },
    Point { kind: "channel", class: Class::Carry, extends: "where words go out and come back (Slack, a webhook, a program)", declared_in: "[channel.<name>] in a label; <config>/channels.toml [backend.<id>]", contract: "cpt.channel/1 (schemas/cpt.channel-1.schema.json)", trust: "carries envelopes cpt decided; program: cleared environment, sha256 pin" },
    Point { kind: "device", class: Class::Carry, extends: "how a screen, microphone, camera or speaker is reached", declared_in: "<config>/devices.toml [backend.<id>]", contract: "a command with {out}/{in} placeholders", trust: "a label asks for the device; the person lends it" },
    Point { kind: "intake", class: Class::Carry, extends: "what comes into a compartment (pull, drop, routed, device)", declared_in: "[intake.<name>] in a label", contract: "TOML; pull: read-only connector tools", trust: "the receiving compartment's label" },
    Point { kind: "engine", class: Class::Compute, extends: "reading, listening, speaking, making images, video, music", declared_in: "<config>/connections.toml (kind = \"engine\")", contract: "a command with {in}/{out}/{tmp}", trust: "runs in a box; the data's label allows it; its program's sha256 logged" },
    Point { kind: "source", class: Class::Compute, extends: "a program that observes facts for matters (a CI's checks, a test run)", declared_in: "<config>/sources.toml [source.<id>]", contract: "cpt.fact/1 (a request file in, facts on stdout)", trust: "sha256 pin; runs in cpt's box, reaching only its hosts through the egress door; facts recorded as observed or computed" },
    Point { kind: "tool-runtime", class: Class::Compute, extends: "a program engines use (ffmpeg, whisper)", declared_in: "<config>/tool-runtimes/<id>.json", contract: "descriptor (version, per-OS artifacts)", trust: "artifact sha256, signer; installed by the person" },
    Point { kind: "adapter", class: Class::Translate, extends: "a new agent CLI", declared_in: "<config>/connections.toml adapter, adapter_sha256", contract: "WebAssembly ABI 1 (crates/cpt-adapter: describe, launch, classify, render, ask, usage)", trust: "sha256 pin, no imports, fuel; compared with the built-in" },
    Point { kind: "driver", class: Class::Translate, extends: "how an engine's tool is called and its output read", declared_in: "<config>/connections.toml driver, driver_sha256", contract: "WebAssembly ABI 1 (crates/cpt-adapter driver: describe, plan, read)", trust: "sha256 pin; every planned step checked by cpt" },
    Point { kind: "client", class: Class::Grant, extends: "a program built on cpt (projects/*): the scopes it keeps state for, whether it is a surface, its own settings", declared_in: "<config>/ext/<name>.toml ([cpt] scopes, surface)", contract: "cpt CLI + cpt.*/1 JSON (crates/cpt-client); cpt settings <name>", trust: "the person registers it; it acts only through cpt's commands" },
    Point { kind: "store", class: Class::Carry, extends: "where a client's state is kept (SQLite built in; PostgreSQL / Aurora in the contract)", declared_in: "<config>/store.toml (backend); the client's SQL per dialect", contract: "cpt.store/1 (schemas/cpt.store-1.schema.json)", trust: "a database per client and scope; no attach, pragma, own transaction or cpt_ table; writes audited" },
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
                let command_pin = e
                    .generation_registration
                    .as_ref()
                    .and_then(|record| record.command_sha256.as_deref());
                out.push(json!({ "kind": "engine", "id": name, "verb": format!("{:?}", e.verb).to_lowercase(), "command": e.command, "pinned": command_pin.is_some() || e.driver_sha256.is_some(), "sha256": command_pin }));
                if let Some(d) = &e.driver {
                    out.push(json!({ "kind": "driver", "id": format!("{name}/driver"), "file": d, "sha256": e.driver_sha256, "pinned": e.driver_sha256.is_some() }));
                }
            }
            _ => {}
        }
    }
    for (id, p) in crate::channel::Programs::load(config)?.backend {
        out.push(json!({ "kind": "channel", "id": id, "command": p.command, "sha256": p.sha256, "pinned": p.sha256.is_some() }));
    }
    let devices = crate::seam::Config::load(Some(config))?;
    if let Some(audio) = devices.meeting_audio {
        out.push(json!({ "kind": "driver", "id": "meeting-audio", "file": audio.driver, "sha256": audio.sha256, "pinned": true }));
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
        out.push(json!({ "kind": "client", "id": r.name, "file": format!("{}/{}.toml", crate::store::EXT_DIR, r.name), "scopes": r.scopes, "surface": r.surface }));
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
        if matches!(kind, "channel" | "engine") {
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
        crate::platform::Facts::host().find(prog).ok_or_else(|| format!("{prog} is not found"))?
    };
    let h = crate::runtime::sha256_file(&p)?;
    if h.eq_ignore_ascii_case(sha256) {
        Ok(())
    } else {
        Err(format!("{} is {h}, pinned {sha256}: not run", p.display()))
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
    "judges.toml",
    "ext/",
    "generation-extensions/",
];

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
pub fn registration_accepted(state: &Path, reg: &crate::store::Registered, person: bool) -> Result<(), String> {
    if person {
        return Ok(());
    }
    require_accepted_file(state, &format!("{}/{}.toml", crate::store::EXT_DIR, reg.name), &reg.sha256)
}

/// A registered extension may run only with the exact manifest the operator accepted.
pub fn require_accepted_file(state: &Path, relative: &str, expected: &str) -> Result<(), String> {
    let accepted = std::fs::read(state.join(ACCEPTED))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    if accepted
        .as_ref()
        .and_then(|value| value["files"][relative].as_str())
        != Some(expected)
    {
        return Err(format!("{relative}: manifest is pending approval; run cpt ext accept from an operator terminal"));
    }
    Ok(())
}

fn digest(f: &std::collections::BTreeMap<String, String>) -> String {
    crate::audit::sha256_hex(serde_json::to_string(f).unwrap_or_default().as_bytes())
}

/// How the operator's files stand against what the person accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Standing {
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
    let now = fingerprint(config);
    let path = state.join(ACCEPTED);
    let Ok(bytes) = std::fs::read(&path) else {
        record(root, state, &now, "first use")?;
        return Ok(Standing { accepted: true, added: vec![], changed: vec![], removed: vec![], by: Some("first use".into()), at: None });
    };
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let was: std::collections::BTreeMap<String, String> = serde_json::from_value(v["files"].clone()).unwrap_or_default();
    let added: Vec<String> = now.keys().filter(|k| !was.contains_key(*k)).cloned().collect();
    let removed: Vec<String> = was.keys().filter(|k| !now.contains_key(*k)).cloned().collect();
    let changed: Vec<String> = now.iter().filter(|(k, h)| was.get(*k).is_some_and(|w| w != *h)).map(|(k, _)| k.clone()).collect();
    let accepted = added.is_empty() && removed.is_empty() && changed.is_empty();
    if !accepted {
        let d = digest(&now);
        let noticed = state.join(NOTICED);
        if std::fs::read_to_string(&noticed).ok().as_deref() != Some(d.as_str()) {
            if let Some(root) = root.filter(|r| r.join(crate::audit::AUDIT_DIR).is_dir()) {
                crate::audit::append(
                    root,
                    &json!({ "tool": "cpt ext", "access": "ext", "allowed": false, "event": "extensions-changed", "added": added, "changed": changed,
                             "removed": removed, "files_sha256": d, "by": "cpt" }),
                )?;
            }
            crate::platform::create_private_dir(&state.join("ext")).map_err(|e| e.to_string())?;
            std::fs::write(&noticed, &d).map_err(|e| e.to_string())?;
        }
    }
    Ok(Standing { accepted, added, changed, removed, by: v["by"].as_str().map(str::to_owned), at: v["at"].as_str().map(str::to_owned) })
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
        crate::audit::append(root, &json!({ "tool": "cpt ext", "access": "ext", "allowed": true, "event": "extensions-accepted", "files": files, "files_sha256": d, "by": by }))?;
    }
    crate::channel::write_json(&state.join(ACCEPTED), &json!({ "files": files, "files_sha256": d, "by": by, "at": crate::clock::rfc3339(crate::clock::now_unix()) }))
}

/// The person accepts the operator's files as they are now (`cpt ext accept`).
pub fn accept(root: Option<&Path>, config: &Path, state: &Path, by: &str) -> Result<Standing, String> {
    let before = standing(root, config, state)?;
    record(root, state, &fingerprint(config), by)?;
    Ok(before)
}

/// The person accepts one operator's file (`relative`, e.g. `ext/meeting-audio.toml`) as it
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
        crate::audit::append(root, &json!({ "tool": "cpt ext", "access": "ext", "allowed": true, "event": "extensions-accepted", "files": { relative: &h }, "files_sha256": d, "proposal": proposal, "by": by }))?;
    }
    crate::channel::write_json(&path, &json!({ "files": files, "files_sha256": d, "by": by, "at": crate::clock::rfc3339(crate::clock::now_unix()) }))?;
    Ok(h)
}

/// Whether what runs now may use the operator's files: always for the person at a
/// terminal; otherwise only as accepted.
pub fn require(root: Option<&Path>, config: &Path, state: &Path, person: bool) -> Result<Option<Standing>, String> {
    let s = standing(root, config, state)?;
    if s.accepted {
        return Ok(None);
    }
    let what: Vec<String> = s.added.iter().map(|x| format!("{x} (new)")).chain(s.changed.iter().map(|x| format!("{x} (changed)"))).chain(s.removed.iter().map(|x| format!("{x} (removed)"))).collect();
    if person {
        return Ok(Some(s));
    }
    Err(format!(
        "the operator's files changed since the person accepted them ({}): nothing runs on its own until the person looks and runs cpt ext accept",
        what.join(", ")
    ))
}
