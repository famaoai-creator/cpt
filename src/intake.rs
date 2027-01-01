//! Intake: what comes into a compartment from outside, landed in its `inbox/` and turned
//! into work. Kyberion's information-asset and event intake, reduced to the entrance: the
//! rest is cpt's own (labels, `cpt work`, the audit log).
//!
//! A source is declared in the label of the compartment it belongs to:
//!
//! ```toml
//! [intake.mail]
//! kind  = "pull"                    # pull: cpt reads it; drop: a person puts files in
//!                                   # inbox/mail/; routed: another compartment's pull source
//!                                   # hands items over (from = "self/mail")
//! from  = "chatgpt:gmail"           # a connection the label allows (chatgpt:<app>, claude-ai:<name>)
//! tool  = "search_emails"           # a tool that only reads
//! args  = { query = "newer_than:2d" }
//! items = "/messages"               # where the items are in the answer (JSON pointer)
//! id    = "/id"                     # what tells two items apart
//! every = "15m"
//! first = "baseline"                # the first poll marks what is there as seen (emit: work on it)
//!
//! [[intake.mail.route]]             # items whose /from contains one of these go to company-a,
//! to    = "company-a"               # whose label must accept them:
//! field = "/from"                   #   [intake.mail] kind = "routed", from = "self/mail"
//! any   = ["@a.example"]
//!
//! [recipe.reply]
//! on       = ["mail"]
//! goal     = "Read {path} and draft a reply if one is needed"
//! artifact = ["work/replies/{sid}.md"]
//! ```
//!
//! Rules kept here:
//! * A source belongs to one compartment and is read with that compartment's own sign-in.
//!   What it brings lands only in that compartment's `inbox/` (sessions read it, never
//!   write it), unless a route hands it to another compartment that accepts it.
//! * Routing is by rules a person writes, never by a model. An item that matches no route,
//!   or routes of two compartments, stays where its source is.
//! * An item that goes to another compartment passes that compartment's filters before it
//!   lands there ([`stops_at`]): what they hold or refuse waits where it came in.
//! * Only tools that only read are used. A recipe opens a work item; nothing is sent or
//!   changed outside. A recipe with `run` hands its works to an agent of a narrow role
//!   (no shell, no talk, no devices, its writes and connections named), at most `daily`
//!   a day when the recipe says so; the person reviews what it delivers.
//! * Routes are matched on one field, never on an object's joined values; `domains`
//!   matches the address of a mail field, not the name the sender wrote beside it.
//! * Item text never goes into a work's goal: only the place it landed (`{path}`), a safe
//!   form of its id (`{sid}`) and the source's name.
//! * Each poll is recorded (counts, where items landed, their hashes; never their text).
//!   A source that keeps failing shows as stalled.

use crate::audit::{self, sha256_hex};
use crate::label::{CompartmentId, Label, Status};
use crate::work::{self, Criterion, Place};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub use cpt_services::intake::{addresses, duration_words, items_of, ITEMS_LIMIT};
pub type Route = cpt_services::intake::Route<CompartmentId>;
pub fn route_of(routes: &[Route], item: &Value) -> Result<Option<CompartmentId>, Vec<CompartmentId>> {
    cpt_services::intake::route_of(routes, item)
}
/// The largest item kept (its JSON).
pub const ITEM_BYTES: usize = 1 << 20;
/// The largest dropped file read.
pub const DROP_BYTES: u64 = 64 << 20;
/// How many seen items and opened works a source remembers.
const MEMORY: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Pull,
    Drop,
    Routed,
    /// A device of the person's (the screen, a window): only in the personal compartment.
    Device,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum First {
    Baseline,
    Emit,
}

/// A tool's arguments, as written in the label.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(transparent)]
pub struct Args(pub toml::Table);
impl Eq for Args {}

/// `[intake.<name>]` of a label.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub kind: Kind,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub args: Args,
    #[serde(default)]
    pub items: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub every: Option<String>,
    #[serde(default)]
    pub first: Option<First>,
    #[serde(default)]
    pub route: Vec<Route>,
    /// For a device source: what it captures (`screen`, `window`).
    #[serde(default)]
    pub device: Option<String>,
    /// For a window source: send what is captured to the compartment `cpt focus` names (when
    /// it accepts it). Default: yes.
    #[serde(default)]
    pub focus: Option<bool>,
    /// For a microphone or camera: which one (the system's name or number for it).
    #[serde(default)]
    pub input: Option<String>,
    /// For a microphone: how long one recording is (1 to 60; 10).
    #[serde(default)]
    pub seconds: Option<u32>,
    /// For a pull source: the label's role whose agent reads each item no route decided
    /// and says which accepting compartment it is for (the classifier). It only reads.
    #[serde(default)]
    pub classify: Option<String>,
    /// How many items the classifier reads a day, at most (50).
    #[serde(default = "fifty")]
    pub classify_daily: u32,
    /// For a routed source: what the classifier's word does here. `propose` (the
    /// default): it is a proposal a person confirms (`cpt intake dispatch`); `auto`: the
    /// item comes in at once.
    #[serde(default)]
    pub classified: Classified,
    /// For a routed source: what this compartment takes, in a person's words, for the
    /// classifier (`"A社：建設、案件 X と Y の連絡"`).
    #[serde(default)]
    pub about: Option<String>,
    /// The items are a calendar's events: each proposes what it changes on this compartment's
    /// agenda, for a person to accept (`[intake.<name>.agenda]`, see `crate::agenda_in`).
    #[serde(default)]
    pub agenda: Option<crate::agenda_in::Map>,
    /// For a drop source: what is dropped is bundles another tree handed over (`cpt handover
    /// pack`, [`crate::handover::SCHEMA`]): each is checked against its manifest first, and
    /// one that does not match stays out and is told to the person.
    #[serde(default)]
    pub handover: bool,
}

fn fifty() -> u32 {
    50
}

/// What a classifier's word does in the receiving compartment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Classified {
    #[default]
    Propose,
    Auto,
}

/// `[recipe.<name>]` of a label: the work each new or changed item of its sources opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    /// The sources whose items open its works. Empty: only a process's matters do.
    #[serde(default)]
    pub on: Vec<String>,
    pub goal: String,
    #[serde(default)]
    pub artifact: Vec<String>,
    #[serde(default)]
    pub ask: Vec<String>,
    /// Raise it when the recipe changes: the works of items that come in from then on are of
    /// the new version (`cpt work stats` tells versions apart). Items already in are not
    /// worked on again; an item whose content changes opens a work of the new version.
    #[serde(default = "one")]
    pub version: u32,
    /// The label's role whose agent each work is handed to (`cpt work run`; `cpt intake
    /// poll` and `watch` hand them on by themselves). None: a person starts the work.
    #[serde(default)]
    pub run: Option<String>,
    /// How many times one work is handed to the agent at most (the first time and each
    /// rework).
    #[serde(default = "three")]
    pub rounds: u32,
    /// The label's role whose agent reads each delivered work and advises the person who
    /// reviews it. It decides nothing.
    #[serde(default)]
    pub review: Option<String>,
    /// What cpt asks for on each delivery before the reviewer reads it (`<connection>:<tool>`,
    /// in order), for a work a matter opened: actions of the state the matter is in, with the
    /// arguments the state binds, through the same decision as any write. The reviewer is
    /// given what they answered; one that does not pass sends the work back without a review.
    /// Left out of the recipe's hash when not written, so recipes without it keep theirs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before_review: Vec<String>,
    /// What happens after the reviewer's OK, in the label's words: the reviewer is told, so
    /// that it does not ask for what comes next anyway.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_review: Option<String>,
    /// How many times a day the recipe's agent is started, at most: every handoff counts,
    /// rework and retries too (1 to 1000; the day is the policy's `tz`). None: no daily
    /// limit. What bounds a loop without it: `rounds`, a process's `max_visits` and
    /// `slots`, the compartment's budget, holds.
    #[serde(default)]
    pub daily: Option<u32>,
    /// Instead of `run`: the label's role whose agent plans how the work gets done (which
    /// roles of `team` write what, in what order); cpt checks the plan and runs it step by
    /// step. When a step fails the plan is made again; when that fails too, the
    /// orchestrator directs the team itself (`delegate`), within bounds. It only reads.
    #[serde(default)]
    pub orchestrate: Option<String>,
    /// The roles an orchestrator may give steps to.
    #[serde(default)]
    pub team: Vec<String>,
    /// The most steps a plan has (6; 1 to 10).
    #[serde(default = "six")]
    pub steps: u32,
}

fn six() -> u32 {
    6
}

/// The tools a recipe's `before_review` names, at most: each one is a run (a test suite, the
/// checks) that every delivery waits for.
pub const MAX_BEFORE_REVIEW: usize = 8;
/// The characters of a recipe's `after_review`: one line of the reviewer's task.
pub const AFTER_REVIEW_MAX: usize = 500;

fn three() -> u32 {
    3
}

fn one() -> u32 {
    1
}

/// How often a source is read when `every` is not given.
pub const DEFAULT_EVERY: i64 = 15 * 60;

pub use cpt_client::duration;

impl Source {
    pub fn every_secs(&self) -> i64 {
        self.every.as_deref().and_then(|e| duration(e).ok()).unwrap_or(DEFAULT_EVERY)
    }

    fn first(&self) -> First {
        self.first.unwrap_or(if matches!(self.kind, Kind::Drop | Kind::Device) { First::Emit } else { First::Baseline })
    }

    /// The upstream of a routed source: (compartment, source).
    pub fn upstream(&self) -> Option<(CompartmentId, String)> {
        let (c, s) = self.from.as_deref()?.split_once('/')?;
        Some((CompartmentId::new(c).ok()?, s.to_owned()))
    }

    /// The LLM sign-in a pull source reads through (its adapter's name), and how: the
    /// adapter whose hosted connectors `from` names one of.
    pub fn sign_in(&self) -> Option<(String, &'static dyn crate::adapter::Adapter, crate::hosted::Hosted)> {
        let f = self.from.as_deref()?;
        if !f.contains(':') {
            return None;
        }
        crate::hosted::of_allow(f).map(|(a, h)| (a.describe().name, a, h))
    }
}

fn name_ok(n: &str) -> bool {
    crate::name::ok(n)
}

/// The placeholders a recipe may use: never the item's text. For the works a matter opens
/// also `{matter}` (its id), `{why}` (the note its declaration wrote on the edge) and
/// `{matter.<name>}` (a value it keeps: short, of identifier characters).
const PLACEHOLDERS: [&str; 5] = ["{source}", "{sid}", "{path}", "{matter}", "{why}"];

fn template_ok(t: &str) -> Result<(), String> {
    let mut rest = t;
    while let Some(i) = rest.find('{') {
        let tail = &rest[i..];
        let var = tail.strip_prefix("{matter.").and_then(|v| v.find('}').map(|e| &v[..e])).filter(|v| crate::process::name_ok(v));
        let len = match (PLACEHOLDERS.iter().find(|p| tail.starts_with(**p)), var) {
            (Some(p), _) => p.len(),
            (None, Some(v)) => "{matter.}".len() + v.len(),
            (None, None) => return Err(format!("{t:?}: the only placeholders are {}, {{matter.<name>}}", PLACEHOLDERS.join(", "))),
        };
        rest = &tail[len..];
    }
    Ok(())
}

/// Check a label's intake sources and recipes (from [`Label::parse`]).
/// Whether a role only reads what is here: it writes nothing, has no shell, reaches nothing.
pub fn reads_only(r: &crate::label::Role) -> bool {
    r.write.as_ref().is_some_and(|w| w.is_empty()) && !r.shell() && r.connections.as_ref().is_some_and(|c| c.is_empty())
}

/// A role that runs with no person there, on what came in from outside: what it can do is
/// only what its role says, all of it written down. Its write folders, or why not.
pub fn narrow(l: &Label, role: &str) -> Result<Vec<String>, String> {
    let Some(rr) = l.role.get(role) else {
        return Err(format!("[role.{role}] is missing"));
    };
    let why = |w: &str| format!("[role.{role}] runs on what came in from outside, with no person there: {w}");
    if rr.shell() {
        return Err(why("it has no shell (shell = false)"));
    }
    let Some(write) = &rr.write else { return Err(why("write names the folders it writes (write = [\"work/...\"])")) };
    if rr.connections.is_none() {
        return Err(why("connections names what it may reach, [] for nothing (each one is reachable from an email)"));
    }
    if !l.devices.is_empty() && rr.devices.as_ref().is_none_or(|d| !d.is_empty()) {
        return Err(why("it uses none of the person's devices (devices = [])"));
    }
    if l.talk.is_some() {
        return Err(why("this label lets sessions start other sessions ([talk]); a recipe with run goes in a label without it"));
    }
    Ok(write.clone())
}

pub fn check(l: &Label) -> Result<(), String> {
    let custom = l.devices.iter().chain(l.lend.keys()).any(|d| !crate::platform::LENT.contains(&d.as_str()))
        || l.intake.values().any(|s| s.kind == Kind::Device && s.device.as_deref().is_some_and(|d| !crate::platform::DEVICES.contains(&d)));
    let classes = if custom { crate::seam::Config::load(cpt_client::env::config_dir().as_deref())? } else { crate::seam::Config::default() };
    let takes = |d: &str| classes.outputs().any(|name| name == d);
    for d in &l.devices {
        if !takes(d) {
            return Err(format!("devices: '{d}' is not a device cpt lends ({})", classes.outputs().collect::<Vec<_>>().join(", ")));
        }
    }
    for (d, to) in &l.lend {
        if !l.personal {
            return Err("lend is for the personal compartment (personal = true): the devices are the person's".into());
        }
        if !takes(d) {
            return Err(format!("lend: '{d}' is not a device cpt lends ({})", classes.outputs().collect::<Vec<_>>().join(", ")));
        }
        if to.contains(&l.compartment) {
            return Err(format!("lend {d}: the personal compartment uses its devices without lending them (devices = [...])"));
        }
    }
    for (name, r) in &l.role {
        for d in r.devices.iter().flatten() {
            if !l.devices.contains(d) {
                return Err(format!("role '{name}': devices names '{d}', which the label's devices does not"));
            }
        }
    }
    let allows = |n: &str| l.allow.iter().any(|a| crate::label::covers(a, n));
    for (name, s) in &l.intake {
        let bad = |why: String| Err(format!("intake '{name}': {why}"));
        if let Some(m) = &s.agenda {
            if s.kind == Kind::Device {
                return bad("a device brings no calendar: agenda is for pull, drop and routed sources".into());
            }
            m.check().or_else(bad)?;
        }
        if !name_ok(name) {
            return bad("its name: lowercase letters, digits, '-' and '_', a letter or digit first, at most 63".into());
        }
        if let Some(e) = &s.every {
            let secs = duration(e)?;
            // A read that runs a model costs: not as often.
            let least = if s.sign_in().is_some_and(|(_, _, h)| h.model_per_call) { 15 * 60 } else { 60 };
            if secs < least {
                return bad(format!("every {e}: at least {}m for this source", least / 60));
            }
        }
        if s.handover && (s.kind != Kind::Drop || s.agenda.is_some()) {
            return bad("handover is for a drop source of plain files (no agenda): bundles dropped into it".into());
        }
        match s.kind {
            Kind::Device => {
                if !l.personal {
                    return bad("devices are the person's: a device source is in the personal compartment (personal = true), which routes on".into());
                }
                let Some(d) = s.device.as_deref() else { return bad(format!("a device source names its device: {}", crate::platform::DEVICES.join(", "))) };
                let Some(ext) = classes.capture_ext(d) else {
                    return bad(format!("device '{d}': cpt captures built-in inputs and declared input classes"));
                };
                if s.from.is_some() || s.tool.is_some() || s.items.is_some() || s.id.is_some() || !s.args.0.is_empty() {
                    return bad("a device source has no from, tool, args, items or id".into());
                }
                if manual_device(d) {
                    if s.every.is_some() {
                        return bad(format!("a {d} records only when asked for (cpt device capture, by the person or a capture rule that names it): no every"));
                    }
                    if !s.route.is_empty() {
                        return bad(format!("a {d} goes where the person's focus is: no routes"));
                    }
                }
                if s.seconds.is_some_and(|n| !(1..=60).contains(&n)) || (s.seconds.is_some() && ext != "wav") {
                    return bad("seconds is for a microphone or a WAV input class: 1 to 60".into());
                }
                if let Some(i) = &s.input {
                    if !manual_device(d) || i.is_empty() || i.len() > 200 || i.starts_with('-') || i.chars().any(char::is_control) {
                        return bad("input names a recording device of the system (no leading '-')".into());
                    }
                }
                if d == "screen" && (!s.route.is_empty() || s.focus == Some(true)) {
                    return bad("the whole screen shows every compartment's windows: it stays here, unrouted (capture a window to route)".into());
                }
                for r in &s.route {
                    if r.to == l.compartment || r.any.iter().chain(&r.domains).all(|a| a.trim().is_empty()) {
                        return bad(format!("route to '{}': another compartment, and at least one text in any or domain in domains", r.to));
                    }
                }
            }
            Kind::Pull if s.device.is_some() || s.focus.is_some() || s.input.is_some() || s.seconds.is_some() => {
                return bad("device and focus belong to device sources".into())
            }
            Kind::Pull => {
                let Some(from) = &s.from else { return bad("a pull source needs from (a connection the label allows)".into()) };
                if s.sign_in().is_none() {
                    let kinds: Vec<String> = crate::hosted::all().into_iter().map(|(_, h)| format!("{}:<name>", h.kind)).collect();
                    return bad(format!("from '{from}': cpt reads {} sources (other connectors: not yet)", kinds.join(" and ")));
                }
                if !allows(from) {
                    return bad(format!("from '{from}' is not in allow"));
                }
                if s.tool.is_none() || s.items.is_none() || s.id.is_none() {
                    return bad("a pull source needs tool, items and id".into());
                }
                for r in &s.route {
                    if r.to == l.compartment || r.any.iter().chain(&r.domains).all(|a| a.trim().is_empty()) {
                        return bad(format!("route to '{}': another compartment, and at least one text in any or domain in domains", r.to));
                    }
                }
            }
            Kind::Drop if !s.route.is_empty() && !l.personal => {
                return bad(
                    "a drop source is not routed outside the personal compartment (personal = true): put the file in the compartment's own inbox/<source>/"
                        .into(),
                );
            }
            Kind::Drop if !s.route.is_empty() && s.handover => {
                return bad("a handover drop source is not routed".into());
            }
            Kind::Drop | Kind::Routed => {
                if s.device.is_some() || s.focus.is_some() || s.input.is_some() || s.seconds.is_some() {
                    return bad("device and focus belong to device sources".into());
                }
                if s.tool.is_some() || s.items.is_some() || (s.kind == Kind::Routed && !s.route.is_empty()) || !s.args.0.is_empty() {
                    return bad("tool, args, items and route belong to pull sources".into());
                }
                if s.kind == Kind::Routed {
                    match s.upstream() {
                        Some((c, _)) if c != l.compartment => {}
                        _ => return bad("a routed source names its upstream: from = \"<compartment>/<source>\"".into()),
                    }
                } else {
                    if s.from.is_some() {
                        return bad("a drop source has no from: a person puts files in its inbox folder".into());
                    }
                    for r in &s.route {
                        if r.to == l.compartment || r.any.iter().chain(&r.domains).all(|a| a.trim().is_empty()) {
                            return bad(format!("route to '{}': another compartment, and at least one text in any or domain in domains", r.to));
                        }
                    }
                }
            }
        }
    }
    for (name, s) in &l.intake {
        let bad = |why: String| Err(format!("intake '{name}': {why}"));
        if let Some(role) = &s.classify {
            match s.kind {
                Kind::Pull => {}
                Kind::Drop if l.personal && !s.handover => {}
                Kind::Drop if s.handover => return bad("classify is not for a handover drop source".into()),
                Kind::Drop => {
                    return bad("classify on a drop source is for the personal compartment (personal = true); elsewhere, classify is for a pull source".into())
                }
                _ => return bad("classify is for a pull source or a personal drop source (a mixed inbox)".into()),
            }
            match l.role.get(role) {
                None => return bad(format!("classify names a role of this label ([role.{role}] is missing)")),
                Some(r) if !reads_only(r) => return bad(format!("the classifier [role.{role}] only reads: write = [], shell = false, connections = []")),
                Some(_) => {}
            }
            if !(1..=500).contains(&s.classify_daily) {
                return bad("classify_daily is from 1 to 500".into());
            }
        }
        if s.kind != Kind::Routed && (s.classified != Classified::Propose || s.about.is_some()) {
            return bad("classified and about are for a routed source".into());
        }
        if s.about.as_ref().is_some_and(|a| a.chars().count() > 500 || a.chars().any(char::is_control)) {
            return bad("about is one line of at most 500 characters".into());
        }
    }
    for (name, r) in &l.recipe {
        let bad = |why: String| Err(format!("recipe '{name}': {why}"));
        if !name_ok(name) {
            return bad("its name: lowercase letters, digits, '-' and '_', a letter or digit first, at most 63".into());
        }
        // No `on`: the recipe opens works only for a process's matters (state.work).
        if r.on.iter().any(|s| !l.intake.contains_key(s)) {
            return bad("on names this label's intake sources".into());
        }
        if r.artifact.is_empty() && r.ask.is_empty() {
            return bad("a work needs a criterion: artifact or ask".into());
        }
        let covers = |write: &[String], a: &str| {
            let probe = a.replace("{source}", "s").replace("{sid}", "i");
            write.iter().any(|w| Path::new(&probe).starts_with(w))
        };
        if let Some(role) = &r.run {
            if r.orchestrate.is_some() {
                return bad("run or orchestrate, not both".into());
            }
            if r.artifact.is_empty() {
                return bad("an agent delivers artifacts: a recipe with run needs an artifact".into());
            }
            let write = narrow(l, role).map_err(|e| format!("recipe '{name}': {e}"))?;
            for a in &r.artifact {
                if !covers(&write, a) {
                    return bad(format!("[role.{role}] runs on what came in from outside, with no person there: its write takes the artifact {a:?}"));
                }
            }
        }
        if let Some(o) = &r.orchestrate {
            if r.artifact.is_empty() {
                return bad("a team delivers artifacts: a recipe with orchestrate needs an artifact".into());
            }
            let Some(or) = l.role.get(o) else {
                return bad(format!("orchestrate names a role of this label ([role.{o}] is missing)"));
            };
            if !reads_only(or) {
                return bad(format!("the orchestrator [role.{o}] plans and directs, it writes nothing: write = [], shell = false, connections = []"));
            }
            if r.team.is_empty() || r.team.contains(o) {
                return bad("team names the roles that do the steps (not the orchestrator)".into());
            }
            let mut all_writes: Vec<String> = Vec::new();
            for m in &r.team {
                all_writes.extend(narrow(l, m).map_err(|e| format!("recipe '{name}': {e}"))?);
            }
            for a in &r.artifact {
                if !covers(&all_writes, a) {
                    return bad(format!("no role of team writes the artifact {a:?}"));
                }
            }
            if !(1..=10).contains(&r.steps) {
                return bad("steps is from 1 to 10".into());
            }
        } else if !r.team.is_empty() {
            return bad("team is for a recipe with orchestrate".into());
        }
        // Rework and retries count, so a busy recipe passes 100 a day; past 1000 (one start
        // every 90 seconds) a number bounds nothing.
        if r.daily.is_some_and(|d| !(1..=1000).contains(&d)) {
            return bad("daily is from 1 to 1000 (leave it out for no daily limit)".into());
        }
        if let Some(role) = &r.review {
            let Some(rr) = l.role.get(role) else {
                return bad(format!("review names a role of this label ([role.{role}] is missing)"));
            };
            if r.run.as_ref() == Some(role) || r.team.contains(role) {
                return bad("review is another role than run or team: no agent reviews its own work".into());
            }
            if rr.write.as_ref().is_none_or(|w| !w.is_empty()) || rr.shell() || rr.connections.as_ref().is_none_or(|c| !c.is_empty()) {
                return bad(format!("the reviewer [role.{role}] only reads what is here: write = [], shell = false, connections = []"));
            }
        } else if !r.before_review.is_empty() || r.after_review.is_some() {
            return bad("before_review and after_review are told to the reviewer: they need review".into());
        }
        if r.before_review.len() > MAX_BEFORE_REVIEW {
            return bad(format!("before_review names at most {MAX_BEFORE_REVIEW} tools"));
        }
        for t in &r.before_review {
            if !t.split_once(':').is_some_and(|(c, x)| crate::name::ok(c) && !x.is_empty() && crate::name::word_ok(x, 128)) {
                return bad(format!("before_review: {t:?} is not <connection>:<tool>"));
            }
        }
        if r.after_review.as_deref().is_some_and(|a| a.trim().is_empty() || !crate::name::line_ok(a, AFTER_REVIEW_MAX)) {
            return bad(format!("after_review is one line of at most {AFTER_REVIEW_MAX} characters"));
        }
        if !(1..=10).contains(&r.rounds) {
            return bad("rounds is from 1 to 10".into());
        }
        for t in std::iter::once(&r.goal).chain(&r.artifact).chain(&r.ask) {
            template_ok(t).map_err(|e| format!("recipe '{name}': {e}"))?;
        }
        for a in &r.artifact {
            let probe = a.replace("{source}", "s").replace("{sid}", "i").replace("{path}", "p");
            let p = Path::new(&probe);
            let first = p.components().next().and_then(|c| c.as_os_str().to_str()).unwrap_or_default();
            if p.is_absolute() || probe.contains("..") || crate::life::FIXED.contains(&first) || a.contains("{path}") {
                return bad(format!("artifact {a:?}: a path in the compartment that sessions write (work/...), without {{path}}"));
            }
        }
    }
    Ok(())
}

/// What cpt remembers of one source, under `<state>/intake/<compartment>/<source>.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Ledger {
    /// Item id → hash of the item as last seen, oldest first.
    #[serde(default)]
    pub seen: Vec<(String, String)>,
    #[serde(default)]
    pub last_poll: Option<i64>,
    #[serde(default)]
    pub last_success: Option<i64>,
    #[serde(default)]
    pub failures: u32,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub polls: u64,
    /// Items that failed to land, and how often: after [`TRIES`] they are set aside, so
    /// one bad item does not stop the source.
    #[serde(default)]
    pub tries: Vec<(String, u32)>,
}

/// How often an item may fail to land before it is set aside.
pub const TRIES: u32 = 3;

impl Ledger {
    fn path(state: &Path, c: &CompartmentId, source: &str) -> PathBuf {
        state.join("intake").join(c.as_str()).join(format!("{source}.json"))
    }

    pub fn load(state: &Path, c: &CompartmentId, source: &str) -> Result<Self, String> {
        let p = Self::path(state, c, source);
        match cpt_client::files::read_text_at_most(&p, 16 << 20) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{e}")),
        }
    }

    fn save(&self, state: &Path, c: &CompartmentId, source: &str) -> Result<(), String> {
        let p = Self::path(state, c, source);
        let dir = p.parent().expect("has a folder");
        crate::platform::create_private_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        write_whole(&p, serde_json::to_string(self).map_err(|e| e.to_string())?.as_bytes())
    }

    /// One more failure of `id`; true when it is now set aside (seen, not landed).
    fn failed(&mut self, id: &str, hash: &str) -> bool {
        let n = match self.tries.iter_mut().find(|(i, _)| i == id) {
            Some((_, n)) => {
                *n += 1;
                *n
            }
            None => {
                self.tries.push((id.to_owned(), 1));
                1
            }
        };
        if n >= TRIES {
            self.tries.retain(|(i, _)| i != id);
            self.see(id, hash);
            true
        } else {
            false
        }
    }

    pub(crate) fn seen_hash(&self, id: &str) -> Option<&str> {
        self.seen.iter().rev().find(|(i, _)| i == id).map(|(_, h)| h.as_str())
    }

    fn see(&mut self, id: &str, hash: &str) {
        self.seen.retain(|(i, _)| i != id);
        self.seen.push((id.to_owned(), hash.to_owned()));
        let over = self.seen.len().saturating_sub(MEMORY);
        self.seen.drain(..over);
    }

    /// When the source is read next: `every`, longer after failures (2×, up to 8×).
    pub fn next_due(&self, every: i64) -> i64 {
        let back = 1i64 << self.failures.min(3);
        self.last_poll.map_or(0, |t| t.saturating_add(every.saturating_mul(back)))
    }

    /// A watcher that is blind: failing twice, or no success for three times `every`.
    pub fn stalled(&self, every: i64, now: i64) -> bool {
        self.failures >= 2
            || match self.last_success {
                Some(t) => now - t > 3 * every,
                None => self.polls >= 2,
            }
    }
}

/// The works a source's items opened (work key → work id, oldest first), under
/// `<state>/intake/<compartment>/<source>.works.json`: what keeps one item from opening
/// the same work twice.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Works(pub Vec<(String, String)>);

impl Works {
    fn path(state: &Path, c: &CompartmentId, source: &str) -> PathBuf {
        state.join("intake").join(c.as_str()).join(format!("{source}.works.json"))
    }

    pub fn load(state: &Path, c: &CompartmentId, source: &str) -> Result<Self, String> {
        let p = Self::path(state, c, source);
        match fs::read_to_string(&p) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }

    fn save(&self, state: &Path, c: &CompartmentId, source: &str) -> Result<(), String> {
        let p = Self::path(state, c, source);
        let dir = p.parent().expect("has a folder");
        crate::platform::create_private_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        write_whole(&p, serde_json::to_string(self).map_err(|e| e.to_string())?.as_bytes())
    }

    fn of(&self, key: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, w)| w.as_str())
    }

    fn add(&mut self, key: String, work: String) {
        self.0.push((key, work));
        let over = self.0.len().saturating_sub(MEMORY);
        self.0.drain(..over);
    }
}

/// Write `bytes` to `path` whole: a temporary file of this writer's own, then renamed.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), String> {
    cpt_client::files::replace_private(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// A safe form of an item id for file names and goals: letters, digits, `-` and `_`, and
/// a short hash of the whole id.
pub fn sid(id: &str) -> String {
    let clean: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(40).collect();
    format!("{}-{}", clean.trim_matches('_'), &sha256_hex(id.as_bytes())[..8])
}

/// Relative path where an item routed into `to_source` lands, preserving a safe ASCII
/// extension from `src_path` (for example `.json` for pull, `.md` / `.ics` for drop).
pub(crate) fn routed_rel(to_source: &str, id: &str, src_path: &str) -> String {
    let ext =
        Path::new(src_path).extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty() && e.len() <= 16 && e.bytes().all(|b| b.is_ascii_alphanumeric()));
    match ext {
        Some(e) => format!("{}/{to_source}/{}.{e}", crate::life::INBOX, sid(id)),
        None => format!("{}/{to_source}/{}", crate::life::INBOX, sid(id)),
    }
}

/// Route-matching view of a dropped file: a JSON object directly, else UTF-8 `{name, text}`,
/// else `{name}` for binary bytes.
fn drop_route_value(rel: &str, bytes: &[u8]) -> Value {
    if let Ok(v) = serde_json::from_slice::<Value>(bytes) {
        if v.is_object() {
            return v;
        }
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => json!({ "name": rel, "text": text }),
        Err(_) => json!({ "name": rel }),
    }
}

/// A compartment as intake sees it.
pub struct Compartment {
    pub id: CompartmentId,
    pub dir: PathBuf,
    pub label: Label,
}

/// The active compartments of the tree, with their labels.
pub fn compartments(root: &Path) -> Result<Vec<Compartment>, String> {
    Ok(active_inventory(root)?.0)
}

/// The compartment `id` in folder `dir` of the tree `root` as it is now: the folder is
/// reached without a symlink, as a walk would find it, and still resolves to that
/// compartment, with its current label. Finding `dir` is the caller's work; this validates
/// and reads only that compartment, not the whole tree.
pub fn compartment_here(root: &Path, dir: &Path, id: &CompartmentId) -> Result<Compartment, String> {
    if !crate::run::reached_without_symlink(root, dir) {
        return Err(format!("{} is not a folder of this tree reached without a symlink", dir.display()));
    }
    let resolved = crate::locate::locate(dir, dir).map_err(|e| e.message)?;
    let crate::locate::Location::Compartment { label, label_dir, .. } = resolved.location else {
        return Err(format!("{} is not a compartment", dir.display()));
    };
    if resolved.path != label_dir {
        return Err(format!("{} is inside compartment '{}', not itself one", dir.display(), label.compartment));
    }
    if label.compartment != *id {
        return Err(format!("{} is compartment '{}' now, not '{id}'", dir.display(), label.compartment));
    }
    Ok(Compartment { id: id.clone(), dir: dir.to_path_buf(), label })
}

/// [`compartment_here`], requiring the compartment to be active as its label says now.
pub fn active_here(root: &Path, dir: &Path, id: &CompartmentId) -> Result<Compartment, String> {
    let c = compartment_here(root, dir, id)?;
    if c.label.status != Status::Active {
        return Err(format!("'{id}' is not active"));
    }
    Ok(c)
}

/// The compartment `id` as it is now, using a folder found in `scan`. A compartment made
/// after `scan` is absent, as one made during any listing is; one still present is read again.
pub fn compartment_from_scan(scan: &crate::run::CompartmentScan, id: &CompartmentId) -> Result<Compartment, String> {
    compartment_here(scan.root(), scan_dir(scan, id)?, id)
}

/// [`compartment_from_scan`], requiring the compartment to be active as its label says now.
pub fn active_compartment_from_scan(scan: &crate::run::CompartmentScan, id: &CompartmentId) -> Result<Compartment, String> {
    active_here(scan.root(), scan_dir(scan, id)?, id)
}

fn scan_dir<'a>(scan: &'a crate::run::CompartmentScan, id: &CompartmentId) -> Result<&'a Path, String> {
    scan.dir(id).ok_or_else(|| format!("no compartment '{id}' in this tree"))
}

/// The compartments still active as their labels say now. Finding folders is the caller's
/// work; this shared re-read is what keeps a found list from becoming authority later.
pub fn active_now(root: &Path, compartments: &[Compartment]) -> Vec<Compartment> {
    compartments.iter().filter_map(|found| active_here(root, &found.dir, &found.id).ok()).collect()
}

/// The active compartments as they are now, using the folders of one tree walk. Labels are
/// read again here, so a compartment closed since the walk is not active in this list.
pub fn compartments_from_scan(scan: &crate::run::CompartmentScan) -> Vec<Compartment> {
    scan.dirs().filter_map(|(id, dir)| active_here(scan.root(), dir, id).ok()).collect()
}

/// The guide must also know if an inactive label reserves the personal designation.
/// Discard inactive label contents during the same traversal used for intake.
pub fn active_inventory(root: &Path) -> Result<(Vec<Compartment>, bool), String> {
    let labels = crate::run::discover_compartments(root, |label| {
        let active = label.status == Status::Active;
        (!active && label.personal, active.then_some(label))
    })?;
    let inactive_personal = labels.values().any(|(_, (reserved, _))| *reserved);
    let active = labels.into_iter().filter_map(|(id, (dir, (_, label)))| Some(Compartment { id, dir, label: label? })).collect();
    Ok((active, inactive_personal))
}

/// What a poll runs against.
pub struct Ctx<'a> {
    pub root: &'a Path,
    pub state: &'a Path,
    pub now: i64,
    /// Read every pull source now, whatever its `every`.
    pub force: bool,
}

/// Reads a pull source: the tool's answer. A trait so tests and other sign-ins plug in.
pub trait Reader {
    fn read(&self, compartment: &Compartment, source: &Source) -> Result<Value, String>;
    /// Capture a device (`screen`, `window`): the PNG, and for a window what the system
    /// says of it.
    fn capture(&self, _source: &Source) -> Result<Capture, String> {
        Err("no devices here".into())
    }
}

pub use crate::seam::snapshot::{capture_here, Capture, CAPTURE_BYTES};

/// Whether opening this input requires a person.
pub fn manual_device(device: &str) -> bool {
    !matches!(device, "screen" | "window")
}

pub fn device_uses_focus(source: &Source) -> bool {
    match source.device.as_deref() {
        Some("screen") | None => false,
        Some("window" | "microphone" | "camera") => source.focus != Some(false),
        Some(_) => source.focus == Some(true),
    }
}

/// The compartment the person says they work for now (`cpt focus`): what window captures go
/// to. Kept in cpt's state, per tree.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Focus {
    pub compartment: CompartmentId,
    pub at: i64,
    pub by: String,
    /// When it ends by itself: a focus forgotten would send tomorrow's windows to today's
    /// compartment.
    #[serde(default)]
    pub until: i64,
}

/// How long a focus lasts unless said otherwise, and at most.
pub const FOCUS_DEFAULT: i64 = 2 * 3600;
pub const FOCUS_MAX: i64 = 12 * 3600;

fn focus_path(state: &Path, root: &Path) -> PathBuf {
    state.join("intake").join(format!("focus-{}.json", &sha256_hex(root.to_string_lossy().as_bytes())[..12]))
}

/// The focus, while it lasts.
pub fn focus(state: &Path, root: &Path, now: i64) -> Option<Focus> {
    let f: Focus = serde_json::from_slice(&cpt_client::files::read_file_at_most(&focus_path(state, root), 64 << 10).ok()?).ok()?;
    (now < f.until).then_some(f)
}

/// Set (or clear, `None`) the focus. Only an active compartment that is not the personal
/// one is a focus.
pub fn set_focus(root: &Path, state: &Path, to: Option<&CompartmentId>, now: i64, for_secs: i64, by: &str) -> Result<(), crate::CptError> {
    if !(60..=FOCUS_MAX).contains(&for_secs) {
        return Err(format!("a focus lasts 1m to {}h", FOCUS_MAX / 3600).into());
    }
    let p = focus_path(state, root);
    match to {
        Some(c) => {
            let all = compartments(root)?;
            let Some(x) = all.iter().find(|x| &x.id == c) else {
                return Err(crate::CptError::not_found(format!("'{c}' is not an active compartment of this tree")));
            };
            if x.label.personal {
                return Err(format!("'{c}' is the personal compartment: captures stay there anyway (cpt focus --clear)").into());
            }
            crate::platform::create_private_dir(p.parent().expect("in a folder"))
                .map_err(|e| format!("{}: {e}", p.parent().expect("in a folder").display()))?;
            write_whole(&p, &serde_json::to_vec(&Focus { compartment: c.clone(), at: now, by: by.into(), until: now + for_secs }).map_err(|e| e.to_string())?)?;
        }
        None => {
            let _ = fs::remove_file(&p);
        }
    }
    audit::append(
        root,
        &json!({ "tool": "cpt focus", "access": "intake", "event": "focus", "allowed": true, "compartment": to, "by": by,
                                 "until": to.map(|_| now + for_secs) }),
    )
    .map(|_| ())
}

/// Reads through the compartment's own sign-ins: the connectors their vendors host, as each
/// agent's adapter says (see [`crate::hosted`]).
pub struct SignIns;

impl Reader for SignIns {
    fn capture(&self, s: &Source) -> Result<Capture, String> {
        capture_here(s.device.as_deref().unwrap_or_default(), s.input.as_deref(), s.seconds.unwrap_or(10))
    }

    fn read(&self, c: &Compartment, s: &Source) -> Result<Value, String> {
        let from = s.from.as_deref().unwrap_or_default();
        let tool = s.tool.as_deref().unwrap_or_default();
        let args = serde_json::to_value(&s.args.0).map_err(|e| e.to_string())?;
        let (llm, adapter, h) = s.sign_in().ok_or("not a source cpt reads")?;
        if !c.label.allow.contains(&llm) {
            return Err(format!("the label allows '{from}' but not '{llm}', the sign-in it is read through"));
        }
        let state = cpt_client::env::state_dir().ok_or("HOME is not set")?;
        let connector = from.strip_prefix(&format!("{}:", h.kind)).unwrap_or_default();
        let mut u = crate::hosted::Use::open(adapter, &state, &c.id)?;
        let crate::hosted::Answer::Found { connector, tool: t } = u.run(&crate::hosted::Op::Find { connector: connector.into(), tool: tool.into() })? else {
            return Err("the sign-in answered something else than the tool".into());
        };
        if !t.read_only {
            return Err(format!("cpt cannot tell that '{tool}' only reads ({} is how it can): intake only reads", h.read_only_by));
        }
        let crate::hosted::Answer::Called { called } = u.run(&crate::hosted::Op::Call { connector, tool: t.name, args })? else {
            return Err("the sign-in answered something else than the call".into());
        };
        if called.is_error {
            return Err(format!("the connector failed: {}", called.text().chars().take(300).collect::<String>()));
        }
        answer_data(&called.structured, &called.content)
    }
}

/// The data of a tool's answer: its structured content, else its text read as JSON.
fn answer_data(structured: &Value, content: &Value) -> Result<Value, String> {
    if !structured.is_null() {
        return Ok(structured.clone());
    }
    let t = crate::hosted::text_of(content);
    // What came instead is said (its start only): an agent's note that the answer was too
    // large, say, tells the person to ask for less (a smaller page) in the source's args.
    serde_json::from_str(t.trim()).map_err(|_| {
        let start: String = t.trim().chars().take(160).collect();
        format!("the answer is neither structured nor JSON text: intake cannot find items in it (it begins: {start:?})")
    })
}

/// Hold the intake lock for one poll: two polls (a watcher and a schedule) never work on
/// the same ledgers at once. `None`: another holds it.
pub fn lock(state: &Path) -> Result<Option<crate::platform::Locked>, String> {
    let dir = state.join("intake");
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    crate::platform::try_lock_file(&dir.join(".lock"))
}

/// [`lock`], waiting for it.
pub fn lock_wait(state: &Path) -> Result<crate::platform::Locked, String> {
    let dir = state.join("intake");
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let f = crate::platform::lock_file(&dir.join(".lock"))?;
    Ok(f)
}

/// One item that landed in a compartment.
pub(crate) struct Landed {
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) works: Vec<String>,
}

/// Why `body`, about to land at `rel` in `to`'s inbox from another compartment, does not go
/// there now, if it does not: a filter of `to` refuses or holds it at `intake`. Asked before
/// it lands: what a filter keeps back is not put in the receiver's folder.
pub(crate) fn stops_at(root: &Path, state: &Path, to: &CompartmentId, body: &[u8], rel: &str) -> Result<Option<String>, String> {
    // Not knowing the filters is no pass: the item stays where it is.
    let config = cpt_client::env::config_dir().ok_or("HOME is not set: the filters cannot be read")?;
    // The same question [`crate::filter::item`] asks once it has landed: asked once.
    Ok(crate::filter::stops(&crate::filter::check(root, &config, state, to, "intake", body, json!({ "path": rel }))?))
}

/// Put an item where it belongs (`inbox/<source>/<sid>.json` of `to`) and open its works.
#[allow(clippy::too_many_arguments)]
fn land(ctx: &Ctx, to: &Compartment, source: &str, id: &str, hash: &str, bytes: Option<&[u8]>, rel: &str, by: &str) -> Result<Landed, String> {
    land_with(ctx, to, source, id, hash, bytes, rel, by, true)
}

/// [`land`]; `open`: open the recipes' works too (not while a classifier decides whose
/// the item is).
#[allow(clippy::too_many_arguments)]
pub(crate) fn land_with(
    ctx: &Ctx,
    to: &Compartment,
    source: &str,
    id: &str,
    hash: &str,
    bytes: Option<&[u8]>,
    rel: &str,
    by: &str,
    open: bool,
) -> Result<Landed, String> {
    let path = to.dir.join(rel);
    if let Some(b) = bytes {
        let folder = path.parent().expect("in a folder");
        // Only real folders on the way: a link would put it in another place.
        for d in [to.dir.join(crate::life::INBOX), folder.to_path_buf()] {
            if fs::symlink_metadata(&d).is_ok_and(|m| !m.is_dir()) {
                return Err(format!("{} is not a plain folder", d.display()));
            }
        }
        fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        write_whole(&path, b)?;
    }
    // A calendar's events: proposals for the agenda (what cannot be read is said in the
    // audit log; the item still lands).
    if let Some(m) = to.label.intake.get(source).and_then(|s| s.agenda.as_ref()) {
        if let Err(e) = crate::agenda_in::propose(ctx.root, ctx.state, &to.id, &to.dir, source, id, bytes, rel, m, ctx.now) {
            crate::audit::append(
                ctx.root,
                &serde_json::json!({ "tool": "cpt intake", "access": crate::agenda_in::ACCESS, "allowed": false, "event": "agenda-unreadable",
                                     "compartment": to.id.as_str(), "source": source, "path": rel, "error": error_class(&e) }),
            )?;
        }
    }
    // What it is, looked at once it is here (recorded; enforced where an agent would read
    // it and where a write would rest on it).
    if let Some(config) = cpt_client::env::config_dir() {
        let _ = crate::filter::item(ctx.root, &config, ctx.state, &to.id, &to.dir, rel);
    }
    let mut done = Works::load(ctx.state, &to.id, source)?;
    let s = sid(id);
    let mut works = Vec::new();
    for (name, r) in to.label.recipe.iter().filter(|(_, r)| open && r.on.iter().any(|o| o == source)) {
        let key = format!("{name}@{}:{source}:{s}:{hash}", r.version);
        if done.of(&key).is_some() {
            continue;
        }
        let fill = |t: &str| t.replace("{source}", source).replace("{sid}", &s).replace("{path}", rel);
        let mut criteria: Vec<Criterion> = r.artifact.iter().map(|a| Criterion::Artifact(to.dir.join(fill(a)))).collect();
        criteria.extend(r.ask.iter().map(|q| Criterion::Ask(fill(q))));
        let place = Place { compartment: to.id.clone(), dir: to.dir.clone(), root: ctx.root.to_path_buf() };
        let from = work::FromRecipe {
            recipe: format!("{name}@{}", r.version),
            recipe_sha256: Some(crate::process_evidence::recipe_hash(r)?),
            run: r.run.clone(),
            rounds: r.rounds,
            review: r.review.clone(),
            orchestrate: r.orchestrate.clone(),
            item: Some(rel.to_owned()),
            item_sha256: Some(hash.to_owned()),
        };
        let w = work::open_from(&place, &fill(&r.goal), criteria, by, Some(&from))?;
        done.add(key, w.clone());
        // Saved at once: a crash after this opens no second work for it.
        done.save(ctx.state, &to.id, source)?;
        works.push(w);
    }
    Ok(Landed { path: rel.to_owned(), sha256: hash.to_owned(), works })
}

/// Open the work of `to`'s recipe `recipe` for the item at `rel` (of `source`), filling
/// `{path}`, `{source}`, `{sid}` and the pairs of `extra` in its goal and asks. Used by
/// matters entering a state that opens a work.
pub(crate) fn open_recipe_work(
    root: &Path,
    to: &Compartment,
    recipe: &str,
    source: &str,
    rel: &str,
    extra: &[(String, String)],
    by: &str,
) -> Result<String, String> {
    let r = to.label.recipe.get(recipe).ok_or_else(|| format!("{} has no recipe '{recipe}'", to.id))?;
    let s = Path::new(rel).file_stem().and_then(|s| s.to_str()).map(sid).unwrap_or_default();
    let fill = |t: &str| {
        let mut t = t.replace("{source}", source).replace("{sid}", &s).replace("{path}", rel);
        for (k, v) in extra {
            t = t.replace(k, v);
        }
        t
    };
    let mut criteria: Vec<Criterion> = r.artifact.iter().map(|a| Criterion::Artifact(to.dir.join(fill(a)))).collect();
    criteria.extend(r.ask.iter().map(|q| Criterion::Ask(fill(q))));
    let place = Place { compartment: to.id.clone(), dir: to.dir.clone(), root: root.to_path_buf() };
    let from = work::FromRecipe {
        recipe: format!("{recipe}@{}", r.version),
        recipe_sha256: Some(crate::process_evidence::recipe_hash(r)?),
        run: r.run.clone(),
        rounds: r.rounds,
        review: r.review.clone(),
        orchestrate: r.orchestrate.clone(),
        item: Some(rel.to_owned()),
        item_sha256: None,
    };
    work::open_from(&place, &fill(&r.goal), criteria, by, Some(&from))
}

/// [`open_recipe_work`] for tests outside the crate: open recipe `recipe`'s work for item
/// `rel` of `source`.
#[doc(hidden)]
pub fn open_for_test(root: &Path, to: &Compartment, recipe: &str, source: &str, rel: &str) -> Result<String, String> {
    open_recipe_work(root, to, recipe, source, rel, &[], "person:test")
}

/// What one source's poll did.
#[derive(Debug, Default, Serialize)]
pub struct Outcome {
    pub compartment: String,
    pub source: String,
    pub kind: Option<Kind>,
    pub ran: bool,
    pub ok: bool,
    pub items: usize,
    pub new: usize,
    pub changed: usize,
    pub baseline: usize,
    pub no_id: usize,
    pub landed: usize,
    pub routed: BTreeMap<String, usize>,
    pub refused_routes: BTreeMap<String, usize>,
    /// Items a route sent to a compartment whose filter keeps them back: they wait here
    /// (`cpt intake dispatch` lists them) until a person lets them through.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub held_routes: BTreeMap<String, usize>,
    pub ambiguous: usize,
    /// Items that failed to land this time (they are tried again), and those set aside
    /// after failing [`TRIES`] times.
    pub failed: usize,
    pub set_aside: usize,
    /// Items no rule decided, left for the classifier.
    pub to_classify: usize,
    /// Dropped files not taken: their names have control characters or are too long.
    pub refused_names: usize,
    /// handover: bundles (or loose files) that did not match a manifest and stayed out.
    pub refused_bundles: usize,
    pub works: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The poll went on, but its line could not be added to the audit log: why. What landed
    /// is in the folders and the source's ledger; the log has no line for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unrecorded: Option<String>,
}

/// Take in what is in one drop source of `id` now, as [`poll`] does for all of them.
pub(crate) fn poll_drop(ctx: &Ctx, id: &CompartmentId, source: &str) -> Result<Outcome, String> {
    let today = crate::clock::today(ctx.root)?;
    let all = compartments(ctx.root)?;
    let c = all.iter().find(|c| &c.id == id && c.label.phase(&today).open()).ok_or_else(|| format!("no active compartment '{id}' to poll"))?;
    let s = c.label.intake.get(source).filter(|s| s.kind == Kind::Drop).ok_or_else(|| format!("'{id}' has no drop source {source}"))?;
    let o = drop_scan(ctx, &all, c, source, s);
    match &o.error {
        Some(e) => Err(e.clone()),
        None => Ok(o),
    }
}

/// Read every source that is due (all with `force`), land what is new or changed, open
/// the recipes' works. Each source's errors are its own: the others still run.
pub fn poll(ctx: &Ctx, only: Option<&CompartmentId>, reader: &dyn Reader) -> Result<Vec<Outcome>, String> {
    let all = compartments(ctx.root)?;
    let today = crate::clock::today(ctx.root)?;
    let mut out = Vec::new();
    if let Some(id) = only {
        if !all.iter().any(|c| &c.id == id) {
            return Err(format!("no active compartment '{id}' to poll"));
        }
    }
    // A compartment past its until takes nothing in (see crate::expiry).
    for c in all.iter().filter(|c| only.is_none_or(|o| o == &c.id) && c.label.phase(&today).open()) {
        for (name, s) in &c.label.intake {
            let o = match s.kind {
                Kind::Pull => pull(ctx, &all, c, name, s, reader),
                Kind::Drop => drop_scan(ctx, &all, c, name, s),
                // Captured on a poll only when the label says how often; else when asked
                // for (cpt device capture).
                Kind::Device if s.every.is_none() => continue,
                Kind::Device => device_poll(ctx, &all, c, name, s, reader, false),
                Kind::Routed => continue,
            };
            out.push(o);
        }
    }
    Ok(out)
}

fn pull(ctx: &Ctx, all: &[Compartment], c: &Compartment, name: &str, s: &Source, reader: &dyn Reader) -> Outcome {
    let mut o = Outcome { compartment: c.id.to_string(), source: name.to_owned(), kind: Some(Kind::Pull), ..Outcome::default() };
    let mut ledger = match Ledger::load(ctx.state, &c.id, name) {
        Ok(l) => l,
        Err(e) => {
            o.ran = true;
            o.error = Some(format!("its record cannot be read: {e}"));
            record(ctx, c, name, Kind::Pull, &mut o, &[]);
            return o;
        }
    };
    let every = s.every_secs();
    if !ctx.force && ledger.next_due(every) > ctx.now {
        o.ok = true;
        return o;
    }
    o.ran = true;
    let first = ledger.last_success.is_none();
    ledger.last_poll = Some(ctx.now);
    ledger.polls += 1;
    let mut landed: Vec<(String, Landed)> = Vec::new();
    let mut item_error: Option<String> = None;
    let r = (|| -> Result<(), String> {
        let answer = reader.read(c, s)?;
        let (items, no_id) = items_of(&answer, s.items.as_deref().unwrap_or_default(), s.id.as_deref().unwrap_or_default())?;
        o.items = items.len();
        o.no_id = no_id;
        for (id, item) in items {
            let body = serde_json::to_vec_pretty(&item).map_err(|e| e.to_string())?;
            if body.len() > ITEM_BYTES {
                continue;
            }
            let hash = sha256_hex(&body);
            match ledger.seen_hash(&id) {
                Some(h) if h == hash => continue,
                Some(_) => o.changed += 1,
                None => o.new += 1,
            }
            if first && s.first() == First::Baseline {
                o.baseline += 1;
                ledger.see(&id, &hash);
                continue;
            }
            let rel_for = |source: &str| format!("{}/{source}/{}.json", crate::life::INBOX, sid(&id));
            let routed = route_of(&s.route, &item);
            // No rule decided it: the classifier will say whose it is (it stays here, with
            // no work opened, until then).
            let classify = matches!(routed, Ok(None)) && s.classify.is_some() && !crate::classify::candidates(all, &c.id, name).is_empty();
            let by = format!("intake:{}/{name}", c.id);
            let (mut to, mut to_source) = destination(all, c, name, routed, &mut o);
            // A filter of the receiver keeps it back: it waits here, with no work opened,
            // as an item no rule decided does.
            let mut held_for = None;
            if to.id != c.id {
                if stops_at(ctx.root, ctx.state, &to.id, &body, &rel_for(&to_source))?.is_some() {
                    *o.held_routes.entry(to.id.to_string()).or_default() += 1;
                    held_for = Some(to.id.clone());
                    (to, to_source) = (c, name.to_owned());
                } else {
                    *o.routed.entry(to.id.to_string()).or_default() += 1;
                }
            }
            let landed_now = land_with(ctx, to, &to_source, &id, &hash, Some(&body), &rel_for(&to_source), &by, !classify && held_for.is_none());
            if landed_now.is_ok() {
                if let Some(for_) = &held_for {
                    crate::classify::hold(ctx.root, ctx.state, &c.id, name, &id, &hash, &rel_for(name), for_, &by, ctx.now)?;
                } else if classify {
                    crate::classify::wait(ctx.root, ctx.state, &c.id, name, &id, &hash, &rel_for(name), ctx.now)?;
                    o.to_classify += 1;
                }
            }
            match landed_now {
                Ok(l) => {
                    o.landed += 1;
                    o.works.extend(l.works.iter().map(|w| format!("{}:{w}", to.id)));
                    landed.push((format!("{}/{to_source}", to.id), l));
                    ledger.see(&id, &hash);
                }
                Err(e) => {
                    o.failed += 1;
                    o.set_aside += usize::from(ledger.failed(&id, &hash));
                    item_error.get_or_insert(e);
                }
            }
        }
        match item_error {
            Some(e) => Err(format!("{} item(s) did not land ({} set aside after {TRIES} tries); the first: {e}", o.failed, o.set_aside)),
            None => Ok(()),
        }
    })();
    match r {
        Ok(()) => {
            o.ok = true;
            ledger.failures = 0;
            ledger.last_error = None;
            ledger.last_success = Some(ctx.now);
        }
        Err(e) => {
            ledger.failures += 1;
            ledger.last_error = Some(e.chars().take(300).collect());
            o.error = Some(e);
        }
    }
    if let Err(e) = ledger.save(ctx.state, &c.id, name) {
        o.ok = false;
        o.error = Some(e);
    }
    record(ctx, c, name, Kind::Pull, &mut o, &landed);
    o
}

/// Only a routed source in an active destination can accept this input.
pub fn receiver<'a>(all: &'a [Compartment], target: &CompartmentId, owner: &CompartmentId, source: &str) -> Option<(&'a Compartment, &'a str)> {
    let to = all.iter().find(|x| &x.id == target)?;
    let from = format!("{owner}/{source}");
    to.label.intake.iter().find(|(_, s)| s.kind == Kind::Routed && s.from.as_deref() == Some(from.as_str())).map(|(name, _)| (to, name.as_str()))
}

/// Where an item goes, given what its routes say: the receiver must accept it (a routed
/// source of its label names this one), else it stays with its source.
fn destination<'a>(
    all: &'a [Compartment],
    c: &'a Compartment,
    name: &str,
    routed: Result<Option<CompartmentId>, Vec<CompartmentId>>,
    o: &mut Outcome,
) -> (&'a Compartment, String) {
    match routed {
        Ok(None) => (c, name.to_owned()),
        Err(_) => {
            o.ambiguous += 1;
            (c, name.to_owned())
        }
        Ok(Some(t)) => {
            match receiver(all, &t, &c.id, name) {
                Some((x, n)) => (x, n.to_owned()),
                None => {
                    // Not accepted (or not active): it stays with its source.
                    *o.refused_routes.entry(t.to_string()).or_default() += 1;
                    (c, name.to_owned())
                }
            }
        }
    }
}

/// Capture a device of the personal compartment, and land it where it belongs: a window
/// goes to the compartment the person's focus or routes name (both must agree), the whole
/// screen stays.
/// `asked`: a person asked for this capture now (`cpt device capture`), knowing what is in
/// front; else it is a periodic one, which the focus alone does not route.
fn device_poll(ctx: &Ctx, all: &[Compartment], c: &Compartment, name: &str, s: &Source, reader: &dyn Reader, asked: bool) -> Outcome {
    let mut o = Outcome { compartment: c.id.to_string(), source: name.to_owned(), kind: Some(Kind::Device), ..Outcome::default() };
    let mut ledger = match Ledger::load(ctx.state, &c.id, name) {
        Ok(l) => l,
        Err(e) => {
            o.ran = true;
            o.error = Some(format!("its record cannot be read: {e}"));
            record(ctx, c, name, Kind::Device, &mut o, &[]);
            return o;
        }
    };
    if !ctx.force && ledger.next_due(s.every_secs()) > ctx.now {
        o.ok = true;
        return o;
    }
    o.ran = true;
    ledger.last_poll = Some(ctx.now);
    ledger.polls += 1;
    let mut landed: Vec<(String, Landed)> = Vec::new();
    let r = (|| -> Result<(), String> {
        let personal = all.iter().filter(|x| x.label.personal).count();
        if personal > 1 {
            return Err(format!("{personal} compartments say personal = true: the devices are one person's, so one compartment collects them"));
        }
        let device = s.device.as_deref().unwrap_or_default();
        if manual_device(device) && !asked {
            return Err(format!("a {device} records only when asked for (cpt device capture)"));
        }
        let _camera_lock =
            if device == "camera" { Some(crate::device::lock_with(ctx.state, "camera", &format!("{} (cpt device capture {name})", c.id))?) } else { None };
        let cap = reader.capture(s)?;
        o.items = 1;
        o.new = 1;
        let hash = sha256_hex(&cap.bytes);
        // Two captures in one second are two items.
        // Keep short names recognizable and reserve room for the nonce in sid().
        let nonce = cpt_client::random_hex(12)?;
        let id = if name.len() <= 5 { format!("{name}-{}-{nonce}", ctx.now) } else { format!("{nonce}-{}-{name}", ctx.now) };
        let focus = device_uses_focus(s).then(|| focus(ctx.state, ctx.root, ctx.now)).flatten();
        let meta = json!({
            "device": device, "at": ctx.now, "sha256": hash,
            "app": cap.window.as_ref().map(|w| w.app.clone()), "title": cap.window.as_ref().map(|w| w.title.clone()),
            "focus": focus.as_ref().map(|f| f.compartment.to_string()),
            "seconds": (cap.ext == "wav").then(|| s.seconds.unwrap_or(10)),
        });
        // Routes and focus each name a compartment; two different ones: it stays.
        // A periodic capture needs a route that agrees: the focus alone does not know what
        // window happens to be in front then.
        let routed = match (device, route_of(&s.route, &meta), focus.map(|f| f.compartment)) {
            ("screen", _, _) => Ok(None),
            (_, Err(many), _) => Err(many),
            (_, Ok(None), _) if !asked => Ok(None),
            (_, Ok(None), f) => Ok(f),
            (_, Ok(Some(r)), None) => Ok(Some(r)),
            (_, Ok(Some(r)), Some(f)) if r == f => Ok(Some(r)),
            (_, Ok(Some(r)), Some(f)) => Err(vec![r, f]),
        };
        let (to, to_source) = destination(all, c, name, routed, &mut o);
        if to.id != c.id {
            *o.routed.entry(to.id.to_string()).or_default() += 1;
        }
        let base = format!("{}/{to_source}/{}", crate::life::INBOX, sid(&id));
        let rel = format!("{base}.{}", cap.ext);
        // What the system said of it, beside it: what the window was, for whoever reads it.
        let side = to.dir.join(format!("{base}.json"));
        let l = land(ctx, to, &to_source, &id, &hash, Some(&cap.bytes), &rel, &format!("intake:{}/{name}", c.id))?;
        write_whole(&side, &serde_json::to_vec_pretty(&meta).map_err(|e| e.to_string())?)?;
        o.landed += 1;
        o.works.extend(l.works.iter().map(|w| format!("{}:{w}", to.id)));
        landed.push((format!("{}/{to_source}", to.id), l));
        ledger.see(&id, &hash);
        Ok(())
    })();
    match r {
        Ok(()) => {
            o.ok = true;
            ledger.failures = 0;
            ledger.last_error = None;
            ledger.last_success = Some(ctx.now);
        }
        Err(e) => {
            ledger.failures += 1;
            ledger.last_error = Some(e.chars().take(300).collect());
            o.error = Some(e);
        }
    }
    if let Err(e) = ledger.save(ctx.state, &c.id, name) {
        o.ok = false;
        o.error = Some(e);
    }
    record(ctx, c, name, Kind::Device, &mut o, &landed);
    o
}

/// Capture one device source now (`cpt device capture`): a person's ask.
pub fn capture_now(ctx: &Ctx, source: &str, reader: &dyn Reader) -> Result<Outcome, String> {
    let all = compartments(ctx.root)?;
    let c = all.iter().find(|c| c.label.personal).ok_or("no compartment says personal = true: the devices' captures are collected there")?;
    let s = c.label.intake.get(source).filter(|s| s.kind == Kind::Device).ok_or_else(|| format!("'{}' has no device source '{source}'", c.id))?;
    let forced = Ctx { force: true, ..*ctx };
    Ok(device_poll(&forced, &all, c, source, s, reader, true))
}

/// The most files a drop folder holds.
pub const DROP_FILES: usize = 20_000;
/// The longest name (its path under the drop folder) taken: it goes into goals as `{path}`.
pub const DROP_NAME_CHARS: usize = 150;

/// Whether a dropped file's name may go into a goal: no control characters (a new line
/// would start an instruction of its own), not too long.
pub fn drop_name_ok(rel: &str) -> bool {
    !rel.is_empty() && rel.chars().count() <= DROP_NAME_CHARS && !rel.chars().any(crate::name::control)
}

fn drop_scan(ctx: &Ctx, all: &[Compartment], c: &Compartment, name: &str, s: &Source) -> Outcome {
    let mut o = Outcome { compartment: c.id.to_string(), source: name.to_owned(), kind: Some(Kind::Drop), ran: true, ..Outcome::default() };
    let folder = c.dir.join(crate::life::INBOX).join(name);
    let routing = !s.route.is_empty() || s.classify.is_some();
    let mut landed = Vec::new();
    let mut item_error: Option<String> = None;
    let r = (|| -> Result<(), String> {
        if routing {
            let personal = all.iter().filter(|x| x.label.personal).count();
            if personal > 1 {
                return Err(format!("{personal} compartments say personal = true: the personal inbox is one person's, so one compartment collects it"));
            }
        }
        let mut ledger = Ledger::load(ctx.state, &c.id, name)?;
        // The folder the person drops into: there from the first poll on.
        if !folder.exists() && fs::symlink_metadata(c.dir.join(crate::life::INBOX)).map_or(true, |m| m.is_dir()) {
            fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        let mut files = crate::life::plain_files(&folder, 4);
        if files.len() > DROP_FILES {
            return Err(format!("{} holds more than {DROP_FILES} files: move the done ones out", folder.display()));
        }
        files.sort();
        // Handed-over bundles: each top folder checked against its manifest, once a poll.
        let mut bundles: BTreeMap<String, Result<String, String>> = BTreeMap::new();
        if s.handover {
            for f in &files {
                let Some((top, _)) = f.split_once('/') else { continue };
                if !bundles.contains_key(top) {
                    let v = crate::handover::verify(&folder.join(top), None)?;
                    bundles.insert(
                        top.to_owned(),
                        match (v.ok, v.id) {
                            (true, Some(id)) => Ok(id),
                            (_, _) => Err(format!("{}; {}", v.manifest_sha256.unwrap_or_default(), v.problems.join("; "))),
                        },
                    );
                }
            }
            for (top, why) in bundles.iter().filter_map(|(t, b)| b.as_ref().err().map(|w| (t, w))) {
                o.refused_bundles += 1;
                let sha = why.split(';').next().unwrap_or_default();
                let subject = format!("handover:refused:{}:{name}:{top}:{sha}", c.id);
                if !crate::queue::asked(ctx.root, ctx.state, &subject)? {
                    let title = format!("A bundle dropped in {}/{name}/{top} does not match its manifest and stays out:{}", c.id, &why[sha.len() + 1..]);
                    crate::queue::put_referenced(
                        Some(ctx.root),
                        ctx.state,
                        &c.id,
                        crate::queue::Kind::Inform,
                        &title,
                        &[],
                        "cpt",
                        false,
                        false,
                        ctx.now,
                        Some(&subject),
                        true,
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
        }
        let baseline = ledger.last_success.is_none() && s.first() == First::Baseline;
        let seen_map: std::collections::HashMap<String, String> = ledger.seen.iter().cloned().collect();
        let mut present: Vec<(String, String)> = Vec::new();
        for rel in files {
            if !drop_name_ok(&rel) {
                o.refused_names += 1;
                continue;
            }
            // From a handed-over bundle: only what its manifest names, from where it says.
            let mut from_bundle = None;
            if s.handover {
                match rel.split_once('/').map(|(top, rest)| (bundles.get(top), rest)) {
                    Some((Some(Ok(id)), rest)) if rest != crate::handover::MANIFEST => from_bundle = Some(format!("handover:{id}")),
                    Some((Some(Ok(_)), _)) => continue,
                    Some((Some(Err(_)), _)) => continue,
                    _ => {
                        o.refused_bundles += 1;
                        continue;
                    }
                }
            }
            let p = folder.join(&rel);
            let Ok(m) = fs::symlink_metadata(&p) else { continue };
            if !m.is_file() || m.len() > DROP_BYTES {
                continue;
            }
            // A replacement can preserve both size and mtime. Only the content
            // hash tells us whether this version has already landed.
            let bytes = match cpt_client::files::read_file_at_most(&p, DROP_BYTES) {
                Ok(b) => b,
                Err(e) => {
                    o.failed += 1;
                    item_error.get_or_insert(format!("{e}"));
                    continue;
                }
            };
            let hash = sha256_hex(&bytes);
            o.items += 1;
            match seen_map.get(&rel).map(String::as_str) {
                Some(h) if h == hash => {
                    present.push((rel, hash));
                    continue;
                }
                Some(_) => o.changed += 1,
                None => o.new += 1,
            }
            if baseline {
                o.baseline += 1;
                present.push((rel, hash));
                continue;
            }
            let rel_path = format!("{}/{name}/{rel}", crate::life::INBOX);
            let by = from_bundle.unwrap_or_else(|| format!("intake:{}/{name}", c.id));
            if !routing {
                match land(ctx, c, name, &rel, &hash, None, &rel_path, &by) {
                    Ok(l) => {
                        o.landed += 1;
                        o.works.extend(l.works.iter().map(|w| format!("{}:{w}", c.id)));
                        landed.push((format!("{}/{name}", c.id), l));
                        present.push((rel, hash));
                    }
                    Err(e) => {
                        o.failed += 1;
                        if ledger.failed(&rel, &hash) {
                            o.set_aside += 1;
                            present.push((rel, hash));
                        }
                        item_error.get_or_insert(e);
                    }
                }
                continue;
            }
            let item_val = drop_route_value(&rel, &bytes);
            let routed = route_of(&s.route, &item_val);
            let classify = matches!(routed, Ok(None)) && s.classify.is_some() && !crate::classify::candidates(all, &c.id, name).is_empty();
            let (mut to, mut to_source) = destination(all, c, name, routed, &mut o);
            let mut held_for = None;
            let mut dest_rel = rel_path.clone();
            if to.id != c.id {
                dest_rel = routed_rel(&to_source, &rel, &rel_path);
                if stops_at(ctx.root, ctx.state, &to.id, &bytes, &dest_rel)?.is_some() {
                    *o.held_routes.entry(to.id.to_string()).or_default() += 1;
                    held_for = Some(to.id.clone());
                    (to, to_source) = (c, name.to_owned());
                    dest_rel = rel_path.clone();
                } else {
                    *o.routed.entry(to.id.to_string()).or_default() += 1;
                }
            }
            let landed_bytes = (to.id != c.id).then_some(bytes.as_slice());
            let landed_now = land_with(ctx, to, &to_source, &rel, &hash, landed_bytes, &dest_rel, &by, !classify && held_for.is_none());
            if landed_now.is_ok() && to.id == c.id {
                if let Some(for_) = &held_for {
                    crate::classify::hold(ctx.root, ctx.state, &c.id, name, &rel, &hash, &rel_path, for_, &by, ctx.now)?;
                } else if classify {
                    crate::classify::wait(ctx.root, ctx.state, &c.id, name, &rel, &hash, &rel_path, ctx.now)?;
                    o.to_classify += 1;
                }
            }
            match landed_now {
                Ok(l) => {
                    o.landed += 1;
                    o.works.extend(l.works.iter().map(|w| format!("{}:{w}", to.id)));
                    landed.push((format!("{}/{to_source}", to.id), l));
                    if to.id != c.id {
                        if let Err(e) = fs::remove_file(&p) {
                            o.failed += 1;
                            item_error.get_or_insert(format!("{}: {e}", p.display()));
                            present.push((rel, hash));
                        }
                    } else {
                        present.push((rel, hash));
                    }
                }
                Err(e) => {
                    o.failed += 1;
                    if ledger.failed(&rel, &hash) {
                        o.set_aside += 1;
                        present.push((rel, hash));
                    }
                    item_error.get_or_insert(e);
                }
            }
        }
        // What is remembered is what is there: a file moved out is forgotten, and none is
        // forgotten while it is there (it would land again).
        ledger.seen = present;
        ledger.last_poll = Some(ctx.now);
        ledger.polls += 1;
        match &item_error {
            None => {
                ledger.last_success = Some(ctx.now);
                ledger.failures = 0;
                ledger.last_error = None;
            }
            Some(e) => {
                ledger.failures += 1;
                ledger.last_error = Some(e.chars().take(300).collect());
            }
        }
        ledger.save(ctx.state, &c.id, name)?;
        match item_error.take() {
            Some(e) => Err(format!("{} file(s) did not land ({} set aside after {TRIES} tries); the first: {e}", o.failed, o.set_aside)),
            None => Ok(()),
        }
    })();
    match r {
        Ok(()) => o.ok = true,
        Err(e) => o.error = Some(e),
    }
    if o.landed > 0 || o.error.is_some() || o.refused_names > 0 || o.refused_bundles > 0 {
        record(ctx, c, name, Kind::Drop, &mut o, &landed);
    }
    o
}

/// One audit line for the source's poll, and one for each compartment items were routed
/// to (its own record of what came in). Places and hashes, never the items' text.
/// What of an error the audit log keeps: its first words, never what a tool answered (an
/// error can quote an item). The whole of it stays in the source's ledger.
pub fn error_class(e: &str) -> String {
    let head = e.split([':', '\n']).next().unwrap_or_default();
    head.chars().take(80).collect()
}

/// One poll in the audit log. `kind` says how the items came: `pull` is cpt's own reading
/// through a connector (what [`pulled_as`] counts), `drop` a file someone put in the folder.
///
/// A line that cannot be written does not undo the poll (the items are in the folders
/// already): it is said on standard error and in the outcome (`unrecorded`).
fn record(ctx: &Ctx, c: &Compartment, name: &str, kind: Kind, o: &mut Outcome, landed: &[(String, Landed)]) {
    let mut by_place: BTreeMap<&str, Vec<&Landed>> = BTreeMap::new();
    for (place, l) in landed {
        by_place.entry(place.as_str()).or_default().push(l);
    }
    let rows = |ls: &[&Landed]| -> Vec<Value> { ls.iter().take(100).map(|l| json!({ "path": l.path, "sha256": l.sha256, "works": l.works })).collect() };
    let own = format!("{}/{name}", c.id);
    let mut unrecorded = Vec::new();
    let polled = audit::append(
        ctx.root,
        &json!({ "tool": "cpt intake", "access": "intake", "event": "poll", "compartment": c.id, "source": name, "kind": kind,
                 "allowed": o.ok, "items": o.items, "new": o.new, "changed": o.changed, "baseline": o.baseline,
                 "routed": o.routed, "refused_routes": o.refused_routes, "held_routes": o.held_routes, "ambiguous": o.ambiguous,
                 "failed": o.failed, "set_aside": o.set_aside, "refused_names": o.refused_names, "refused_bundles": o.refused_bundles,
                 "landed": rows(by_place.get(own.as_str()).map(Vec::as_slice).unwrap_or_default()), "error": o.error.as_deref().map(error_class) }),
    );
    unrecorded.extend(polled.err());
    for (place, ls) in by_place.iter().filter(|(p, _)| **p != own) {
        let (to, source) = place.split_once('/').unwrap_or((place, ""));
        let routed = audit::append(
            ctx.root,
            &json!({ "tool": "cpt intake", "access": "intake", "event": "routed", "compartment": to, "source": source, "kind": kind,
                     "allowed": true, "from": own, "landed": rows(ls) }),
        );
        unrecorded.extend(routed.err());
    }
    // One reason is enough: they fail for the same cause.
    if let Some(e) = unrecorded.into_iter().next() {
        crate::diag::CPT.compartment(c.id.as_str()).warn("intake.audit", format!("intake {own}: the poll is not in the audit log: {e}"));
        o.unrecorded = Some(e.message);
    }
}

/// The sources of compartment `c` through which cpt itself read content with one of these
/// SHA-256 (`sha256s`): a pull poll that landed it there (or routed it there by a rule), or a
/// dispatch that sent there what a pull poll had read. A file someone put in a folder is not
/// among them, whatever it says; the same bytes as an item cpt read are that item.
/// From the audit log alone: a poll records its first 100 items, and a pruned log none.
pub fn pulled_as(root: &Path, c: &CompartmentId, sha256s: &[&str]) -> Result<std::collections::BTreeSet<String>, String> {
    use std::collections::{BTreeSet, HashMap, HashSet};
    let mut out = BTreeSet::new();
    let mut polls: HashMap<(String, String), HashSet<String>> = HashMap::new();
    let mut classified: Vec<(String, String, String, String)> = Vec::new();
    audit::each(root, &mut |l| {
        if l["access"] != "intake" {
            return Ok(true);
        }
        let ev = l["event"].as_str();
        if matches!(ev, Some("poll" | "routed")) && l["kind"] == "pull" {
            let matching_hashes = |rows: &[Value]| -> Vec<String> {
                rows.iter().filter_map(|r| r["sha256"].as_str().filter(|h| sha256s.contains(h)).map(str::to_owned)).collect()
            };
            let matched = l["landed"].as_array().map(|rows| matching_hashes(rows)).unwrap_or_default();
            if !matched.is_empty() {
                if l["compartment"] == c.as_str() {
                    out.extend(l["source"].as_str().map(str::to_owned));
                }
                if ev == Some("poll") {
                    if let (Some(comp), Some(src)) = (l["compartment"].as_str(), l["source"].as_str()) {
                        polls.entry((comp.to_owned(), src.to_owned())).or_default().extend(matched);
                    }
                }
            }
        } else if ev == Some("classified") && l["sent"] == c.as_str() {
            if let (Some(h), Some(comp), Some(src), Some(to_src)) =
                (l["sha256"].as_str().filter(|h| sha256s.contains(h)), l["compartment"].as_str(), l["source"].as_str(), l["to_source"].as_str())
            {
                classified.push((comp.to_owned(), src.to_owned(), h.to_owned(), to_src.to_owned()));
            }
        }
        Ok(true)
    })?;
    // Sent on by the dispatcher: the poll that read it is the origin's.
    for (comp, src, h, to_src) in classified {
        if polls.get(&(comp, src)).is_some_and(|set| set.contains(&h)) {
            out.insert(to_src);
        }
    }
    Ok(out)
}

/// A source can accept input even when a person must start the resulting work.
pub fn recipe_modes<'a>(c: &'a Compartment, source: &str, limit: usize) -> (Vec<&'a str>, Vec<&'a str>, bool) {
    let mut recipes = Vec::new();
    let mut manual = Vec::new();
    for (name, recipe) in &c.label.recipe {
        if recipe.on.iter().any(|n| n == source) {
            if recipes.len() == limit {
                return (recipes, manual, true);
            }
            recipes.push(name.as_str());
            if recipe.run.is_none() && recipe.orchestrate.is_none() {
                manual.push(name.as_str());
            }
        }
    }
    (recipes, manual, false)
}

/// Where each source of the tree stands: armed (it can run now) or what it misses, when it
/// ran, whether it is stalled.
pub fn status(root: &Path, state: &Path, now: i64) -> Result<Vec<Value>, String> {
    let all = compartments(root)?;
    let broken = broken_labels(root);
    let mut rows: Vec<Value> = broken
        .iter()
        .map(|(dir, e)| json!({ "compartment": dir, "label_error": e, "armed": false, "missing": [format!("a label that parses: {e}")] }))
        .collect();
    let at = |t: Option<i64>| t.map(crate::clock::rfc3339);
    for c in &all {
        for (name, s) in &c.label.intake {
            let (ledger, ledger_error) = match Ledger::load(state, &c.id, name) {
                Ok(l) => (l, None),
                Err(e) => (Ledger::default(), Some(e)),
            };
            let every = s.every_secs();
            let mut missing: Vec<String> = Vec::new();
            match s.kind {
                Kind::Pull => {
                    match s.sign_in() {
                        None => missing.push(format!("a source cpt reads (from '{}')", s.from.as_deref().unwrap_or_default())),
                        Some((llm, adapter, h)) => {
                            if !c.label.allow.contains(&llm) {
                                missing.push(format!("'{llm}' in the label's allow (the sign-in '{}' is read through)", s.from.as_deref().unwrap_or_default()));
                            }
                            if crate::adapter::program_path(adapter).is_none() {
                                missing.push(format!("{} installed on this machine", adapter.describe().program));
                            }
                            if !crate::hosted::signed_in(adapter, &h, state, &c.id) {
                                missing.push(format!("a sign-in: a person runs cpt run --llm {llm} in '{}' and signs in", c.id));
                            }
                        }
                    }
                    for r in &s.route {
                        if receiver(&all, &r.to, &c.id, name).is_none() {
                            missing.push(format!(
                                "'{}' to accept its items: its label needs an [intake.<name>] with kind = \"routed\", from = \"{}/{name}\"",
                                r.to, c.id
                            ));
                        }
                    }
                }
                Kind::Device => {
                    let device = s.device.as_deref().unwrap_or_default();
                    match crate::seam::Config::load(cpt_client::env::config_dir().as_deref()).and_then(|c| c.here(device)) {
                        Ok(_) => {}
                        Err(e) => missing.push(e),
                    }
                    for r in &s.route {
                        if receiver(&all, &r.to, &c.id, name).is_none() {
                            missing.push(format!("'{}' to accept its captures: kind = \"routed\", from = \"{}/{name}\"", r.to, c.id));
                        }
                    }
                }
                Kind::Routed => {
                    let (uc, us) = s.upstream().expect("checked");
                    let feeds = all.iter().any(|x| {
                        x.id == uc
                            && x.label.intake.get(&us).is_some_and(|u| {
                                u.route.iter().any(|r| r.to == c.id)
                                    // The upstream's classifier may name this compartment too.
                                    || u.classify.is_some()
                                    || (u.kind == Kind::Device && device_uses_focus(u))
                            })
                    });
                    if let Some((_, e)) = broken.iter().find(|(d, _)| d.rsplit('/').next() == Some(uc.as_str())) {
                        missing.push(format!("'{uc}' has a label that does not parse (cpt which {uc}): {e}"));
                    } else if !feeds {
                        missing.push(format!("'{uc}' to route items here: its [intake.{us}] needs a route with to = \"{}\" (or classify = \"<role>\")", c.id));
                    }
                }
                Kind::Drop => {
                    for r in &s.route {
                        if receiver(&all, &r.to, &c.id, name).is_none() {
                            missing.push(format!(
                                "'{}' to accept its items: its label needs an [intake.<name>] with kind = \"routed\", from = \"{}/{name}\"",
                                r.to, c.id
                            ));
                        }
                    }
                }
            }
            if let Some(e) = &ledger_error {
                missing.push(format!("a readable record of the source (remove it to start over): {e}"));
            }
            let (recipes, manual, _) = recipe_modes(c, name, usize::MAX);
            let timed = s.kind == Kind::Pull || (s.kind == Kind::Device && s.every.is_some());
            let read = match (s.kind, timed) {
                (Kind::Pull, _) | (Kind::Device, true) => format!("every {}", s.every.as_deref().unwrap_or("15m")),
                (Kind::Drop, _) => "on every poll".to_owned(),
                (Kind::Routed, _) => "when its upstream is read".to_owned(),
                (Kind::Device, false) => "when a person captures (cpt device capture)".to_owned(),
            };
            let mut notes: Vec<String> = Vec::new();
            if recipes.is_empty() {
                notes.push("no local recipe: items kept here stay in inbox/; routed items use the receiver’s recipes".into());
            } else if !manual.is_empty() {
                notes.push(format!(
                    "{}: manual work; set run or orchestrate for future items, or use cpt work run --compartment {} --role <role> <id>",
                    manual.join(", "),
                    c.id
                ));
            }
            let next = timed.then(|| ledger.next_due(every));
            let (classifying, proposed) = match &s.classify {
                Some(_) => {
                    let p = crate::classify::proposals(root, state).unwrap_or_default();
                    let mine: Vec<&Value> = p.iter().filter(|r| r["item"].as_str().is_some_and(|i| i.starts_with(&format!("{}/{name}/", c.id)))).collect();
                    let n = mine.iter().filter(|r| r["proposed"].is_null()).count();
                    (Some(n), Some(mine.len() - n))
                }
                None => (None, None),
            };
            if proposed.is_some_and(|n| n > 0) {
                notes.push("the classifier's proposals wait for you: cpt intake dispatch".into());
            }
            rows.push(json!({
                "compartment": c.id, "source": name, "kind": s.kind, "from": s.from, "read": read,
                "every_seconds": timed.then_some(every), "first": s.first(),
                "drop_into": (s.kind == Kind::Drop).then(|| format!("{}/{}/{name}/", c.dir.display(), crate::life::INBOX)),
                "armed": missing.is_empty(), "missing": missing, "notes": notes, "recipes": recipes, "manual_recipes": manual,
                "routes": s.route.iter().map(|r| r.to.to_string()).collect::<Vec<_>>(),
                "last_poll": ledger.last_poll, "last_poll_at": at(ledger.last_poll),
                "last_success": ledger.last_success, "last_success_at": at(ledger.last_success), "failures": ledger.failures,
                "last_error": ledger.last_error, "seen": ledger.seen.len(), "trying_again": ledger.tries.len(),
                "works_opened": Works::load(state, &c.id, name).map(|w| w.0.len()).unwrap_or(0),
                "stalled": ledger_error.is_some() || (timed && ledger.polls > 0 && ledger.stalled(every, now)),
                "next_due": next, "next_due_at": at(next),
                "classify": s.classify, "classifying": classifying, "proposed": proposed,
                "classified": (s.kind == Kind::Routed).then_some(s.classified), "about": s.about,
            }));
        }
    }
    Ok(rows)
}

/// Whether a broken label in folder `dir` is told to the person: at most six folders below
/// the root, and in no dot folder.
fn broken_label_told(root: &Path, dir: &Path) -> bool {
    let Ok(rel) = dir.strip_prefix(root) else { return false };
    rel.components().count() <= 6 && !rel.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
}

/// The label of folder `dir`, when it has one that does not parse and the person is told of
/// it: the folder (relative to the root) and why. The one rule for a broken label.
pub(crate) fn broken_label(root: &Path, dir: &Path) -> Option<(String, String)> {
    if !broken_label_told(root, dir) || !dir.join(crate::LABEL_FILE).is_file() {
        return None;
    }
    let why = crate::label::read(dir).err()?;
    Some((dir.strip_prefix(root).unwrap_or(dir).to_string_lossy().replace('\\', "/"), why))
}

/// Folders of the tree whose label does not parse (relative to the root), with why: a
/// compartment with a broken label does none of its intake, and says so.
pub fn broken_labels(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        out.extend(broken_label(root, &dir));
        if let Ok(rd) = fs::read_dir(&dir) {
            stack.extend(
                rd.flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()) && e.file_name() != crate::audit::AUDIT_DIR)
                    .map(|e| e.path())
                    .filter(|p| broken_label_told(root, p)),
            );
        }
    }
    out.sort();
    out
}

/// How often a schedule or watcher must look so that every source is read on time: the
/// shortest `every` of the tree's pull sources (at least a minute, default 5 minutes).
pub fn tick(root: &Path) -> i64 {
    compartments(root)
        .unwrap_or_default()
        .iter()
        .flat_map(|c| {
            c.label
                .intake
                .values()
                .filter(|s| s.kind == Kind::Pull || (s.kind == Kind::Device && s.every.is_some()))
                .map(Source::every_secs)
                .collect::<Vec<_>>()
        })
        .min()
        .unwrap_or(300)
        .clamp(60, 3600)
}

/// The longest text `cpt intake put` places.
pub const PUT_BYTES: usize = 256 << 10;

/// Whether `name` may be a file placed in a drop folder by a program: letters, digits,
/// `.`, `-`, `_`; not starting with `.` (a drop source skips those: they are a writer's
/// unfinished files); at most 100 characters; ending in `.md`, `.txt` or `.json`.
pub fn put_name_ok(name: &str) -> bool {
    name.len() <= 100
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && [".md", ".txt", ".json"].iter().any(|e| name.len() > e.len() && name.ends_with(e))
}

/// A program places an item in one of a compartment's drop sources (`cpt intake put`): what
/// a person would do by putting a file in `inbox/<source>/`, through cpt, so the program
/// needs no write access to the compartment and the place is checked:
///
/// * the compartment's label has `[intake.<source>]` of kind `drop`;
/// * no hold covers the compartment (`compartment:<c>` or `all`);
/// * the name is plain (put_name_ok) and new: an item already there is never replaced;
/// * the text is at most PUT_BYTES.
///
/// The file appears whole (written under a dot name, then linked in place: a poll never
/// reads half of it, and two programs putting the same name cannot both succeed). The audit
/// line (`cpt intake`, event `put`) carries who put it and the text's sha256; the source's
/// next poll takes it as any dropped file, its recipe and filters unchanged.
pub fn put(root: &Path, state: &Path, c: &CompartmentId, source: &str, name: &str, text: &str, by: &str) -> Result<Value, String> {
    let dir = crate::run::compartments(root)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|(x, _)| x == c)
        .map(|(_, d)| d)
        .ok_or_else(|| format!("no compartment '{c}'"))?;
    let label = crate::label::read(&dir)?;
    if !label.intake.get(source).is_some_and(|s| s.kind == Kind::Drop) {
        return Err(format!("compartment '{c}' has no drop source '{source}' ([intake.{source}] kind = \"drop\" in its label)"));
    }
    if let Some(h) = crate::autonomy::held(state, &[format!("compartment:{c}")])? {
        return Err(format!("compartment '{c}' is held ({}): nothing is put in its inbox until a person unholds it", h.scope));
    }
    if !put_name_ok(name) {
        return Err(format!("{name:?}: a plain file name (letters, digits, . - _; not starting with .; at most 100 characters) ending in .md, .txt or .json"));
    }
    if text.is_empty() || text.len() > PUT_BYTES {
        return Err(format!("the text: not empty, at most {PUT_BYTES} bytes"));
    }
    let inbox = dir.join(crate::life::INBOX);
    if fs::symlink_metadata(&inbox).is_ok_and(|m| !m.is_dir()) {
        return Err(format!("{} is not a folder", inbox.display()));
    }
    let folder = inbox.join(source);
    if fs::symlink_metadata(&folder).is_ok_and(|m| !m.is_dir()) {
        return Err(format!("{} is not a folder", folder.display()));
    }
    fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let path = folder.join(name);
    if fs::symlink_metadata(&path).is_ok() {
        return Err(format!("{source}/{name} is already there: an item is never replaced (choose another name)"));
    }
    let sha = sha256_hex(text.as_bytes());
    let tmp = folder.join(format!(".put-{}-{name}", std::process::id()));
    fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let linked = fs::hard_link(&tmp, &path);
    let _ = fs::remove_file(&tmp);
    linked.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            format!("{source}/{name} is already there: an item is never replaced")
        } else {
            format!("{}: {e}", path.display())
        }
    })?;
    // Unaudited, it is not there: a poll would take an item no one can trace.
    if let Err(e) = audit::append(
        root,
        &json!({ "tool": "cpt intake", "event": "put", "access": "write", "allowed": true, "compartment": c,
                 "source": source, "path": path, "by": by, "content_sha256": sha }),
    ) {
        let _ = fs::remove_file(&path);
        return Err(e.into());
    }
    Ok(json!({ "compartment": c, "source": source, "path": path, "sha256": sha }))
}
