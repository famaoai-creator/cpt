//! The policy as the person accepted it. A program that can write cpt's config folder can add
//! a rule to `autonomy.toml`; that alone gives it nothing: a rule decides only while the
//! policy the person accepted gives the very same answer to the same question ([`limit`]).
//! What a change takes away is in force at once; what it would allow waits for
//! `cpt autonomy accept`.
//!
//! Two answers are compared, not two texts: a rule also widens what is decided when one before
//! it goes, when a pack leaves the list, or when the time zone moves its hours and its day.
//! A rule written anew is another rule, also when it says less: its counts and its holds are
//! kept by its id, so the old one's would not hold it.
//!
//! What is accepted: what cpt itself writes for the person (`cpt autonomy init`, `allow`,
//! `mode`, `remove`, an applied proposal), where what it changed was accepted; and the policy
//! as it is the first time cpt records anything of it, which is said and logged.
//!
//! The record is in cpt's state folder. This stops a program that writes the rules; it does
//! not stop one of the same OS user that forges the record too, or that passes for the person
//! at a terminal (docs/formal/autonomy/README.md, docs/development/roadmap.md 8-2).
//!
//! Model: `docs/formal/autonomy/policy_accepted.py`.

use super::holds::{dir, write_json};
use super::load::{fingerprint, parse, texts};
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

/// Who accepted a policy nobody was asked about yet.
pub const FIRST_USE: &str = "first use";
/// The record holds both files as text.
const MAX: u64 = 8 << 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Accepted {
    toml: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cedar: Option<String>,
    by: String,
    at: String,
}

impl Accepted {
    fn sha256(&self) -> String {
        fingerprint(&self.toml, self.cedar.as_deref())
    }
}

/// How the policy's files stand against what the person accepted.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Standing {
    pub accepted: bool,
    /// The policy as it is now ([`Policy::sha256`]).
    pub sha256: String,
    /// The one accepted, by whom and when (none: nothing is recorded yet).
    pub accepted_sha256: Option<String>,
    pub by: Option<String>,
    pub at: Option<String>,
}

fn path(state: &Path) -> std::path::PathBuf {
    dir(state).join("accepted.json")
}

fn read(state: &Path) -> Result<Option<Accepted>, String> {
    let path = path(state);
    match cpt_client::files::read_file_at_most(&path, MAX) {
        Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Not the autonomy lock: a decision is recorded under that one, and looks here.
fn lock(state: &Path) -> Result<crate::platform::Locked, String> {
    std::fs::create_dir_all(dir(state)).map_err(|e| format!("cannot create {}: {e}", dir(state).display()))?;
    crate::platform::lock_file(&dir(state).join("accepted.lock"))
}

/// Keep `toml` and `cedar` as accepted by `by`. The caller holds [`lock`].
fn save(state: &Path, toml: &str, cedar: Option<&str>, by: &str) -> Result<Accepted, String> {
    let a = Accepted { toml: toml.into(), cedar: cedar.map(str::to_owned), by: by.into(), at: crate::clock::rfc3339(crate::clock::now_unix()) };
    write_json(&path(state), &a)?;
    Ok(a)
}

/// A line of the audit log, where there is a tree that keeps one.
fn log(root: Option<&Path>, event: Value) -> Result<(), String> {
    let Some(root) = root.filter(|r| r.join(crate::ROOT_FILE).is_file()) else { return Ok(()) };
    let mut row = json!({ "tool": "cpt autonomy", "access": "autonomy" });
    row.as_object_mut().expect("object").extend(event.as_object().expect("object").clone());
    crate::audit::append(root, &row).map(|_| ()).map_err(String::from)
}

/// What is accepted; the first time, the policy as it is, which is logged and said.
fn first_use(root: Option<&Path>, config: &Path, state: &Path) -> Result<Accepted, String> {
    let (toml, cedar) = texts(config)?;
    let sha256 = fingerprint(&toml, cedar.as_deref());
    log(root, json!({ "allowed": true, "event": "policy-accepted", "sha256": sha256, "by": FIRST_USE }))?;
    let a = save(state, &toml, cedar.as_deref(), FIRST_USE)?;
    if !toml.trim().is_empty() || cedar.is_some() {
        crate::diag::note(
            "policy.first-use",
            format!("the rules of {} are taken as they are now: look at them (cpt autonomy show), and from here on a change made outside cpt gives nothing until you accept it (cpt autonomy accept)", config.join(POLICY_FILE).display()),
        );
    }
    Ok(a)
}

fn known_or_first(root: Option<&Path>, config: &Path, state: &Path) -> Result<Accepted, String> {
    match read(state)? {
        Some(a) => Ok(a),
        None => first_use(root, config, state),
    }
}

fn standing_of(config: &Path, a: Option<&Accepted>) -> Result<Standing, String> {
    let (toml, cedar) = texts(config)?;
    let sha256 = fingerprint(&toml, cedar.as_deref());
    let accepted_sha256 = a.map(Accepted::sha256);
    Ok(Standing {
        accepted: accepted_sha256.as_ref().is_none_or(|s| *s == sha256),
        sha256,
        accepted_sha256,
        by: a.map(|a| a.by.clone()),
        at: a.map(|a| a.at.clone()),
    })
}

/// How the policy stands, with nothing recorded.
pub fn preview(config: &Path, state: &Path) -> Result<Standing, String> {
    standing_of(config, read(state)?.as_ref())
}

/// How the policy stands. The first time it is taken as it is; a change made outside cpt is
/// logged once.
pub fn standing(root: Option<&Path>, config: &Path, state: &Path) -> Result<Standing, String> {
    let _l = lock(state)?;
    let s = standing_of(config, Some(&known_or_first(root, config, state)?))?;
    let noticed = dir(state).join("accepted-noticed");
    if !s.accepted && root.is_some() && cpt_client::files::read_text_at_most(&noticed, 256).ok().as_deref() != Some(s.sha256.as_str()) {
        log(root, json!({ "allowed": false, "event": "policy-changed-outside", "sha256": s.sha256, "accepted_sha256": s.accepted_sha256, "by": "cpt" }))?;
        cpt_client::files::replace_private(&noticed, s.sha256.as_bytes()).map_err(|e| format!("{}: {e}", noticed.display()))?;
    }
    Ok(s)
}

/// Why what policy `p` allows is not in force, as the person is told it.
fn not_accepted(what: &str) -> String {
    format!("{what} is not as you accepted it: {POLICY_FILE} or {CEDAR_FILE} was changed outside cpt; look at the change (cpt autonomy changes), then cpt autonomy accept")
}

/// The accepted policy, where `p` is another one. `None`: `p` is the accepted one, or nothing
/// is recorded yet (the first decision recorded takes `p` as it is, see [`standing`]).
fn other(state: &Path, p: &Policy) -> Result<Option<Policy>, String> {
    let Some(config) = &p.config_dir else { return Ok(None) };
    match read(state)? {
        Some(a) if p.sha256.as_ref() != Some(&a.sha256()) => {
            parse(config, &a.toml, a.cedar.as_deref()).map(Some).map_err(|e| format!("the policy you accepted does not load any more: {e}"))
        }
        _ => Ok(None),
    }
}

/// `given` is what `p` answers `a`: a rule decides it live only if the accepted policy has the
/// same rule decide it, in the same way, for the same owner and on the same clock.
pub(super) fn limit(state: &Path, p: &Policy, a: &Ask, facts: &Facts, now: i64, given: Considered) -> Considered {
    let Considered::Rule(r) = given else { return given };
    if r.mode != Mode::Live {
        return Considered::Rule(r);
    }
    let stands = || -> Result<bool, String> {
        let Some(was) = other(state, p)? else { return Ok(true) };
        Ok(was.owner == p.owner && was.tz == p.tz && matches!(super::kernel::decide(&was, a, facts, now)?, Considered::Rule(x) if x == r))
    };
    let why = match stands() {
        Ok(true) => return Considered::Rule(r),
        Ok(false) => not_accepted("the policy"),
        Err(e) => format!("{}: {e}", not_accepted("the policy")),
    };
    Considered::Rule(Ready { mode: Mode::Shadow, why, ..r })
}

/// Why what rule `rule` started may not go on, if the accepted policy does not have it live.
pub(super) fn gone(state: &Path, p: &Policy, rule: &str) -> Result<Option<String>, String> {
    let Some(was) = other(state, p)? else { return Ok(None) };
    let live = was.owner == p.owner && was.rules.iter().any(|e| e.id == rule && e.rule.mode == Mode::Live && e.shadowed_by.is_none());
    Ok((!live).then(|| not_accepted(&format!("rule {rule}"))))
}

/// The breaker's limits: the tighter of what the policy says and what was accepted.
pub(super) fn breaker(state: &Path, p: &Policy) -> Result<Breaker, String> {
    let now = &p.breaker;
    Ok(match other(state, p)? {
        None => now.clone(),
        Some(was) => {
            Breaker { failures: Some(now.failures().min(was.breaker.failures())), disagreements: Some(now.disagreements().min(was.breaker.disagreements())) }
        }
    })
}

/// Whether the person's reply on `channel` answers `q`: `[[via]]` speaks for the person, so
/// both policies must say it. One that cannot be read says nothing.
pub fn answers_via(state: &Path, p: &Policy, channel: &str, q: &crate::queue::Question) -> bool {
    p.answers_via(channel, q) && other(state, p).is_ok_and(|was| was.is_none_or(|w| w.answers_via(channel, q)))
}

/// `p` as it is in force, for showing it: a live rule that is not in the accepted policy as it
/// applies here says why it does not decide.
pub fn as_in_force(state: &Path, mut p: Policy) -> Policy {
    let was = match other(state, &p) {
        Ok(None) => return p,
        Ok(Some(was)) => was,
        Err(_) => Policy::default(),
    };
    let same = was.owner == p.owner && was.tz == p.tz;
    for e in p.rules.iter_mut().filter(|e| e.rule.mode == Mode::Live && e.shadowed_by.is_none()) {
        if !(same && was.rules.iter().any(|w| json!(w) == json!(e))) {
            e.shadowed_by = Some(not_accepted("the rule"));
        }
    }
    p
}

/// `cpt.autonomy-changes/1`: what differs from the accepted policy, item by item; the
/// fingerprint is what `cpt autonomy accept --shown` takes.
pub fn changes(root: Option<&Path>, config: &Path, state: &Path) -> Result<Value, String> {
    standing(root, config, state)?;
    let was = read(state)?.ok_or("the accepted policy is not recorded")?;
    let (toml, cedar) = texts(config)?;
    let sha256 = fingerprint(&toml, cedar.as_deref());
    let (items, more) = crate::ext::changes::between(POLICY_FILE, &was.toml, &toml);
    let rules = |t: &str| crate::proposal::rules_of(t).map(|l| l.iter().map(rule_id).collect::<Vec<_>>()).unwrap_or_default();
    let (before, after) = (rules(&was.toml), rules(&toml));
    // The first rule that takes a request answers for it: the same rules in another order are
    // another policy.
    let kept = |l: &[String], other: &[String]| l.iter().filter(|x| other.contains(x)).cloned().collect::<Vec<_>>();
    Ok(json!({
        "accepted": was.sha256() == sha256, "fingerprint": sha256, "next": format!("cpt autonomy accept --shown {sha256}"), "by": was.by, "at": was.at,
        "items": items, "more": more, "reordered": kept(&before, &after) != kept(&after, &before),
        "rules_added": after.iter().filter(|x| !before.contains(x)).collect::<Vec<_>>(),
        "rules_removed": before.iter().filter(|x| !after.contains(x)).collect::<Vec<_>>(),
        "cedar": (was.cedar != cedar).then(|| json!({ "file": CEDAR_FILE, "was": was.cedar, "now": cedar })),
    }))
}

/// The person accepts the policy as it is now; with `shown`, only if it is still what
/// [`changes`] showed. What is recorded is the text that was checked, not a later read.
pub fn accept(root: Option<&Path>, config: &Path, state: &Path, shown: Option<&str>, by: &str) -> Result<Standing, crate::CptError> {
    let _l = lock(state)?;
    let (toml, cedar) = texts(config)?;
    let sha256 = fingerprint(&toml, cedar.as_deref());
    if shown.is_some_and(|s| !s.eq_ignore_ascii_case(&sha256)) {
        return Err(crate::CptError::refused("the policy changed after it was shown: nothing is accepted; look at it again (cpt autonomy changes)"));
    }
    parse(config, &toml, cedar.as_deref())?;
    let was = read(state)?.map(|a| a.sha256());
    log(root, json!({ "allowed": true, "event": "policy-accepted", "sha256": sha256, "was_sha256": was, "by": by }))?;
    let a = save(state, &toml, cedar.as_deref(), by)?;
    Ok(standing_of(config, Some(&a))?)
}

/// Whether what cpt is about to write over was accepted, and the accepted Cedar rules beside it.
#[must_use]
pub struct Writing {
    accepted: bool,
    cedar: Option<String>,
}

impl Writing {
    /// Why a live rule cpt writes now would not decide yet, if it would not.
    pub fn waits(&self) -> Option<String> {
        (!self.accepted).then(|| not_accepted("the policy it is written into"))
    }
}

/// cpt is about to write `autonomy.toml`, which is `before` now.
pub fn writing(root: Option<&Path>, config: &Path, state: &Path, before: &str) -> Result<Writing, String> {
    let _l = lock(state)?;
    let a = known_or_first(root, config, state)?;
    Ok(Writing { accepted: a.toml == before, cedar: a.cedar })
}

/// cpt wrote `autonomy.toml` for `by`: it is `after` now. It is accepted where what was there
/// before was; else someone else's change is still in it, and it waits with it. The file is
/// written by then, so what cannot be kept is said, and the rules wait for the person.
pub fn wrote(state: &Path, w: &Writing, after: &str, by: &str) {
    let kept = match w.waits() {
        Some(why) => Err(why),
        None => lock(state).and_then(|_l| save(state, after, w.cedar.as_deref(), by)),
    };
    if let Err(e) = kept {
        crate::diag::note("policy", format!("{POLICY_FILE} is written, and what it allows more than before waits for you: {e}"));
    }
}

/// cpt put a text of `sha256` in the place of the whole `autonomy.toml`, at the person's word
/// (`cpt autonomy init`): that one is accepted as it is, and no other that came after it. The
/// Cedar rules keep the standing they had.
pub fn replaced(config: &Path, state: &Path, w: &Writing, sha256: &str, by: &str) {
    let now = texts(config).ok().map(|(t, _)| t).filter(|t| crate::audit::sha256_hex(t.as_bytes()) == sha256);
    wrote(state, &Writing { accepted: now.is_some(), cedar: w.cedar.clone() }, &now.unwrap_or_default(), by);
}
