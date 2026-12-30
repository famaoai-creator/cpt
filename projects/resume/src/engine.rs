//! Core wait-and-resume orchestration over a pluggable [`Backend`].

use crate::briefing::{build_briefing, make_fence, TriggerBrief, WorkBrief};
use crate::model::{
    hold_matches, AnswerSourceFilter, ArtifactRef, ContinueAction, DispatchResult, Settings, TriggerSummary, WaitRecord, WaitStatus, WaitTrigger,
};
use crate::store::{self, LeaseStore};
use crate::{MAX_ACTIVE_WAITS_PER_COMPARTMENT, MAX_NOTE};
use cpt_client::Db;
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct CompartmentLocation {
    pub root: String,
    pub compartment: String,
    pub folder: String,
}

#[derive(Debug, Clone)]
pub struct QueueItem {
    pub id: String,
    pub compartment: String,
    pub state: String,
    pub carries: bool,
    pub answer: Option<String>,
    pub answer_source: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WorkInfo {
    pub id: String,
    pub compartment: String,
    pub goal: String,
    pub status: String,
    pub opened_sha256: String,
    pub matter_ended: Option<String>,
    pub rework_note: Option<String>,
    pub checkpoint_reason: Option<String>,
    pub checkpoint_tried: Option<String>,
    pub checkpoint_next: Option<String>,
    pub artifact_indices: Vec<usize>,
    pub artifact_paths: Vec<String>,
    pub asks: Vec<String>,
}

impl WorkInfo {
    pub fn brief(&self) -> WorkBrief {
        WorkBrief {
            id: self.id.clone(),
            goal: self.goal.clone(),
            status: self.status.clone(),
            rework_note: self.rework_note.clone(),
            checkpoint_reason: self.checkpoint_reason.clone(),
            checkpoint_tried: self.checkpoint_tried.clone(),
            checkpoint_next: self.checkpoint_next.clone(),
            artifacts: self.artifact_paths.clone(),
            asks: self.asks.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct DropObservation {
    pub rel_path: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone)]
pub struct OpenedWork {
    pub work_id: String,
    pub opened_sha256: String,
}

#[derive(Debug, Clone)]
pub struct AskResult {
    pub run_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SessionLaunch {
    pub run: String,
    pub status: String,
}

pub trait Backend {
    fn which_compartment(&self) -> Result<CompartmentLocation, String>;
    fn holds(&self) -> Result<Vec<String>, String>;
    fn queue_all(&self) -> Result<Vec<QueueItem>, String>;
    fn work_show(&self, id: &str) -> Result<WorkInfo, String>;
    fn work_accepted_artifacts(&self, specs: &[String]) -> Result<Vec<ArtifactRef>, String>;
    fn check_drop(&self, source: &str, name: &str) -> Result<Option<DropObservation>, String>;
    fn work_open(&self, goal: &str, artifacts: &[String], asks: &[String], source: Option<(&str, &str)>) -> Result<OpenedWork, String>;
    fn work_run(&self, id: &str) -> Result<Value, String>;
    fn ask(&self, role: &str, reference: &str, prompt: &str) -> Result<AskResult, String>;
    fn sessions_by_ref(&self, reference: &str) -> Result<Vec<SessionLaunch>, String>;
}

pub struct RegisterRequest {
    pub trigger: WaitTrigger,
    pub action: ContinueAction,
    pub note: Option<String>,
    pub expires_unix: Option<i64>,
}

pub fn register_wait(backend: &dyn Backend, db: &dyn Db, req: RegisterRequest, now_unix: i64) -> Result<WaitRecord, String> {
    req.trigger.validate()?;
    req.action.validate()?;
    if let Some(note) = &req.note {
        crate::model::validate_text("note", note, MAX_NOTE, true)?;
    }
    if let Some(exp) = req.expires_unix {
        if exp <= now_unix {
            return Err("expires_unix must be in the future".to_owned());
        }
    }

    let loc = backend.which_compartment()?;
    // Validate trigger preconditions upfront so dead waits are rejected immediately.
    match &req.trigger {
        WaitTrigger::Queue { question_id, .. } => {
            let items = backend.queue_all()?;
            let Some(item) = items.iter().find(|q| q.id == *question_id && q.compartment == loc.compartment) else {
                return Err(format!("question {question_id} not found in compartment {}", loc.compartment));
            };
            if item.carries {
                return Err("carried_question_requires_person".to_owned());
            }
            if item.state == "closed" && item.answer.is_none() {
                return Err(format!("question {question_id} is already closed without an answer"));
            }
        }
        WaitTrigger::WorkAccepted { work_id, opened_sha256 } => {
            let w = backend.work_show(work_id)?;
            if w.compartment != loc.compartment || w.opened_sha256 != *opened_sha256 {
                return Err(format!("trigger work {work_id} does not match compartment or opened_sha256"));
            }
            if w.status == "rejected" {
                return Err(format!("trigger work {work_id} is already rejected"));
            }
            if w.matter_ended.is_some() {
                return Err(format!("trigger work {work_id} belongs to an ended matter"));
            }
        }
        WaitTrigger::Drop { .. } => {}
    }
    match &req.action {
        ContinueAction::WorkRun { work_id, opened_sha256 } => {
            let w = backend.work_show(work_id)?;
            if w.compartment != loc.compartment || w.opened_sha256 != *opened_sha256 {
                return Err(format!("action work {work_id} does not match compartment or opened_sha256"));
            }
            if w.status != "open" {
                return Err(format!("work_run requires an open Work, got {}", w.status));
            }
        }
        ContinueAction::Ask { work_id: Some(work_id), work_opened_sha256: Some(opened_sha256), .. } => {
            let w = backend.work_show(work_id)?;
            if w.compartment != loc.compartment || w.opened_sha256 != *opened_sha256 {
                return Err(format!("context work {work_id} does not match compartment or opened_sha256"));
            }
        }
        _ => {}
    }

    let dedup_key = req.trigger.dedup_key();
    if let Some(existing) = store::find_active_duplicate(db, &loc.compartment, &loc.root, &dedup_key)? {
        if existing.action == req.action {
            return Ok(existing);
        }
        return Err(format!("an active wait ({}) already watches {dedup_key} with a different action", existing.id));
    }

    let active_count = store::count_active_waits(db, &loc.compartment)?;
    if active_count >= MAX_ACTIVE_WAITS_PER_COMPARTMENT {
        return Err(format!("compartment {} already has {active_count} active waits (limit {MAX_ACTIVE_WAITS_PER_COMPARTMENT})", loc.compartment));
    }

    let id = format!("wr-{}", cpt_client::random_hex(6).map_err(|e| e.to_string())?);
    let rec = WaitRecord {
        id,
        compartment: loc.compartment,
        managed_root: loc.root,
        trigger: req.trigger,
        action: req.action,
        status: WaitStatus::Waiting,
        note: req.note,
        created_unix: now_unix,
        updated_unix: now_unix,
        expires_unix: req.expires_unix,
        dispatch_ref: None,
        trigger_summary: None,
        result: None,
        blocked_reason: None,
        cancel_reason: None,
        retired_refs: Vec::new(),
    };
    store::insert_wait(db, &rec)?;
    Ok(rec)
}

#[derive(Debug, Default)]
pub struct TickReport {
    pub dispatched: Vec<Value>,
    pub waiting: usize,
    pub blocked: usize,
    pub cancelled: usize,
    pub expired: usize,
    pub failed: usize,
    pub warnings: Vec<String>,
    pub skipped_held: Vec<String>,
}

enum Eval {
    NotReady,
    Transient(String),
    Ready { summary: TriggerSummary, brief: TriggerBrief },
    Block { reason: String, summary: Option<TriggerSummary> },
    Cancel { reason: String },
}

fn is_transient_drop_error(err: &str) -> bool {
    err.contains("changed while being inspected")
}

fn evaluate_trigger(backend: &dyn Backend, rec: &WaitRecord, queue_items: &[QueueItem]) -> Result<Eval, String> {
    match &rec.trigger {
        WaitTrigger::Queue { question_id, require_source } => {
            let Some(item) = queue_items.iter().find(|q| q.id == *question_id && q.compartment == rec.compartment) else {
                return Ok(Eval::NotReady);
            };
            if item.carries {
                return Ok(Eval::Block {
                    reason: "carried_question_requires_person".to_owned(),
                    summary: Some(TriggerSummary { question_id: Some(item.id.clone()), answer_source: item.answer_source.clone(), ..Default::default() }),
                });
            }
            if item.state == "closed" && item.answer.is_none() {
                return Ok(Eval::Cancel { reason: "question_closed_without_answer".to_owned() });
            }
            if item.state != "answered" {
                return Ok(Eval::NotReady);
            }
            let Some(answer_text) = item.answer.as_deref() else {
                return Ok(Eval::NotReady);
            };
            if !require_source.matches(item.answer_source.as_deref()) {
                let got = item.answer_source.as_deref().unwrap_or("unknown");
                let want = match require_source {
                    AnswerSourceFilter::Any => "any",
                    AnswerSourceFilter::Operator => "operator",
                    AnswerSourceFilter::Agent => "agent",
                };
                return Ok(Eval::Block {
                    reason: format!("answer_source_mismatch: expected {want}, got {got}"),
                    summary: Some(TriggerSummary {
                        question_id: Some(item.id.clone()),
                        answer_source: item.answer_source.clone(),
                        answer_sha256: Some(cpt_client::sha256_hex(answer_text.as_bytes())),
                        ..Default::default()
                    }),
                });
            }
            let fence = make_fence(answer_text)?;
            let summary = TriggerSummary {
                question_id: Some(item.id.clone()),
                answer_source: item.answer_source.clone(),
                answer_sha256: Some(cpt_client::sha256_hex(answer_text.as_bytes())),
                ..Default::default()
            };
            let brief = TriggerBrief::QueueAnswer {
                question_id: item.id.clone(),
                answer_source: item.answer_source.clone(),
                answer_text: answer_text.to_owned(),
                fence,
            };
            Ok(Eval::Ready { summary, brief })
        }
        WaitTrigger::Drop { source, name } => {
            let obs = match backend.check_drop(source, name) {
                Ok(Some(obs)) => obs,
                Ok(None) => return Ok(Eval::NotReady),
                Err(err) if is_transient_drop_error(&err) => return Ok(Eval::Transient(err)),
                Err(err) => return Err(err),
            };
            let summary = TriggerSummary {
                drop_path: Some(obs.rel_path.clone()),
                drop_sha256: Some(obs.sha256.clone()),
                drop_bytes: Some(obs.bytes),
                ..Default::default()
            };
            let brief = TriggerBrief::DropFile { path: obs.rel_path, sha256: obs.sha256, bytes: obs.bytes };
            Ok(Eval::Ready { summary, brief })
        }
        WaitTrigger::WorkAccepted { work_id, opened_sha256 } => {
            let w = backend.work_show(work_id)?;
            if w.compartment != rec.compartment || w.opened_sha256 != *opened_sha256 {
                return Ok(Eval::Block { reason: "work_identity_changed".to_owned(), summary: None });
            }
            if w.matter_ended.is_some() {
                return Ok(Eval::Cancel { reason: "predecessor_work_matter_ended".to_owned() });
            }
            match w.status.as_str() {
                "rejected" => Ok(Eval::Cancel { reason: "predecessor_work_rejected".to_owned() }),
                "accepted" => {
                    let specs: Vec<String> = w.artifact_indices.iter().map(|i| format!("{work_id}:{i}")).collect();
                    let artifacts = if specs.is_empty() { Vec::new() } else { backend.work_accepted_artifacts(&specs)? };
                    let summary = TriggerSummary { predecessor_work: Some(work_id.clone()), predecessor_artifacts: artifacts.clone(), ..Default::default() };
                    let brief = TriggerBrief::WorkAccepted { work_id: work_id.clone(), artifacts };
                    Ok(Eval::Ready { summary, brief })
                }
                _ => Ok(Eval::NotReady),
            }
        }
    }
}

pub fn tick_compartment<L: LeaseStore + Clone + Send + 'static>(
    backend: &dyn Backend,
    lease_store: &L,
    db: &dyn Db,
    settings: &Settings,
    dry_run: bool,
    limit: usize,
    now_unix: i64,
) -> Result<TickReport, String> {
    let loc = backend.which_compartment()?;
    let holds = backend.holds()?;
    let mut report = TickReport::default();

    let all = store::list_waits(db, &loc.compartment, None)?;
    if all.is_empty() {
        return Ok(report);
    }

    if holds.iter().any(|h| hold_matches(h, &loc.compartment, None)) {
        report.skipped_held.push(loc.compartment.clone());
        for w in &all {
            match w.status {
                WaitStatus::Waiting => report.waiting += 1,
                WaitStatus::Blocked => report.blocked += 1,
                WaitStatus::Cancelled => report.cancelled += 1,
                WaitStatus::Failed => report.failed += 1,
                _ => {}
            }
        }
        return Ok(report);
    }

    let has_queue_waits = all.iter().any(|w| w.status == WaitStatus::Waiting && matches!(w.trigger, WaitTrigger::Queue { .. }));
    let queue_items = if has_queue_waits { backend.queue_all()? } else { Vec::new() };
    let cap = limit.min(settings.max_per_tick).max(1);
    let mut fired = 0usize;

    for rec in all {
        if rec.managed_root != loc.root {
            if rec.status == WaitStatus::Waiting && !dry_run {
                let _ = store::mark_blocked(db, &rec.id, "managed_root_mismatch", None, now_unix)?;
            }
            report.blocked += 1;
            continue;
        }
        match rec.status {
            WaitStatus::Done => continue,
            WaitStatus::Blocked => {
                report.blocked += 1;
                continue;
            }
            WaitStatus::Cancelled => {
                report.cancelled += 1;
                continue;
            }
            WaitStatus::Failed => {
                report.failed += 1;
                continue;
            }
            WaitStatus::Dispatching => {
                // Never auto-replay an in-flight or crashed dispatch.
                report.waiting += 1;
                continue;
            }
            WaitStatus::Waiting => {}
        }

        // Expiry check runs before hold/dispatch evaluation so expired waits never dispatch.
        if rec.expires_unix.is_some_and(|exp| now_unix >= exp) {
            if !dry_run {
                let _ = store::mark_cancelled(db, &rec.id, "wait_expired", now_unix)?;
            }
            report.cancelled += 1;
            report.expired += 1;
            continue;
        }

        if holds.iter().any(|h| hold_matches(h, &loc.compartment, Some(&rec.id))) {
            report.skipped_held.push(format!("{}/{}", loc.compartment, rec.id));
            report.waiting += 1;
            continue;
        }

        if fired >= cap {
            report.waiting += 1;
            continue;
        }

        let eval = match evaluate_trigger(backend, &rec, &queue_items) {
            Ok(e) => e,
            Err(err) => {
                if !dry_run {
                    let _ = store::mark_blocked(db, &rec.id, &err, None, now_unix)?;
                }
                report.blocked += 1;
                continue;
            }
        };

        match eval {
            Eval::NotReady => {
                report.waiting += 1;
            }
            Eval::Transient(err) => {
                report.warnings.push(format!("{}: {err}", rec.id));
                report.waiting += 1;
            }
            Eval::Block { reason, summary } => {
                if !dry_run {
                    let _ = store::mark_blocked(db, &rec.id, &reason, summary.as_ref(), now_unix)?;
                }
                report.blocked += 1;
            }
            Eval::Cancel { reason } => {
                if !dry_run {
                    let _ = store::mark_cancelled(db, &rec.id, &reason, now_unix)?;
                }
                report.cancelled += 1;
            }
            Eval::Ready { summary, brief } => {
                if dry_run {
                    fired += 1;
                    report.dispatched.push(json!({
                        "id": rec.id,
                        "compartment": rec.compartment,
                        "dry_run": true,
                        "would_dispatch": rec.action.label(),
                        "trigger": rec.trigger.label(),
                    }));
                    continue;
                }

                // Re-validate action target before claiming.
                let work_brief = match &rec.action {
                    ContinueAction::WorkRun { work_id, opened_sha256 } => {
                        let w = backend.work_show(work_id)?;
                        if w.compartment != loc.compartment || w.opened_sha256 != *opened_sha256 || w.status != "open" {
                            let _ = store::mark_blocked(db, &rec.id, "target_work_no_longer_open_or_changed", Some(&summary), now_unix)?;
                            report.blocked += 1;
                            continue;
                        }
                        None
                    }
                    ContinueAction::Ask { work_id: Some(work_id), work_opened_sha256: Some(opened_sha256), .. } => {
                        let w = backend.work_show(work_id)?;
                        if w.compartment != loc.compartment || w.opened_sha256 != *opened_sha256 {
                            let _ = store::mark_blocked(db, &rec.id, "context_work_identity_changed", Some(&summary), now_unix)?;
                            report.blocked += 1;
                            continue;
                        }
                        Some(w.brief())
                    }
                    _ => None,
                };

                // Trigger and target checks can take time. Honor a hold added
                // since the tick began, before acquiring the dispatch lease.
                if backend.holds()?.iter().any(|h| hold_matches(h, &loc.compartment, Some(&rec.id))) {
                    report.skipped_held.push(format!("{}/{}", loc.compartment, rec.id));
                    report.waiting += 1;
                    continue;
                }

                let dispatch_ref = format!("resume:{}:{}", rec.id, cpt_client::random_hex(8).map_err(|e| e.to_string())?);
                let Some(_lease) = store::claim_for_dispatch(lease_store, db, &rec.id, &dispatch_ref, &summary, now_unix, settings.lease_seconds)? else {
                    report.waiting += 1;
                    continue;
                };

                fired += 1;
                let source_sha256 = source_sha256_of(&rec.trigger, &summary);
                let (status, result) = execute_action(
                    backend,
                    &loc.compartment,
                    &rec.action,
                    work_brief.as_ref(),
                    &brief,
                    rec.note.as_deref(),
                    &dispatch_ref,
                    source_sha256.as_deref(),
                    rec.result.as_ref(),
                );
                store::finish_dispatch(db, &rec.id, &dispatch_ref, status, &result, now_unix)?;
                if status == WaitStatus::Failed {
                    report.failed += 1;
                }
                report.dispatched.push(json!({
                    "id": rec.id,
                    "compartment": rec.compartment,
                    "dispatch_ref": dispatch_ref,
                    "status": status.as_str(),
                    "action": rec.action.label(),
                    "trigger": rec.trigger.label(),
                    "opened_work": result.opened_work,
                    "run_id": result.run_id,
                    "error": result.error,
                }));
            }
        }
    }

    Ok(report)
}

fn source_sha256_of(trigger: &WaitTrigger, summary: &TriggerSummary) -> Option<String> {
    match trigger {
        WaitTrigger::Queue { .. } => summary.answer_sha256.clone(),
        WaitTrigger::Drop { .. } => summary.drop_sha256.clone(),
        WaitTrigger::WorkAccepted { opened_sha256, .. } => Some(opened_sha256.clone()),
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_action(
    backend: &dyn Backend,
    compartment: &str,
    action: &ContinueAction,
    work_brief: Option<&WorkBrief>,
    trigger_brief: &TriggerBrief,
    note: Option<&str>,
    dispatch_ref: &str,
    source_sha256: Option<&str>,
    prior_result: Option<&DispatchResult>,
) -> (WaitStatus, DispatchResult) {
    match action {
        ContinueAction::WorkRun { work_id, .. } => match backend.work_run(work_id) {
            Ok(_) => (WaitStatus::Done, DispatchResult::default()),
            Err(error) => (WaitStatus::Failed, DispatchResult { error: Some(error), ..Default::default() }),
        },
        ContinueAction::Ask { role, .. } => {
            let prompt = build_briefing(work_brief, trigger_brief, note);
            match backend.ask(role, dispatch_ref, &prompt) {
                Ok(res) => (WaitStatus::Done, DispatchResult { run_id: res.run_id, ..Default::default() }),
                Err(error) => (WaitStatus::Failed, DispatchResult { error: Some(error), ..Default::default() }),
            }
        }
        ContinueAction::OpenWork { goal, artifacts, asks, role } => {
            let opened = if let Some(prior) = prior_result.and_then(|r| match (&r.opened_work, &r.opened_sha256) {
                (Some(id), Some(sha)) => Some((id.clone(), sha.clone())),
                _ => None,
            }) {
                let (work_id, opened_sha256) = prior;
                match backend.work_show(&work_id) {
                    Ok(w) if w.compartment == compartment && w.opened_sha256 == opened_sha256 && w.status == "open" => OpenedWork { work_id, opened_sha256 },
                    Ok(w) => {
                        return (
                            WaitStatus::Failed,
                            DispatchResult {
                                opened_work: Some(work_id),
                                opened_sha256: Some(opened_sha256),
                                run_id: None,
                                error: Some(format!(
                                    "previously opened work is no longer open or changed identity (status={}, compartment={})",
                                    w.status, w.compartment
                                )),
                            },
                        );
                    }
                    Err(error) => {
                        return (
                            WaitStatus::Failed,
                            DispatchResult {
                                opened_work: Some(work_id),
                                opened_sha256: Some(opened_sha256),
                                run_id: None,
                                error: Some(format!("cannot verify previously opened work: {error}")),
                            },
                        );
                    }
                }
            } else {
                let source = source_sha256.filter(|s| cpt_client::is_sha256(s)).map(|sha| (dispatch_ref, sha));
                match backend.work_open(goal, artifacts, asks, source) {
                    Ok(o) => o,
                    Err(error) => return (WaitStatus::Failed, DispatchResult { error: Some(error), ..Default::default() }),
                }
            };
            let Some(role) = role else {
                return (
                    WaitStatus::Done,
                    DispatchResult { opened_work: Some(opened.work_id), opened_sha256: Some(opened.opened_sha256), ..Default::default() },
                );
            };
            let ctx = WorkBrief {
                id: opened.work_id.clone(),
                goal: goal.clone(),
                status: "open".to_owned(),
                artifacts: artifacts.clone(),
                asks: asks.clone(),
                ..Default::default()
            };
            let prompt = build_briefing(Some(&ctx), trigger_brief, note);
            match backend.ask(role, dispatch_ref, &prompt) {
                Ok(res) => (
                    WaitStatus::Done,
                    DispatchResult { opened_work: Some(opened.work_id), opened_sha256: Some(opened.opened_sha256), run_id: res.run_id, error: None },
                ),
                Err(error) => (
                    // Preserve opened_work / opened_sha256 so the operator never opens a duplicate blindly.
                    WaitStatus::Failed,
                    DispatchResult { opened_work: Some(opened.work_id), opened_sha256: Some(opened.opened_sha256), run_id: None, error: Some(error) },
                ),
            }
        }
    }
}

pub fn cancel_wait(db: &dyn Db, wait_id: &str, reason: &str, now_unix: i64) -> Result<WaitRecord, String> {
    crate::model::validate_text("reason", reason, MAX_NOTE, false)?;
    let rec = store::get_wait(db, wait_id)?.ok_or_else(|| format!("wait {wait_id} not found"))?;
    if !store::mark_cancelled(db, wait_id, reason, now_unix)? {
        return Err(format!("wait {wait_id} is {}; only waiting, blocked, or failed waits can be cancelled", rec.status.as_str()));
    }
    store::get_wait(db, wait_id)?.ok_or_else(|| format!("wait {wait_id} disappeared"))
}

/// Reset a crashed `dispatching`, `failed`, or `blocked` wait back to `waiting`, ONLY when:
/// - its lease has expired, AND
/// - `cpt sessions --ref <dispatch_ref>` confirms no launch is still `running`.
pub fn retry_wait<L: LeaseStore>(backend: &dyn Backend, lease_store: &L, db: &dyn Db, wait_id: &str, now_unix: i64) -> Result<WaitRecord, String> {
    let rec = store::get_wait(db, wait_id)?.ok_or_else(|| format!("wait {wait_id} not found"))?;
    if !matches!(rec.status, WaitStatus::Dispatching | WaitStatus::Failed | WaitStatus::Blocked) {
        return Err(format!("wait {wait_id} is {}; only dispatching, failed, or blocked waits can be retried", rec.status.as_str()));
    }
    let key = store::lease_key(wait_id);
    let lease = lease_store.lease_get(&key).map_err(|e| e.to_string())?;
    if store::lease_is_live(&lease, now_unix) {
        return Err(format!("wait {wait_id} still has a live dispatch lease"));
    }
    if let Some(old_ref) = &rec.dispatch_ref {
        let runs = backend.sessions_by_ref(old_ref)?;
        if runs.iter().any(|r| r.status == "running") {
            return Err(format!("wait {wait_id} still has a running session for {old_ref}; stop it first"));
        }
    }
    store::reset_for_retry(db, &rec, now_unix)?;
    store::get_wait(db, wait_id)?.ok_or_else(|| format!("wait {wait_id} disappeared"))
}
