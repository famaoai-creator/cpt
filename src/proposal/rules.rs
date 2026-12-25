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
    let (before, after) = policy_with(config, &text).map_err(crate::CptError::refused)?;
    let policy = policy_loads(config, &after).map_err(|e| crate::CptError::refused(format!("the policy with this rule does not load: {e}")))?;
    let path = config.join(crate::autonomy::POLICY_FILE);
    let record = json!({ "tool":"cpt autonomy", "access":"autonomy", "allowed":true,
            "before_sha256":sha(&before), "sha256":sha(&after), "rule":id,
            "mode": if rule.mode == crate::autonomy::Mode::Live { "live" } else { "shadow" }, "by":by });
    commit_rule(&path, &before, &after, record, |event| crate::audit::append(root, event).map(|_| ()))?;
    let kept = policy
        .rules
        .iter()
        .find(|r| r.id == id)
        .and_then(|r| r.shadowed_by.clone().or(r.shadow_agreed_min.map(|n| format!("{n} agreed shadow decisions in a row first"))));
    Ok(json!({ "rule": id, "mode": if rule.mode == crate::autonomy::Mode::Live { "live" } else { "shadow" },
                   "kept_in_shadow_by": kept.filter(|_| rule.mode == crate::autonomy::Mode::Live) }))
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
