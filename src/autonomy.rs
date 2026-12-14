//! Human on the loop: decisions a person delegates by policy, and the controls that keep
//! the person in charge while agents decide.
//!
//! The person writes `<config>/autonomy.toml` (a session never can: the config folder is
//! closed to agents). Nothing is delegated unless a rule names it, and a new rule runs in
//! the shadow: cpt records what it would have decided while the person still decides, so
//! the person can see how often they agree before turning it live. The exception is cpt's
//! built-in rules ([`builtin_rules`]): decisions that only keep a record (that a Work used a
//! knowledge note), live from the start, which a rule of the person's replaces and a pack,
//! a Cedar forbid or a hold stops.
//!
//! ```toml
//! owner = "Taro Yamada"      # the person accountable for what the rules decide (required)
//! tz = "Asia/Tokyo"          # for `hours` and the day of `daily`: a name (summer time
//!                            # followed) or an offset ("+09:00"); default +00:00
//! packs = ["financial"]      # control packs in <config>/controls/<name>.toml: they only tighten
//!
//! [[rule]]
//! decision = "accept"        # accept | rework | dispatch | share | release | dispose | prune
//!                            # | tools | schedule | new | close | secret-remove | capture
//!                            # | send | act | answer | agenda | knowledge | label | define
//!                            # | record | config | unhold | secret-set | filter | move
//!                            # | decisions | console (every decision but NEVER's)
//! compartment = "company-b"  # or "*"
//! recipe = "digest"          # accept/rework: only works of this recipe
//! mode = "live"              # shadow (the default) | live
//! advice = "ok"              # accept: the reviewer's word it needs: ok (the default; the
//!                            # recipe needs a reviewer) or any (even without one)
//! hours = "09:00-19:00"      # only then
//! daily = 20                 # at most this many a day
//! sample = 0.05              # this share of live decisions goes to the person afterwards
//!
//! # record: start recording an event the calendar scheduled (see `cpt capture-audio`)
//! # compartment (one), source = "<compartment>/<calendar source>" and daily are required;
//! # lead_minutes (<= 10, default 0), grace_minutes (<= 15, default 5), overrun_minutes
//! # (<= 30, default 0) bound when it may start and when it stops. It starts only
//! # events a person accepted onto the agenda; rule_accepted = true lets it start those an
//! # agenda rule accepted too.
//! # A record rule with adhoc_minutes (1 to 720) starts instead an ad hoc recording, one
//! # no calendar scheduled (`cpt capture-audio start`), of at most that many minutes:
//! # compartment and daily are required, source and the start window are not written.
//!
//! [breaker]
//! failures = 3               # handoffs of one recipe failing in a row: hold the recipe
//! disagreements = 1          # sampled decisions the person disagreed with: hold the rule
//! ```
//!
//! Controls:
//! * Holds (`cpt hold <scope>`): anyone may hold; the person lifts, or an `unhold` rule,
//!   never one on every hold, on lifting, or on a rule that lifts holds. A hold stops the
//!   delegated decisions and the automatic handoffs in its scope; the person decides there.
//! * `what` names the operations a rule takes; an operation of [`OPT_IN`] (a label widened,
//!   a compartment replaced, a send reconciled, a write of unknown outcome said to be made
//!   or not made) only a rule naming it takes, and a pack may
//!   forbid one (`forbid = ["label:widen"]`).
//! * Breakers hold on their own when failures or disagreements pass their limits.
//! * Every delegated decision is a `decided` row in the audit log, by
//!   `policy:<rule> (owner <owner>)`, and a line in `<state>/autonomy/decided.json`.
//! * Samples: a share of live decisions waits for the person's agree/disagree.
//! * Control packs (`<config>/controls/<name>.toml`) let a guideline impose controls: forbid
//!   a decision, keep everything in the shadow, require samples, cap counts and hours, or
//!   require a number of agreed shadow decisions before a rule may go live.

use crate::audit;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const POLICY_FILE: &str = "autonomy.toml";
/// Rules written in Cedar: permits are rules, forbids apply to every rule (like a pack).
pub const CEDAR_FILE: &str = "autonomy.cedar";
pub const CONTROLS_DIR: &str = "controls";

/// The decisions a rule may delegate.
pub const DELEGABLE: &[&str] = &[
    "accept",
    "rework",
    "dispatch",
    "share",
    "handover",
    "backup",
    "restore",
    "release",
    "dispose",
    "prune",
    "tools",
    "schedule",
    "new",
    "close",
    "secret-remove",
    "capture",
    "send",
    "act",
    "answer",
    "agenda",
    "knowledge",
    "label",
    "define",
    "record",
    "config",
    "unhold",
    "secret-set",
    "filter",
    "move",
    "decisions",
    "console",
];
/// record: the most a rule may start before an event's scheduled start, after it, and
/// record past its scheduled end (minutes); the most events a day it may start.
pub const RECORD_LEAD_MAX: u32 = 10;
pub const RECORD_GRACE_MAX: u32 = 15;
pub const RECORD_OVERRUN_MAX: u32 = 30;
pub const RECORD_DAILY_MAX: u32 = 20;
/// record: the longest ad hoc recording (minutes), the person's `adhoc_minutes` in
/// media.toml and a rule's alike: what one recording grant may span.
pub const RECORD_ADHOC_MAX: u32 = 12 * 60;
/// Decisions planned for delegation: a rule naming one is reported, not used.
pub const PLANNED: &[&str] = &[];
/// Decisions whose rule may need keys (agents of read-only roles that must say OK). For
/// `answer`, the keys are the roles that answer a session's question from the compartment's files.
pub const KEYED: &[&str] = &["share", "handover", "release", "send", "act", "answer", "knowledge", "dispatch"];
/// What a policy never delegates: the person answers for these. Writing and ratifying the
/// rules themselves (`policy`, `ratify`), accepting what declares limits or grants of the
/// operator's extensions (`ext`), and the OS's administration (`admin`); every other
/// decision a rule may take (docs/development-policy.md §2).
pub const NEVER: &[&str] = &["policy", "ratify", "admin", "ext"];
/// Operations of a decision no rule took before they were delegable: a rule takes one only
/// when its `what` names it, so a rule written before never widens on its own.
/// For `act`: saying of a write whose outcome is unknown that it was made, or that it was
/// not ([`crate::act::settle`]); a rule that makes writes does not also say how they ended.
/// For `rework`: giving a work whose rounds ran out more of them ([`crate::work::more_rounds`]);
/// a rule that sends work back does not also lift the bound on how often.
pub const OPT_IN: &[(&str, &str)] = &[
    ("label", "widen"),
    ("restore", "replace"),
    ("send", "reconcile"),
    ("act", crate::act::MADE),
    ("act", crate::act::NOT_MADE),
    ("rework", crate::work::ROUNDS),
];
/// The decisions whose rules may name `what` (the operations, or for `filter` the kinds of
/// findings, they take).
pub const WITH_WHAT: &[&str] = &["unhold", "secret-set", "filter", "move", "decisions", "console", "label", "restore", "send", "act", "rework"];

/// Whether a rule's `what` entry `w` names `a`'s operation: the same, or, ending in `*`,
/// what starts so (`matter:company-b/*`); an operation of [`OPT_IN`] only by its name.
fn names_what(w: &str, a: &Ask) -> bool {
    cpt_core::matches_operation(w, a.what, opt_in(a))
}

/// The compartment a hold's scope is about (`*` for every hold that is about none): what an
/// `unhold` rule's `compartment` is matched against.
pub fn scope_compartment(scope: &str) -> &str {
    match scope.split_once(':') {
        Some(("compartment", c)) => c,
        Some(("recipe" | "source" | "process" | "matter", x)) => x.split('/').next().unwrap_or("*"),
        Some(("ext", x)) => x.split('/').nth(1).unwrap_or("*"),
        _ => "*",
    }
}

/// Whether `a` is an operation only a rule naming it in `what` takes.
fn opt_in(a: &Ask) -> bool {
    a.decision == "filter" || OPT_IN.contains(&(a.decision, a.what))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Shadow,
    Live,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub decision: String,
    #[serde(default = "any")]
    pub compartment: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<String>,
    /// Also allow a program to request a verdict after the handoff has ended.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review_delivered: bool,
    /// With `review_delivered`: `cpt autonomy tick` also asks this rule about deliveries left
    /// waiting (a hold since lifted, a rule written later), unasked. Opt-in, so a rule written
    /// before does not start deciding on its own (docs/development-policy.md §7).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review_waiting: bool,
    /// Intake source, or the one extension allowed to ask text questions (`<compartment>/ext:<name>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default)]
    pub mode: Mode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily: Option<u32>,
    #[serde(default)]
    pub sample: f64,
    /// share/release: the read-only roles whose agents must each say OK first (two keys:
    /// two roles). release needs one at least.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
    /// share: only to these compartments (empty: any the core allows).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<String>,
    /// release: only tags of these owners (empty: any).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub from: Vec<String>,
    /// prune: only segments older than this many days (required).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_days: Option<u32>,
    /// close: may delete the data too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub delete_data: bool,
    /// new: only a compartment given an until (see `crate::expiry`) at most this many days ahead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_max_days: Option<u32>,
    /// new: only a compartment given at most this many days of grace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grace_max_days: Option<u32>,
    /// tools: only these tool ids (empty: any whose install is pinned by hash). act: only
    /// these tools of the connector (names or patterns with `*`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    /// act: may decide writes the operator marked irreversible too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub irreversible: bool,
    /// config: the operator's files (relative to the config folder; a trailing `/` names a
    /// folder) whose change a program wrote through `cpt config put` the rule may accept.
    /// Never the files that declare limits or grants (`crate::ext::rule_may_accept`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// The record each key must have against the person's later decisions before the rule
    /// goes live (see `crate::judgment`); until then it runs in the shadow, its keys asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_record: Option<KeyRecord>,
    /// record: how long before the scheduled start it may start (minutes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_minutes: Option<u32>,
    /// record: how long after the scheduled start it may still start (minutes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grace_minutes: Option<u32>,
    /// record: how long past the scheduled end the recording may run (minutes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrun_minutes: Option<u32>,
    /// record: also starts events whose calendar entry a rule (`agenda`) accepted; without
    /// it, only those a person accepted, so a person is in the chain before the microphone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rule_accepted: bool,
    /// record: this rule starts ad hoc recordings (no calendar event), each of at most this
    /// many minutes, and nothing the calendar scheduled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adhoc_minutes: Option<u32>,
    /// unhold, secret-set, move, decisions, console, label, restore, send, act: only these
    /// operations (`Ask::what`: a scope, a secret's name, a matter's next state, a ledger
    /// event, ...). filter: the kinds of findings it lets through (required; never a
    /// secret's). An operation of [`OPT_IN`] is taken only by a rule that names it here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub what: Vec<String>,
    /// A built-in rule: only asks about this (`Ask::what`). Never written by the person.
    #[serde(skip)]
    pub only: Option<&'static str>,
}

impl Rule {
    /// record: (lead, grace, overrun) in seconds, with their defaults.
    pub fn record_window(&self) -> (i64, i64, i64) {
        let m = |x: Option<u32>, d: u32| i64::from(x.unwrap_or(d)) * 60;
        (m(self.lead_minutes, 0), m(self.grace_minutes, 5), m(self.overrun_minutes, 0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyRecord {
    /// Judgments the person settled later, at least.
    pub settled: u32,
    /// Of those, the share that agreed, at least (0..1).
    pub agreement: f64,
    /// False OKs (said yes; the person said no), at most.
    #[serde(default)]
    pub false_ok: u32,
}

impl KeyRecord {
    /// Why `keys` do not have this record yet in this compartment for this decision (as kept
    /// in `state`), if they do not.
    pub fn short(&self, state: &Path, keys: &[String], compartment: &str, decision: &str) -> Option<String> {
        crate::judgment::records(state, keys, compartment, decision).into_iter().find_map(|(k, s)| {
            (s.settled < self.settled || s.agreement() < self.agreement || s.false_ok > self.false_ok).then(|| {
                format!(
                    "key {k} has {} settled, {:.0}% agreed, {} false OK here; the rule asks {}, {:.0}%, at most {}",
                    s.settled,
                    s.agreement() * 100.0,
                    s.false_ok,
                    self.settled,
                    self.agreement * 100.0,
                    self.false_ok
                )
            })
        })
    }
}

fn any() -> String {
    "*".into()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Breaker {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failures: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disagreements: Option<u32>,
}

impl Breaker {
    pub fn failures(&self) -> u32 {
        self.failures.unwrap_or(3)
    }
    pub fn disagreements(&self) -> u32 {
        self.disagreements.unwrap_or(1)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyFile {
    owner: Option<String>,
    tz: Option<String>,
    #[serde(default)]
    packs: Vec<String>,
    #[serde(default)]
    rule: Vec<Rule>,
    #[serde(default)]
    breaker: Breaker,
    #[serde(default)]
    via: Vec<Via>,
    #[serde(default)]
    remind: Option<RemindFile>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemindFile {
    after: Option<String>,
    every: Option<String>,
}

/// `[remind]`: when a question that waits is said again (in its thread, on the channels it
/// was posted on). Without it: after a day, then once a day. `after = "0"` never.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Remind {
    pub after_secs: i64,
    pub every_secs: i64,
}

impl Default for Remind {
    fn default() -> Self {
        Remind { after_secs: 86_400, every_secs: 86_400 }
    }
}

/// `[[via]]`: a channel whose replies, from the person's id there, the person accepts as
/// their own answers, for these decisions (`answer` for sessions' questions). Without one,
/// only the terminal answers. What the person answers for alone is never answered there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Via {
    /// `<compartment>/<channel>`.
    pub channel: String,
    pub decisions: Vec<String>,
    /// Only these extensions may receive the person's confirmation or choice here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dialog_choices: Vec<String>,
}

/// The decisions cpt queue the person on a channel (`[[via]]`): what the question queue holds.
pub const ASKED: &[&str] = &["accept", "send", "dispatch", "answer"];

/// What a policy names that the tree does not have: a send rule's `to` that is not a
/// channel, a `[[via]]` channel that is not there or takes no questions. Not errors of the
/// policy itself (a label may come later), but a rule that never applies is a mistake.
pub fn unmatched(p: &Policy, compartments: &[crate::intake::Compartment]) -> Vec<String> {
    let mut out = Vec::new();
    for e in &p.rules {
        if !e.covers("send") || e.rule.to.is_empty() {
            continue;
        }
        let scope: Vec<&crate::intake::Compartment> =
            compartments.iter().filter(|c| e.rule.compartment.is_empty() || c.id.as_str() == e.rule.compartment).collect();
        for t in &e.rule.to {
            if !scope.iter().any(|c| c.label.channel.contains_key(t)) {
                out.push(format!(
                    "rule {}: to = {t:?} is not a channel of {}: a send rule's `to` names the channel ([channel.<name>] in the label), not a destination there",
                    e.id,
                    if e.rule.compartment.is_empty() { "any compartment".to_owned() } else { e.rule.compartment.clone() }
                ));
            }
        }
    }
    for v in &p.via {
        let Some((c, name)) = v.channel.split_once('/') else { continue };
        match compartments.iter().find(|x| x.id.as_str() == c).map(|x| x.label.channel.get(name)) {
            None => out.push(format!("via {:?}: '{c}' is not an active compartment", v.channel)),
            Some(None) => out.push(format!("via {:?}: '{c}' has no channel '{name}'", v.channel)),
            Some(Some(ch)) if ch.questions.is_none() || ch.person.is_none() => {
                out.push(format!("via {:?}: the channel takes no questions (give it questions and person)", v.channel))
            }
            _ => {}
        }
    }
    out
}

/// A control pack: what a guideline requires of delegated decisions. It only tightens.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    #[serde(default)]
    pub title: String,
    /// Where the requirements come from (a document, a section): for the person reading.
    #[serde(default)]
    pub basis: Vec<String>,
    /// Decisions that may not be delegated at all, or one operation of a decision
    /// (`<decision>:<what>`, as `label:widen`).
    #[serde(default)]
    pub forbid: Vec<String>,
    /// false: every rule stays in the shadow.
    #[serde(default = "yes")]
    pub live: bool,
    /// The least share of live decisions sampled for the person.
    #[serde(default)]
    pub sample_min: f64,
    /// The most delegated decisions per rule per day.
    #[serde(default)]
    pub daily_max: Option<u32>,
    /// Hours delegated decisions may be taken in (every pack's and the rule's must hold).
    #[serde(default)]
    pub hours: Option<String>,
    /// Shadow decisions the person agreed with, in a row, before a rule may go live.
    #[serde(default)]
    pub shadow_agreed_min: Option<u32>,
    /// The tightest breaker limits.
    #[serde(default)]
    pub breaker: Breaker,
    /// The least number of keys a decision's rule must name (`share = 2`).
    #[serde(default)]
    pub keys_min: BTreeMap<String, u32>,
    /// prune: the least age, in days, of what a rule may remove.
    #[serde(default)]
    pub keep_days_min: Option<u32>,
    /// new: a rule makes only compartments that end, at most this many days ahead.
    #[serde(default)]
    pub until_max_days: Option<u32>,
    /// new: and with at most this many days of grace.
    #[serde(default)]
    pub grace_max_days: Option<u32>,
    /// close: no rule deletes a compartment's data before it is handed over (see
    /// [`crate::handover::handed_over`]); a close that keeps the data stays a rule's.
    #[serde(default)]
    pub close_requires_handover: bool,
    /// close: no rule deletes a compartment's data unless its last backup holds it as it is
    /// (see [`crate::backup::backed_up`]).
    #[serde(default)]
    pub close_requires_backup: bool,
    /// backup: what a rule backs up holds another compartment's information only on its
    /// owner's consent (`backup = true` in the agreement), never on the reader's claim.
    #[serde(default)]
    pub backup_requires_owner_consent: bool,
}

impl Pack {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if let Some(h) = &self.hours {
            parse_hours(h).map_err(|_| "hours needs a window like 09:00-18:00")?;
        }
        if !(0.0..=1.0).contains(&self.sample_min) {
            return Err("sample_min is between 0 and 1".into());
        }
        Ok(())
    }
}

fn yes() -> bool {
    true
}

/// A rule as it applies: the packs' requirements folded in.
#[derive(Debug, Clone, Serialize)]
pub struct Effective {
    pub id: String,
    #[serde(flatten)]
    pub rule: Rule,
    /// The decisions it takes (one for a TOML rule; a Cedar rule's scope may name several).
    pub decisions: Vec<String>,
    /// Where it is written: autonomy.toml, or autonomy.cedar (with its name there).
    pub written_in: String,
    /// A Cedar rule's permit, with cpt's values bound in: what decides whether it applies.
    #[serde(skip)]
    pub bound: Option<std::sync::Arc<crate::cedar::Bound>>,
    /// Every hours window that must hold.
    pub windows: Vec<String>,
    /// Live as written, but held in the shadow by a pack (and why).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadowed_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow_agreed_min: Option<u32>,
    /// The decisions a pack's `keys_min` leaves this rule too few keys for, and why: it
    /// never decides them, and no later rule decides in its place (see `consider`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[serde(default)]
    pub keys_short: BTreeMap<String, String>,
    /// close: a pack that says `close_requires_handover` (its name): the rule deletes no
    /// data before the compartment is handed over.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requires_handover: Option<String>,
    /// close: a pack that says `close_requires_backup` (its name).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requires_backup: Option<String>,
    /// backup: a pack that says `backup_requires_owner_consent` (its name).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requires_owner_consent: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Policy {
    #[serde(skip)]
    config_dir: Option<PathBuf>,
    pub owner: Option<String>,
    pub tz: String,
    #[serde(skip)]
    zone: Zone,
    pub packs: BTreeMap<String, Pack>,
    pub rules: Vec<Effective>,
    /// Rules not used, and why.
    pub dropped: Vec<Value>,
    pub breaker: Breaker,
    /// The policy file's sha256: what every decision names.
    pub sha256: Option<String>,
    /// Packs written in Cedar (`<config>/controls/<name>.cedar`): forbid policies, by pack.
    #[serde(skip)]
    pub cedar: Vec<(String, std::sync::Arc<crate::cedar::Forbids>)>,
    /// Their policies' names, for the person reading `cpt autonomy show`.
    pub cedar_policies: BTreeMap<String, Vec<String>>,
    /// The channels the person answers on, and for what.
    pub via: Vec<Via>,
    pub remind: Remind,
}

impl Policy {
    /// Whether the person's reply on `channel` (`<compartment>/<name>`) answers `decision`.
    pub fn answers_via(&self, channel: &str, q: &crate::queue::Question) -> bool {
        q.remote_reply()
            && self.via.iter().any(|v| {
                v.channel == channel
                    && v.decisions.contains(&q.decision)
                    && (q.kind != crate::queue::Kind::Answer
                        || !q.requires_choice()
                        || q.from.strip_prefix("ext:").is_some_and(|ext| v.dialog_choices.iter().any(|n| n == ext)))
            })
    }
}

/// The rule's id: a hash of what it says, so a changed rule is a new rule (with its own
/// counts and its own shadow record).
/// Who a rule's decision is by: `policy:<rule> (owner <owner>)`, or for a built-in rule, cpt's
/// (no one wrote it; the person may replace or forbid it).
/// The rule a [`decided_by`] name is of (`policy:<rule> (...)`), if it is a rule's.
pub fn rule_of(by: &str) -> Option<&str> {
    by.strip_prefix("policy:").and_then(|x| x.split(' ').next()).filter(|x| !x.is_empty())
}

pub fn decided_by(rule: &str, owner: Option<&str>) -> String {
    if builtin_rules().iter().any(|(id, _)| *id == rule) {
        format!("policy:{rule} ({BUILTIN})")
    } else {
        format!("policy:{rule} (owner {})", owner.unwrap_or_default())
    }
}

/// Where cpt's built-in rules are written, as `cpt autonomy show` says.
pub const BUILTIN: &str = "cpt (built-in)";

/// cpt's built-in rules, live from the start: decisions that only keep a record, whose asking
/// the person every time would be noise. Each is the person's to replace (a rule of theirs
/// for the decision) or forbid (a pack, a Cedar forbid, a hold).
/// * `default-knowledge-used`: recording that a Work's criterion used a knowledge note
///   (`cpt knowledge used`: the statistics knowledge is measured by). Adopting a recipe from
///   that evidence (`cpt knowledge adopt-recipe`) is not covered.
pub fn builtin_rules() -> Vec<(&'static str, Rule)> {
    let mut used: Rule = toml::from_str("decision = \"knowledge\"\nmode = \"live\"").expect("the built-in rule parses");
    used.only = Some("used");
    vec![("default-knowledge-used", used)]
}

pub fn rule_id(r: &Rule) -> String {
    let text = serde_json::to_string(r).unwrap_or_default();
    format!("r-{}", &audit::sha256_hex(text.as_bytes())[..12])
}

/// The policy's time zone: a fixed offset, or a named zone whose offset is read for each
/// moment (summer time). Never one offset taken at load for a named zone: a process that
/// runs across a change would be an hour off (model A7).
#[derive(Debug, Clone)]
pub enum Zone {
    Fixed(i64),
    Named(jiff::tz::TimeZone),
}

impl Default for Zone {
    fn default() -> Self {
        Zone::Fixed(0)
    }
}

impl Zone {
    /// The offset from UTC at unix second `at`, in seconds.
    pub fn offset_at(&self, at: i64) -> i64 {
        match self {
            Zone::Fixed(s) => *s,
            Zone::Named(tz) => jiff::Timestamp::from_second(at).map(|t| tz.to_offset(t).seconds() as i64).unwrap_or(0),
        }
    }
}

impl Policy {
    /// Unix second `at` moved to the policy's local time (its minute of the day and its day).
    pub fn local(&self, at: i64) -> i64 {
        at + self.zone.offset_at(at)
    }
}

/// `+09:00` / `-05:30`, or a time zone name of the built-in database (`Asia/Tokyo`).
pub fn parse_tz(tz: &str) -> Result<Zone, String> {
    let bad = || format!("tz is an offset like +09:00 or -05:00, or a time zone name like Asia/Tokyo; not {tz:?}");
    let (sign, rest) = match tz.as_bytes().first() {
        Some(b'+') => (1, &tz[1..]),
        Some(b'-') => (-1, &tz[1..]),
        _ => {
            if tz.is_empty() || tz.len() > 64 || !tz.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_+-".contains(&b)) {
                return Err(bad());
            }
            return jiff::tz::TimeZone::get(tz).map(Zone::Named).map_err(|_| bad());
        }
    };
    let (h, m) = rest.split_once(':').ok_or_else(bad)?;
    if !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let (h, m): (i64, i64) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    if h > 14 || m > 59 {
        return Err(bad());
    }
    Ok(Zone::Fixed(sign * (h * 3600 + m * 60)))
}

/// `HH:MM-HH:MM` in minutes of the day; a window past midnight wraps (22:00-06:00).
fn parse_hours(h: &str) -> Result<(u32, u32), String> {
    let bad = || format!("hours are like 09:00-18:00; not {h:?}");
    let min = |s: &str| -> Result<u32, String> {
        let (a, b) = s.trim().split_once(':').ok_or_else(bad)?;
        let (a, b): (u32, u32) = (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?);
        if a > 24 || b > 59 || (a == 24 && b > 0) {
            return Err(bad());
        }
        Ok(a * 60 + b)
    };
    let (a, b) = h.split_once('-').ok_or_else(bad)?;
    let (a, b) = (min(a)?, min(b)?);
    if a == b {
        return Err(bad());
    }
    Ok((a, b))
}

fn in_window(h: &str, minute: u32) -> bool {
    match parse_hours(h) {
        Ok((a, b)) if a < b => minute >= a && minute < b,
        Ok((a, b)) => minute >= a || minute < b,
        Err(_) => false,
    }
}

fn read_toml<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Option<T>, String> {
    match fs::read_to_string(path) {
        Ok(t) => toml::from_str(&t).map(Some).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// Read the policy and its packs. No file: nothing is delegated. A policy that cannot be
/// read is an error, never "nothing delegated" silently.
pub fn load(config_dir: &Path) -> Result<Policy, String> {
    let path = config_dir.join(POLICY_FILE);
    let cedar_path = config_dir.join(CEDAR_FILE);
    let cedar_text = match fs::read_to_string(&cedar_path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("cannot read {}: {e}", cedar_path.display())),
    };
    // No policy: only cpt's built-in rules (below).
    // Parse and fingerprint the same snapshot, even during an atomic replacement.
    let text = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let f: PolicyFile = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let sha256 = Some(audit::sha256_hex(format!("{text}\n--\n{}", cedar_text.as_deref().unwrap_or_default()).as_bytes()));
    let tz = f.tz.clone().unwrap_or_else(|| "+00:00".into());
    let zone = parse_tz(&tz).map_err(|e| format!("{}: {e}", path.display()))?;
    let cedar_rules = match &cedar_text {
        Some(t) => Some(crate::cedar::parse_rules(t, &cedar_path.display().to_string(), DELEGABLE)?),
        None => None,
    };
    let any_rule = !f.rule.is_empty() || cedar_rules.as_ref().is_some_and(|(r, _)| !r.is_empty());
    if any_rule && f.owner.as_deref().is_none_or(|o| o.trim().is_empty()) {
        return Err(format!("{}: name the accountable person: owner = \"...\" (rules decide in their name)", path.display()));
    }
    let mut packs = BTreeMap::new();
    let mut cedar = Vec::new();
    let mut cedar_policies = BTreeMap::new();
    for name in &f.packs {
        if !crate::name::ok(name) {
            return Err(format!("{}: pack name {name:?}: lowercase letters, digits, '-' and '_', a letter or digit first, at most 63", path.display()));
        }
        let p = config_dir.join(CONTROLS_DIR).join(format!("{name}.toml"));
        let cp = config_dir.join(CONTROLS_DIR).join(format!("{name}.cedar"));
        // A pack is a .toml, a .cedar, or both.
        match fs::read_to_string(&cp) {
            Ok(text) => {
                let f = crate::cedar::Forbids::parse(crate::cedar::Kind::Pack, &text, &cp.display().to_string())?;
                cedar_policies.insert(name.clone(), f.names.clone());
                cedar.push((name.clone(), std::sync::Arc::new(f)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot read {}: {e}", cp.display())),
        }
        let pack: Pack = match read_toml(&p)? {
            Some(x) => x,
            None if cedar.iter().any(|(n, _)| n == name) => Pack { live: true, ..Default::default() },
            None => return Err(format!("{}: pack '{name}' is not there ({} or {})", path.display(), p.display(), cp.display())),
        };
        pack.validate().map_err(|e| format!("{}: {e}", p.display()))?;
        packs.insert(name.clone(), pack);
    }
    let mut breaker = f.breaker.clone();
    // Against the limits as they apply (the defaults when the policy names none): a pack's
    // looser limit never replaces a default (docs/formal/autonomy A2).
    for p in packs.values() {
        if let Some(n) = p.breaker.failures {
            breaker.failures = Some(breaker.failures().min(n));
        }
        if let Some(n) = p.breaker.disagreements {
            breaker.disagreements = Some(breaker.disagreements().min(n));
        }
    }
    let mut rules = Vec::new();
    let mut dropped = Vec::new();
    for r in f.rule {
        let id = rule_id(&r);
        let say = |why: String| json!({ "id": id, "decision": r.decision, "why": why });
        if NEVER.contains(&r.decision.as_str()) {
            return Err(format!("{}: '{}' is never delegated: the person answers for it", path.display(), r.decision));
        }
        if PLANNED.contains(&r.decision.as_str()) {
            dropped.push(say("not delegable yet in this cpt".into()));
            continue;
        }
        if !DELEGABLE.contains(&r.decision.as_str()) {
            return Err(format!("{}: no decision {:?} (delegable: {})", path.display(), r.decision, DELEGABLE.join(", ")));
        }
        if r.compartment != "*" {
            crate::label::CompartmentId::new(&r.compartment).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        if !(0.0..=1.0).contains(&r.sample) {
            return Err(format!("{}: sample is between 0 and 1", path.display()));
        }
        if let Some(h) = &r.hours {
            parse_hours(h).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        match (r.decision.as_str(), r.advice.as_deref()) {
            ("accept", None | Some("ok") | Some("any")) | ("rework", None | Some("concerns")) => {}
            (d, Some(a)) => return Err(format!("{}: advice = {a:?} does not apply to {d}", path.display())),
            (_, None) => {}
        }
        let d = r.decision.as_str();
        let misplaced = [
            ("review_delivered", r.review_delivered, &["accept", "rework"][..]),
            ("review_waiting", r.review_waiting, &["accept", "rework"][..]),
            ("recipe", r.recipe.is_some(), &["accept", "rework"][..]),
            ("source", r.source.is_some(), &["dispatch", "capture", "record", "answer"][..]),
            ("keys", !r.keys.is_empty(), KEYED),
            ("to", !r.to.is_empty(), &["share", "handover", "backup", "send", "act"][..]),
            ("from", !r.from.is_empty(), &["release"][..]),
            ("keep_days", r.keep_days.is_some(), &["prune"][..]),
            ("delete_data", r.delete_data, &["close"][..]),
            ("until_max_days", r.until_max_days.is_some(), &["new"][..]),
            ("grace_max_days", r.grace_max_days.is_some(), &["new"][..]),
            ("tools", !r.tools.is_empty(), &["tools", "act"][..]),
            ("irreversible", r.irreversible, &["act"][..]),
            ("key_record", r.key_record.is_some(), KEYED),
            ("lead_minutes", r.lead_minutes.is_some(), &["record"][..]),
            ("grace_minutes", r.grace_minutes.is_some(), &["record"][..]),
            ("overrun_minutes", r.overrun_minutes.is_some(), &["record"][..]),
            ("rule_accepted", r.rule_accepted, &["record"][..]),
            ("adhoc_minutes", r.adhoc_minutes.is_some(), &["record"][..]),
            ("files", !r.files.is_empty(), &["config"][..]),
            ("what", !r.what.is_empty(), WITH_WHAT),
        ];
        if let Some((f, _, for_)) = misplaced.iter().find(|(_, set, for_)| *set && !for_.contains(&d)) {
            return Err(format!("{}: {f} is for {}, not {d}", path.display(), for_.join("/")));
        }
        // One wildcard for every pattern (cpt_core::pattern); a filter rule's `what` holds
        // kinds of findings, checked below.
        if d != "filter" {
            if let Some((w, e)) = r.what.iter().find_map(|w| cpt_core::pattern::Pattern::operation(w).err().map(|e| (w, e))) {
                return Err(format!("{}: what has {w:?}: {e}", path.display()));
            }
        }
        if d == "act" {
            if let Some((t, e)) = r.tools.iter().find_map(|t| cpt_core::pattern::Pattern::parse(t).err().map(|e| (t, e))) {
                return Err(format!("{}: tools has {t:?}: {e}", path.display()));
            }
        }
        if r.review_waiting && !r.review_delivered {
            return Err(format!("{}: review_waiting needs review_delivered = true (it re-judges a delivery as --auto does)", path.display()));
        }
        if d == "release" && r.keys.is_empty() {
            return Err(format!("{}: a release rule names keys: roles whose agents read the file first (nobody reading it is no release)", path.display()));
        }
        if d == "answer" {
            if let Some(source) = &r.source {
                if !source
                    .split_once("/ext:")
                    .is_some_and(|(c, ext)| c == r.compartment && c != crate::store::OPERATOR && crate::name::ok(c) && crate::name::ok(ext))
                {
                    return Err(format!("{}: a dialog answer rule must name one compartment and source = \"<compartment>/ext:<extension>\"", path.display()));
                }
            }
        }
        if d == "answer" && r.keys.is_empty() {
            return Err(format!("{}: an answer rule names keys: the read-only roles that answer from the compartment's files", path.display()));
        }
        if d == "prune" && (r.keep_days.is_none() || r.compartment != "*") {
            return Err(format!("{}: a prune rule names keep_days, and is for the whole tree (compartment = \"*\")", path.display()));
        }
        if d == "record" {
            check_record(&r).map_err(|e| format!("{}: a record rule {e}", path.display()))?;
        }
        if d == "config" {
            if r.files.is_empty() || r.compartment != "*" {
                return Err(format!(
                    "{}: a config rule names the files it may accept (files = [...]), and is for the whole tree (compartment = \"*\")",
                    path.display()
                ));
            }
            for f in &r.files {
                crate::ext::rule_may_accept(f).map_err(|e| format!("{}: a config rule: {e}", path.display()))?;
            }
        }
        if d == "filter" {
            if r.what.is_empty() {
                return Err(format!("{}: a filter rule names the kinds of findings it may let through (what = [\"pii\", ...])", path.display()));
            }
            for k in &r.what {
                crate::filter::rule_may_pass(k).map_err(|e| format!("{}: a filter rule: {e}", path.display()))?;
            }
        }
        if let Some((name, _)) = packs.iter().find(|(_, p)| p.forbid.contains(&r.decision)) {
            dropped.push(say(format!("pack '{name}' forbids delegating {}", r.decision)));
            continue;
        }
        // A rule short of keys is not dropped: it never decides, but it keeps any
        // rule behind it from deciding in its place.
        if let Some((name, n)) = packs.iter().find_map(|(name, p)| p.keys_min.get(&r.decision).filter(|n| (r.keys.len() as u32) < **n).map(|n| (name, n))) {
            dropped.push(say(format!("pack '{name}' needs {n} key(s) for {}; the rule names {}", r.decision, r.keys.len())));
        }
        let decisions = vec![r.decision.clone()];
        rules.push(fold(&packs, id, r, decisions, POLICY_FILE.into(), None));
    }
    // The Cedar rules, after the TOML ones (the first rule that takes a request decides).
    if let Some((specs, forbids)) = cedar_rules {
        let origin = cedar_path.display().to_string();
        if !forbids.trim().is_empty() {
            let fb = crate::cedar::Forbids::parse(crate::cedar::Kind::Pack, &forbids, &origin)?;
            cedar_policies.insert(CEDAR_FILE.into(), fb.names.clone());
            cedar.insert(0, (CEDAR_FILE.into(), std::sync::Arc::new(fb)));
        }
        for spec in specs {
            let id = format!("r-{}", &audit::sha256_hex(spec.text.as_bytes())[..12]);
            let num = |k: &str| -> Result<Option<f64>, String> {
                spec.annotations.get(k).map(|v| v.parse::<f64>().map_err(|_| format!("{origin}: rule {}: @{k} is a number, not {v:?}", spec.name))).transpose()
            };
            let mode = match spec.annotations.get("mode").map(String::as_str) {
                None | Some("shadow") => Mode::Shadow,
                Some("live") => Mode::Live,
                Some(m) => return Err(format!("{origin}: rule {}: @mode is shadow or live, not {m:?}", spec.name)),
            };
            let keys: Vec<String> =
                spec.annotations.get("keys").map(|k| k.split(',').map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
            let rule = Rule {
                decision: spec.actions.join(","),
                compartment: spec.compartment.clone(),
                recipe: None,
                review_delivered: false,
                review_waiting: false,
                source: None,
                mode,
                advice: None,
                hours: None,
                daily: num("daily")?.map(|d| d as u32),
                sample: num("sample")?.unwrap_or(0.0),
                keys,
                to: Vec::new(),
                from: Vec::new(),
                keep_days: num("keep_days")?.map(|d| d as u32),
                delete_data: false,
                until_max_days: num("until_max_days")?.map(|d| d as u32),
                grace_max_days: num("grace_max_days")?.map(|d| d as u32),
                tools: Vec::new(),
                key_record: None,
                lead_minutes: None,
                grace_minutes: None,
                overrun_minutes: None,
                rule_accepted: false,
                adhoc_minutes: None,
                only: None,
                files: Vec::new(),
                what: Vec::new(),
                // act: `@irreversible("true")` lets the rule decide irreversible writes too.
                irreversible: match spec.annotations.get("irreversible").map(String::as_str) {
                    None | Some("false") => false,
                    Some("true") => true,
                    Some(x) => return Err(format!("{origin}: rule {}: @irreversible is \"true\" or \"false\", not {x:?}", spec.name)),
                },
            };
            if !(0.0..=1.0).contains(&rule.sample) {
                return Err(format!("{origin}: rule {}: @sample is between 0 and 1", spec.name));
            }
            let say = |why: String| json!({ "id": id, "decision": rule.decision, "why": why });
            if !rule.keys.is_empty() && spec.actions.iter().any(|a| !KEYED.contains(&a.as_str())) {
                return Err(format!("{origin}: rule {}: @keys is for {} only", spec.name, KEYED.join(", ")));
            }
            if spec.actions.iter().any(|a| a == "answer") && rule.keys.is_empty() {
                return Err(format!("{origin}: rule {}: an answer rule names @keys (the read-only roles that answer)", spec.name));
            }
            if spec.actions.iter().any(|a| a == "release") && rule.keys.is_empty() {
                return Err(format!("{origin}: rule {}: a release rule names @keys (roles whose agents read the file first)", spec.name));
            }
            if spec.actions.iter().any(|a| a == "config") {
                return Err(format!("{origin}: rule {}: a config rule is written in {POLICY_FILE} (it names the files it may accept, and cpt keeps the gate, controls and ext the person's); Cedar may forbid config", spec.name));
            }
            if spec.actions.iter().any(|a| a == "record") {
                return Err(format!("{origin}: rule {}: a record rule is written in {POLICY_FILE} (cpt checks its calendar source, start window and daily cap); Cedar may forbid record", spec.name));
            }
            if spec.actions.iter().any(|a| a == "prune") && rule.keep_days.is_none() {
                return Err(format!("{origin}: rule {}: a prune rule names @keep_days", spec.name));
            }
            // What the TOML packs take away, per decision.
            let mut decisions = spec.actions.clone();
            decisions.retain(|d| !packs.values().any(|p| p.forbid.contains(d)));
            if decisions.is_empty() {
                dropped.push(say("the packs forbid every decision it names".into()));
                continue;
            }
            let written_in = format!("{CEDAR_FILE} ({})", spec.name);
            let mut e = fold(&packs, id, rule, decisions, written_in, None);
            let bound_text = crate::cedar::bind(&spec.text, &binding(&e, false));
            e.bound = Some(std::sync::Arc::new(crate::cedar::Bound::new(&bound_text, &origin)?));
            rules.push(e);
        }
    }
    // cpt's built-in rules, after the person's: each only where no rule of the person's takes
    // its decision (the person's rule, even in the shadow, decides instead), and narrowed or
    // forbidden by the packs as any rule.
    for (id, r) in builtin_rules() {
        if rules.iter().any(|e: &Effective| e.decisions.contains(&r.decision)) {
            continue;
        }
        let say = |why: String| json!({ "id": id, "decision": r.decision, "why": why });
        if let Some((name, _)) = packs.iter().find(|(_, p)| p.forbid.contains(&r.decision)) {
            dropped.push(say(format!("pack '{name}' forbids delegating {}", r.decision)));
            continue;
        }
        if let Some((name, n)) = packs.iter().find_map(|(name, p)| p.keys_min.get(&r.decision).filter(|n| **n > 0).map(|n| (name, n))) {
            dropped.push(say(format!("pack '{name}' needs {n} key(s) for {}; the built-in rule names none", r.decision)));
            continue;
        }
        let decisions = vec![r.decision.clone()];
        rules.push(fold(&packs, id.into(), r, decisions, BUILTIN.into(), None));
    }
    for v in &f.via {
        let bad = |why: String| Err(format!("{}: via {:?}: {why}", path.display(), v.channel));
        if v.channel.split('/').count() != 2 || v.channel.split('/').any(|x| x.is_empty()) {
            return bad("name the channel as <compartment>/<channel>".into());
        }
        if !v.dialog_choices.is_empty() && (!v.decisions.iter().any(|d| d == "answer") || v.dialog_choices.iter().any(|name| !crate::name::ok(name))) {
            return bad("dialog_choices needs the answer decision and exact extension names".into());
        }
        if let Some(d) = v.decisions.iter().find(|d| NEVER.contains(&d.as_str())) {
            return bad(format!("'{d}' is the person's alone and is answered only at a terminal"));
        }
        if let Some(d) = v.decisions.iter().find(|d| !ASKED.contains(&d.as_str())) {
            return bad(format!("'{d}' is not asked on a channel (these are: {})", ASKED.join(", ")));
        }
    }
    let remind = match &f.remind {
        None => Remind::default(),
        Some(r) => {
            let d = Remind::default();
            let after = r
                .after
                .as_deref()
                .map(|x| if x.trim() == "0" { Ok(0) } else { crate::intake::duration(x) })
                .transpose()
                .map_err(|e| format!("{}: remind.after: {e}", path.display()))?
                .unwrap_or(d.after_secs);
            let every = r
                .every
                .as_deref()
                .map(crate::intake::duration)
                .transpose()
                .map_err(|e| format!("{}: remind.every: {e}", path.display()))?
                .unwrap_or(d.every_secs);
            if every < 3600 {
                return Err(format!("{}: remind.every: at least 1h", path.display()));
            }
            Remind { after_secs: after, every_secs: every }
        }
    };
    Ok(Policy {
        config_dir: Some(config_dir.to_owned()),
        owner: f.owner,
        tz,
        zone,
        packs,
        rules,
        dropped,
        breaker,
        sha256,
        cedar,
        cedar_policies,
        via: f.via,
        remind,
    })
}

/// What a record rule must say: one compartment, a calendar source of it, a daily cap, and
/// a start window and overrun within cpt's caps.
fn check_record(r: &Rule) -> Result<(), String> {
    if r.compartment == "*" {
        return Err("names one compartment (compartment = \"<c>\"), not every one".into());
    }
    if let Some(m) = r.adhoc_minutes {
        // Ad hoc: no calendar, so no source and no window around a scheduled start.
        if !(1..=RECORD_ADHOC_MAX).contains(&m) {
            return Err(format!("names adhoc_minutes, 1 to {RECORD_ADHOC_MAX}"));
        }
        let calendar = [
            ("source", r.source.is_some()),
            ("lead_minutes", r.lead_minutes.is_some()),
            ("grace_minutes", r.grace_minutes.is_some()),
            ("overrun_minutes", r.overrun_minutes.is_some()),
            ("rule_accepted", r.rule_accepted),
        ];
        if let Some((k, _)) = calendar.iter().find(|(_, set)| *set) {
            return Err(format!("with adhoc_minutes starts what no calendar scheduled: it has no {k}"));
        }
        if !r.daily.is_some_and(|d| (1..=RECORD_DAILY_MAX).contains(&d)) {
            return Err(format!("names daily, 1 to {RECORD_DAILY_MAX} recordings a day"));
        }
        return Ok(());
    }
    match r.source.as_deref().and_then(|s| s.split_once('/')) {
        Some((c, name)) if c == r.compartment && !name.is_empty() && !name.contains('/') => {}
        _ => return Err(format!("names the calendar it starts from: source = \"{}/<calendar source>\"", r.compartment)),
    }
    if !r.daily.is_some_and(|d| (1..=RECORD_DAILY_MAX).contains(&d)) {
        return Err(format!("names daily, 1 to {RECORD_DAILY_MAX} events a day"));
    }
    for (k, v, max) in [
        ("lead_minutes", r.lead_minutes, RECORD_LEAD_MAX),
        ("grace_minutes", r.grace_minutes, RECORD_GRACE_MAX),
        ("overrun_minutes", r.overrun_minutes, RECORD_OVERRUN_MAX),
    ] {
        if v.is_some_and(|v| v > max) {
            return Err(format!("{k} is at most {max}"));
        }
    }
    Ok(())
}

/// A rule with the TOML packs folded in.
fn fold(
    packs: &BTreeMap<String, Pack>,
    id: String,
    r: Rule,
    decisions: Vec<String>,
    written_in: String,
    bound: Option<std::sync::Arc<crate::cedar::Bound>>,
) -> Effective {
    let mut rule = r.clone();
    let mut windows: Vec<String> = r.hours.iter().cloned().collect();
    let mut shadowed_by = None;
    let mut agreed_min: Option<u32> = None;
    let mut requires_handover = None;
    let mut requires_backup = None;
    let mut requires_owner_consent = None;
    for (name, p) in packs {
        if p.close_requires_handover && decisions.iter().any(|d| d == "close") {
            requires_handover.get_or_insert_with(|| name.clone());
        }
        if p.close_requires_backup && decisions.iter().any(|d| d == "close") {
            requires_backup.get_or_insert_with(|| name.clone());
        }
        if p.backup_requires_owner_consent && decisions.iter().any(|d| d == "backup") {
            requires_owner_consent.get_or_insert_with(|| name.clone());
        }
        if let (Some(min), Some(k)) = (p.keep_days_min, rule.keep_days) {
            rule.keep_days = Some(k.max(min));
        }
        if decisions.iter().any(|d| d == "new") {
            let tighter = |a: Option<u32>, b: Option<u32>| match (a, b) {
                (Some(x), Some(y)) => Some(x.min(y)),
                (x, y) => x.or(y),
            };
            rule.until_max_days = tighter(rule.until_max_days, p.until_max_days);
            rule.grace_max_days = tighter(rule.grace_max_days, p.grace_max_days);
        }
        rule.sample = rule.sample.max(p.sample_min);
        if let Some(m) = p.daily_max {
            rule.daily = Some(rule.daily.map_or(m, |d| d.min(m)));
        }
        windows.extend(p.hours.iter().cloned());
        if !p.live && rule.mode == Mode::Live {
            shadowed_by = Some(format!("pack '{name}' keeps delegated decisions in the shadow"));
        }
        if let Some(n) = p.shadow_agreed_min {
            agreed_min = Some(agreed_min.map_or(n, |m| m.max(n)));
        }
    }
    let mut keys_short = BTreeMap::new();
    for (name, p) in packs {
        for d in &decisions {
            if let Some(n) = p.keys_min.get(d).filter(|n| (rule.keys.len() as u32) < **n) {
                keys_short.entry(d.clone()).or_insert_with(|| format!("pack '{name}' needs {n} key(s) for {d}; the rule names {}", rule.keys.len()));
            }
        }
    }
    Effective {
        id,
        rule,
        decisions,
        written_in,
        bound,
        windows,
        shadowed_by,
        keys_short,
        shadow_agreed_min: agreed_min,
        requires_handover,
        requires_backup,
        requires_owner_consent,
    }
}

fn cedar_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn minutes_of(h: &str) -> Option<(u32, u32)> {
    parse_hours(h).ok()
}

/// What cpt decided of a rule, as a Cedar condition: its id, mode, keys and sample (and,
/// for an analysis, its daily cap and hours, which cpt checks itself at run time).
pub fn binding(e: &Effective, for_analysis: bool) -> String {
    let mut c = vec![
        format!("context.rule == {}", cedar_str(&e.id)),
        format!("context.mode == {}", cedar_str(if e.rule.mode == Mode::Live { "live" } else { "shadow" })),
        format!("context.keys_named == {}", e.rule.keys.len()),
        format!("context.sample_permille == {}", (e.rule.sample * 1000.0).round() as i64),
    ];
    if for_analysis {
        if let Some(d) = e.rule.daily {
            c.push(format!("context.decided_today < {d}"));
        }
        for w in &e.windows {
            if let Some((a, b)) = minutes_of(w) {
                c.push(if a < b {
                    format!("(context.minute >= {a} && context.minute < {b})")
                } else {
                    format!("(context.minute >= {a} || context.minute < {b})")
                });
            }
        }
    }
    c.join(" && ")
}

/// A rule as one Cedar permit, as it runs: a Cedar rule's own permit, or a TOML rule
/// written the same way. What `cpt autonomy show` prints and what an analysis reads.
pub fn as_cedar(e: &Effective) -> String {
    if let Some(b) = &e.bound {
        // The run-time permit, plus what cpt checks outside it.
        return crate::cedar::bind(&b.text, &binding(e, true));
    }
    let r = &e.rule;
    let resource = if r.compartment == "*" { "resource".to_owned() } else { format!("resource == Cpt::Compartment::{}", cedar_str(&r.compartment)) };
    let mut c = vec![binding(e, true)];
    let list = |v: &[String]| format!("[{}]", v.iter().map(|x| cedar_str(x)).collect::<Vec<_>>().join(", "));
    if let Some(x) = &r.recipe {
        c.push(format!("(context has recipe && context.recipe == {})", cedar_str(x)));
    }
    if let Some(x) = &r.source {
        c.push(format!("(context has source && context.source == {})", cedar_str(x)));
    }
    match (r.decision.as_str(), r.advice.as_deref()) {
        ("accept", Some("any")) => {}
        ("accept", _) => c.push("(context has advice && context.advice == \"ok\")".into()),
        ("rework", _) => c.push("(context has advice && context.advice == \"concerns\")".into()),
        _ => {}
    }
    if !r.to.is_empty() {
        c.push(format!("(context has to && {}.contains(context.to))", list(&r.to)));
    }
    if !r.from.is_empty() {
        c.push(format!("{}.containsAll(context.owners)", list(&r.from)));
    }
    if !r.delete_data {
        c.push("!context.delete_data".into());
    } else {
        if e.requires_handover.is_some() {
            c.push("(!context.delete_data || context.handed_over)".into());
        }
        if e.requires_backup.is_some() {
            c.push("(!context.delete_data || context.backed_up)".into());
        }
    }
    if e.requires_owner_consent.is_some() {
        c.push("(context has owner_consent && context.owner_consent)".into());
    }
    if let Some(k) = r.keep_days {
        c.push(format!("(context has age_days && context.age_days >= {k})"));
    }
    if !r.tools.is_empty() {
        c.push(format!("(context has tool && {}.contains(context.tool))", list(&r.tools)));
    }
    if !r.files.is_empty() {
        let one = |f: &String| match f.strip_suffix('/') {
            Some(dir) => format!("context.subject like {}", cedar_str(&format!("{dir}/*"))),
            None => format!("context.subject == {}", cedar_str(f)),
        };
        c.push(format!("({})", r.files.iter().map(one).collect::<Vec<_>>().join(" || ")));
    }
    format!("@id({}) permit (principal, action == Cpt::Action::{}, {resource})\nwhen {{ {} }};", cedar_str(&e.id), cedar_str(&r.decision), c.join(" && "))
}

impl Effective {
    pub fn covers(&self, decision: &str) -> bool {
        self.decisions.iter().any(|d| d == decision)
    }
}

// ---- holds ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hold {
    pub scope: String,
    pub reason: String,
    pub by: String,
    pub at: String,
}

fn dir(state: &Path) -> PathBuf {
    state.join("autonomy")
}

fn holds_path(state: &Path) -> PathBuf {
    dir(state).join("holds.json")
}

/// A scope: `all`, `compartment:<c>`, `recipe:<c>/<recipe>`, `decision:<d>`, `rule:<id>`,
/// `source:<c>/<source>`.
pub fn check_scope(scope: &str) -> Result<(), String> {
    let ok = match scope.split_once(':') {
        None => scope == "all",
        Some(("compartment", c)) => crate::label::CompartmentId::new(c).is_ok(),
        Some(("recipe" | "source" | "process" | "matter", x)) => {
            x.split_once('/').is_some_and(|(c, r)| crate::label::CompartmentId::new(c).is_ok() && !r.is_empty())
        }
        Some(("decision", d)) => DELEGABLE.contains(&d) || PLANNED.contains(&d),
        // An extension's own scope, which the extension checks (`cpt hold list`):
        // `ext:<name>/<c>`, or something of it, `ext:<name>/<c>/<id>`.
        Some(("ext", x)) => {
            let mut parts = x.splitn(3, '/');
            let (name, c, id) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next());
            crate::name::ok(name) && crate::label::CompartmentId::new(c).is_ok() && id.is_none_or(crate::name::id_ok)
        }
        Some(("rule", id)) => id.starts_with("r-") && id.len() == 14,
        // A loop of <config>/loops.toml (cpt loop run checks it).
        Some(("loop", name)) => crate::loops::name_ok(name),
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(format!("scope {scope:?}: all, compartment:<c>, recipe:<c>/<recipe>, source:<c>/<source>, process:<c>/<name>, matter:<c>/<id>, decision:<d>, rule:<id>, loop:<name> or ext:<name>/<c>[/<id>]"))
    }
}

pub fn holds(state: &Path) -> Result<Vec<Hold>, String> {
    match fs::read(holds_path(state)) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", holds_path(state).display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("cannot read {}: {e}", holds_path(state).display())),
    }
}

fn write_json(path: &Path, v: &impl Serialize) -> Result<(), String> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).map_err(|e| format!("cannot create {}: {e}", p.display()))?;
    }
    crate::channel::write_json(path, &serde_json::to_value(v).map_err(|e| e.to_string())?)
}

/// Hold a scope. Holding only narrows, so anyone may: a person, a program, a breaker.
/// Returns false when the scope was already held.
pub fn hold(root: &Path, state: &Path, scope: &str, reason: &str, by: &str) -> Result<bool, String> {
    check_scope(scope)?;
    if reason.trim().is_empty() {
        return Err("give a reason".into());
    }
    let _l = lock(state)?;
    hold_locked(root, state, scope, reason, by)
}

/// [`hold`], with the autonomy lock held by the caller.
fn hold_locked(root: &Path, state: &Path, scope: &str, reason: &str, by: &str) -> Result<bool, String> {
    let mut h = holds(state)?;
    if h.iter().any(|x| x.scope == scope) {
        return Ok(false);
    }
    let at = crate::clock::rfc3339(crate::clock::now_unix());
    h.push(Hold { scope: scope.into(), reason: reason.chars().take(500).collect(), by: by.into(), at });
    write_json(&holds_path(state), &h)?;
    audit::append(root, &json!({ "tool": "cpt hold", "access": "autonomy", "event": "hold", "scope": scope, "reason": reason, "by": by }))?;
    Ok(true)
}

/// Why rule `e` may not lift the hold on `scope`, if it may not: every hold at once, a hold
/// on the lifting itself, or on a rule that lifts holds (its own among them: a breaker that
/// held it stays until the person lifts it, and two such rules never free each other).
fn unhold_refused(p: &Policy, e: &Effective, scope: &str) -> Option<String> {
    if scope == "all" || scope == "decision:unhold" {
        return Some(format!("a rule does not lift the hold on {scope}: the person does (cpt unhold {scope})"));
    }
    if let Some(id) = scope.strip_prefix("rule:") {
        if id == e.id || p.rules.iter().any(|x| x.id == id && x.covers("unhold")) {
            return Some(format!("a rule does not lift a hold on a rule that lifts holds ({scope}): the person does"));
        }
    }
    None
}

/// Lift a hold: the person's, or a live `unhold` rule's (the caller decides which; see
/// [`consider`] for what no rule lifts).
pub fn unhold(root: &Path, state: &Path, scope: &str, by: &str) -> Result<bool, String> {
    let _l = lock(state)?;
    lift_locked(root, state, |x| x.scope == scope, scope, by)
}

/// Lift `seen`, the hold live `unhold` rule `rule` decided to lift, as `by`: under the lock,
/// only if it is still that very hold (one the person placed since is not lifted on a
/// decision about another), and only while nothing holds the lifting now (every hold,
/// `decision:unhold`, the rule): a hold placed after the decision still stops it.
pub fn unhold_by_rule(root: &Path, state: &Path, seen: &Hold, rule: &str, by: &str) -> Result<bool, String> {
    let _l = lock(state)?;
    let own = format!("rule:{rule}");
    if let Some(x) = holds(state)?.into_iter().find(|x| x.scope == "all" || x.scope == "decision:unhold" || x.scope == own) {
        return Err(format!("held ({}): {}; the person lifts it", x.scope, x.reason));
    }
    lift_locked(root, state, |x| x == seen, &seen.scope, by)
}

/// [`unhold`], with the autonomy lock held by the caller: the holds `which` takes, lifted.
fn lift_locked(root: &Path, state: &Path, which: impl Fn(&Hold) -> bool, scope: &str, by: &str) -> Result<bool, String> {
    let mut h = holds(state)?;
    let n = h.len();
    h.retain(|x| !which(x));
    if h.len() == n {
        return Ok(false);
    }
    write_json(&holds_path(state), &h)?;
    audit::append(root, &json!({ "tool": "cpt unhold", "access": "autonomy", "event": "unhold", "scope": scope, "by": by }))?;
    Ok(true)
}

/// The hold that covers any of `scopes`, if one does.
pub fn held(state: &Path, scopes: &[String]) -> Result<Option<Hold>, String> {
    Ok(holds(state)?.into_iter().find(|h| h.scope == "all" || scopes.contains(&h.scope)))
}

fn lock(state: &Path) -> Result<crate::platform::Locked, String> {
    let d = dir(state);
    fs::create_dir_all(&d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
    let f = crate::platform::lock_file(&d.join(".lock"))?;
    Ok(f)
}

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

fn ledger_path(state: &Path) -> PathBuf {
    dir(state).join("decided.json")
}

pub fn ledger(state: &Path) -> Result<Vec<Decided>, String> {
    match fs::read(ledger_path(state)) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", ledger_path(state).display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("cannot read {}: {e}", ledger_path(state).display())),
    }
}

fn matches(r: &Rule, a: &Ask) -> bool {
    r.decision == a.decision
        && (r.compartment == "*" || r.compartment == a.compartment)
        && r.recipe.as_deref().is_none_or(|x| Some(x) == a.recipe)
        && r.source.as_deref().is_none_or(|x| Some(x) == a.source)
        && match (a.decision, r.advice.as_deref()) {
            ("accept", Some("any")) => true,
            // The default needs the recipe's reviewer to have said ok.
            ("accept", _) => a.advice == Some("ok"),
            ("rework", _) => a.advice == Some("concerns"),
            _ => true,
        }
        && (r.to.is_empty() || a.to.is_some_and(|t| r.to.iter().any(|x| x == t)))
        && (r.from.is_empty() || a.owners.iter().all(|o| r.from.contains(o)))
        && (!a.delete_data || r.delete_data)
        && r.keep_days.is_none_or(|k| a.age_days.is_some_and(|d| d >= k))
        && (a.decision != "new" || r.until_max_days.is_none_or(|m| a.until_days.is_some_and(|d| d <= m)))
        && (a.decision != "new" || r.grace_max_days.is_none_or(|m| a.grace_days.unwrap_or(0) <= m))
        && (r.tools.is_empty()
            || a.tool.is_some_and(|t| {
                r.tools.iter().any(|x| x == t || (a.decision == "act" && x.contains('*') && crate::connect::reads_tool(std::slice::from_ref(x), t)))
            }))
        && (a.effect != Some("irreversible") || r.irreversible)
        // record: a calendar rule starts only what was scheduled, an ad hoc rule only an ad
        // hoc recording no longer than it says.
        && (a.decision != "record"
            || match (r.adhoc_minutes, a.adhoc_minutes) {
                (None, None) => a.scheduled.is_some(),
                (Some(most), Some(asked)) => asked <= most,
                _ => false,
            })
        && (a.decision != "config" || crate::ext::file_in(&r.files, a.subject))
        // filter: every kind it found is one the rule lets through.
        && (a.decision != "filter" || (!a.flags.is_empty() && a.flags.iter().all(|f| r.what.contains(f))))
        && (a.decision == "filter" || if r.what.is_empty() { !opt_in(a) } else { r.what.iter().any(|w| names_what(w, a)) })
        && r.only.is_none_or(|w| w == a.what)
}

/// The scopes a decision falls under, for holds.
pub fn scopes_of(a: &Ask) -> Vec<String> {
    let mut s = vec![format!("compartment:{}", a.compartment), format!("decision:{}", a.decision)];
    if let Some(r) = a.recipe {
        s.push(format!("recipe:{}/{}", a.compartment, r));
    }
    if let Some(x) = a.source {
        s.push(format!("source:{x}"));
        if a.decision == "answer" {
            if let Some((c, ext)) = x.split_once("/ext:") {
                s.push(format!("ext:{ext}/{c}"));
                s.push(format!("ext:{ext}/{c}/{}", a.subject));
            }
        }
    }
    s
}

/// Agreements in a row, newest back, of a rule's shadow and sampled decisions.
fn agreed_in_a_row(l: &[Decided], rule: &str) -> u32 {
    let mut n = 0;
    for d in l.iter().rev().filter(|d| d.rule == rule && d.agreed.is_some()) {
        if d.agreed == Some(true) {
            n += 1;
        } else {
            break;
        }
    }
    n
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
    sample: f64,
    daily: Option<u32>,
    scopes: Vec<String>,
    /// The agreed shadow decisions in a row a pack asks before the rule goes live.
    agreed_min: Option<u32>,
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

/// The first word of an agent's answer, past markdown (`**OK.**`): ok, concerns, or none.
pub fn word_of(answer: &str) -> &'static str {
    let first = answer.trim_start_matches(|c: char| !c.is_alphabetic()).split(|c: char| !c.is_alphabetic()).next().unwrap_or_default().to_lowercase();
    match first.as_str() {
        "ok" => "ok",
        "concerns" => "concerns",
        _ => "none",
    }
}

/// Days from 1970-01-01 to a `YYYY-MM-DD` date.
pub fn days_of(date: &str) -> Option<i64> {
    let mut it = date.get(..10)?.split('-');
    let (y, m, d): (i64, i64, i64) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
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

/// The sampled live decisions still waiting for the person.
pub fn samples(state: &Path) -> Result<Vec<Decided>, String> {
    Ok(ledger(state)?.into_iter().filter(|d| d.sampled && d.agreed.is_none()).collect())
}

/// The person's check of sampled decision `n`. Disagreements past the breaker's limit hold
/// the rule. Returns the hold's scope when one was set.
pub fn check(root: &Path, state: &Path, p: &Policy, n: u64, agree: bool, note: &str, by: &str) -> Result<Option<String>, String> {
    // One locked step, the hold written before the disagreement that trips it: no rule
    // decides live between them, and a crash between them leaves the rule held, not the
    // breaker tripped and the rule live (docs/formal/autonomy A1).
    let _l = lock(state)?;
    let mut l = ledger(state)?;
    let d = l.iter_mut().find(|d| d.n == n && d.sampled).ok_or_else(|| format!("no sampled decision {n}"))?;
    if d.agreed.is_some() {
        return Err(format!("decision {n} was checked already"));
    }
    (d.agreed, d.checked_by, d.note) = (Some(agree), Some(by.into()), Some(note.chars().take(1000).collect()));
    let (rule, subject) = (d.rule.clone(), d.subject.clone());
    let wrong = l.iter().filter(|d| d.rule == rule && d.sampled && d.agreed == Some(false)).count() as u32;
    let scope = (!agree && wrong >= p.breaker.disagreements()).then(|| format!("rule:{rule}"));
    if let Some(scope) = &scope {
        hold_locked(root, state, scope, &format!("breaker: the person disagreed with sampled decision {n}"), "breaker")?;
    }
    audit::append(
        root,
        &json!({ "tool": "cpt autonomy", "access": "autonomy", "event": "checked", "n": n, "rule": rule, "agreed": agree,
                 "subject": subject, "note": note, "by": by }),
    )?;
    write_json(&ledger_path(state), &l)?;
    Ok(scope)
}

/// After a handoff of a recipe's work: count failures in a row, and hold the recipe when
/// they reach the breaker's limit. Returns the hold's scope when one was set.
pub fn handoff_outcome(root: &Path, state: &Path, p: &Policy, compartment: &str, recipe: &str, delivered: bool) -> Result<Option<String>, String> {
    failures_in_a_row(root, state, p, &format!("{compartment}/{recipe}"), "recipe", delivered, "handoffs failed")
}

/// After what a live rule started (a recording) ended: count failures in a row, and hold
/// the rule when they reach the breaker's limit. Returns the hold's scope when one was set.
pub fn rule_outcome(root: &Path, state: &Path, p: &Policy, rule: &str, ok: bool) -> Result<Option<String>, String> {
    failures_in_a_row(root, state, p, rule, "rule", ok, "runs it started failed")
}

fn failures_in_a_row(root: &Path, state: &Path, p: &Policy, key: &str, kind: &str, ok: bool, what: &str) -> Result<Option<String>, String> {
    let path = dir(state).join("failures.json");
    // Recipes keep their old key (`<c>/<recipe>`); rules are `rule:<id>`.
    let key = if kind == "recipe" { key.to_owned() } else { format!("{kind}:{key}") };
    // One locked step, the hold written before the count that trips it (as in `check`).
    let _l = lock(state)?;
    let mut m: BTreeMap<String, u32> = match fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
        Err(_) => BTreeMap::new(),
    };
    let n = if ok { 0 } else { m.get(&key).copied().unwrap_or(0) + 1 };
    let mut set = None;
    if n > 0 && n >= p.breaker.failures() {
        let scope = if kind == "recipe" { format!("recipe:{key}") } else { key.clone() };
        if hold_locked(root, state, &scope, &format!("breaker: {n} {what} in a row"), "breaker")? {
            set = Some(scope);
        }
    }
    if n == 0 {
        m.remove(&key);
    } else {
        m.insert(key, n);
    }
    write_json(&path, &m)?;
    Ok(set)
}

/// What happened since `since` (a date or time; default the last 24 hours): for the person
/// watching from the loop.
pub fn digest(state: &Path, p: &Policy, since: &str) -> Result<Value, String> {
    let l = ledger(state)?;
    let recent: Vec<&Decided> = l.iter().filter(|d| d.at.as_str() >= since).collect();
    let mut by_rule: BTreeMap<String, Value> = BTreeMap::new();
    for e in &p.rules {
        let mine: Vec<&Decided> = l.iter().filter(|d| d.rule == e.id).collect();
        let count = |f: &dyn Fn(&&Decided) -> bool| mine.iter().filter(|d| f(d)).count();
        by_rule.insert(
            e.id.clone(),
            json!({
                "decision": e.rule.decision, "compartment": e.rule.compartment, "mode": e.rule.mode, "shadowed_by": e.shadowed_by,
                "live": count(&|d| d.mode == Mode::Live), "shadow": count(&|d| d.mode == Mode::Shadow),
                "shadow_agreed": count(&|d| d.mode == Mode::Shadow && d.agreed == Some(true)),
                "shadow_disagreed": count(&|d| d.mode == Mode::Shadow && d.agreed == Some(false)),
                "sampled_agreed": count(&|d| d.sampled && d.agreed == Some(true)),
                "sampled_disagreed": count(&|d| d.sampled && d.agreed == Some(false)),
                "agreed_in_a_row": agreed_in_a_row(&l, &e.id),
            }),
        );
    }
    Ok(json!({
        "since": since, "owner": p.owner, "decided": recent, "rules": by_rule, "holds": holds(state)?,
        "samples_waiting": samples(state)?.len(), "dropped": p.dropped,
    }))
}

#[cfg(test)]
mod tests {
    /// The rules the person wrote (not cpt's built-in ones).
    fn written(p: &super::Policy) -> usize {
        p.rules.iter().filter(|e| e.written_in != super::BUILTIN).count()
    }
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) {
        fs::create_dir_all(dir.join(Path::new(name).parent().unwrap())).unwrap();
        fs::write(dir.join(name), text).unwrap();
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cpt-autonomy-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn only_writing_and_ratifying_the_rules_stays_undelegated() {
        assert_eq!(NEVER, &["policy", "ratify", "admin", "ext"]);
        for d in ["unhold", "secret-set", "filter", "move", "decisions", "console"] {
            assert!(DELEGABLE.contains(&d) && !NEVER.contains(&d), "{d}");
        }
        // Every delegable decision is an action of the Cedar schema, so a pack forbids it.
        let schema = crate::cedar::Kind::Pack.schema_text();
        for d in DELEGABLE {
            assert!(schema.contains(&format!("\"{d}\"")), "{d} is not in the Cedar schema");
        }
        let d = tmp("never");
        for x in NEVER {
            write(&d, POLICY_FILE, &format!("owner = \"P\"\n[[rule]]\ndecision = \"{x}\"\n"));
            assert!(load(&d).unwrap_err().contains("never delegated"), "{x}");
        }
    }

    #[test]
    fn an_operation_newly_delegable_is_taken_only_by_a_rule_that_names_it() {
        let (state, noon, d) = (tmp("optin-state"), 1_765_368_000, tmp("optin"));
        let ask = |decision, what| Ask { decision, compartment: "company-b", subject: "company-b", what, actor: Some("program"), ..Default::default() };
        let took = |p: &Policy, a: &Ask| matches!(consider(&state, p, a, noon).unwrap(), Considered::Rule(_));
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"label\"\n[[rule]]\ndecision = \"restore\"\n[[rule]]\ndecision = \"send\"\n");
        let p = load(&d).unwrap();
        assert!(took(&p, &ask("label", "narrow")) && took(&p, &ask("restore", "restore")) && took(&p, &ask("send", "send")));
        for (decision, what) in OPT_IN {
            assert!(!took(&p, &ask(decision, what)), "a rule written before takes no {decision} {what}");
        }
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"label\"\nwhat = [\"widen\"]\n[[rule]]\ndecision = \"restore\"\nwhat = [\"*\"]\n");
        let p = load(&d).unwrap();
        assert!(took(&p, &ask("label", "widen")) && !took(&p, &ask("label", "narrow")));
        assert!(took(&p, &ask("restore", "restore")) && !took(&p, &ask("restore", "replace")), "a pattern never names an opt-in operation");
        // A Cedar rule takes none of them either.
        write(&d, POLICY_FILE, "owner = \"P\"\n");
        write(&d, CEDAR_FILE, "permit(principal, action in [Cpt::Action::\"label\", Cpt::Action::\"filter\"], resource);\n");
        let p = load(&d).unwrap();
        assert!(took(&p, &ask("label", "narrow")) && !took(&p, &ask("label", "widen")));
        let mut f = ask("filter", "pass");
        f.flags = vec!["pii".into()];
        assert!(!took(&p, &f));
        // A pack forbids one operation, and leaves the rest of the decision delegated.
        write(&d, CEDAR_FILE, "");
        write(&d, "controls/least.toml", "forbid = [\"label:widen\"]\n");
        write(&d, POLICY_FILE, "owner = \"P\"\npacks = [\"least\"]\n[[rule]]\ndecision = \"label\"\nwhat = [\"narrow\", \"widen\"]\n");
        let p = load(&d).unwrap();
        assert!(took(&p, &ask("label", "narrow")) && !took(&p, &ask("label", "widen")));
        // `what` is for the decisions that have operations to name.
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nwhat = [\"x\"]\n");
        assert!(load(&d).unwrap_err().contains("what is for"));
    }

    /// `what` and an act rule's `tools` take the one wildcard of permissions
    /// (`cpt_core::pattern`). A `*<end>` in `what` named only itself before, so it is refused
    /// rather than widened, and so is a `*` that matched by a literal `*`.
    #[test]
    fn a_rules_patterns_are_the_one_wildcard_and_one_that_changed_is_refused() {
        let (state, noon, d) = (tmp("pattern-state"), 1_765_368_000, tmp("pattern"));
        for (rule, why) in [
            ("decision = \"move\"\nwhat = [\"*-done\"]\n", "what has \"*-done\""),
            ("decision = \"move\"\nwhat = [\"**\"]\n", "what has \"**\""),
            ("decision = \"unhold\"\nwhat = [\"matter:a*/1\"]\n", "what has \"matter:a*/1\""),
            ("decision = \"move\"\nwhat = [\"\"]\n", "what has \"\""),
            ("decision = \"act\"\ntools = [\"*merge*\"]\n", "tools has \"*merge*\""),
        ] {
            write(&d, POLICY_FILE, &format!("owner = \"P\"\n[[rule]]\n{rule}"));
            let e = load(&d).unwrap_err();
            assert!(e.contains(why) && e.contains("write the"), "{rule}: {e}");
        }
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"unhold\"\nwhat = [\"matter:company-b/*\"]\n[[rule]]\ndecision = \"act\"\ntools = [\"create_*\", \"*_comment\"]\n");
        let p = load(&d).unwrap();
        let took = |a: &Ask| matches!(consider(&state, &p, a, noon).unwrap(), Considered::Rule(_));
        let unhold = |what| Ask { decision: "unhold", compartment: "company-b", subject: "company-b", what, actor: Some("program"), ..Default::default() };
        assert!(took(&unhold("matter:company-b/1")) && !took(&unhold("matter:company-c/1")));
        let act = |tool| Ask {
            decision: "act",
            compartment: "company-b",
            subject: "company-b",
            what: "act",
            tool: Some(tool),
            actor: Some("program"),
            ..Default::default()
        };
        assert!(took(&act("create_issue")) && took(&act("pr_comment")) && !took(&act("merge")) && !took(&act("Create_issue")));
    }

    #[test]
    fn a_filter_rule_names_the_kinds_and_never_a_secret() {
        let (state, noon, d) = (tmp("filter-state"), 1_765_368_000, tmp("filter"));
        for (rule, why) in [
            ("", "names the kinds"),
            ("what = [\"pii\", \"secret\"]\n", "never let through"),
            ("what = [\"company-secret\"]\n", "never let through"),
            ("what = [\"Bad Kind\"]\n", "no kind"),
        ] {
            write(&d, POLICY_FILE, &format!("owner = \"P\"\n[[rule]]\ndecision = \"filter\"\n{rule}"));
            assert!(load(&d).unwrap_err().contains(why), "{rule}");
        }
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"filter\"\nwhat = [\"pii\", \"card\"]\n");
        let p = load(&d).unwrap();
        let ask = |flags: &[&str]| Ask {
            decision: "filter",
            compartment: "company-b",
            subject: "company-b:x",
            what: "pass",
            flags: flags.iter().map(|x| x.to_string()).collect(),
            actor: Some("program"),
            ..Default::default()
        };
        let took = |a: &Ask| matches!(consider(&state, &p, a, noon).unwrap(), Considered::Rule(_));
        assert!(took(&ask(&["card"])) && took(&ask(&["card", "pii"])));
        assert!(!took(&ask(&["card", "injection"])), "every kind found must be named");
        assert!(!took(&ask(&[])), "nothing found: nothing to let through");
    }

    #[test]
    fn an_unhold_rule_never_frees_itself_another_unhold_rule_or_every_hold() {
        let (state, noon, d) = (tmp("unhold-state"), 1_765_368_000, tmp("unhold"));
        write(
            &d,
            POLICY_FILE,
            "owner = \"P\"\n[[rule]]\ndecision = \"unhold\"\n[[rule]]\ndecision = \"unhold\"\ncompartment = \"company-b\"\n[[rule]]\ndecision = \"new\"\n",
        );
        let p = load(&d).unwrap();
        let ids: Vec<String> = p.rules.iter().map(|e| e.id.clone()).collect();
        let ask = |scope: &'static str| Ask {
            decision: "unhold",
            compartment: scope_compartment(scope),
            subject: scope,
            what: scope,
            actor: Some("program"),
            ..Default::default()
        };
        let person = |scope: String| {
            let s: &'static str = Box::leak(scope.into_boxed_str());
            matches!(consider(&state, &p, &ask(s), noon).unwrap(), Considered::Person(_))
        };
        assert!(!person("compartment:company-b".into()) && !person(format!("rule:{}", ids[2])), "another rule's hold, a compartment's");
        for scope in [format!("rule:{}", ids[0]), format!("rule:{}", ids[1]), "decision:unhold".into(), "all".into()] {
            assert!(person(scope.clone()), "{scope}");
        }
        // The hold being lifted does not hold its own lifting; another hold over it does.
        let root = tmp("unhold-root");
        hold(&root, &state, "compartment:company-b", "x", "person:t").unwrap();
        assert!(!person("compartment:company-b".into()));
        assert!(person("recipe:company-b/digest".into()), "its compartment is held");
        assert_eq!(scope_compartment("matter:company-b/m1"), "company-b");
        assert_eq!(scope_compartment("ext:mail/company-b/x"), "company-b");
        assert_eq!(scope_compartment("decision:new"), "*");
    }

    #[test]
    fn hours_wrap_and_check() {
        assert!(in_window("09:00-18:00", 9 * 60));
        assert!(!in_window("09:00-18:00", 18 * 60));
        assert!(in_window("22:00-06:00", 23 * 60));
        assert!(in_window("22:00-06:00", 60));
        assert!(!in_window("22:00-06:00", 12 * 60));
        assert!(parse_hours("9-18").is_err());
        assert_eq!(parse_tz("+09:00").unwrap().offset_at(0), 540 * 60);
        assert_eq!(parse_tz("-05:30").unwrap().offset_at(0), -330 * 60);
        assert!(parse_tz("09:00").is_err());
        // A name: its offset at each moment, summer time followed.
        assert_eq!(parse_tz("Asia/Tokyo").unwrap().offset_at(1_796_000_000), 9 * 3600);
        let ny = parse_tz("America/New_York").unwrap();
        assert_eq!(ny.offset_at(1_767_225_600), -5 * 3600, "2026-01-01: standard time");
        assert_eq!(ny.offset_at(1_782_864_000), -4 * 3600, "2026-07-01: summer time");
        for bad in ["++1:30", "+01:+30", "+-1:30", "-01:-30", "+-9223372036854775808:00", "Mars/Base", "", "Asia/Tokyo\"x", "../../etc/passwd"] {
            assert!(parse_tz(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn recording_a_knowledge_use_passes_by_cpts_built_in_rule_until_the_person_says_otherwise() {
        let (state, noon) = (tmp("builtin-state"), 1_765_368_000);
        let ask = |what| Ask { decision: "knowledge", compartment: "company-b", subject: "company-b:w1:0", what, actor: Some("program"), ..Default::default() };
        // No policy: recording a use passes, live, by cpt's rule; adopting a recipe does not.
        let d = tmp("builtin-none");
        let p = load(&d).unwrap();
        assert!(matches!(consider(&state, &p, &ask("used"), noon).unwrap(), Considered::Rule(Ready { mode: Mode::Live, .. })));
        assert!(matches!(consider(&state, &p, &ask("adopt"), noon).unwrap(), Considered::Person(_)));
        assert_eq!(decided_by("default-knowledge-used", Some("P")), "policy:default-knowledge-used (cpt (built-in))");
        assert_eq!(decided_by("r-1", Some("P")), "policy:r-1 (owner P)");
        // A rule of the person's for knowledge replaces it, even one in the shadow.
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"knowledge\"\n");
        let p = load(&d).unwrap();
        assert!(p.rules.iter().all(|e| e.written_in != BUILTIN));
        assert!(matches!(consider(&state, &p, &ask("used"), noon).unwrap(), Considered::Rule(Ready { mode: Mode::Shadow, .. })));
        // One for another compartment too: the person's rules govern knowledge from then on.
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"knowledge\"\ncompartment = \"company-a\"\nmode = \"live\"\n");
        let p = load(&d).unwrap();
        assert!(matches!(consider(&state, &p, &ask("used"), noon).unwrap(), Considered::Person(_)));
        // A pack that forbids delegating knowledge stops it, and says so.
        write(&d, POLICY_FILE, "owner = \"P\"\npacks = [\"strict\"]\n");
        write(&d, "controls/strict.toml", "title = \"t\"\nforbid = [\"knowledge\"]\n");
        let p = load(&d).unwrap();
        assert!(p.rules.is_empty() && p.dropped.iter().any(|x| x["id"] == "default-knowledge-used"), "{:?}", p.dropped);
        assert!(matches!(consider(&state, &p, &ask("used"), noon).unwrap(), Considered::Person(_)));
    }

    #[test]
    fn no_file_delegates_nothing_and_rules_need_an_owner() {
        let d = tmp("owner");
        assert_eq!(written(&load(&d).unwrap()), 0);
        assert_eq!(load(&d).unwrap().rules.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["default-knowledge-used"], "only cpt's built-in rule");
        write(&d, POLICY_FILE, "[[rule]]\ndecision = \"accept\"\n");
        assert!(load(&d).unwrap_err().contains("owner"));
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"policy\"\n");
        assert!(load(&d).unwrap_err().contains("never delegated"));
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"release\"\n");
        assert!(load(&d).unwrap_err().contains("keys"), "a release nobody reads is no release");
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"prune\"\n");
        assert!(load(&d).unwrap_err().contains("keep_days"));
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nkeys = [\"x\"]\n");
        assert!(load(&d).unwrap_err().contains("keys is for"));
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"share\"\n[[rule]]\ndecision = \"accept\"\n");
        let p = load(&d).unwrap();
        assert_eq!(written(&p), 2);
        assert_eq!(p.rules[0].rule.mode, Mode::Shadow, "a new rule starts in the shadow");
    }

    #[test]
    fn packs_only_tighten() {
        let d = tmp("packs");
        write(&d, "controls/strict.toml", "title = \"t\"\nforbid = [\"dispatch\"]\nsample_min = 0.2\ndaily_max = 5\nhours = \"09:00-17:00\"\nshadow_agreed_min = 3\n[breaker]\nfailures = 2\n");
        write(
            &d,
            POLICY_FILE,
            "owner = \"P\"\npacks = [\"strict\"]\n[breaker]\nfailures = 5\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\nsample = 0.05\ndaily = 50\n[[rule]]\ndecision = \"dispatch\"\n",
        );
        let p = load(&d).unwrap();
        assert_eq!(written(&p), 1);
        let r = &p.rules[0];
        assert_eq!(r.rule.sample, 0.2);
        assert_eq!(r.rule.daily, Some(5));
        assert_eq!(r.windows, vec!["09:00-17:00".to_string()]);
        assert_eq!(r.shadow_agreed_min, Some(3));
        assert_eq!(p.breaker.failures(), 2);
        assert!(p.dropped[0]["why"].as_str().unwrap().contains("forbids"));
        write(&d, "controls/strict.toml", "live = false\n");
        assert!(load(&d).unwrap().rules[0].shadowed_by.is_some());
    }

    #[test]
    fn a_rule_made_compartment_carries_an_until_within_until_max() {
        let d = tmp("until-max");
        write(&d, "controls/ends.toml", "until_max_days = 90\ngrace_max_days = 7\n");
        write(&d, POLICY_FILE, "owner = \"P\"\npacks = [\"ends\"]\n[[rule]]\ndecision = \"new\"\nuntil_max_days = 180\n");
        let p = load(&d).unwrap();
        let new = &p.rules.iter().find(|e| e.rule.decision == "new").unwrap().rule;
        assert_eq!(new.until_max_days, Some(90), "the pack tightens the rule");
        assert_eq!(new.grace_max_days, Some(7), "and adds its own limit");
        let ask =
            |until: Option<u32>, grace: Option<u32>| Ask { decision: "new", compartment: "c", until_days: until, grace_days: grace, ..Default::default() };
        assert!(matches(new, &ask(Some(30), None)));
        assert!(matches(new, &ask(Some(90), Some(7))));
        assert!(!matches(new, &ask(None, None)), "a compartment that never ends is the person's to make");
        assert!(!matches(new, &ask(Some(91), None)));
        assert!(!matches(new, &ask(Some(30), Some(8))));
        // The limits are for new only.
        write(&d, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"close\"\nuntil_max_days = 3\n");
        assert!(load(&d).unwrap_err().contains("until_max_days is for new"));
    }

    #[test]
    fn packs_count_keys_and_rules_check_the_facts() {
        let d = tmp("keys");
        write(&d, "controls/k.toml", "keys_min = { share = 2 }\nkeep_days_min = 400\n");
        write(
            &d,
            POLICY_FILE,
            "owner = \"P\"\npacks = [\"k\"]\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\"]\n[[rule]]\ndecision = \"prune\"\nkeep_days = 30\n[[rule]]\ndecision = \"close\"\n",
        );
        let p = load(&d).unwrap();
        assert!(p.dropped[0]["why"].as_str().unwrap().contains("2 key"));
        let prune = p.rules.iter().find(|e| e.rule.decision == "prune").unwrap();
        assert_eq!(prune.rule.keep_days, Some(400));
        let young = Ask { decision: "prune", compartment: "*", age_days: Some(100), ..Default::default() };
        assert!(!matches(&prune.rule, &young));
        let close = &p.rules.iter().find(|e| e.rule.decision == "close").unwrap().rule;
        assert!(matches(close, &Ask { decision: "close", compartment: "c", ..Default::default() }));
        assert!(!matches(close, &Ask { decision: "close", compartment: "c", delete_data: true, ..Default::default() }));
        assert_eq!(days_of("1970-01-02"), Some(1));
        assert_eq!(days_of("2026-12-06").unwrap() - days_of("2025-12-06").unwrap(), 365);
        assert_eq!(word_of("**OK.** fine"), "ok");
    }

    #[test]
    fn a_cedar_pack_forbids_or_keeps_in_the_shadow() {
        let d = tmp("cedar");
        let (cfg, state) = (d.join("cfg"), d.join("state"));
        write(
            &cfg,
            "controls/g.cedar",
            "@id(\"b-only-by-day\") @then(\"shadow\")\nforbid (principal, action, resource == Cpt::Compartment::\"company-b\") when { context.minute < 540 };\n\
             @id(\"no-concerns\")\nforbid (principal, action == Cpt::Action::\"accept\", resource) when { context has advice && context.advice != \"ok\" };\n",
        );
        write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"g\"]\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\nadvice = \"any\"\n");
        let p = load(&cfg).unwrap();
        assert_eq!(p.cedar_policies["g"], vec!["b-only-by-day", "no-concerns"]);
        let noon = 1_765_022_400; // 12:00 UTC
        assert!(matches!(consider(&state, &p, &ask("company-b:w1"), noon).unwrap(), Considered::Rule(Ready { mode: Mode::Live, .. })));
        let early = noon - 6 * 3600;
        let r = consider(&state, &p, &ask("company-b:w1"), early).unwrap();
        assert!(matches!(&r, Considered::Rule(Ready { mode: Mode::Shadow, why, .. }) if why.contains("b-only-by-day")), "{r:?}");
        let mut c = ask("company-b:w2");
        c.advice = Some("concerns");
        let r = consider(&state, &p, &c, noon).unwrap();
        assert!(matches!(&r, Considered::Person(why) if why.contains("no-concerns")), "{r:?}");
        write(&cfg, "controls/g.cedar", "permit (principal, action, resource);\n");
        assert!(load(&cfg).unwrap_err().contains("only forbid"));
    }

    #[test]
    fn rules_written_in_cedar_decide_like_toml_ones() {
        let d = tmp("cedar-rules");
        let (cfg, state) = (d.join("cfg"), d.join("state"));
        write(&cfg, POLICY_FILE, "owner = \"P\"\n");
        write(
            &cfg,
            CEDAR_FILE,
            r#"@id("b-accept") @mode("live") @sample("0.1")
               permit (principal, action == Cpt::Action::"accept", resource == Cpt::Compartment::"company-b")
               when { context has advice && context.advice == "ok" && context.minute >= 540 };
               @id("share-to-c") @mode("live") @keys("checker,second")
               permit (principal, action == Cpt::Action::"share", resource) when { context has to && context.to == "company-c" };
               @id("no-friday") forbid (principal, action, resource) when { context.weekday == 5 };"#,
        );
        let p = load(&cfg).unwrap();
        assert_eq!(written(&p), 2);
        assert!(p.rules[0].written_in.contains("b-accept"));
        assert_eq!(p.cedar_policies[CEDAR_FILE], vec!["no-friday"]);
        let sat_noon = 1_765_022_400; // Saturday 2025-12-06 12:00 UTC
        let r = consider(&state, &p, &ask("company-b:w1"), sat_noon).unwrap();
        assert!(matches!(&r, Considered::Rule(Ready { mode: Mode::Live, .. })), "{r:?}");
        assert!(matches!(consider(&state, &p, &ask("company-b:w1"), sat_noon - 4 * 3600).unwrap(), Considered::Person(_)), "before 09:00");
        let fri = consider(&state, &p, &ask("company-b:w1"), sat_noon - 86_400).unwrap();
        assert!(matches!(&fri, Considered::Person(why) if why.contains("no-friday")), "{fri:?}");
        let share = |to| Ask { decision: "share", compartment: "company-b", subject: "s", what: "share", to: Some(to), ..Default::default() };
        let r = consider(&state, &p, &share("company-c"), sat_noon).unwrap();
        assert!(matches!(&r, Considered::Rule(Ready { keys, .. }) if keys.len() == 2), "{r:?}");
        assert!(matches!(consider(&state, &p, &share("company-a"), sat_noon).unwrap(), Considered::Person(_)));
        // Typos and missing keys are errors, not silent misses.
        write(&cfg, CEDAR_FILE, "@modee(\"live\") permit (principal, action == Cpt::Action::\"new\", resource);");
        assert!(load(&cfg).unwrap_err().contains("no annotation @modee"));
        write(&cfg, CEDAR_FILE, "permit (principal, action == Cpt::Action::\"release\", resource);");
        assert!(load(&cfg).unwrap_err().contains("@keys"));
    }

    #[test]
    fn every_toml_rule_reads_as_valid_cedar() {
        let d = tmp("as-cedar");
        write(
            &d,
            POLICY_FILE,
            "owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nrecipe = \"r\"\nhours = \"22:00-06:00\"\ndaily = 3\n\
             [[rule]]\ndecision = \"share\"\nto = [\"company-c\"]\nkeys = [\"k\"]\n[[rule]]\ndecision = \"release\"\nfrom = [\"company-a\"]\nkeys = [\"k\"]\n\
             [[rule]]\ndecision = \"prune\"\nkeep_days = 30\n[[rule]]\ndecision = \"close\"\ncompartment = \"company-x\"\n[[rule]]\ndecision = \"tools\"\ntools = [\"ffmpeg\"]\n\
             [[rule]]\ndecision = \"record\"\ncompartment = \"company-b\"\nsource = \"company-b/cal\"\ndaily = 1\n",
        );
        let p = load(&d).unwrap();
        for e in &p.rules {
            let text = as_cedar(e);
            crate::cedar::Bound::new(&text, &e.id).unwrap_or_else(|err| panic!("{text}\n{err}"));
        }
    }

    const RECORD: &str =
        "owner = \"P\"\n[[rule]]\ndecision = \"record\"\ncompartment = \"company-b\"\nsource = \"company-b/cal\"\ndaily = 1\nlead_minutes = 5\n";

    #[test]
    fn a_record_rule_names_one_compartment_its_calendar_a_daily_cap_and_bounded_windows() {
        let d = tmp("record-load");
        write(&d, POLICY_FILE, RECORD);
        let p = load(&d).unwrap();
        assert_eq!((written(&p), p.rules[0].rule.mode), (1, Mode::Shadow), "a new record rule starts in the shadow");
        assert_eq!(p.rules[0].rule.record_window(), (300, 300, 0));
        for (bad, why) in [
            (RECORD.replace("compartment = \"company-b\"", "compartment = \"*\""), "one compartment"),
            (RECORD.replace("source = \"company-b/cal\"\n", ""), "calendar"),
            (RECORD.replace("company-b/cal", "company-c/cal"), "calendar"),
            (RECORD.replace("daily = 1\n", ""), "daily"),
            (RECORD.replace("daily = 1", "daily = 21"), "daily"),
            (RECORD.replace("lead_minutes = 5", "lead_minutes = 11"), "lead_minutes is at most 10"),
            (format!("{RECORD}grace_minutes = 16\n"), "grace_minutes is at most 15"),
            (format!("{RECORD}overrun_minutes = 31\n"), "overrun_minutes is at most 30"),
            (RECORD.replace("lead_minutes", "lead_minute"), "unknown field"),
            ("owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nlead_minutes = 5\n".to_owned(), "lead_minutes is for record"),
            ("owner = \"P\"\n[[rule]]\ndecision = \"accept\"\nrule_accepted = true\n".to_owned(), "rule_accepted is for record"),
        ] {
            write(&d, POLICY_FILE, &bad);
            let e = load(&d).unwrap_err();
            assert!(e.contains(why), "{why}: {e}");
        }
        // A Cedar rule may not take it (cpt checks the window and the cap); a Cedar forbid may.
        write(&d, POLICY_FILE, "owner = \"P\"\n");
        write(&d, CEDAR_FILE, "permit (principal, action == Cpt::Action::\"record\", resource);");
        assert!(load(&d).unwrap_err().contains("record rule is written in"));
        write(&d, CEDAR_FILE, "forbid (principal, action == Cpt::Action::\"record\", resource == Cpt::Compartment::\"company-b\");");
        assert!(load(&d).is_ok());
    }

    #[test]
    fn a_record_rule_starts_a_scheduled_event_only_in_its_window_and_daily_cap() {
        let d = tmp("record-window");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(&cfg, POLICY_FILE, &format!("{RECORD}mode = \"live\"\n"));
        let p = load(&cfg).unwrap();
        let start = 1_765_000_000;
        let rec = |subject: &'static str, compartment: &'static str, scheduled: Option<(i64, i64)>| Ask {
            decision: "record",
            compartment,
            source: Some(if compartment == "company-b" { "company-b/cal" } else { "company-c/cal" }),
            subject,
            what: "record",
            scheduled,
            ..Default::default()
        };
        let m = rec("company-b:event:m1@1", "company-b", Some((start, start + 3600)));
        let person = |now| matches!(consider(&state, &p, &m, now).unwrap(), Considered::Person(_));
        assert!(person(start - 301), "before the lead");
        assert!(!person(start - 299) && !person(start + 299));
        assert!(person(start + 301), "past the grace");
        assert!(matches!(consider(&state, &p, &rec("company-b:event:x@1", "company-b", None), start).unwrap(), Considered::Person(_)), "not scheduled");
        assert!(
            matches!(consider(&state, &p, &rec("company-c:event:m1@1", "company-c", Some((start, start + 3600))), start).unwrap(), Considered::Person(_)),
            "another compartment"
        );
        let over = consider(&state, &p, &rec("company-b:event:m2@1", "company-b", Some((start - 120, start - 60))), start).unwrap();
        assert!(matches!(&over, Considered::Person(why) if why.contains("over")), "{over:?}");
        assert!(matches!(decide(&root, &state, &p, &m, start).unwrap(), Outcome::Live { .. }));
        let second = decide(&root, &state, &p, &rec("company-b:event:m3@1", "company-b", Some((start, start + 600))), start).unwrap();
        assert!(matches!(&second, Outcome::Person { why } if why.contains("daily")), "{second:?}");
        // What it started goes on while the rule is live and nothing holds it.
        assert_eq!(live_on(&state, "record", "company-b:event:m1@1").unwrap().unwrap().rule, p.rules[0].id);
        assert_eq!(goes_on(&state, &p, &m, &p.rules[0].id).unwrap(), None);
        hold(&root, &state, "decision:record", "not today", "person").unwrap();
        assert!(goes_on(&state, &p, &m, &p.rules[0].id).unwrap().unwrap().contains("held"));
        // Failures in a row hold the rule.
        unhold(&root, &state, "decision:record", "person").unwrap();
        assert_eq!(rule_outcome(&root, &state, &p, &p.rules[0].id, false).unwrap(), None);
        assert_eq!(rule_outcome(&root, &state, &p, &p.rules[0].id, false).unwrap(), None);
        let scope = rule_outcome(&root, &state, &p, &p.rules[0].id, false).unwrap().unwrap();
        assert_eq!(scope, format!("rule:{}", p.rules[0].id));
    }

    #[test]
    fn an_adhoc_record_rule_starts_only_adhoc_recordings_no_longer_than_it_says() {
        let d = tmp("record-adhoc");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        let adhoc = "owner = \"P\"\n[[rule]]\ndecision = \"record\"\ncompartment = \"company-b\"\nadhoc_minutes = 60\ndaily = 1\nmode = \"live\"\n";
        write(&cfg, POLICY_FILE, adhoc);
        let p = load(&cfg).unwrap();
        let now = 1_765_000_000;
        let ask = |subject: &'static str, minutes: Option<u32>, scheduled: Option<(i64, i64)>| Ask {
            decision: "record",
            compartment: "company-b",
            source: scheduled.map(|_| "company-b/cal"),
            subject,
            what: "record",
            scheduled,
            adhoc_minutes: minutes,
            ..Default::default()
        };
        let person = |a: &Ask| matches!(consider(&state, &p, a, now).unwrap(), Considered::Person(_));
        assert!(!person(&ask("company-b:capture:a@adhoc", Some(60), None)));
        assert!(person(&ask("company-b:capture:a@adhoc", Some(61), None)), "longer than the rule says");
        assert!(person(&ask("company-b:event:m1@1", None, Some((now, now + 600)))), "an ad hoc rule starts nothing the calendar scheduled");
        assert!(matches!(decide(&root, &state, &p, &ask("company-b:capture:a@adhoc", Some(30), None), now).unwrap(), Outcome::Live { .. }));
        let second = decide(&root, &state, &p, &ask("company-b:capture:b@adhoc", Some(30), None), now).unwrap();
        assert!(matches!(&second, Outcome::Person { why } if why.contains("daily")), "{second:?}");
        // A calendar rule starts no ad hoc recording.
        write(&cfg, POLICY_FILE, &format!("{RECORD}mode = \"live\"\n"));
        let p = load(&cfg).unwrap();
        assert!(matches!(consider(&state, &p, &ask("company-b:capture:c@adhoc", Some(5), None), now).unwrap(), Considered::Person(_)));
        // What an ad hoc rule may not say.
        for bad in ["source = \"company-b/cal\"\n", "lead_minutes = 2\n", "rule_accepted = true\n", "adhoc_minutes = 721\n"] {
            write(
                &cfg,
                POLICY_FILE,
                &adhoc
                    .replace("adhoc_minutes = 60\n", &format!("adhoc_minutes = 60\n{bad}"))
                    .replace("adhoc_minutes = 60\nadhoc_minutes = 721", "adhoc_minutes = 721"),
            );
            assert!(load(&cfg).is_err(), "{bad}");
        }
        write(&cfg, POLICY_FILE, "owner = \"P\"\n[[rule]]\ndecision = \"capture\"\nadhoc_minutes = 5\n");
        assert!(load(&cfg).unwrap_err().contains("adhoc_minutes is for record"));
    }

    #[test]
    fn a_second_start_of_one_event_takes_the_decision_that_stands() {
        let d = tmp("record-once");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(&cfg, POLICY_FILE, &format!("{RECORD}mode = \"live\"\n"));
        let p = load(&cfg).unwrap();
        let start = 1_765_000_000;
        let m = Ask {
            decision: "record",
            compartment: "company-b",
            source: Some("company-b/cal"),
            subject: "company-b:event:m1@1",
            what: "record",
            scheduled: Some((start, start + 3600)),
            ..Default::default()
        };
        // Two processes considered it before either recorded: both record, one decision stands.
        let Considered::Rule(r) = consider(&state, &p, &m, start).unwrap() else { panic!("a rule decides it") };
        assert!(matches!(record(&root, &state, &p, &m, &r, start).unwrap(), Outcome::Live { .. }));
        assert!(matches!(record(&root, &state, &p, &m, &r, start + 1).unwrap(), Outcome::Live { .. }));
        assert_eq!(ledger(&state).unwrap().iter().filter(|d| d.decision == "record").count(), 1);
    }

    #[test]
    fn a_second_start_of_one_event_at_once_is_not_a_fresh_start() {
        let d = tmp("record-again");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(&cfg, POLICY_FILE, &format!("{RECORD}mode = \"live\"\n"));
        let p = load(&cfg).unwrap();
        let start = 1_765_000_000;
        let m = Ask {
            decision: "record",
            compartment: "company-b",
            source: Some("company-b/cal"),
            subject: "company-b:event:m1@1",
            what: "record",
            scheduled: Some((start, start + 3600)),
            ..Default::default()
        };
        let Considered::Rule(r) = consider(&state, &p, &m, start).unwrap() else { panic!("a rule decides it") };
        // The first decides (a fresh start); the second, at once, takes that decision.
        assert!(matches!(record(&root, &state, &p, &m, &r, start).unwrap(), Outcome::Live { again: false, .. }));
        assert!(matches!(record(&root, &state, &p, &m, &r, start).unwrap(), Outcome::Live { again: true, .. }));
        let decided = crate::audit::read(&root, None, None).unwrap().iter().filter(|l| l["event"] == "decided").count();
        assert_eq!(decided, 1);
    }

    #[test]
    fn a_capture_started_yesterday_goes_on_counted_against_all_of_todays_starts() {
        let d = tmp("record-midnight");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(
            &cfg,
            "controls/one-a-day.cedar",
            "@id(\"one-a-day\")\nforbid (principal, action == Cpt::Action::\"record\", resource) when { context.decided_today >= 1 };\n",
        );
        write(&cfg, POLICY_FILE, &format!("packs = [\"one-a-day\"]\n{}mode = \"live\"\n", RECORD.replace("daily = 1", "daily = 5")));
        let p = load(&cfg).unwrap();
        let rule = p.rules[0].id.clone();
        let local = p.local(crate::clock::now_unix());
        let started = |n: u64, day: String, subject: &str| Decided {
            n,
            at: String::new(),
            day,
            rule: rule.clone(),
            decision: "record".into(),
            compartment: "company-b".into(),
            subject: subject.into(),
            what: "record".into(),
            mode: Mode::Live,
            sampled: false,
            agreed: None,
            checked_by: None,
            note: None,
        };
        // Last night's event runs past midnight; this morning's started today.
        write_json(
            &ledger_path(&state),
            &vec![
                started(1, crate::clock::date(local - 86_400), "company-b:event:night@1"),
                started(2, crate::clock::date(local), "company-b:event:morning@2"),
            ],
        )
        .unwrap();
        let ask = |subject| Ask {
            decision: "record",
            compartment: "company-b",
            source: Some("company-b/cal"),
            subject,
            what: "record",
            scheduled: Some((0, 1)),
            actor: Some("program"),
            ..Default::default()
        };
        // This morning's: decided as the first today, it goes on.
        assert_eq!(goes_on(&state, &p, &ask("company-b:event:morning@2"), &rule).unwrap(), None);
        // Last night's: today already has one start, so the forbid stops it.
        let why = goes_on(&state, &p, &ask("company-b:event:night@1"), &rule).unwrap().expect("the forbid counts this morning's");
        assert!(why.contains("one-a-day"), "{why}");
    }

    #[test]
    fn a_cedar_forbid_added_after_the_start_stops_what_the_rule_started() {
        let d = tmp("record-forbid");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(&cfg, POLICY_FILE, &format!("{RECORD}mode = \"live\"\n"));
        let p = load(&cfg).unwrap();
        let start = 1_765_000_000;
        let m = Ask {
            decision: "record",
            compartment: "company-b",
            source: Some("company-b/cal"),
            subject: "company-b:event:m1@1",
            what: "record",
            scheduled: Some((start, start + 3600)),
            actor: Some("program"),
            ..Default::default()
        };
        assert!(matches!(decide(&root, &state, &p, &m, start).unwrap(), Outcome::Live { .. }));
        assert_eq!(goes_on(&state, &p, &m, &p.rules[0].id).unwrap(), None);
        write(
            &cfg,
            "controls/no-rec.cedar",
            "@id(\"no-recording-b\")\nforbid (principal, action == Cpt::Action::\"record\", resource == Cpt::Compartment::\"company-b\");\n",
        );
        write(&cfg, POLICY_FILE, &format!("packs = [\"no-rec\"]\n{RECORD}mode = \"live\"\n"));
        let p = load(&cfg).unwrap();
        let why = goes_on(&state, &p, &m, &p.rules[0].id).unwrap().expect("the forbid stops it");
        assert!(why.contains("no-recording-b"), "{why}");
    }

    fn ask<'a>(subject: &'a str) -> Ask<'a> {
        Ask { decision: "accept", compartment: "company-b", recipe: Some("r"), source: None, subject, what: "accept", advice: Some("ok"), ..Default::default() }
    }

    #[test]
    fn decide_respects_holds_caps_shadow_and_concerns() {
        let d = tmp("decide");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(
            &cfg,
            POLICY_FILE,
            "owner = \"P\"\n[[rule]]\ndecision = \"accept\"\ncompartment = \"company-b\"\nmode = \"live\"\ndaily = 2\nhours = \"00:00-24:00\"\n",
        );
        let p = load(&cfg).unwrap();
        let now = 1_765_000_000;
        assert!(matches!(decide(&root, &state, &p, &ask("company-b:w1"), now).unwrap(), Outcome::Live { .. }));
        let mut concerned = ask("company-b:w2");
        concerned.advice = Some("concerns");
        assert!(matches!(decide(&root, &state, &p, &concerned, now).unwrap(), Outcome::Person { .. }), "concerns are not accepted by default");
        assert!(matches!(decide(&root, &state, &p, &ask("company-b:w3"), now).unwrap(), Outcome::Live { .. }));
        let capped = decide(&root, &state, &p, &ask("company-b:w4"), now).unwrap();
        assert!(matches!(&capped, Outcome::Person { why } if why.contains("daily")), "{capped:?}");
        hold(&root, &state, "compartment:company-b", "looking into it", "test").unwrap();
        let o = decide(&root, &state, &p, &ask("company-b:w5"), now + 86_400).unwrap();
        assert!(matches!(&o, Outcome::Person { why } if why.contains("held")), "{o:?}");
        assert!(unhold(&root, &state, "compartment:company-b", "test").unwrap());
        assert!(matches!(decide(&root, &state, &p, &ask("company-b:w5"), now + 86_400).unwrap(), Outcome::Live { .. }));
        assert!(check_scope("compartment:Nope/x").is_err());
        // An extension's scope: its name, a compartment, and what of it.
        assert!(check_scope("ext:desk/company-b").is_ok() && check_scope("ext:desk/company-b/t1").is_ok());
        for bad in ["ext:desk", "ext:Desk/company-b", "ext:desk/Nope", "ext:desk/company-b/", "ext:desk/company-b/a/b"] {
            assert!(check_scope(bad).is_err(), "{bad}");
        }
    }

    fn share_ask<'a>() -> Ask<'a> {
        Ask { decision: "share", compartment: "company-b", subject: "company-b:w1", what: "share", ..Default::default() }
    }

    #[test]
    fn a_short_cedar_rule_reserves_its_place_only_when_it_matches() {
        let d = tmp("short_cedar");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"k\"]\n");
        write(&cfg, "controls/k.toml", "keys_min = { share = 2 }");
        write(
            &cfg,
            CEDAR_FILE,
            r#"@id("first") @keys("a")
            permit (principal, action == Cpt::Action::"share", resource == Cpt::Compartment::"company-b");
            @id("second") @mode("live") @keys("a,b")
            permit (principal, action == Cpt::Action::"share", resource);"#,
        );
        let p = load(&cfg).unwrap();
        let mut a = share_ask();
        let now = 1_765_000_000;
        assert!(matches!(decide(&root, &state, &p, &a, now).unwrap(), Outcome::Person { .. }));
        a.compartment = "company-c";
        assert!(matches!(decide(&root, &state, &p, &a, now).unwrap(), Outcome::Live { .. }));
    }

    #[test]
    fn tightening_two_packs_cannot_promote_the_third_rule() {
        let d = tmp("three_rules");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(
            &cfg,
            POLICY_FILE,
            r#"
owner = "P"
packs = ["base", "k"]
[[rule]]
decision = "share"
keys = ["a"]
mode = "live"
[[rule]]
decision = "share"
keys = ["a","b"]
mode = "shadow"
[[rule]]
decision = "share"
keys = ["a","b","c"]
mode = "live"
"#,
        );
        write(&cfg, "controls/base.toml", "keys_min = { share = 2 }");
        for n in [2, 3] {
            write(&cfg, "controls/k.toml", &format!("keys_min = {{ share = {n} }}\n"));
            let o = decide(&root, &state.join(n.to_string()), &load(&cfg).unwrap(), &share_ask(), 1_765_000_000).unwrap();
            assert!(matches!(o, Outcome::Person { .. }), "minimum {n}: {o:?}");
        }
    }

    #[test]
    fn a_rule_short_of_keys_never_passes_the_decision_to_a_wider_rule() {
        let d = tmp("keysmin");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(&cfg, "controls/k.toml", "keys_min = { share = 2 }\n");
        let now = 1_765_000_000;
        // A shadow rule short of keys, a live one behind it: the share is the person's,
        // not the live rule's (before the fix the live rule decided).
        write(
            &cfg,
            POLICY_FILE,
            "owner = \"P\"\npacks = [\"k\"]\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\"]\nmode = \"shadow\"\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\", \"b\"]\nmode = \"live\"\n",
        );
        let p = load(&cfg).unwrap();
        let o = decide(&root, &state, &p, &share_ask(), now).unwrap();
        assert!(matches!(&o, Outcome::Person { .. }), "{o:?}");
        // A live rule short of keys, even a later shadow rule cannot take over.
        write(
            &cfg,
            POLICY_FILE,
            "owner = \"P\"\npacks = [\"k\"]\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\"]\nmode = \"live\"\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\", \"b\"]\nmode = \"shadow\"\n",
        );
        let p = load(&cfg).unwrap();
        let o = decide(&root, &state, &p, &share_ask(), now).unwrap();
        assert!(matches!(&o, Outcome::Person { .. }), "{o:?}");
        // Keys enough from the start: unchanged.
        write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"k\"]\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\", \"b\"]\nmode = \"live\"\n");
        let p = load(&cfg).unwrap();
        assert!(matches!(decide(&root, &state, &p, &share_ask(), now).unwrap(), Outcome::Live { .. }));
        // No rule behind it: the person, told why (the rule names too few keys).
        write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"k\"]\n[[rule]]\ndecision = \"share\"\nkeys = [\"a\"]\nmode = \"shadow\"\n");
        let p = load(&cfg).unwrap();
        let o = decide(&root, &state, &p, &share_ask(), now).unwrap();
        assert!(matches!(&o, Outcome::Person { why } if why.contains("key")), "{o:?}");
    }

    #[test]
    fn shadow_agreement_opens_the_way_live() {
        let d = tmp("shadow");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(&cfg, "controls/g.toml", "shadow_agreed_min = 2\n");
        write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"g\"]\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\n");
        let p = load(&cfg).unwrap();
        let now = 1_765_000_000;
        for i in 1..=2 {
            let s = format!("company-b:w{i}");
            assert!(matches!(decide(&root, &state, &p, &ask(&s), now).unwrap(), Outcome::Shadow { .. }));
            person_decided(&state, &["accept", "rework"], &s, "accept", "person").unwrap();
        }
        assert!(matches!(decide(&root, &state, &p, &ask("company-b:w3"), now).unwrap(), Outcome::Live { .. }));
    }

    #[test]
    fn disagreeing_with_a_sample_holds_the_rule_and_failures_hold_the_recipe() {
        let d = tmp("breaker");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(&cfg, POLICY_FILE, "owner = \"P\"\n[breaker]\nfailures = 2\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\nsample = 1.0\n");
        let p = load(&cfg).unwrap();
        let o = decide(&root, &state, &p, &ask("company-b:w1"), 1_765_000_000).unwrap();
        assert!(matches!(o, Outcome::Live { sampled: true, .. }));
        let n = samples(&state).unwrap()[0].n;
        let scope = check(&root, &state, &p, n, false, "wrong", "person").unwrap().unwrap();
        assert!(scope.starts_with("rule:"));
        assert!(matches!(decide(&root, &state, &p, &ask("company-b:w2"), 1_765_000_000).unwrap(), Outcome::Person { .. }));
        assert_eq!(handoff_outcome(&root, &state, &p, "company-b", "r", false).unwrap(), None);
        assert_eq!(handoff_outcome(&root, &state, &p, "company-b", "r", false).unwrap().as_deref(), Some("recipe:company-b/r"));
    }

    #[test]
    fn a_failure_that_trips_the_breaker_holds_the_rule_even_if_its_count_is_not_written() {
        let d = tmp("trip-first");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(&cfg, POLICY_FILE, "owner = \"P\"\n[breaker]\nfailures = 1\n");
        let p = load(&cfg).unwrap();
        // The count cannot be written (its path is a folder): the failure is not recorded...
        fs::create_dir_all(dir(&state).join("failures.json").join("x")).unwrap();
        assert!(rule_outcome(&root, &state, &p, "r-000000000001", true).is_err(), "a success is not written either");
        assert!(held(&state, &["rule:r-000000000001".into()]).unwrap().is_none(), "a success holds nothing");
        assert!(rule_outcome(&root, &state, &p, "r-000000000001", false).is_err());
        // ...but the hold it trips is, first: the rule never runs on with its breaker tripped.
        assert!(held(&state, &["rule:r-000000000001".into()]).unwrap().is_some());
    }

    #[test]
    fn a_rule_that_waits_for_agreed_shadow_decisions_is_checked_again_when_it_records() {
        let d = tmp("streak");
        let (cfg, state, root) = (d.join("cfg"), d.join("state"), d.join("root"));
        fs::create_dir_all(root.join(".cpt")).unwrap();
        write(&cfg, "controls/g.toml", "shadow_agreed_min = 1\n");
        write(&cfg, POLICY_FILE, "owner = \"P\"\npacks = [\"g\"]\n[[rule]]\ndecision = \"accept\"\nmode = \"live\"\n");
        let p = load(&cfg).unwrap();
        let now = 1_765_000_000;
        // w1 in the shadow, the person agrees: the rule may go live.
        assert!(matches!(decide(&root, &state, &p, &ask("company-b:w1"), now).unwrap(), Outcome::Shadow { .. }));
        person_decided(&state, &["accept"], "company-b:w1", "accept", "person").unwrap();
        let Considered::Rule(ready) = consider(&state, &p, &ask("company-b:w2"), now).unwrap() else { panic!("a rule decides") };
        assert_eq!(ready.mode, Mode::Live);
        assert!(matches!(record(&root, &state, &p, &ask("company-b:w2"), &ready, now).unwrap(), Outcome::Live { .. }), "agreed: it decides live");
        // w3 pending in the shadow (written before the rule went live): considered live,
        // then the person disagrees with w3 while its keys turn: it records in the shadow.
        let shadow = Ready { mode: Mode::Shadow, ..ready.clone() };
        assert!(matches!(record(&root, &state, &p, &ask("company-b:w3"), &shadow, now).unwrap(), Outcome::Shadow { .. }));
        let Considered::Rule(ready) = consider(&state, &p, &ask("company-b:w4"), now).unwrap() else { panic!("a rule decides") };
        assert_eq!(ready.mode, Mode::Live);
        person_decided(&state, &["accept"], "company-b:w3", "rework", "person").unwrap();
        let o = record(&root, &state, &p, &ask("company-b:w4"), &ready, now).unwrap();
        assert!(matches!(&o, Outcome::Shadow { why, .. } if why.contains("0 of 1")), "{o:?}");
    }

    #[test]
    fn a_packs_breaker_limit_tightens_the_default_and_never_loosens_it() {
        let d = tmp("pack-breaker");
        write(&d, "controls/loose.toml", "[breaker]\nfailures = 5\ndisagreements = 4\n");
        write(&d, "controls/tight.toml", "[breaker]\nfailures = 2\n");
        write(&d, POLICY_FILE, "owner = \"P\"\npacks = [\"loose\"]\n");
        let p = load(&d).unwrap();
        assert_eq!((p.breaker.failures(), p.breaker.disagreements()), (3, 1), "the defaults stand against a looser pack");
        write(&d, POLICY_FILE, "owner = \"P\"\npacks = [\"tight\"]\n");
        assert_eq!(load(&d).unwrap().breaker.failures(), 2, "a tighter pack tightens the default");
    }
}
