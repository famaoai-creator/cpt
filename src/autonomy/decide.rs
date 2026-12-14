//! Asking the policy, recording what a rule decided, and what the person decided after.

use super::holds::{dir, lock, unhold_refused, write_json};
use super::matching::{agreed_in_a_row, matches, opt_in};
use super::zone::in_window;
use super::*;
use crate::audit;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

// ---- decisions ----

/// What is to be decided.
#[derive(Debug, Clone, Default)]
pub struct Ask<'a> {
    pub decision: &'a str,
    pub compartment: &'a str,
    pub recipe: Option<&'a str>,
    pub review_delivered: bool,
    pub source: Option<&'a str>,
    /// What it is about: `company-b:w3`, an intake item.
    pub subject: &'a str,
    /// What would be decided: `accept`, the compartment to send to.
    pub what: &'a str,
    /// The reviewer's word, for accept/rework.
    pub advice: Option<&'a str>,
    /// share: the compartment it goes to.
    pub to: Option<&'a str>,
    /// release: the owners whose tags are cleared.
    pub owners: Vec<String>,
    /// close: the data is deleted too.
    pub delete_data: bool,
    /// close: the compartment is handed over (see [`crate::handover::handed_over`]).
    pub handed_over: bool,
    /// close: the compartment's last backup holds it as it is (see [`crate::backup::backed_up`]).
    pub backed_up: bool,
    /// backup: every agreement part rests on its owner's consent; how many rest on a claim.
    pub owner_consent: bool,
    pub claimed: Option<u32>,
    /// backup: the agents' memory goes too (`memory = true`).
    pub memory: bool,
    /// backup: the worker that carries the generation on from its folder (`put`).
    pub put: Option<&'a str>,
    /// handover, backup: what the place takes, how many files go and how many stay.
    pub include: Vec<String>,
    pub files: Option<u32>,
    pub refused: Option<u32>,
    /// new: how many days ahead the new compartment's until is (`None`: it has none).
    pub until_days: Option<u32>,
    /// new: its days of grace.
    pub grace_days: Option<u32>,
    /// prune: how old, in days, the newest line removed is.
    pub age_days: Option<u32>,
    /// tools: the tool's id.
    pub tool: Option<&'a str>,
    /// Who asks: "program" (outside sessions), or None for cpt itself ("cpt").
    pub actor: Option<&'a str>,
    /// act: reversible or irreversible, as the operator declared the tool.
    pub effect: Option<&'a str>,
    /// act: the matter the write is asked in: its process, state and the states it visited.
    pub matter: Option<(&'a str, &'a str, Vec<String>)>,
    /// act, send, share: what cpt's filters found that still counts (`injection`, `secret`, ...).
    pub flags: Vec<String>,
    /// record: when the thing is scheduled (unix seconds, start and end), as its calendar says.
    pub scheduled: Option<(i64, i64)>,
    /// record: a rule, not a person, accepted the calendar entry onto the agenda.
    pub rule_accepted: bool,
    /// record: an ad hoc recording (no calendar event) of this many minutes.
    pub adhoc_minutes: Option<u32>,
    /// capture: the device hears or sees other people too (a microphone, a camera): only a
    /// rule that names this very source decides it.
    pub bystanders: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "as", rename_all = "lowercase")]
pub enum Outcome {
    /// Decide it now, in the rule's name.
    Live {
        rule: String,
        by: String,
        sampled: bool,
        /// record: the decision another process took on the same event stands; this one
        /// decided nothing new (it is not a second start).
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        again: bool,
    },
    /// The person decides; what the rule would have decided is recorded.
    Shadow { rule: String, why: String },
    /// No rule decides: the person does.
    Person { why: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Decided {
    pub n: u64,
    pub at: String,
    /// The day in the policy's time zone: what `daily` counts.
    #[serde(default)]
    pub day: String,
    pub rule: String,
    pub decision: String,
    pub compartment: String,
    pub subject: String,
    pub what: String,
    pub mode: Mode,
    #[serde(default)]
    pub sampled: bool,
    /// The person's check: agreed or not (shadow: what the person decided matched).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub(super) fn ledger_path(state: &Path) -> PathBuf {
    dir(state).join("decided.json")
}

pub fn ledger(state: &Path) -> Result<Vec<Decided>, String> {
    match fs::read(ledger_path(state)) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", ledger_path(state).display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("cannot read {}: {e}", ledger_path(state).display())),
    }
}

/// Decide whether `a` is decided by a rule now, and record it. `now` is unix seconds.
pub fn decide(root: &Path, state: &Path, p: &Policy, a: &Ask, now: i64) -> Result<Outcome, String> {
    match consider(state, p, a, now)? {
        Considered::Person(why) => Ok(Outcome::Person { why }),
        Considered::Rule(r) => record(root, state, p, a, &r, now),
    }
}

/// A rule's answer before it is recorded: what keys are checked against.
#[derive(Debug, Clone, PartialEq)]
pub struct Ready {
    pub rule: String,
    pub mode: Mode,
    pub why: String,
    pub keys: Vec<String>,
    /// The rule wants its keys' record: in the shadow they are asked too, to build it.
    pub record_keys: bool,
    pub(super) sample: f64,
    pub(super) daily: Option<u32>,
    pub(super) scopes: Vec<String>,
    /// The agreed shadow decisions in a row a pack asks before the rule goes live.
    pub(super) agreed_min: Option<u32>,
}

#[derive(Debug, Clone)]
pub enum Considered {
    Person(String),
    Rule(Ready),
}

/// Whether a rule decides `a` now (holds, hours, counts, shadow), recording nothing.
pub fn consider(state: &Path, p: &Policy, a: &Ask, now: i64) -> Result<Considered, String> {
    let local = p.local(now);
    let minute = (local.rem_euclid(86_400) / 60) as u32;
    let today = crate::clock::date(local);
    let l = ledger(state)?;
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
            agreed_in_a_row(&l, &e.id),
            crate::judgment::weakest(state, &e.rule.keys, a.compartment, a.decision),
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
        return Ok(Considered::Person("no rule delegates it".into()));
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
    if let Some(h) = held(state, &scopes)? {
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
    let agreed = agreed_in_a_row(&l, &e.id);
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
    if mode == Mode::Live {
        if let Some(why_short) = e.rule.key_record.and_then(|r| r.short(state, &e.rule.keys, a.compartment, a.decision)) {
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
        scopes,
        agreed_min: e.shadow_agreed_min,
    }))
}

/// record: why rule `e` does not start an event whose calendar entry a rule accepted (it
/// follows only a person's accept unless it says `rule_accepted = true`), if it does not.
fn not_after_rule_accept(e: &Effective, a: &Ask) -> Option<String> {
    (a.decision == "record" && a.rule_accepted && !e.rule.rule_accepted).then(|| {
        format!("a rule, not a person, accepted this event onto the agenda, and rule {} starts only events a person accepted: accept it yourself (cpt agenda accept), or write rule_accepted = true in the record rule of autonomy.toml", e.id)
    })
}

/// The context of a decision for Cedar (see `schemas/cpt-decisions.cedarschema`).
fn decision_context(a: &Ask, e: &Effective, minute: u32, local: i64, live_today: u32, agreed: u32, keys: Option<crate::judgment::Stat>) -> Value {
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

/// Re-read both policy files and the effective grant, including pack constraints.
pub fn still_live(state: &Path, p: &Policy, a: &Ask, r: &Ready, now: i64) -> Result<bool, String> {
    let Some(config) = &p.config_dir else { return Ok(r.mode == Mode::Live) };
    let fresh = load(config)?;
    Ok(r.mode == Mode::Live && fresh.sha256 == p.sha256 && matches!(consider(state, &fresh, a, now)?, Considered::Rule(ref next) if next==r))
}

/// Record a rule's decision on `a` (after its keys, if it has any, said OK).
pub fn record(root: &Path, state: &Path, p: &Policy, a: &Ask, r: &Ready, now: i64) -> Result<Outcome, String> {
    let _l = lock(state)?;
    let mut l = ledger(state)?;
    let mut mode = r.mode;
    let mut why = r.why.clone();
    let today = crate::clock::date(p.local(now));
    // Again under the lock: another process may have decided, or someone held, since
    // `consider` (keys take minutes).
    if mode == Mode::Live {
        if let Some(h) = held(state, &r.scopes)? {
            return Ok(Outcome::Person { why: format!("held ({}): {}", h.scope, h.reason) });
        }
        // One event is one recording: a second process starting the same event takes
        // the decision that stands, and the event counts once toward `daily`.
        if a.decision == "record" {
            if let Some(d) = l.iter().rev().find(|d| d.rule == r.rule && d.decision == a.decision && d.subject == a.subject && d.mode == Mode::Live) {
                let by = decided_by(&r.rule, p.owner.as_deref());
                return Ok(Outcome::Live { rule: r.rule.clone(), by, sampled: d.sampled, again: true });
            }
        }
        let live_today = l.iter().filter(|d| d.rule == r.rule && d.mode == Mode::Live && d.day == today).count() as u32;
        if let Some(cap) = r.daily.filter(|c| live_today >= *c) {
            return Ok(Outcome::Person { why: format!("{cap} decided today already (daily)") });
        }
        // The person may have disagreed with a shadow decision since (docs/formal/autonomy A1).
        if let Some(min) = r.agreed_min.filter(|m| agreed_in_a_row(&l, &r.rule) < *m) {
            (mode, why) = (Mode::Shadow, format!("{} of {min} agreed shadow decisions in a row before it goes live", agreed_in_a_row(&l, &r.rule)));
        }
    }
    // Keys can run for minutes. Re-evaluate the live grant and the current
    // controls before committing a decision made with an earlier snapshot.
    if mode == Mode::Live && !still_live(state, p, a, r, now)? {
        return Ok(Outcome::Person { why: "policy or effective grant changed before commit".into() });
    }
    // What a rule in the shadow would do is recorded once per subject, not once a round.
    if mode == Mode::Shadow
        && l.iter().any(|d| d.rule == r.rule && d.subject == a.subject && d.decision == a.decision && d.mode == Mode::Shadow && d.agreed.is_none())
    {
        return Ok(Outcome::Shadow { rule: r.rule.clone(), why });
    }
    // The share sampled: decided by a hash, not by the agent or the time of day.
    let sampled = mode == Mode::Live && r.sample > 0.0 && {
        let h = audit::sha256_hex(format!("{}|{}|{}|{now}", r.rule, a.subject, l.len()).as_bytes());
        (u32::from_str_radix(&h[..8], 16).unwrap_or(u32::MAX) as f64 / u32::MAX as f64) < r.sample
    };
    let n = l.last().map_or(1, |d| d.n + 1);
    let owner = p.owner.clone().unwrap_or_default();
    let by = decided_by(&r.rule, p.owner.as_deref());
    l.push(Decided {
        n,
        at: crate::clock::rfc3339(now),
        day: today,
        rule: r.rule.clone(),
        decision: a.decision.into(),
        compartment: a.compartment.into(),
        subject: a.subject.into(),
        what: a.what.into(),
        mode,
        sampled,
        agreed: None,
        checked_by: None,
        note: None,
    });
    write_json(&ledger_path(state), &l)?;
    audit::append(
        root,
        &json!({ "tool": "cpt autonomy", "access": "autonomy", "event": "decided", "decision": a.decision, "compartment": a.compartment,
                 "subject": a.subject, "what": a.what, "rule": r.rule, "mode": mode, "sampled": sampled, "owner": owner,
                 "keys": r.keys, "policy_sha256": p.sha256, "n": n, "by": by }),
    )?;
    Ok(match mode {
        Mode::Live => Outcome::Live { rule: r.rule.clone(), by, sampled, again: false },
        Mode::Shadow => Outcome::Shadow { rule: r.rule.clone(), why },
    })
}

/// The live decision a rule took on `subject` (what it started: a recording), if one did.
pub fn live_on(state: &Path, decision: &str, subject: &str) -> Result<Option<Decided>, String> {
    Ok(ledger(state)?.into_iter().rev().find(|d| d.decision == decision && d.subject == subject && d.mode == Mode::Live))
}

/// Whether what rule `rule` started on `a` may go on: the rule is still in the policy, live,
/// nothing holds it, and no Cedar pack forbids it or keeps it in the shadow. `Some(why)`
/// when it may not.
pub fn goes_on(state: &Path, p: &Policy, a: &Ask, rule: &str) -> Result<Option<String>, String> {
    let Some(e) = p.rules.iter().find(|e| e.id == rule && e.covers(a.decision)) else {
        return Ok(Some(format!("rule {rule} is no longer in the policy")));
    };
    if let Some(reason) = e.keys_short.get(a.decision) {
        return Ok(Some(reason.clone()));
    }
    if e.rule.mode != Mode::Live || e.shadowed_by.is_some() {
        return Ok(Some(format!("rule {rule} is no longer live")));
    }
    if let Some(why) = not_after_rule_accept(e, a) {
        return Ok(Some(why));
    }
    let mut scopes = scopes_of(a);
    scopes.push(format!("rule:{rule}"));
    if let Some(h) = held(state, &scopes)? {
        return Ok(Some(format!("held ({}): {}", h.scope, h.reason)));
    }
    // A Cedar pack the person added since the start stops it, as it would have refused it:
    // a forbid, or a pack that keeps the rule in the shadow (it is no longer live).
    if !p.cedar.is_empty() {
        let now = crate::clock::now_unix();
        let local = p.local(now);
        let minute = (local.rem_euclid(86_400) / 60) as u32;
        let today = crate::clock::date(local);
        let l = ledger(state)?;
        // As when it was decided: this decision is not yet among the day's (if it was taken
        // today: an event past midnight was started yesterday, and today's all count).
        let today_of = |d: &Decided| d.rule == e.id && d.mode == Mode::Live && d.day == today;
        let started_today =
            l.iter().rev().find(|d| d.rule == e.id && d.decision == a.decision && d.subject == a.subject && d.mode == Mode::Live).is_some_and(today_of);
        let live_today = l.iter().filter(|d| today_of(d)).count() as u32 - u32::from(started_today);
        let ctx = decision_context(
            a,
            e,
            minute,
            local,
            live_today,
            agreed_in_a_row(&l, &e.id),
            crate::judgment::weakest(state, &e.rule.keys, a.compartment, a.decision),
        );
        let actor = a.actor.unwrap_or("cpt");
        let resource = if a.compartment.is_empty() { "*" } else { a.compartment };
        for (name, f) in &p.cedar {
            match f.check(("Cpt::Actor", actor), a.decision, ("Cpt::Compartment", resource), ctx.clone()) {
                Err(err) => return Ok(Some(format!("pack '{name}': {err}"))),
                Ok(Some(x)) if x.shadow_only => return Ok(Some(format!("pack '{name}' keeps rule {rule} in the shadow ({}): {}", x.by.join(", "), x.reason))),
                Ok(Some(x)) => return Ok(Some(format!("pack '{name}' forbids it ({}): {}", x.by.join(", "), x.reason))),
                Ok(None) => {}
            }
        }
    }
    Ok(None)
}

/// The person decided `subject` (`decision` covers accept/rework/reject as "verdict"):
/// mark the shadow decisions on it agreed or not.
pub fn person_decided(state: &Path, decisions: &[&str], subject: &str, what: &str, by: &str) -> Result<(), String> {
    let _l = lock(state)?;
    let mut l = ledger(state)?;
    let mut changed = false;
    for d in l.iter_mut().filter(|d| d.mode == Mode::Shadow && d.agreed.is_none() && d.subject == subject && decisions.contains(&d.decision.as_str())) {
        d.agreed = Some(d.what == what);
        d.checked_by = Some(by.into());
        changed = true;
    }
    if changed {
        write_json(&ledger_path(state), &l)?;
    }
    Ok(())
}
