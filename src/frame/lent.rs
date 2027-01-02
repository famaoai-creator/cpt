//! What a label was given for a time, by a rule ([`crate::proposal::apply_widening`]: always) or
//! by the person (`days`, where they ask for it), and taking it back.
//!
//! Kept beside what the person took away ([`super::taken`]), where no session writes. It is
//! written before the label is, so that nothing given for a time is without its last moment; and
//! it is taken back at `cpt autonomy tick` and before a session of the compartment starts
//! ([`settle`]), whatever became of a rule since. Taken back counts as taken away: to have it
//! again is asked of the person, whose own word gives it for good.
use crate::label::{gives, Given, Label};
use crate::merge::Removal;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lent {
    /// The proposal it came by; `edit-<unix second>` for a change the person wrote.
    pub proposal: String,
    /// Who gave it: a rule (`policy:<rule> ...`) or the person.
    pub by: String,
    /// The unix second from which it is over.
    pub until: i64,
    pub given: Vec<Given>,
}

/// The longest the person gives something for, in days. A rule's is shorter
/// ([`crate::autonomy::WIDEN_DAYS_MAX`]).
pub const DAYS_MAX: u32 = 366;

/// How long what a change of a label adds is given for.
#[derive(Debug, Clone)]
pub struct Term {
    /// What it comes by ([`Lent::proposal`]).
    pub source: String,
    /// The unix second from which it is over.
    pub until: i64,
}

impl Term {
    /// `days` from `now`, for the change `source`.
    pub fn days(source: &str, days: u64, now: i64) -> Result<Term, crate::CptError> {
        if !(1..=u64::from(DAYS_MAX)).contains(&days) {
            return Err(crate::CptError::usage(format!("days is 1 to {DAYS_MAX}")));
        }
        Ok(Term { source: source.into(), until: now + days as i64 * 86_400 })
    }

    /// The `days` of a change of a label the person wrote (`null`: for good).
    pub fn of_edit(days: &serde_json::Value, now: i64) -> Result<Option<Term>, crate::CptError> {
        match days {
            serde_json::Value::Null => Ok(None),
            d => Term::days(&format!("edit-{now}"), d.as_u64().unwrap_or(0), now).map(Some),
        }
    }
}

/// What a change of a label does, where entries of lists (`allow`, `devices`) are all of it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Moved {
    pub add: Vec<Given>,
    pub take: Vec<Given>,
}

/// What a change from `before` to `after` adds and takes away, if entries of lists are all it
/// does: to the letter of what cpt reads.
pub fn moved(before: &str, after: &str) -> Option<Moved> {
    let (mut b, mut a) = (Label::parse(before).ok()?, Label::parse(after).ok()?);
    let m = Moved { add: gives(&b, &a), take: gives(&a, &b) };
    for (l, gone) in [(&mut a, &m.add), (&mut b, &m.take)] {
        for g in gone {
            let e = g.entry.as_ref()?;
            list(l, &g.item)?.retain(|x| x != e);
        }
    }
    (m != Moved::default() && a == b).then_some(m)
}

/// What a change from `before` to `after` adds, if that is all it does: what taking the entries
/// out again undoes.
pub fn entries(before: &str, after: &str) -> Option<Vec<Given>> {
    moved(before, after).filter(|m| m.take.is_empty()).map(|m| m.add)
}

fn list<'a>(l: &'a mut Label, item: &str) -> Option<&'a mut Vec<String>> {
    match item {
        "allow" => Some(&mut l.allow),
        "devices" => Some(&mut l.devices),
        _ => None,
    }
}

pub(crate) fn holds(l: &Label, g: &Given) -> bool {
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

/// Before a change of the label is written, under its lock: what it adds is given until the end
/// of `term`. Only what adds entries is, and nothing that is there already.
pub(crate) fn add(root: &Path, id: &str, before: &str, after: &str, by: &str, term: Term) -> Result<Lent, String> {
    let given = entries(before, after).ok_or(
        "only a change that adds entries to allow or devices, and does nothing else, is given for days (what is there already is taken out first, then added)",
    )?;
    let l = Lent { proposal: term.source, by: by.into(), until: term.until, given };
    let mut all = of(root, id)?;
    // A write of the same that never came is started again.
    all.retain(|x| x.proposal != l.proposal || x.given != l.given);
    all.push(l.clone());
    write(root, id, &all)?;
    Ok(l)
}

/// cpt wrote the label; `lent`: what this write gave for a time. Under its lock. An entry that
/// went is no longer for a time; nor is one that another write put in where it was not: that one
/// is for good. One that is in neither text waits for the write it was recorded for.
pub(crate) fn wrote(root: &Path, id: &str, before: &str, after: &str, lent: Option<&Lent>) -> Result<(), String> {
    let mut all = of(root, id)?;
    let (Ok(b), Ok(a)) = (Label::parse(before), Label::parse(after)) else { return Ok(()) };
    let was = all.clone();
    for l in &mut all {
        let own = Some(&*l) == lent;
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

/// What compartment `id` has for a time, for `cpt label show`; `null`: that cannot be read.
pub fn show(root: &Path, id: &str) -> serde_json::Value {
    let row = |l: Lent| serde_json::json!({ "what": super::taken::said(&l.given), "until": crate::clock::rfc3339(l.until), "by": l.by });
    of(root, id).map(|all| all.into_iter().map(row).collect()).unwrap_or(serde_json::Value::Null)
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
        if let Err(e) = crate::queue::inform_once(root, state, &c, &format!("label-over:{}:{what}", l.proposal), &title, now) {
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
