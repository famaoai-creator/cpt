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
use cpt_services::loops::Stall;
pub use cpt_services::loops::{Record, Watch, WATCH_EVERY, WATCH_LATE_AFTER};
use serde::Serialize;
use serde_json::{json, Value};
#[cfg(test)]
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
    /// Group name and position in its ordered membership.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<(String, usize)>,
    pub sha256: Option<String>,
}

impl Loop {
    fn stall(&self, record: &Record, now: i64) -> Option<Stall> {
        record.stall(self.every, self.stall_after, self.timeout, now)
    }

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
    let text = match cpt_client::files::read_text_at_most(&p, crate::ext::MAX_CONFIG_TEXT as u64) {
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
        if k != "loop" && k != "loop_group" {
            return Err(format!("unknown table {k:?}: loops are [loop.<name>]"));
        }
    }
    let empty = toml::Table::new();
    let table = |key: &str| t.get(key).map_or(Ok(&empty), |v| v.as_table().ok_or_else(|| format!("{key} must be a table")));
    let loops = table("loop")?;
    let mut membership = std::collections::BTreeMap::new();
    for (name, value) in table("loop_group")? {
        if !name_ok(name) || loops.contains_key(name) {
            return Err(format!("invalid or conflicting loop group name {name:?}"));
        }
        let group = value
            .as_table()
            .filter(|g| g.keys().all(|k| matches!(k.as_str(), "members" | "every")))
            .ok_or_else(|| format!("loop_group {name}: expected members and every"))?;
        let every = crate::intake::duration(group.get("every").and_then(toml::Value::as_str).ok_or_else(|| format!("loop_group {name}: missing every"))?)?;
        let members = group
            .get("members")
            .and_then(toml::Value::as_array)
            .filter(|m| (1..=16).contains(&m.len()))
            .ok_or_else(|| format!("loop_group {name}: expected 1 to 16 members"))?;
        for (index, member) in members.iter().enumerate() {
            let key = member.as_str().filter(|m| loops.contains_key(*m)).ok_or_else(|| format!("loop_group {name}: expected an existing loop name"))?;
            if membership.insert(key, (name, index, every)).is_some() {
                return Err(format!("loop {key} belongs to more than one group or is repeated"));
            }
        }
    }
    for (name, l) in loops {
        let bad = |what: &str| format!("loop {name}: {what}");
        if !name_ok(name) {
            return Err(bad("a name is lowercase letters, digits, '-' and '_', a letter or digit first, at most 63"));
        }
        let l = l.as_table().ok_or_else(|| bad("a table"))?;
        for (k, value) in l {
            // A mistyped pin or timeout must never silently turn into a default.
            if membership.contains_key(name.as_str()) && k != "args" && !value.is_str() {
                return Err(bad(&format!("{k:?} must be a string")));
            }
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
        let (every, group) = match membership.get(name.as_str()) {
            Some((group, index, every)) => {
                if l.contains_key("every") && dur("every")? != Some(*every) {
                    return Err(bad("every must match the loop group or be omitted"));
                }
                (*every, Some(((*group).clone(), *index)))
            }
            None => (dur("every")?.ok_or_else(|| bad("every (5m)"))?, None),
        };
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
        let sha256 = match s("sha256") {
            None => None,
            Some(h) => Some(cpt_client::sha256_pin(h).ok_or_else(|| bad("sha256 is 64 hex digits"))?),
        };
        if group.is_some() {
            if timeout == 0 {
                return Err(bad("group members need a finite timeout"));
            }
            if !cpt_client::name::line_ok(&program.to_string_lossy(), 1024) || args.len() > 32 || args.iter().any(|a| !cpt_client::name::line_ok(a, 1024)) {
                return Err(bad("group members take up to 32 arguments and one-line paths and arguments of up to 1024 characters"));
            }
        }
        out.push(Loop { group, name: name.clone(), compartment, program, args, every, stall_after, timeout, sha256 });
    }
    Ok(out)
}

fn dir(state: &Path) -> PathBuf {
    state.join("loops")
}

fn record_path(state: &Path, name: &str) -> PathBuf {
    dir(state).join(format!("{name}.json"))
}

/// A loop's record for showing: none yet, or one that cannot be read, is empty. What decides
/// or writes reads it with [`record_kept`].
pub fn record(state: &Path, name: &str) -> Record {
    record_kept(state, name).unwrap_or_default()
}

/// A loop's record as it is kept: none yet is empty; one that cannot be read is an error,
/// never an empty record (which says the loop was never installed and never failed, so its
/// stall is not seen, and which the next run would write over what was kept).
pub fn record_kept(state: &Path, name: &str) -> Result<Record, String> {
    crate::channel::read_json(&record_path(state, name)).map_err(|e| format!("{e}; repair the file, or remove it and install the loop's schedule again"))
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
    let mut r = record_kept(state, name)?;
    f(&mut r);
    save(state, name, &r)?;
    Ok(r)
}

/// The schedule was installed (or removed: `None`).
pub fn mark_installed(state: &Path, name: &str, at: Option<i64>) -> Result<(), String> {
    update(state, name, |r| r.installed_at = at).map(|_| ())
}

/// Change schedule ownership and the log together under the member record lock.
pub fn set_schedule(state: &Path, name: &str, group: Option<&str>, installed: Option<(i64, &Path)>) -> Result<(), String> {
    update(state, name, |r| {
        r.installed_at = installed.map(|(at, _)| at);
        r.schedule_group = installed.and(group).map(str::to_owned);
        r.log = installed.map(|(_, log)| log.to_path_buf());
    })
    .map(|_| ())
}

pub fn group_lock(state: &Path, name: &str) -> Result<Option<crate::platform::Locked>, String> {
    if !name_ok(name) {
        return Err("invalid group name".into());
    }
    lock(state, &format!("_group-{name}"))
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
    Some(match l.stall(r, now)? {
        Stall::Failures => format!("failed {} times in a row (last: {})", r.failures, r.error.as_deref().unwrap_or("?")),
        Stall::NeverStarted(age) => {
            let state = std::env::var_os("CPT_STATE_DIR").map(PathBuf::from).unwrap_or_default();
            let hint = crate::platform::unstarted_hint(crate::platform::Os::host(), &[&state]).map(|h| format!("; {h}")).unwrap_or_default();
            let job = l.group.as_ref().map_or_else(|| format!("schedule {}", l.name), |(g, _)| format!("group {g} schedule"));
            format!("installed {} ago, never started by the OS: check its OS job (cpt loop {job} show){hint}", words(age))
        }
        Stall::Running(age) => format!("one run has gone on for {} (stall_after {}; timeout none: it is not stopped)", words(age), words(l.stall_after)),
        Stall::SinceSuccess(age) => format!("no successful run for {} (stall_after {})", words(age), words(l.stall_after)),
        Stall::SinceInstall(age) => format!("no successful run in {} since it was installed", words(age)),
    })
}

/// Which stall a loop is in, as a fixed word, and since when it has had no success: for
/// readers outside, who get no text of the loop's record.
pub fn stalled_word(state: &Path, l: &Loop, now: i64) -> Option<(&'static str, Option<i64>)> {
    match record_kept(state, &l.name) {
        Ok(r) => Some((l.stall(&r, now)?.word(), r.ok_at.or(r.installed_at))),
        Err(_) => Some(("record_unreadable", None)),
    }
}

/// One loop's standing, for `cpt loop status`.
pub fn status(state: &Path, l: &Loop, now: i64) -> Value {
    // A record that cannot be read is no healthy loop: whether it runs is not known.
    let (r, unread) = match record_kept(state, &l.name) {
        Ok(r) => (r, None),
        Err(e) => (Record::default(), Some(format!("its record cannot be read, so whether it runs is not known: {e}"))),
    };
    let stalled = unread.or_else(|| stalled(l, &r, now));
    json!({ "name": l.name, "compartment": l.compartment, "program": l.program, "every_seconds": l.every,
            "stall_after_seconds": l.stall_after, "record": r, "log": log_of(state, &l.name, &r), "stalled": stalled })
}

/// The run's lock: `None` when another run of the loop holds it.
fn lock(state: &Path, name: &str) -> Result<Option<crate::platform::Locked>, String> {
    let d = dir(state);
    crate::platform::create_private_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    crate::platform::try_lock_file(&d.join(format!("{name}.lock")))
}

/// Every loop's run lock but those named in `except`: while they are held no loop starts a
/// run. `None` when one of them is running now.
pub fn lock_all(state: &Path, loops: &[Loop], except: &[String]) -> Result<Option<Vec<crate::platform::Locked>>, String> {
    let mut held = Vec::new();
    for l in loops.iter().filter(|l| !except.contains(&l.name)) {
        match lock(state, &l.name)? {
            Some(g) => held.push(g),
            None => return Ok(None),
        }
    }
    Ok(Some(held))
}

/// One run of `l`, as the OS starts it: held → skipped; already running → skipped; else
/// the program runs (its output goes where cpt's does), stopped past its timeout.
///
/// Each run has an `id` of its own: it is in what is answered (so in the loop's log, one
/// line a run) and, for a run that started the program, in the audit log's line of the run
/// (`loop_run`), so the two can be put side by side.
pub fn run(root: &Path, state: &Path, l: &Loop, cpt: &Path) -> Result<Value, String> {
    let id = cpt_client::random_hex(8)?;
    let Some(_lock) = lock(state, &l.name)? else {
        update(state, &l.name, |r| r.skipped = Some("another run of it is still going".into()))?;
        return Ok(json!({ "name": l.name, "id": id, "skipped": "another run of it is still going" }));
    };
    // The hold is read under the run's lock: after a hold, only the run already past this
    // point starts (checked before the lock, two waiting runs could both start; model A6).
    if let Some(h) = crate::autonomy::held(state, &l.scopes())? {
        let why = format!("held: {} ({})", h.scope, h.reason);
        update(state, &l.name, |r| r.skipped = Some(why.clone()))?;
        return Ok(json!({ "name": l.name, "id": id, "skipped": why }));
    }
    let started = crate::clock::now_unix();
    update(state, &l.name, |r| r.start(started))?;
    let says = crate::diag::CPT.compartment(l.compartment.as_str());
    says.debug("loop.run", format!("loop {} run {id}: starting {}", l.name, l.program.display()));
    let outcome = launch(l, cpt, root);
    let finished = crate::clock::now_unix();
    says.debug(
        "loop.run",
        format!("loop {} run {id}: {} after {} s", l.name, outcome.as_ref().map_or_else(|e| e.clone(), |c| format!("exit {c}")), finished - started),
    );
    let r = update(state, &l.name, |r| r.finish(finished, outcome))?;
    crate::audit::append(
        root,
        &json!({ "tool": "cpt loop", "access": "loop", "event": "run", "name": l.name, "compartment": l.compartment, "loop_run": id,
        "exit": r.exit, "error": r.error, "seconds": finished - started }),
    )?;
    Ok(json!({ "name": l.name, "id": id, "exit": r.exit, "error": r.error, "seconds": finished - started, "failures": r.failures }))
}

fn launch(l: &Loop, cpt: &Path, root: &Path) -> Result<i32, String> {
    // A pinned loop runs the copy the pin was checked on: rewriting its program
    // afterwards — or between the check and this start — changes nothing.
    let (mut command, _pinned) = match &l.sha256 {
        Some(sha) => {
            let (c, g) = cpt_client::pinned::pinned_command(&l.program.to_string_lossy(), sha)?;
            (c, Some(g))
        }
        None => (std::process::Command::new(&l.program), None),
    };
    if l.group.is_some() {
        // One JSON response for the group. Child output may include private diagnostics.
        command.current_dir(root).env_clear().envs(cpt_client::kept_env()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        command.args(l.argv(cpt).iter().map(|a| a.replace("{root}", &root.to_string_lossy())));
    } else {
        command.args(l.argv(cpt));
    }
    command.stdin(std::process::Stdio::null());
    crate::platform::isolate(&mut command);
    let mut child = command.spawn().map_err(|e| format!("cannot start {}: {e}", l.program.display()))?;
    let deadline = (l.timeout > 0).then(|| std::time::Instant::now() + std::time::Duration::from_secs(l.timeout as u64));
    // One wait, a slice at a time: until the timeout when it has one.
    let status = loop {
        let slice = std::time::Instant::now() + std::time::Duration::from_secs(1);
        if let Some(s) = crate::platform::wait_until(&mut child, deadline.map_or(slice, |d| d.min(slice))) {
            break s;
        }
        // `cpt loop run` was interrupted: its program is ended as at its timeout.
        if crate::interrupt::by().is_some() {
            let _ = crate::platform::end(&mut child, std::time::Instant::now() + crate::runtime::STOP_GRACE);
            return Err(crate::runtime::INTERRUPTED.into());
        }
        if deadline.is_some_and(|d| std::time::Instant::now() >= d) {
            // Asked first: a cpt command it runs (`cpt ask`) ends its own agent then.
            let _ = crate::platform::end(&mut child, std::time::Instant::now() + crate::runtime::STOP_GRACE);
            return Err(format!("stopped after its timeout of {}", words(l.timeout)));
        }
        // A state that cannot be read is an error, as it was for a plain wait.
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
    };
    Ok(status.code().unwrap_or(-1))
}

/// Tell the person, once per stall, of each loop that stalled: an `inform` in its
/// compartment's queue. Returns the questions put.
pub fn inform_stalled(state: &Path, config: &Path, now: i64) -> Result<Vec<String>, String> {
    Ok(check_loops(state, &read(config)?, now)?.1)
}

/// Use the same observation for the watch response and the queue notice.
fn check_loops(state: &Path, loops: &[Loop], now: i64) -> Result<(Vec<String>, Vec<String>), String> {
    let (mut stalled, mut informed) = (Vec::new(), Vec::new());
    for l in loops {
        // One whose record cannot be read is said with the stalled ones (cpt loop status
        // says why); the others are still looked at.
        let Ok(r) = record_kept(state, &l.name) else {
            stalled.push(l.name.clone());
            continue;
        };
        if l.stall(&r, now).is_none() {
            continue;
        }
        stalled.push(l.name.clone());
        let (subject, title) = r.notice(&l.name, l.compartment.as_str(), crate::clock::rfc3339);
        if let Some(id) = crate::queue::inform_loop(state, &l.compartment, &subject, &title, now)? {
            informed.push(id);
        }
    }
    // What was told of a stall that is over no longer waits for the person. The records are
    // read again under the queue's lock: a stall another run told meanwhile is not ended.
    crate::queue::end_loop_informs(state, || stall_subjects(state, loops, now), now)?;
    Ok((stalled, informed))
}

/// The subjects of the loops' stalls at `now`.
fn stall_subjects(state: &Path, loops: &[Loop], now: i64) -> std::collections::HashSet<String> {
    loops
        .iter()
        .filter_map(|l| {
            let r = record(state, &l.name);
            l.stall(&r, now).map(|_| r.notice(&l.name, l.compartment.as_str(), crate::clock::rfc3339).0)
        })
        .collect()
}

fn watch_path(state: &Path) -> PathBuf {
    // Not a loop's name: a name starts with a letter or a digit (crate::name::ok).
    dir(state).join("_watch.json")
}

pub fn watch_record(state: &Path) -> Watch {
    watch_kept(state).unwrap_or_default()
}

/// The watch's record as it is kept (see [`record_kept`]).
fn watch_kept(state: &Path) -> Result<Watch, String> {
    crate::channel::read_json(&watch_path(state)).map_err(|e| format!("{e}; repair the file, or remove it and install the watch again"))
}

/// Change the watch's record under the records' lock.
fn update_watch(state: &Path, f: impl FnOnce(&mut Watch)) -> Result<Watch, String> {
    let d = dir(state);
    crate::platform::create_private_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let _lock = crate::platform::lock_file(&d.join(".records.lock"))?;
    let mut w = watch_kept(state)?;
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
    let (stalled, informed) = check_loops(state, &loops, now)?;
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
    let mut message = w.warning(now)?;
    if w.last_at.or(w.installed_at).is_some() {
        if let Some(hint) = crate::platform::unstarted_hint(crate::platform::Os::host(), &[state]) {
            message.push_str(&format!("; {hint}"));
        }
    }
    Some(message)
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

    /// A record that cannot be read is neither a healthy loop nor written over: the status
    /// says so (and is not `ok`), and what would change the record stops.
    #[test]
    fn a_record_that_cannot_be_read_is_said_and_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path();
        let l = &parse(&one()).unwrap()[0];
        mark_installed(state, &l.name, Some(1000)).unwrap();
        assert_eq!(status(state, l, 1001)["stalled"], Value::Null);

        let kept = "{ \"installed_at\": 1000, \"failures\": 7";
        fs::write(record_path(state, &l.name), kept).unwrap();
        let said = status(state, l, 1001)["stalled"].as_str().unwrap_or_default().to_owned();
        assert!(said.contains("its record cannot be read") && said.contains("desk-acme.json"), "{said}");
        let e = mark_installed(state, &l.name, None).unwrap_err();
        assert!(e.contains("repair the file"), "{e}");
        assert_eq!(fs::read_to_string(record_path(state, &l.name)).unwrap(), kept, "what was kept is not written over");
        assert_eq!(check_loops(state, std::slice::from_ref(l), 1001).unwrap().0, ["desk-acme"]);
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
