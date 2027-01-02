//! A proposed label, and writing it again when the label changed while it waited.
//!
//! A proposal is the whole text of a label written against one version of it. When another
//! change is made first, that text would undo it, and is not applied. Where the proposal only
//! adds or takes away entries of `allow` and `devices`, cpt writes the same change against the
//! label as it is, as a **new** proposal, and the old one is superseded: nobody's answer to the
//! old text (the person's, a key's OK, a rule's) counts for the new one. What was added or taken
//! away meanwhile stays so. Any other change waits for the person to reject it.
use super::{changes, frame, insert, locked, sha, shown_in_full, stored, Proposal, State, What};
use crate::frame::lent::{holds, moved, Moved};
use crate::label::Label;
use crate::merge::Removal;
use serde_json::json;
use std::path::Path;

/// Propose `text` as compartment `id`'s whole new label.
pub fn propose_label(root: &Path, state: &Path, id: &str, text: &str, why: &str, by: &str, now: i64) -> Result<Proposal, String> {
    let before = crate::label::text_of(root, id)?;
    let l = Label::parse(text).map_err(|e| format!("the proposed label: {e}"))?;
    if l.compartment.as_str() != id {
        return Err(format!("the proposed label says compartment {:?}, not {id:?}", l.compartment.as_str()));
    }
    if text == before {
        return Err("the proposed label is the label as it is: nothing to propose".into());
    }
    shown_in_full(changes(&before, text).len())?;
    let p = locked(state, |s| insert(root, s, What::Label, id, None, text, sha(&before), moved(&before, text), why, by, now))?;
    frame::compare(root, state, &p, &before, now);
    Ok(p)
}

/// What is left to do of `m` on the label `now`, and the text that does it. `Ok(None)`: it is
/// done already. An error: it cannot be written as entries alone.
fn again(now: &str, m: &Moved) -> Result<Option<(String, Moved)>, String> {
    let l = Label::parse(now).map_err(|e| format!("the label: {e}"))?;
    let left = Moved { add: m.add.iter().filter(|g| !holds(&l, g)).cloned().collect(), take: m.take.iter().filter(|g| holds(&l, g)).cloned().collect() };
    if left == Moved::default() {
        return Ok(None);
    }
    let of = |list: &[crate::label::Given], item: &str| -> Vec<String> { list.iter().filter(|g| g.item == item).filter_map(|g| g.entry.clone()).collect() };
    let mut removals: Vec<Removal> = left.take.iter().map(|g| Removal { path: vec![g.item.clone()], entry: g.entry.clone() }).collect();
    let mut fragment = toml::Table::new();
    let allow = of(&left.add, "allow");
    if !allow.is_empty() {
        fragment.insert("allow".into(), allow.into());
    }
    // A merge unites `allow` alone: another list is replaced whole.
    let devices = of(&left.add, "devices");
    if !devices.is_empty() {
        let gone = of(&left.take, "devices");
        let all: Vec<String> = l.devices.iter().filter(|d| !gone.contains(d)).cloned().chain(devices).collect();
        removals.push(Removal { path: vec!["devices".into()], entry: None });
        fragment.insert("devices".into(), all.into());
    }
    let text = crate::merge::edit(now, Some(&fragment.to_string()), &removals)?.text;
    // Said by what cpt reads of the two texts, not by how the new one was made.
    match moved(now, &text) {
        Some(made) if same(&made, &left) => Ok(Some((text, left))),
        _ => Err("the same change cannot be written into the label as it is".into()),
    }
}

fn same(a: &Moved, b: &Moved) -> bool {
    let set = |v: &[crate::label::Given]| v.iter().cloned().collect::<std::collections::BTreeSet<_>>();
    set(&a.add) == set(&b.add) && set(&a.take) == set(&b.take)
}

/// Write again every waiting proposal of this tree whose label changed since, where its change
/// can be; one whose change is made already is superseded by nothing. Asked wherever proposals
/// are about to be read: the queue's sync, and the tick before the keys.
pub fn renew(root: &Path, state: &Path, now: i64) -> Result<(), String> {
    let tree = crate::store::tree_identity(root)?;
    // The text it is to be written against, where that is another one.
    let stale = |p: &Proposal| {
        let ours = p.what == What::Label && p.state == State::Proposed && p.tree == tree && p.change.is_some();
        ours.then(|| crate::label::text_of(root, &p.compartment).ok()).flatten().filter(|t| sha(t) != p.base_sha256)
    };
    if !stored(state)?.items.iter().any(|p| stale(p).is_some()) {
        return Ok(());
    }
    let made = locked(state, |s| {
        let mut made = Vec::new();
        for i in 0..s.items.len() {
            let old = s.items[i].clone();
            let (Some(before), Some(change)) = (stale(&old), &old.change) else { continue };
            // A record changed since it was made is not written again as a good one.
            if !super::audited(root, &old)? {
                continue;
            }
            let to = match again(&before, change) {
                Ok(Some((text, left))) => {
                    if shown_in_full(changes(&before, &text).len()).is_err() {
                        continue;
                    }
                    let p = insert(root, s, What::Label, &old.compartment, None, &text, sha(&before), Some(left), &old.why, &old.by, now)?;
                    let p = s.items.iter_mut().find(|x| x.id == p.id && x.tree == tree).ok_or("the new proposal is not there")?;
                    p.replaces.extend(old.replaces.iter().cloned().chain([old.id.clone()]));
                    made.push((p.clone(), before));
                    Some(p.id.clone())
                }
                Ok(None) => None,
                Err(_) => continue,
            };
            s.items[i].state = State::Superseded;
            if root.join(crate::ROOT_FILE).is_file() {
                crate::audit::append(
                    root,
                    &json!({ "tool": "cpt proposal", "access": "proposal", "allowed": true, "event": "proposal-superseded", "proposal": old.id,
                    "compartment": old.compartment, "superseded_by": to, "by": "cpt" }),
                )?;
            }
        }
        Ok(made)
    })?;
    for (p, before) in made {
        frame::compare(root, state, &p, &before, now);
    }
    Ok(())
}

/// By the queue's subject of a proposal, and of the note that a rule widened by it, the subjects
/// of those it stands for ([`renew`]): a rule may apply one that was never asked of the person.
pub fn replaces(root: &Path, state: &Path) -> Result<std::collections::HashMap<String, Vec<String>>, String> {
    let tree = crate::store::tree_identity(root)?;
    let subject = |id: &String| format!("proposal:{id}");
    let ours = stored(state)?.items.into_iter().filter(|p| p.tree == tree && !p.replaces.is_empty());
    Ok(ours
        .flat_map(|p| {
            let old: Vec<String> = p.replaces.iter().map(subject).collect();
            [(subject(&p.id), old.clone()), (frame::widen_subject(&p), old)]
        })
        .collect())
}

/// A rule's keys are asked of proposal `id` (`asked`), or all said OK. Until they have, a
/// proposal that stands for this one is the person's: a changed label is no new chance with them.
pub fn keys_asked(root: &Path, state: &Path, id: &str, asked: bool) -> Result<(), String> {
    let tree = crate::store::tree_identity(root)?;
    locked(state, |s| {
        let p = s.items.iter_mut().find(|p| p.tree == tree && p.id == id).ok_or_else(|| format!("no proposal {id}"))?;
        p.keys_asked = asked;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(rest: &str) -> String {
        format!("compartment = \"a\"\n{rest}")
    }

    #[test]
    fn the_same_change_is_written_into_another_label_and_nothing_else() {
        let m = |b: &str, a: &str| moved(&label(b), &label(a)).unwrap();
        let add = m("allow = [\"x\", \"old\"]\n", "allow = [\"x\", \"old\", \"new\"]\n");
        // What went meanwhile stays gone; what came stays; comments stay.
        let now = label("# mine\nallow = [\"x\", \"y\"] # two\n[role.r]\nwrite = []\nshell = false\n");
        let (text, left) = again(&now, &add).unwrap().unwrap();
        assert_eq!(text, now.replace("\"y\"]", "\"y\", \"new\"]"));
        assert_eq!(left, add);
        // Done already: nothing is left.
        assert_eq!(again(&label("allow = [\"new\"]\n"), &add).unwrap(), None);
        // Both ways at once, and of it only what is left.
        let swap = m("allow = [\"x\", \"old\"]\n", "allow = [\"x\", \"new\"]\n");
        let (text, left) = again(&label("allow = [\"old\", \"new\"]\n"), &swap).unwrap().unwrap();
        assert_eq!((Label::parse(&text).unwrap().allow, left.add.len(), left.take.len()), (vec!["new".to_owned()], 0, 1));
        // Another list than allow.
        let speaker = m("allow = []\n", "allow = []\ndevices = [\"speaker\"]\n");
        for now in ["allow = [\"x\"]\n", "allow = [\"x\"]\ndevices = []\n"] {
            let (text, _) = again(&label(now), &speaker).unwrap().unwrap();
            assert_eq!(Label::parse(&text).unwrap().devices, ["speaker"]);
        }
        // A change of anything else has no such form.
        assert_eq!(moved(&label("allow = []\n"), &label("allow = [\"x\"]\nuntil = \"2099-01-01\"\n")), None);
        assert!(again("not toml [", &add).is_err());
    }
}
