//! Loop run history and health. The host supplies time and validated scheduling
//! settings and serializes updates under the record lock.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// What cpt knows of a loop's runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// When its OS schedule was installed (stall is counted from here until it succeeds).
    #[serde(default)]
    pub installed_at: Option<i64>,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub finished_at: Option<i64>,
    #[serde(default)]
    pub ok_at: Option<i64>,
    #[serde(default)]
    pub exit: Option<i32>,
    /// Failed runs in a row.
    #[serde(default)]
    pub failures: u32,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub runs: u64,
    /// The last run that did not start, and why (held, running).
    #[serde(default)]
    pub skipped: Option<String>,
    /// Where its OS job appends its output, as installed (see the host's log lookup when not kept).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<PathBuf>,
}

/// What a run that was interrupted records as its error.
pub const INTERRUPTED: &str = "interrupted (not counted as a failure)";

#[derive(Debug, PartialEq, Eq)]
pub enum Stall {
    Failures,
    NeverStarted(i64),
    Running(i64),
    SinceSuccess(i64),
    SinceInstall(i64),
}

impl Record {
    pub fn start(&mut self, at: i64) {
        self.started_at = Some(at);
        self.skipped = None;
    }

    pub fn finish(&mut self, at: i64, outcome: Result<i32, String>) {
        self.finished_at = Some(at);
        self.runs = self.runs.saturating_add(1);
        self.exit = outcome.as_ref().ok().copied();
        self.error = match outcome {
            Ok(0) => None,
            Ok(code) => Some(format!("exit {code}")),
            Err(error) => Some(error),
        };
        if self.error.is_some() {
            self.failures = self.failures.saturating_add(1);
        } else {
            self.ok_at = Some(at);
            self.failures = 0;
        }
    }

    /// A run that was interrupted (cpt loop run got a signal: a person's Ctrl-C, the OS
    /// ending the job): recorded, but neither a failure nor a success. The failure streak
    /// stands as it was, and a loop that is always interrupted still stalls by
    /// `stall_after`, since it never succeeds.
    pub fn interrupted(&mut self, at: i64) {
        self.finished_at = Some(at);
        self.runs = self.runs.saturating_add(1);
        self.exit = None;
        self.error = Some(INTERRUPTED.into());
    }

    pub fn stall(&self, every: i64, stall_after: i64, timeout: i64, now: i64) -> Option<Stall> {
        if self.failures >= 2 {
            return Some(Stall::Failures);
        }
        if let (None, Some(at)) = (self.started_at, self.installed_at) {
            let age = now.saturating_sub(at);
            if age > 2 * every + 60 {
                return Some(Stall::NeverStarted(age));
            }
        }
        if let Some(start) = self.started_at {
            let age = now.saturating_sub(start);
            if timeout == 0 && self.finished_at.is_none_or(|end| end < start) && age > stall_after {
                return Some(Stall::Running(age));
            }
        }
        let age = now.saturating_sub(self.ok_at.or(self.installed_at)?);
        (age > stall_after).then_some(if self.ok_at.is_some() { Stall::SinceSuccess(age) } else { Stall::SinceInstall(age) })
    }

    /// The same failure streak keeps its subject even when the exit code changes.
    pub fn notice(&self, name: &str, compartment: &str, timestamp: impl FnOnce(i64) -> String) -> (String, String) {
        let since = self.ok_at.or(self.installed_at).unwrap_or(0);
        let subject = format!("loop:{name}:{since}:{}", self.failures.min(2));
        let what = if self.failures >= 2 {
            format!("failed 2 times in a row (last: {})", self.error.as_deref().unwrap_or("?"))
        } else {
            format!("no successful run since {}", timestamp(since))
        };
        let title = format!("loop {name} ({compartment}) has stopped: {what}. cpt loop status {name} shows its runs; its output is in the schedule's log");
        (subject, title)
    }
}

/// How often the watch runs (`cpt loop watch`, its own OS job).
pub const WATCH_EVERY: i64 = 600;
/// The watch is late past this many of its periods (or never ran since it was installed).
pub const WATCH_LATE_AFTER: i64 = 3 * WATCH_EVERY;

/// What cpt knows of the watch: the one OS job that looks at every loop, so a stall is told
/// even when no other cpt run comes by (a single loop, no intake schedule).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watch {
    #[serde(default)]
    pub installed_at: Option<i64>,
    #[serde(default)]
    pub last_at: Option<i64>,
}

impl Watch {
    pub fn warning(&self, now: i64) -> Option<String> {
        let Some(since) = self.last_at.or(self.installed_at) else {
            return Some(
                "a loop is scheduled but the watch is not: a stall is told only when another cpt run comes by (cpt loop watch schedule install)".into(),
            );
        };
        let age = now.saturating_sub(since);
        (age > WATCH_LATE_AFTER)
            .then(|| format!("the watch has not run for {age}s (it runs every {WATCH_EVERY}s): check its OS job (cpt loop watch schedule show)"))
    }
}
