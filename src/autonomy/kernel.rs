//! The decision itself: whether a rule decides an ask now, from values the host read
//! ([`Facts`], gathered by [`super::gather`]) and the time it was given. Nothing here reads
//! a file or the clock, or takes a lock (tests/boundaries.rs checks); the host records what
//! it decided ([`super::record`], under the lock).

use super::holds::{held_in, unhold_refused};
use super::matching::{agreed_in_a_row, matches, opt_in};
use super::zone::in_window;
use super::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// What one decision depends on besides the policy, the ask and the time: as the host read it.
#[derive(Debug, Clone)]
pub struct Facts {
    /// The decisions ledger (`<state>/autonomy/decided.json`).
    pub ledger: Vec<Decided>,
    /// The holds, or why they could not be read.
    pub holds: Result<Vec<Hold>, String>,
    /// The keys' records as last kept (`<state>/judgment/stats.json`), by scoped judge.
    pub judgment: BTreeMap<String, crate::judgment::Stat>,
}

/// Whether a rule decides `a` at unix second `now` (holds, hours, counts, shadow), from the
/// `facts` alone. The holds' read error is given where they are asked, after the rule's
/// own refusals, as when they were read there.
pub fn decide(p: &Policy, a: &Ask, facts: &Facts, now: i64) -> Result<Considered, String> {
    let local = p.local(now);
    let minute = (local.rem_euclid(86_400) / 60) as u32;
    let today = crate::clock::date(local);
    let l = &facts.ledger;
    let live_today_of = |id: &str| l.iter().filter(|d| d.rule == id && d.mode == Mode::Live && d.day == today).count() as u32;
    let actor = a.actor.unwrap_or("cpt");
    let resource = if a.compartment.is_empty() { "*" } else { a.compartment };
    let ctx_of = |e: &Effective| {
        decision_context(
            a,
            e,
            minute,
            local,
            live_today_of(&e.id),
            agreed_in_a_row(l, &e.id),
            crate::judgment::weakest_in(&facts.judgment, &e.rule.keys, a.compartment, a.decision),
        )
    };
    let takes = |e: &Effective| {
        (!a.review_delivered || e.rule.review_delivered)
            && match &e.bound {
                None => matches(&e.rule, a),
                // What a rule takes only when its `what` names it is a TOML rule's.
                Some(b) => e.covers(a.decision) && !opt_in(a) && b.allows(actor, a.decision, resource, ctx_of(e)),
            }
    };
    // Captures involving bystanders and extension dialogs require an explicit TOML
    // source. A general session answer rule cannot grant access to an extension.
    let explicit_source = a.bystanders || (a.decision == "answer" && a.source.is_some());
    let names_source = |e: &Effective| !explicit_source || (a.source.is_some() && e.bound.is_none() && e.rule.source.as_deref() == a.source);
    let Some(e) = p.rules.iter().find(|e| takes(e) && names_source(e)) else {
        if a.bystanders && p.rules.iter().any(takes) {
            return Ok(Considered::Person(
                "a microphone or a camera hears and sees other people too: only a capture rule that names it (source = \"<compartment>/<source>\") starts it"
                    .into(),
            ));
        }
        return Ok(Considered::Person(match &a.spend {
            None => "no rule delegates it".into(),
            Some(s) => format!(
                "it spends {} {}, and no act rule with a spend limit names its currency and everyone it pays (a rule without one never decides it)",
                s.amount, s.currency
            ),
        }));
    };
    // Keep the first match even when a pack requires more keys. Skipping it could
    // promote a later live rule when another pack is added.
    if let Some(reason) = e.keys_short.get(a.decision) {
        return Ok(Considered::Person(reason.clone()));
    }
    if let (Some(pack), "close", true, false) = (&e.requires_handover, a.decision, a.delete_data, a.handed_over) {
        return Ok(Considered::Person(format!(
            "pack '{pack}' says close_requires_handover: no rule deletes '{}''s data before it is handed over (cpt handover pack)",
            a.compartment
        )));
    }
    if let (Some(pack), "close", true, false) = (&e.requires_backup, a.decision, a.delete_data, a.backed_up) {
        return Ok(Considered::Person(format!(
            "pack '{pack}' says close_requires_backup: no rule deletes '{}''s data unless its last backup holds it as it is (cpt backup pack)",
            a.compartment
        )));
    }
    if let (Some(pack), "backup", false) = (&e.requires_owner_consent, a.decision, a.owner_consent) {
        return Ok(Considered::Person(format!(
            "pack '{pack}' says backup_requires_owner_consent: a rule backs up another compartment's information only on its owner's consent (backup = true in the agreement), not on a claim"
        )));
    }
    // A pack may forbid one operation of a decision (`forbid = ["label:widen"]`).
    if let Some(name) = p.packs.iter().find_map(|(n, pk)| pk.forbid.iter().any(|f| f.split_once(':') == Some((a.decision, a.what))).then_some(n)) {
        return Ok(Considered::Person(format!("pack '{name}' forbids delegating {} {}", a.decision, a.what)));
    }
    let mut scopes = scopes_of(a);
    scopes.push(format!("rule:{}", e.id));
    // unhold: the hold being lifted does not hold its own lifting (`unhold_refused` keeps
    // the ones that must: every hold, the lifting's, the rule's own).
    if a.decision == "unhold" {
        scopes.retain(|s| s != a.subject);
    }
    if let Some(h) = held_in(facts.holds.as_ref().map_err(Clone::clone)?, &scopes) {
        return Ok(Considered::Person(format!("held ({}): {}", h.scope, h.reason)));
    }
    if a.decision == "unhold" {
        if let Some(why) = unhold_refused(p, e, a.subject) {
            return Ok(Considered::Person(why));
        }
    }
    if let Some(w) = e.windows.iter().find(|w| !in_window(w, minute)) {
        return Ok(Considered::Person(format!("outside the hours {w}")));
    }
    // record: only a scheduled event, only around its start, never once it is over.
    if a.decision == "record" && a.adhoc_minutes.is_none() {
        let Some((start, end)) = a.scheduled else {
            return Ok(Considered::Person("a record rule starts only what the calendar scheduled".into()));
        };
        let (lead, grace, overrun) = e.rule.record_window();
        if now < start - lead || now > start + grace {
            return Ok(Considered::Person(format!("outside the start window ({} min before to {} min after the scheduled start)", lead / 60, grace / 60)));
        }
        if now >= end + overrun {
            return Ok(Considered::Person("the event is over (its scheduled end and the rule's overrun passed)".into()));
        }
        if let Some(why) = not_after_rule_accept(e, a) {
            return Ok(Considered::Person(why));
        }
    }
    let live_today = live_today_of(&e.id);
    if let Some(cap) = e.rule.daily.filter(|c| live_today >= *c) {
        return Ok(Considered::Person(format!("{cap} decided today already (daily)")));
    }
    if let Some(why) = e.rule.spend.as_ref().zip(a.spend.as_ref()).and_then(|(most, s)| most.over(l, a.compartment, s, &today)) {
        return Ok(Considered::Person(why));
    }
    let agreed = agreed_in_a_row(l, &e.id);
    let mut mode = e.rule.mode;
    let mut why = String::from("the rule runs in the shadow");
    // The Cedar packs: each may forbid it, or keep it in the shadow (@then("shadow")).
    if !p.cedar.is_empty() {
        let ctx = ctx_of(e);
        for (name, f) in &p.cedar {
            match f.check(("Cpt::Actor", actor), a.decision, ("Cpt::Compartment", resource), ctx.clone()) {
                Err(err) => return Ok(Considered::Person(format!("pack '{name}': {err}"))),
                Ok(Some(x)) if x.shadow_only => {
                    if mode == Mode::Live {
                        (mode, why) = (Mode::Shadow, format!("pack '{name}' ({}): {}", x.by.join(", "), x.reason));
                    }
                }
                Ok(Some(x)) => return Ok(Considered::Person(format!("pack '{name}' forbids it ({}): {}", x.by.join(", "), x.reason))),
                Ok(None) => {}
            }
        }
    }
    if mode == Mode::Live && e.rule.over(now) {
        (mode, why) = (Mode::Shadow, over(e));
    }
    if mode == Mode::Live {
        if let Some(why_short) = e.rule.key_record.and_then(|r| r.short(crate::judgment::records_in(&facts.judgment, &e.rule.keys, a.compartment, a.decision)))
        {
            (mode, why) = (Mode::Shadow, format!("its keys have no record yet: {why_short}"));
        }
    }
    if mode == Mode::Live {
        if let Some(s) = &e.shadowed_by {
            (mode, why) = (Mode::Shadow, s.clone());
        } else if let Some(min) = e.shadow_agreed_min {
            let got = agreed;
            if got < min {
                (mode, why) = (Mode::Shadow, format!("{got} of {min} agreed shadow decisions in a row before it goes live"));
            }
        }
    }
    Ok(Considered::Rule(Ready {
        rule: e.id.clone(),
        mode,
        why,
        keys: e.rule.keys.clone(),
        record_keys: e.rule.key_record.is_some(),
        sample: e.rule.sample,
        daily: e.rule.daily,
        spend: e.rule.spend.clone(),
        scopes,
        agreed_min: e.shadow_agreed_min,
    }))
}

/// Why rule `e` decides nothing any more, once its time is over ([`Rule::over`]).
pub(super) fn over(e: &Effective) -> String {
    format!("rule {} was for a time, and it is over (until {})", e.id, e.rule.until.as_deref().unwrap_or_default())
}

/// record: why rule `e` does not start an event whose calendar entry a rule accepted (it
/// follows only a person's accept unless it says `rule_accepted = true`), if it does not.
pub(super) fn not_after_rule_accept(e: &Effective, a: &Ask) -> Option<String> {
    (a.decision == "record" && a.rule_accepted && !e.rule.rule_accepted).then(|| {
        format!("a rule, not a person, accepted this event onto the agenda, and rule {} starts only events a person accepted: accept it yourself (cpt agenda accept), or write rule_accepted = true in the record rule of autonomy.toml", e.id)
    })
}

/// The context of a decision for Cedar (see `schemas/cpt-decisions.cedarschema`).
pub(super) fn decision_context(a: &Ask, e: &Effective, minute: u32, local: i64, live_today: u32, agreed: u32, keys: Option<crate::judgment::Stat>) -> Value {
    let mut ctx = json!({
        "decision": a.decision, "subject": a.subject, "what": a.what, "rule": e.id,
        "mode": if e.rule.mode == Mode::Live { "live" } else { "shadow" },
        "keys_named": e.rule.keys.len() as i64, "sample_permille": (e.rule.sample * 1000.0).round() as i64,
        "minute": minute as i64, "weekday": (local.div_euclid(86_400) + 4).rem_euclid(7),
        "decided_today": live_today as i64, "agreed_in_a_row": agreed as i64,
        "owners": a.owners, "delete_data": a.delete_data, "handed_over": a.handed_over, "backed_up": a.backed_up,
    });
    if a.decision == "backup" {
        ctx["owner_consent"] = json!(a.owner_consent);
        ctx["memory"] = json!(a.memory);
        if let Some(w) = a.put {
            ctx["put"] = json!(w);
        }
        if let Some(n) = a.claimed {
            ctx["claimed"] = json!(n);
        }
    }
    if a.decision == "restore" {
        for (k, v) in [("files", a.files), ("refused", a.refused)] {
            if let Some(v) = v {
                ctx[k] = json!(v);
            }
        }
    }
    if a.decision == "handover" || a.decision == "backup" {
        ctx["include"] = json!(a.include);
        for (k, v) in [("files", a.files), ("refused", a.refused)] {
            if let Some(v) = v {
                ctx[k] = json!(v);
            }
        }
    }
    for (k, v) in [("recipe", a.recipe), ("source", a.source), ("advice", a.advice), ("to", a.to), ("tool", a.tool)] {
        if let Some(v) = v {
            ctx[k] = json!(v);
        }
    }
    if let Some(d) = a.age_days {
        ctx["age_days"] = json!(d);
    }
    if let Some(d) = a.until_days {
        ctx["until_days"] = json!(d);
    }
    if let Some(d) = a.grace_days {
        ctx["grace_days"] = json!(d);
    }
    if let Some(e) = a.effect {
        ctx["effect"] = json!(e);
    }
    if let Some(s) = &a.spend {
        ctx["spend"] = json!(s);
    }
    if !a.flags.is_empty() {
        ctx["flags"] = json!(a.flags);
    }
    if let Some(k) = keys {
        ctx["keys_weakest"] =
            json!({ "settled": k.settled as i64, "agreement_permille": (k.agreement() * 1000.0).round() as i64, "false_ok": k.false_ok as i64 });
    }
    if let Some((process, state, visited)) = &a.matter {
        ctx["matter"] = json!({ "process": process, "state": state, "visited": visited });
    }
    ctx
}
