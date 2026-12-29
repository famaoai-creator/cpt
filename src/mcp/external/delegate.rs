//! Progress notifications and async job lifecycle for external MCP `delegate`.
//!
//! Security invariants:
//! * Progress notifications and running-job status NEVER expose `AskEvent::Text`,
//!   `AskEvent::Tool.title`, or `TurnEnded.error`, so nothing bypasses origin
//!   withholding or cpt's `send` filter.
//! * Both synchronous and asynchronous `delegate` results pass through the single
//!   outbound gate (`finish_delegate`).
//! * Async jobs are bound to `(grant_id, compartment, destination)` and re-checked
//!   for revocation/hold before results are returned on `poll`.

use super::{pretty, ExternalServer, Live, MAX_DELEGATE_TASK_BYTES};
use crate::ask::{self, AskEvent};
use crate::external;
use crate::label::CompartmentId;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const MAX_ACTIVE_JOBS: usize = 4;
const MAX_FINISHED_JOBS: usize = 16;
const MAX_POLL_WAIT_SECS: u64 = 30;
const MAX_PROGRESS_TOKEN_BYTES: usize = 128;

fn valid_job_id(id: &str) -> bool {
    id.starts_with("dj-") && id.len() > 3 && id.len() <= 32 && id[3..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Static label for one `AskEvent` — never copies untrusted agent text or tool titles.
fn progress_message(ev: &AskEvent) -> Option<&'static str> {
    match ev {
        AskEvent::TurnStarted { .. } => Some("turn started"),
        AskEvent::Tool { status, .. } => match status.as_str() {
            "started" => Some("tool started"),
            "completed" => Some("tool completed"),
            "failed" => Some("tool failed"),
            _ => Some("tool update"),
        },
        AskEvent::Text(_) => Some("generating response"),
        AskEvent::TurnEnded { error: Some(_), .. } => Some("turn ended with error"),
        AskEvent::TurnEnded { error: None, .. } => Some("turn completed"),
    }
}

/// Extract a validated MCP `progressToken` from request `params._meta.progressToken`.
pub(super) fn progress_token(msg: &Value) -> Option<Value> {
    let tok = msg.get("params")?.get("_meta")?.get("progressToken")?;
    match tok {
        Value::String(s) if crate::name::line_ok(s, MAX_PROGRESS_TOKEN_BYTES) => Some(tok.clone()),
        Value::Number(n) if n.is_i64() || n.is_u64() => Some(tok.clone()),
        _ => None,
    }
}

fn emit_progress(notify: &mut dyn FnMut(Value), token: Option<&Value>, progress: u64, message: &'static str) {
    let Some(token) = token else { return };
    notify(json!({
        "jsonrpc": "2.0",
        "method": "notifications/progress",
        "params": {
            "progressToken": token,
            "progress": progress,
            "message": message,
        }
    }));
}

#[derive(Clone)]
enum JobState {
    Running,
    Completed(Value),
    Failed(String),
    Cancelled,
}

impl JobState {
    // finish_delegate may still be computing when a poll or cancel marks
    // the job cancelled. Publish only under the same mutex as cancellation.
    fn publish(&mut self, result: Self) {
        if matches!(self, Self::Running) {
            *self = result;
        }
    }
}

struct Job {
    grant_id: String,
    compartment: CompartmentId,
    destination: String,
    llm: String,
    started: Instant,
    finished_at: Option<Instant>,
    steps: Arc<AtomicU64>,
    cancel: crate::stdio_rpc::Cancel,
    state: Arc<(Mutex<JobState>, Condvar)>,
    join: Option<JoinHandle<()>>,
}

impl Job {
    fn is_running(&self) -> bool {
        matches!(*self.state.0.lock().unwrap_or_else(|e| e.into_inner()), JobState::Running)
    }

    fn matches(&self, live: &Live) -> bool {
        self.grant_id == live.grant.id && self.compartment == live.grant.compartment && self.destination == live.grant.destination
    }

    fn set_state(&self, next: JobState) {
        let mut guard = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
        *guard = next;
        self.state.1.notify_all();
    }
}

/// Owned registry of background `delegate` jobs for one `ExternalServer`.
/// Cancels and joins all running threads on `Drop` so no `cpt run` orphans.
#[derive(Default)]
pub(super) struct DelegateJobs {
    jobs: Mutex<BTreeMap<String, Job>>,
}

impl DelegateJobs {
    pub(super) fn shutdown(&self) {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let mut joins = Vec::new();
        for job in jobs.values_mut() {
            job.cancel.set();
            if job.is_running() {
                job.set_state(JobState::Cancelled);
            }
            if let Some(j) = job.join.take() {
                joins.push(j);
            }
        }
        drop(jobs);
        for j in joins {
            let _ = j.join();
        }
    }

    fn prune_finished(jobs: &mut BTreeMap<String, Job>) {
        let mut finished: Vec<(String, Instant)> =
            jobs.iter().filter_map(|(id, j)| if !j.is_running() { Some((id.clone(), j.finished_at.unwrap_or(j.started))) } else { None }).collect();
        if finished.len() <= MAX_FINISHED_JOBS {
            return;
        }
        finished.sort_by_key(|(_, ts)| *ts);
        let to_remove = finished.len().saturating_sub(MAX_FINISHED_JOBS);
        for (id, _) in finished.into_iter().take(to_remove) {
            if let Some(mut old) = jobs.remove(&id) {
                if let Some(j) = old.join.take() {
                    let _ = j.join();
                }
            }
        }
    }
}

impl Drop for DelegateJobs {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Shared outbound disclosure gate and audit step for both sync and async `delegate`.
#[allow(clippy::too_many_arguments)]
fn finish_delegate(
    root: &Path,
    config: &Path,
    state_dir: &Path,
    grant_id: &str,
    compartment: &CompartmentId,
    destination: &str,
    role: Option<&str>,
    effective_role: Option<&str>,
    asked: ask::Asked,
) -> Result<Value, String> {
    let turn = asked.turns.first();
    let raw_answer = turn.map(|t| t.answer.as_str()).unwrap_or("");
    let turn_error = turn.and_then(|t| t.error.clone());

    // Everything of the turn that the session chose the words of leaves through one gate: the
    // answer, the turn's error, and the paths and reasons in the facts.
    let facts = &asked.facts;
    let mut disclosed = raw_answer.to_owned();
    if let Some(e) = &turn_error {
        disclosed.push('\n');
        disclosed.push_str(e);
    }
    if !(facts.written.is_empty() && facts.denied.is_empty() && facts.read_from_others.is_empty()) {
        disclosed.push('\n');
        disclosed.push_str(&json!({ "written": facts.written, "denied": facts.denied, "read_from_others": facts.read_from_others }).to_string());
    }
    // Outbound disclosure gate: origins first, then cpt's send filter.
    let blocked_origins = external::check_origins_for_destination(root, compartment, destination, &asked.facts.derived_from)?;
    let (answer_out, answer_withheld, withheld_reason, filter_verdict, findings) = if !blocked_origins.is_empty() {
        (
            Value::Null,
            true,
            Some(format!("answer carries data from {} which does not allow egress to '{destination}'", blocked_origins.join(", "))),
            Value::Null,
            json!([]),
        )
    } else {
        let outcome = crate::filter::check(
            root,
            config,
            state_dir,
            compartment,
            "send",
            disclosed.as_bytes(),
            json!({ "tool": "external_delegate", "grant": grant_id, "destination": destination, "run": asked.run }),
        )?;
        if outcome.verdict >= crate::filter::Verdict::Hold {
            (Value::Null, true, Some(format!("answer withheld by send filter ({:?})", outcome.verdict)), json!(outcome.verdict), json!(outcome.findings))
        } else {
            (json!(raw_answer), false, None, json!(outcome.verdict), json!(outcome.findings))
        }
    };

    // What is withheld is withheld whole: the error and the facts' paths go with the answer,
    // and only how many there were, and whose information the turn took in, are said.
    let (error_out, facts_out) = if answer_withheld {
        (
            Value::Null,
            json!({
                "written": [], "denied": [], "read_from_others": [], "derived_from": facts.derived_from,
                "withheld": { "error": turn_error.is_some(), "written": facts.written.len(), "denied": facts.denied.len(), "read_from_others": facts.read_from_others.len() },
            }),
        )
    } else {
        (json!(turn_error), json!(facts))
    };

    let event = json!({
        "tool": "delegate",
        "access": "delegate",
        "grant": grant_id,
        "destination": destination,
        "compartment": compartment,
        "role": role,
        "allowed": true,
        "reason": withheld_reason,
        "run": asked.run,
        "llm": asked.llm,
        "effective_role": effective_role,
        "answer_withheld": answer_withheld,
        "derived_from": asked.facts.derived_from,
    });
    crate::audit::append(root, &event).map_err(|e| format!("audit log unavailable, so the call is refused: {e}"))?;

    Ok(json!({
        "run": asked.run,
        "llm": asked.llm,
        "conversation": asked.conversation,
        "error": error_out,
        "answer": answer_out,
        "answer_withheld": answer_withheld,
        "withheld_reason": withheld_reason,
        "filter_verdict": filter_verdict,
        "findings": findings,
        "facts": facts_out,
    }))
}

impl ExternalServer {
    pub(super) fn delegate(&self, live: &Live, a: &Value, token: Option<&Value>, notify: &mut dyn FnMut(Value)) -> Result<String, String> {
        let submit = match a.get("submit") {
            None | Some(Value::Null) => false,
            Some(v) => v.as_bool().ok_or("submit must be a boolean")?,
        };
        let poll = a.get("poll").filter(|v| !v.is_null()).map(|v| v.as_str().ok_or("poll must be a job id string")).transpose()?;
        let cancel = a.get("cancel").filter(|v| !v.is_null()).map(|v| v.as_str().ok_or("cancel must be a job id string")).transpose()?;

        let modes = usize::from(submit) + usize::from(poll.is_some()) + usize::from(cancel.is_some());
        if modes > 1 {
            return Err("give at most one of submit, poll, or cancel".into());
        }
        if let Some(id) = poll {
            if !valid_job_id(id) {
                return Err("invalid delegate job id (expected dj-<hex>)".into());
            }
            let wait_secs = match a.get("wait_seconds") {
                None | Some(Value::Null) => 0,
                Some(v) => v
                    .as_u64()
                    .filter(|n| *n <= MAX_POLL_WAIT_SECS)
                    .ok_or_else(|| format!("wait_seconds must be an integer between 0 and {MAX_POLL_WAIT_SECS}"))?,
            };
            return self.poll_delegate(live, id, Duration::from_secs(wait_secs));
        }
        if let Some(id) = cancel {
            if !valid_job_id(id) {
                return Err("invalid delegate job id (expected dj-<hex>)".into());
            }
            return self.cancel_delegate(live, id);
        }

        let config = self.config_dir.as_deref().ok_or("cpt mcp --external needs its config dir")?;
        let task = a["task"].as_str().ok_or("missing 'task'")?;
        if task.trim().is_empty() || task.len() > MAX_DELEGATE_TASK_BYTES {
            return Err(format!("task must be non-empty and at most {} KiB", MAX_DELEGATE_TASK_BYTES >> 10));
        }
        let me = &live.grant.compartment;
        self.require_action(live, "delegate", "delegate")?;
        let requested_role = a["role"].as_str().filter(|r| !r.is_empty());
        let effective_role = match (&live.grant.role, requested_role) {
            (Some(gr), Some(req)) if gr != req => {
                let msg = format!("grant '{}' pins role '{gr}'; cannot delegate as '{req}'", live.grant.id);
                let _ = self.audit(live, "delegate", "delegate", false, Some(&msg), json!({}));
                return Err(msg);
            }
            (Some(gr), _) => Some(gr.as_str()),
            (None, Some(req)) => {
                if req.contains(':') {
                    let msg = format!("invalid role {req:?}: use a role name defined in compartment '{me}'");
                    let _ = self.audit(live, "delegate", "delegate", false, Some(&msg), json!({}));
                    return Err(msg);
                }
                live.label.role(req)?;
                Some(req)
            }
            (None, None) => None,
        };
        let requested_llm = a["llm"].as_str().filter(|l| !l.is_empty());
        let (chosen_llm, adapter) = ask::agent_for(&live.dir, config, requested_llm, effective_role).map_err(|e| e.message)?;
        let exe = ask::exe()?;
        let timeout_secs = a["timeout_seconds"].as_u64().unwrap_or(300).clamp(10, 600);
        let model = a["model"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let effort = a["effort"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let resume = a["resume"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);

        if submit {
            return self.submit_delegate(
                live,
                task.to_owned(),
                chosen_llm,
                adapter,
                exe,
                config.to_path_buf(),
                effective_role.map(str::to_owned),
                model,
                effort,
                resume,
                Duration::from_secs(timeout_secs),
            );
        }

        let ext_ref = format!("external:{}", live.grant.id);
        let tasks = vec![task.to_owned()];
        let req = ask::Request {
            cpt_exe: &exe,
            cwd: &live.dir,
            llm: Some(&chosen_llm),
            model: model.as_deref(),
            effort: effort.as_deref(),
            role: effective_role,
            ext_ref: Some(&ext_ref),
            carries: &[],
            adapter: &*adapter,
            resume: resume.as_deref(),
            tasks: &tasks,
            turn_timeout: Duration::from_secs(timeout_secs),
            state_dir: Some(&self.state_dir),
            peer_of: None,
            delegated_by: None,
            cancel: None,
        };
        let mut progress = 0u64;
        let mut last_text_at: Option<Instant> = None;
        emit_progress(notify, token, progress, "delegated session started");
        let asked = ask::ask_streaming(&req, None, &mut |ev| {
            if matches!(ev, AskEvent::Text(_)) {
                let now = Instant::now();
                if last_text_at.is_some_and(|t| now.duration_since(t) < Duration::from_secs(1)) {
                    return;
                }
                last_text_at = Some(now);
            }
            if let Some(msg) = progress_message(&ev) {
                progress = progress.saturating_add(1);
                emit_progress(notify, token, progress, msg);
            }
        })?;
        progress = progress.saturating_add(1);
        emit_progress(notify, token, progress, "evaluating outbound gate");
        let payload = finish_delegate(
            &live.grant.root,
            config,
            &self.state_dir,
            &live.grant.id,
            me,
            &live.grant.destination,
            live.grant.role.as_deref(),
            effective_role,
            asked,
        )?;
        Ok(pretty(&payload))
    }

    #[allow(clippy::too_many_arguments)]
    fn submit_delegate(
        &self,
        live: &Live,
        task: String,
        chosen_llm: String,
        adapter: crate::adapter::Handle,
        exe: PathBuf,
        config: PathBuf,
        effective_role: Option<String>,
        model: Option<String>,
        effort: Option<String>,
        resume: Option<String>,
        turn_timeout: Duration,
    ) -> Result<String, String> {
        let mut jobs = self.jobs.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let active = jobs.values().filter(|j| j.is_running()).count();
        if active >= MAX_ACTIVE_JOBS {
            return Err(format!("too many active delegate jobs ({active}/{MAX_ACTIVE_JOBS}); poll or cancel an existing job first"));
        }
        DelegateJobs::prune_finished(&mut jobs);
        let id = format!("dj-{}", cpt_client::random_hex(6)?);
        // Audit-first, fail-closed: record submission before spawning the worker thread.
        self.audit(live, "delegate", "delegate", true, None, json!({ "job": id, "status": "running", "llm": chosen_llm }))?;
        let cancel = crate::stdio_rpc::Cancel::default();
        let steps = Arc::new(AtomicU64::new(0));
        let state = Arc::new((Mutex::new(JobState::Running), Condvar::new()));

        let root = live.grant.root.clone();
        let dir = live.dir.clone();
        let state_dir = self.state_dir.clone();
        let grant_id = live.grant.id.clone();
        let compartment = live.grant.compartment.clone();
        let destination = live.grant.destination.clone();
        let grant_role = live.grant.role.clone();
        let worker_llm = chosen_llm.clone();
        let worker_cancel = cancel.clone();
        let worker_steps = steps.clone();
        let worker_state = state.clone();

        let join = std::thread::Builder::new()
            .name(format!("cpt-delegate-{id}"))
            .spawn(move || {
                let ext_ref = format!("external:{grant_id}");
                let tasks = vec![task];
                let req = ask::Request {
                    cpt_exe: &exe,
                    cwd: &dir,
                    llm: Some(&worker_llm),
                    model: model.as_deref(),
                    effort: effort.as_deref(),
                    role: effective_role.as_deref(),
                    ext_ref: Some(&ext_ref),
                    carries: &[],
                    adapter: &*adapter,
                    resume: resume.as_deref(),
                    tasks: &tasks,
                    turn_timeout,
                    state_dir: Some(&state_dir),
                    peer_of: None,
                    delegated_by: None,
                    cancel: Some(worker_cancel.clone()),
                };
                let res = ask::ask_streaming(&req, None, &mut |ev| {
                    if progress_message(&ev).is_some() {
                        worker_steps.fetch_add(1, Ordering::Relaxed);
                    }
                });
                let next = if worker_cancel.is_set() {
                    JobState::Cancelled
                } else {
                    match res.and_then(|asked| {
                        finish_delegate(
                            &root,
                            &config,
                            &state_dir,
                            &grant_id,
                            &compartment,
                            &destination,
                            grant_role.as_deref(),
                            effective_role.as_deref(),
                            asked,
                        )
                    }) {
                        Ok(val) => JobState::Completed(val),
                        Err(e) => JobState::Failed(e),
                    }
                };
                let mut guard = worker_state.0.lock().unwrap_or_else(|e| e.into_inner());
                guard.publish(next);
                worker_state.1.notify_all();
            })
            .map_err(|e| format!("cannot start delegate worker thread: {e}"))?;

        jobs.insert(
            id.clone(),
            Job {
                grant_id: live.grant.id.clone(),
                compartment: live.grant.compartment.clone(),
                destination: live.grant.destination.clone(),
                llm: chosen_llm.clone(),
                started: Instant::now(),
                finished_at: None,
                steps,
                cancel,
                state,
                join: Some(join),
            },
        );
        drop(jobs);
        Ok(pretty(&json!({ "job": id, "status": "running", "llm": chosen_llm })))
    }

    fn poll_delegate(&self, live: &Live, id: &str, wait: Duration) -> Result<String, String> {
        let (state_pair, llm, started, steps, cancel) = {
            let jobs = self.jobs.jobs.lock().unwrap_or_else(|e| e.into_inner());
            let job = jobs.get(id).filter(|j| j.matches(live)).ok_or_else(|| format!("no delegate job '{id}' for this grant"))?;
            (job.state.clone(), job.llm.clone(), job.started, job.steps.clone(), job.cancel.clone())
        };
        let deadline = Instant::now() + wait;
        let current = {
            let mut guard = state_pair.0.lock().unwrap_or_else(|e| e.into_inner());
            while matches!(*guard, JobState::Running) {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                let slice = (deadline - now).min(Duration::from_millis(500));
                let (next_guard, _) = state_pair.1.wait_timeout(guard, slice).unwrap_or_else(|e| e.into_inner());
                guard = next_guard;
                // Fail closed if the grant was revoked or compartment held while waiting.
                if let Ok(fresh) = self.live() {
                    if self.hold_reason(&fresh).is_ok_and(|h| h.is_some()) {
                        cancel.set();
                        *guard = JobState::Cancelled;
                        break;
                    }
                } else {
                    cancel.set();
                    *guard = JobState::Cancelled;
                    break;
                }
            }
            guard.clone()
        };
        // Re-check live grant and hold before releasing any result.
        let fresh = self.live().inspect_err(|_| live.recovery.set(super::briefing::Recovery::Unavailable))?;
        if fresh.grant.id != live.grant.id {
            live.recovery.set(super::briefing::Recovery::Unavailable);
            return Err("grant changed; poll aborted for safety".into());
        }
        if let Some(reason) = self.hold_reason(&fresh)? {
            cancel.set();
            let msg = format!("compartment '{}' is held ({reason})", fresh.grant.compartment);
            live.recovery.set(super::briefing::Recovery::Held);
            let _ = self.audit(&fresh, "delegate", "delegate", false, Some(&msg), json!({ "job": id }));
            return Err(msg);
        }
        let mut jobs = self.jobs.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let mut join_to_reap = None;
        if let Some(job) = jobs.get_mut(id) {
            if !matches!(current, JobState::Running) && job.finished_at.is_none() {
                job.finished_at = Some(Instant::now());
                join_to_reap = job.join.take();
            }
        }
        drop(jobs);
        if let Some(j) = join_to_reap {
            let _ = j.join();
        }
        match current {
            JobState::Running => Ok(pretty(&json!({
                "job": id,
                "status": "running",
                "llm": llm,
                "elapsed_seconds": started.elapsed().as_secs(),
                "steps": steps.load(Ordering::Relaxed),
            }))),
            JobState::Completed(mut payload) => {
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("job".into(), json!(id));
                    obj.insert("status".into(), json!("completed"));
                }
                Ok(pretty(&payload))
            }
            JobState::Failed(err) => Ok(pretty(&json!({
                "job": id,
                "status": "failed",
                "llm": llm,
                "error": err,
            }))),
            JobState::Cancelled => Ok(pretty(&json!({
                "job": id,
                "status": "cancelled",
                "llm": llm,
            }))),
        }
    }

    fn cancel_delegate(&self, live: &Live, id: &str) -> Result<String, String> {
        let status = {
            let mut jobs = self.jobs.jobs.lock().unwrap_or_else(|e| e.into_inner());
            let job = jobs.get_mut(id).filter(|j| j.matches(live)).ok_or_else(|| format!("no delegate job '{id}' for this grant"))?;
            job.cancel.set();
            if job.is_running() {
                job.set_state(JobState::Cancelled);
                job.finished_at = Some(Instant::now());
                "cancelling"
            } else {
                "cancelled"
            }
        };
        let _ = self.audit(live, "delegate", "delegate", true, None, json!({ "job": id, "status": status }));
        Ok(pretty(&json!({ "job": id, "status": status })))
    }
}

#[cfg(test)]
mod publication_tests {
    use super::*;

    #[test]
    fn late_worker_cannot_resurrect_cancelled_job() {
        for next in [JobState::Completed(Value::Null), JobState::Failed("failed".into()), JobState::Cancelled] {
            let mut job = JobState::Cancelled;
            job.publish(next.clone());
            assert!(matches!(job, JobState::Cancelled));
            let mut running = JobState::Running;
            running.publish(next.clone());
            assert_eq!(std::mem::discriminant(&running), std::mem::discriminant(&next));
        }
    }
}
