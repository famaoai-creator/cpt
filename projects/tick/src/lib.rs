//! The bundled periodic tick: one loop entry that runs the registered
//! extension ticks in order, and a status that says how long ago each one
//! last succeeded.
//!
//! The resident-support parts each advance on their own tick: the
//! notification judgment (`cpt-notify tick`) decides and hands out, the
//! resume extension (`cpt-resume tick`) dispatches what was waiting. A bell
//! wakes the agent, but nothing moves while no tick runs, and a tick that
//! silently stopped is the failure nobody notices. Registering each tick
//! separately means several loop entries to keep alive and no single place
//! that says "the ticks stopped 40 minutes ago".
//!
//! `cpt-tick` is the bundle: the person lists the tick programs in
//! `<config>/ext/tick.toml`, registers one `cpt loop` entry (or one OS
//! timer) for `cpt-tick tick`, and `cpt-tick status` reports the freshness
//! of each job. It grants no permission: it only starts the programs the
//! person wrote down, in the order written, each with a time limit, and
//! records when each last started, finished and succeeded in its own
//! ledger (`cpt store`, extension `tick`, operator scope). One job failing
//! does not stop the others. Whether running a job twice is harmless stays
//! each job's own guarantee (notify's claim, resume's CAS lease); the
//! bundle adds no second path around them.

#![forbid(unsafe_code)]

use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const RUN_SCHEMA: &str = "cpt.tick-run/1";
pub const STATUS_SCHEMA: &str = "cpt.tick-status/1";
pub const SETTINGS_SCHEMA: &str = "cpt.tick-settings/1";
pub const EXT: &str = "tick";

/// The most jobs one bundle may hold. The bundle is for the handful of
/// resident ticks, not a general scheduler.
pub const MAX_JOBS: usize = 16;
/// Default per-job time limit, and the most a person may write.
pub const DEFAULT_TIMEOUT_SECONDS: u64 = 300;
pub const MAX_TIMEOUT_SECONDS: u64 = 3600;
/// Default freshness bound for `status`: a tick every 5 minutes that has
/// not succeeded for 15 is stopped, not merely late.
pub const DEFAULT_STALE_AFTER_MINUTES: u64 = 15;
pub const MAX_STALE_AFTER_MINUTES: u64 = 7 * 24 * 60;

/// One registered tick program.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub name: String,
    /// Absolute path of the program, as the person wrote it.
    pub program: PathBuf,
    /// Arguments; `{cpt}` and `{root}` are replaced at run time.
    pub args: Vec<String>,
    pub timeout_seconds: u64,
}

/// The bundle settings (`<config>/ext/tick.toml`, read through
/// `cpt settings tick`).
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub stale_after_minutes: u64,
    pub jobs: Vec<Job>,
}

const KEYS: &[&str] = &[
    "stale_after_minutes",
    "job",
    // The store registration table; cpt reads it, the bundle ignores it.
    "cpt",
];

const JOB_KEYS: &[&str] = &["name", "program", "args", "timeout_seconds"];

fn count(v: &Value, key: &str, min: u64, max: u64) -> Result<Option<u64>, String> {
    match v.get(key) {
        None => Ok(None),
        Some(x) => {
            let n = x.as_u64().filter(|n| (min..=max).contains(n)).ok_or_else(|| format!("tick settings: {key} is {min} to {max}"))?;
            Ok(Some(n))
        }
    }
}

impl Settings {
    /// Parse the settings table `cpt settings tick` returns. Unknown keys
    /// are refused: a typo must not silently drop a tick from the bundle.
    pub fn from_settings(v: &Value) -> Result<Settings, String> {
        let table = v.as_object().ok_or("tick settings: a table")?;
        for key in table.keys() {
            if !KEYS.contains(&key.as_str()) {
                return Err(format!("tick settings: {key} is not a setting ({})", KEYS.join(", ")));
            }
        }
        let stale_after_minutes = count(v, "stale_after_minutes", 1, MAX_STALE_AFTER_MINUTES)?.unwrap_or(DEFAULT_STALE_AFTER_MINUTES);
        let listed = v
            .get("job")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty() && a.len() <= MAX_JOBS)
            .ok_or_else(|| format!("tick settings: job is a list of 1 to {MAX_JOBS} tables, e.g. [[job]] name = \"notify\""))?;
        let mut jobs = Vec::new();
        let mut names = BTreeSet::new();
        for entry in listed {
            let entry_table = entry.as_object().ok_or("tick settings: job is a list of tables")?;
            for key in entry_table.keys() {
                if !JOB_KEYS.contains(&key.as_str()) {
                    return Err(format!("tick settings: job.{key} is not a setting ({})", JOB_KEYS.join(", ")));
                }
            }
            let name = entry["name"].as_str().ok_or("tick settings: job.name is a string")?.to_owned();
            cpt_client::name::check("job name", &name).map_err(|e| format!("tick settings: {e}"))?;
            if !names.insert(name.clone()) {
                return Err(format!("tick settings: job {name:?} is listed twice"));
            }
            let program = entry["program"].as_str().ok_or("tick settings: job.program is a string")?;
            if !Path::new(program).is_absolute() || !cpt_client::name::line_ok(program, 1024) {
                return Err(format!("tick settings: job {name:?}: program is an absolute path, got {program:?}"));
            }
            let args = match entry.get("args") {
                None => Vec::new(),
                Some(a) => {
                    let list =
                        a.as_array().filter(|a| a.len() <= 32).ok_or_else(|| format!("tick settings: job {name:?}: args is a list of at most 32 strings"))?;
                    let mut args = Vec::new();
                    for arg in list {
                        let arg = arg
                            .as_str()
                            .filter(|s| cpt_client::name::line_ok(s, 1024))
                            .ok_or_else(|| format!("tick settings: job {name:?}: args holds one-line strings"))?;
                        args.push(arg.to_owned());
                    }
                    args
                }
            };
            let timeout_seconds = count(entry, "timeout_seconds", 1, MAX_TIMEOUT_SECONDS)?.unwrap_or(DEFAULT_TIMEOUT_SECONDS);
            jobs.push(Job { name, program: PathBuf::from(program), args, timeout_seconds });
        }
        Ok(Settings { stale_after_minutes, jobs })
    }
}

/// Replace the placeholders a job's arguments may hold: `{cpt}` is the cpt
/// this bundle was told to use, `{root}` the managed tree. Anything else is
/// passed through as written.
pub fn substitute(arg: &str, cpt: &Path, root: &Path) -> String {
    arg.replace("{cpt}", &cpt.to_string_lossy()).replace("{root}", &root.to_string_lossy())
}

/// What the ledger remembers of one job: when it last started, finished and
/// succeeded, and how the last run ended. Times are Unix seconds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobRecord {
    pub last_started_at: Option<i64>,
    pub last_finished_at: Option<i64>,
    pub last_ok_at: Option<i64>,
    pub ok: bool,
    pub exit_code: Option<i64>,
    pub error: Option<String>,
}

impl JobRecord {
    pub fn to_value(&self) -> Value {
        json!({
            "last_started_at": self.last_started_at,
            "last_finished_at": self.last_finished_at,
            "last_ok_at": self.last_ok_at,
            "ok": self.ok,
            "exit_code": self.exit_code,
            "error": self.error,
        })
    }

    pub fn from_value(v: &Value) -> JobRecord {
        JobRecord {
            last_started_at: v["last_started_at"].as_i64(),
            last_finished_at: v["last_finished_at"].as_i64(),
            last_ok_at: v["last_ok_at"].as_i64(),
            ok: v["ok"] == true,
            exit_code: v["exit_code"].as_i64(),
            error: v["error"].as_str().map(str::to_owned),
        }
    }

    /// Fold one finished run into the record. `last_ok_at` only moves
    /// forward: a later failure does not erase when the job last succeeded,
    /// and a clock that went backwards does not move it back either.
    pub fn record_run(&mut self, started_at: i64, finished_at: i64, exit_code: Option<i64>, error: Option<String>) {
        self.last_started_at = Some(started_at);
        self.last_finished_at = Some(finished_at);
        self.ok = error.is_none() && exit_code == Some(0);
        self.exit_code = exit_code;
        self.error = error;
        if self.ok {
            self.last_ok_at = Some(self.last_ok_at.map_or(finished_at, |at| at.max(finished_at)));
        }
    }
}

/// How fresh one job is at `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Freshness {
    /// Whole minutes since the job last succeeded; `None` when it never
    /// has (or there is no record at all).
    pub age_minutes: Option<i64>,
    /// True when the job never succeeded, or last succeeded longer ago
    /// than the bound. A job whose last run failed is stale only by age:
    /// the failure itself is in the record, and a fresh failure with a
    /// recent success is a job that is running, not one that stopped.
    pub stale: bool,
}

pub fn freshness(record: Option<&JobRecord>, now: i64, stale_after_minutes: u64) -> Freshness {
    let age_minutes = record.and_then(|r| r.last_ok_at).map(|at| now.saturating_sub(at).div_euclid(60));
    let stale = age_minutes.is_none_or(|age| age > 0 && age as u64 > stale_after_minutes);
    Freshness { age_minutes, stale }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(text: &str) -> Result<Settings, String> {
        Settings::from_settings(&serde_json::from_str(text).unwrap())
    }

    #[test]
    fn the_readme_shape_parses_with_defaults() {
        let s = settings(
            r#"{"job":[
                {"name":"notify","program":"/abs/cpt-notify","args":["tick","--cpt","{cpt}"]},
                {"name":"resume","program":"/abs/cpt-resume","args":["tick","--cpt","{cpt}"],"timeout_seconds":60}
            ],"cpt":{"scopes":["operator"]}}"#,
        )
        .unwrap();
        assert_eq!(s.stale_after_minutes, DEFAULT_STALE_AFTER_MINUTES);
        assert_eq!(s.jobs.len(), 2);
        assert_eq!(s.jobs[0].timeout_seconds, DEFAULT_TIMEOUT_SECONDS);
        assert_eq!(s.jobs[1].timeout_seconds, 60);
    }

    #[test]
    fn a_typo_or_a_bad_job_is_refused() {
        for bad in [
            r#"{"jobs":[]}"#,
            r#"{"job":[]}"#,
            r#"{"job":[{"name":"notify","program":"cpt-notify"}]}"#,
            r#"{"job":[{"name":"notify","program":"/abs/x"},{"name":"notify","program":"/abs/y"}]}"#,
            r#"{"job":[{"name":"notify","program":"/abs/x","every":"5m"}]}"#,
            r#"{"job":[{"name":"notify","program":"/abs/x","timeout_seconds":0}]}"#,
            r#"{"stale_after_minutes":0,"job":[{"name":"n","program":"/abs/x"}]}"#,
        ] {
            assert!(settings(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn placeholders_are_replaced_and_the_rest_is_left_alone() {
        assert_eq!(substitute("--cpt={cpt}", Path::new("/abs/cpt"), Path::new("/tree")), "--cpt=/abs/cpt");
        assert_eq!(substitute("{root}/x", Path::new("/abs/cpt"), Path::new("/tree")), "/tree/x");
        assert_eq!(substitute("tick", Path::new("/abs/cpt"), Path::new("/tree")), "tick");
    }

    #[test]
    fn freshness_is_by_last_success_and_never_is_stale() {
        let now = 1_000_000;
        assert_eq!(freshness(None, now, 15), Freshness { age_minutes: None, stale: true });
        let mut r = JobRecord::default();
        r.record_run(now - 600, now - 590, Some(0), None);
        assert_eq!(freshness(Some(&r), now, 15), Freshness { age_minutes: Some(9), stale: false });
        // A fresh failure does not erase the last success; age still rules.
        r.record_run(now - 60, now - 50, Some(2), Some("boom".into()));
        assert!(!r.ok);
        assert_eq!(freshness(Some(&r), now, 15).age_minutes, Some(9));
        assert!(freshness(Some(&r), now + 3600, 15).stale);
        // last_ok_at never moves backwards.
        r.record_run(now - 7200, now - 7190, Some(0), None);
        assert_eq!(r.last_ok_at, Some(now - 590));
        assert!(!freshness(Some(&r), i64::MAX, u64::MAX).stale);
        assert!(!freshness(Some(&r), i64::MIN, 15).stale);
    }
}
