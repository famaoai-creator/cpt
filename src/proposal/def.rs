//! Proposals of compartment definitions, kept apart from the proposal store and the
//! person's other configuration proposals.

use super::{add, sha, shown_in_full, Proposal, What};
use crate::label::CompartmentId;
use std::path::Path;

/// Propose `text` as the whole of a definition of compartment `c` (its type and name are
/// the text's head). `was`: the definition's sha256 the proposer read, if it read one: a
/// definition changed since is not proposed over. Nothing changes until the person, or a live
/// `define` rule for `c`, applies it.
#[allow(clippy::too_many_arguments)]
pub fn propose_def(
    root: &Path,
    state: &Path,
    c: &CompartmentId,
    text: &str,
    was: Option<&str>,
    why: &str,
    by: &str,
    now: i64,
) -> Result<Proposal, crate::CptError> {
    if !root.join(crate::ROOT_FILE).is_file() {
        return Err(format!("{} is not a managed tree: a proposed definition is audited there", root.display()).into());
    }
    if let cpt_core::actor::Actor::Session(Some(run)) = cpt_core::actor::Actor::parse(by) {
        if run.is_empty() {
            return Err("a session needs a cpt run launch to propose a definition".into());
        }
        // Every session of the compartment reads a definition: never from what this
        // session read of another compartment (that goes by share or release).
        if let Some(o) = crate::origin::of_session(root, run)?.into_iter().find(|o| &o.owner != c) {
            return Err(crate::CptError::refused(format!(
                        "this session read information of '{}' (agreement {}): a definition of {c} is not proposed from it; write what you found in your report instead",
                        o.owner, o.agreement
                    )));
        }
    }
    if why.chars().any(char::is_control) {
        return Err("give the reason in one line without control characters".into());
    }
    let h = crate::defs::check(text)?;
    let (_, before) = crate::defs::current(root, c, &h)?;
    let before =
        before.map(|b| String::from_utf8(b).map_err(|_| format!("{} '{}' of '{c}' is not UTF-8 text; a person fixes it", h.kind, h.name))).transpose()?;
    let base = before.as_deref().map(sha).unwrap_or_default();
    if let Some(w) = was.filter(|w| *w != base) {
        return Err(format!(
            "{} '{}' of '{c}' is {} now, not {w}: read it again (cpt def show) and propose from it",
            h.kind,
            h.name,
            if base.is_empty() { "gone" } else { &base[..12] }
        )
        .into());
    }
    if before.as_deref() == Some(text) {
        return Err("the proposed definition is the definition as it is: nothing to propose".into());
    }
    shown_in_full(cpt_services::proposal::definition_changes(before.as_deref().unwrap_or_default(), text).len())?;
    add(root, state, What::Def, c.as_str(), None, text, base, why, by, now).map_err(Into::into)
}

/// Where a proposed definition is kept, relative to the managed root.
pub(super) fn def_relative(root: &Path, p: &Proposal) -> Result<(crate::defs::Head, String), String> {
    let h = crate::defs::check(&p.text)?;
    let c = CompartmentId::new(&p.compartment)?;
    let (path, _) = crate::defs::current(root, &c, &h).map_err(|e| e.to_string())?;
    Ok((h, path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/")))
}
