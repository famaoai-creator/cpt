//! Control packs and the gate as Cedar policies: forbid only, checked against cpt's schema
//! (`schemas/cpt-decisions.cedarschema` for packs, `schemas/cpt-gate.cedarschema` for the gate).
//!
//! cpt adds one `permit (principal, action, resource);`, so the person's policies can only
//! take away: nothing written here allows what cpt's core refused, and adding a pack never
//! widens what is delegated. Policies are validated in strict mode when they are read, so a
//! typo in an attribute is an error then, not a silent miss later. A policy that still
//! errors when evaluated refuses (Cedar would skip it: that would let a broken forbid pass).
//!
//! Annotations cpt reads:
//! * `@id("...")`: the name cpt reports (else Cedar's policy id).
//! * `@then("shadow")` on a pack's forbid: instead of refusing the delegation, keep the rule
//!   in the shadow (cpt records what it would do; the person decides).
//! * `@reason("...")`: the text a refusal gives.

use cedar_policy::{
    ActionConstraint, Authorizer, Context, Decision, Effect, Entities, EntityId, EntityTypeName, EntityUid, Policy, PolicyId, PolicySet, Request,
    ResourceConstraint, Schema, ValidationMode, Validator,
};
use serde_json::Value;
use std::str::FromStr;

const BASE: &str = "cpt-permit-all";

/// What the policies are for: each has its own schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Control packs: delegated decisions.
    Pack,
    /// The gate: launches and tool calls.
    Gate,
}

impl Kind {
    pub fn schema_text(self) -> &'static str {
        match self {
            Kind::Pack => include_str!("../schemas/cpt-decisions.cedarschema"),
            Kind::Gate => include_str!("../schemas/cpt-gate.cedarschema"),
        }
    }
    pub fn schema(self) -> Result<Schema, String> {
        static PACK: std::sync::OnceLock<Result<Schema, String>> = std::sync::OnceLock::new();
        static GATE: std::sync::OnceLock<Result<Schema, String>> = std::sync::OnceLock::new();
        let cache = match self {
            Kind::Pack => &PACK,
            Kind::Gate => &GATE,
        };
        cache.get_or_init(|| Schema::from_cedarschema_str(self.schema_text()).map(|(s, _)| s).map_err(|e| format!("cpt's Cedar schema: {e}"))).clone()
    }
}

/// A set of forbid policies, validated.
pub struct Forbids {
    set: PolicySet,
    schema: Schema,
    /// The names of its policies (`@id`, else Cedar's id), in order.
    pub names: Vec<String>,
    pub sha256: String,
    /// The policies as written: what an analysis reads.
    pub text: String,
}

impl std::fmt::Debug for Forbids {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Forbids").field("names", &self.names).field("sha256", &self.sha256).finish()
    }
}

/// What forbade a request.
#[derive(Debug, Clone, PartialEq)]
pub struct Forbidden {
    /// The policies that forbade it (names).
    pub by: Vec<String>,
    /// Every one of them says `@then("shadow")`.
    pub shadow_only: bool,
    /// Their `@reason`s, or a default.
    pub reason: String,
}

fn uid(ty: &str, id: &str) -> Result<EntityUid, String> {
    let t = EntityTypeName::from_str(ty).map_err(|e| e.to_string())?;
    Ok(EntityUid::from_type_name_and_id(t, EntityId::new(id)))
}

impl Forbids {
    /// Parse and check `text` (from `origin`, for messages): forbid policies only, valid
    /// against cpt's schema.
    pub fn parse(kind: Kind, text: &str, origin: &str) -> Result<Self, String> {
        let schema = kind.schema()?;
        let parsed = PolicySet::from_str(text).map_err(|e| format!("{origin}: {e}"))?;
        if parsed.templates().next().is_some() {
            return Err(format!("{origin}: templates are not used here; write plain forbid policies"));
        }
        let mut names = Vec::new();
        for p in parsed.policies() {
            let name = p.annotation("id").map(str::to_owned).unwrap_or_else(|| p.id().to_string());
            if p.effect() != Effect::Forbid {
                return Err(format!("{origin}: policy {name} permits; here policies only forbid (cpt permits, they take away)"));
            }
            names.push(name);
        }
        let v = Validator::new(schema.clone()).validate(&parsed, ValidationMode::Strict);
        if !v.validation_passed() {
            // One error per action it applies to says the same thing: say it once.
            let mut errs: Vec<String> = Vec::new();
            for e in v.validation_errors() {
                let t = e.to_string();
                let t = match t.find(" for Cpt::Action::\"") {
                    Some(i) => {
                        let rest = &t[i + 19..];
                        let end = rest.find('"').map_or(t.len(), |j| i + 19 + j + 1);
                        format!("{}{}", &t[..i], &t[end..])
                    }
                    None => t,
                };
                if !errs.contains(&t) {
                    errs.push(t);
                }
            }
            return Err(format!("{origin}: does not fit cpt's schema: {}", errs.join("; ")));
        }
        let mut set = parsed;
        let base = Policy::parse(Some(PolicyId::new(BASE)), "permit (principal, action, resource);").map_err(|e| e.to_string())?;
        set.add(base).map_err(|e| e.to_string())?;
        Ok(Forbids { set, schema, names, sha256: crate::audit::sha256_hex(text.as_bytes()), text: text.to_owned() })
    }

    /// Ask: `Ok(None)` when nothing forbids. An error building or evaluating the request
    /// is an error (the caller refuses).
    pub fn check(&self, principal: (&str, &str), action: &str, resource: (&str, &str), context: Value) -> Result<Option<Forbidden>, String> {
        let a = uid("Cpt::Action", action)?;
        let ctx = Context::from_json_value(context, Some((&self.schema, &a))).map_err(|e| format!("Cedar context for {action}: {e}"))?;
        let req = Request::new(uid(principal.0, principal.1)?, a, uid(resource.0, resource.1)?, ctx, Some(&self.schema))
            .map_err(|e| format!("Cedar request for {action}: {e}"))?;
        let r = Authorizer::new().is_authorized(&req, &self.set, &Entities::empty());
        let errors: Vec<String> = r.diagnostics().errors().map(|e| e.to_string()).collect();
        if !errors.is_empty() {
            return Err(format!("a Cedar policy failed to evaluate, so it refuses: {}", errors.join("; ")));
        }
        if r.decision() == Decision::Allow {
            return Ok(None);
        }
        let mut by = Vec::new();
        let mut reasons = Vec::new();
        let mut shadow_only = true;
        for id in r.diagnostics().reason() {
            let p = self.set.policy(id).ok_or("a policy Cedar named is not in the set")?;
            by.push(p.annotation("id").map(str::to_owned).unwrap_or_else(|| id.to_string()));
            shadow_only &= p.annotation("then") == Some("shadow");
            if let Some(t) = p.annotation("reason") {
                reasons.push(t.to_owned());
            }
        }
        let reason = if reasons.is_empty() { format!("forbidden by {}", by.join(", ")) } else { reasons.join("; ") };
        let shadow_only = shadow_only && !by.is_empty();
        Ok(Some(Forbidden { by, shadow_only, reason }))
    }
}

/// The annotations a rule (a permit in `autonomy.cedar`) may carry.
pub const RULE_ANNOTATIONS: &[&str] = &["id", "mode", "sample", "daily", "keys", "keep_days", "reason", "irreversible"];

/// A rule written as a Cedar permit: what it says, before cpt folds the packs in.
#[derive(Debug, Clone)]
pub struct RuleSpec {
    pub name: String,
    /// The policy as written (annotations included).
    pub text: String,
    /// The decisions its scope names (every one when unconstrained).
    pub actions: Vec<String>,
    /// The compartment its scope names, or "*".
    pub compartment: String,
    pub annotations: std::collections::BTreeMap<String, String>,
}

/// Validate `text` against the schema `kind` names, in strict mode; one error per message.
fn validate(kind: Kind, set: &PolicySet, origin: &str) -> Result<Schema, String> {
    let schema = kind.schema()?;
    let v = Validator::new(schema.clone()).validate(set, ValidationMode::Strict);
    if v.validation_passed() {
        return Ok(schema);
    }
    let mut errs: Vec<String> = Vec::new();
    for e in v.validation_errors() {
        let t = e.to_string();
        let t = match t.find(" for Cpt::Action::\"") {
            Some(i) => {
                let rest = &t[i + 19..];
                let end = rest.find('"').map_or(t.len(), |j| i + 19 + j + 1);
                format!("{}{}", &t[..i], &t[end..])
            }
            None => t,
        };
        if !errs.contains(&t) {
            errs.push(t);
        }
    }
    Err(format!("{origin}: does not fit cpt's schema: {}", errs.join("; ")))
}

/// Split `autonomy.cedar` into its rules (permits) and the text of its forbids.
pub fn parse_rules(text: &str, origin: &str, all_actions: &[&str]) -> Result<(Vec<RuleSpec>, String), String> {
    let set = PolicySet::from_str(text).map_err(|e| format!("{origin}: {e}"))?;
    if set.templates().next().is_some() {
        return Err(format!("{origin}: templates are not used here"));
    }
    validate(Kind::Pack, &set, origin)?;
    let mut rules = Vec::new();
    let mut forbids = String::new();
    for p in set.policies() {
        let name = p.annotation("id").map(str::to_owned).unwrap_or_else(|| p.id().to_string());
        if p.effect() == Effect::Forbid {
            forbids.push_str(&p.to_string());
            forbids.push('\n');
            continue;
        }
        let mut annotations = std::collections::BTreeMap::new();
        for (k, v) in p.annotations() {
            if !RULE_ANNOTATIONS.contains(&k) {
                return Err(format!("{origin}: rule {name}: no annotation @{k} (rules know {})", RULE_ANNOTATIONS.join(", ")));
            }
            annotations.insert(k.to_owned(), v.to_owned());
        }
        let actions: Vec<String> = match p.action_constraint() {
            ActionConstraint::Any => all_actions.iter().map(|a| a.to_string()).collect(),
            ActionConstraint::Eq(u) => vec![u.id().unescaped().to_owned()],
            ActionConstraint::In(us) => us.iter().map(|u| u.id().unescaped().to_owned()).collect(),
        };
        let compartment = match p.resource_constraint() {
            ResourceConstraint::Eq(u) => u.id().unescaped().to_owned(),
            _ => "*".into(),
        };
        rules.push(RuleSpec { name, text: p.to_string(), actions, compartment, annotations });
    }
    Ok((rules, forbids))
}

/// A rule's permit with what cpt decided of it bound in: its id, mode, keys and sample
/// are conditions of the policy too, so the context cpt builds and the rule agree, and an
/// analysis sees the rule as it runs.
pub struct Bound {
    set: PolicySet,
    schema: Schema,
    pub text: String,
}

impl std::fmt::Debug for Bound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

/// `text` (one permit) with one more `when` clause.
pub fn bind(text: &str, condition: &str) -> String {
    let t = text.trim_end();
    let t = t.strip_suffix(';').unwrap_or(t);
    format!("{t}\nwhen {{ {condition} }};")
}

impl Bound {
    pub fn new(text: &str, origin: &str) -> Result<Self, String> {
        let set = PolicySet::from_str(text).map_err(|e| format!("{origin}: {e}"))?;
        let schema = validate(Kind::Pack, &set, origin)?;
        Ok(Bound { set, schema, text: text.to_owned() })
    }

    /// Whether the rule takes this request. An error is "no" (the person decides).
    pub fn allows(&self, actor: &str, action: &str, compartment: &str, context: Value) -> bool {
        let Ok(a) = uid("Cpt::Action", action) else { return false };
        let Ok(ctx) = Context::from_json_value(context, Some((&self.schema, &a))) else { return false };
        let (Ok(p), Ok(r)) = (uid("Cpt::Actor", actor), uid("Cpt::Compartment", compartment)) else { return false };
        let Ok(req) = Request::new(p, a, r, ctx, Some(&self.schema)) else { return false };
        let resp = Authorizer::new().is_authorized(&req, &self.set, &Entities::empty());
        resp.diagnostics().errors().next().is_none() && resp.decision() == Decision::Allow
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn decision(extra: Value) -> Value {
        let mut c = json!({ "decision": "share", "subject": "out/a.md->company-c", "what": "share", "rule": "r-1", "mode": "live",
                            "keys_named": 1, "sample_permille": 0, "minute": 600, "weekday": 2, "decided_today": 0,
                            "agreed_in_a_row": 0, "owners": [], "delete_data": false, "handed_over": false, "backed_up": false, "to": "company-c" });
        if let (Value::Object(c), Value::Object(e)) = (&mut c, extra) {
            c.extend(e);
        }
        c
    }

    #[test]
    fn the_example_pack_fits_the_schema() {
        let f = Forbids::parse(Kind::Pack, include_str!("../crates/cpt-services/templates/autonomy/fsa/fsa.example.cedar"), "example").unwrap();
        assert!(f.names.contains(&"disclosure-two-keys".to_string()));
    }

    #[test]
    fn forbid_only_and_schema_checked() {
        assert!(Forbids::parse(Kind::Pack, "permit (principal, action, resource);", "x").unwrap_err().contains("only forbid"));
        assert!(Forbids::parse(Kind::Pack, "forbid (principal, action, resource) when { context.nope == 1 };", "x").unwrap_err().contains("schema"));
        // A typo in an action name is caught too.
        assert!(Forbids::parse(Kind::Pack, "forbid (principal, action == Cpt::Action::\"shar\", resource);", "x").is_err());
    }

    #[test]
    fn forbids_take_away_and_name_themselves() {
        let f = Forbids::parse(
            Kind::Pack,
            r#"@id("two-keys") @reason("disclosures need two keys")
               forbid (principal, action in [Cpt::Action::"share", Cpt::Action::"release"], resource)
               unless { context.keys_named >= 2 };
               @id("night") @then("shadow")
               forbid (principal, action, resource) when { context.minute < 480 };"#,
            "pack",
        )
        .unwrap();
        assert_eq!(f.names, vec!["two-keys", "night"]);
        let p = ("Cpt::Actor", "program");
        let r = ("Cpt::Compartment", "company-b");
        let no = f.check(p, "share", r, decision(json!({}))).unwrap().unwrap();
        assert_eq!((no.by.clone(), no.shadow_only, no.reason.as_str()), (vec!["two-keys".to_string()], false, "disclosures need two keys"));
        assert!(f.check(p, "share", r, decision(json!({ "keys_named": 2 }))).unwrap().is_none());
        let night = f.check(p, "accept", r, decision(json!({ "decision": "accept", "minute": 60 }))).unwrap().unwrap();
        assert!(night.shadow_only);
    }
}
