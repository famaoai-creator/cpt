//! Holds: who stops what, and lifting them. Also the autonomy state folder (`dir`), its lock
//! and the JSON writer that the ledger and oversight share.

use super::*;
use crate::audit;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

// ---- holds ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hold {
    pub scope: String,
    pub reason: String,
    pub by: String,
    pub at: String,
}

impl Hold {
    /// Whether cpt put it by itself (a matter's or a write's outcome, a breaker, an update),
    /// not a person or a program that asked for it.
    pub fn by_cpt(&self) -> bool {
        ["matter", "act", "breaker", "cpt"].contains(&self.by.as_str())
    }
}

pub(super) fn dir(state: &Path) -> PathBuf {
    state.join("autonomy")
}

fn holds_path(state: &Path) -> PathBuf {
    dir(state).join("holds.json")
}

/// A scope: `all`, `compartment:<c>`, `recipe:<c>/<recipe>`, `decision:<d>`, `rule:<id>`,
/// `source:<c>/<source>`.
pub fn check_scope(scope: &str) -> Result<(), String> {
    let ok = match scope.split_once(':') {
        None => scope == "all",
        Some(("compartment", c)) => crate::label::CompartmentId::new(c).is_ok(),
        Some(("recipe" | "source" | "process" | "matter", x)) => {
            x.split_once('/').is_some_and(|(c, r)| crate::label::CompartmentId::new(c).is_ok() && !r.is_empty())
        }
        Some(("decision", d)) => DELEGABLE.contains(&d) || PLANNED.contains(&d),
        // An extension's own scope, which the extension checks (`cpt hold list`):
        // `ext:<name>/<c>`, or something of it, `ext:<name>/<c>/<id>`.
        Some(("ext", x)) => {
            let mut parts = x.splitn(3, '/');
            let (name, c, id) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next());
            crate::name::ok(name) && crate::label::CompartmentId::new(c).is_ok() && id.is_none_or(crate::name::id_ok)
        }
        Some(("rule", id)) => id.starts_with("r-") && id.len() == 14,
        // A loop of <config>/loops.toml (cpt loop run checks it).
        Some(("loop", name)) => crate::loops::name_ok(name),
        // An update of <config>/updates.toml (cpt update run checks it; a failed check holds it).
        Some(("update", name)) => crate::name::ok(name),
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(format!("scope {scope:?}: all, compartment:<c>, recipe:<c>/<recipe>, source:<c>/<source>, process:<c>/<name>, matter:<c>/<id>, decision:<d>, rule:<id>, loop:<name>, update:<name> or ext:<name>/<c>[/<id>]"))
    }
}

pub fn holds(state: &Path) -> Result<Vec<Hold>, String> {
    match fs::read(holds_path(state)) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", holds_path(state).display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("cannot read {}: {e}", holds_path(state).display())),
    }
}

pub(super) fn write_json(path: &Path, v: &impl Serialize) -> Result<(), String> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).map_err(|e| format!("cannot create {}: {e}", p.display()))?;
    }
    crate::channel::write_json(path, &serde_json::to_value(v).map_err(|e| e.to_string())?)
}

/// Hold a scope. Holding only narrows, so anyone may: a person, a program, a breaker.
/// Returns false when the scope was already held.
pub fn hold(root: &Path, state: &Path, scope: &str, reason: &str, by: &str) -> Result<bool, String> {
    check_scope(scope)?;
    if reason.trim().is_empty() {
        return Err("give a reason".into());
    }
    let _l = lock(state)?;
    hold_locked(root, state, scope, reason, by)
}

/// [`hold`], with the autonomy lock held by the caller.
pub(super) fn hold_locked(root: &Path, state: &Path, scope: &str, reason: &str, by: &str) -> Result<bool, String> {
    let mut h = holds(state)?;
    if h.iter().any(|x| x.scope == scope) {
        return Ok(false);
    }
    let at = crate::clock::rfc3339(crate::clock::now_unix());
    h.push(Hold { scope: scope.into(), reason: reason.chars().take(500).collect(), by: by.into(), at });
    write_json(&holds_path(state), &h)?;
    audit::append(root, &json!({ "tool": "cpt hold", "access": "autonomy", "event": "hold", "scope": scope, "reason": reason, "by": by }))?;
    Ok(true)
}

/// Do `f` under the holds' lock; with `check`, only while rule `id` itself is not held
/// (`rule:<id>`): what changes a rule's id must not leave its hold behind.
pub fn unless_rule_held<T>(state: &Path, id: &str, check: bool, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let _l = lock(state)?;
    let own = format!("rule:{id}");
    if let Some(h) = holds(state)?.into_iter().find(|h| check && h.scope == own) {
        return Err(format!("rule {id} is held ({}): look at why and lift it first (cpt unhold {own})", h.reason));
    }
    f()
}

/// Why rule `e` may not lift the hold on `scope`, if it may not: every hold at once, a hold
/// on the lifting itself, or on a rule that lifts holds (its own among them: a breaker that
/// held it stays until the person lifts it, and two such rules never free each other).
pub(super) fn unhold_refused(p: &Policy, e: &Effective, scope: &str) -> Option<String> {
    if scope == "all" || scope == "decision:unhold" {
        return Some(format!("a rule does not lift the hold on {scope}: the person does (cpt unhold {scope})"));
    }
    if let Some(id) = scope.strip_prefix("rule:") {
        if id == e.id || p.rules.iter().any(|x| x.id == id && x.covers("unhold")) {
            return Some(format!("a rule does not lift a hold on a rule that lifts holds ({scope}): the person does"));
        }
    }
    None
}

/// Lift a hold: the person's, or a live `unhold` rule's (the caller decides which; see
/// [`consider`] for what no rule lifts).
pub fn unhold(root: &Path, state: &Path, scope: &str, by: &str) -> Result<bool, String> {
    let _l = lock(state)?;
    lift_locked(root, state, |x| x.scope == scope, scope, by, None)
}

/// Lift `seen`, the hold live `unhold` rule `rule` decided to lift, as `by`: under the lock,
/// only if it is still that very hold (one the person placed since is not lifted on a
/// decision about another), and only while nothing holds the lifting now (every hold,
/// `decision:unhold`, the rule): a hold placed after the decision still stops it.
pub fn unhold_by_rule(root: &Path, state: &Path, seen: &Hold, rule: &str, by: &str) -> Result<bool, String> {
    let _l = lock(state)?;
    let own = format!("rule:{rule}");
    if let Some(x) = holds(state)?.into_iter().find(|x| x.scope == "all" || x.scope == "decision:unhold" || x.scope == own) {
        return Err(format!("held ({}): {}; the person lifts it", x.scope, x.reason));
    }
    lift_locked(root, state, |x| x == seen, &seen.scope, by, None)
}

/// Lift `seen`, a hold cpt put itself, because what it was put for has ended (`why`, kept in
/// the log): under the lock, only if it is still that very hold, and only while neither every
/// hold nor `decision:unhold` stands — a person who stopped all lifting is not overruled.
pub fn unhold_ended(root: &Path, state: &Path, seen: &Hold, by: &str, why: &str) -> Result<bool, String> {
    let _l = lock(state)?;
    if holds(state)?.iter().any(|x| x.scope == "all" || x.scope == "decision:unhold") {
        return Ok(false);
    }
    lift_locked(root, state, |x| x == seen, &seen.scope, by, Some(why))
}

/// [`unhold`], with the autonomy lock held by the caller: the holds `which` takes, lifted.
fn lift_locked(root: &Path, state: &Path, which: impl Fn(&Hold) -> bool, scope: &str, by: &str, why: Option<&str>) -> Result<bool, String> {
    let mut h = holds(state)?;
    let n = h.len();
    h.retain(|x| !which(x));
    if h.len() == n {
        return Ok(false);
    }
    write_json(&holds_path(state), &h)?;
    let mut line = json!({ "tool": "cpt unhold", "access": "autonomy", "event": "unhold", "scope": scope, "by": by });
    if let Some(why) = why {
        line["reason"] = json!(why);
    }
    audit::append(root, &line)?;
    Ok(true)
}

/// The hold that covers any of `scopes`, if one does.
pub fn held(state: &Path, scopes: &[String]) -> Result<Option<Hold>, String> {
    Ok(held_in(&holds(state)?, scopes).cloned())
}

/// [`held`], among the holds `h` as [`holds`] read them.
pub(super) fn held_in<'a>(h: &'a [Hold], scopes: &[String]) -> Option<&'a Hold> {
    h.iter().find(|h| h.scope == "all" || scopes.contains(&h.scope))
}

pub(super) fn lock(state: &Path) -> Result<crate::platform::Locked, String> {
    let d = dir(state);
    fs::create_dir_all(&d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
    let f = crate::platform::lock_file(&d.join(".lock"))?;
    Ok(f)
}
