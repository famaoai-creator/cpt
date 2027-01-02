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
//! decision = "accept"        # accept | rework | dispatch | share | handover | backup
//!                            # | restore | release | dispose | prune | tools | schedule | new
//!                            # | close | secret-remove | capture | send | act | answer | agenda
//!                            # | knowledge | label | define | record | config | unhold
//!                            # | secret-set | filter | move | decisions | console | external
//!                            # | update | publish | memory
//!                            # (every decision but NEVER's)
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
    "external",
    "update",
    "publish",
    "memory",
    RULE,
];
/// record: the most a rule may start before an event's scheduled start, after it, and
/// record past its scheduled end (minutes); the most events a day it may start.
pub const RECORD_LEAD_MAX: u32 = cpt_core::recording::LEAD_MAX;
pub const RECORD_GRACE_MAX: u32 = 15;
pub const RECORD_OVERRUN_MAX: u32 = cpt_core::recording::OVERRUN_MAX;
pub const RECORD_DAILY_MAX: u32 = 20;
/// record: the longest ad hoc recording (minutes), the person's `adhoc_minutes` in
/// media.toml and a rule's alike: what one recording grant may span.
pub const RECORD_ADHOC_MAX: u32 = 12 * 60;
/// Decisions planned for delegation: a rule naming one is reported, not used.
pub const PLANNED: &[&str] = &[];
/// Decisions whose rule may need keys (agents of read-only roles that must say OK). For
/// `answer`, the keys are the roles that answer a session's question from the compartment's files. (A `label` rule for
/// [`FRAME_WIDEN`] and one about rules have them too, of another compartment: `keys_in`.)
pub const KEYED: &[&str] = &["share", "handover", "release", "send", "act", "answer", "knowledge", "dispatch"];
/// What a policy never delegates: the person answers for these. Writing and ratifying the
/// rules themselves (`policy`, `ratify`; those inside the frame the person set for them are
/// [`RULE`]'s, for a time), accepting what declares limits or grants of the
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
    ("new", "personal"),
    ("label", "widen"),
    ("label", FRAME_NARROW),
    ("label", FRAME_WIDEN),
    ("restore", "replace"),
    ("send", "reconcile"),
    ("act", crate::act::MADE),
    ("act", crate::act::NOT_MADE),
    ("rework", crate::work::ROUNDS),
    ("external", "revoke"),
    ("external", "install-skill"),
    ("external", "replace-skill"),
    ("external", "remove-skill"),
    ("external", "uninstall"),
    ("external", SAVE_SHADOW),
    (RULE, FRAME_ADD),
    ("answer", CHOICE),
    ("answer", RESERVED),
    ("dispatch", crate::scout::RESERVED),
];
// `move` has such operations too, one for each person's fact: `fact:<process>/<fact>`
// (`crate::matter::facts`).
/// `answer`: an extension's question answered with one of its options (`confirm`, `choose`).
/// A rule that answers free text does not also choose.
pub const CHOICE: &str = "choice";
/// `answer`: an extension's question kept for the operator (`person_only`), of any kind. A
/// rule that chooses does not also take these.
pub const RESERVED: &str = "reserved";
/// `rule`: proposed rules that stay inside the frame the person set for them
/// ([`crate::frame::rules`]). A live rule puts them in effect once its keys said OK, for a time
/// ([`crate::proposal::apply_rules`]).
pub const RULE: &str = "rule";
pub const FRAME_ADD: &str = "frame-add";
/// `external`: writing the shadow rules an external client proposes for its own compartment
/// into the policy at once ([`crate::proposal::save_shadow`]). They decide nothing until the
/// person makes them live.
pub const SAVE_SHADOW: &str = "save-shadow";
/// `label`: what a rule would say of a proposed change that only narrows a label, and of one
/// that widens it inside its frame ([`crate::frame::asked`]). A live rule applies the first
/// ([`crate::proposal::narrow_by_rule`]), and the second once its keys said OK, for a time
/// ([`crate::proposal::apply_widening`]).
pub const FRAME_NARROW: &str = "frame-narrow";
pub const FRAME_WIDEN: &str = "frame-widen";
/// `label`, `rule`: the longest a rule may give something for (`until_max_days`).
pub const WIDEN_DAYS_MAX: u32 = 90;
/// The decisions whose rules may name `what` (the operations, or for `filter` the kinds of
/// findings, they take).
pub const WITH_WHAT: &[&str] = &[
    "dispatch",
    "new",
    "unhold",
    "secret-set",
    "filter",
    "move",
    "decisions",
    "console",
    "external",
    "label",
    "restore",
    "send",
    "act",
    "rework",
    "update",
    "publish",
    RULE,
    "answer",
];

/// The decisions cpt queue the person on a channel (`[[via]]`): what the question queue holds.
pub const ASKED: &[&str] = &["accept", "send", "dispatch", "answer"];

/// Where cpt's built-in rules are written, as `cpt autonomy show` says.
pub const BUILTIN: &str = "cpt (built-in)";

/// The first word of an agent's answer, past markdown (`**OK.**`): ok, concerns, or none.
pub use cpt_work::work::word_of;

mod cedar_text;
mod decide;
mod holds;
mod kernel;
mod load;
mod matching;
mod oversight;
mod policy;
#[cfg(test)]
mod tests;
mod zone;

pub use cedar_text::{as_cedar, binding};
pub use decide::{
    consider, decide, gather, goes_on, ledger, live_on, person_decided, record, restart_record, still_stands, Ask, Considered, Decided, Outcome, Ready,
};
pub use holds::{check_scope, held, hold, holds, unhold, unhold_by_rule, unhold_ended, unless_rule_held, Hold};
pub use kernel::Facts;
pub use load::load;
pub const DEFAULT_TZ: &str = "+00:00";
pub use matching::{names_operation, scope_compartment, scopes_of};
pub use oversight::{check, digest, handoff_outcome, rule_outcome, samples};
pub use policy::{builtin_rules, decided_by, rule_id, rule_of, unmatched, Breaker, Effective, KeyRecord, Mode, Pack, Policy, Remind, Rule, Via};
pub use zone::{narrower_hours, parse_tz, Zone};
