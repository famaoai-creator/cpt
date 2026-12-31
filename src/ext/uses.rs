//! `cpt ext resolve`: which extension a program uses for a contract, or why none. The files,
//! what the person accepted and the pins are read here; the decision is
//! [`cpt_services::uses::resolve`].

use crate::store::{all_registered, Registered};
use cpt_services::uses::{self, Answer, Need, Registration, State, Use};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// `accepted` says of a registration whether the person accepted it: asked of the bytes that
/// were parsed ([`Registered::sha256`]), so a file changed since is not taken for them.
fn registrations<'a>(all: &'a [Registered], accepted: impl Fn(&Registered) -> bool) -> Vec<Registration<'a>> {
    all.iter().map(|r| registration(r, accepted(r))).collect()
}

fn registration(r: &Registered, accepted: bool) -> Registration<'_> {
    Registration { name: &r.name, scopes: &r.scopes, accepted, provides: &r.provides, uses: &r.uses }
}

/// Read one approval record per resolution or diagnostic pass. Never mix
/// registrations from different approvals within one decision.
fn approved<'a>(state: &Path, all: &'a [Registered]) -> Vec<Registration<'a>> {
    let manifest = super::accepted_manifest(state);
    registrations(all, |r| super::check_registration(&manifest, r).is_ok())
}

fn pinned(p: &uses::Provide) -> Result<(), String> {
    super::pin_holds(&p.command[0], &p.sha256)
}

/// What use `name` of extension `ext` has in compartment `c`, and whether it is ready.
pub fn resolve(root: &Path, config: &Path, state: &Path, ext: &str, name: &str, c: &crate::CompartmentId) -> Result<(Value, bool), crate::CptError> {
    if !crate::run::compartments(root)?.iter().any(|(x, _)| x == c) {
        return Err(crate::CptError::not_found(format!("no compartment '{c}' in {}", root.display())));
    }
    crate::name::check("use", name)?;
    // An extension that is not registered is its own error, with how to register it.
    crate::store::registered(config, ext)?;
    let all = all_registered(config)?;
    let regs = approved(state, &all);
    let consumer = regs.iter().find(|r| r.name == ext).ok_or_else(|| crate::CptError::not_found(format!("extension '{ext}' is not registered")))?;
    let answer = uses::resolve(&regs, consumer, name, c.as_str(), pinned);
    Ok((described(ext, name, c.as_str(), &answer), answer.state == State::Ready))
}

/// What a program asks of a use: the contract it speaks, and the most it waits for and reads.
pub struct Asked<'a> {
    pub contract: &'a str,
    pub request: Value,
    pub bounds: cpt_client::uses::Bounds,
}

/// The most of a request, and of an answer, `cpt ext call` takes; and the longest it waits.
pub const MAX_CALL: u64 = 64 << 20;
pub const MAX_WITHIN_SECS: u64 = 86_400;

/// Ask the provider of use `name` of extension `ext` in `c`, as [`resolve`] settles it now:
/// `cpt.ext-call/1`, and whether there is an answer. The call is the client's own
/// ([`cpt_client::uses::Uses`]): this is it for a program that is not in Rust.
pub fn call(
    root: &Path,
    config: &Path,
    state: &Path,
    ext: &str,
    name: &str,
    c: &crate::CompartmentId,
    asked: &Asked,
) -> Result<(Value, bool), crate::CptError> {
    use cpt_client::uses::Called;
    let (resolved, ready) = resolve(root, config, state, ext, name, c)?;
    // No cpt is started by it: it gives the provider this process's basics and cpt's folders.
    let cpt = cpt_client::Cpt::new("cpt");
    let called = cpt.uses(ext, name, c.as_str()).call_resolved((&resolved, ready), asked.contract, &asked.request, &asked.bounds).map_err(|e| {
        match crate::error::Kind::ALL.into_iter().find(|k| k.word() == e.kind) {
            Some(kind) => crate::CptError::new(kind, e.message),
            None => format!("{}: {}", e.kind, e.message).into(),
        }
    })?;
    let (mut v, answered) = match called {
        Called::Answer(answer) => (json!({ "answer": answer }), true),
        Called::Without(why) => (json!({ "message": why.to_string(), "quiet": why.quiet }), false),
    };
    v["schema"] = json!("cpt.ext-call/1");
    v["ext"] = json!(ext);
    v["use"] = json!(name);
    v["compartment"] = json!(c);
    v["state"] = resolved["state"].clone();
    Ok((v, answered))
}

fn described(ext: &str, name: &str, c: &str, answer: &Answer) -> Value {
    let mut v = json!(answer);
    v["ext"] = json!(ext);
    v["use"] = json!(name);
    v["compartment"] = json!(c);
    v
}

/// What `cpt ext check` says of the declared uses and of what is provided.
#[derive(Default)]
pub struct Checked {
    /// Every use, per compartment, as [`resolve`] answers it (without the command).
    pub items: Vec<Value>,
    pub wrong: Vec<String>,
    pub warnings: Vec<String>,
}

/// Every declared use, in each compartment its extension is for: one that is required and
/// cannot be had is wrong; one that is optional and there is something the matter with is a
/// warning; one that is only absent is neither.
pub fn check(root: Option<&Path>, config: &Path, state: &Path) -> Result<Checked, String> {
    let all = all_registered(config)?;
    let mut out = Checked::default();
    // Each program is hashed once, used or not.
    let mut pins: BTreeMap<(&str, &str), Result<(), String>> = BTreeMap::new();
    for r in &all {
        for (contract, p) in &r.provides {
            let held = pins.entry((&p.command[0], &p.sha256)).or_insert_with(|| pinned(p));
            if let Err(e) = held {
                out.wrong.push(format!("extension '{}' provides {contract}: pin check failed: {e}", r.name));
            }
        }
    }
    let pin = |p: &uses::Provide| pins.get(&(p.command[0].as_str(), p.sha256.as_str())).cloned().unwrap_or_else(|| pinned(p));
    let tree: Vec<String> = match root {
        Some(root) => crate::run::compartments(root)?.into_iter().map(|(c, _)| c.to_string()).collect(),
        // No tree to list: what holds for every compartment.
        None => vec!["*".into()],
    };
    let regs = approved(state, &all);
    let once_accepted = registrations(&all, |_| true);
    let mut edges: BTreeMap<&str, BTreeSet<(&str, &str)>> = BTreeMap::new();
    for (i, reg) in regs.iter().enumerate() {
        let mut places: Vec<&str> = reg.scopes.iter().map(String::as_str).filter(|s| *s != "*" && *s != crate::store::OPERATOR).collect();
        if reg.scopes.iter().any(|s| s == "*") {
            places = tree.iter().map(String::as_str).collect();
        }
        for (name, wanted) in reg.uses {
            if places.is_empty() {
                out.warnings.push(format!("extension '{}' uses.{name}: [cpt] scopes names no compartment, so it is never used", reg.name));
            }
            for c in &places {
                let mut answer = uses::resolve(&regs, reg, name, c, pin);
                answer.run = None;
                // A registration that waits hides what comes after it: said now, so the person
                // can set it right before they accept.
                let planned = uses::resolve(&once_accepted, &once_accepted[i], name, c, pin);
                if let Some(provider) = planned.provider {
                    edges.entry(c).or_default().insert((reg.name, provider));
                }
                let then = (answer.state == State::NotAccepted).then_some(planned.state);
                let mut item = described(reg.name, name, c, &answer);
                if let Some(then) = then {
                    item["once_accepted"] = json!(then);
                }
                let line = || {
                    let state = |s: State| json!(s).as_str().unwrap_or_default().to_owned();
                    let mut line = format!("extension '{}' uses.{name} ({}) in {c}: {}", reg.name, wanted.contract, state(answer.state));
                    if !answer.candidates.is_empty() {
                        line += &format!(" ({}): name one in provider or provider_for", answer.candidates.join(", "));
                    }
                    if !answer.pending.is_empty() {
                        line += &format!("; cpt ext accept waits for {}", answer.pending.join(", "));
                    }
                    if let Some(reason) = &answer.reason {
                        line += &format!(": {reason}");
                    }
                    if let Some(then) = then.filter(|s| *s != State::Ready) {
                        line += &format!("; then it is {}", state(then));
                    }
                    line
                };
                match (wanted.need, answer.state) {
                    (_, State::Ready) => {}
                    (Need::Required, _) => out.wrong.push(line()),
                    (Need::Optional, State::Absent) if answer.pending.is_empty() => {}
                    (Need::Optional, _) => out.warnings.push(line()),
                }
                out.items.push(item);
            }
        }
    }
    for (c, edges) in &edges {
        let ring = uses::in_a_ring(edges);
        if !ring.is_empty() {
            let names: Vec<&str> = ring.into_iter().collect();
            out.warnings.push(format!("extensions {} use one another in {c}: a call among them may start the next without end", names.join(", ")));
        }
    }
    Ok(out)
}

/// The uses `wanted` (a kit's `[uses]`) in compartment `c`, for the programs registered as
/// `ext`: each as [`resolve`] answers it, whether or not the person wrote it in `ext/<ext>.toml`
/// yet. Shown only: what lets the programs is that file, which the person writes and accepts.
pub struct Wanted {
    pub items: Vec<Value>,
    /// What `ext/<ext>.toml` does not say yet, as the TOML to add to it.
    pub text: Option<String>,
}

/// One read-only kit report. Never retained for a later report, handoff or execution.
pub(crate) struct Inspection<'a> {
    state: Option<&'a Path>,
    registrations: Option<Result<Vec<(Registered, bool)>, String>>,
    pins: BTreeMap<(String, String), Result<(), String>>,
}

impl<'a> Inspection<'a> {
    pub(crate) fn new(state: Option<&'a Path>) -> Self {
        Self { state, registrations: None, pins: BTreeMap::new() }
    }

    pub(crate) fn wanted(&mut self, config: &Path, ext: &str, wanted: &BTreeMap<String, Use>, c: &crate::CompartmentId) -> Result<Wanted, String> {
        let state = self.state.ok_or("cannot tell what the person accepted: no state folder")?;
        let all = self
            .registrations
            .get_or_insert_with(|| {
                let manifest = super::accepted_manifest(state);
                Ok(all_registered(config)?
                    .into_iter()
                    .map(|r| {
                        let ok = super::check_registration(&manifest, &r).is_ok();
                        (r, ok)
                    })
                    .collect())
            })
            .as_ref()
            .map_err(Clone::clone)?;
        let regs: Vec<_> = all.iter().map(|(r, ok)| registration(r, *ok)).collect();
        let mut pin = |p: &uses::Provide| self.pins.entry((p.command[0].clone(), p.sha256.clone())).or_insert_with(|| pinned(p)).clone();
        let own = regs.iter().find(|r| r.name == ext);
        let unwritten = |e: toml::ser::Error| format!("cannot write [cpt.uses] of ext/{ext}.toml: {e}");
        let here = [c.to_string()];
        let none = BTreeMap::new();
        // As it would be once the person wrote and accepted it.
        let scopes = own.map_or(here.as_slice(), |r| r.scopes);
        let mut proposed = wanted.clone();
        // Correcting a contract does not remove the person's explicit provider selection.
        if let Some(r) = own {
            for (key, value) in &mut proposed {
                if let Some(existing) = r.uses.get(key) {
                    value.provider.clone_from(&existing.provider);
                    value.provider_for.clone_from(&existing.provider_for);
                }
            }
        }
        let once = Registration { name: ext, scopes, accepted: true, provides: &none, uses: &proposed };
        let mut items = Vec::new();
        let mut add = toml::Table::new();
        for (name, u) in wanted {
            let declared = own.filter(|r| r.uses.contains_key(name));
            let other = declared.map(|r| &r.uses[name].contract).filter(|x| **x != u.contract);
            let mut item = match declared.filter(|_| other.is_none()) {
                Some(own) => {
                    let mut answer = uses::resolve(&regs, own, name, c.as_str(), &mut pin);
                    answer.run = None;
                    let mut item = json!(answer);
                    item["fix"] = json!(fix(&answer, u, ext, c.as_str()));
                    item
                }
                None => {
                    let then = uses::resolve(&regs, &once, name, c.as_str(), &mut pin);
                    let mut steps = vec![match other {
                        Some(other) => format!("ext/{ext}.toml uses {other} as {name}: change it to {}", u.contract),
                        None => format!("add [cpt.uses.{name}] to ext/{ext}.toml"),
                    }];
                    steps.extend(fix(&then, u, ext, c.as_str()));
                    steps.push("then cpt ext accept".into());
                    json!({ "state": State::NotDeclared, "once_declared": then.state, "fix": steps.join("; ") })
                }
            };
            if declared.is_none() {
                let mut entry = toml::Table::from_iter([
                    ("contract".to_owned(), toml::Value::from(u.contract.as_str())),
                    ("need".to_owned(), toml::Value::try_from(u.need).map_err(unwritten)?),
                ]);
                entry.extend(u.why.as_deref().map(|w| ("why".to_owned(), toml::Value::from(w))));
                add.insert(name.clone(), entry.into());
            }
            // The kit's own words, also where the person's file has others.
            item["use"] = json!(name);
            item["contract"] = json!(u.contract);
            item["need"] = json!(u.need);
            item["why"] = json!(u.why);
            items.push(item);
        }
        let text = (!add.is_empty()).then(|| {
            let mut cpt = toml::Table::from_iter([("uses".to_owned(), toml::Value::Table(add))]);
            if own.is_none() {
                cpt.insert("scopes".into(), vec![c.to_string()].into());
            }
            toml::to_string(&toml::Table::from_iter([("cpt".to_owned(), toml::Value::Table(cpt))])).map_err(unwritten)
        });
        Ok(Wanted { items, text: text.transpose()? })
    }
}

/// What the person does about `answer`, or nothing when it is ready.
fn fix(answer: &Answer, u: &Use, ext: &str, c: &str) -> Option<String> {
    let provider = answer.provider.unwrap_or("the provider");
    Some(match answer.state {
        State::Ready => return None,
        State::NotAccepted => format!("cpt ext status, then cpt ext accept ({} waits)", answer.pending.join(", ")),
        State::NotDeclared => format!("add it to ext/{ext}.toml"),
        State::Absent => format!("register an extension that provides {}", u.contract),
        State::OutOfScope => format!("check [cpt] scopes for {c} in ext/{ext}.toml and the provider of {} before granting access", u.contract),
        State::Ambiguous => format!("name one of {} as its provider in ext/{ext}.toml", answer.candidates.join(", ")),
        State::Changed => format!("check the program of {provider}, then its sha256 in ext/{provider}.toml"),
    })
}
