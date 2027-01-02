//! What was turned down of a label's widening, or of proposed rules, and that it stays so.
//!
//! The person rejected a proposal, or a key a rule asked of it did not say OK: what it added is
//! the person's to give from then on, in whatever proposal it comes again, for whatever reason,
//! and whatever else changed in the label meanwhile. Read from the proposals themselves, so that
//! there is no second record to agree with them. It is over once the person applies a
//! proposal that adds it, after that.
use super::{locked, Proposal, State, What};
use crate::autonomy::Rule;
use crate::frame::rules::taken::{holds as holds_rule, overlap as overlap_rules};
use crate::label::{Given, Label};
use cpt_core::actor::Actor;
use cpt_services::act::KeyNo;
use std::path::Path;

/// How much of a key's words the person is shown with the question (characters).
const SHOWN: usize = 1000;

/// Whether the two entries give some of the same: the same one, or one that holds the other.
fn overlap(a: &Given, b: &Given) -> bool {
    let (Some(x), Some(y)) = (&a.entry, &b.entry) else { return false };
    let holds = |x: &String, y: &String| crate::label::covers(x, y) || crate::egress::allowed(std::slice::from_ref(x), y);
    a.item == b.item && if a.item == "allow" { holds(x, y) || holds(y, x) } else { x == y }
}

/// Whether `x` adds `g`. One kept without its change (an older cpt's, or one of more than
/// entries) says only what its label holds: that may have been there before, and counts.
fn adds(x: &Proposal, g: &Given) -> bool {
    match &x.change {
        Some(m) => m.add.iter().any(|a| overlap(a, g)),
        None => Label::parse(&x.text).is_ok_and(|l| crate::label::entries_of(&l).iter().any(|a| overlap(a, g))),
    }
}

fn by_person(x: &Proposal) -> bool {
    x.decided_by.as_deref().is_some_and(|by| Actor::parse(by).speaks_for_operator())
}

/// The proposals that were turned down and add some of `given`, which `p` adds, and that the
/// person did not give since. `p` itself is one of them once a key said no to it.
pub(super) fn of<'a>(items: &'a [Proposal], p: &Proposal, given: &[Given]) -> Vec<&'a Proposal> {
    let ours = |x: &Proposal| x.what == What::Label && x.tree == p.tree && x.compartment == p.compartment;
    standing(items, p, given, ours, adds, |x, g| x.change.as_ref().is_some_and(|m| m.add.contains(g)))
}

/// [`of`], for proposed rules: one turned down stands against a rule that some request may be
/// for both of. The policy is one for every tree, and so is what was said of it.
pub(super) fn of_rules<'a>(items: &'a [Proposal], p: &Proposal, rules: &[Rule]) -> Vec<&'a Proposal> {
    let of = |x: &Proposal| super::rules_of(&x.text);
    let same = |x: &Rule, r: &Rule| x.compartment == r.compartment || x.compartment == "*";
    // One that cannot be read says nothing of what it was for, and counts.
    let adds = |x: &Proposal, r: &Rule| of(x).map_or(true, |all| all.iter().any(|x| same(x, r) && overlap_rules(x, r)));
    let gives = |x: &Proposal, r: &Rule| of(x).is_ok_and(|all| all.iter().any(|x| same(x, r) && holds_rule(x, r)));
    standing(items, p, rules, |x| x.what == What::Policy, adds, gives)
}

/// The proposals among those that are `ours` that were turned down and add (`adds`) some of
/// `given`, where the person applied none after that which gives it (`gives`).
fn standing<'a, G>(
    items: &'a [Proposal],
    p: &Proposal,
    given: &[G],
    ours: impl Fn(&Proposal) -> bool,
    adds: impl Fn(&Proposal, &G) -> bool,
    gives: impl Fn(&Proposal, &G) -> bool,
) -> Vec<&'a Proposal> {
    let no = |x: &Proposal| match x.state {
        State::Rejected => true,
        State::Applied if by_person(x) => false,
        _ => x.key_no.is_some() || (x.keys_asked && (x.id != p.id || x.tree != p.tree)),
    };
    let gave = |x: &&Proposal, g: &G| x.state == State::Applied && by_person(x) && gives(x, g);
    let since = |g: &G| items.iter().filter(|x| ours(x)).filter(|x| gave(x, g)).map(|x| x.turn).max();
    let given: Vec<(&G, Option<u64>)> = given.iter().map(|g| (g, since(g))).collect();
    let stands = |x: &&Proposal| given.iter().any(|(g, since)| adds(x, g) && since.is_none_or(|t| x.turn >= t));
    items.iter().filter(|x| ours(x)).filter(|x| no(x)).filter(stands).collect()
}

/// The place of a word said now on one of `items`.
pub(super) fn turn(items: &[Proposal]) -> u64 {
    items.iter().map(|x| x.turn).max().unwrap_or_default() + 1
}

/// A key's word on proposal `id`, kept by `f`. One that comes after the person's answer does not
/// move the place of that answer.
pub(super) fn key_said(root: &Path, state: &Path, id: &str, f: impl FnOnce(&mut Proposal)) -> Result<(), String> {
    let tree = crate::store::tree_identity(root)?;
    locked(state, |s| {
        let turn = turn(&s.items);
        let p = s.items.iter_mut().find(|p| p.tree == tree && p.id == id).ok_or_else(|| format!("no proposal {id}"))?;
        if !matches!(p.state, State::Applied | State::Rejected) {
            p.turn = turn;
        }
        f(p);
        Ok(())
    })
}

/// For the question: who turned down what `p` adds (`all`: [`of`]), and the words of the key
/// that did last, marked as an AI's. Empty: nobody did.
pub(super) fn said(all: &[&Proposal], p: &Proposal) -> String {
    let mut out = String::new();
    if let Some(x) = all.iter().filter(|x| x.state == State::Rejected).max_by_key(|x| x.turn) {
        out.push_str(&format!("\nYou rejected this, or a part of it, before ({}): no rule applies it, you decide.", x.id));
    }
    if let Some((x, no)) = all.iter().filter_map(|x| x.key_no.as_ref().map(|n| (x, n))).max_by_key(|(x, _)| x.turn) {
        out.push_str(&format!(
            "\nThe key '{}' of rule {} did not say OK to {}: no rule applies it, you decide. What the key said (an AI's reading, not checked): {}",
            no.key,
            no.rule,
            if x.id == p.id { "this".to_owned() } else { format!("this, or a part of it, before ({})", x.id) },
            no.text
        ));
    }
    out
}

/// Keep that key `no.key` said no to proposal `id`, and its words for the person, on one line.
pub fn key_no(root: &Path, state: &Path, id: &str, no: &KeyNo) -> Result<(), String> {
    // Its last line is the verdict's, with a token that says nothing to the person.
    let words: Vec<&str> = no.text.lines().filter(|l| !l.trim_start().starts_with("VERDICT ")).flat_map(str::split_whitespace).collect();
    let text = cpt_client::clip(&cpt_client::name::shown(&words.join(" ")), SHOWN);
    let text = if text.is_empty() { "(nothing)".into() } else { text };
    key_said(root, state, id, |p| p.key_no = Some(KeyNo { text, ..no.clone() }))
}
