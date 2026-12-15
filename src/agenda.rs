//! The agenda: what has a time, per compartment. A person puts a date on a work, an event or
//! a reminder (`cpt agenda add`); cpt keeps it as lines of the audit log (`access:
//! "agenda"`), so a change or a cancellation never erases what was said before, and folds
//! them into what stands now. To it, cpt adds what already carries a date: an agreement's
//! end (`until`).
//!
//! Each entry belongs to one compartment. An agent's session sees its own compartment's agenda
//! only; the person sees every compartment's (the one place where compartments meet is the
//! person).

use crate::{audit, clock, label::CompartmentId};
pub use cpt_services::agenda::Item;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

pub const ACCESS: &str = "agenda";
/// due: a date something must be done by; event: something that happens then (a
/// event); reminder: a time to look at something again.
pub const KINDS: &[&str] = &["due", "event", "reminder"];
const MAX_TITLE: usize = 200;
const MAX_NOTE: usize = 2000;
const MAX_REFS: usize = 10;

/// What a person gives: everything for `add`, only what changes for `change`.
#[derive(Debug, Default, Clone)]
pub struct Spec {
    pub kind: Option<String>,
    pub title: Option<String>,
    pub at: Option<String>,
    pub end: Option<String>,
    pub refs: Option<Vec<String>>,
    pub note: Option<String>,
}

fn clean(what: &str, s: &str, max: usize) -> Result<String, String> {
    let s = s.trim();
    if s.chars().count() > max {
        return Err(format!("{what}: at most {max} characters"));
    }
    if s.chars().any(|c| c.is_control() && c != '\n') {
        return Err(format!("{what}: no control characters"));
    }
    Ok(s.to_owned())
}

/// Unix seconds of a time as given, and whether it is a whole day.
fn when(what: &str, s: &str) -> Result<(i64, bool), String> {
    let t = clock::parse(s).ok_or_else(|| format!("{what} {s:?}: YYYY-MM-DD, or YYYY-MM-DDThh:mm with its zone (Z or +09:00)"))?;
    Ok((t, cpt_services::agenda::all_day(s)))
}

fn random_hex(n: usize) -> Result<String, String> {
    let mut b = vec![0u8; n];
    getrandom::getrandom(&mut b).map_err(|e| format!("no randomness: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn check_ref(root: &Path, c: &CompartmentId, r: &str) -> Result<String, String> {
    let r = clean("a reference", r, 200)?;
    if r.is_empty() || r.contains(char::is_whitespace) {
        return Err(format!("reference {r:?}: one word (work:<id>, case:<case>, ...)"));
    }
    if let Some(w) = r.strip_prefix("work:") {
        if !crate::work::load(root, c)?.contains_key(w) {
            return Err(format!("{c} has no work {w}"));
        }
    }
    Ok(r)
}

fn compartment_of(root: &Path, compartment: &str) -> Result<CompartmentId, crate::CptError> {
    let c = CompartmentId::new(compartment)?;
    if !crate::run::compartments(root)?.iter().any(|(x, _)| x == &c) {
        return Err(crate::CptError::not_found(format!("no compartment {compartment} in this tree")));
    }
    Ok(c)
}

/// Put something on `compartment`'s agenda. Its id.
pub fn add(root: &Path, compartment: &str, s: &Spec, by: &str) -> Result<String, crate::CptError> {
    let c = compartment_of(root, compartment)?;
    let kind = s.kind.as_deref().unwrap_or("due");
    if !KINDS.contains(&kind) {
        return Err(format!("kind {kind:?}: one of {}", KINDS.join(", ")).into());
    }
    let title = clean("the title", s.title.as_deref().unwrap_or_default(), MAX_TITLE)?;
    if title.is_empty() {
        return Err("a title is needed".into());
    }
    let at = s.at.as_deref().ok_or("--at is needed")?;
    let (start, _) = when("--at", at)?;
    if let Some(e) = &s.end {
        if when("--end", e)?.0 < start {
            return Err("it ends before it starts".into());
        }
    }
    let refs = s.refs.clone().unwrap_or_default();
    if refs.len() > MAX_REFS {
        return Err(format!("at most {MAX_REFS} references").into());
    }
    let refs = refs.iter().map(|r| check_ref(root, &c, r)).collect::<Result<Vec<_>, _>>()?;
    let note = s.note.as_deref().map(|n| clean("the note", n, MAX_NOTE)).transpose()?.filter(|n| !n.is_empty());
    let id = format!("a-{}", random_hex(6)?);
    audit::append(
        root,
        &json!({ "tool": "cpt agenda", "access": ACCESS, "allowed": true, "event": "agenda-add", "compartment": c.as_str(),
        "entry": id, "kind": kind, "title": title, "start": at.trim(), "end": s.end.as_deref().map(str::trim), "refs": refs, "note": note, "by": by }),
    )?;
    Ok(id)
}

/// The entry `id` as it stands, wherever it is.
/// The person's (or a rule's) entry `id`, open or closed.
pub fn find(root: &Path, id: &str) -> Result<Item, String> {
    let all = list(root, None, &Window { closed: true, ..Window::default() })?;
    all.into_iter().find(|i| i.id == id && i.source == "person").ok_or_else(|| format!("no agenda entry {id}"))
}

/// Change what an entry says (its title, time, end, references, note).
pub fn change(root: &Path, id: &str, s: &Spec, by: &str) -> Result<Item, String> {
    let i = find(root, id)?;
    let c = CompartmentId::new(&i.compartment)?;
    let mut line =
        json!({ "tool": "cpt agenda", "access": ACCESS, "allowed": true, "event": "agenda-change", "compartment": c.as_str(), "entry": id, "by": by });
    if let Some(k) = &s.kind {
        if !KINDS.contains(&k.as_str()) {
            return Err(format!("kind {k:?}: one of {}", KINDS.join(", ")));
        }
        line["kind"] = json!(k);
    }
    if let Some(t) = &s.title {
        let t = clean("the title", t, MAX_TITLE)?;
        if t.is_empty() {
            return Err("a title is needed".into());
        }
        line["title"] = json!(t);
    }
    let start = match &s.at {
        Some(a) => {
            line["start"] = json!(a.trim());
            when("--at", a)?.0
        }
        None => i.start_unix,
    };
    if let Some(e) = &s.end {
        if e.trim().is_empty() {
            line["end"] = Value::Null;
            line["end_cleared"] = json!(true);
        } else {
            if when("--end", e)?.0 < start {
                return Err("it ends before it starts".into());
            }
            line["end"] = json!(e.trim());
        }
    } else if i.end_unix.is_some_and(|e| e < start) {
        return Err("it would end before it starts: give --end too".into());
    }
    if let Some(r) = &s.refs {
        if r.len() > MAX_REFS {
            return Err(format!("at most {MAX_REFS} references"));
        }
        line["refs"] = json!(r.iter().map(|x| check_ref(root, &c, x)).collect::<Result<Vec<_>, _>>()?);
    }
    if let Some(n) = &s.note {
        line["note"] = json!(clean("the note", n, MAX_NOTE)?);
    }
    if line.as_object().is_some_and(|o| o.len() == 7) {
        return Err("nothing to change".into());
    }
    audit::append(root, &line)?;
    find(root, id)
}

/// Mark an entry done, cancelled, or open again.
pub fn mark(root: &Path, id: &str, state: &str, reason: Option<&str>, by: &str) -> Result<Item, String> {
    let i = find(root, id)?;
    let event = match state {
        "done" => "agenda-done",
        "cancelled" => "agenda-cancel",
        "open" => "agenda-reopen",
        _ => return Err(format!("state {state:?}: done, cancelled or open")),
    };
    if i.state == state {
        return Err(format!("{id} is already {state}"));
    }
    if state == "cancelled" && reason.is_none_or(|r| r.trim().is_empty()) {
        return Err("cancelling says why: --reason".into());
    }
    let reason = reason.map(|r| clean("the reason", r, MAX_NOTE)).transpose()?;
    audit::append(
        root,
        &json!({ "tool": "cpt agenda", "access": ACCESS, "allowed": true, "event": event, "compartment": i.compartment,
        "entry": id, "reason": reason, "by": by }),
    )?;
    find(root, id)
}

/// Which part of the agenda to read.
#[derive(Debug, Default, Clone)]
pub struct Window {
    /// Only these compartments (None: all).
    pub compartments: Option<Vec<CompartmentId>>,
    /// Unix seconds: what ends after `from` and starts before `to`. Overdue entries are
    /// always in.
    pub from: Option<i64>,
    pub to: Option<i64>,
    /// Done and cancelled entries too.
    pub closed: bool,
}

/// The agenda as it stands, earliest first.
pub fn list(root: &Path, compartments: Option<&[CompartmentId]>, w: &Window) -> Result<Vec<Item>, String> {
    let now = clock::now_unix();
    let index = crate::index::load(root)?;
    let mut out = Vec::new();
    let wanted: Vec<CompartmentId> = match compartments.or(w.compartments.as_deref()) {
        Some(cs) => cs.to_vec(),
        None => crate::run::compartments(root)?.into_iter().map(|(c, _)| c).collect(),
    };
    for c in &wanted {
        let mut items = cpt_services::agenda::replay(c.as_str(), index.agenda(c.as_str())?, clock::parse);
        let works = if items.values().any(|i| i.refs.iter().any(|r| r.starts_with("work:"))) { crate::work::load(root, c)? } else { BTreeMap::new() };
        for i in items.values_mut() {
            i.work = i
                .refs
                .iter()
                .find_map(|r| r.strip_prefix("work:"))
                .and_then(|w| works.get(w))
                .map(|w| serde_json::to_value(w.status).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default());
        }
        out.extend(items.into_values());
    }
    // What already has a date: the end of an agreement, for both its compartments.
    for a in crate::agreement::load(root)? {
        let Some(u) = &a.until else { continue };
        let Ok((start_unix, all_day)) = when("until", u) else {
            continue;
        };
        for c in [&a.owner, &a.reader] {
            if wanted.contains(c) {
                out.push(Item {
                    id: format!("agreement:{}", a.id),
                    compartment: c.as_str().to_owned(),
                    kind: "expires".into(),
                    title: format!("agreement {} ends ({} → {})", a.id, a.owner, a.reader),
                    start: u.clone(),
                    start_unix,
                    end: None,
                    end_unix: None,
                    all_day,
                    refs: vec![format!("agreement:{}", a.id)],
                    state: "open".into(),
                    overdue: false,
                    source: "agreement".into(),
                    note: None,
                    work: None,
                    by: None,
                    history: vec![],
                });
            }
        }
    }
    // And the end of a compartment (its until, see crate::expiry).
    for (id, dir) in crate::run::compartments(root)?.into_iter().filter(|(id, _)| wanted.contains(id)) {
        let l = match crate::label::read_text(&dir) {
            Ok(t) => match crate::label::Label::parse(&t) {
                Ok(l) => l,
                Err(_) => continue,
            },
            // A label too long to read could hide its end: said, not passed over.
            Err(e) if crate::label::too_large(&e) => return Err(e.to_string()),
            Err(_) => continue,
        };
        let (Some(u), crate::label::Status::Active) = (&l.until, l.status) else { continue };
        let Ok((start_unix, all_day)) = when("until", u) else { continue };
        let grace = match crate::expiry::grace_days(&l) {
            0 => String::new(),
            n => format!("; then {n} days its sessions only read"),
        };
        out.push(Item {
            id: format!("compartment:{id}"),
            compartment: id.as_str().to_owned(),
            kind: "expires".into(),
            title: format!("compartment {id} ends{grace}"),
            start: u.clone(),
            start_unix,
            end: None,
            end_unix: None,
            all_day,
            refs: vec![format!("compartment:{id}")],
            state: "open".into(),
            overdue: false,
            source: "label".into(),
            note: None,
            work: None,
            by: None,
            history: vec![],
        });
    }
    Ok(cpt_services::agenda::visible(out, now, w.from, w.to, w.closed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_day_ends_at_its_end() {
        let (t, d) = when("x", "2026-12-24").unwrap();
        assert!(d);
        let i = Item {
            id: "a".into(),
            compartment: "c".into(),
            kind: "due".into(),
            title: "t".into(),
            start: "2026-12-24".into(),
            start_unix: t,
            end: None,
            end_unix: None,
            all_day: true,
            refs: vec![],
            state: "open".into(),
            overdue: false,
            source: "person".into(),
            note: None,
            work: None,
            by: None,
            history: vec![],
        };
        assert_eq!(cpt_services::agenda::ends(&i), t + 86_400);
        assert!(when("x", "2026-12-24T09:00").is_err(), "a time without its zone means nothing");
        assert_eq!(when("x", "2026-12-24T09:00+09:00").unwrap(), (t, false));
    }
}
