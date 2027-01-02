//! Asking the policy, recording what a rule decided, and what the person decided after.

use super::holds::{dir, lock, write_json};
use super::kernel::{decision_context, not_after_rule_accept};
use super::matching::agreed_in_a_row;
use super::*;
use crate::audit;
use serde::{Deserialize, Serialize};
use serde_json::json;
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
    /// act: what making the write spends, where the operator said how to read it.
    pub spend: Option<crate::spend::Spend>,
    /// act: the matter the write is asked in: its process, state and the states it visited.
    pub matter: Option<(&'a str, &'a str, Vec<String>)>,
    /// act, send, share: what cpt's filters found that still counts (`injection`, `secret`, ...).
    pub flags: Vec<String>,
    /// filter: what the rule must name, every one ([`crate::filter::Outcome::to_name`]).
    pub to_name: Vec<String>,
    /// record: when the thing is scheduled (unix seconds, start and end), as its calendar says.
    pub scheduled: Option<(i64, i64)>,
    /// record: a rule, not a person, accepted the calendar entry onto the agenda.
    pub rule_accepted: bool,
    /// record: an ad hoc recording (no calendar event) of this many minutes.
    pub adhoc_minutes: Option<u32>,
    /// capture: the device hears or sees other people too (a microphone, a camera): only a
    /// rule that names this very source decides it.
    pub bystanders: bool,
    /// answer: the option the key chose, which the person's answer is compared with.
    pub chose: Option<&'a str>,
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
    /// act: what it spends ([`crate::spend`]): what later decisions count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend: Option<crate::spend::Counted>,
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
    /// answer: the option its key chose ([`super::CHOICE`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chose: Option<String>,
    /// From before its rule's mode was last changed: kept for the record, and no longer
    /// counted toward "agreed in a row" (a rule's id comes back when its mode does).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub before_mode_change: bool,
}

/// Start the record of `rule` anew: what it decided until now no longer counts toward
/// "agreed in a row". The caller holds the autonomy lock ([`super::unless_rule_held`]).
pub fn restart_record(state: &Path, rule: &str) -> Result<(), String> {
    let mut l = ledger(state)?;
    let mut changed = false;
    for d in l.iter_mut().filter(|d| d.rule == rule && !d.before_mode_change) {
        d.before_mode_change = true;
        changed = true;
    }
    if changed {
        write_json(&ledger_path(state), &l)?;
    }
    Ok(())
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
    pub(super) spend: Option<crate::spend::Limit>,
    pub(super) scopes: Vec<String>,
    /// The agreed shadow decisions in a row a pack asks before the rule goes live.
    pub(super) agreed_min: Option<u32>,
}

#[derive(Debug, Clone)]
pub enum Considered {
    Person(String),
    Rule(Ready),
}

/// Whether a rule decides `a` now (holds, hours, counts, shadow), recording nothing: the
/// facts [`gather`] reads, decided by [`kernel::decide`](super::kernel::decide).
pub fn consider(state: &Path, p: &Policy, a: &Ask, now: i64) -> Result<Considered, String> {
    let facts = gather(state)?;
    let given = super::kernel::decide(p, a, &facts, now)?;
    Ok(super::accepted::limit(state, p, a, &facts, now, given))
}

/// Read what a decision depends on, in the order `consider` always read it: the ledger
/// first (its error is the first), then the holds (their error is kept, for the decision
/// to give where it asks them), then the keys' records (none before the first refresh; an
/// error when the file is there but cannot be read, as the ledger's).
pub fn gather(state: &Path) -> Result<Facts, String> {
    let ledger = ledger(state)?;
    let holds = holds(state);
    Ok(Facts { ledger, holds, judgment: crate::judgment::kept(state)? })
}

/// Re-read both policy files and the effective grant, including pack constraints: whether
/// `r` would be given again as it is, live or in the shadow.
pub fn still_stands(state: &Path, p: &Policy, a: &Ask, r: &Ready, now: i64) -> Result<bool, String> {
    let Some(config) = &p.config_dir else { return Ok(true) };
    let fresh = load(config)?;
    Ok(fresh.sha256 == p.sha256 && matches!(consider(state, &fresh, a, now)?, Considered::Rule(ref next) if next==r))
}

/// Record a rule's decision on `a` (after its keys, if it has any, said OK).
pub fn record(root: &Path, state: &Path, p: &Policy, a: &Ask, r: &Ready, now: i64) -> Result<Outcome, String> {
    // From the first decision recorded on, a change of the policy made outside cpt shows.
    if let Some(config) = &p.config_dir {
        super::accepted::standing(Some(root), config, state)?;
    }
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
        // Two writes decided at once are counted one after the other, here.
        if let Some(why) = r.spend.as_ref().zip(a.spend.as_ref()).and_then(|(most, s)| most.over(&l, a.compartment, s, &today)) {
            return Ok(Outcome::Person { why });
        }
        // The person may have disagreed with a shadow decision since (docs/formal/autonomy A1).
        if let Some(min) = r.agreed_min.filter(|m| agreed_in_a_row(&l, &r.rule) < *m) {
            (mode, why) = (Mode::Shadow, format!("{} of {min} agreed shadow decisions in a row before it goes live", agreed_in_a_row(&l, &r.rule)));
        }
    }
    // Keys can run for minutes. Re-evaluate the live grant and the current
    // controls before committing a decision made with an earlier snapshot.
    if mode == Mode::Live && !still_stands(state, p, a, r, now)? {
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
        before_mode_change: false,
        n,
        at: crate::clock::rfc3339(now),
        day: today.clone(),
        rule: r.rule.clone(),
        decision: a.decision.into(),
        compartment: a.compartment.into(),
        subject: a.subject.into(),
        what: a.what.into(),
        spend: a.spend.as_ref().map(crate::spend::Spend::counted),
        mode,
        sampled,
        agreed: None,
        checked_by: None,
        note: None,
        chose: a.chose.map(str::to_owned),
    });
    write_json(&ledger_path(state), &l)?;
    let mut row = json!({ "tool": "cpt autonomy", "access": "autonomy", "event": "decided", "decision": a.decision, "compartment": a.compartment,
                          "subject": a.subject, "what": a.what, "rule": r.rule, "mode": mode, "sampled": sampled, "owner": owner,
                          "keys": r.keys, "policy_sha256": p.sha256, "n": n, "by": by });
    if let Some(option) = a.chose {
        row["chose"] = json!(option);
    }
    audit::append(root, &row)?;
    // Told once, whatever path brought it here; a queue that cannot be written stops nothing
    // (cpt autonomy doubtful finds it in the log).
    if mode == Mode::Live {
        let config = p.config_dir.as_deref();
        let _ = crate::doubtful::went_ahead(root, state, config, a.decision, a.subject, &by, now);
        // What was refused above should never be recorded: seen all the same, it is told.
        let live_today = l.iter().filter(|d| d.rule == r.rule && d.mode == Mode::Live && d.day == today).count() as u32;
        let covered = p.rules.iter().any(|e| {
            e.id == r.rule
                && (!a.review_delivered || e.rule.review_delivered)
                && match &e.bound {
                    None => super::matching::matches(&e.rule, a),
                    Some(_) => e.covers(a.decision),
                }
        });
        for d in crate::doubtful::of_rule_decision(&r.rule, r.daily, live_today, covered, a.decision, a.compartment, a.subject, now) {
            let _ = crate::doubtful::tell(root, state, config, &d);
        }
    }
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
    if let Some(why) = super::accepted::gone(state, p, rule)? {
        return Ok(Some(why));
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
            crate::judgment::weakest(state, &e.rule.keys, a.compartment, a.decision)?,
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
        d.agreed = Some(d.chose.as_ref().unwrap_or(&d.what) == what);
        d.checked_by = Some(by.into());
        changed = true;
    }
    if changed {
        write_json(&ledger_path(state), &l)?;
    }
    Ok(())
}
