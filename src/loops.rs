//! Loops: a program the OS runs again and again, for one compartment (an extension's
//! `tick`, such as `cpt-desk tick`), and cpt noticing when one stops.
//!
//! The person declares them in `<config>/loops.toml` (a governed file: used only as the
//! person accepted it, `cpt ext accept`):
//!
//! ```toml
//! [loop.desk-acme]
//! compartment = "acme"
//! program = "/abs/cpt-desk"            # absolute
//! args = ["--settings", "{cpt}", "tick"] # {cpt}: this cpt's own path
//! every = "5m"                         # 1m to 1d
//! stall_after = "30m"                  # default: three times every
//! timeout = "20m"                      # one run at most (default: stall_after); then stopped.
//!                                      # "none": never stopped for its length; a run still
//!                                      # going past stall_after is told to the person
//! sha256 = "..."                       # optional pin of the program
//! ```
//!
//! What the OS runs is `cpt loop run <name>`: it runs at most one at a time per loop (a
//! lock; a second one is skipped), checks holds under that lock (`all`, `compartment:<c>`,
//! `loop:<name>`),
//! stops a run past its timeout, and records each run (`<state>/loops/<name>.json`) and the
//! audit log. A loop is *stalled* when it has not succeeded for `stall_after` since it last
//! did (or since it was installed), or failed twice in a row. Any cpt run that rounds up
//! the person's queue (the autonomy round of a scheduled intake poll, another loop's run,
//! `cpt queue`) tells the person once per stall, in the loop's compartment's queue.

use crate::intake::duration_words as words;
use crate::label::CompartmentId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub const FILE: &str = "loops.toml";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Loop {
    pub name: String,
    pub compartment: CompartmentId,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub every: i64,
    pub stall_after: i64,
    pub timeout: i64,
    pub sha256: Option<String>,
}

impl Loop {
    /// The hold scopes that stop it (besides `all`).
    pub fn scopes(&self) -> Vec<String> {
        vec![format!("compartment:{}", self.compartment), format!("loop:{}", self.name)]
    }

    /// Its arguments, `{cpt}` replaced by this cpt's path.
    pub fn argv(&self, cpt: &Path) -> Vec<String> {
        self.args.iter().map(|a| a.replace("{cpt}", &cpt.to_string_lossy())).collect()
    }
}

/// Whether `name` may name a loop (also in a hold scope and an OS job's name).
pub fn name_ok(name: &str) -> bool {
    crate::name::ok(name)
}

/// The loops of `<config>/loops.toml` (none if there is no file).
pub fn read(config: &Path) -> Result<Vec<Loop>, String> {
    let p = config.join(FILE);
    let text = match fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    parse(&text).map_err(|e| format!("{}: {e}", p.display()))
}

pub fn parse(text: &str) -> Result<Vec<Loop>, String> {
    let v: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let Some(t) = v.as_table() else { return Ok(out) };
    for k in t.keys() {
        if k != "loop" {
            return Err(format!("unknown table {k:?}: loops are [loop.<name>]"));
        }
    }
    let Some(loops) = t.get("loop").and_then(|l| l.as_table()) else { return Ok(out) };
    for (name, l) in loops {
        let bad = |what: &str| format!("loop {name}: {what}");
        if !name_ok(name) {
            return Err(bad("a name is lowercase letters, digits, '-' and '_', a letter or digit first, at most 63"));
        }
        let l = l.as_table().ok_or_else(|| bad("a table"))?;
        for k in l.keys() {
            if !["compartment", "program", "args", "every", "stall_after", "timeout", "sha256"].contains(&k.as_str()) {
                return Err(bad(&format!("unknown key {k:?}")));
            }
        }
        let s = |k: &str| l.get(k).and_then(|x| x.as_str());
        let compartment = CompartmentId::new(s("compartment").ok_or_else(|| bad("compartment"))?).map_err(|e| bad(&e.to_string()))?;
        let program = PathBuf::from(s("program").ok_or_else(|| bad("program"))?);
        if !program.is_absolute() {
            return Err(bad("program is an absolute path"));
        }
        let args = match l.get("args") {
            None => Vec::new(),
            Some(a) => a
                .as_array()
                .ok_or_else(|| bad("args is a list of strings"))?
                .iter()
                .map(|x| x.as_str().map(str::to_owned).ok_or_else(|| bad("args is a list of strings")))
                .collect::<Result<_, _>>()?,
        };
        let dur = |k: &str| -> Result<Option<i64>, String> { s(k).map(crate::intake::duration).transpose().map_err(|e| bad(&format!("{k}: {e}"))) };
        let every = dur("every")?.ok_or_else(|| bad("every (5m)"))?;
        if !(60..=86_400).contains(&every) {
            return Err(bad("every is 1m to 1d"));
        }
        let stall_after = dur("stall_after")?.unwrap_or(every * 3);
        if stall_after <= every {
            return Err(bad("stall_after is longer than every"));
        }
        // "none": the run is never stopped for its length (a program that keeps leases of its
        // own while it works, as cpt-desk's tick); one still going past stall_after is told
        // to the person instead (stalled), once.
        let timeout = match s("timeout") {
            Some("none") => 0,
            _ => dur("timeout")?.unwrap_or(stall_after),
        };
        if timeout < 0 || (timeout == 0 && s("timeout") != Some("none")) {
            return Err(bad("timeout is 1s at least, or \"none\""));
        }
        let sha256 = s("sha256").map(str::to_owned);
        if sha256.as_ref().is_some_and(|h| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err(bad("sha256 is 64 hex digits"));
        }
        out.push(Loop { name: name.clone(), compartment, program, args, every, stall_after, timeout, sha256 });
    }
    Ok(out)
}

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
    /// Where its OS job appends its output, as installed (see [`log_of`] when not kept).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<PathBuf>,
}

fn dir(state: &Path) -> PathBuf {
    state.join("loops")
}

fn record_path(state: &Path, name: &str) -> PathBuf {
    dir(state).join(format!("{name}.json"))
}

pub fn record(state: &Path, name: &str) -> Record {
    fs::read(record_path(state, name)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(state: &Path, name: &str, r: &Record) -> Result<(), String> {
    let d = dir(state);
    crate::platform::create_private_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    crate::channel::write_json(&record_path(state, name), &serde_json::to_value(r).map_err(|e| e.to_string())?)
}

/// Change a loop's record under its record lock (runs and installs may meet).
fn update(state: &Path, name: &str, f: impl FnOnce(&mut Record)) -> Result<Record, String> {
    let d = dir(state);
    crate::platform::create_private_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let _lock = crate::platform::lock_file(&d.join(".records.lock"))?;
    let mut r = record(state, name);
    f(&mut r);
    save(state, name, &r)?;
    Ok(r)
}

/// The schedule was installed (or removed: `None`).
pub fn mark_installed(state: &Path, name: &str, at: Option<i64>) -> Result<(), String> {
    update(state, name, |r| r.installed_at = at).map(|_| ())
}

/// Where the installed OS job appends its output (`crate::platform::schedule_log`), kept
/// with the record so that the status and a stall's inform can name it (`None`: removed).
pub fn mark_log(state: &Path, name: &str, log: Option<&Path>) -> Result<(), String> {
    update(state, name, |r| r.log = log.map(Path::to_path_buf)).map(|_| ())
}

/// Where a loop's output is: what its install kept, else `<state>/loops/<name>.log` (where
/// a job installed before the place was kept writes).
pub fn log_of(state: &Path, name: &str, r: &Record) -> PathBuf {
    r.log.clone().unwrap_or_else(|| dir(state).join(format!("{name}.log")))
}

/// Why a loop is stalled, if it is. Its durations are in a person's words (`29h38m`); the
/// numbers of `status` stay in seconds.
pub fn stalled(l: &Loop, r: &Record, now: i64) -> Option<String> {
    if r.failures >= 2 {
        return Some(format!("failed {} times in a row (last: {})", r.failures, r.error.as_deref().unwrap_or("?")));
    }
    // Installed, but the OS has not started it in two of its turns (and a minute): something
    // keeps the OS job from running (its log may be empty: the OS stopped it before cpt ran).
    if let (None, Some(i)) = (r.started_at, r.installed_at) {
        if now - i > 2 * l.every + 60 {
            // The job's log is (or was, before a re-install) under the state folder: where the
            // OS's scheduler cannot open it, the job never starts. A state folder that is not
            // named in the environment is under the person's home.
            let state = std::env::var_os("CPT_STATE_DIR").map(PathBuf::from).unwrap_or_default();
            let hint = crate::platform::unstarted_hint(crate::platform::Os::host(), &[&state]).map(|h| format!("; {h}")).unwrap_or_default();
            return Some(format!("installed {} ago, never started by the OS: check its OS job (cpt loop schedule {} show){hint}", words(now - i), l.name));
        }
    }
    // A run going on (no timeout) for longer than stall_after: the person is told, the run
    // is left alone.
    if let (Some(s), None) = (r.started_at, r.finished_at.filter(|f| Some(*f) >= r.started_at)) {
        if l.timeout == 0 && now - s > l.stall_after {
            return Some(format!("one run has gone on for {} (stall_after {}; timeout none: it is not stopped)", words(now - s), words(l.stall_after)));
        }
    }
    let since = r.ok_at.or(r.installed_at)?;
    (now - since > l.stall_after).then(|| match r.ok_at {
        Some(_) => format!("no successful run for {} (stall_after {})", words(now - since), words(l.stall_after)),
        None => format!("no successful run in {} since it was installed", words(now - since)),
    })
}

/// One loop's standing, for `cpt loop status`.
pub fn status(state: &Path, l: &Loop, now: i64) -> Value {
    let r = record(state, &l.name);
    json!({ "name": l.name, "compartment": l.compartment, "program": l.program, "every_seconds": l.every,
            "stall_after_seconds": l.stall_after, "record": r, "log": log_of(state, &l.name, &r), "stalled": stalled(l, &r, now) })
}

/// The run's lock: `None` when another run of the loop holds it.
fn lock(state: &Path, name: &str) -> Result<Option<fs::File>, String> {
    let d = dir(state);
    crate::platform::create_private_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    crate::platform::try_lock_file(&d.join(format!("{name}.lock")))
}

/// One run of `l`, as the OS starts it: held → skipped; already running → skipped; else
/// the program runs (its output goes where cpt's does), stopped past its timeout.
pub fn run(root: &Path, state: &Path, l: &Loop, cpt: &Path) -> Result<Value, String> {
    let Some(_lock) = lock(state, &l.name)? else {
        update(state, &l.name, |r| r.skipped = Some("another run of it is still going".into()))?;
        return Ok(json!({ "name": l.name, "skipped": "another run of it is still going" }));
    };
    // The hold is read under the run's lock: after a hold, only the run already past this
    // point starts (checked before the lock, two waiting runs could both start; model A6).
    if let Some(h) = crate::autonomy::held(state, &l.scopes())? {
        let why = format!("held: {} ({})", h.scope, h.reason);
        update(state, &l.name, |r| r.skipped = Some(why.clone()))?;
        return Ok(json!({ "name": l.name, "skipped": why }));
    }
    let started = crate::clock::now_unix();
    update(state, &l.name, |r| {
        r.started_at = Some(started);
        r.skipped = None;
    })?;
    let outcome = launch(l, cpt);
    let finished = crate::clock::now_unix();
    let (exit, error) = match &outcome {
        Ok(0) => (Some(0), None),
        Ok(c) => (Some(*c), Some(format!("exit {c}"))),
        Err(e) => (None, Some(e.clone())),
    };
    let r = update(state, &l.name, |r| {
        r.finished_at = Some(finished);
        r.exit = exit;
        r.runs += 1;
        if error.is_none() {
            r.ok_at = Some(finished);
            r.failures = 0;
            r.error = None;
        } else {
            r.failures += 1;
            r.error = error.clone();
        }
    })?;
    crate::audit::append(
        root,
        &json!({ "tool": "cpt loop", "access": "loop", "event": "run", "name": l.name, "compartment": l.compartment,
        "exit": exit, "error": error, "seconds": finished - started }),
    )?;
    Ok(json!({ "name": l.name, "exit": exit, "error": error, "seconds": finished - started, "failures": r.failures }))
}

fn launch(l: &Loop, cpt: &Path) -> Result<i32, String> {
    // A pinned loop runs the copy the pin was checked on: rewriting its program
    // afterwards — or between the check and this start — changes nothing.
    let (mut command, _pinned) = match &l.sha256 {
        Some(sha) => {
            let (c, g) = cpt_client::pinned::pinned_command(&l.program.to_string_lossy(), sha)?;
            (c, Some(g))
        }
        None => (std::process::Command::new(&l.program), None),
    };
    command.args(l.argv(cpt)).stdin(std::process::Stdio::null());
    crate::platform::isolate(&mut command);
    let mut child = command.spawn().map_err(|e| format!("cannot start {}: {e}", l.program.display()))?;
    let deadline = (l.timeout > 0).then(|| std::time::Instant::now() + std::time::Duration::from_secs(l.timeout as u64));
    loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(s.code().unwrap_or(-1));
        }
        if deadline.is_some_and(|d| std::time::Instant::now() >= d) {
            crate::platform::stop(child.id(), crate::platform::Stop::Tree);
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("stopped after its timeout of {}", words(l.timeout)));
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// Tell the person, once per stall, of each loop that stalled: an `inform` in its
/// compartment's queue. Returns the questions put.
pub fn inform_stalled(state: &Path, config: &Path, now: i64) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for l in read(config)? {
        let r = record(state, &l.name);
        if stalled(&l, &r, now).is_none() {
            continue;
        }
        // One stall: from the last success (or install) and the failures since. Its words
        // depend on the record only, so a second look (another run, at once) finds the same
        // question under the queue's lock and asks nothing new (model A6).
        let since = r.ok_at.or(r.installed_at).unwrap_or(0);
        let subject = format!("loop:{}:{since}:{}", l.name, r.failures.min(2));
        let what = if r.failures >= 2 {
            format!("failed {} times in a row (last: {})", r.failures.min(2), r.error.as_deref().unwrap_or("?"))
        } else {
            format!("no successful run since {}", crate::clock::rfc3339(since))
        };
        // The title is a function of the subject (the queue refuses another title under one
        // subject): the log's place, which an install may change, is not in it. `cpt loop
        // status`, which it names, shows the place (`log`).
        let title =
            format!("loop {} ({}) has stopped: {what}. cpt loop status {} shows its runs; its output is in the schedule's log", l.name, l.compartment, l.name);
        let before = crate::queue::all(state)?.iter().any(|q| q.subject == subject);
        let id = crate::queue::put_referenced(
            None,
            state,
            &l.compartment,
            crate::queue::Kind::Inform,
            &title,
            &[],
            "cpt loop",
            false,
            false,
            now,
            Some(&subject),
            true,
        )
        .map_err(|e| e.to_string())?;
        if !before {
            out.push(id);
        }
    }
    Ok(out)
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

fn watch_path(state: &Path) -> PathBuf {
    // Not a loop's name: a name starts with a letter or a digit (crate::name::ok).
    dir(state).join("_watch.json")
}

pub fn watch_record(state: &Path) -> Watch {
    fs::read(watch_path(state)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Change the watch's record under the records' lock.
fn update_watch(state: &Path, f: impl FnOnce(&mut Watch)) -> Result<Watch, String> {
    let d = dir(state);
    crate::platform::create_private_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let _lock = crate::platform::lock_file(&d.join(".records.lock"))?;
    let mut w = watch_record(state);
    f(&mut w);
    crate::channel::write_json(&watch_path(state), &serde_json::to_value(&w).map_err(|e| e.to_string())?)?;
    Ok(w)
}

/// The watch's OS job was installed (or removed: `None`).
pub fn mark_watch_installed(state: &Path, at: Option<i64>) -> Result<(), String> {
    update_watch(state, |w| w.installed_at = at).map(|_| ())
}

/// One run of the watch: tell the person of each stalled loop (once per stall), and say
/// which are stalled now. It starts nothing and changes no loop.
pub fn watch(state: &Path, config: &Path, now: i64) -> Result<Value, String> {
    let loops = read(config)?;
    let informed = inform_stalled(state, config, now)?;
    let stalled: Vec<_> = loops.iter().filter(|l| stalled(l, &record(state, &l.name), now).is_some()).map(|l| l.name.clone()).collect();
    update_watch(state, |w| w.last_at = Some(now))?;
    Ok(json!({ "at": now, "loop_count": loops.len(), "stalled": stalled, "informed": informed }))
}

/// Why the watch cannot be counted on, if it cannot: a loop is scheduled but no watch is,
/// or the watch has not run for [`WATCH_LATE_AFTER`].
pub fn watch_late(state: &Path, loops: &[Loop], now: i64) -> Option<String> {
    let scheduled = loops.iter().any(|l| record(state, &l.name).installed_at.is_some());
    if !scheduled {
        return None;
    }
    let w = watch_record(state);
    let Some(since) = w.last_at.or(w.installed_at) else {
        return Some("a loop is scheduled but the watch is not: a stall is told only when another cpt run comes by (cpt loop watch schedule install)".into());
    };
    (now - since > WATCH_LATE_AFTER).then(|| {
        let hint = crate::platform::unstarted_hint(crate::platform::Os::host(), &[state]).map(|h| format!("; {h}")).unwrap_or_default();
        format!("the watch has not run for {}s (it runs every {WATCH_EVERY}s): check its OS job (cpt loop watch schedule show){hint}", now - since)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    const PROGRAM: &str = "C:/Windows/System32/cmd.exe";
    #[cfg(not(windows))]
    const PROGRAM: &str = "/bin/sh";

    fn one() -> String {
        format!("[loop.desk-acme]\ncompartment = \"acme\"\nprogram = \"{PROGRAM}\"\nargs = [\"-c\", \"exit 0\"]\nevery = \"5m\"\n")
    }

    #[test]
    fn a_loop_is_read_with_its_defaults_and_refused_when_unclear() {
        let one = one();
        let l = &parse(&one).unwrap()[0];
        assert_eq!((l.every, l.stall_after, l.timeout), (300, 900, 900));
        assert_eq!(l.scopes(), ["compartment:acme", "loop:desk-acme"]);
        assert_eq!(Loop { args: vec!["--settings".into(), "{cpt}".into()], ..l.clone() }.argv(Path::new("/x/cpt")), ["--settings", "/x/cpt"]);
        for bad in [
            one.replace(PROGRAM, "sh"),
            one.replace("5m", "10s"),
            one.replace("desk-acme", "Desk"),
            format!("{one}stall_after = \"5m\"\n"),
            format!("{one}shell = true\n"),
            "[loops.x]\n".to_owned(),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_loop_the_os_never_started_is_told_within_two_turns() {
        let l = &parse(&one()).unwrap()[0];
        let r = Record { installed_at: Some(1000), ..Record::default() };
        assert_eq!(stalled(l, &r, 1000 + 600), None, "two turns not yet past");
        let s = stalled(l, &r, 1000 + 661).unwrap();
        assert!(s.contains("never started by the OS") && s.contains("cpt loop schedule desk-acme show"), "{s}");
        // Once it ran, the usual rules.
        let ran = Record { started_at: Some(1100), finished_at: Some(1110), ok_at: Some(1110), ..r.clone() };
        assert_eq!(stalled(l, &ran, 1000 + 661), None);
        // The hint where the OS has one.
        use crate::platform::{unstarted_hint, Os};
        let ext = std::path::Path::new("/Volumes/data/run/state");
        let hint = unstarted_hint(Os::Darwin, &[std::path::Path::new("/usr/bin/x"), ext]).unwrap();
        assert!(hint.contains("a log or a state folder under /Volumes is the likely cause") && !hint.contains("Full Disk Access"), "{hint}");
        assert_eq!(unstarted_hint(Os::Darwin, &[std::path::Path::new("/Users/a/cpt")]), None);
        assert_eq!(unstarted_hint(Os::Linux, &[ext]), None);
    }

    #[test]
    fn a_loop_without_a_timeout_is_never_stopped_and_a_long_run_is_told_not_killed() {
        let l = &parse(&format!("{}timeout = \"none\"\nstall_after = \"2h\"\n", one())).unwrap()[0];
        assert_eq!(l.timeout, 0);
        assert!(parse(&format!("{}timeout = \"0s\"\n", one())).is_err());
        let r = Record { installed_at: Some(0), ok_at: Some(50), started_at: Some(100), finished_at: Some(50), ..Record::default() };
        assert_eq!(stalled(l, &r, 50 + 7200), None, "a long run within stall_after");
        assert!(stalled(l, &r, 100 + 7201).unwrap().contains("not stopped"));
        // Finished: the usual rule.
        let done = Record { finished_at: Some(200), ok_at: Some(200), ..r.clone() };
        assert_eq!(stalled(l, &done, 300), None);
    }

    #[test]
    fn a_loop_stalls_when_it_has_not_succeeded_for_a_while_or_failed_twice() {
        let l = &parse(&one()).unwrap()[0];
        let mut r = Record::default();
        // Never installed, never run: nothing to wait for yet.
        assert_eq!(stalled(l, &r, 10_000), None);
        // Installed and started, never succeeded: stalled after stall_after.
        (r.installed_at, r.started_at, r.finished_at) = (Some(0), Some(1), Some(2));
        assert_eq!(stalled(l, &r, 900), None);
        assert!(stalled(l, &r, 901).unwrap().contains("since it was installed"));
        // The reason says how long as a person reads it, not in raw seconds.
        assert_eq!(stalled(l, &r, 106_708).unwrap(), "no successful run in 29h38m since it was installed");
        r.ok_at = Some(1000);
        assert_eq!(stalled(l, &r, 1000 + 3 * 86400 + 4 * 3600 + 5).unwrap(), "no successful run for 3d4h (stall_after 15m)");
        assert_eq!(stalled(l, &r, 1500), None);
        r.failures = 2;
        assert!(stalled(l, &r, 1500).unwrap().contains("2 times"));
    }

    #[test]
    fn a_duration_is_said_in_the_words_it_is_written_in() {
        use crate::intake::duration;
        for (secs, said) in [
            (0, "0s"),
            (45, "45s"),
            (59, "59s"),
            (60, "1m"),
            (61, "1m1s"),
            (300, "5m"),
            (3600, "1h"),
            (3601, "1h"),
            (3661, "1h1m"),
            (10_800, "3h"),
            (86_400, "24h"),
            (106_708, "29h38m"),
            (2 * 86_400, "2d"),
            (3 * 86_400 + 4 * 3600 + 5 * 60, "3d4h"),
            (30 * 86_400 + 59, "30d"),
            (-5, "0s"),
        ] {
            assert_eq!(words(secs), said, "{secs}");
        }
        // Whole units come back as they were said.
        for secs in [1, 45, 60, 300, 900, 3600, 10_800, 86_400, 2 * 86_400, 30 * 86_400] {
            assert_eq!(duration(&words(secs)), Ok(secs), "{secs}");
        }
        for said in ["45s", "5m", "3h", "2d"] {
            assert_eq!(words(duration(said).unwrap()), said);
        }
    }

    #[test]
    fn the_watch_is_late_only_when_a_loop_is_scheduled_and_it_has_not_run() {
        let t = tempfile::tempdir().unwrap();
        let state = t.path();
        let l = parse(&one()).unwrap();
        // Nothing scheduled: nothing to watch.
        assert_eq!(watch_late(state, &l, 10_000), None);
        mark_installed(state, "desk-acme", Some(0)).unwrap();
        assert!(watch_late(state, &l, 10).unwrap().contains("not"), "a scheduled loop without a watch");
        mark_watch_installed(state, Some(100)).unwrap();
        assert_eq!(watch_late(state, &l, 100 + WATCH_LATE_AFTER), None);
        assert!(watch_late(state, &l, 101 + WATCH_LATE_AFTER).unwrap().contains("has not run"));
        update_watch(state, |w| w.last_at = Some(5000)).unwrap();
        assert_eq!(watch_late(state, &l, 5000 + WATCH_LATE_AFTER), None);
    }
}
