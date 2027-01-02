//! Writes (作用): every call of a connector's tool that may change something outside
//! passes **one** decision, and is then done one of two ways.
//!
//! * **Inline** — a live rule of the person's policy (`decision = "act"`) decides it at
//!   once, with no keys and no person: cpt's bridge forwards the call and the agent gets
//!   the connector's answer in the same turn.
//! * **Deferred** — anything that waits (a person, keys, a rule in the shadow, another
//!   compartment's information in the session): the bridge writes an action envelope
//!   (`<c>/out/act/<id>.json`) and answers the agent that it waits. A person
//!   (`cpt act deliver`) or a live rule (`cpt matter tick` or `cpt autonomy tick`, with
//!   keys) has cpt make the call later, through the same bridge, outside any session.
//!
//! What a connector's tools do is the operator's to say, in `connections.toml`:
//! `reads = [...]` (only read: called freely) and `effects = { "<tool or pattern>" =
//! "reversible" | "irreversible" }`. A tool in neither is refused. An irreversible write
//! is inline only under a rule that says `irreversible = true`. One that spends (`spend`
//! says where its arguments name the amount) is decided only by a rule with a limit, or by
//! the person (see [`crate::spend`]).
//!
//! A write asked for in a matter's work (see [`crate::matter`]) must be one the matter's
//! current state lists in `actions`; when it is done, the matter is told (`act` causes).
//! Every step is in the audit log (`access = "act"`): asked, executing (before the call:
//! at most once), done, withdrawn, settled. Arguments are kept in the envelope (the compartment's
//! own `out/`), their hash in the log.
//!
//! A call that no answer came back from (the connector or its bridge ended, or took too
//! long) has the outcome `unknown`: the write may have happened, so cpt never makes it
//! again by itself. Someone who looked says whether it was made ([`settle`]: the person, or
//! a rule that names it); until then the matter's list says that it waits for this.

use crate::audit;
use crate::label::CompartmentId;
use crate::origin::Origin;
use cpt_core::actor::Actor;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const ACCESS: &str = "act";
const MAX_ARGS: usize = 64 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    Reversible,
    Irreversible,
}

impl Effect {
    pub fn word(self) -> &'static str {
        match self {
            Effect::Reversible => "reversible",
            Effect::Irreversible => "irreversible",
        }
    }
}

/// What `tool` does, by the connection's `effects` (exact names first; when patterns
/// disagree, irreversible wins). `None`: not declared.
pub fn effect_of(effects: &BTreeMap<String, Effect>, tool: &str) -> Option<Effect> {
    if let Some(e) = effects.get(tool) {
        return Some(*e);
    }
    effects.iter().filter(|(p, _)| p.contains('*') && crate::connect::reads_tool(&[(*p).clone()], tool)).map(|(_, e)| *e).max()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub id: String,
    pub compartment: CompartmentId,
    pub connection: String,
    pub tool: String,
    pub args: Value,
    pub effect: Effect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matter: Option<String>,
    /// The matter's state when it was asked: its answer moves that state only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matter_state: Option<String>,
    /// The matter log's sequence when its state was entered: a re-entry is a new request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matter_entry: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    pub by: String,
    /// The extension that asked, as its accepted registration showed (`cpt act request --ext`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ext: Option<String>,
    pub created: i64,
    #[serde(default)]
    pub derived_from: Origin,
    /// What cpt's filters found in its arguments, and in what its session (or matter) was
    /// given to read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filtered: Vec<crate::filter::Outcome>,
}

impl Envelope {
    pub fn action(&self) -> String {
        format!("{}:{}", self.connection, self.tool)
    }
}

use cpt_services::act::ANSWER_WAIT;
pub use cpt_services::act::{outcome_of, Fate, KeyNo, MatterKey, Settled, Status, MADE, NOT_MADE};
/// Whether a write was left as being made: its fate says `executing`, but what was making
/// it is gone (cpt was stopped in the middle, a session's bridge was killed), so no answer
/// will be recorded. A write a session's bridge makes (inline, in a launch) is left once
/// that launch has ended; one cpt makes itself, once the longest such a call can take has
/// passed. Nobody knows whether it was made: it waits for [`settle`] like an unknown outcome.
pub fn left(root: &Path, e: &Envelope, f: &Fate, now: i64) -> bool {
    f.left(now, e.run.as_deref(), |run| {
        // A launch whose log was pruned is treated as ended.
        crate::life::launch(root, run).ok().flatten().is_none_or(|l| l.ended)
    })
}

/// Whether `f` waits for someone to say if the write was made: its outcome is unknown, or
/// it was left as being made ([`left`]).
pub fn waits_for_word(root: &Path, e: &Envelope, f: &Fate, now: i64) -> bool {
    f.unsettled() || left(root, e, f, now)
}

/// The fingerprint of an envelope as it was asked. The envelope's file is in the
/// compartment's `out/`, which its sessions may write; its fate is not. The arguments count
/// with their keys sorted, as the file has them: the order they were asked in is not kept.
pub fn pin(e: &Envelope) -> Result<String, String> {
    let e = Envelope { args: cpt_adapter::sorted(&e.args), ..e.clone() };
    Ok(audit::sha256_hex(&serde_json::to_vec(&e).map_err(|x| x.to_string())?))
}

fn fates_path(state: &Path, c: &CompartmentId) -> PathBuf {
    state.join("act").join(format!("{c}.json"))
}

pub fn fates(state: &Path, c: &CompartmentId) -> Result<BTreeMap<String, Fate>, String> {
    match fs::read(fates_path(state, c)) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", fates_path(state, c).display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.to_string()),
    }
}

fn with_fates<T>(state: &Path, c: &CompartmentId, f: impl FnOnce(&mut BTreeMap<String, Fate>) -> Result<T, crate::CptError>) -> Result<T, crate::CptError> {
    let d = state.join("act");
    fs::create_dir_all(&d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
    let _lock = crate::platform::lock_file(&d.join(format!("{c}.lock")))?;
    let mut all = fates(state, c)?;
    let r = f(&mut all)?;
    crate::channel::write_json(&fates_path(state, c), &serde_json::to_value(&all).map_err(|e| e.to_string())?)?;
    Ok(r)
}

fn folder(root: &Path, c: &CompartmentId) -> Result<PathBuf, crate::CptError> {
    crate::run::compartments(root)?
        .into_iter()
        .find(|(id, _)| id == c)
        .map(|(_, d)| d)
        .ok_or_else(|| crate::CptError::not_found(format!("'{c}' is not a compartment of this tree")))
}

pub fn envelope_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(crate::life::OUT).join("act").join(format!("{id}.json"))
}

pub fn load(root: &Path, c: &CompartmentId, id: &str) -> Result<Envelope, crate::CptError> {
    load_in(&folder(root, c)?, c, id)
}

/// [`load`], using a tree walk the caller already made to find the folder. The compartment
/// is validated there as it is now before its envelope is read.
fn load_scanned(scan: &crate::run::CompartmentScan, c: &CompartmentId, id: &str) -> Result<Envelope, crate::CptError> {
    let compartment = crate::intake::compartment_from_scan(scan, c)?;
    load_in(&compartment.dir, c, id)
}

/// [`load`], for a caller that knows the compartment's folder. Finding it walks the whole
/// tree, so whoever reads many actions finds it once.
pub fn load_in(dir: &Path, c: &CompartmentId, id: &str) -> Result<Envelope, crate::CptError> {
    if !id.starts_with("a-") || !id[2..].chars().all(|x| x.is_ascii_hexdigit()) {
        return Err(crate::CptError::not_found(format!("{id:?} is not an action id")));
    }
    let p = envelope_path(dir, id);
    let b = crate::work::read_artifact(&p).map_err(|_| format!("'{c}' has no action {id}"))?;
    let e: Envelope = serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", p.display()))?;
    if &e.compartment != c || e.id != id {
        return Err("the stored action does not match its compartment and id".into());
    }
    Ok(e)
}

fn log(root: &Path, e: &Envelope, event: &str, extra: Value) -> Result<(), String> {
    let mut row = json!({ "tool": "cpt act", "access": ACCESS, "allowed": true, "event": event, "compartment": e.compartment, "act": e.id,
                          "connection": e.connection, "ctool": e.tool, "effect": e.effect, "matter": e.matter, "run": e.run, "ext": e.ext,
                          "args_sha256": audit::sha256_hex(e.args.to_string().as_bytes()) });
    if let (Value::Object(r), Value::Object(x)) = (&mut row, extra) {
        r.extend(x);
    }
    audit::append(root, &row).map(|_| ()).map_err(String::from)
}

/// The state of a matter a write is asked in, for the decision (and Cedar).
#[derive(Debug, Clone, Default)]
pub struct MatterCtx {
    pub id: String,
    pub process: String,
    pub state: String,
    pub visited: Vec<String>,
    pub vars: BTreeMap<String, String>,
    pub entered_seq: u64,
}

/// Why a matter's write may not be asked for now; the matter's state when it may.
pub fn matter_allows(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &CompartmentId,
    matter: &str,
    action: &str,
    args: &Value,
) -> Result<MatterCtx, crate::CptError> {
    let m = crate::matter::load(root, c)?.remove(matter).ok_or_else(|| crate::CptError::not_found(format!("no matter {matter} in {c}")))?;
    let ended = m.status != crate::matter::Status::Active;
    let held = crate::autonomy::held(state, &crate::matter::scopes(c, &m.process, &m.id))?;
    let compartment = crate::intake::compartments(root)?.into_iter().find(|x| &x.id == c).ok_or_else(|| format!("'{c}' is not active"))?;
    matter_allows_with(config, matter, action, args, m, ended, held, &compartment)
}

/// [`matter_allows`], using a tree walk the caller already made only to find the folder.
/// The label that declares the process is read again at that folder.
#[allow(clippy::too_many_arguments)]
pub fn matter_allows_in(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &CompartmentId,
    matter: &str,
    action: &str,
    args: &Value,
    scan: &crate::run::CompartmentScan,
) -> Result<MatterCtx, crate::CptError> {
    let m = crate::matter::load(root, c)?.remove(matter).ok_or_else(|| crate::CptError::not_found(format!("no matter {matter} in {c}")))?;
    let ended = m.status != crate::matter::Status::Active;
    let held = crate::autonomy::held(state, &crate::matter::scopes(c, &m.process, &m.id))?;
    let compartment = crate::intake::active_compartment_from_scan(scan, c)?;
    matter_allows_with(config, matter, action, args, m, ended, held, &compartment)
}

#[allow(clippy::too_many_arguments)]
fn matter_allows_with(
    config: &Path,
    matter: &str,
    action: &str,
    args: &Value,
    m: crate::matter::Matter,
    ended: bool,
    held: Option<crate::autonomy::Hold>,
    compartment: &crate::intake::Compartment,
) -> Result<MatterCtx, crate::CptError> {
    let held_err = |h: &crate::autonomy::Hold| crate::CptError::from(format!("matter {matter} is held ({}): {}", h.scope, h.reason));
    if let Some(h) = held.as_ref().filter(|_| !ended) {
        return Err(held_err(h));
    }
    let (p, _) = crate::matter::declaration(config, compartment, &m.process)?;
    // An ended matter asks for one write only: its process's end, never a state's.
    let allowed = if ended { p.end.as_ref().filter(|a| a.tool == action) } else { p.state.get(&m.state).and_then(|s| s.action(action)) };
    let Some(allowed) = allowed else {
        if ended {
            return Err(format!("matter {matter} is no longer active").into());
        }
        return Err(format!("matter {matter} is in state {}, where {action} is not one of its actions", m.state).into());
    };
    if let Some(h) = &held {
        return Err(held_err(h));
    }
    crate::process::args_bound(&allowed.args, args, &m.vars).map_err(|why| format!("matter {matter}, state {}: {action}: {why}", m.state))?;
    Ok(MatterCtx {
        id: m.id.clone(),
        process: m.process.clone(),
        state: m.state.clone(),
        visited: m.visits.keys().cloned().collect(),
        vars: m.vars.clone(),
        entered_seq: m.entered_seq,
    })
}

/// The state of `matter` when its waiting write `e` is still one to make; why not otherwise.
pub fn still_asked(root: &Path, config: &Path, state: &Path, e: &Envelope, matter: &str) -> Result<MatterCtx, crate::CptError> {
    let now_in = matter_allows(root, config, state, &e.compartment, matter, &e.action(), &e.args)?;
    still_in_same_stay(e, matter, now_in)
}

/// [`still_asked`], using a tree walk the caller already made only to find the folder.
pub fn still_asked_in(
    root: &Path,
    config: &Path,
    state: &Path,
    e: &Envelope,
    matter: &str,
    scan: &crate::run::CompartmentScan,
) -> Result<MatterCtx, crate::CptError> {
    let now_in = matter_allows_in(root, config, state, &e.compartment, matter, &e.action(), &e.args, scan)?;
    still_in_same_stay(e, matter, now_in)
}

fn still_in_same_stay(e: &Envelope, matter: &str, now_in: MatterCtx) -> Result<MatterCtx, crate::CptError> {
    let (c, id) = (&e.compartment, &e.id);
    // Asked in an earlier entry of its state (or another state): this entry asks anew.
    if e.matter_state.as_ref().is_some_and(|s| s != &now_in.state) || e.matter_entry.is_some_and(|s| s != now_in.entered_seq) {
        return Err(format!("action {id} was asked in an earlier stay of matter {matter} in its state; it is not made now (cpt act withdraw {c}/{id})").into());
    }
    Ok(now_in)
}

/// Who closes a write its matter left behind ([`close_if_left`]).
pub const CLOSED_BY: &str = "cpt";

/// Close the waiting write `e` when the matter it was asked in has ended or left the stay of
/// the state that asked for it ([`crate::matter::left_behind`]). Nobody is asked: no rule, no
/// key, no `daily`. The fate keeps why, by whom and when; the log has the same. `Some(why)`
/// when its matter has left it behind (whether closed now or ended before); `None` while it is
/// still asked for, or when it was asked in no matter.
pub fn close_if_left(root: &Path, state: &Path, e: &Envelope, now: i64) -> Result<Option<String>, crate::CptError> {
    let Some(m) = &e.matter else { return Ok(None) };
    let c = &e.compartment;
    let Some(matter) = crate::matter::load(root, c)?.remove(m) else { return Ok(None) };
    // The stay it was asked in as cpt's own state keeps it (sessions may rewrite the envelope).
    let (asked_in, entry) = match fates(state, c)?.remove(&e.id).map(|f| f.matter_key) {
        Some(MatterKey::Entry { state, entry, .. }) => (Some(state), Some(entry)),
        _ => (e.matter_state.clone(), e.matter_entry),
    };
    let Some(why) = crate::matter::left_behind(&matter, asked_in.as_deref(), entry) else { return Ok(None) };
    let asked = pin(e)?;
    let closed = with_fates(state, c, |f| {
        let Some(x) = f.get_mut(&e.id).filter(|x| x.status == Status::Pending) else { return Ok(false) };
        // Closing is final. Only the envelope originally requested can establish
        // which matter left the write behind.
        if x.sha256.as_deref() != Some(asked.as_str()) {
            return Err(crate::CptError::refused(format!("action {} cannot be closed automatically: its envelope changed or has no fingerprint", e.id)));
        }
        x.status = Status::Closed;
        x.at = Some(now);
        x.by = Some(CLOSED_BY.into());
        x.why = Some(why.clone());
        Ok(true)
    })?;
    if closed {
        log(root, e, "closed", json!({ "by": CLOSED_BY, "why": why }))?;
    }
    Ok(Some(why))
}

/// The decision for one write, before anything is called.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Call it now; the envelope is recorded as executing.
    Inline {
        act: String,
        by: String,
        /// The connection's own time for the answer, as recorded with the write.
        answer_within: Option<u64>,
    },
    /// Written down; cpt calls it when a person or a rule decides.
    Deferred {
        act: String,
        why: String,
    },
    Refused(String),
}

/// What a write is: who asks, for which compartment, and what.
pub struct Request<'a> {
    pub root: &'a Path,
    pub config: &'a Path,
    pub state: &'a Path,
    pub compartment: &'a CompartmentId,
    pub run: Option<&'a str>,
    pub connection: &'a str,
    pub tool: &'a str,
    pub args: &'a Value,
    pub effect: Effect,
    pub matter: Option<&'a str>,
    pub derived_from: Origin,
    pub by: &'a str,
    /// The extension a program asks as, its registration checked by the caller; `None` for a
    /// session, a matter and any other program.
    pub ext: Option<&'a str>,
    pub now: i64,
}

/// The filters' outcomes of `e` as they stand now (a person may have let one through).
pub fn filtered_now(state: &Path, e: &Envelope) -> Vec<crate::filter::Outcome> {
    crate::filter::now(state, &e.compartment, &e.filtered)
}

/// What the filters found in `e` that still counts, for the decision's context.
pub fn flags_now(state: &Path, e: &Envelope) -> Vec<String> {
    crate::filter::strongest(&filtered_now(state, e)).1
}

/// What a write's session or matter was given to read, as the filters see it: the item of
/// the matter, and the item of the work the session was handed.
fn input_outcomes(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &CompartmentId,
    run: Option<&str>,
    matter: Option<&str>,
) -> Result<Vec<crate::filter::Outcome>, String> {
    let dir = folder(root, c)?;
    let mut items: Vec<String> = Vec::new();
    if let Some(m) = matter.and_then(|m| crate::matter::load(root, c).ok()?.remove(m)) {
        items.push(m.item);
    }
    if let Some(start) = run.and_then(|r| crate::life::launch(root, r).ok().flatten()).map(|l| l.start) {
        if let Some((wc, w)) = start["ref"].as_str().and_then(|r| r.strip_prefix("work:")).and_then(|r| r.split_once('/')) {
            if wc == c.as_str() {
                if let Some(item) = crate::work::load(root, c)?.get(w).and_then(|w| w.from.as_ref()?.item.clone()) {
                    items.push(item);
                }
            }
        }
    }
    items.sort();
    items.dedup();
    let mut out = Vec::new();
    for i in items.iter().filter(|i| dir.join(i).is_file()) {
        out.push(crate::filter::item(root, config, state, c, &dir, i)?);
    }
    Ok(out)
}

/// What the operator's declarations say of `e` now, whoever decides it: a tool only one
/// extension asks for (`asked_by`) is made for no one else, and one whose amount cannot be
/// read not at all. What making it spends; `None` for a tool not declared to spend.
pub fn terms(config: &Path, e: &Envelope) -> Result<Option<crate::spend::Spend>, String> {
    let conns = crate::connect::Connections::load(config)?;
    if let Some(ext) = conns.asked_by.get(&e.connection).and_then(|t| t.get(&e.tool)).filter(|x| e.ext.as_ref() != Some(x)) {
        return Err(format!("only the extension '{ext}' asks for '{}' (connections.toml, asked_by): it is not made for anyone else", e.action()));
    }
    let Some(d) = conns.spend.get(&e.connection).and_then(|t| t.get(&e.tool)) else { return Ok(None) };
    d.read(&e.args).map(Some).map_err(|why| format!("'{}' spends (connections.toml), and {why}", e.action()))
}

/// The decision's question, as the person's policy reads it. `spend`: [`terms`] when the
/// write would be made; `None` when only something is said about it.
pub fn ask<'a>(
    e: &'a Envelope,
    subject: &'a str,
    m: Option<&'a MatterCtx>,
    flags: Vec<String>,
    spend: Option<crate::spend::Spend>,
) -> crate::autonomy::Ask<'a> {
    crate::autonomy::Ask {
        decision: "act",
        compartment: e.compartment.as_str(),
        subject,
        what: e.effect.word(),
        to: Some(&e.connection),
        tool: Some(&e.tool),
        effect: Some(e.effect.word()),
        spend,
        matter: m.map(|m| (m.process.as_str(), m.state.as_str(), m.visited.clone())),
        flags,
        ..Default::default()
    }
}

/// Decide a write asked for by a session (through the bridge): inline when a live rule
/// decides at once, else deferred; refused when it may not be asked for at all.
pub fn request(r: Request<'_>) -> Result<Verdict, crate::CptError> {
    decide_request(r, false)
}

fn decide_request(r: Request<'_>, inline_only: bool) -> Result<Verdict, crate::CptError> {
    let args_text = r.args.to_string();
    if args_text.len() > MAX_ARGS {
        return Ok(Verdict::Refused(format!("the arguments are larger than {} KiB", MAX_ARGS >> 10)));
    }
    let action = format!("{}:{}", r.connection, r.tool);
    let mctx = match r.matter {
        Some(m) => match matter_allows(r.root, r.config, r.state, r.compartment, m, &action, r.args) {
            Ok(x) => Some(x),
            Err(why) => return Ok(Verdict::Refused(why.message)),
        },
        None => None,
    };
    // What the filters say about the arguments, and about what the session was given.
    let mut filtered = vec![crate::filter::check(
        r.root,
        r.config,
        r.state,
        r.compartment,
        "act",
        args_text.as_bytes(),
        json!({ "connection": r.connection, "tool": r.tool, "matter": r.matter }),
    )?];
    filtered.extend(input_outcomes(r.root, r.config, r.state, r.compartment, r.run, r.matter)?);
    filtered.retain(|o| o.verdict != crate::filter::Verdict::Pass);
    if filtered.first().is_some_and(|o| o.stage == "act" && o.effective() == crate::filter::Verdict::Refuse) {
        return Ok(Verdict::Refused(format!("a filter refuses its arguments ({})", filtered[0].flags().join(", "))));
    }
    let (strongest, flags) = crate::filter::strongest(&filtered);
    // Unique whatever the clock: the time to the nanosecond and a counter of this process.
    static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nonce = (
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default(),
        ASKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
    );
    let seed = format!("{}\n{action}\n{args_text}\n{}\n{:?}\n{}\n{nonce:?}", r.compartment, r.now, r.run, std::process::id());
    let id = format!("a-{}", &audit::sha256_hex(seed.as_bytes())[..16]);
    let e = Envelope {
        id: id.clone(),
        compartment: r.compartment.clone(),
        connection: r.connection.into(),
        tool: r.tool.into(),
        args: r.args.clone(),
        effect: r.effect,
        matter: r.matter.map(str::to_owned),
        matter_state: mctx.as_ref().map(|m| m.state.clone()),
        matter_entry: mctx.as_ref().map(|m| m.entered_seq),
        run: r.run.map(str::to_owned),
        by: r.by.into(),
        ext: r.ext.map(str::to_owned),
        created: r.now,
        derived_from: r.derived_from.clone(),
        filtered,
    };
    let spend = match terms(r.config, &e) {
        Ok(s) => s,
        Err(why) => return Ok(Verdict::Refused(why)),
    };
    let matter_key = mctx.as_ref().map_or(MatterKey::Unrelated, |m| MatterKey::Entry {
        matter: m.id.clone(),
        state: m.state.clone(),
        entry: m.entered_seq,
        tool: action.clone(),
    });
    // Decide inline only when nothing has to wait.
    let foreign = e.derived_from.iter().any(|x| &x.owner != r.compartment);
    let inline = if foreign {
        Err("the session read another compartment's information; a person decides what leaves".to_owned())
    } else if strongest >= crate::filter::Verdict::Hold {
        Err(format!("a filter holds it ({}): a person decides (cpt filter pass, then cpt act deliver)", flags.join(", ")))
    } else if strongest == crate::filter::Verdict::Flag {
        Err(format!("a filter flagged it ({}): it is not made at once; a rule or the person decides", flags.join(", ")))
    } else {
        let subject = format!("{}:{}", e.compartment, e.id);
        let a = ask(&e, &subject, mctx.as_ref(), Vec::new(), spend);
        let policy = crate::autonomy::load(r.config)?;
        match crate::autonomy::consider(r.state, &policy, &a, r.now)? {
            crate::autonomy::Considered::Person(why) => Err(why),
            crate::autonomy::Considered::Rule(ready) if !ready.keys.is_empty() => Err(keys_wait(&ready.rule)),
            // What is refused below is no decision to compare a person's with: not recorded.
            crate::autonomy::Considered::Rule(ready) if inline_only && ready.mode != crate::autonomy::Mode::Live => {
                Err(format!("rule {} runs in the shadow ({})", ready.rule, ready.why))
            }
            crate::autonomy::Considered::Rule(ready) => match crate::autonomy::record(r.root, r.state, &policy, &a, &ready, r.now)? {
                crate::autonomy::Outcome::Live { by, .. } => Ok(by),
                crate::autonomy::Outcome::Shadow { rule, why } => Err(format!("rule {rule} runs in the shadow ({why})")),
                crate::autonomy::Outcome::Person { why } => Err(why),
            },
        }
    };
    // A reference into a live connector cannot be delivered later to another process.
    if inline_only {
        if let Err(why) = &inline {
            return Ok(Verdict::Refused(format!("session action needs immediate approval and was not queued: {why}")));
        }
    }
    let sha256 = Some(pin(&e)?);
    let dir = folder(r.root, r.compartment)?;
    let path = envelope_path(&dir, &id);
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).map_err(|e| format!("cannot create {}: {e}", p.display()))?;
    }
    crate::channel::write_json(&path, &serde_json::to_value(&e).map_err(|x| x.to_string())?)?;
    match inline {
        Ok(by) => {
            let answer_within = crate::connect::Connections::load(r.config)?.answer_within.get(r.connection).copied();
            with_fates(r.state, r.compartment, |f| {
                if f.contains_key(&id) {
                    return Err(format!("action {id} exists already").into());
                }
                f.insert(
                    id.clone(),
                    Fate {
                        status: Status::Executing,
                        at: Some(r.now),
                        by: Some(by.clone()),
                        outcome: None,
                        inline: true,
                        shadowed: false,
                        why: None,
                        sha256: sha256.clone(),
                        settled: None,
                        matter_key: matter_key.clone(),
                        refused: None,
                        answer_within,
                    },
                );
                Ok(())
            })?;
            log(r.root, &e, "executing", json!({ "inline": true, "by": by }))?;
            Ok(Verdict::Inline { act: id, by, answer_within })
        }
        Err(why) => {
            with_fates(r.state, r.compartment, |f| {
                if f.contains_key(&id) {
                    return Err(format!("action {id} exists already").into());
                }
                f.insert(
                    id.clone(),
                    Fate {
                        status: Status::Pending,
                        at: None,
                        by: None,
                        outcome: None,
                        inline: false,
                        shadowed: false,
                        why: Some(why.clone()),
                        sha256: sha256.clone(),
                        settled: None,
                        matter_key: matter_key.clone(),
                        refused: None,
                        answer_within: None,
                    },
                );
                Ok(())
            })?;
            log(r.root, &e, "asked", json!({ "why": why, "derived_from": e.derived_from }))?;
            Ok(Verdict::Deferred { act: id, why })
        }
    }
}

/// Ask for a write outside any session (a program, or cpt itself for a state's `do`) and,
/// when it is decided at once, make it now: the same decision as a session's write.
pub fn request_now(r: Request<'_>, accepted: &crate::ext::Accepted) -> Result<Value, String> {
    request_via(r, None, accepted)
}

pub(crate) fn request_via(r: Request<'_>, session: Option<&mut crate::stdio_rpc::Session>, accepted: &crate::ext::Accepted) -> Result<Value, String> {
    let (root, config, state, c, now) = (r.root, r.config, r.state, r.compartment.clone(), r.now);
    let (conn, tool, args) = (r.connection.to_owned(), r.tool.to_owned(), r.args.clone());
    Ok(match decide_request(r, session.is_some())? {
        Verdict::Inline { act, by, answer_within } => {
            let answer = match session {
                Some(s) => invoke(s, &tool, &args, answer_within),
                None => call(root, config, &c, &conn, &tool, &args, answer_within, accepted),
            };
            if let Ok(e) = load(root, &c, &act) {
                tell_irreversible(root, config, state, &e, &by);
            }
            finish(root, state, &c, &act, &answer, now)?;
            json!({ "act": format!("{c}/{act}"), "done": true, "by": by, "outcome": outcome_of(&answer), "answer": answer.as_ref().ok(), "error": answer.as_ref().err() })
        }
        Verdict::Deferred { act, why } => json!({ "act": format!("{c}/{act}"), "done": false, "waits": why }),
        Verdict::Refused(why) => return Err(why),
    })
}

/// What a connection's tool does, as the operator declared it; an error says why it may
/// not be asked for (a tool that only reads needs no decision; an undeclared one is refused).
pub fn declared(config: &Path, connection: &str, tool: &str) -> Result<Effect, String> {
    declared_in(&crate::connect::Connections::load(config)?, connection, tool)
}

pub(crate) fn declared_in(conns: &crate::connect::Connections, connection: &str, tool: &str) -> Result<Effect, String> {
    if !matches!(conns.defs.get(connection), Some(crate::connect::Kind::Connector(_))) {
        return Err(format!("'{connection}' is not a connector of connections.toml"));
    }
    conns.effects.get(connection).and_then(|t| effect_of(t, tool)).ok_or_else(|| {
        format!(
            "'{tool}' of '{connection}' is not among its declared effects (connections.toml effects = {{ \"{tool}\" = \"reversible\" | \"irreversible\" }})"
        )
    })
}

/// The plain values of a tool's answer: its `structuredContent`, else its first text
/// content when that is a JSON object.
pub fn answer_values(answer: &Value) -> Value {
    let r = &answer["result"];
    if r["structuredContent"].is_object() {
        return r["structuredContent"].clone();
    }
    r["content"]
        .as_array()
        .and_then(|c| c.iter().find_map(|x| x["text"].as_str()))
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .filter(Value::is_object)
        .unwrap_or(Value::Null)
}

/// Record what a call came back with, and tell the matter.
/// `now` is when it was asked; the fate keeps when the answer came (an unhold before then
/// is not one that came after the outcome was known).
pub fn finish(root: &Path, state: &Path, c: &CompartmentId, id: &str, answer: &Result<Value, String>, now: i64) -> Result<(), crate::CptError> {
    let e = load(root, c, id)?;
    let outcome = outcome_of(answer);
    let body = answer.as_ref().map(|v| v.to_string()).unwrap_or_default();
    let seen = pin(&e)?;
    let (same, said) = with_fates(state, c, |f| {
        let fate = f.get_mut(id).ok_or_else(|| crate::CptError::not_found(format!("no action {id}")))?;
        // Said already of a write left as being made ([`settle`]): what was said stands, and
        // what was done on it (asked again, the matter told) is not done over by an answer
        // that came after all.
        let said = fate.settled.clone();
        if said.is_none() {
            fate.status = Status::Done;
            fate.outcome = Some(outcome.into());
            fate.at = Some(now.max(crate::clock::now_unix()));
        }
        Ok((fate.sha256.as_ref().is_none_or(|s| s == &seen), said))
    })?;
    log(
        root,
        &e,
        "done",
        json!({ "outcome": outcome, "answer_sha256": audit::sha256_hex(body.as_bytes()), "answer_bytes": body.len(),
                "error": answer.as_ref().err().map(|x| crate::intake::error_class(x)), "envelope_changed": !same,
                "after_settled": said.is_some() }),
    )?;
    if let Some(s) = said {
        // The person looks: the answer and what was said may not agree.
        let word = if s.made { MADE } else { NOT_MADE };
        if let Some(m) = &e.matter {
            let why = format!("write {c}/{id} answered ({outcome}) after it was said to be {word}: look at both before it goes on");
            crate::autonomy::hold(root, state, &format!("matter:{c}/{m}"), &why, "act")?;
        }
        return Err(format!("action {id}: its answer ({outcome}) came after it was said to be {word} by {}; no matter is told", s.by).into());
    }
    // An envelope changed since it was asked names no matter cpt trusts: none is told.
    if !same {
        return Err(format!("action {id}: its envelope in out/act changed while it was made; no matter is told its answer").into());
    }
    if let Some(m) = &e.matter {
        let values = answer.as_ref().map(answer_values).unwrap_or(Value::Null);
        crate::matter::record_act(root, c, m, id, &e.action(), outcome, &values, e.matter_state.as_deref())?;
    }
    Ok(())
}

/// The actions of the tree that wait, with their fates.
pub fn pending(root: &Path, state: &Path) -> Result<Vec<(Envelope, Fate)>, String> {
    let scan = crate::run::CompartmentScan::scan(root)?;
    pending_in(state, &scan)
}

/// [`pending`], using the compartment folders of a walk the caller already made.
pub fn pending_in(state: &Path, scan: &crate::run::CompartmentScan) -> Result<Vec<(Envelope, Fate)>, String> {
    let mut out = Vec::new();
    for (c, dir) in scan.dirs() {
        // As with the walk the scan replaced: only a folder that still resolves to this
        // compartment contributes its waiting writes.
        if crate::intake::compartment_from_scan(scan, c).is_err() {
            continue;
        }
        for (id, f) in fates(state, c)? {
            if f.status == Status::Pending {
                if let Ok(e) = load_in(dir, c, &id) {
                    out.push((e, f));
                }
            }
        }
    }
    Ok(out)
}

/// The writes of the tree of which nobody knows, and nobody has said, whether they were
/// made ([`settle`]): finished with an unknown outcome, or left as being made ([`left`]).
pub fn unsettled(root: &Path, state: &Path) -> Result<Vec<(Envelope, Fate)>, String> {
    let scan = crate::run::CompartmentScan::scan(root)?;
    unsettled_in(root, state, &scan)
}

/// [`unsettled`], using the compartment folders of a walk the caller already made.
pub fn unsettled_in(root: &Path, state: &Path, scan: &crate::run::CompartmentScan) -> Result<Vec<(Envelope, Fate)>, String> {
    let now = crate::clock::now_unix();
    let mut out = Vec::new();
    for (c, dir) in scan.dirs() {
        for (id, f) in fates(state, c)? {
            if f.settled.is_some() || !matches!(f.status, Status::Done | Status::Executing) {
                continue;
            }
            if let Ok(e) = load_in(dir, c, &id) {
                if waits_for_word(root, &e, &f, now) {
                    out.push((e, f));
                }
            }
        }
    }
    Ok(out)
}

pub(crate) struct BriefingActions {
    pub rows: Vec<(Value, Option<i64>, Origin)>,
}

/// All actions of a compartment, newest first, each carrying its envelope origins (for
/// per-item destination egress checks) and latest timestamp.
pub(crate) fn list_for_briefing(root: &Path, state: &Path, c: &CompartmentId) -> Result<BriefingActions, String> {
    let now = crate::clock::now_unix();
    let dir = folder(root, c).ok();
    let mut v: Vec<(Value, Option<i64>, Option<i64>, Origin)> = fates(state, c)?
        .into_iter()
        .map(|(id, f)| {
            let e = dir.as_deref().and_then(|d| load_in(d, c, &id).ok());
            let row_origins = e.as_ref().map(|env| env.derived_from.clone()).unwrap_or_default();
            let created = e.as_ref().map(|e| e.created);
            let latest_ts = [created, f.at, f.settled.as_ref().map(|s| s.at)].into_iter().flatten().max();
            let mut row = json!({
                "act": format!("{c}/{id}"),
                "status": f.status,
                "outcome": f.outcome,
                "inline": f.inline,
                "by": f.by,
                "tool": e.as_ref().map(Envelope::action),
                "effect": e.as_ref().map(|e| e.effect),
                "matter": e.as_ref().and_then(|e| e.matter.clone()),
                "created": created.map(crate::clock::rfc3339),
            });
            let abandoned = !f.unsettled() && e.as_ref().is_some_and(|e| left(root, e, &f, now));
            row["requires_settlement"] = json!(f.unsettled() || abandoned);
            (row, created, latest_ts, row_origins)
        })
        .collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.1));
    Ok(BriefingActions { rows: v.into_iter().map(|(row, _, ts, orig)| (row, ts, orig)).collect() })
}

/// All actions of a compartment, newest first.
pub fn list(root: &Path, state: &Path, c: &CompartmentId) -> Result<Vec<Value>, String> {
    let now = crate::clock::now_unix();
    let dir = folder(root, c).ok();
    let mut v: Vec<Value> = fates(state, c)?
        .into_iter()
        .map(|(id, f)| {
            let e = dir.as_deref().and_then(|d| load_in(d, c, &id).ok());
            let mut row = json!({ "act": format!("{c}/{id}"), "status": f.status, "outcome": f.outcome, "inline": f.inline, "by": f.by,
                    "tool": e.as_ref().map(Envelope::action), "effect": e.as_ref().map(|e| e.effect), "matter": e.as_ref().and_then(|e| e.matter.clone()),
                    "created": e.as_ref().map(|e| crate::clock::rfc3339(e.created)) });
            if f.status == Status::Pending {
                let held = e.as_ref().and_then(|e| crate::filter::person_only_any(&filtered_now(state, e)));
                row["waits"] = json!(held.clone().or_else(|| f.why.clone()));
                row["next"] = json!(if held.is_some() {
                    "cpt queue (or cpt filter pass), then cpt act deliver".to_owned()
                } else {
                    format!("cpt act deliver {c}/{id}, or cpt act withdraw {c}/{id}")
                });
            }
            if f.status == Status::Closed {
                row["closed"] = json!(f.why);
            }
            let abandoned = !f.unsettled() && e.as_ref().is_some_and(|e| left(root, e, &f, now));
            row["requires_settlement"] = json!(f.unsettled() || abandoned);
            if f.unsettled() {
                row["waits"] = json!("no answer came, so whether it was made is not known: someone who looked says so");
                row["next"] = json!(format!("cpt act settle {c}/{id} {MADE}|{NOT_MADE}"));
            } else if abandoned {
                row["waits"] = json!("it was left as being made (what made it is gone), so whether it was made is not known: someone who looked says so");
                row["next"] = json!(format!("cpt act settle {c}/{id} {MADE}|{NOT_MADE}"));
            }
            row
        })
        .collect();
    v.sort_by(|a, b| b["created"].as_str().cmp(&a["created"].as_str()));
    Ok(v)
}

/// Call a tool that only reads, of a connector the compartment's label allows, for a
/// program outside any session (`cpt act read`). It reaches what the compartment's own
/// sessions reach already (the same label, `reads`, sign-in and bridge), no more: a tool
/// the operator did not list in `reads`, or listed in `effects` too, is refused, and so
/// is a connector the label does not allow. Recorded with the hashes of the arguments
/// and the answer, never their text.
#[allow(clippy::too_many_arguments)]
pub fn read_now(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &CompartmentId,
    connection: &str,
    tool: &str,
    args: &Value,
    by: &str,
    accepted: &crate::ext::Accepted,
) -> Result<Value, crate::CptError> {
    let conns = crate::connect::Connections::load(config)?;
    Read::check(&conns, root, config, state, c, connection, tool, args, by)?.make(None, accepted)
}

/// A read that may be made now: checked once, before any connector is reached, so a
/// refusal leaves a caller's live connector as it was.
pub(crate) struct Read<'a> {
    conns: &'a crate::connect::Connections,
    root: &'a Path,
    config: &'a Path,
    state: &'a Path,
    c: &'a CompartmentId,
    connection: &'a str,
    tool: &'a str,
    args: &'a Value,
    by: &'a str,
    args_text: String,
}

impl<'a> Read<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn check(
        conns: &'a crate::connect::Connections,
        root: &'a Path,
        config: &'a Path,
        state: &'a Path,
        c: &'a CompartmentId,
        connection: &'a str,
        tool: &'a str,
        args: &'a Value,
        by: &'a str,
    ) -> Result<Self, crate::CptError> {
        let args_text = args.to_string();
        if !args.is_object() {
            return Err("--args is a JSON object".into());
        }
        if args_text.len() > MAX_ARGS {
            return Err(format!("the arguments are larger than {} KiB", MAX_ARGS >> 10).into());
        }

        if !matches!(conns.defs.get(connection), Some(crate::connect::Kind::Connector(_))) {
            return Err(format!("'{connection}' is not a connector of connections.toml").into());
        }
        let reads = conns.reads.get(connection).map(Vec::as_slice).unwrap_or_default();
        if !crate::connect::reads_tool(reads, tool) {
            return Err(format!(
                "'{tool}' of '{connection}' is not among its reads (connections.toml reads = [\"{tool}\"]); a write goes through cpt act request"
            )
            .into());
        }
        if conns.effects.get(connection).and_then(|t| effect_of(t, tool)).is_some() {
            return Err(format!("'{tool}' of '{connection}' is also among its effects: it is a write (cpt act request)").into());
        }
        let dir = crate::run::compartments(root)?
            .into_iter()
            .find(|(x, _)| x == c)
            .map(|(_, d)| d)
            .ok_or_else(|| crate::CptError::not_found(format!("no compartment '{c}'")))?;
        let label = crate::label::read(&dir)?;
        if !label.allow.iter().any(|n| crate::label::covers(n, connection)) {
            return Err(crate::CptError::refused(format!("the label of '{c}' does not allow '{connection}': a person adds it to allow")));
        }
        if let Some(h) = crate::autonomy::held(state, &[format!("compartment:{c}")])? {
            return Err(crate::CptError::refused(format!("held ({}): {}", h.scope, h.reason)));
        }
        Ok(Self { conns, root, config, state, c, connection, tool, args, by, args_text })
    }

    /// Make the read, through the caller's live connector when it keeps one (`session`): the
    /// answer is then returned whole, once the intake check let it in.
    pub(crate) fn make(self, session: Option<&mut Option<crate::stdio_rpc::Session>>, accepted: &crate::ext::Accepted) -> Result<Value, crate::CptError> {
        let Self { conns, root, config, state, c, connection, tool, args, by, args_text } = self;
        let external = session.is_some();
        let answer =
            call_via(conns, session.unwrap_or(&mut None), root, config, c, connection, tool, args, conns.answer_within.get(connection).copied(), accepted);
        let outcome = outcome_of(&answer);
        let body = answer.as_ref().map(|v| v.to_string()).unwrap_or_default();
        audit::append(
            root,
            &json!({ "tool": "cpt act read", "access": "act-read", "allowed": true, "event": "read", "compartment": c, "connection": connection,
                 "ctool": tool, "by": by, "outcome": outcome, "args_sha256": audit::sha256_hex(args_text.as_bytes()),
                 "answer_sha256": audit::sha256_hex(body.as_bytes()), "answer_bytes": body.len(),
                 "error": answer.as_ref().err().map(|x| crate::intake::error_class(x)) }),
        )?;
        let error = match &answer {
            Err(e) => Some(e.clone()),
            Ok(v) if outcome == "error" => Some(
                v["error"]["message"]
                    .as_str()
                    .or_else(|| v["result"]["content"][0]["text"].as_str())
                    .unwrap_or("the connector answered with an error")
                    .to_owned(),
            ),
            Ok(_) => None,
        };
        // What came in from outside is checked as an inbox item is (stage intake): a filter may
        // keep it out (hold, refuse: no values, a person lets it through with cpt filter pass)
        // or mark it (flags).
        let filtered = match &answer {
            Ok(_) => {
                Some(crate::filter::check(root, config, state, c, "intake", body.as_bytes(), json!({ "connection": connection, "tool": tool, "by": by }))?)
            }
            Err(_) => None,
        };
        let kept_out = filtered.as_ref().is_some_and(|o| o.effective() >= crate::filter::Verdict::Hold);
        let flags = filtered.as_ref().map(crate::filter::Outcome::flags).unwrap_or_default();
        let mut v = json!({ "compartment": c, "tool": format!("{connection}:{tool}"), "outcome": if kept_out { "filtered" } else { outcome },
               "answer_sha256": audit::sha256_hex(body.as_bytes()),
               "values": if kept_out { Value::Null } else { answer.as_ref().map(answer_values).unwrap_or(Value::Null) }, "error": error, "flags": flags });
        if kept_out {
            v["error"] = json!(format!(
                "a filter keeps the answer out ({}): a person lets it through with cpt filter pass {c} {}",
                flags.join(", "),
                audit::sha256_hex(body.as_bytes())
            ));
        }
        if external && !kept_out {
            // Text snapshots can be plain text. Keep them only after the intake check.
            v["answer"] = answer.unwrap_or(Value::Null);
            v.as_object_mut().expect("read result").remove("values");
        }
        Ok(v)
    }
}

/// Deliver a deferred action: decided already (by the person, or a rule); cpt makes the
/// call through the connector's bridge, outside any session.
#[allow(clippy::too_many_arguments)]
pub fn deliver(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &CompartmentId,
    id: &str,
    by: &str,
    now: i64,
    accepted: &crate::ext::Accepted,
) -> Result<Value, crate::CptError> {
    deliver_impl(root, config, state, c, id, by, now, accepted, None)
}

/// [`deliver`], using a tree walk the caller already made only to find the compartment.
/// The compartment, label, envelope, matter and fate are all read again before the call.
#[allow(clippy::too_many_arguments)]
pub fn deliver_in(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &CompartmentId,
    id: &str,
    by: &str,
    now: i64,
    accepted: &crate::ext::Accepted,
    scan: &crate::run::CompartmentScan,
) -> Result<Value, crate::CptError> {
    deliver_impl(root, config, state, c, id, by, now, accepted, Some(scan))
}

#[allow(clippy::too_many_arguments)]
fn deliver_impl(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &CompartmentId,
    id: &str,
    by: &str,
    now: i64,
    accepted: &crate::ext::Accepted,
    scan: Option<&crate::run::CompartmentScan>,
) -> Result<Value, crate::CptError> {
    let e = match scan {
        Some(scan) => load_scanned(scan, c, id)?,
        None => load(root, c, id)?,
    };
    let asked = pin(&e)?;
    if e.derived_from.iter().any(|x| &x.owner != c) {
        return Err(crate::CptError::refused(format!("action {id} carries another compartment's information: it is not called")));
    }
    // Whoever decides, and also what was asked before it was declared.
    terms(config, &e)?;
    // Under the matters' lock until it is recorded as executing: its matter does not move
    // between the check that it is still asked for and its start.
    let stay = e.matter.as_ref().map(|_| crate::matter::lock(state, c)).transpose()?;
    if let Some(m) = &e.matter {
        if let Some(why) = close_if_left(root, state, &e, now)? {
            return Err(crate::CptError::refused(format!("action {id} is not made: {why} (it is closed)")));
        }
        match scan {
            Some(scan) => still_asked_in(root, config, state, &e, m, scan).map(|_| ())?,
            None => still_asked(root, config, state, &e, m).map(|_| ())?,
        }
    }
    // What a filter holds is let through by the person first (cpt filter pass); a delivery,
    // whoever decides it, does not step over it.
    let _ = by;
    if let Some(why) = crate::filter::person_only_any(&filtered_now(state, &e)) {
        return Err(format!("action {id}: {why}").into());
    }
    if let Some(h) = crate::autonomy::held(state, &[format!("compartment:{c}"), "decision:act".into()])? {
        return Err(crate::CptError::refused(format!("held ({}): {}", h.scope, h.reason)));
    }
    let answer_within = crate::connect::Connections::load(config)?.answer_within.get(&e.connection).copied();
    with_fates(state, c, |f| {
        let fate = f.get_mut(id).ok_or_else(|| crate::CptError::not_found(format!("no action {id}")))?;
        if fate.status != Status::Pending {
            return Err(crate::CptError::refused(format!("action {id} is {:?}, not pending", fate.status).to_lowercase()));
        }
        if fate.sha256.as_deref() != Some(asked.as_str()) {
            return Err(format!(
                "action {id} is not what was asked: its envelope in out/act changed since (or it was asked before cpt kept its fingerprint); withdraw it (cpt act withdraw {c}/{id}) and ask again"
            ).into());
        }
        fate.status = Status::Executing;
        fate.at = Some(now);
        fate.by = Some(by.into());
        fate.answer_within = answer_within;
        Ok(())
    })?;
    // Recorded before the call: a call not in the log never happened.
    log(root, &e, "executing", json!({ "inline": false, "by": by }))?;
    drop(stay);

    // External calls can block. Keep them outside the state transition above.
    // A person (or a rule) making a write a key did not say OK about: the person is told once.
    let _ = crate::doubtful::went_ahead(root, state, Some(config), "act", &format!("{c}:{id}"), by, now);
    let answer = call(root, config, c, &e.connection, &e.tool, &e.args, answer_within, accepted);
    tell_irreversible_impl(root, config, state, &e, by, scan);
    finish(root, state, c, id, &answer, now)?;
    Ok(answer?)
}

/// An irreversible write was just made: tell the person if its matter no longer asked for it
/// (held, ended, another step), or if what is on record about the matter is not what its keys
/// read. Checked before the matter is told its answer (which moves it on).
fn tell_irreversible(root: &Path, config: &Path, state: &Path, e: &Envelope, by: &str) {
    tell_irreversible_impl(root, config, state, e, by, None)
}

fn tell_irreversible_impl(root: &Path, config: &Path, state: &Path, e: &Envelope, by: &str, scan: Option<&crate::run::CompartmentScan>) {
    if e.effect != Effect::Irreversible {
        return;
    }
    let Some(m) = e.matter.as_deref() else { return };
    let not_asked = match scan {
        Some(scan) => still_asked_in(root, config, state, e, m, scan).err().map(|x| x.message),
        None => still_asked(root, config, state, e, m).err().map(|x| x.message),
    };
    let task = key_task(root, state, e).ok();
    let now = crate::clock::now_unix();
    for d in crate::doubtful::of_irreversible(state, e.compartment.as_str(), &format!("{}:{}", e.compartment, e.id), by, not_asked, task.as_deref(), now) {
        let _ = crate::doubtful::tell(root, state, Some(config), &d);
    }
}

/// A rule in the shadow has recorded what it would do about this action (once).
pub fn mark_shadowed(state: &Path, c: &CompartmentId, id: &str) -> Result<(), crate::CptError> {
    with_fates(state, c, |f| {
        if let Some(x) = f.get_mut(id) {
            x.shadowed = true;
        }
        Ok(())
    })
}

/// Why a write waits that a live rule takes once its keys said OK: what the queue and
/// `cpt act list` show until a tick has asked them.
pub fn keys_wait(rule: &str) -> String {
    format!("the keys of rule {rule} read it first, at the next tick (cpt matter tick or cpt autonomy tick)")
}

/// What a rule's keys read about a waiting write, whoever asks them (a tick, or a program's
/// `cpt act deliver`): one text, so that what a key said about an unchanged write is
/// remembered whichever way it is asked again. The keys judge with what the person said and
/// answered about the matter's works (when that changes, the text does, and they read it anew).
pub fn key_task(root: &Path, state: &Path, e: &Envelope) -> Result<String, String> {
    let mut task = format!(
        "Read this write cpt would make for {}. Your verdict is OK if it should be made, else CONCERNS: say why not.\n{}",
        e.compartment,
        serde_json::to_string_pretty(e).unwrap_or_default()
    );
    if let Some(m) = e.matter.as_deref() {
        let r = crate::on_record::of_matter(root, state, &e.compartment, m).map_err(|why| format!("what is on record about matter {m}: {why}"))?;
        task.push_str(&format!("\n\n{}", r.text(&format!("matter {m}"))));
    }
    Ok(task)
}

/// The writes of `c` a rule decides, one decision at a time: keys are agents, and two ticks
/// (or a tick and a program's `cpt act deliver`) must not have them read the same write at
/// once. `None`: another one is deciding now.
pub fn keys_lock(state: &Path, c: &CompartmentId) -> Result<Option<crate::platform::Locked>, crate::CptError> {
    let d = state.join("act");
    fs::create_dir_all(&d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
    Ok(crate::platform::try_lock_file(&d.join(format!("{c}.keys.lock")))?)
}

/// Say why a waiting write still waits (what a tick found), for the queue and
/// `cpt act list`. Written only when it changed.
pub fn note_wait(state: &Path, c: &CompartmentId, id: &str, why: &str) -> Result<(), crate::CptError> {
    if fates(state, c)?.get(id).is_none_or(|f| f.status != Status::Pending || f.why.as_deref() == Some(why)) {
        return Ok(());
    }
    with_fates(state, c, |f| {
        if let Some(x) = f.get_mut(id).filter(|x| x.status == Status::Pending) {
            x.why = Some(why.to_owned());
        }
        Ok(())
    })
}

/// Withdraw a deferred action (anyone outside sessions: it only narrows).
pub fn withdraw(root: &Path, state: &Path, c: &CompartmentId, id: &str, by: &str, now: i64) -> Result<(), crate::CptError> {
    let e = load(root, c, id)?;
    with_fates(state, c, |f| {
        let fate = f.get_mut(id).ok_or_else(|| crate::CptError::not_found(format!("no action {id}")))?;
        if fate.status != Status::Pending {
            return Err(crate::CptError::refused(format!("action {id} is {:?}, not pending", fate.status).to_lowercase()));
        }
        fate.status = Status::Withdrawn;
        fate.at = Some(now);
        fate.by = Some(by.into());
        Ok(())
    })?;
    Ok(log(root, &e, "withdrawn", json!({ "by": by }))?)
}

/// How much of a key's words a refusal keeps (characters); more is cut, and says so.
pub const KEY_WORDS: usize = 8000;

/// End a matter's waiting write that a key of the rule refused, its call not made: the
/// matter is told (`refused`, an outcome its process may name). Under the fates' lock, as
/// [`deliver`] and [`withdraw`]: of the three, the first ends it and the others find it not
/// pending. The key's words stay in cpt's state; the log has their hash and length only.
pub fn refuse(root: &Path, config: &Path, state: &Path, c: &CompartmentId, id: &str, no: &KeyNo, now: i64) -> Result<(), crate::CptError> {
    refuse_impl(root, config, state, c, id, no, now, None)
}

/// [`refuse`], using a tree walk the caller already made only to find the compartment.
#[allow(clippy::too_many_arguments)]
pub fn refuse_in(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &CompartmentId,
    id: &str,
    no: &KeyNo,
    now: i64,
    scan: &crate::run::CompartmentScan,
) -> Result<(), crate::CptError> {
    refuse_impl(root, config, state, c, id, no, now, Some(scan))
}

#[allow(clippy::too_many_arguments)]
fn refuse_impl(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &CompartmentId,
    id: &str,
    no: &KeyNo,
    now: i64,
    scan: Option<&crate::run::CompartmentScan>,
) -> Result<(), crate::CptError> {
    let e = match scan {
        Some(scan) => load_scanned(scan, c, id)?,
        None => load(root, c, id)?,
    };
    let asked = pin(&e)?;
    let Some(m) = &e.matter else {
        return Err(format!("action {id} was asked for in no matter: a person decides it").into());
    };
    // As in [`deliver`]: its matter does not move while the refusal is recorded.
    let _stay = crate::matter::lock(state, c)?;
    if let Some(why) = close_if_left(root, state, &e, now)? {
        return Err(crate::CptError::refused(format!("action {id} is not refused: {why} (it is closed)")));
    }
    match scan {
        Some(scan) => still_asked_in(root, config, state, &e, m, scan).map(|_| ())?,
        None => still_asked(root, config, state, &e, m).map(|_| ())?,
    }
    let mut text: String = no.text.trim().chars().take(KEY_WORDS).collect();
    if no.text.trim().chars().count() > KEY_WORDS {
        text.push_str("\n[cut here]");
    }
    let no = KeyNo { text, ..no.clone() };
    with_fates(state, c, |f| {
        let fate = f.get_mut(id).ok_or_else(|| crate::CptError::not_found(format!("no action {id}")))?;
        if fate.status != Status::Pending {
            return Err(crate::CptError::refused(format!("action {id} is {:?}, not pending", fate.status).to_lowercase()));
        }
        if fate.sha256.as_deref() != Some(asked.as_str()) {
            return Err(format!("action {id} is not what was asked: its envelope in out/act changed since; no matter is told").into());
        }
        fate.status = Status::Refused;
        fate.outcome = Some(REFUSED.into());
        fate.at = Some(now);
        fate.by = Some(Actor::Rule(&no.rule).to_string());
        fate.refused = Some(no.clone());
        Ok(())
    })?;
    log(
        root,
        &e,
        "refused",
        json!({ "by": Actor::Rule(&no.rule).to_string(), "key": no.key, "words_sha256": audit::sha256_hex(no.text.as_bytes()), "words_chars": no.text.chars().count() }),
    )?;
    crate::matter::record_act(root, c, m, id, &e.action(), REFUSED, &Value::Null, e.matter_state.as_deref())?;
    Ok(())
}

/// The outcome of a write a key refused ([`refuse`]).
pub const REFUSED: &str = "refused";

/// Say whether a write whose outcome is unknown was made, once someone has looked (the
/// person, or a rule the person delegated it to: the caller decides which). cpt never
/// repeats such a write by itself; this is the way on.
///
/// * not made: a state's `do` asks for it again (a new action, through the same decision).
/// * made: the matter it was asked in is told, as if the answer had come, with `values`
///   (the plain values the answer would have carried, for the edges that look at them).
///
/// Said once, under the fates' lock, of a finished write only: so always after its call
/// ended. An envelope changed since it was asked names no matter cpt trusts, as in [`finish`].
#[allow(clippy::too_many_arguments)]
pub fn settle(
    root: &Path,
    state: &Path,
    c: &CompartmentId,
    id: &str,
    made: bool,
    values: &Value,
    reason: &str,
    by: &str,
    now: i64,
) -> Result<(), crate::CptError> {
    if reason.trim().is_empty() {
        return Err("give a reason: what was looked at, and what it showed".into());
    }
    let e = load(root, c, id)?;
    let seen = pin(&e)?;
    let values = match (made, values) {
        (true, v) if !v.is_null() => crate::matter::check_value(v)?,
        (false, v) if !v.is_null() => return Err("a write that was not made has no values".into()),
        _ => serde_json::Map::new(),
    };
    let was_left = with_fates(state, c, |f| {
        let fate = f.get_mut(id).ok_or_else(|| crate::CptError::not_found(format!("no action {id}")))?;
        if let Some(s) = &fate.settled {
            return Err(crate::CptError::refused(format!("action {id} was said to be {} already, by {}", if s.made { MADE } else { NOT_MADE }, s.by)));
        }
        let was_left = left(root, &e, fate, crate::clock::now_unix());
        if !fate.unsettled() && !was_left {
            return Err(crate::CptError::refused(format!(
                "action {id} is not a write whose outcome is unknown, nor one left as being made ({}{})",
                format!("{:?}", fate.status).to_lowercase(),
                fate.outcome.as_deref().map(|o| format!(", {o}")).unwrap_or_default()
            )));
        }
        if fate.sha256.as_ref().is_some_and(|s| s != &seen) {
            return Err(format!("action {id}: its envelope in out/act changed since it was asked; nothing is said of it").into());
        }
        let at = now.max(crate::clock::now_unix());
        if was_left {
            // No answer will be recorded any more: it ends here, its outcome unknown.
            fate.status = Status::Done;
            fate.outcome = Some("unknown".into());
            fate.at = Some(at);
        }
        fate.settled = Some(Settled { made, by: by.into(), at });
        Ok(was_left)
    })?;
    log(
        root,
        &e,
        "settled",
        json!({ "made": made, "by": by, "values": values, "left_executing": was_left, "reason": reason.chars().take(500).collect::<String>() }),
    )?;
    if let (true, Some(m)) = (made, &e.matter) {
        crate::matter::record_act(root, c, m, id, &e.action(), "ok", &Value::Object(values), e.matter_state.as_deref())?;
    }
    Ok(())
}

/// Call `tool` of the connection, as cpt: through `cpt __mcp-bridge` (which fills the
/// compartment's secrets in its own memory), speaking MCP over its stdio. `answer_within`:
/// what the write's record says, so that the call and [`Fate::left`] go by one time.
#[allow(clippy::too_many_arguments)]
fn call(
    root: &Path,
    config: &Path,
    c: &CompartmentId,
    connection: &str,
    tool: &str,
    args: &Value,
    answer_within: Option<u64>,
    accepted: &crate::ext::Accepted,
) -> Result<Value, String> {
    call_via(&crate::connect::Connections::load(config)?, &mut None, root, config, c, connection, tool, args, answer_within, accepted)
}

/// [`call`], through the caller's live connector (`slot`) when it keeps one. `_accepted`: the
/// file that declares the connection was checked, so none is started that nobody accepted.
#[allow(clippy::too_many_arguments)]
fn call_via(
    conns: &crate::connect::Connections,
    slot: &mut Option<crate::stdio_rpc::Session>,
    root: &Path,
    config: &Path,
    c: &CompartmentId,
    connection: &str,
    tool: &str,
    args: &Value,
    answer_within: Option<u64>,
    _accepted: &crate::ext::Accepted,
) -> Result<Value, String> {
    if let Some(session) = slot {
        return invoke(session, tool, args, answer_within);
    }
    let def = match conns.defs.get(connection) {
        Some(crate::connect::Kind::Connector(m)) => m.clone(),
        _ => return Err(format!("'{connection}' is not a connector of connections.toml")),
    };
    if conns.personal.contains(connection) {
        let dir = crate::run::compartments(root)?.into_iter().find(|(x, _)| x == c).map(|(_, d)| d).ok_or_else(|| format!("no compartment '{c}'"))?;
        let label = crate::label::read(&dir)?;
        if !label.personal {
            return Err(format!("'{connection}' is the person's own: only the personal compartment calls it"));
        }
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if exe.file_stem().and_then(|s| s.to_str()) != Some("cpt") {
        return Err("only cpt makes connector calls (cpt __mcp-bridge)".into());
    }
    let pass: Vec<(String, String)> = ["CPT_CONFIG_DIR", "CPT_SECRET_BACKEND", "CPT_FILE_SECRETS", "CPT_STATE_DIR"]
        .iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| ((*k).to_owned(), v)))
        .chain([("CPT_CONFIG_DIR".to_owned(), config.display().to_string())])
        .collect();
    // No run: the bridge only fills secrets and carries; the decision was made here.
    let spec = crate::connect::for_session(connection, &def, &config.join("secrets").join(c.as_str()), c, &exe, &pass, "", root)?;
    let mut cmd = std::process::Command::new(spec["command"].as_str().ok_or("no command")?);
    // `--own-call`: a remote connector's bridge ends once no answer can come, which `wait`
    // below reads as no answer; an error the bridge wrote could be the connector's own words.
    cmd.args(spec["args"].as_array().into_iter().flatten().filter_map(Value::as_str)).arg("--own-call");
    cmd.env_remove("CPT_SESSION")
        .env_remove("CPT_RUN")
        .env_remove(crate::external::ENV)
        .env_remove(crate::external::FILE_ENV)
        .env_remove(crate::external::KEYRING_ENV);
    for (k, v) in spec["env"].as_object().into_iter().flatten() {
        if let Some(v) = v.as_str() {
            if k != "CPT_RUN" {
                cmd.env(k, v);
            }
        }
    }
    // The bridge carries with no launch's gate only for cpt's own call: this call is
    // recorded, and the bridge alone is given the key of the record.
    let (from, key) = crate::life::own_call(root, c, connection)?;
    cmd.env(crate::life::OWN_CALL_ENV, from).env(crate::life::KEY_ENV, key);
    cmd.stderr(std::process::Stdio::null());
    let mut session = crate::stdio_rpc::Session::start(cmd).map_err(|e| format!("cannot start the bridge of '{connection}': {e}"))?;
    // Each answer within its time (see `deadline`). The bridge ends when its connector does: its closed
    // output is known at once, not after the time an answer may take. Either way no answer
    // came, and the write may have happened (the outcome is unknown).
    let init = session.initialize("cpt", deadline(None)).map_err(|f| transport_error(f, "initialize"))?;
    if init.get("error").is_some() {
        return Ok(init);
    }
    invoke(slot.insert(session), tool, args, answer_within)
}

fn deadline(answer_within: Option<u64>) -> std::time::Instant {
    std::time::Instant::now() + std::time::Duration::from_secs(answer_within.unwrap_or(ANSWER_WAIT))
}

fn transport_error(f: crate::stdio_rpc::Failure, method: &str) -> String {
    match f {
        crate::stdio_rpc::Failure::Late => "the connector did not answer".to_owned(),
        crate::stdio_rpc::Failure::Ended => "the connector (or its bridge) ended before it answered".to_owned(),
        f => f.text("the connector", method),
    }
}

fn invoke(session: &mut crate::stdio_rpc::Session, tool: &str, args: &Value, answer_within: Option<u64>) -> Result<Value, String> {
    session.request("tools/call", cpt_adapter::mcp::tools_call(tool, args), deadline(answer_within)).map_err(|f| transport_error(f, "tools/call"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_is_ok_error_or_unknown_by_its_answer() {
        let of = |a: Result<Value, String>| outcome_of(&a);
        assert_eq!(of(Ok(json!({ "result": { "content": [] } }))), "ok");
        assert_eq!(of(Ok(json!({ "result": { "isError": false } }))), "ok");
        assert_eq!(of(Ok(json!({ "result": { "isError": true } }))), "error");
        assert_eq!(of(Ok(json!({ "error": { "code": -1 } }))), "error");
        assert_eq!(of(Ok(json!({ "error": null }))), "error", "an error field, even null, is an error");
        assert_eq!(of(Ok(json!({ "result": { "isError": "true" } }))), "ok");
        assert_eq!(of(Err("timed out".into())), "unknown");
    }
}
