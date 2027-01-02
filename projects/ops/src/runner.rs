//! High-level outer-loop orchestration (`say`, `tick`, `goals`, `status`, `init-snippets`).

use crate::model::{
    validate_goal_text, ActionOutcome, Goal, GoalStatus, OutcomeStatus, PlanAction, RepairClass, RepairEvent, Settings, TickReport, LEASE_TTL_SECONDS,
};
use crate::observe::{observe_tree, Observation};
use crate::planner::plan_goal;
use crate::reconcile::{execute_action, OpsBackend};
use crate::repair::{diagnose, fingerprint};
use crate::store::{update_state, StateStore};
use cpt_client::Cpt;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Register a new goal, compile its plan, optionally reconcile live, and persist to the operator store.
pub fn say(
    cpt: &Cpt,
    settings: &Settings,
    store: &dyn StateStore,
    backend: &dyn OpsBackend,
    goal_text: &str,
    dry_run: bool,
    now: i64,
) -> Result<Value, String> {
    let text = validate_goal_text(goal_text)?;
    let mut obs = observe_tree(cpt);
    let live = !dry_run;

    let (goal_id, mut working_state, base_drops, base_issues, base_repairs) = if live {
        let mut allocated = String::new();
        let snap = update_state(store, |s| {
            allocated = s.allocate_goal_id();
            Ok(())
        })?;
        let bd = snap.delivered_drops.clone();
        let bi = snap.filed_issues.clone();
        let br = snap.repair_counts.clone();
        (allocated, snap, bd, bi, br)
    } else {
        let mut s = store.load_state()?;
        let allocated = s.allocate_goal_id();
        (allocated, s, BTreeMap::new(), BTreeMap::new(), BTreeMap::new())
    };

    let (kind, desired, plan, mut warnings) = plan_goal(cpt, &goal_id, &text, &obs, settings);
    warnings.extend(obs.warnings.clone());

    let mut outcomes = Vec::new();
    for action in &plan.actions {
        outcomes.push(execute_action(action, &mut obs, &mut working_state, settings, backend, live, now));
    }

    let status = derive_goal_status(&outcomes, &plan.person_needs);
    let mut goal = Goal {
        id: goal_id,
        text,
        kind,
        status,
        desired,
        person_needs: plan.person_needs.clone(),
        linked_works: BTreeMap::new(),
        last_note: Some(plan.summary.clone()),
        created_at: now,
        updated_at: now,
    };
    link_works_from_obs(&mut goal, &obs);

    let result = json!({
        "schema": "cpt.ops-goal/1",
        "goal": goal,
        "plan": plan,
        "reconcile_outcomes": outcomes,
        "warnings": warnings,
    });

    if live {
        let new_drops = working_state.delivered_drops;
        let new_issues = working_state.filed_issues;
        let new_repairs = working_state.repair_counts;
        update_state(store, |latest| {
            latest.goals.push(goal.clone());
            for (k, v) in &new_drops {
                if !base_drops.contains_key(k) {
                    latest.delivered_drops.insert(k.clone(), *v);
                }
            }
            for (k, v) in &new_issues {
                if !base_issues.contains_key(k) {
                    latest.filed_issues.insert(k.clone(), *v);
                }
            }
            for (k, v) in &new_repairs {
                if base_repairs.get(k) != Some(v) {
                    latest.repair_counts.insert(k.clone(), v.clone());
                }
            }
            latest.prune_maps(now);
            Ok(())
        })?;
    }

    Ok(result)
}

/// Run one bounded outer-loop tick: acquire lease, reconcile goals, diagnose & heal 3 failure classes, release lease.
pub fn tick(cpt: &Cpt, settings: &Settings, store: &dyn StateStore, backend: &dyn OpsBackend, live: bool, now: i64) -> Result<TickReport, String> {
    let holder = format!("pid-{}", std::process::id());
    if live && !store.acquire_lease(&holder, now, LEASE_TTL_SECONDS)? {
        return Err("another cpt-ops tick already holds the lease".into());
    }
    let res = tick_inner(cpt, settings, store, backend, live, now);
    if live {
        let _ = store.release_lease(&holder);
    }
    res
}

fn tick_inner(cpt: &Cpt, settings: &Settings, store: &dyn StateStore, backend: &dyn OpsBackend, live: bool, now: i64) -> Result<TickReport, String> {
    let mut obs = observe_tree(cpt);
    let mut state = store.load_state()?;
    let base_drops = state.delivered_drops.clone();
    let base_issues = state.filed_issues.clone();
    let base_repairs = state.repair_counts.clone();

    let mut reconcile_outcomes = Vec::new();
    let mut goal_updates: Vec<(String, GoalStatus, BTreeMap<String, String>)> = Vec::new();
    let mut goals_checked = 0usize;

    let goal_indices: Vec<usize> =
        state.goals.iter().enumerate().filter(|(_, g)| !matches!(g.status, GoalStatus::Paused | GoalStatus::Done)).map(|(i, _)| i).collect();

    for idx in goal_indices {
        goals_checked += 1;
        let desired = state.goals[idx].desired.clone();
        let mut goal_outcomes = Vec::new();

        for name in &desired.compartments {
            goal_outcomes.push(execute_action(&PlanAction::EnsureCompartment { name: name.clone() }, &mut obs, &mut state, settings, backend, live, now));
        }
        if let Some(sched) = &desired.intake_schedule {
            goal_outcomes.push(execute_action(
                &PlanAction::EnsureIntakeSchedule { every_seconds: sched.every_seconds },
                &mut obs,
                &mut state,
                settings,
                backend,
                live,
                now,
            ));
        }
        for lp in &desired.loops {
            goal_outcomes.push(execute_action(&PlanAction::EnsureLoop { desired: lp.clone() }, &mut obs, &mut state, settings, backend, live, now));
        }
        for name in &desired.loop_schedules {
            goal_outcomes.push(execute_action(&PlanAction::EnsureLoopSchedule { name: name.clone() }, &mut obs, &mut state, settings, backend, live, now));
        }
        for drop in &desired.intake_drops {
            goal_outcomes.push(execute_action(
                &PlanAction::DispatchIntakeDrop {
                    compartment: drop.compartment.clone(),
                    source: drop.source.clone(),
                    name: drop.name.clone(),
                    text: drop.text.clone(),
                },
                &mut obs,
                &mut state,
                settings,
                backend,
                live,
                now,
            ));
        }
        for w in &desired.works {
            // A delayed retry must not silently switch routes or lose a prerequisite.
            if let Some(key) = &desired.work_route {
                let valid = settings.work_routes.get(key).is_some_and(|r| {
                    r.compartment == w.compartment
                        && r.artifact == w.artifact
                        && obs.compartments.iter().any(|c| {
                            c.compartment == r.compartment && c.error.is_none() && r.requires.as_ref().is_none_or(|required| c.allow.contains(required))
                        })
                });
                if !valid {
                    let mut blocked = execute_action(
                        &PlanAction::AskPerson {
                            key: format!("route:{}", w.reference),
                            title: format!("Check route @{key}"),
                            hint: "The route, compartment, artifact or required connection is unavailable or changed.".into(),
                        },
                        &mut obs,
                        &mut state,
                        settings,
                        backend,
                        live,
                        now,
                    );
                    blocked.reason_code = Some("route_unavailable".into());
                    goal_outcomes.push(blocked);
                    continue;
                }
            }
            goal_outcomes.push(execute_action(
                &PlanAction::OpenWork {
                    compartment: w.compartment.clone(),
                    goal: w.goal.clone(),
                    artifact: w.artifact.clone(),
                    reference: w.reference.clone(),
                },
                &mut obs,
                &mut state,
                settings,
                backend,
                live,
                now,
            ));
        }

        let new_status = derive_goal_status(&goal_outcomes, &state.goals[idx].person_needs);
        let mut goal_copy = state.goals[idx].clone();
        link_works_from_obs(&mut goal_copy, &obs);
        goal_updates.push((goal_copy.id.clone(), new_status, goal_copy.linked_works));
        reconcile_outcomes.extend(goal_outcomes);
    }

    let (diagnoses, suggestions) = diagnose(&obs, &state, settings, now);
    let active_targets: BTreeSet<String> = diagnoses.iter().map(|d| d.target.clone()).collect();
    let mut repair_outcomes = Vec::new();
    let mut new_repair_events = Vec::new();

    for d in &diagnoses {
        let out = match d.class {
            RepairClass::Class1AutoRepair => {
                if let Some(strategy) = &d.strategy {
                    execute_action(
                        &PlanAction::RepairAndRetry { target: d.target.clone(), strategy: strategy.clone(), reason: d.reason.clone() },
                        &mut obs,
                        &mut state,
                        settings,
                        backend,
                        live,
                        now,
                    )
                } else {
                    ActionOutcome {
                        reason_code: None,
                        action: "repair_and_retry".to_owned(),
                        target: d.target.clone(),
                        status: OutcomeStatus::Skipped,
                        detail: d.reason.clone(),
                    }
                }
            }
            RepairClass::Class2ImprovementIssue => {
                let fp = d.fingerprint.clone().unwrap_or_else(|| fingerprint("issue", &d.target, &d.reason));
                if let (Some(comp), Some(src)) = (&settings.improve_compartment, &settings.improve_source) {
                    let name = format!("ops-{}.md", &fp[..12]);
                    let title = format!("[cpt-ops] {}", d.target);
                    let body = format!("target: {}\ncompartment: {}\nreason: {}", d.target, d.compartment.as_deref().unwrap_or("-"), d.reason);
                    execute_action(
                        &PlanAction::FileImprovementIssue { compartment: comp.clone(), source: src.clone(), name, title, body, fingerprint: fp },
                        &mut obs,
                        &mut state,
                        settings,
                        backend,
                        live,
                        now,
                    )
                } else {
                    execute_action(
                        &PlanAction::AskPerson {
                            key: format!("improve:{}", &fp[..12]),
                            title: format!("改善対応が必要です ({})", d.target),
                            hint: format!("{}（improve_compartment / improve_source 未設定のため通知）", d.reason),
                        },
                        &mut obs,
                        &mut state,
                        settings,
                        backend,
                        live,
                        now,
                    )
                }
            }
            RepairClass::Class3EscalatePerson => {
                let fp = d.fingerprint.clone().unwrap_or_else(|| fingerprint("escalate", &d.target, &d.reason));
                execute_action(
                    &PlanAction::AskPerson {
                        key: format!("escalate:{}", &fp[..12]),
                        title: format!("人の確認が必要です ({})", d.target),
                        hint: d.reason.clone(),
                    },
                    &mut obs,
                    &mut state,
                    settings,
                    backend,
                    live,
                    now,
                )
            }
        };

        if live && matches!(out.status, OutcomeStatus::Applied | OutcomeStatus::NeedsPerson | OutcomeStatus::Failed) {
            new_repair_events.push(RepairEvent { at: now, target: d.target.clone(), class: d.class, status: out.status.clone(), detail: out.detail.clone() });
        }
        repair_outcomes.push(out);
    }

    let report = TickReport {
        schema: "cpt.ops-tick/1".to_owned(),
        at: now,
        live,
        goals_checked,
        reconcile_outcomes,
        diagnoses,
        repair_outcomes,
        suggestions,
        warnings: obs.warnings,
    };

    if live {
        let report_val = serde_json::to_value(&report).map_err(|e| e.to_string())?;
        let updated_drops = state.delivered_drops;
        let updated_issues = state.filed_issues;
        let updated_repairs = state.repair_counts;
        update_state(store, |latest| {
            for (gid, new_status, linked) in &goal_updates {
                if let Some(g) = latest.goals.iter_mut().find(|g| g.id == *gid) {
                    if !matches!(g.status, GoalStatus::Paused | GoalStatus::Done) {
                        g.status = *new_status;
                        g.updated_at = now;
                        g.linked_works.extend(linked.iter().map(|(k, v)| (k.clone(), v.clone())));
                    }
                }
            }
            if report.warnings.is_empty() {
                latest.repair_counts.retain(|k, _| active_targets.contains(k));
            }
            for (k, v) in &updated_repairs {
                if base_repairs.get(k) != Some(v) && active_targets.contains(k) {
                    latest.repair_counts.insert(k.clone(), v.clone());
                }
            }
            for (k, v) in &updated_issues {
                if !base_issues.contains_key(k) {
                    latest.filed_issues.insert(k.clone(), *v);
                }
            }
            for (k, v) in &updated_drops {
                if !base_drops.contains_key(k) {
                    latest.delivered_drops.insert(k.clone(), *v);
                }
            }
            for ev in &new_repair_events {
                latest.push_repair_event(ev.clone());
            }
            latest.last_tick = Some(report_val.clone());
            latest.prune_maps(now);
            Ok(())
        })?;
    }

    Ok(report)
}

pub fn list_goals(store: &dyn StateStore) -> Result<Value, String> {
    let state = store.load_state()?;
    Ok(json!({ "schema": "cpt.ops-goals/1", "items": state.goals }))
}

pub fn show_goal(store: &dyn StateStore, id: &str) -> Result<Value, String> {
    let state = store.load_state()?;
    let goal = state.goals.into_iter().find(|g| g.id == id).ok_or_else(|| format!("goal {id:?} not found"))?;
    Ok(json!({ "schema": "cpt.ops-goal/1", "goal": goal }))
}

pub fn set_goal_status(store: &dyn StateStore, id: &str, status: GoalStatus, now: i64) -> Result<Value, String> {
    let mut updated_goal: Option<Goal> = None;
    update_state(store, |state| {
        let goal = state.goals.iter_mut().find(|g| g.id == id).ok_or_else(|| format!("goal {id:?} not found"))?;
        goal.status = status;
        goal.updated_at = now;
        updated_goal = Some(goal.clone());
        Ok(())
    })?;
    Ok(json!({ "schema": "cpt.ops-goal/1", "goal": updated_goal }))
}

pub fn status_snapshot(cpt: &Cpt, settings: &Settings, store: &dyn StateStore, now: i64) -> Result<Value, String> {
    let obs = observe_tree(cpt);
    let state = store.load_state()?;
    let (diagnoses, suggestions) = diagnose(&obs, &state, settings, now);
    Ok(json!({
        "schema": "cpt.ops-status/1",
        "at": now,
        "goals": state.goals,
        "health": {
            "compartments": obs.compartments.len(),
            "loops": obs.loops.len(),
            "holds": obs.holds.len(),
            "works": obs.works.len(),
            "acts": obs.acts.len(),
            "queue_open": obs.queue_open,
            "diagnoses": diagnoses,
        },
        "suggestions": suggestions,
        "last_tick": state.last_tick,
        "warnings": obs.warnings,
    }))
}

/// Generate copyable operator setup snippets (`ext/ops.toml`, `autonomy.toml` outer-loop rules, `loops.toml` entry).
pub fn init_snippets(root: &Path, cpt_path: &Path, ops_bin: &Path) -> String {
    let root_s = root.display();
    let cpt_s = cpt_path.display();
    let ops_s = ops_bin.display();
    format!(
        r#"# 1) <config>/ext/ops.toml（配置後に端末で `cpt ext accept`）
root = "{root_s}"
max_repairs_per_target = 3
repair_cooldown_seconds = 300
shadow_promote_min_agreed = 10
auto_unhold_scopes = ["loop:"]
enable_dialog = true
# improve_compartment = "cpt-dev"
# improve_source = "issues"
# browser_compartment = "self"
# planner_compartment = "self"
# planner_role = "coordinator"

[cpt]
scopes = ["operator"]

# 2) <config>/autonomy.toml に追記する Outer Loop 向け委任ルール（追記後に端末で `cpt autonomy accept`）
[[rule]]
decision = "schedule"
compartment = "*"
mode = "live"

[[rule]]
decision = "config"
compartment = "*"
files = ["loops.toml"]
mode = "live"

[[rule]]
decision = "dispatch"
compartment = "*"
mode = "live"

[[rule]]
decision = "unhold"
compartment = "*"
what = ["loop:*"]
mode = "live"

[[rule]]
decision = "new"
compartment = "*"
until_max_days = 365
mode = "live"

# 3) <config>/loops.toml に追加して Outer Loop を定期実行する場合（設定後に `cpt loop schedule ops-outer install`）
[loop.ops-outer]
compartment = "self"
program = "{ops_s}"
args = ["--settings", "{cpt_s}", "tick", "--live", "--json"]
every = "5m"
"#
    )
}

fn derive_goal_status(outcomes: &[ActionOutcome], needs: &[crate::model::PersonNeed]) -> GoalStatus {
    if outcomes.iter().any(|o| o.status == OutcomeStatus::Failed) {
        return GoalStatus::Degraded;
    }
    if !needs.is_empty() || outcomes.iter().any(|o| o.status == OutcomeStatus::NeedsPerson) {
        return GoalStatus::WaitingPerson;
    }
    GoalStatus::Active
}

fn link_works_from_obs(goal: &mut Goal, obs: &Observation) {
    for dw in &goal.desired.works {
        if let Some(w) = obs.works.iter().find(|w| w.compartment == dw.compartment && w.goal == dw.goal) {
            goal.linked_works.insert(dw.reference.clone(), w.id.clone());
        }
    }
}
