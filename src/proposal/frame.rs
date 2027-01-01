//! A proposed frame ([`crate::frame`]): what an AI would like the person to delegate.
//! Anything outside a session may propose one; only the person sets it, at the terminal or
//! the console, by applying it. What they read is the difference between the label as it is
//! and the frame, worked out here and not by who proposed it.
//!
//! Also here: what a rule in the shadow would say of a proposed change of the label
//! ([`compare`]), beside what the person answers ([`compared`]). It is a record and applies
//! nothing.
use super::{add, changes, sha, shown_in_full, Proposal, What};
use crate::frame;
use serde_json::{json, Value};
use std::path::Path;

/// The label a frame is read beside, and the frame there is now. A proposal is made against
/// both: with another label, the same frame would delegate something else.
fn now(root: &Path, config: &Path, id: &str) -> Result<(String, Option<String>), crate::CptError> {
    Ok((crate::label::text_of(root, id)?, frame::written(config, id)?))
}

fn base(label: &str, before: &Option<String>) -> String {
    sha(&json!([label, before]).to_string())
}

/// Propose `text` as the whole frame of compartment `id`.
#[allow(clippy::too_many_arguments)] // as the other proposals
pub fn propose_frame(
    root: &Path,
    config: &Path,
    state: &Path,
    id: &str,
    text: &str,
    why: &str,
    known: &dyn Fn(&str) -> bool,
    by: &str,
    at: i64,
) -> Result<Proposal, crate::CptError> {
    super::check_why(why)?;
    let (label, before) = now(root, config, id)?;
    // A frame is a label the compartment could have: cpt would take it as one.
    crate::label::check(root, id, text, known).map_err(|e| crate::CptError { message: format!("the proposed frame: {}", e.message), ..e })?;
    if let Some(what) = crate::label::widens(text, &label) {
        return Err(format!("the proposed frame does not hold the label as it is ({what}): write it as the label with what may be added").into());
    }
    // The same frame again is how what was taken away comes to be delegated again.
    if before.as_deref() == Some(text) && frame::show(root, config, state, id)?["asked"].as_array().is_some_and(Vec::is_empty) {
        return Err("the proposed frame is the frame as it is: nothing to propose".into());
    }
    shown_in_full(changes(&label, text).len())?;
    Ok(add(root, state, What::Frame, id, None, text, base(&label, &before), why, by, at)?)
}

/// What the person reads: the head of it, and the lines under it.
pub(super) fn shown(root: &Path, config: &Path, p: &Proposal) -> (String, Vec<String>) {
    let (label, before) = match now(root, config, &p.compartment) {
        Ok(v) if base(&v.0, &v.1) == p.base_sha256 => v,
        _ => return (format!("set {}'s frame", p.compartment), vec!["(the label or the frame changed since, or cannot be read: reject it)".into()]),
    };
    let lines = changes(&label, &p.text);
    let verb = if before.is_some() { "replace" } else { "set" };
    let head = format!(
        "{verb} the frame of {}: what AI may come to change in its label without asking you. Inside it: the label as it is, and the lines below. Anything \
         past that is asked as now. Changes are still yours to apply; this only marks them. Yours alone, at the terminal or console",
        p.compartment
    );
    (head, if lines.is_empty() { vec!["(nothing beyond the label as it is)".into()] } else { lines })
}

/// The person's apply: the frame is written and accepted as they saw it.
pub(super) fn apply(p: &Proposal, root: &Path, config: &Path, state: &Path, by: &str) -> Result<Value, String> {
    let _label = crate::label::lock(root, &p.compartment)?;
    let (label, before) = now(root, config, &p.compartment)?;
    if base(&label, &before) != p.base_sha256 {
        return Err(format!("the label or the frame of {} changed since {} was written: ask for it again", p.compartment, p.id));
    }
    let file = frame::relative(&p.compartment);
    // The other files keep their standing; this one is accepted as written.
    crate::ext::standing(Some(root), config, state)?;
    let was = before.as_deref().map(sha).unwrap_or_default();
    crate::ext::config_put(Some(root), config, state, &file, &p.text, Some(&was), by)?;
    let h = crate::ext::accept_file(Some(root), config, state, &file, &sha(&p.text), by, &p.id)?;
    // Last: until this is written the frame is held to what was taken away before, or not used.
    frame::taken::start(root, &p.compartment, &label)?;
    Ok(json!({ "proposal": p.id, "frame": config.join(&file), "sha256": h, "accepted": true }))
}

/// The subject a shadow decision on proposal `id` is kept under, by what the rule was asked.
fn subject(op: &str, id: &str) -> String {
    format!("{op}:{id}")
}

/// Ask the person's rules what they would do with the proposed label `p`, and keep it: a change
/// that only narrows (`frame-narrow`), or widens inside the frame (`frame-widen`). Anything
/// else no rule is asked. What cannot be kept is said and stops nothing: the proposal stands.
pub(super) fn compare(root: &Path, state: &Path, p: &Proposal, before: &str, at: i64) {
    use crate::autonomy::{consider, load, record, Ask, Considered, Mode, FRAME_NARROW, FRAME_WIDEN};
    let Some(config) = cpt_client::env::config_dir() else { return };
    let kept = || -> Result<(), String> {
        let op = match frame::judge(&frame::of(root, &config, state, &p.compartment), before, &p.text) {
            frame::Verdict::Narrows => FRAME_NARROW,
            frame::Verdict::Inside => FRAME_WIDEN,
            _ => return Ok(()),
        };
        let policy = load(&config)?;
        let subject = subject(op, &p.id);
        let ask = Ask { decision: "label", compartment: &p.compartment, subject: &subject, what: op, actor: Some("program"), ..Default::default() };
        match consider(state, &policy, &ask, at)? {
            // No rule is live for these (src/autonomy/load.rs); one that were is not recorded as
            // having decided.
            Considered::Rule(r) if r.mode == Mode::Shadow => record(root, state, &policy, &ask, &r, at).map(|_| ()),
            _ => Ok(()),
        }
    };
    if let Err(e) = kept() {
        crate::diag::note("proposal", format!("{}: what a rule would have said of it is not recorded: {e}", p.id));
    }
}

/// The person answered proposal `id`: whether a rule in the shadow agreed.
pub(super) fn compared(state: &Path, id: &str, applied: bool, by: &str) {
    for op in [crate::autonomy::FRAME_NARROW, crate::autonomy::FRAME_WIDEN] {
        // The change is made: a record that cannot be written does not undo it.
        let _ = crate::autonomy::person_decided(state, &["label"], &subject(op, id), if applied { op } else { "reject" }, by);
    }
}
