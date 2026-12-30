//! One rule written into the person's policy without a proposal (`cpt autonomy allow`, an
//! answer remembered).

use super::{policy_loads, policy_text, policy_with, proposal_lock, sha};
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
    write_rule_if(root, config, state, rule, by, None, |_, _| Ok(()))
}

/// [`write_rule`], when `fits` says so of the policy with the rule in it and the rule's id,
/// under the locks it is written with. `from`: who asked for it and why, when not `by`.
fn write_rule_if(
    root: &Path,
    config: &Path,
    state: &Path,
    rule: &crate::autonomy::Rule,
    by: &str,
    from: Option<(&str, &str)>,
    fits: impl FnOnce(&crate::autonomy::Policy, &str) -> Result<(), String>,
) -> Result<Value, crate::CptError> {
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
    let mut text = rule_text(rule).map_err(crate::CptError::refused)?;
    if let Some((who, why)) = from {
        text = format!("# Proposed by {who}: {why}\n{text}");
    }
    let id = crate::autonomy::rule_id(rule);
    let (before, after) = policy_with(config, &text).map_err(crate::CptError::refused)?;
    let policy = policy_loads(config, &after).map_err(|e| crate::CptError::refused(format!("the policy with this rule does not load: {e}")))?;
    fits(&policy, &id).map_err(crate::CptError::refused)?;
    let path = config.join(crate::autonomy::POLICY_FILE);
    let mut record = json!({ "tool":"cpt autonomy", "access":"autonomy", "allowed":true,
            "before_sha256":sha(&before), "sha256":sha(&after), "rule":id,
            "mode": if rule.mode == crate::autonomy::Mode::Live { "live" } else { "shadow" }, "by":by });
    if let Some((who, _)) = from {
        record["proposed_by"] = json!(who);
    }
    commit_rule(&path, &before, &after, record, |event| crate::audit::append(root, event).map(|_| ()))?;
    let kept = policy
        .rules
        .iter()
        .find(|r| r.id == id)
        .and_then(|r| r.shadowed_by.clone().or(r.shadow_agreed_min.map(|n| format!("{n} agreed shadow decisions in a row first"))));
    Ok(json!({ "rule": id, "mode": if rule.mode == crate::autonomy::Mode::Live { "live" } else { "shadow" },
                   "kept_in_shadow_by": kept.filter(|_| rule.mode == crate::autonomy::Mode::Live) }))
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

/// Whether the new shadow rule `id` leaves what is decided as it was. The first rule that
/// takes a request answers for it, so a shadow rule before a live one would stop that one.
fn leaves_decisions(p: &crate::autonomy::Policy, id: &str) -> Result<(), String> {
    use crate::autonomy::Mode;
    let at = p.rules.iter().position(|e| e.id == id).ok_or("a control pack drops this rule")?;
    let new = &p.rules[at];
    let c = &new.rule.compartment;
    if let Some(e) =
        p.rules[at + 1..].iter().find(|e| e.rule.mode == Mode::Live && e.covers(&new.rule.decision) && (e.rule.compartment == "*" || e.rule.compartment == *c))
    {
        return Err(format!("it would come before the live rule {} and stop it", e.id));
    }
    let n = p.rules.iter().filter(|e| e.rule.mode == Mode::Shadow && e.rule.compartment == *c).count();
    if n > MAX_SHADOW_RULES {
        return Err(format!("{c} has {MAX_SHADOW_RULES} shadow rules already"));
    }
    Ok(())
}

/// Save the shadow rules an external client proposes for its own compartment, when a live
/// `external` rule of the person's lets it (`what = ["save-shadow"]`). A shadow rule decides
/// nothing: what it would decide is recorded beside what the person decided, and only the
/// person makes it live. `Ok(Err(why))`: not saved, and nothing was written; it is proposed
/// to the person as before.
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
) -> Result<Result<Vec<String>, String>, crate::CptError> {
    use crate::autonomy::{consider, load, record, Ask, Considered, Outcome, SAVE_SHADOW};
    super::check_why(why)?;
    super::rules_scoped_to(rules, c)?;
    let parsed = super::rules_of(rules)?;
    if let Some(no) = parsed.iter().find_map(not_in_shadow_alone) {
        return Ok(Err(no.into()));
    }
    super::shown_in_full(rules.trim().lines().count())?;
    if parsed.len() > MAX_SAVED {
        return Ok(Err(format!("more than {MAX_SAVED} rules at once")));
    }
    // The person's answer to a policy proposal holds only for the policy it was written
    // against: saving under it would lose the answer.
    if super::waiting(state)?.iter().any(|p| p.what == super::What::Policy) {
        return Ok(Err("another proposal for the policy waits for the person".into()));
    }
    // Every one of them, before the first is written.
    let (_, after) = policy_with(config, rules)?;
    let with = policy_loads(config, &after)?;
    if let Some(no) = parsed.iter().find_map(|r| leaves_decisions(&with, &crate::autonomy::rule_id(r)).err()) {
        return Ok(Err(no));
    }
    let policy = load(config)?;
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
        Considered::Person(no) => return Ok(Err(no)),
        Considered::Rule(r) => r,
    };
    let rule_by = match record(root, state, &policy, &ask, &ready, now)? {
        Outcome::Live { by, .. } => by,
        Outcome::Shadow { why, .. } | Outcome::Person { why } => return Ok(Err(why)),
    };
    let mut saved: Vec<String> = Vec::new();
    for r in &parsed {
        match write_rule_if(root, config, state, r, &rule_by, Some((by, why.trim())), leaves_decisions) {
            Ok(v) => saved.push(v["rule"].as_str().unwrap_or_default().to_owned()),
            Err(e) if saved.is_empty() && e.kind == crate::ErrorKind::Refused => return Ok(Err(e.message)),
            Err(e) if saved.is_empty() => return Err(e),
            Err(e) => return Err(crate::CptError::refused(format!("saved in the shadow: {}; the others are not: {}", saved.join(", "), e.message))),
        }
    }
    Ok(Ok(saved))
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
