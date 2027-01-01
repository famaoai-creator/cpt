//! What a rule gave a label for a time ([`crate::proposal::apply_widening`]), and taking it back.
//!
//! Kept beside what the person took away ([`super::taken`]), where no session writes. It is
//! written before the label is, so that nothing a rule gives is without its last moment; and
//! it is taken back at `cpt autonomy tick` and before a session of the compartment starts
//! ([`settle`]), whatever became of the rule since. Taken back counts as taken away: to have it
//! again is asked of the person, whose own word gives it for good.
use crate::label::{gives, Given, Label};
use crate::merge::Removal;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lent {
    pub proposal: String,
    /// The rule that gave it (`policy:<rule> ...`).
    pub by: String,
    /// The unix second from which it is over.
    pub until: i64,
    pub given: Vec<Given>,
}

/// What a change from `before` to `after` adds, if entries of lists (`allow`, `devices`) are all
/// it does: what taking the entries out again undoes, to the letter of what cpt reads.
pub fn entries(before: &str, after: &str) -> Option<Vec<Given>> {
    let (b, a) = (Label::parse(before).ok()?, Label::parse(after).ok()?);
    let given = gives(&b, &a);
    let mut back = a;
    for g in &given {
        let e = g.entry.as_ref()?;
        list(&mut back, &g.item)?.retain(|x| x != e);
    }
    (!given.is_empty() && back == b).then_some(given)
}

fn list<'a>(l: &'a mut Label, item: &str) -> Option<&'a mut Vec<String>> {
    match item {
        "allow" => Some(&mut l.allow),
        "devices" => Some(&mut l.devices),
        _ => None,
    }
}

fn holds(l: &Label, g: &Given) -> bool {
    let of = match g.item.as_str() {
        "allow" => &l.allow,
        "devices" => &l.devices,
        _ => return false,
    };
    g.entry.as_ref().is_some_and(|e| of.contains(e))
}

fn file(root: &Path, id: &str) -> PathBuf {
    root.join(crate::audit::AUDIT_DIR).join("label").join(format!("{id}.lent.json"))
}

const MAX: u64 = 4 * crate::label::MAX_LABEL_BYTES as u64;

/// What compartment `id`'s label has for a time.
pub fn of(root: &Path, id: &str) -> Result<Vec<Lent>, String> {
    let path = file(root, id);
    match cpt_client::files::read_file_at_most(&path, MAX) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn write(root: &Path, id: &str, all: &[Lent]) -> Result<(), String> {
    crate::channel::write_json(&file(root, id), &serde_json::to_value(all).map_err(|e| format!("what {id} has for a time: {e}"))?)
}

/// Before a rule's widening is written, under the label's lock ([`crate::label::lend`]).
pub(crate) fn add(root: &Path, id: &str, l: Lent) -> Result<(), String> {
    let mut all = of(root, id)?;
    all.retain(|x| x.proposal != l.proposal);
    all.push(l);
    write(root, id, &all)
}

/// cpt wrote the label, in the name of `by`. Under its lock. An entry that went is no longer for
/// a time; nor is one that somebody else put in where it was not: that one is theirs. One that
/// is in neither text waits for the rule's own write, recorded first.
pub fn wrote(root: &Path, id: &str, before: &str, after: &str, by: &str) -> Result<(), String> {
    let mut all = of(root, id)?;
    let (Ok(b), Ok(a)) = (Label::parse(before), Label::parse(after)) else { return Ok(()) };
    let was = all.clone();
    for l in &mut all {
        let own = l.by == by;
        l.given.retain(|g| match (holds(&b, g), holds(&a, g)) {
            (true, now) => now,
            (false, now) => own || !now,
        });
    }
    all.retain(|l| !l.given.is_empty());
    if all == was {
        return Ok(());
    }
    write(root, id, &all)
}

/// Take back what is over at unix second `now`, and tell the person: one answer for each
/// proposal it came by. An error: it could not be taken back, and the compartment is not to be
/// used as if it had been.
pub fn settle(root: &Path, state: &Path, id: &str, now: i64) -> Result<Vec<serde_json::Value>, crate::CptError> {
    let due = |all: Vec<Lent>| -> Vec<Lent> { all.into_iter().filter(|l| l.until <= now).collect() };
    // Most compartments have nothing for a time: no lock for them.
    if due(of(root, id)?).is_empty() {
        return Ok(Vec::new());
    }
    let over = {
        let _label = crate::label::lock(root, id)?;
        let mut over = due(of(root, id)?);
        // A write that never came, or an entry taken out by hand: over, with nothing to tell.
        let label = Label::parse(&crate::label::text_of(root, id)?)?;
        for l in &mut over {
            l.given.retain(|g| holds(&label, g));
        }
        over.retain(|l| !l.given.is_empty());
        for l in &over {
            crate::label::take_back(root, id, &removals(&l.given), &l.by)?;
        }
        let mut rest = of(root, id)?;
        rest.retain(|l| l.until > now);
        write(root, id, &rest)?;
        over
    };
    let c = crate::CompartmentId::new(id)?;
    let mut out = Vec::new();
    for l in over {
        let what = super::taken::said(&l.given);
        let title = format!(
            "{id}'s label no longer has {what}: what {} gave it for a time ({}) is over. To have it for good, have it proposed again (it is asked of you) \
             or use cpt label edit",
            l.by, l.proposal
        );
        // It is taken back and in the audit log: a queue that cannot be written does not undo it.
        if let Err(e) = crate::queue::inform_once(root, state, &c, &format!("label-over:{}", l.proposal), &title, now) {
            crate::diag::note("label", format!("{title} (not told in the queue: {e})"));
        }
        out.push(serde_json::json!({ "decision": "label", "compartment": id, "taken_back": what, "proposal": l.proposal, "by": l.by }));
    }
    Ok(out)
}

fn removals(given: &[Given]) -> Vec<Removal> {
    given.iter().map(|g| Removal { path: vec![g.item.clone()], entry: g.entry.clone() }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_change_that_adds_entries_can_be_given_for_a_time() {
        let label = |rest: &str| format!("compartment = \"a\"\n{rest}");
        let one = label("allow = [\"claude\"]\n");
        let given = entries(&one, &label("allow = [\"claude\", \"codex\"]\ndevices = [\"speaker\"]\n")).unwrap();
        assert_eq!(super::super::taken::said(&given), "allow \"codex\", devices \"speaker\"");
        for other in [
            "allow = [\"claude\"]\n",
            "allow = [\"codex\"]\n",
            "allow = [\"claude\", \"codex\"]\n[talk]\nmessages = 1\n",
            "allow = [\"claude\", \"codex\"]\nuntil = \"2027-03-31\"\n",
            "allow = [\"claude\", \"codex\"]\n[role.r]\nconnections = []\nwrite = []\nshell = false\ndevices = []\n",
        ] {
            assert_eq!(entries(&one, &label(other)), None, "{other}");
        }
    }
}
