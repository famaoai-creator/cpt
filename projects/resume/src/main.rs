#![forbid(unsafe_code)]
//! `cpt-resume`: persistent async wait-and-resume continuation CLI for `cpt`.

use cpt_client::{Cpt, Db, Error};
use cpt_resume::engine::{self, AskResult, Backend, CompartmentLocation, DropObservation, OpenedWork, QueueItem, RegisterRequest, SessionLaunch, WorkInfo};
use cpt_resume::model::{AnswerSourceFilter, ArtifactRef, ContinueAction, Settings, WaitStatus, WaitTrigger};
use cpt_resume::{panel, store, EXT, LIST_SCHEMA, MAX_DROP_BYTES, MAX_RESPONSE_BYTES, SETTINGS_SCHEMA, TICK_SCHEMA};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "Usage:
  cpt-resume wait-queue <question-id> --action ask|work-run|open-work [options]
  cpt-resume wait-drop <source> <name> --action ask|work-run|open-work [options]
  cpt-resume wait-work <work-id> --action ask|work-run|open-work [options]
  cpt-resume list [--compartment <c>] [--status waiting|dispatching|done|failed|cancelled|blocked] [global options]
  cpt-resume show <wait-id> [global options]
  cpt-resume cancel <wait-id> [--reason <text>] [global options]
  cpt-resume retry <wait-id> [global options]
  cpt-resume tick [--dry-run] [--limit <n>] [--compartment <c>] [global options]
  cpt-resume panel [global options]
  cpt-resume check-settings [global options]

Action options:
  --action ask --role <role> [--work <work-id>]
  --action work-run --work <work-id>
  --action open-work --goal <text> [--artifact <path>]... [--ask <text>]... [--role <role>]

Trigger options:
  --require-source any|operator|agent   (for wait-queue)
  --expires-in <duration>               (e.g. 30m, 24h, 7d)
  --note <text>

Global options:
  --cpt <abs-path>   absolute path to cpt binary (otherwise found on PATH)
  --dir <path>       compartment folder (defaults to current directory)
  --now <unix>       override current Unix timestamp";

struct CptBackend {
    cpt: Cpt,
}

impl CptBackend {
    fn new(cpt: Cpt, dir: PathBuf) -> Self {
        Self { cpt: cpt.in_dir(&dir) }
    }

    fn call_json(&self, args: &[&str], schema: &str) -> Result<Value, String> {
        let answer = self.cpt.call_bounded(args, schema, MAX_RESPONSE_BYTES).map_err(|e| e.to_string())?;
        if !answer.held {
            return Err(format!("cpt {} did not hold", args.first().copied().unwrap_or("command")));
        }
        Ok(answer.value)
    }
}

impl Backend for CptBackend {
    fn which_compartment(&self) -> Result<CompartmentLocation, String> {
        let v = self.call_json(&["which", "."], "cpt.which/1")?;
        let root = v["root"].as_str().ok_or("directory is not inside a managed tree")?.to_owned();
        let compartment = v["compartment"].as_str().ok_or("directory is not inside a compartment")?.to_owned();
        let folder = v["label_dir"].as_str().ok_or("missing compartment folder")?.to_owned();
        Ok(CompartmentLocation { root, compartment, folder })
    }

    fn holds(&self) -> Result<Vec<String>, String> {
        let v = self.call_json(&["hold", "list"], "cpt.holds/1")?;
        let items = v["items"].as_array().ok_or("invalid holds response")?;
        Ok(items.iter().filter_map(|x| x["scope"].as_str().map(str::to_owned)).collect())
    }

    fn queue_all(&self) -> Result<Vec<QueueItem>, String> {
        let v = self.call_json(&["queue", "list", "--all"], "cpt.queue/1")?;
        let items = v["items"].as_array().ok_or("invalid queue response")?;
        Ok(items
            .iter()
            .filter_map(|x| {
                let answer = match x.get("answer") {
                    Some(Value::String(s)) => Some(s.clone()),
                    Some(Value::Object(obj)) => {
                        let word = obj.get("word").and_then(Value::as_str).unwrap_or("");
                        let note = obj.get("note").and_then(Value::as_str).unwrap_or("");
                        let combined = if word.is_empty() {
                            note.to_owned()
                        } else if note.is_empty() {
                            word.to_owned()
                        } else {
                            format!("{word} {note}")
                        };
                        Some(combined)
                    }
                    _ => None,
                };
                Some(QueueItem {
                    id: x["id"].as_str()?.to_owned(),
                    compartment: x["compartment"].as_str()?.to_owned(),
                    state: x["state"].as_str()?.to_owned(),
                    carries: x["carries"].as_bool().unwrap_or(false),
                    answer,
                    answer_source: x["answer_source"].as_str().map(str::to_owned),
                })
            })
            .collect())
    }

    fn work_show(&self, id: &str) -> Result<WorkInfo, String> {
        let v = self.call_json(&["work", "show", id], "cpt.work/1")?;
        let mut artifact_indices = Vec::new();
        let mut artifact_paths = Vec::new();
        let mut asks = Vec::new();
        if let Some(criteria) = v["criteria"].as_array() {
            for (idx, c) in criteria.iter().enumerate() {
                match c["kind"].as_str() {
                    Some("artifact") => {
                        artifact_indices.push(idx);
                        if let Some(p) = c["spec"].as_str() {
                            artifact_paths.push(p.to_owned());
                        }
                    }
                    Some("ask") => {
                        if let Some(q) = c["spec"].as_str() {
                            asks.push(q.to_owned());
                        }
                    }
                    _ => {}
                }
            }
        }
        let cp = v.get("checkpoint").filter(|x| x.is_object());
        Ok(WorkInfo {
            id: v["id"].as_str().ok_or("missing work id")?.to_owned(),
            compartment: v["compartment"].as_str().ok_or("missing work compartment")?.to_owned(),
            goal: v["goal"].as_str().unwrap_or_default().to_owned(),
            status: v["status"].as_str().ok_or("missing work status")?.to_owned(),
            opened_sha256: v["opened_sha256"].as_str().ok_or("missing work opened_sha256")?.to_owned(),
            matter_ended: v["matter_ended"].as_str().map(str::to_owned),
            rework_note: v["rework_note"].as_str().map(str::to_owned),
            checkpoint_reason: cp.and_then(|c| c["reason"].as_str()).map(str::to_owned),
            checkpoint_tried: cp.and_then(|c| c["tried"].as_str()).map(str::to_owned),
            checkpoint_next: cp.and_then(|c| c["next"].as_str()).map(str::to_owned),
            artifact_indices,
            artifact_paths,
            asks,
        })
    }

    fn work_accepted_artifacts(&self, specs: &[String]) -> Result<Vec<ArtifactRef>, String> {
        let mut args: Vec<&str> = vec!["work", "accepted-artifacts"];
        args.extend(specs.iter().map(String::as_str));
        let v = self.call_json(&args, "cpt.accepted-artifacts/1")?;
        let items = v["items"].as_array().ok_or("invalid accepted-artifacts response")?;
        let mut out = Vec::new();
        for item in items {
            if let Some(art) = item.get("artifact").filter(|a| a.is_object()) {
                let work = art["work"].as_str().or_else(|| item["work"].as_str()).unwrap_or_default().to_owned();
                let criterion = usize::try_from(art["criterion"].as_u64().or_else(|| item["criterion"].as_u64()).unwrap_or(0)).unwrap_or(0);
                let path = art["path"].as_str().unwrap_or_default().to_owned();
                let sha256 = art["sha256"].as_str().unwrap_or_default().to_owned();
                out.push(ArtifactRef { work, criterion, path, sha256 });
            }
        }
        Ok(out)
    }

    fn check_drop(&self, source: &str, name: &str) -> Result<Option<DropObservation>, String> {
        cpt_client::name::check("source", source)?;
        cpt_resume::model::validate_drop_name(name)?;
        let loc = self.which_compartment()?;
        let rel = format!("inbox/{source}/{name}");
        let rel_path = cpt_client::files::plain_relative(&rel)?;
        let abs = Path::new(&loc.folder).join(rel_path);
        let meta = match std::fs::symlink_metadata(&abs) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("cannot stat drop file {rel}: {e}")),
            Ok(m) => m,
        };
        if !meta.is_file() {
            return Err(format!("drop file {rel} is not a regular file (symlinks and directories are refused)"));
        }
        if meta.len() > MAX_DROP_BYTES {
            return Err(format!("drop file {rel} exceeds {MAX_DROP_BYTES} bytes"));
        }
        let abs_str = abs.to_str().ok_or("drop path must be UTF-8")?;
        let located = self.call_json(&["which", abs_str], "cpt.which/1")?;
        if located["root"].as_str() != Some(loc.root.as_str())
            || located["compartment"].as_str() != Some(loc.compartment.as_str())
            || located["label_dir"].as_str() != Some(loc.folder.as_str())
        {
            return Err(format!("drop file {rel} does not resolve inside compartment {}", loc.compartment));
        }
        let bytes = cpt_client::files::read_file_at_most(&abs, MAX_DROP_BYTES).map_err(|e| format!("cannot read drop file {rel}: {e}"))?;
        let after = std::fs::symlink_metadata(&abs).map_err(|e| format!("cannot re-stat drop file {rel}: {e}"))?;
        if !after.is_file()
            || after.len() != meta.len()
            || after.len() != bytes.len() as u64
            || meta.modified().ok() != after.modified().ok()
            || !same_file_id(&meta, &after)
        {
            return Err(format!("drop file {rel} changed while being inspected"));
        }
        Ok(Some(DropObservation { rel_path: rel, sha256: cpt_client::sha256_hex(&bytes), bytes: after.len() }))
    }

    fn work_open(&self, goal: &str, artifacts: &[String], asks: &[String], source: Option<(&str, &str)>) -> Result<OpenedWork, String> {
        let mut owned: Vec<String> = vec!["work".to_owned(), "open".to_owned(), "--goal".to_owned(), goal.to_owned()];
        for a in artifacts {
            owned.push("--artifact".to_owned());
            owned.push(a.clone());
        }
        for q in asks {
            owned.push("--ask".to_owned());
            owned.push(q.clone());
        }
        if let Some((reference, sha256)) = source {
            if cpt_client::is_sha256(sha256) {
                owned.push("--ref".to_owned());
                owned.push(reference.to_owned());
                owned.push("--source-sha256".to_owned());
                owned.push(sha256.to_owned());
            }
        }
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        let v = self.call_json(&refs, "cpt.work-open/1")?;
        Ok(OpenedWork {
            work_id: v["work"].as_str().ok_or("missing work id in work open response")?.to_owned(),
            opened_sha256: v["opened_sha256"].as_str().ok_or("missing opened_sha256 in work open response")?.to_owned(),
        })
    }

    fn work_run(&self, id: &str) -> Result<Value, String> {
        self.call_json(&["work", "run", id], "cpt.work-run/1")
    }

    fn ask(&self, role: &str, reference: &str, prompt: &str) -> Result<AskResult, String> {
        let v = self.call_json(&["ask", "--role", role, "--ref", reference, prompt], "cpt.ask/1")?;
        Ok(AskResult { run_id: v["run"].as_str().map(str::to_owned) })
    }

    fn sessions_by_ref(&self, reference: &str) -> Result<Vec<SessionLaunch>, String> {
        let v = self.call_json(&["sessions", "--ref", reference], "cpt.sessions-ref/1")?;
        let items = v["items"].as_array().ok_or("invalid sessions-ref response")?;
        Ok(items.iter().filter_map(|x| Some(SessionLaunch { run: x["run"].as_str()?.to_owned(), status: x["status"].as_str()?.to_owned() })).collect())
    }
}

#[cfg(unix)]
fn same_file_id(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

#[cfg(not(unix))]
fn same_file_id(_a: &std::fs::Metadata, _b: &std::fs::Metadata) -> bool {
    true
}

fn load_settings(cpt: &Cpt) -> Result<Settings, Error> {
    match cpt.extension_settings(EXT) {
        Ok(val) => {
            let s: Settings = serde_json::from_value(val).map_err(|e| Error { kind: "usage".to_owned(), message: format!("invalid ext/resume.toml: {e}") })?;
            s.validate().map_err(|message| Error { kind: "usage".to_owned(), message })?;
            Ok(s)
        }
        Err(e) if e.kind == "not_found" => Ok(Settings::default()),
        Err(e) => Err(e),
    }
}

fn parse_cpt(cpt_path: Option<PathBuf>) -> Result<Cpt, Error> {
    match cpt_path {
        Some(p) => {
            if !p.is_absolute() {
                return Err(Error { kind: "usage".to_owned(), message: "--cpt must be an absolute path".to_owned() });
            }
            Ok(Cpt::new(p))
        }
        None => Cpt::installed(),
    }
}

fn discover_compartments(cpt: &Cpt, dir: &Path) -> Result<Vec<(String, PathBuf)>, Error> {
    let ans = cpt.clone().in_dir(dir).call_bounded(&["label", "show"], "cpt.labels/1", MAX_RESPONSE_BYTES)?;
    let items = ans.value["items"].as_array().ok_or_else(|| Error { kind: "protocol".to_owned(), message: "invalid label show response".to_owned() })?;
    let mut out = Vec::new();
    for item in items {
        if let (Some(c), Some(f)) = (item["compartment"].as_str(), item["folder"].as_str()) {
            out.push((c.to_owned(), PathBuf::from(f)));
        }
    }
    Ok(out)
}

fn scope_allowed(settings: &Settings, comp: &str) -> bool {
    settings.scopes().is_empty() || settings.scopes().iter().any(|s| s == comp)
}

fn parse_action(
    backend: &CptBackend,
    action_kind: &str,
    role: Option<String>,
    work_id: Option<String>,
    goal: Option<String>,
    artifacts: Vec<String>,
    asks: Vec<String>,
) -> Result<ContinueAction, Error> {
    let usage = |message: String| Error { kind: "usage".to_owned(), message };
    match action_kind {
        "work-run" => {
            let id = work_id.ok_or_else(|| usage("--action work-run requires --work <work-id>".to_owned()))?;
            let w = backend.work_show(&id).map_err(usage)?;
            Ok(ContinueAction::WorkRun { work_id: w.id, opened_sha256: w.opened_sha256 })
        }
        "ask" => {
            let role = role.ok_or_else(|| usage("--action ask requires --role <role>".to_owned()))?;
            match work_id {
                Some(id) => {
                    let w = backend.work_show(&id).map_err(usage)?;
                    Ok(ContinueAction::Ask { role, work_id: Some(w.id), work_opened_sha256: Some(w.opened_sha256) })
                }
                None => Ok(ContinueAction::Ask { role, work_id: None, work_opened_sha256: None }),
            }
        }
        "open-work" => {
            let goal = goal.ok_or_else(|| usage("--action open-work requires --goal <text>".to_owned()))?;
            Ok(ContinueAction::OpenWork { goal, artifacts, asks, role })
        }
        other => Err(usage(format!("invalid --action {other:?}: use ask, work-run, or open-work"))),
    }
}

fn require_exact_args(positional: &[String], expected: usize, cmd: &str) -> Result<(), Error> {
    if positional.len() != expected {
        return Err(Error {
            kind: "usage".to_owned(),
            message: format!("{cmd} takes {} positional argument(s), got {}\n{USAGE}", expected - 1, positional.len() - 1),
        });
    }
    Ok(())
}

fn explain_store_error(ja: bool, comp: &str, err: &str) -> String {
    if err.contains("may not keep state") && err.contains("[cpt] scopes") {
        if ja {
            format!("{comp}: 状態を持つ範囲（ext/resume.toml の [cpt] scopes）に {comp} を追加し、cpt ext accept を実行してください")
        } else {
            format!("{comp}: add {comp} to [cpt] scopes in ext/resume.toml and run cpt ext accept")
        }
    } else {
        format!("{comp}: {err}")
    }
}

fn handle_panel_action(cpt: &Cpt, discovered: &[(String, PathBuf)], settings: &Settings, req: &Value, now: i64) -> Option<String> {
    let action_name = req["action"]["name"].as_str()?;
    let ja = req["locale"].as_str() != Some("en");
    if action_name == "tick:*" {
        let mut fired = 0usize;
        let mut failed = 0usize;
        for (comp, folder) in discovered {
            if !scope_allowed(settings, comp) {
                continue;
            }
            let s = cpt.clone().in_dir(folder).store(EXT, comp);
            if store::migrate(&s).is_err() {
                failed += 1;
                continue;
            }
            let backend = CptBackend::new(cpt.clone(), folder.clone());
            match engine::tick_compartment(&backend, &s, &s, settings, false, settings.max_per_tick, now) {
                Ok(r) => fired += r.dispatched.len(),
                Err(_) => failed += 1,
            }
        }
        return Some(if ja {
            format!("tick を実行しました（起動 {fired} 件、エラー {failed} 件）")
        } else {
            format!("Tick completed ({fired} dispatched, {failed} error(s))")
        });
    }

    let mut parts = action_name.splitn(3, ':');
    let (Some(verb), Some(comp), Some(wait_id)) = (parts.next(), parts.next(), parts.next()) else {
        return Some(if ja { format!("不明な操作です: {action_name}") } else { format!("Unknown action: {action_name}") });
    };
    if !scope_allowed(settings, comp) {
        return Some(if ja { format!("{comp} は操作対象外です") } else { format!("{comp} is not in [cpt] scopes") });
    }
    let Some((_, folder)) = discovered.iter().find(|(c, _)| c == comp) else {
        return Some(if ja { format!("区画 {comp} が見つかりません") } else { format!("Compartment {comp} not found") });
    };
    let s = cpt.clone().in_dir(folder).store(EXT, comp);
    if let Err(e) = store::migrate(&s) {
        return Some(explain_store_error(ja, comp, &e.to_string()));
    }
    match verb {
        "cancel" => match engine::cancel_wait(&s, wait_id, "cancelled from console", now) {
            Ok(_) => Some(if ja { format!("{wait_id} を取り消しました") } else { format!("Cancelled {wait_id}") }),
            Err(e) => Some(e),
        },
        "retry" => {
            let backend = CptBackend::new(cpt.clone(), folder.clone());
            match engine::retry_wait(&backend, &s, &s, wait_id, now) {
                Ok(_) => Some(if ja { format!("{wait_id} を待ちに戻しました") } else { format!("Reset {wait_id} to waiting") }),
                Err(e) => Some(e),
            }
        }
        _ => Some(if ja { format!("不明な操作です: {action_name}") } else { format!("Unknown action: {action_name}") }),
    }
}

fn run() -> Result<ExitCode, Error> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.is_empty() || matches!(raw.as_slice(), [f] if f == "-h" || f == "--help") {
        println!("{USAGE}");
        return Ok(ExitCode::SUCCESS);
    }

    let mut positional = Vec::new();
    let mut cpt_path: Option<PathBuf> = None;
    let mut dir: Option<PathBuf> = None;
    let mut action_kind: Option<String> = None;
    let mut role: Option<String> = None;
    let mut work_id: Option<String> = None;
    let mut goal: Option<String> = None;
    let mut artifacts: Vec<String> = Vec::new();
    let mut asks: Vec<String> = Vec::new();
    let mut note: Option<String> = None;
    let mut reason: Option<String> = None;
    let mut require_source = AnswerSourceFilter::Any;
    let mut status_filter: Option<WaitStatus> = None;
    let mut compartment_filter: Option<String> = None;
    let mut expires_in_secs: Option<i64> = None;
    let mut dry_run = false;
    let mut limit: Option<usize> = None;
    let mut now_override: Option<i64> = None;

    let usage = |message: String| Error { kind: "usage".to_owned(), message };
    let mut i = 0;
    while i < raw.len() {
        let a = &raw[i];
        let take = |i: &mut usize, flag: &str| -> Result<String, Error> {
            *i += 1;
            raw.get(*i).cloned().ok_or_else(|| usage(format!("{flag} requires a value")))
        };
        match a.as_str() {
            "--cpt" => cpt_path = Some(PathBuf::from(take(&mut i, "--cpt")?)),
            "--dir" => dir = Some(PathBuf::from(take(&mut i, "--dir")?)),
            "--action" => action_kind = Some(take(&mut i, "--action")?),
            "--role" => role = Some(take(&mut i, "--role")?),
            "--work" => work_id = Some(take(&mut i, "--work")?),
            "--goal" => goal = Some(take(&mut i, "--goal")?),
            "--artifact" => artifacts.push(take(&mut i, "--artifact")?),
            "--ask" => asks.push(take(&mut i, "--ask")?),
            "--note" => note = Some(take(&mut i, "--note")?),
            "--reason" => reason = Some(take(&mut i, "--reason")?),
            "--require-source" => require_source = AnswerSourceFilter::parse(&take(&mut i, "--require-source")?).map_err(usage)?,
            "--status" => status_filter = Some(WaitStatus::parse(&take(&mut i, "--status")?).map_err(usage)?),
            "--compartment" => compartment_filter = Some(take(&mut i, "--compartment")?),
            "--expires-in" => {
                let secs = cpt_client::duration(&take(&mut i, "--expires-in")?).map_err(usage)?;
                if secs <= 0 {
                    return Err(usage("--expires-in must be greater than zero".to_owned()));
                }
                expires_in_secs = Some(secs);
            }
            "--dry-run" => dry_run = true,
            "--limit" => {
                let n: usize = take(&mut i, "--limit")?.parse().map_err(|_| usage("--limit must be a positive integer".to_owned()))?;
                limit = Some(n);
            }
            "--now" => {
                let ts: i64 = take(&mut i, "--now")?.parse().map_err(|_| usage("--now must be Unix seconds".to_owned()))?;
                now_override = Some(ts);
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(ExitCode::SUCCESS);
            }
            s if s.starts_with('-') => return Err(usage(format!("unknown flag {s:?}"))),
            s => positional.push(s.to_owned()),
        }
        i += 1;
    }

    let explicit_dir = dir.is_some();
    let dir = match dir {
        Some(d) => d,
        None => std::env::current_dir().map_err(|e| Error { kind: "error".to_owned(), message: e.to_string() })?,
    };
    let cpt = parse_cpt(cpt_path)?;
    cpt.clone().in_dir(&dir).require_operator(EXT)?;

    let cmd = positional.first().map(String::as_str).unwrap_or("");
    let now = now_override.unwrap_or_else(cpt_client::now_unix);
    let expires_unix = expires_in_secs.map(|s| now.saturating_add(s));

    match cmd {
        "check-settings" => {
            require_exact_args(&positional, 1, "check-settings")?;
            let settings = load_settings(&cpt.clone().in_dir(&dir))?;
            println!(
                "{}",
                json!({
                    "schema": SETTINGS_SCHEMA,
                    "ok": true,
                    "max_per_tick": settings.max_per_tick,
                    "lease_seconds": settings.lease_seconds,
                    "scopes": settings.scopes(),
                })
            );
            Ok(ExitCode::SUCCESS)
        }
        "panel" => {
            require_exact_args(&positional, 1, "panel")?;
            let mut input = String::new();
            std::io::stdin().take(1024 * 1024).read_to_string(&mut input).map_err(|e| Error { kind: "error".to_owned(), message: e.to_string() })?;
            let req: Value = if input.trim().is_empty() {
                json!({ "schema": "cpt.panel-request/1" })
            } else {
                serde_json::from_str(&input).map_err(|e| usage(format!("invalid panel request JSON: {e}")))?
            };
            let ja = req["locale"].as_str() != Some("en");
            let settings = load_settings(&cpt.clone().in_dir(&dir))?;
            let discovered = discover_compartments(&cpt, &dir)?;
            let notice = handle_panel_action(&cpt, &discovered, &settings, &req, now);
            let mut by_comp = Vec::new();
            let mut setup_warnings = Vec::new();
            for (comp, folder) in discovered {
                if !scope_allowed(&settings, &comp) {
                    continue;
                }
                let s = cpt.clone().in_dir(&folder).store(EXT, &comp);
                if let Err(e) = store::migrate(&s) {
                    setup_warnings.push(explain_store_error(ja, &comp, &e.to_string()));
                    continue;
                }
                match store::list_waits(&s, &comp, None) {
                    Ok(waits) => by_comp.push((comp, waits)),
                    Err(e) => setup_warnings.push(explain_store_error(ja, &comp, &e)),
                }
            }
            println!("{}", panel::render_panel(&req, &by_comp, notice.as_deref(), &setup_warnings));
            Ok(ExitCode::SUCCESS)
        }
        "tick" => {
            require_exact_args(&positional, 1, "tick")?;
            let settings = load_settings(&cpt.clone().in_dir(&dir))?;
            let targets: Vec<(String, PathBuf)> = if explicit_dir {
                let b = CptBackend::new(cpt.clone(), dir.clone());
                let loc = b.which_compartment().map_err(|m| Error { kind: "usage".to_owned(), message: m })?;
                vec![(loc.compartment, PathBuf::from(loc.folder))]
            } else {
                let discovered = discover_compartments(&cpt, &dir)?;
                discovered
                    .into_iter()
                    .filter(|(c, _)| compartment_filter.as_ref().is_none_or(|f| f == c))
                    .filter(|(c, _)| scope_allowed(&settings, c))
                    .collect()
            };

            let mut compartments = Vec::new();
            let mut dispatched = Vec::new();
            let mut waiting = 0usize;
            let mut blocked = 0usize;
            let mut cancelled = 0usize;
            let mut expired = 0usize;
            let mut failed = 0usize;
            let mut warnings = Vec::new();
            let mut skipped_held = Vec::new();
            let mut errors = Vec::new();
            let per_tick = limit.unwrap_or(settings.max_per_tick);

            for (comp, folder) in &targets {
                compartments.push(comp.clone());
                let s = cpt.clone().in_dir(folder).store(EXT, comp);
                if let Err(e) = store::migrate(&s) {
                    errors.push(json!({ "compartment": comp, "error": e.to_string() }));
                    continue;
                }
                let backend = CptBackend::new(cpt.clone(), folder.clone());
                let db: &dyn Db = &s;
                match engine::tick_compartment(&backend, &s, db, &settings, dry_run, per_tick, now) {
                    Ok(r) => {
                        dispatched.extend(r.dispatched);
                        waiting += r.waiting;
                        blocked += r.blocked;
                        cancelled += r.cancelled;
                        expired += r.expired;
                        failed += r.failed;
                        warnings.extend(r.warnings);
                        skipped_held.extend(r.skipped_held);
                    }
                    Err(e) => errors.push(json!({ "compartment": comp, "error": e })),
                }
            }

            println!(
                "{}",
                json!({
                    "schema": TICK_SCHEMA,
                    "at_unix": now,
                    "dry_run": dry_run,
                    "compartments": compartments,
                    "dispatched": dispatched,
                    "waiting": waiting,
                    "blocked": blocked,
                    "cancelled": cancelled,
                    "expired": expired,
                    "failed": failed,
                    "warnings": warnings,
                    "skipped_held": skipped_held,
                    "errors": errors,
                })
            );
            if !targets.is_empty() && errors.len() == targets.len() {
                return Err(Error { kind: "error".to_owned(), message: format!("all {} compartment(s) failed during tick", targets.len()) });
            }
            Ok(ExitCode::SUCCESS)
        }
        "wait-queue" => {
            require_exact_args(&positional, 2, "wait-queue")?;
            let question_id = positional[1].clone();
            let action_kind = action_kind.ok_or_else(|| usage("wait-queue requires --action".to_owned()))?;
            let backend = CptBackend::new(cpt.clone(), dir);
            let loc = backend.which_compartment().map_err(|m| Error { kind: "usage".to_owned(), message: m })?;
            let action = parse_action(&backend, &action_kind, role, work_id, goal, artifacts, asks)?;
            let s = cpt.in_dir(&loc.folder).store(EXT, &loc.compartment);
            store::migrate(&s)?;
            let rec = engine::register_wait(
                &backend,
                &s,
                RegisterRequest { trigger: WaitTrigger::Queue { question_id, require_source }, action, note, expires_unix },
                now,
            )
            .map_err(|m| Error { kind: "refused".to_owned(), message: m })?;
            println!("{}", rec.to_json());
            Ok(ExitCode::SUCCESS)
        }
        "wait-drop" => {
            require_exact_args(&positional, 3, "wait-drop")?;
            let source = positional[1].clone();
            let name = positional[2].clone();
            let action_kind = action_kind.ok_or_else(|| usage("wait-drop requires --action".to_owned()))?;
            let backend = CptBackend::new(cpt.clone(), dir);
            let loc = backend.which_compartment().map_err(|m| Error { kind: "usage".to_owned(), message: m })?;
            let action = parse_action(&backend, &action_kind, role, work_id, goal, artifacts, asks)?;
            let s = cpt.in_dir(&loc.folder).store(EXT, &loc.compartment);
            store::migrate(&s)?;
            let rec = engine::register_wait(&backend, &s, RegisterRequest { trigger: WaitTrigger::Drop { source, name }, action, note, expires_unix }, now)
                .map_err(|m| Error { kind: "refused".to_owned(), message: m })?;
            println!("{}", rec.to_json());
            Ok(ExitCode::SUCCESS)
        }
        "wait-work" => {
            require_exact_args(&positional, 2, "wait-work")?;
            let target_work = positional[1].clone();
            let action_kind = action_kind.ok_or_else(|| usage("wait-work requires --action".to_owned()))?;
            let backend = CptBackend::new(cpt.clone(), dir);
            let loc = backend.which_compartment().map_err(|m| Error { kind: "usage".to_owned(), message: m })?;
            let w = backend.work_show(&target_work).map_err(|m| Error { kind: "not_found".to_owned(), message: m })?;
            let action = parse_action(&backend, &action_kind, role, work_id, goal, artifacts, asks)?;
            let s = cpt.in_dir(&loc.folder).store(EXT, &loc.compartment);
            store::migrate(&s)?;
            let rec = engine::register_wait(
                &backend,
                &s,
                RegisterRequest { trigger: WaitTrigger::WorkAccepted { work_id: w.id, opened_sha256: w.opened_sha256 }, action, note, expires_unix },
                now,
            )
            .map_err(|m| Error { kind: "refused".to_owned(), message: m })?;
            println!("{}", rec.to_json());
            Ok(ExitCode::SUCCESS)
        }
        "list" => {
            require_exact_args(&positional, 1, "list")?;
            let backend = CptBackend::new(cpt.clone(), dir.clone());
            if explicit_dir || backend.which_compartment().is_ok() {
                let loc = backend.which_compartment().map_err(|m| Error { kind: "usage".to_owned(), message: m })?;
                if compartment_filter.as_ref().is_some_and(|f| f != &loc.compartment) {
                    println!("{}", json!({ "schema": LIST_SCHEMA, "compartment": compartment_filter.unwrap_or_default(), "items": [] }));
                    return Ok(ExitCode::SUCCESS);
                }
                let s = cpt.in_dir(&loc.folder).store(EXT, &loc.compartment);
                store::migrate(&s)?;
                let waits = store::list_waits(&s, &loc.compartment, status_filter).map_err(|m| Error { kind: "error".to_owned(), message: m })?;
                let items: Vec<Value> = waits.iter().map(|w| w.to_json()).collect();
                println!("{}", json!({ "schema": LIST_SCHEMA, "compartment": loc.compartment, "items": items }));
            } else {
                let settings = load_settings(&cpt.clone().in_dir(&dir))?;
                let discovered = discover_compartments(&cpt, &dir)?;
                let mut items = Vec::new();
                for (comp, folder) in discovered {
                    if compartment_filter.as_ref().is_some_and(|f| f != &comp) || !scope_allowed(&settings, &comp) {
                        continue;
                    }
                    let s = cpt.clone().in_dir(&folder).store(EXT, &comp);
                    store::migrate(&s)?;
                    let waits = store::list_waits(&s, &comp, status_filter).map_err(|m| Error { kind: "error".to_owned(), message: m })?;
                    items.extend(waits.iter().map(|w| w.to_json()));
                }
                let label = compartment_filter.as_deref().unwrap_or("*");
                println!("{}", json!({ "schema": LIST_SCHEMA, "compartment": label, "items": items }));
            }
            Ok(ExitCode::SUCCESS)
        }
        "show" => {
            require_exact_args(&positional, 2, "show")?;
            let wait_id = positional[1].clone();
            let backend = CptBackend::new(cpt.clone(), dir);
            let loc = backend.which_compartment().map_err(|m| Error { kind: "usage".to_owned(), message: m })?;
            let s = cpt.in_dir(&loc.folder).store(EXT, &loc.compartment);
            store::migrate(&s)?;
            let rec = store::get_wait(&s, &wait_id)
                .map_err(|m| Error { kind: "error".to_owned(), message: m })?
                .ok_or_else(|| Error { kind: "not_found".to_owned(), message: format!("wait {wait_id} not found") })?;
            println!("{}", rec.to_json());
            Ok(ExitCode::SUCCESS)
        }
        "cancel" => {
            require_exact_args(&positional, 2, "cancel")?;
            let wait_id = positional[1].clone();
            let backend = CptBackend::new(cpt.clone(), dir);
            let loc = backend.which_compartment().map_err(|m| Error { kind: "usage".to_owned(), message: m })?;
            let s = cpt.in_dir(&loc.folder).store(EXT, &loc.compartment);
            store::migrate(&s)?;
            let rec = engine::cancel_wait(&s, &wait_id, reason.as_deref().unwrap_or("cancelled by operator"), now)
                .map_err(|m| Error { kind: "refused".to_owned(), message: m })?;
            println!("{}", rec.to_json());
            Ok(ExitCode::SUCCESS)
        }
        "retry" => {
            require_exact_args(&positional, 2, "retry")?;
            let wait_id = positional[1].clone();
            let backend = CptBackend::new(cpt.clone(), dir);
            let loc = backend.which_compartment().map_err(|m| Error { kind: "usage".to_owned(), message: m })?;
            let s = cpt.in_dir(&loc.folder).store(EXT, &loc.compartment);
            store::migrate(&s)?;
            let rec = engine::retry_wait(&backend, &s, &s, &wait_id, now).map_err(|m| Error { kind: "refused".to_owned(), message: m })?;
            println!("{}", rec.to_json());
            Ok(ExitCode::SUCCESS)
        }
        other => Err(usage(format!("unknown command {other:?}\n{USAGE}"))),
    }
}

fn main() -> ExitCode {
    cpt_client::finish("cpt-resume", run())
}
