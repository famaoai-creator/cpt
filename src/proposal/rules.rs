//! One rule written into the person's policy without a proposal (`cpt autonomy allow`, an
//! answer remembered).

use super::{policy_text, policy_with, proposal_lock, sha};
use crate::autonomy::{Effective, Mode, Policy, Rule};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::Path;

/// One rule as the TOML that adds it to the policy: a `[[rule]]` table.
pub fn rule_text(rule: &crate::autonomy::Rule) -> Result<String, String> {
    #[derive(Serialize)]
    struct Rules<'a> {
        rule: Vec<&'a crate::autonomy::Rule>,
    }
    toml::to_string(&Rules { rule: vec![rule] }).map_err(|e| format!("the rule does not render as TOML: {e}"))
}

/// Whether `rules` (TOML) could be added to the policy as it is now: no rule of it is
/// there already, and the policy with them loads. The error says why not.
pub fn rules_fit(config: &Path, rules: &str) -> Result<(), String> {
    if policy_text(config)?.trim().is_empty() {
        return Err(format!("there is no policy yet: cpt autonomy init --owner <name> writes {} first", crate::autonomy::POLICY_FILE));
    }
    policy_with(config, rules).map(|_| ())
}

/// Write one rule into the person's policy (`autonomy.toml`), in their name: `cpt autonomy
/// allow` and the rule a remembered answer derives (`cpt queue answer --remember`). No
/// proposal is needed — the person acts here, as when they edit the file — but the same
/// checks apply as when a proposed rule is applied: the policy with the rule must load, and
/// the very rule is not written twice. Written under the proposals' lock and the config
/// lock, as applying a proposed rule is, and audited the same way.
pub fn write_rule(root: &Path, config: &Path, state: &Path, rule: &crate::autonomy::Rule, by: &str) -> Result<Value, crate::CptError> {
    // This path has no proposal to save. A failed rewrite of proposals.json
    // must never turn a committed rule into an apparent failure.
    let _lock = proposal_lock(state)?;
    let _config = crate::ext::config_lock(state)?;
    if policy_text(config)?.trim().is_empty() {
        return Err(crate::CptError::refused(format!(
            "there is no policy yet: cpt autonomy init --owner <name> writes {} first",
            crate::autonomy::POLICY_FILE
        )));
    }
    let text = rule_text(rule).map_err(crate::CptError::refused)?;
    let id = crate::autonomy::rule_id(rule);
    let (before, after, policy) = policy_with(config, &text).map_err(crate::CptError::refused)?;
    let live = rule.mode == crate::autonomy::Mode::Live;
    let mode = if live { "live" } else { "shadow" };
    let record = json!({ "tool":"cpt autonomy", "access":"autonomy", "allowed":true,
            "before_sha256":sha(&before), "sha256":sha(&after), "rule":id, "mode": mode, "by":by });
    crate::frame::rules::taken::writing(state, &before)?;
    commit_rule(&config.join(crate::autonomy::POLICY_FILE), &before, &after, record, |event| crate::audit::append(root, event).map(|_| ()))?;
    crate::frame::rules::taken::wrote(state, &after);
    Ok(json!({ "rule": id, "mode": mode, "kept_in_shadow_by": if live { kept_in_shadow(&policy, &id) } else { None } }))
}

/// Set the mode of rule `id` of `autonomy.toml` (`cpt autonomy mode`, the person's): the one
/// key is written, the rest of the file and its comments stay. A rule's id is a hash of what
/// it says, so the rule it becomes has another id, and its record starts anew (also when the
/// id is one it had before: `restart_record`); a rule that is
/// held is not made live, since the new id would leave its hold behind (checked under the
/// lock holds are written with, docs/formal/autonomy/rule_mode.py).
pub fn set_rule_mode(root: &Path, config: &Path, state: &Path, id: &str, mode: Mode, by: &str) -> Result<Value, crate::CptError> {
    found(id, change_rule(root, config, state, id, Some(mode), by)?)
}

/// Take rule `id` out of `autonomy.toml` (`cpt autonomy remove`, the person's). Not while it is
/// held: a later rule could take its decisions at once, under no hold.
pub fn remove_rule(root: &Path, config: &Path, state: &Path, id: &str, by: &str) -> Result<Value, crate::CptError> {
    found(id, change_rule(root, config, state, id, None, by)?)
}

fn found(id: &str, done: Value) -> Result<Value, crate::CptError> {
    if done.is_null() {
        return Err(crate::CptError::not_found(format!(
            "no rule {id} in {} (cpt autonomy show names them; one written as rule = [{{...}}], of autonomy.cedar or built in is not changed here)",
            crate::autonomy::POLICY_FILE
        )));
    }
    Ok(done)
}

/// `mode`: the mode rule `id` gets; `None`: it goes. `Null`: there is no such rule.
pub(super) fn change_rule(root: &Path, config: &Path, state: &Path, id: &str, mode: Option<Mode>, by: &str) -> Result<Value, crate::CptError> {
    use crate::autonomy::{rule_id, POLICY_FILE};
    let word = mode.map(|m| if m == Mode::Live { "live" } else { "shadow" });
    // The proposals' lock: applying a proposed rule writes the same file.
    let done: Value = super::locked(state, |_| {
        let _config = crate::ext::config_lock(state)?;
        crate::autonomy::unless_rule_held(state, id, mode != Some(Mode::Shadow), || {
            let before = policy_text(config)?;
            let mut doc: toml_edit::DocumentMut = before.parse().map_err(|e: toml_edit::TomlError| format!("{POLICY_FILE}: {e}"))?;
            let Some(rules) = doc.get_mut("rule").and_then(|r| r.as_array_of_tables_mut()) else { return Ok(Value::Null) };
            let mut found = None;
            for (i, t) in rules.iter().enumerate() {
                let rule: crate::autonomy::Rule = toml::from_str(&t.to_string()).map_err(|e| format!("{POLICY_FILE}: {e}"))?;
                if rule_id(&rule) == id {
                    found = Some((i, rule));
                    break;
                }
            }
            let Some((at, mut rule)) = found else { return Ok(Value::Null) };
            let new = match mode {
                None => {
                    rules.remove(at);
                    None
                }
                Some(m) if rule.mode == m && rule.until.is_none() => return Ok(json!({ "rule": id, "was": id, "mode": word, "changed": false })),
                Some(m) => {
                    // Its time goes with the mode it was for: on the person's word it is for good.
                    (rule.mode, rule.until) = (m, None);
                    let t = rules.get_mut(at).ok_or("the rule is gone")?;
                    t.remove("until");
                    match t.get_mut("mode").and_then(|m| m.as_value_mut()) {
                        // The comment beside it stays.
                        Some(v) => {
                            let decor = v.decor().clone();
                            *v = word.unwrap_or_default().into();
                            *v.decor_mut() = decor;
                        }
                        None => t["mode"] = toml_edit::value(word.unwrap_or_default()),
                    }
                    Some(rule_id(&rule))
                }
            };
            let mut after = doc.to_string();
            // toml_edit writes "\n"; a file of "\r\n" lines stays one.
            if before.contains("\r\n") && !after.contains("\r\n") {
                after = after.replace('\n', "\r\n");
            }
            let policy = super::policy_loads(config, &after).map_err(|e| format!("the policy with this change does not load: {e}"))?;
            if let Some(new) = &new {
                // Before the policy is written: a crash between leaves a shorter record, never a
                // rule that goes on (or is recommended) by a record from before the change.
                crate::autonomy::restart_record(state, new)?;
            }
            let path = config.join(POLICY_FILE);
            crate::frame::rules::taken::writing(state, &before)?;
            cpt_client::files::replace(&path, after.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
            crate::frame::rules::taken::wrote(state, &after);
            let mut event = json!({ "tool": "cpt autonomy", "access": "autonomy", "event": "policy-changed", "allowed": true, "before_sha256": sha(&before),
                                    "sha256": sha(&after), "rule": new.as_deref().unwrap_or(id), "was": id, "by": by });
            let answer = match &new {
                None => {
                    event["removed"] = json!(true);
                    json!({ "rule": id, "removed": true })
                }
                Some(new) => {
                    event["mode"] = json!(word);
                    // Something may keep it from deciding still: say so, not that it decides now.
                    let kept = if mode == Some(Mode::Live) { kept_in_shadow(&policy, new) } else { None };
                    json!({ "rule": new, "was": id, "mode": word, "changed": true, "kept_in_shadow_by": kept })
                }
            };
            crate::audit::append(root, &event)?;
            Ok(answer)
        })
    })?;
    Ok(done)
}

/// Why rule `id`, written live, does not decide yet: a pack, or a rule in the shadow that is
/// asked before it (the first rule that takes a request answers for it).
pub(super) fn kept_in_shadow(p: &Policy, id: &str) -> Option<String> {
    let at = p.rules.iter().position(|r| r.id == id)?;
    let r = &p.rules[at];
    r.shadowed_by
        .clone()
        .or(r.shadow_agreed_min.map(|n| format!("{n} agreed shadow decisions in a row first")))
        .or_else(|| behind_shadow(before(&p.rules[..at], &r.rule, &r.decisions)))
}

/// Why a rule asked after the rules `first` does not decide yet, if one of them is in the shadow.
fn behind_shadow<'a>(mut first: impl Iterator<Item = &'a Effective>) -> Option<String> {
    let e = first.find(|e| e.rule.mode == Mode::Shadow)?;
    Some(format!("{0} comes first, in the shadow, and leaves to you what it covers: cpt autonomy remove {0}, or make it live", e.id))
}

/// The rules of `first`, asked before the rule `r`, for what it takes: of its `decisions` and its
/// compartment, and not only of other operations.
fn before<'a>(first: &'a [Effective], r: &'a Rule, decisions: &'a [String]) -> impl Iterator<Item = &'a Effective> {
    first.iter().filter(move |e| {
        let apart = !e.rule.what.is_empty() && !r.what.is_empty() && !e.rule.what.iter().any(|w| r.what.contains(w));
        decisions.iter().any(|d| e.covers(d)) && (e.rule.compartment == "*" || e.rule.compartment == r.compartment) && !apart
    })
}

/// Why the live rule `r`, added at the end of `autonomy.toml`, would not decide yet: a rule in
/// the shadow is asked before it there.
pub(super) fn blocked(p: &Policy, r: &Rule) -> Option<String> {
    if r.mode != Mode::Live {
        return None;
    }
    let decisions = [r.decision.clone()];
    let first = before(&p.rules, r, &decisions).filter(|e| e.written_in == crate::autonomy::POLICY_FILE);
    behind_shadow(first)
}

/// What the person reads of the proposed rules `p` beside the frame they set for the rules of
/// its compartment ([`crate::frame::rules`]); "" where there is none.
pub(super) fn framed(config: &Path, state: &Path, p: &super::Proposal) -> String {
    let mark = crate::frame::mark(&verdict(config, state, p).unwrap_or_else(crate::frame::Verdict::Unusable));
    let waits = || -> Option<String> {
        let (policy, proposed) = (crate::autonomy::load(config).ok()?, super::rules_of(&p.text).ok()?);
        proposed.iter().find_map(|r| blocked(&policy, r))
    };
    mark + &waits().map(|why| format!(", and it would DECIDE NOTHING yet ({why})")).unwrap_or_default()
}

pub(super) fn verdict(config: &Path, state: &Path, p: &super::Proposal) -> Result<crate::frame::Verdict, String> {
    let policy = crate::autonomy::load(config)?;
    let (written, proposed) = (super::rules_of(&policy_text(config)?)?, super::rules_of(&p.text)?);
    Ok(crate::frame::rules::judge(config, state, &p.compartment, &policy, &written, &proposed))
}

/// Ask the person's `rule` rule in the shadow about the proposed rules `p`, where a live one
/// might put them in effect ([`super::granted::may`]), and keep what it says beside what the person answers ([`compared`]). It
/// applies nothing. What cannot be kept is said and stops nothing: the proposal stands.
pub(super) fn compare(root: &Path, config: &Path, state: &Path, p: &super::Proposal, at: i64) {
    use crate::autonomy::{consider, load, record, Ask, Considered, FRAME_ADD, RULE};
    let kept = || -> Result<(), String> {
        if super::granted::may(config, state, p)?.is_none() {
            return Ok(());
        }
        let policy = load(config)?;
        let subject = compared_as(&p.id);
        let ask = Ask { decision: RULE, compartment: &p.compartment, subject: &subject, what: FRAME_ADD, actor: Some("program"), ..Default::default() };
        match consider(state, &policy, &ask, at)? {
            Considered::Rule(r) if r.mode == Mode::Shadow => record(root, state, &policy, &ask, &r, at).map(|_| ()),
            _ => Ok(()),
        }
    };
    if let Err(e) = kept() {
        crate::diag::note("proposal", format!("{}: what a rule would have said of it is not recorded: {e}", p.id));
    }
}

/// The subject a rule's answer on proposal `id` is kept under.
pub fn compared_as(id: &str) -> String {
    format!("{}:{id}", crate::autonomy::FRAME_ADD)
}

/// The person answered the proposed rules `id`: whether a rule in the shadow agreed.
pub(super) fn compared(state: &Path, id: &str, applied: bool, by: &str) {
    use crate::autonomy::{person_decided, FRAME_ADD, RULE};
    // The change is made: a record that cannot be written does not undo it.
    let _ = person_decided(state, &[RULE], &compared_as(id), if applied { FRAME_ADD } else { "reject" }, by);
}

/// Most rules one proposal saves at once, and most shadow rules a compartment has when one
/// is added so: beyond them the person looks first.
pub const MAX_SAVED: usize = 5;
pub const MAX_SHADOW_RULES: usize = 20;

/// What a `save-shadow` decision on these rules is about.
pub(super) fn shadow_subject(rules: &str) -> String {
    format!("rules:{}", &sha(rules)[..12])
}

/// Why rule `r` is not saved in the shadow without the person, if it is not.
fn not_in_shadow_alone(r: &crate::autonomy::Rule) -> Option<&'static str> {
    if r.mode == crate::autonomy::Mode::Live {
        return Some("a live rule is the person's to put in effect");
    }
    // Its keys are asked in the shadow too: agents would run on a rule nobody looked at.
    r.key_record.is_some().then_some("a rule with key_record runs its keys in the shadow too")
}

/// Whether the new rule `id` leaves what is decided as it was (`was`: the policy
/// without it). The first rule that takes a request answers for it, so one put before a live one
/// would stop that one; and any rule for a decision takes the place of cpt's own.
pub(super) fn leaves_decisions(was: &Policy, p: &Policy, id: &str) -> Result<(), String> {
    let at = p.rules.iter().position(|e| e.id == id).ok_or("a control pack drops this rule")?;
    let new = &p.rules[at];
    let c = &new.rule.compartment;
    let live = |e: &&Effective| e.rule.mode == Mode::Live;
    if let Some(e) = was.rules.iter().filter(live).find(|e| !p.rules.iter().any(|x| x.id == e.id)) {
        return Err(format!("it would take the place of the live rule {}", e.id));
    }
    if let Some(e) = p.rules[at + 1..].iter().filter(live).find(|e| e.covers(&new.rule.decision) && (e.rule.compartment == "*" || e.rule.compartment == *c)) {
        return Err(format!("it would come before the live rule {} and stop it", e.id));
    }
    let n = p.rules.iter().filter(|e| e.rule.mode == Mode::Shadow && e.rule.compartment == *c).count();
    if n > MAX_SHADOW_RULES {
        return Err(format!("{c} has {MAX_SHADOW_RULES} shadow rules already"));
    }
    Ok(())
}

/// A rule saved in the shadow; `behind`: the rule asked first for the same decision, so this
/// one records only what that one does not take.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub id: String,
    pub behind: Option<String>,
}

/// Save the shadow rules an external client proposes for its own compartment, when a live
/// `external` rule of the person's lets it (`what = ["save-shadow"]`). A shadow rule decides
/// nothing: what it would decide is recorded beside what the person decided, and only the
/// person makes it live. `Ok(Err(why))`: not saved, and nothing was written; it is proposed
/// to the person as before. All of them are written, or none.
#[allow(clippy::too_many_arguments)]
pub fn save_shadow(
    root: &Path,
    config: &Path,
    state: &Path,
    c: &crate::label::CompartmentId,
    destination: &str,
    rules: &str,
    why: &str,
    by: &str,
    now: i64,
) -> Result<Result<Vec<Saved>, String>, crate::CptError> {
    use crate::autonomy::{consider, load, record, rule_id, Ask, Considered, Outcome, POLICY_FILE, SAVE_SHADOW};
    super::check_why(why)?;
    let mut parsed = super::proposed_rules(rules)?;
    super::rules_scoped_to(rules, c)?;
    if let Some(no) = parsed.iter().find_map(not_in_shadow_alone) {
        return Ok(Err(no.into()));
    }
    super::shown_in_full(rules.trim().lines().count())?;
    if parsed.len() > MAX_SAVED {
        return Ok(Err(format!("more than {MAX_SAVED} rules at once")));
    }
    // From here to the write nothing else changes the policy or proposes a change to it.
    let _lock = proposal_lock(state)?;
    let _config = crate::ext::config_lock(state)?;
    // The person's answer to a policy proposal holds only for the policy it was written
    // against: saving under it would lose the answer.
    if super::stored(state)?.items.iter().any(|p| p.what == super::What::Policy && p.state == super::State::Proposed) {
        return Ok(Err("another proposal for the policy waits for the person".into()));
    }
    let policy = load(config)?;
    let mut text = String::new();
    for r in &mut parsed {
        (r.proposed_by, r.why) = (Some(by.into()), Some(why.trim().into()).filter(|w: &String| !w.is_empty()));
        text = format!("{text}\n{}", rule_text(r)?);
    }
    let ids: Vec<String> = parsed.iter().map(rule_id).collect();
    let (before_text, after, with) = policy_with(config, &text)?;
    if let Some(no) = ids.iter().find_map(|id| leaves_decisions(&policy, &with, id).err()) {
        return Ok(Err(no));
    }
    let subject = shadow_subject(rules);
    let ask = Ask {
        decision: "external",
        compartment: c.as_str(),
        subject: &subject,
        what: SAVE_SHADOW,
        to: Some(destination),
        actor: Some("program"),
        ..Default::default()
    };
    let ready = match consider(state, &policy, &ask, now)? {
        Considered::Person(no) => {
            // The way there, for the AI to take: the person answers once.
            let ruled = policy.rules.iter().any(|r| r.covers("external") && r.rule.what.iter().any(|w| w == SAVE_SHADOW));
            let way =
                format!("; to have them saved at once, propose a live external rule with what = [\"{SAVE_SHADOW}\"] for {c}, which the person applies once");
            return Ok(Err(if ruled { no } else { no + &way }));
        }
        Considered::Rule(r) => r,
    };
    let rule_by = match record(root, state, &policy, &ask, &ready, now)? {
        Outcome::Live { by, .. } => by,
        Outcome::Shadow { why, .. } | Outcome::Person { why } => return Ok(Err(why)),
    };
    let event = json!({ "tool":"cpt autonomy", "access":"autonomy", "allowed":true, "before_sha256":sha(&before_text), "sha256":sha(&after),
        "rule":ids.join(", "), "mode":"shadow", "by":rule_by, "proposed_by":by });
    crate::frame::rules::taken::writing(state, &before_text)?;
    commit_rule(&config.join(POLICY_FILE), &before_text, &after, event, |event| crate::audit::append(root, event).map(|_| ()))?;
    crate::frame::rules::taken::wrote(state, &after);
    let behind = |id: &String| {
        with.rules
            .iter()
            .position(|r| r.id == *id)
            .and_then(|at| before(&with.rules[..at], &with.rules[at].rule, &with.rules[at].decisions).next().map(|r| r.id.clone()))
    };
    Ok(Ok(ids.iter().map(|id| Saved { id: id.clone(), behind: behind(id) }).collect()))
}

// Never install a rule without a durable intent. Undo an unconfirmed write
// only if the file still contains our version. A failed sync may have left
// a visible audit line, so record the recovery as well when possible.
pub(super) fn commit_rule(
    path: &Path,
    before: &str,
    after: &str,
    mut event: Value,
    mut log: impl FnMut(&Value) -> Result<(), crate::CptError>,
) -> Result<(), crate::CptError> {
    event["event"] = json!("policy-change-requested");
    log(&event)?;
    cpt_client::files::replace(path, after.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    event["event"] = json!("policy-changed");
    if let Err(error) = log(&event) {
        let current = cpt_client::files::read_file_at_most(path, after.len() as u64);
        if current.is_ok_and(|v| v == after.as_bytes()) && cpt_client::files::replace(path, before.as_bytes()).is_ok() {
            event["event"] = json!("policy-change-rolled-back");
            event["allowed"] = json!(false);
            let _ = log(&event);
            return Err(crate::CptError::audit_log(format!("policy restored after audit failure: {error}")));
        }
        return Err(crate::CptError::audit_log(format!(
            "rule {} may be active after audit failure: {error}; check cpt autonomy show before retrying",
            event["rule"]
        )));
    }
    Ok(())
}
