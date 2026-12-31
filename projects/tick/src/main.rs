//! `cpt-tick`: the bundled periodic tick.
//!
//! `tick` runs the registered extension ticks (`<config>/ext/tick.toml`) in
//! order — the notification judgment, the resume dispatch, whatever else
//! advances on a tick — each with a time limit, and records when each last
//! started, finished and succeeded in the ledger (`cpt store`, extension
//! `tick`, operator scope). One `cpt loop` entry (or one OS timer) then
//! keeps every resident tick moving, instead of one registration per tick.
//! `status` says how many minutes ago each job last succeeded and exits 1
//! when one has stopped, so a monitor — or the person — notices. It grants
//! no permission: it starts only the programs the person wrote down, and
//! whether running one twice is harmless stays that program's own
//! guarantee (notify's claim, resume's CAS lease).

#![forbid(unsafe_code)]

use cpt_client::platform::find_cpt;
use cpt_client::{Limits, Stopped, Store};
use cpt_tick::{freshness, substitute, Job, JobRecord, Settings, EXT, RUN_SCHEMA, SETTINGS_SCHEMA, STATUS_SCHEMA};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

/// A job's answer is its own business; the bundle keeps none of it. The cap
/// only stops a job that answers without end.
const MAX_JOB_OUTPUT: u64 = 8 << 20;
/// Bound diagnostics without forwarding potentially private job output.
const MAX_JOB_DIAGNOSTICS: u64 = 64 << 10;

fn usage() -> &'static str {
    "usage:
  cpt-tick tick [--now <unix>] [--cpt <abs>] [--root <dir>]
  cpt-tick status [--max-age-minutes <n>] [--now <unix>] [--cpt <abs>] [--root <dir>]
  cpt-tick check-settings [--cpt <abs>] [--root <dir>]

tick runs the registered jobs in order and records how each ended;
status shows the minutes since each job last succeeded (exit 1 when one
has stopped); check-settings validates the settings file.
Jobs live in <config>/ext/tick.toml, e.g.
  stale_after_minutes = 15
  [[job]]
  name = \"notify\"
  program = \"/abs/path/cpt-notify\"
  args = [\"tick\", \"--cpt\", \"{cpt}\"]
  [[job]]
  name = \"resume\"
  program = \"/abs/path/cpt-resume\"
  args = [\"tick\", \"--cpt\", \"{cpt}\"]
  [cpt]
  scopes = [\"operator\"]"
}

struct Args {
    command: String,
    max_age_minutes: Option<u64>,
    now: Option<i64>,
    cpt: Option<PathBuf>,
    root: Option<PathBuf>,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut out = Args { command: String::new(), max_age_minutes: None, now: None, cpt: None, root: None };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let value = |i: &mut usize| -> Result<String, String> {
            *i += 1;
            args.get(*i).cloned().ok_or_else(|| format!("missing value for {a}"))
        };
        match a.as_str() {
            "--max-age-minutes" => {
                out.max_age_minutes = Some(value(&mut i)?.parse().map_err(|_| "--max-age-minutes takes minutes".to_owned())?);
            }
            "--now" => out.now = Some(value(&mut i)?.parse().map_err(|_| "--now takes Unix seconds".to_owned())?),
            "--cpt" => out.cpt = Some(PathBuf::from(value(&mut i)?)),
            "--root" => out.root = Some(PathBuf::from(value(&mut i)?)),
            "-h" | "--help" => return Err(usage().to_owned()),
            _ if out.command.is_empty() && !a.starts_with('-') => out.command = a.clone(),
            _ => return Err(format!("unexpected argument {a:?}\n{}", usage())),
        }
        i += 1;
    }
    if !["tick", "status", "check-settings"].contains(&out.command.as_str()) {
        return Err(usage().to_owned());
    }
    if out.max_age_minutes.is_some() && out.command != "status" {
        return Err(format!("--max-age-minutes is for status\n{}", usage()));
    }
    Ok(out)
}

fn find_root(named: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(r) = named {
        return if r.join(cpt_client::layout::ROOT_FILE).is_file() {
            r.canonicalize().map_err(|e| e.to_string())
        } else {
            Err(format!("--root {}: not a managed tree", r.display()))
        };
    }
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    cpt_client::layout::managed_root(&cwd)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{}: not inside a managed tree (pass --root <dir>)", cwd.display()))
}

struct World {
    cpt: PathBuf,
    root: PathBuf,
    settings: Settings,
    store: Store,
}

fn open(args: &Args) -> Result<World, String> {
    let cpt = find_cpt(args.cpt.as_deref())?;
    let root = find_root(args.root.as_deref())?;
    let client = cpt_client::Cpt::new(cpt.clone()).in_dir(root.clone());
    let settings = client.extension_settings(EXT).map_err(|e| {
        format!("ext/tick.toml: {e}\nregister the extension first: write <config>/ext/tick.toml with the jobs and [cpt] scopes = [\"operator\"], then cpt ext accept")
    })?;
    let settings = Settings::from_settings(&settings)?;
    let store = client.store(EXT, cpt_client::OPERATOR).tree_local();
    Ok(World { cpt, root, settings, store })
}

fn record_of(world: &World, job: &Job) -> Result<Option<JobRecord>, String> {
    let kv = world.store.get(&format!("job/{}", job.name)).map_err(|e| format!("store: {e}"))?;
    Ok(kv.value.as_ref().map(JobRecord::from_value))
}

/// Run one job to its end within its time limit. Drop both output streams.
fn run_job(world: &World, job: &Job, now: i64) -> (JobRecord, Value) {
    let started = Instant::now();
    let mut command = Command::new(&job.program);
    command.args(job.args.iter().map(|a| substitute(a, &world.cpt, &world.root))).current_dir(&world.root).env_clear();
    for (k, v) in cpt_client::kept_env() {
        command.env(k, v);
    }
    let limits = Limits { within: Some(Duration::from_secs(job.timeout_seconds)), stdout: MAX_JOB_OUTPUT, stderr: MAX_JOB_DIAGNOSTICS, own_group: true };
    let (exit_code, error) = match cpt_client::run_bounded(&mut command, None, &limits) {
        Ok(ran) => {
            let code = ran.status.code().map(i64::from);
            let error = (code != Some(0)).then(|| format!("{} exited {}", job.name, ran.status));
            (code, error)
        }
        Err(Stopped::Spawn(e)) => (None, Some(cpt_client::clip(&format!("{} did not start: {e}", job.name), 500))),
        Err(stopped) => (None, Some(cpt_client::clip(&format!("{}: {stopped}", job.name), 500))),
    };
    let finished_at = now.saturating_add(started.elapsed().as_secs() as i64);
    let mut record = JobRecord::default();
    record.record_run(now, finished_at, exit_code, error.clone());
    let shown = json!({
        "name": job.name,
        "ok": record.ok,
        "exit_code": exit_code,
        "started_at": now,
        "finished_at": finished_at,
        "duration_ms": started.elapsed().as_millis() as u64,
        "error": error,
    });
    (record, shown)
}

// Retry only the ledger update. A conflict must never re-run the job.
fn save_run(world: &World, job: &Job, mut record: JobRecord) -> Result<(), String> {
    let key = format!("job/{}", job.name);
    for _ in 0..8 {
        let current = world.store.get(&key).map_err(|e| format!("store: {e}"))?;
        if let Some(value) = current.value {
            let previous = JobRecord::from_value(&value);
            record.last_ok_at = record.last_ok_at.max(previous.last_ok_at);
        }
        if world.store.cas(&key, &record.to_value(), current.version).map_err(|e| format!("store: {e}"))?.is_some() {
            return Ok(());
        }
    }
    Err(format!("store: concurrent updates to {key}"))
}

fn tick(world: &World, now: i64) -> Result<ExitCode, String> {
    let mut shown = Vec::new();
    let mut all_ok = true;
    let start = Instant::now();
    for job in &world.settings.jobs {
        // One job failing does not stop the others: a stuck notify must not
        // keep resume from dispatching, and the record says which failed.
        let (record, job_shown) = run_job(world, job, now.saturating_add(start.elapsed().as_secs() as i64));
        all_ok &= record.ok;
        save_run(world, job, record)?;
        shown.push(job_shown);
    }
    world.store.put("last-tick", &json!({ "at": now, "ok": all_ok })).map_err(|e| format!("store: {e}"))?;
    print_json(&json!({ "schema": RUN_SCHEMA, "at": now, "ok": all_ok, "jobs": shown }));
    Ok(if all_ok { ExitCode::SUCCESS } else { ExitCode::from(2) })
}

fn status(world: &World, now: i64, max_age_minutes: Option<u64>) -> Result<ExitCode, String> {
    let bound = max_age_minutes.unwrap_or(world.settings.stale_after_minutes);
    let mut shown = Vec::new();
    let mut fresh = true;
    for job in &world.settings.jobs {
        let record = record_of(world, job)?;
        let f = freshness(record.as_ref(), now, bound);
        fresh &= !f.stale;
        shown.push(json!({
            "name": job.name,
            "last_ok_at": record.as_ref().and_then(|r| r.last_ok_at),
            "age_minutes": f.age_minutes,
            "stale": f.stale,
            "last_finished_at": record.as_ref().and_then(|r| r.last_finished_at),
            "ok": record.as_ref().is_some_and(|r| r.ok),
            "exit_code": record.as_ref().and_then(|r| r.exit_code),
            "error": record.as_ref().and_then(|r| r.error.clone()),
        }));
    }
    print_json(&json!({ "schema": STATUS_SCHEMA, "at": now, "ok": fresh, "stale_after_minutes": bound, "jobs": shown }));
    Ok(if fresh { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

fn print_json(value: &Value) {
    println!("{}", serde_json::to_string(value).unwrap_or_else(|_| "{}".into()));
}

fn run() -> Result<ExitCode, String> {
    let args = parse_args(&std::env::args().skip(1).collect::<Vec<_>>())?;
    let world = open(&args)?;
    let now = args.now.unwrap_or_else(cpt_client::now_unix);
    match args.command.as_str() {
        "tick" => tick(&world, now),
        "status" => status(&world, now, args.max_age_minutes),
        "check-settings" => {
            print_json(&json!({
                "schema": SETTINGS_SCHEMA,
                "ok": true,
                "stale_after_minutes": world.settings.stale_after_minutes,
                "jobs": world.settings.jobs.iter().map(|j| json!({
                    "name": j.name,
                    "program": j.program.to_string_lossy(),
                    "args": j.args,
                    "timeout_seconds": j.timeout_seconds,
                })).collect::<Vec<_>>(),
            }));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage().to_owned()),
    }
}

fn main() -> ExitCode {
    cpt_client::finish("cpt-tick", run())
}
