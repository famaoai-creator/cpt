//! Oversight of live rules: samples, breakers and the digest.

use super::decide::ledger_path;
use super::holds::{dir, hold_locked, lock, write_json};
use super::matching::agreed_in_a_row;
use super::*;
use crate::audit;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The sampled live decisions still waiting for the person.
pub fn samples(state: &Path) -> Result<Vec<Decided>, String> {
    Ok(ledger(state)?.into_iter().filter(|d| d.sampled && d.agreed.is_none()).collect())
}

/// The person's check of sampled decision `n`. Disagreements past the breaker's limit hold
/// the rule. Returns the hold's scope when one was set.
pub fn check(root: &Path, state: &Path, p: &Policy, n: u64, agree: bool, note: &str, by: &str) -> Result<Option<String>, String> {
    // One locked step, the hold written before the disagreement that trips it: no rule
    // decides live between them, and a crash between them leaves the rule held, not the
    // breaker tripped and the rule live (docs/formal/autonomy A1).
    let _l = lock(state)?;
    let mut l = ledger(state)?;
    let d = l.iter_mut().find(|d| d.n == n && d.sampled).ok_or_else(|| format!("no sampled decision {n}"))?;
    if d.agreed.is_some() {
        return Err(format!("decision {n} was checked already"));
    }
    (d.agreed, d.checked_by, d.note) = (Some(agree), Some(by.into()), Some(note.chars().take(1000).collect()));
    let (rule, subject) = (d.rule.clone(), d.subject.clone());
    let wrong = l.iter().filter(|d| d.rule == rule && d.sampled && d.agreed == Some(false)).count() as u32;
    let scope = (!agree && wrong >= super::accepted::breaker(state, p)?.disagreements()).then(|| format!("rule:{rule}"));
    if let Some(scope) = &scope {
        hold_locked(root, state, scope, &format!("breaker: the person disagreed with sampled decision {n}"), "breaker")?;
    }
    audit::append(
        root,
        &json!({ "tool": "cpt autonomy", "access": "autonomy", "event": "checked", "n": n, "rule": rule, "agreed": agree,
                 "subject": subject, "note": note, "by": by }),
    )?;
    write_json(&ledger_path(state), &l)?;
    Ok(scope)
}

/// After a handoff of a recipe's work: count failures in a row, and hold the recipe when
/// they reach the breaker's limit. Returns the hold's scope when one was set.
pub fn handoff_outcome(root: &Path, state: &Path, p: &Policy, compartment: &str, recipe: &str, delivered: bool) -> Result<Option<String>, String> {
    failures_in_a_row(root, state, p, &format!("{compartment}/{recipe}"), "recipe", delivered, "handoffs failed")
}

/// After what a live rule started (a recording) ended: count failures in a row, and hold
/// the rule when they reach the breaker's limit. Returns the hold's scope when one was set.
pub fn rule_outcome(root: &Path, state: &Path, p: &Policy, rule: &str, ok: bool) -> Result<Option<String>, String> {
    failures_in_a_row(root, state, p, rule, "rule", ok, "runs it started failed")
}

fn failures_in_a_row(root: &Path, state: &Path, p: &Policy, key: &str, kind: &str, ok: bool, what: &str) -> Result<Option<String>, String> {
    let path = dir(state).join("failures.json");
    // Recipes keep their old key (`<c>/<recipe>`); rules are `rule:<id>`.
    let key = if kind == "recipe" { key.to_owned() } else { format!("{kind}:{key}") };
    // One locked step, the hold written before the count that trips it (as in `check`).
    let _l = lock(state)?;
    let mut m: BTreeMap<String, u32> = match fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
        Err(_) => BTreeMap::new(),
    };
    let n = if ok { 0 } else { m.get(&key).copied().unwrap_or(0) + 1 };
    let mut set = None;
    if n > 0 && n >= super::accepted::breaker(state, p)?.failures() {
        let scope = if kind == "recipe" { format!("recipe:{key}") } else { key.clone() };
        if hold_locked(root, state, &scope, &format!("breaker: {n} {what} in a row"), "breaker")? {
            set = Some(scope);
        }
    }
    if n == 0 {
        m.remove(&key);
    } else {
        m.insert(key, n);
    }
    write_json(&path, &m)?;
    Ok(set)
}

/// What happened since `since` (a date or time; default the last 24 hours): for the person
/// watching from the loop.
pub fn digest(state: &Path, p: &Policy, since: &str) -> Result<Value, String> {
    let l = ledger(state)?;
    let recent: Vec<&Decided> = l.iter().filter(|d| d.at.as_str() >= since).collect();
    let mut by_rule: BTreeMap<String, Value> = BTreeMap::new();
    for e in &p.rules {
        let mine: Vec<&Decided> = l.iter().filter(|d| d.rule == e.id).collect();
        let count = |f: &dyn Fn(&&Decided) -> bool| mine.iter().filter(|d| f(d)).count();
        by_rule.insert(
            e.id.clone(),
            json!({
                "decision": e.rule.decision, "compartment": e.rule.compartment, "mode": e.rule.mode, "shadowed_by": e.shadowed_by,
                "live": count(&|d| d.mode == Mode::Live), "shadow": count(&|d| d.mode == Mode::Shadow),
                "shadow_agreed": count(&|d| d.mode == Mode::Shadow && d.agreed == Some(true)),
                "shadow_disagreed": count(&|d| d.mode == Mode::Shadow && d.agreed == Some(false)),
                "sampled_agreed": count(&|d| d.sampled && d.agreed == Some(true)),
                "sampled_disagreed": count(&|d| d.sampled && d.agreed == Some(false)),
                "agreed_in_a_row": agreed_in_a_row(&l, &e.id),
            }),
        );
    }
    Ok(json!({
        "since": since, "owner": p.owner, "decided": recent, "rules": by_rule, "holds": holds(state)?,
        "samples_waiting": samples(state)?.len(), "dropped": p.dropped,
    }))
}
