//! 3-class self-healing diagnosis and shadow-rule improvement analysis.

use crate::model::{Diagnosis, ImprovementSuggestion, OpsState, RepairClass, RepairCounter, RepairStrategy, Settings};
use crate::observe::{ActView, HoldView, LoopView, Observation, WorkView};
use std::collections::BTreeSet;

/// Compartments that currently have an unsettled/unknown write (`cpt act`), which must not be auto-retried or auto-unheld.
pub fn blocked_compartments(obs: &Observation) -> BTreeSet<String> {
    obs.acts.iter().filter(|act| is_unsettled_act(act) && !act.compartment.is_empty()).map(|act| act.compartment.clone()).collect()
}

/// True when a breaker hold was triggered by a person disagreeing with a sampled decision.
pub fn is_person_disagreed_breaker(reason: &str) -> bool {
    reason.to_ascii_lowercase().contains("disagreed")
}

/// Inspect current tree metadata and ops history to produce bounded repair diagnoses and improvement suggestions.
pub fn diagnose(obs: &Observation, state: &OpsState, settings: &Settings, now: i64) -> (Vec<Diagnosis>, Vec<ImprovementSuggestion>) {
    let mut diagnoses = Vec::new();
    let blocked = blocked_compartments(obs);

    if let Some(error) = &obs.act_list_error {
        diagnoses.push(Diagnosis {
            target: "act-list".into(),
            compartment: None,
            class: RepairClass::Class3EscalatePerson,
            reason: format!("Cannot verify pending writes: {error}"),
            strategy: None,
            fingerprint: Some(fingerprint("observation", "act-list", "failed")),
        });
        return (diagnoses, Vec::new());
    }

    // 1. Class 3: Unknown / unsettled acts ALWAYS block automated actions in that compartment.
    for act in &obs.acts {
        if is_unsettled_act(act) {
            let fp = fingerprint("act-unknown", &act.act, act.waits.as_deref().unwrap_or("unknown"));
            diagnoses.push(Diagnosis {
                target: format!("act:{}", act.act),
                compartment: (!act.compartment.is_empty()).then(|| act.compartment.clone()),
                class: RepairClass::Class3EscalatePerson,
                reason: act.waits.clone().unwrap_or_else(|| "unsettled write outcome requires person confirmation".to_owned()),
                strategy: None,
                fingerprint: Some(fp),
            });
        }
    }

    // 2. Holds: person holds, disagreed breaker holds, unsettled-act compartment holds, and forbidden scopes stay Class 3.
    for hold in &obs.holds {
        diagnoses.push(diagnose_hold(hold, obs, &blocked, state, settings, now));
    }

    // 3. Loops & watch schedule health.
    if let Some(watch) = &obs.watch {
        if let Some(late) = &watch.late {
            let target = "loop-watch".to_owned();
            diagnoses.push(plan_class1_or_class2(
                &target,
                None,
                RepairStrategy::ReinstallWatchSchedule,
                format!("loop watch late: {late}"),
                state,
                settings,
                now,
            ));
        }
    }

    for lp in &obs.loops {
        if let Some(diag) = diagnose_loop(lp, &blocked, state, settings, now) {
            diagnoses.push(diag);
        }
    }

    // 4. Works: classify stuck, structural, auth, blocked, and transient errors.
    for w in &obs.works {
        if let Some(diag) = diagnose_work(w, &blocked, state, settings, now) {
            diagnoses.push(diag);
        }
    }

    // 5. Shadow-rule promotion suggestions from autonomy digest (consecutive agreements, unshadowed only).
    let suggestions = obs
        .digest_rules
        .iter()
        .filter(|r| r.mode == "shadow" && r.shadowed_by.is_none() && r.agreed_in_a_row >= settings.shadow_promote_min_agreed && r.disagreed == 0)
        .map(|r| ImprovementSuggestion {
            kind: "promote_shadow_rule".to_owned(),
            rule_id: r.id.clone(),
            decision: r.decision.clone(),
            compartment: r.compartment.clone(),
            agreed: r.agreed_in_a_row,
            summary: format!(
                "shadow 規則 '{}' ({} / {}) が {} 回連続一致（不同意 0）のため live 昇格候補です。",
                r.id, r.decision, r.compartment, r.agreed_in_a_row
            ),
        })
        .collect();

    (diagnoses, suggestions)
}

fn is_unsettled_act(act: &ActView) -> bool {
    act.requires_settlement
        .unwrap_or_else(|| act.outcome.as_deref() == Some("unknown") || act.next.as_deref().is_some_and(|n| n.starts_with("cpt act settle ")))
}

fn diagnose_hold(hold: &HoldView, obs: &Observation, blocked_compartments: &BTreeSet<String>, state: &OpsState, settings: &Settings, now: i64) -> Diagnosis {
    let target = format!("hold:{}", hold.scope);
    let comp = hold_compartment(&hold.scope, obs);
    if hold.by == "breaker" && !is_person_disagreed_breaker(&hold.reason) && settings.allows_auto_unhold(&hold.scope) {
        if let Some(c) = comp.as_ref().filter(|c| blocked_compartments.contains(*c)) {
            let fp = fingerprint("hold-blocked-act", &hold.scope, c);
            return Diagnosis {
                target,
                compartment: Some(c.clone()),
                class: RepairClass::Class3EscalatePerson,
                reason: format!("hold {} unhold blocked because compartment {} has an unsettled act", hold.scope, c),
                strategy: None,
                fingerprint: Some(fp),
            };
        }
        return plan_class1_or_class2(
            &target,
            comp,
            RepairStrategy::UnholdScope { scope: hold.scope.clone() },
            format!("breaker hold on {}: {}", hold.scope, hold.reason),
            state,
            settings,
            now,
        );
    }
    let fp = fingerprint("hold", &hold.scope, &hold.reason);
    Diagnosis {
        target,
        compartment: comp,
        class: RepairClass::Class3EscalatePerson,
        reason: format!("hold by {} on {}: {}", hold.by, hold.scope, hold.reason),
        strategy: None,
        fingerprint: Some(fp),
    }
}

fn diagnose_loop(lp: &LoopView, blocked_compartments: &BTreeSet<String>, state: &OpsState, settings: &Settings, now: i64) -> Option<Diagnosis> {
    let err_msg = lp.record.error.as_deref().unwrap_or_default();
    if is_auth_or_permission_error(err_msg) {
        return Some(Diagnosis {
            target: format!("loop:{}", lp.name),
            compartment: Some(lp.compartment.clone()),
            class: RepairClass::Class3EscalatePerson,
            reason: format!("loop {} auth/permission error: {}", lp.name, err_msg),
            strategy: None,
            fingerprint: Some(fingerprint("loop-auth", &lp.name, err_msg)),
        });
    }

    let never_started = lp.record.installed_at.is_some() && lp.record.started_at.is_none() && lp.stalled.is_some();
    if never_started {
        if blocked_compartments.contains(&lp.compartment) {
            return Some(Diagnosis {
                target: format!("loop-schedule:{}", lp.name),
                compartment: Some(lp.compartment.clone()),
                class: RepairClass::Class3EscalatePerson,
                reason: format!("loop {} schedule reinstall blocked because compartment {} has an unsettled act", lp.name, lp.compartment),
                strategy: None,
                fingerprint: Some(fingerprint("loop-blocked-act", &lp.name, &lp.compartment)),
            });
        }
        let target = format!("loop-schedule:{}", lp.name);
        let reason = lp.stalled.clone().unwrap_or_else(|| "loop installed but never started by OS".to_owned());
        return Some(plan_class1_or_class2(
            &target,
            Some(lp.compartment.clone()),
            RepairStrategy::ReinstallLoopSchedule { name: lp.name.clone() },
            reason,
            state,
            settings,
            now,
        ));
    }

    if lp.record.failures >= 2 || lp.stalled.is_some() {
        let reason = if !err_msg.is_empty() {
            err_msg.to_owned()
        } else {
            lp.stalled.clone().unwrap_or_else(|| format!("loop {} failed {} times", lp.name, lp.record.failures))
        };
        return Some(Diagnosis {
            target: format!("loop:{}", lp.name),
            compartment: Some(lp.compartment.clone()),
            class: RepairClass::Class2ImprovementIssue,
            reason: reason.clone(),
            strategy: None,
            fingerprint: Some(fingerprint("loop-fail", &lp.name, &reason)),
        });
    }

    None
}

fn diagnose_work(w: &WorkView, blocked_compartments: &BTreeSet<String>, state: &OpsState, settings: &Settings, now: i64) -> Option<Diagnosis> {
    if w.status != "open" {
        return None;
    }

    let err_msg = w.last_error.as_deref().unwrap_or_default();
    if is_auth_or_permission_error(err_msg) {
        return Some(Diagnosis {
            target: format!("work:{}", w.id),
            compartment: Some(w.compartment.clone()),
            class: RepairClass::Class3EscalatePerson,
            reason: format!("work {} blocked by auth/permission: {}", w.id, err_msg),
            strategy: None,
            fingerprint: Some(fingerprint("work-auth", &w.id, err_msg)),
        });
    }

    if w.stands == "stuck" {
        let reason = w.wants.clone().or_else(|| w.why.clone()).unwrap_or_else(|| "work rounds exhausted (stuck)".to_owned());
        return Some(Diagnosis {
            target: format!("work:{}", w.id),
            compartment: Some(w.compartment.clone()),
            class: RepairClass::Class2ImprovementIssue,
            reason: reason.clone(),
            strategy: None,
            fingerprint: Some(fingerprint("work-stuck", &w.id, &reason)),
        });
    }

    if err_msg.is_empty() {
        return None;
    }

    if is_structural_error(err_msg) || !is_transient_error(err_msg) {
        return Some(Diagnosis {
            target: format!("work:{}", w.id),
            compartment: Some(w.compartment.clone()),
            class: RepairClass::Class2ImprovementIssue,
            reason: err_msg.to_owned(),
            strategy: None,
            fingerprint: Some(fingerprint("work-structural", &w.id, err_msg)),
        });
    }

    if w.waits.is_some() {
        return None;
    }

    if blocked_compartments.contains(&w.compartment) {
        return Some(Diagnosis {
            target: format!("work:{}", w.id),
            compartment: Some(w.compartment.clone()),
            class: RepairClass::Class3EscalatePerson,
            reason: format!("work {} retry blocked because compartment {} has an unsettled act", w.id, w.compartment),
            strategy: None,
            fingerprint: Some(fingerprint("work-blocked-act", &w.id, &w.compartment)),
        });
    }

    Some(plan_class1_or_class2(
        &format!("work:{}", w.id),
        Some(w.compartment.clone()),
        RepairStrategy::RetryWork { id: w.id.clone() },
        err_msg.to_owned(),
        state,
        settings,
        now,
    ))
}

fn plan_class1_or_class2(
    target: &str,
    compartment: Option<String>,
    strategy: RepairStrategy,
    reason: String,
    state: &OpsState,
    settings: &Settings,
    now: i64,
) -> Diagnosis {
    let counter = state.repair_counts.get(target).cloned().unwrap_or_default();
    if counter.attempts >= settings.max_repairs_per_target {
        return Diagnosis {
            target: target.to_owned(),
            compartment,
            class: RepairClass::Class2ImprovementIssue,
            reason: format!("auto-repair budget exhausted ({}/{}): {}", counter.attempts, settings.max_repairs_per_target, reason),
            strategy: None,
            fingerprint: Some(fingerprint("budget-exhausted", target, &reason)),
        };
    }
    if in_cooldown(&counter, settings.repair_cooldown_seconds, now) {
        return Diagnosis {
            target: target.to_owned(),
            compartment,
            class: RepairClass::Class1AutoRepair,
            reason: format!("cooldown active before retry: {reason}"),
            strategy: Some(strategy),
            fingerprint: None,
        };
    }
    Diagnosis { target: target.to_owned(), compartment, class: RepairClass::Class1AutoRepair, reason, strategy: Some(strategy), fingerprint: None }
}

/// True when the repair counter is still waiting out exponential backoff.
pub fn in_cooldown(counter: &RepairCounter, base_cooldown: i64, now: i64) -> bool {
    if counter.attempts == 0 || base_cooldown <= 0 {
        return false;
    }
    let shift = counter.attempts.saturating_sub(1).min(6);
    let wait = base_cooldown.saturating_mul(1_i64 << shift);
    now < counter.last_attempt_at.saturating_add(wait)
}

pub fn scope_compartment(scope: &str) -> Option<String> {
    let (kind, rest) = scope.split_once(':')?;
    match kind {
        "compartment" => Some(rest.to_owned()),
        "recipe" | "source" | "process" | "matter" => rest.split('/').next().map(str::to_owned),
        "ext" => rest.split('/').nth(1).map(str::to_owned),
        _ => None,
    }
}

/// Resolve the compartment owning a hold scope, including `loop:<name>` via observed loop metadata.
pub fn hold_compartment(scope: &str, obs: &Observation) -> Option<String> {
    if let Some(c) = scope_compartment(scope) {
        return Some(c);
    }
    if let Some(loop_name) = scope.strip_prefix("loop:") {
        return obs.loops.iter().find(|l| l.name == loop_name).map(|l| l.compartment.clone());
    }
    None
}

fn is_auth_or_permission_error(msg: &str) -> bool {
    let l = msg.to_ascii_lowercase();
    ["auth", "login", "mfa", "unauthorized", "401", "403", "secret", "people_only", "permission denied", "credential"].iter().any(|k| l.contains(k))
}

fn is_transient_error(msg: &str) -> bool {
    let l = msg.to_ascii_lowercase();
    [
        "timeout",
        "timed out",
        "rate limit",
        "429",
        "502",
        "503",
        "504",
        "connection reset",
        "temporarily unavailable",
        "broken pipe",
        "econnreset",
        "econnrefused",
    ]
    .iter()
    .any(|k| l.contains(k))
}

fn is_structural_error(msg: &str) -> bool {
    let l = msg.to_ascii_lowercase();
    ["selector", "element not found", "schema", "parse error", "panic", "invalid", "not found"].iter().any(|k| l.contains(k))
}

pub fn fingerprint(kind: &str, target: &str, reason: &str) -> String {
    cpt_client::sha256_hex(format!("{kind}|{target}|{reason}").as_bytes())
}
