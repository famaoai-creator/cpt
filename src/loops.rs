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
//! timeout = "20m"                      # one run at most (default: stall_after); then stopped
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
    !name.is_empty() && name.len() <= 48 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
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
            return Err(bad("a name is 1 to 48 lowercase letters, digits and '-'"));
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
        let timeout = dur("timeout")?.unwrap_or(stall_after);
        if timeout < 1 {
            return Err(bad("timeout is 1s at least"));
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
    let l = fs::OpenOptions::new().create(true).truncate(false).write(true).open(d.join(".records.lock")).map_err(|e| e.to_string())?;
    l.lock().map_err(|e| format!("cannot lock {}: {e}", d.display()))?;
    let mut r = record(state, name);
    f(&mut r);
    save(state, name, &r)?;
    Ok(r)
}

/// The schedule was installed (or removed: `None`).
pub fn mark_installed(state: &Path, name: &str, at: Option<i64>) -> Result<(), String> {
    update(state, name, |r| r.installed_at = at).map(|_| ())
}

/// Why a loop is stalled, if it is.
pub fn stalled(l: &Loop, r: &Record, now: i64) -> Option<String> {
    if r.failures >= 2 {
        return Some(format!("failed {} times in a row (last: {})", r.failures, r.error.as_deref().unwrap_or("?")));
    }
    let since = r.ok_at.or(r.installed_at)?;
    (now - since > l.stall_after).then(|| match r.ok_at {
        Some(_) => format!("no successful run for {}s (stall_after {}s)", now - since, l.stall_after),
        None => format!("no successful run in {}s since it was installed", now - since),
    })
}

/// One loop's standing, for `cpt loop status`.
pub fn status(state: &Path, l: &Loop, now: i64) -> Value {
    let r = record(state, &l.name);
    json!({ "name": l.name, "compartment": l.compartment, "program": l.program, "every_seconds": l.every,
            "stall_after_seconds": l.stall_after, "record": r, "stalled": stalled(l, &r, now) })
}

/// The run's lock: `None` when another run of the loop holds it.
fn lock(state: &Path, name: &str) -> Result<Option<fs::File>, String> {
    let d = dir(state);
    crate::platform::create_private_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let f = fs::OpenOptions::new().create(true).truncate(false).write(true).open(d.join(format!("{name}.lock"))).map_err(|e| e.to_string())?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(format!("cannot lock loop {name}: {e}")),
    }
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
    crate::audit::append(root, &json!({ "tool": "cpt loop", "access": "loop", "event": "run", "name": l.name, "compartment": l.compartment,
        "exit": exit, "error": error, "seconds": finished - started }))?;
    Ok(json!({ "name": l.name, "exit": exit, "error": error, "seconds": finished - started, "failures": r.failures }))
}

fn launch(l: &Loop, cpt: &Path) -> Result<i32, String> {
    if let Some(sha) = &l.sha256 {
        crate::ext::pin_holds(&l.program.to_string_lossy(), sha)?;
    }
    let mut child = std::process::Command::new(&l.program)
        .args(l.argv(cpt))
        .stdin(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", l.program.display()))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(l.timeout as u64);
    loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(s.code().unwrap_or(-1));
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("stopped after its timeout of {}s", l.timeout));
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
        let title = format!("loop {} ({}) has stopped: {what}. cpt loop status {} shows its runs; its output is in the schedule's log", l.name, l.compartment, l.name);
        let before = crate::queue::all(state)?.iter().any(|q| q.subject == subject);
        let id = crate::queue::put_referenced(state, &l.compartment, crate::queue::Kind::Inform, &title, &[], "cpt loop", false, false, now, Some(&subject), true).map_err(|e| e.to_string())?;
        if !before {
            out.push(id);
        }
    }
    Ok(out)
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
    fn a_loop_stalls_when_it_has_not_succeeded_for_a_while_or_failed_twice() {
        let l = &parse(&one()).unwrap()[0];
        let mut r = Record::default();
        // Never installed, never run: nothing to wait for yet.
        assert_eq!(stalled(l, &r, 10_000), None);
        r.installed_at = Some(0);
        assert_eq!(stalled(l, &r, 900), None);
        assert!(stalled(l, &r, 901).unwrap().contains("since it was installed"));
        r.ok_at = Some(1000);
        assert_eq!(stalled(l, &r, 1500), None);
        r.failures = 2;
        assert!(stalled(l, &r, 1500).unwrap().contains("2 times"));
    }
}
