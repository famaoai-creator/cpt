//! Reconciler backend trait, CPT CLI backend, and idempotent action executor.

use crate::model::{ActionOutcome, DesiredLoop, OpsState, OutcomeStatus, PlanAction, RepairStrategy, Settings};
use crate::observe::{CompartmentView, ConfigFileView, IntakeScheduleView, Observation, WorkView};
use crate::planner::merge_loops_toml;
use crate::repair::{blocked_compartments, fingerprint, hold_compartment, in_cooldown};
use cpt_client::{Cpt, Error, OPERATOR};
use serde_json::{json, Value};
use std::path::Path;

/// Side-effecting backend abstraction for reconciling desired states and applying repairs.
pub trait OpsBackend {
    fn ensure_compartment(&self, name: &str) -> Result<Value, Error>;
    fn install_intake_schedule(&self, every_seconds: u64) -> Result<Value, Error>;
    fn put_loops_toml(&self, text: &str, if_sha256: Option<&str>) -> Result<Value, Error>;
    fn accept_config_file(&self, file: &str, sha256: &str) -> Result<Value, Error>;
    fn loop_schedule_show(&self, name: &str) -> Result<Value, Error>;
    fn install_loop_schedule(&self, name: &str) -> Result<Value, Error>;
    fn watch_schedule_show(&self) -> Result<Value, Error>;
    fn install_watch_schedule(&self) -> Result<Value, Error>;
    fn unhold(&self, scope: &str) -> Result<Value, Error>;
    fn run_work(&self, id: &str) -> Result<Value, Error>;
    fn open_work(&self, compartment_dir: &Path, goal: &str, artifact: &str, reference: &str) -> Result<Value, Error>;
    fn intake_put(&self, compartment: &str, source: &str, name: &str, text: &str) -> Result<Value, Error>;
    fn inform_person(&self, reference: &str, text: &str) -> Result<Option<Value>, Error>;
}

/// Real CPT CLI implementation of [`OpsBackend`].
pub struct RealCptBackend {
    cpt: Cpt,
    enable_dialog: bool,
}

impl RealCptBackend {
    pub fn new(cpt: Cpt, enable_dialog: bool) -> Self {
        Self { cpt, enable_dialog }
    }
}

impl OpsBackend for RealCptBackend {
    fn ensure_compartment(&self, name: &str) -> Result<Value, Error> {
        let out = self.cpt.call_text(&["new", name], 8192)?;
        Ok(json!({ "path": out.trim() }))
    }

    fn install_intake_schedule(&self, every_seconds: u64) -> Result<Value, Error> {
        let every_arg = format!("{every_seconds}s");
        let out = self.cpt.call_text(&["intake", "schedule", "install", "--every", &every_arg], 8192)?;
        Ok(json!({ "output": out.trim() }))
    }

    fn put_loops_toml(&self, text: &str, if_sha256: Option<&str>) -> Result<Value, Error> {
        self.cpt.config_put("loops.toml", text, if_sha256)
    }

    fn accept_config_file(&self, file: &str, sha256: &str) -> Result<Value, Error> {
        Ok(self.cpt.call(&["ext", "accept", file, "--sha256", sha256], "cpt.ext-accept/1")?.value)
    }

    fn loop_schedule_show(&self, name: &str) -> Result<Value, Error> {
        Ok(self.cpt.call(&["loop", "schedule", name, "show"], "cpt.loop-schedule/1")?.value)
    }

    fn install_loop_schedule(&self, name: &str) -> Result<Value, Error> {
        let out = self.cpt.call_text(&["loop", "schedule", name, "install"], 8192)?;
        Ok(json!({ "output": out.trim() }))
    }

    fn watch_schedule_show(&self) -> Result<Value, Error> {
        Ok(self.cpt.call(&["loop", "watch", "schedule", "show"], "cpt.loop-schedule/1")?.value)
    }

    fn install_watch_schedule(&self) -> Result<Value, Error> {
        let out = self.cpt.call_text(&["loop", "watch", "schedule", "install"], 8192)?;
        Ok(json!({ "output": out.trim() }))
    }

    fn unhold(&self, scope: &str) -> Result<Value, Error> {
        Ok(self.cpt.call(&["unhold", scope], "cpt.hold/1")?.value)
    }

    fn run_work(&self, id: &str) -> Result<Value, Error> {
        let Some((comp, work_id)) = id.split_once(':').filter(|(c, w)| !c.is_empty() && !w.is_empty()) else {
            return Err(Error { kind: "usage".into(), message: format!("work id {id:?} must be <compartment>:<work>") });
        };
        Ok(self.cpt.call(&["work", "run", "--compartment", comp, work_id], "cpt.work-run/1")?.value)
    }

    fn open_work(&self, compartment_dir: &Path, goal: &str, artifact: &str, reference: &str) -> Result<Value, Error> {
        let source_sha = cpt_client::sha256_hex(format!("{reference}\n{goal}").as_bytes());
        Ok(self
            .cpt
            .clone()
            .in_dir(compartment_dir)
            .call(&["work", "open", "--goal", goal, "--artifact", artifact, "--ref", reference, "--source-sha256", &source_sha], "cpt.work-open/1")?
            .value)
    }

    fn intake_put(&self, compartment: &str, source: &str, name: &str, text: &str) -> Result<Value, Error> {
        Ok(self.cpt.call(&["intake", "put", compartment, source, "--name", name, "--text", text], "cpt.intake-put/1")?.value)
    }

    fn inform_person(&self, reference: &str, text: &str) -> Result<Option<Value>, Error> {
        if !self.enable_dialog {
            return Ok(None);
        }
        match self.cpt.dialog("ops").inform_once(OPERATOR, reference, text) {
            Ok(asked) => Ok(Some(json!({ "asked": format!("{asked:?}") }))),
            Err(e) if e.kind == "not_found" || e.kind == "refused" => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Every mutating plan, including repairs, passes this check before touching a backend.
fn blocked_action(action: &PlanAction, obs: &Observation, settings: &Settings) -> Option<ActionOutcome> {
    let owner = |name: &str| obs.loops.iter().find(|l| l.name == name).map(|l| l.compartment.as_str());
    let hold_owner;
    let mut unresolved = false;
    let mut forbidden_hold = false;
    let (kind, target, scope): (&str, &str, Option<&str>) = match action {
        PlanAction::AskPerson { .. } => return None,
        PlanAction::EnsureCompartment { name } => ("ensure_compartment", name, Some(name)),
        PlanAction::EnsureIntakeSchedule { .. } => ("ensure_intake_schedule", "intake", None),
        PlanAction::EnsureLoop { desired } => ("ensure_loop", &desired.name, Some(&desired.compartment)),
        PlanAction::EnsureLoopSchedule { name } => {
            let c = owner(name);
            unresolved = c.is_none();
            ("ensure_loop_schedule", name, c)
        }
        PlanAction::DispatchIntakeDrop { compartment, .. } => ("dispatch_intake_drop", compartment, Some(compartment)),
        PlanAction::FileImprovementIssue { compartment, .. } => ("file_improvement_issue", compartment, Some(compartment)),
        PlanAction::OpenWork { compartment, .. } => ("open_work", compartment, Some(compartment)),
        PlanAction::RepairAndRetry { target, strategy, .. } => {
            let c = match strategy {
                RepairStrategy::RetryWork { id } => id.split_once(':').map(|(c, _)| c),
                RepairStrategy::ReinstallLoopSchedule { name } => owner(name),
                RepairStrategy::ReinstallWatchSchedule => None,
                RepairStrategy::UnholdScope { scope } => {
                    forbidden_hold = !settings.allows_auto_unhold(scope)
                        || !obs.holds.iter().any(|h| h.scope == *scope && h.by == "breaker" && !crate::repair::is_person_disagreed_breaker(&h.reason));
                    hold_owner = hold_compartment(scope, obs);
                    hold_owner.as_deref()
                }
            };
            unresolved = c.is_none() && !matches!(strategy, RepairStrategy::ReinstallWatchSchedule);
            ("repair_and_retry", target, c)
        }
    };
    let blocked = blocked_compartments(obs);
    let (code, detail) = if obs.act_list_error.is_some() {
        ("act_list_unavailable", "Cannot verify pending writes")
    } else if matches!(action, PlanAction::EnsureIntakeSchedule { .. })
        && obs.intake_schedule.as_ref().is_none_or(|s| s.query_error.is_some() || !matches!(s.registration.as_str(), "installed" | "absent"))
    {
        ("schedule_unavailable", "Cannot verify intake schedule registration")
    } else if forbidden_hold {
        ("person_unhold_required", "Hold requires a person")
    } else if unresolved || scope.is_some_and(|c| !cpt_client::name::ok(c)) {
        ("unknown_compartment", "Cannot resolve the target compartment")
    } else if scope.map_or(!blocked.is_empty(), |c| blocked.contains(c))
        || matches!(action, PlanAction::EnsureLoop { desired } if owner(&desired.name).is_some_and(|c| blocked.contains(c)))
    {
        ("unsettled_act", "An affected compartment has an unsettled act")
    } else {
        return None;
    };
    let mut result = outcome(kind, target, OutcomeStatus::NeedsPerson, detail);
    result.reason_code = Some(code.into());
    Some(result)
}

/// Reconcile one typed [`PlanAction`] against observed state, converting refusal/permission boundaries into NeedsPerson.
pub fn execute_action(
    action: &PlanAction,
    obs: &mut Observation,
    state: &mut OpsState,
    settings: &Settings,
    backend: &dyn OpsBackend,
    live: bool,
    now: i64,
) -> ActionOutcome {
    if let Some(block) = blocked_action(action, obs, settings) {
        if live {
            let _ = backend.inform_person(&format!("ops:blocked:{}:{}", block.action, block.target), &block.detail);
        }
        return block;
    }
    match action {
        PlanAction::EnsureCompartment { name } => {
            if obs.compartments.iter().any(|c| c.compartment == *name) {
                return outcome("ensure_compartment", name, OutcomeStatus::AlreadyConverged, "compartment exists");
            }
            if !live {
                return outcome("ensure_compartment", name, OutcomeStatus::Planned, "would create compartment");
            }
            match backend.ensure_compartment(name) {
                Ok(v) => {
                    let folder =
                        v["path"].as_str().filter(|s| !s.is_empty()).map(str::to_owned).unwrap_or_else(|| settings.root.join(name).display().to_string());
                    obs.compartments.push(CompartmentView { compartment: name.clone(), folder, ..Default::default() });
                    outcome("ensure_compartment", name, OutcomeStatus::Applied, "created compartment")
                }
                Err(e) => error_to_outcome("ensure_compartment", name, e),
            }
        }

        PlanAction::EnsureIntakeSchedule { every_seconds } => {
            if let Some(sched) = &obs.intake_schedule {
                if sched.installed && sched.every_seconds == *every_seconds {
                    return outcome("ensure_intake_schedule", &sched.name, OutcomeStatus::AlreadyConverged, format!("installed ({}s)", sched.every_seconds));
                }
            }
            if !live {
                return outcome("ensure_intake_schedule", "intake", OutcomeStatus::Planned, format!("would install intake schedule ({every_seconds}s)"));
            }
            match backend.install_intake_schedule(*every_seconds) {
                Ok(_) => {
                    obs.intake_schedule = Some(IntakeScheduleView {
                        name: obs.intake_schedule.as_ref().map(|s| s.name.clone()).unwrap_or_else(|| "intake".to_owned()),
                        every_seconds: *every_seconds,
                        installed: true,
                        registration: "installed".to_owned(),
                        query_error: None,
                    });
                    outcome("ensure_intake_schedule", "intake", OutcomeStatus::Applied, format!("installed intake schedule ({every_seconds}s)"))
                }
                Err(e) => error_to_outcome("ensure_intake_schedule", "intake", e),
            }
        }

        PlanAction::EnsureLoop { desired } => execute_ensure_loop(desired, obs, backend, live),

        PlanAction::EnsureLoopSchedule { name } => execute_ensure_loop_schedule(name, backend, live),

        PlanAction::DispatchIntakeDrop { compartment, source, name, text } => {
            let drop_key = fingerprint("intake-drop", &format!("{compartment}/{source}/{name}"), text);
            if state.delivered_drops.contains_key(&drop_key) {
                return outcome(
                    "dispatch_intake_drop",
                    &format!("{compartment}/{source}/{name}"),
                    OutcomeStatus::AlreadyConverged,
                    "intake drop already delivered",
                );
            }
            if !live {
                return outcome("dispatch_intake_drop", &format!("{compartment}/{source}/{name}"), OutcomeStatus::Planned, "would drop intake item");
            }
            let res =
                map_cpt_result("dispatch_intake_drop", &format!("{compartment}/{source}/{name}"), backend.intake_put(compartment, source, name, text), |v| {
                    format!("dropped item {}", v["path"].as_str().unwrap_or(name))
                });
            if res.status == OutcomeStatus::Applied {
                state.delivered_drops.insert(drop_key, now);
            }
            res
        }

        PlanAction::OpenWork { compartment, goal, artifact, reference } => {
            if let Some(existing) = obs.works.iter().find(|w| w.compartment == *compartment && w.goal == *goal) {
                return outcome("open_work", &existing.id, OutcomeStatus::AlreadyConverged, "matching work already present");
            }
            if !live {
                return outcome("open_work", compartment, OutcomeStatus::Planned, format!("would open work ({reference})"));
            }
            let dir = obs
                .compartments
                .iter()
                .find(|c| c.compartment == *compartment)
                .map(|c| std::path::PathBuf::from(&c.folder))
                .unwrap_or_else(|| settings.root.join(compartment));
            match backend.open_work(&dir, goal, artifact, reference) {
                Ok(v) => {
                    let work_id = v["work"].as_str().unwrap_or_default().to_owned();
                    if !work_id.is_empty() {
                        obs.works.push(WorkView {
                            id: format!("{compartment}:{work_id}"),
                            compartment: compartment.clone(),
                            work: work_id.clone(),
                            status: "open".to_owned(),
                            stands: "due".to_owned(),
                            goal: goal.clone(),
                            ..Default::default()
                        });
                    }
                    outcome("open_work", compartment, OutcomeStatus::Applied, format!("opened work {work_id}"))
                }
                Err(e) => error_to_outcome("open_work", compartment, e),
            }
        }

        PlanAction::RepairAndRetry { target, strategy, reason } => {
            let Some(res) = apply_repair_strategy(target, strategy, reason, state, settings, backend, live, now) else {
                return outcome("repair_and_retry", target, OutcomeStatus::Skipped, "waiting out repair cooldown or budget");
            };
            res
        }

        PlanAction::FileImprovementIssue { compartment, source, name, title, body, fingerprint } => {
            if state.filed_issues.contains_key(fingerprint) {
                return outcome("file_improvement_issue", fingerprint, OutcomeStatus::AlreadyConverged, "improvement issue already filed");
            }
            if !live {
                return outcome("file_improvement_issue", &format!("{compartment}/{source}"), OutcomeStatus::Planned, format!("would file issue: {title}"));
            }
            let full_text = format!("# {title}\n\nfingerprint: {fingerprint}\n\n{body}\n");
            let res =
                map_cpt_result("file_improvement_issue", &format!("{compartment}/{source}"), backend.intake_put(compartment, source, name, &full_text), |v| {
                    format!("filed issue {}", v["path"].as_str().unwrap_or(name))
                });
            if res.status == OutcomeStatus::Applied {
                state.filed_issues.insert(fingerprint.clone(), now);
            }
            res
        }

        PlanAction::AskPerson { key, title, hint } => {
            let msg = format!("{title}: {hint}");
            if !live {
                return outcome("ask_person", key, OutcomeStatus::NeedsPerson, msg);
            }
            let _ = backend.inform_person(&format!("ops:{key}"), &msg);
            outcome("ask_person", key, OutcomeStatus::NeedsPerson, msg)
        }
    }
}

fn execute_ensure_loop(desired: &DesiredLoop, obs: &mut Observation, backend: &dyn OpsBackend, live: bool) -> ActionOutcome {
    if obs.loops_config.as_ref().is_none_or(|c| c.exists && (c.text.is_none() || c.sha256.is_none())) {
        return outcome("ensure_loop", &desired.name, OutcomeStatus::NeedsPerson, "Cannot verify loops.toml");
    }
    let current = obs.loops_config.as_ref().and_then(|c| c.text.as_deref()).unwrap_or("");
    let if_sha = obs.loops_config.as_ref().and_then(|c| if c.exists { c.sha256.as_deref() } else { Some("") });
    let (merged, changed) = match merge_loops_toml(current, desired) {
        Ok(v) => v,
        Err(e) => return outcome("ensure_loop", &desired.name, OutcomeStatus::Failed, e),
    };

    if changed {
        if !live {
            return outcome("ensure_loop", &desired.name, OutcomeStatus::Planned, "would update loops.toml and accept");
        }
        let put_res = match backend.put_loops_toml(&merged, if_sha) {
            Ok(v) => v,
            Err(e) => return error_to_outcome("ensure_loop", &desired.name, e),
        };
        let sha = put_res["sha256"].as_str().unwrap_or_default();
        if sha.is_empty() {
            return outcome("ensure_loop", &desired.name, OutcomeStatus::Failed, "config put returned no sha256");
        }
        if let Err(e) = backend.accept_config_file("loops.toml", sha) {
            return error_to_outcome("ensure_loop", &desired.name, e);
        }
        obs.loops_config = Some(ConfigFileView { file: "loops.toml".to_owned(), exists: true, sha256: Some(sha.to_owned()), text: Some(merged) });
    }

    if desired.schedule {
        let sched = execute_ensure_loop_schedule(&desired.name, backend, live);
        if sched.status != OutcomeStatus::AlreadyConverged {
            return sched;
        }
    }

    if changed {
        outcome("ensure_loop", &desired.name, OutcomeStatus::Applied, "updated and accepted loops.toml")
    } else {
        outcome("ensure_loop", &desired.name, OutcomeStatus::AlreadyConverged, "loops.toml already converged")
    }
}

fn registration(response: Result<Value, Error>) -> Option<bool> {
    let v = response.ok()?;
    let installed = v["installed"].as_bool()?;
    if !v["query_error"].is_null() {
        return None;
    }
    match v.get("registration") {
        None => Some(installed),
        Some(r) if r == if installed { "installed" } else { "absent" } => Some(installed),
        _ => None,
    }
}

fn schedule_unavailable(action: &str, target: &str) -> ActionOutcome {
    let mut result = outcome(action, target, OutcomeStatus::NeedsPerson, "Cannot verify schedule registration");
    result.reason_code = Some("schedule_unavailable".into());
    result
}

fn execute_ensure_loop_schedule(name: &str, backend: &dyn OpsBackend, live: bool) -> ActionOutcome {
    match registration(backend.loop_schedule_show(name)) {
        Some(true) => return outcome("ensure_loop_schedule", name, OutcomeStatus::AlreadyConverged, "loop schedule installed"),
        None => return schedule_unavailable("ensure_loop_schedule", name),
        Some(false) => {}
    }
    if !live {
        return outcome("ensure_loop_schedule", name, OutcomeStatus::Planned, "would install loop schedule");
    }
    map_cpt_result("ensure_loop_schedule", name, backend.install_loop_schedule(name), |_| "installed loop schedule".to_owned())
}

/// Apply a Class 1 repair strategy if cooldown allows and compartment has no unsettled act, updating repair counters when executed live.
#[allow(clippy::too_many_arguments)]
fn apply_repair_strategy(
    target: &str,
    strategy: &RepairStrategy,
    reason: &str,
    state: &mut OpsState,
    settings: &Settings,
    backend: &dyn OpsBackend,
    live: bool,
    now: i64,
) -> Option<ActionOutcome> {
    let counter = state.repair_counts.get(target).cloned().unwrap_or_default();
    if counter.attempts >= settings.max_repairs_per_target || in_cooldown(&counter, settings.repair_cooldown_seconds, now) {
        return None;
    }
    let unavailable = match strategy {
        RepairStrategy::ReinstallLoopSchedule { name } => registration(backend.loop_schedule_show(name)).is_none(),
        RepairStrategy::ReinstallWatchSchedule => registration(backend.watch_schedule_show()).is_none(),
        _ => false,
    };
    if unavailable {
        return Some(schedule_unavailable("repair_and_retry", target));
    }
    if !live {
        return Some(outcome("repair_and_retry", target, OutcomeStatus::Planned, format!("would apply repair: {reason}")));
    }

    let res = match strategy {
        RepairStrategy::ReinstallLoopSchedule { name } => backend.install_loop_schedule(name),
        RepairStrategy::ReinstallWatchSchedule => backend.install_watch_schedule(),
        RepairStrategy::UnholdScope { scope } => backend.unhold(scope),
        RepairStrategy::RetryWork { id } => backend.run_work(id),
    };

    let entry = state.repair_counts.entry(target.to_owned()).or_default();
    entry.attempts = entry.attempts.saturating_add(1);
    entry.last_attempt_at = now;
    entry.last_reason = reason.to_owned();

    Some(map_cpt_result("repair_and_retry", target, res, |_| format!("applied repair (attempt {}): {reason}", entry.attempts)))
}

fn map_cpt_result(action: &str, target: &str, res: Result<Value, Error>, ok_msg: impl FnOnce(&Value) -> String) -> ActionOutcome {
    match res {
        Ok(v) => outcome(action, target, OutcomeStatus::Applied, ok_msg(&v)),
        Err(e) => error_to_outcome(action, target, e),
    }
}

fn error_to_outcome(action: &str, target: &str, err: Error) -> ActionOutcome {
    let status = if matches!(err.kind.as_str(), "people_only" | "refused") { OutcomeStatus::NeedsPerson } else { OutcomeStatus::Failed };
    let mut result = outcome(action, target, status, err.to_string());
    result.reason_code = Some(err.kind);
    result
}

fn outcome(action: &str, target: &str, status: OutcomeStatus, detail: impl Into<String>) -> ActionOutcome {
    ActionOutcome { reason_code: None, action: action.to_owned(), target: target.to_owned(), status, detail: detail.into() }
}
