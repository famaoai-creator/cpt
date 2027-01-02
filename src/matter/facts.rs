//! A person's fact (`from = "person"`) a `move` rule lets a program record: what the rule must
//! name, and that the fact can only end the matter (docs/formal/work/delegated_fact.py).

use super::*;
use crate::process::Process;

/// What a `move` rule's `what` starts with to let a program record a person's fact: then
/// `<process>/<fact>`, whole. A state's name holds no `:`, so the two are never confused.
pub const FACT: &str = "fact:";

/// Whether `what` names a fact as a rule must: `fact:<process>/<fact>`, without a wildcard.
pub fn named(what: &str) -> bool {
    what.strip_prefix(FACT).and_then(|w| w.split_once('/')).is_some_and(|(p, f)| crate::process::name_ok(p) && crate::process::name_ok(f))
}

/// An active matter, its process, and where the declaration says fact `name` comes from.
pub(super) fn declared(root: &Path, config: &Path, c: &Compartment, matter: &str, name: &str) -> Result<(Matter, Process, From), crate::CptError> {
    let m = load(root, &c.id)?.remove(matter).ok_or_else(|| crate::CptError::not_found(format!("no matter {matter} in {}", c.id)))?;
    if m.status != Status::Active {
        return Err(format!("matter {matter} is {:?}", m.status).to_lowercase().into());
    }
    let (p, _) = declaration(config, c, &m.process)?;
    let origin = p.fact.get(name).ok_or_else(|| format!("process '{}' declares no fact {name:?}", p.name))?.origin()?;
    Ok((m, p, origin))
}

/// Refused unless the fact, recorded by a rule, ends the matter from the state it is in, and
/// nothing holds the matter: anything else a person's fact does stays the person's.
pub(super) fn ends(state: &Path, c: &Compartment, m: &Matter, p: &Process, name: &str, value: &Value) -> Result<(), crate::CptError> {
    if let Some(h) = crate::autonomy::held(state, &scopes(&c.id, &m.process, &m.id))? {
        return Err(format!("held ({}): {}; no rule records a fact of matter {}", h.scope, h.reason, m.id).into());
    }
    let level = cpt_work::matter::DELEGATED.to_owned();
    let f = FactRec { id: String::new(), name: name.into(), level, by: String::new(), value: check_value(value)?, seq: 0 };
    if p.leaving(&m.state).any(|(_, e)| cpt_work::matter::takes(p, m, e, &f)) {
        return Ok(());
    }
    Err(crate::CptError::people_only(format!(
        "fact {name:?} is a person's: with this value it does not end matter {} from state {}, and a rule records it only where it does; a person gives it at a terminal",
        m.id, m.state
    )))
}

/// What a rule must name for a program to record fact `name` of `matter`; `None` when the
/// fact is no person's. Refused here when no rule could, before one is asked (and counted).
pub fn to_delegate(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &Compartment,
    matter: &str,
    name: &str,
    value: &Value,
) -> Result<Option<String>, crate::CptError> {
    let (m, p, origin) = declared(root, config, c, matter, name)?;
    if origin != From::Person {
        return Ok(None);
    }
    ends(state, c, &m, &p, name, value)?;
    Ok(Some(format!("{FACT}{}/{name}", m.process)))
}

/// What a rule's decision on the fact is about, and its value: what the person's is compared with.
pub fn subject(c: &Compartment, matter: &str, name: &str, value: &Value) -> Result<(String, String), crate::CptError> {
    // The same values in another order are the same.
    let values: BTreeMap<String, Value> = check_value(value)?.into_iter().collect();
    Ok((format!("{}:{matter}/{name}", c.id), audit::sha256_hex(json!(values).to_string().as_bytes())))
}

/// Record a fact the person gives, and mark what a rule in the shadow said of it agreed or not.
#[allow(clippy::too_many_arguments)]
pub fn by_person(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &Compartment,
    matter: &str,
    name: &str,
    value: &Value,
    by: &str,
) -> Result<String, crate::CptError> {
    let fact = give_fact(root, config, state, c, matter, name, value, Recorder::Person, by)?;
    let (subject, said) = subject(c, matter, name, value)?;
    crate::autonomy::person_decided(state, &["move"], &subject, &said, by)?;
    Ok(fact)
}
