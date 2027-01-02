//! Whether a rule covers an ask: pure matching of rules, scopes and operations.

use super::*;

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

/// `move`: a person's fact a program would record, not a state a matter would go to.
pub(super) fn names_fact(decision: &str, what: &str) -> bool {
    decision == "move" && what.starts_with(crate::matter::facts::FACT)
}

/// Whether `a` is an operation only a rule naming it in `what` takes. `update`: the update's
/// name (`crate::update`), so no rule written for every decision installs a build.
pub(super) fn opt_in(a: &Ask) -> bool {
    a.decision == "agreement"
        || a.decision == "filter"
        || a.decision == "update"
        || a.decision == "publish"
        || names_fact(a.decision, a.what)
        || OPT_IN.contains(&(a.decision, a.what))
}

/// Whether a rule for `decision` whose `what` has the entry `entry` (`None`: names nothing)
/// takes operation `what`, as [`matches`] has it.
pub fn names_operation(decision: &str, entry: Option<&str>, what: &str) -> bool {
    let a = Ask { decision, what, ..Default::default() };
    entry.map_or_else(|| !opt_in(&a), |w| names_what(w, &a))
}

pub(super) fn matches(r: &Rule, a: &Ask) -> bool {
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
        // act: a write that spends is only for a rule that says how much, and such a rule for
        // nothing else.
        && match (&r.spend, &a.spend) {
            (Some(most), Some(s)) => most.takes(s),
            (most, s) => most.is_none() && s.is_none(),
        }
        // record: a calendar rule starts only what was scheduled, an ad hoc rule only an ad
        // hoc recording no longer than it says.
        && (a.decision != "record"
            || match (r.adhoc_minutes, a.adhoc_minutes) {
                (None, None) => a.scheduled.is_some(),
                (Some(most), Some(asked)) => asked <= most,
                _ => false,
            })
        && (a.decision != "config" || crate::ext::file_in(&r.files, a.subject))
        // filter: all that was found, held or flagged, is what the rule lets through.
        && (a.decision != "filter" || (!a.to_name.is_empty() && a.to_name.iter().all(|f| r.what.contains(f))))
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

/// Agreements in a row, newest back, of a rule's shadow and sampled decisions since its mode
/// was last changed.
pub(super) fn agreed_in_a_row(l: &[Decided], rule: &str) -> u32 {
    let mut n = 0;
    for d in l.iter().rev().filter(|d| d.rule == rule && !d.before_mode_change && d.agreed.is_some()) {
        if d.agreed == Some(true) {
            n += 1;
        } else {
            break;
        }
    }
    n
}
