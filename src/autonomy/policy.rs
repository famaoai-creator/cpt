//! The policy's types (rules, packs, breakers, what a rule may do once folded) and cpt's built-in rules.

use super::zone::parse_hours;
use super::*;
use crate::audit;
use cpt_core::actor::Actor;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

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
    /// Who proposed it and why, where cpt saved a rule a program wrote: told to the person
    /// beside it. It decides nothing, and the rule's id does not depend on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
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
    /// label (`what = ["frame-widen"]`), rule: the compartment whose roles `keys` are. Not the one
    /// whose settings change: who looks at a change of them does not work on its files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys_in: Option<String>,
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
    /// label: how many days what the rule adds to a label stays (see `crate::frame::lent`).
    /// rule: how many days the rules it puts in effect decide (their `until`).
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
    /// act: decides writes that spend (a connector's `spend`), within these limits, and no
    /// others; without it a rule decides none that spend (see [`crate::spend`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend: Option<crate::spend::Limit>,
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
    /// The moment (RFC 3339) from which the rule is over: it decides nothing from then on, and
    /// `cpt autonomy tick` puts it back in the shadow. Written by cpt into a rule another rule
    /// put in effect (`crate::proposal::apply_rules`), or by the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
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

    /// Whether its time is over at unix second `now`. One that cannot be read is over.
    pub fn over(&self, now: i64) -> bool {
        self.until.as_deref().is_some_and(|u| crate::clock::parse(u).is_none_or(|t| t <= now))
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
    /// Why the keys do not have this record yet, if they do not: `records` are each key's
    /// record in this compartment for this decision ([`crate::judgment::records_in`]).
    pub fn short(&self, records: Vec<(String, crate::judgment::Stat)>) -> Option<String> {
        records.into_iter().find_map(|(k, s)| {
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
    /// act: the most a rule may let writes spend, by currency (`spend_max.JPY = { each = 10000 }`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub spend_max: BTreeMap<String, crate::spend::Most>,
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
        crate::spend::check_most(&self.spend_max)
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
    pub(super) config_dir: Option<PathBuf>,
    pub owner: Option<String>,
    pub tz: String,
    #[serde(skip)]
    pub(super) zone: Zone,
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
    match Actor::parse(by) {
        Actor::Rule(id) => Some(id),
        _ => None,
    }
}

pub fn decided_by(rule: &str, owner: Option<&str>) -> String {
    let by = Actor::Rule(rule);
    if builtin_rules().iter().any(|(id, _)| *id == rule) {
        format!("{by} ({BUILTIN})")
    } else {
        format!("{by} (owner {})", owner.unwrap_or_default())
    }
}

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
    let text = serde_json::to_string(&Rule { proposed_by: None, why: None, ..r.clone() }).unwrap_or_default();
    format!("r-{}", &audit::sha256_hex(text.as_bytes())[..12])
}

impl Effective {
    pub fn covers(&self, decision: &str) -> bool {
        self.decisions.iter().any(|d| d == decision)
    }
}
