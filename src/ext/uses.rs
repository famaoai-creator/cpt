//! `cpt ext resolve`: which extension a program uses for a contract, or why none. The files,
//! what the person accepted and the pins are read here; the decision is
//! [`cpt_services::uses::resolve`].

use crate::store::{all_registered, Registered};
use cpt_services::uses::{self, Answer, Need, Registration, State};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// `accepted` says of a registration whether the person accepted it: asked of the bytes that
/// were parsed ([`Registered::sha256`]), so a file changed since is not taken for them.
fn registrations<'a>(all: &'a [Registered], accepted: impl Fn(&Registered) -> bool) -> Vec<Registration<'a>> {
    all.iter().map(|r| Registration { name: &r.name, scopes: &r.scopes, accepted: accepted(r), provides: &r.provides, uses: &r.uses }).collect()
}

/// Whether the person accepted `r` as it is. Also asked for the person at a terminal: what is
/// answered here is run by programs on their own.
fn accepted(state: &Path, r: &Registered) -> bool {
    super::registration_accepted(state, r, false).is_ok()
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
    let regs = registrations(&all, |r| accepted(state, r));
    let consumer = regs.iter().find(|r| r.name == ext).ok_or_else(|| crate::CptError::not_found(format!("extension '{ext}' is not registered")))?;
    let answer = uses::resolve(&regs, consumer, name, c.as_str(), pinned);
    Ok((described(ext, name, c.as_str(), &answer), answer.state == State::Ready))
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
    let regs = registrations(&all, |r| accepted(state, r));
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
                item["need"] = json!(wanted.need);
                item["contract"] = json!(wanted.contract);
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
