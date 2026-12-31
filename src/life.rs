//! Lifecycles: of a compartment, of the sessions that run in it, and of the results they
//! produce. Every step is a line in the audit log.
//!
//! **Compartment** (`status` in its label): `cpt new` makes it `active`; `cpt close` makes
//! it `closing`, removes its memory and credentials (and, if asked, its data), then makes
//! it `closed`. If closing stops halfway, running `cpt close` again resumes. Nothing runs
//! in, or reads from, a compartment that is not active.
//!
//! **Session**: `cpt run` records `start` (with the process id, which `exec` keeps for
//! Claude Code); Claude Code's `SessionEnd` hook records `end`. A start with neither, whose
//! process is gone, crashed or was killed: the next launch records it as `aborted`.
//! A talk peer whose starter's launch has ended is stopped then too (see [`sweep`]).
//!
//! **Results**: a compartment's folder has four fixed areas.
//! * `inbox/`: originals that came in. Sessions read them, never change them.
//! * `work/`: where sessions work.
//! * `out/`: accepted results. A person's accept copies each artifact here; a changed
//!   result becomes a new version (`name.v2.ext`), never an overwrite.
//! * `share/<compartment>/`: what is shown to another compartment (an agreement's `path`
//!   points here). `cpt share` places it, only from `out/`, and only when the result carries
//!   no third compartment's information.
//!
//! * `defs/`: the compartment's definitions (see [`crate::defs`]), placed by `cpt def`.
//!
//! Sessions write none of `inbox/`, `out/`, `share/`, `defs/`; people and cpt's own steps do.

use crate::audit;
use crate::label::{CompartmentId, Label, Status, LABEL_FILE};
use crate::locate::{locate, Location};
use crate::origin::{self, Origin};
use serde::Serialize;
use serde_json::{json, Value};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

pub const INBOX: &str = "inbox";
pub const WORK: &str = "work";
pub const OUT: &str = "out";
pub const SHARE: &str = "share";
/// The areas of a compartment that sessions do not write.
pub const FIXED: [&str; 4] = [INBOX, OUT, SHARE, crate::defs::DIR];

/// The fixed area of a compartment that `path` falls in and sessions do not write.
pub fn fixed_area(label_dir: &Path, path: &Path) -> Option<(&'static str, &'static str)> {
    let first = path.strip_prefix(label_dir).ok()?.components().next()?;
    match first {
        Component::Normal(n) if n == INBOX => Some((INBOX, "originals that came in")),
        Component::Normal(n) if n == OUT => Some((OUT, "accepted results")),
        Component::Normal(n) if n == SHARE => Some((SHARE, "what is shown to other compartments")),
        Component::Normal(n) if n == crate::defs::DIR => Some((crate::defs::DIR, "the compartment's definitions (cpt def)")),
        _ => None,
    }
}

fn event(root: &Path, mut v: Value) -> Result<(), String> {
    v["allowed"] = json!(true);
    audit::append(root, &v).map(|_| ()).map_err(String::from)
}

/// The folder of compartment `id` under the tree at `root`.
pub(crate) fn folder_of(root: &Path, id: &CompartmentId) -> Result<PathBuf, crate::CptError> {
    crate::run::compartments(root)?
        .into_iter()
        .find(|(c, _)| c == id)
        .map(|(_, d)| d)
        .ok_or_else(|| crate::CptError::not_found(format!("no compartment '{id}' under {}", root.display())))
}

/// The label in compartment folder `dir`.
pub(crate) fn read_label(dir: &Path) -> Result<Label, String> {
    crate::label::read(dir)
}

/// The plain files under `base` (relative, `/`-separated): no links, no dot files or
/// folders, at most `max_depth` folders down. A folder that cannot be read is passed over.
pub fn plain_files(base: &Path, max_depth: usize) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, depth: usize, max: usize, out: &mut Vec<String>) {
        if depth > max {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                walk(base, &e.path(), depth + 1, max, out);
            } else if t.is_file() {
                if let Ok(rel) = e.path().strip_prefix(base) {
                    out.push(rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"));
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(base, base, 0, max_depth, &mut out);
    out
}

// ---- compartment -----------------------------------------------------------------------

/// Make compartment `id` as `<parent>/<id>`: its label (nothing allowed yet) and its four
/// areas. `parent` must be inside a managed tree and outside every compartment. Running it
/// again for an existing, matching folder only fills in missing areas.
pub fn new_compartment(parent: &Path, id: &CompartmentId, by: &str) -> Result<PathBuf, String> {
    new_compartment_ending(parent, id, by, &Ends::default())
}

/// When a new compartment ends (see [`crate::expiry`]): written into its label.
#[derive(Debug, Clone, Default)]
pub struct Ends {
    pub until: Option<String>,
    pub grace: Option<String>,
    pub end: crate::expiry::End,
}

/// [`new_compartment`], with its until, grace and end written into its new label. A
/// compartment that exists already keeps its label: the ends apply only to a new one.
pub fn new_compartment_ending(parent: &Path, id: &CompartmentId, by: &str, ends: &Ends) -> Result<PathBuf, String> {
    create_compartment(parent, id, by, ends, None)
}

/// The caller checks both creation and explicit label widening. Existing
/// compartments never acquire personal status by retrying creation.
pub fn new_personal(parent: &Path, id: &CompartmentId, by: &str, ends: &Ends, authorized_by: &str) -> Result<PathBuf, String> {
    if id.is_common() {
        return Err("common cannot be personal".into());
    }
    create_compartment(parent, id, by, ends, Some(authorized_by))
}

fn create_compartment(parent: &Path, id: &CompartmentId, by: &str, ends: &Ends, personal_by: Option<&str>) -> Result<PathBuf, String> {
    let here = locate(parent, parent)?;
    let root = match here.location {
        Location::Unlabeled { root } => root,
        Location::Compartment { .. } => return Err("make compartments outside every other compartment".into()),
        Location::Unmanaged => {
            return Err(format!(
                "no {} at or above {}: make the managed tree first with `touch <folder>/{}`",
                crate::label::ROOT_FILE,
                parent.display(),
                crate::label::ROOT_FILE
            ))
        }
    };
    let dir = here.path.join(id.as_str());
    // Serialize the unique personal designation across names, including simultaneous retries.
    let _personal = personal_by.map(|_| crate::label::lock(&root, "self")).transpose()?;
    let labels = crate::run::discover_compartments(&root, |label| label.personal)?;
    if let Some((other, personal)) = labels.get(id) {
        if *other != dir {
            return Err(format!("compartment '{id}' already exists at {}", other.display()));
        }
        if personal_by.is_some() && !personal {
            return Err(format!("'{id}' already exists. Review its .label.toml before setting personal = true at the top level."));
        }
    }
    if personal_by.is_some() {
        if let Some((other, _)) = labels.iter().find(|(other, (_, personal))| **other != *id && *personal) {
            return Err(format!("'{other}' is already personal; run cpt device status"));
        }
        if !labels.contains_key(id) {
            fs::create_dir(&dir).map_err(|e| format!("personal setup needs a new folder: {e}"))?;
        }
    }
    for area in [INBOX, WORK, OUT, SHARE, crate::knowledge::DIR] {
        fs::create_dir_all(dir.join(area)).map_err(|e| format!("cannot create {}: {e}", dir.join(area).display()))?;
    }
    let label = dir.join(LABEL_FILE);
    if !label.exists() {
        let mut text = format!(
            "compartment = \"{id}\"\n\
             # Every place this compartment's data may go: its LLM (\"claude\" is its own Claude Code sign-in;\n\
             # see `cpt llms` for the others), connectors, \"web\", hosts. Nothing until you add it.\n\
             allow = []\n"
        );
        if personal_by.is_some() {
            text.push_str("personal = true\n");
        }
        if let Some(u) = &ends.until {
            text.push_str(&format!("# Its last day: then its sessions only read (grace), then nothing uses it.\nuntil = \"{u}\"\n"));
        }
        if let Some(g) = &ends.grace {
            text.push_str(&format!("grace = \"{g}\"\n"));
        }
        if ends.end != crate::expiry::End::Stop {
            text.push_str(&format!("end = {}\n", serde_json::to_string(&ends.end).map_err(|e| e.to_string())?));
        }
        Label::parse(&text)?;
        match cpt_client::files::create_new(&label, text.as_bytes()) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && personal_by.is_none() => return Ok(dir),
            Err(e) => return Err(format!("cannot write {}: {e}", label.display())),
        }
        event(
            &root,
            json!({ "tool": "cpt new", "access": "compartment", "event": "new", "compartment": id, "by": by,
                    "until": ends.until, "grace": ends.grace, "end": ends.end, "personal_by": personal_by }),
        )?;
    }
    if personal_by.is_some() && !crate::label::read(&dir)?.personal {
        return Err("personal designation changed during creation; inspect the label".into());
    }
    Ok(dir)
}

/// Rewrite the `status` line of a label, keeping the rest of the text.
pub(crate) fn set_status(dir: &Path, status: Status) -> Result<(), String> {
    let path = dir.join(LABEL_FILE);
    let text = crate::label::read_text(dir).map_err(|e| format!("cannot read {e}"))?;
    let line = format!("status = \"{status}\"");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    match lines.iter().position(|l| l.trim_start().starts_with("status")) {
        Some(i) => lines[i] = line,
        None => {
            let at = lines.iter().position(|l| l.trim_start().starts_with("compartment")).map_or(0, |i| i + 1);
            lines.insert(at, line);
        }
    }
    let new = lines.join("\n") + "\n";
    Label::parse(&new).map_err(|e| format!("cannot set the status of {}: {e}", path.display()))?;
    cpt_client::files::replace(&path, new.as_bytes()).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// What `cpt close` did.
#[derive(Debug, Clone, Serialize)]
pub struct Closed {
    pub compartment: CompartmentId,
    /// Memory, credentials, and data if asked.
    pub removed: Vec<PathBuf>,
    /// Its secrets removed from the OS's credential store (`cpt secret`): their names.
    pub secrets: Vec<String>,
    pub data_kept: bool,
    /// Files elsewhere that still carry this compartment's information.
    pub tagged_elsewhere: Vec<PathBuf>,
}

/// Close compartment `id`: mark it closing, refuse if a session runs, remove its memory
/// (`<agents>/<id>`), its credentials (`<config>/secrets/<id>`) and, with `delete_data`,
/// every file in its folder but the label, then mark it closed. Each step can be repeated,
/// so a close that stopped halfway resumes.
pub fn close(root: &Path, id: &CompartmentId, agents: &Path, config_dir: &Path, delete_data: bool, by: &str) -> Result<Closed, String> {
    close_with(root, id, agents, config_dir, delete_data, by, &|| {})
}

/// [`close`], with `meanwhile` run between the first look at the runs and the label's
/// change (for tests: a launch recording its start right then).
fn close_with(root: &Path, id: &CompartmentId, agents: &Path, config_dir: &Path, delete_data: bool, by: &str, meanwhile: &dyn Fn()) -> Result<Closed, String> {
    let dir = folder_of(root, id)?;
    let label = read_label(&dir)?;
    if label.status == Status::Closed {
        return Err(format!("compartment '{id}' is already closed"));
    }
    if id.is_common() {
        return Err("common is never closed".into());
    }
    sweep(root, id, agents.parent())?;
    if let Some(r) = runs(root)?.into_iter().find(|r| &r.compartment == id && r.status == RunStatus::Running) {
        return Err(format!("session {} is running in '{id}'; end it first", r.run));
    }
    meanwhile();
    if label.status == Status::Active {
        set_status(&dir, Status::Closing)?;
        event(root, json!({ "tool": "cpt close", "access": "compartment", "event": "closing", "compartment": id, "by": by }))?;
    }
    // A launch that saw the label active may have recorded its start since the look above:
    // looked at again now that the label says closing. A launch that records its start
    // after this look sees the label closing and does not start (see [`confirm_start`]).
    if let Some(r) = runs(root)?.into_iter().find(|r| &r.compartment == id && r.status == RunStatus::Running) {
        return Err(format!(
            "session {} started in '{id}' while it was being closed; '{id}' stays closing (no session uses it). \
             End that session, then run cpt close again",
            r.run
        ));
    }

    // The secrets first: their names are listed in the folder removed next.
    let store = crate::secrets::Store::host(config_dir).unwrap_or_else(|_| crate::secrets::Store::new(config_dir, crate::secrets::Backend::File));
    let secrets = store.remove_all(id)?;
    let mut removed = Vec::new();
    // Every agent's folder of the compartment: Claude Code's `<id>`, the others' `<id>.<agent>`
    // (Codex, Devin, Grok, agy, API: their sign-ins and transcripts). Ids have no dot.
    let mut folders = vec![agents.join(id.as_str())];
    if let Ok(rd) = fs::read_dir(agents) {
        let prefix = format!("{id}.");
        let mut more: Vec<PathBuf> = rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&prefix)).map(|e| e.path()).collect();
        more.sort();
        folders.extend(more);
    }
    // What intake remembers of its sources (seen items, opened works).
    if let Some(state) = agents.parent() {
        folders.push(state.join("intake").join(id.as_str()));
    }
    folders.push(crate::connect::secrets_dir(config_dir, id));
    for p in folders {
        if p.exists() {
            fs::remove_dir_all(&p).map_err(|e| format!("cannot remove {}: {e}", p.display()))?;
            removed.push(p);
        }
    }
    if delete_data {
        let nested: Vec<PathBuf> = crate::run::compartments(root)?.into_iter().filter(|(c, d)| c != id && d.starts_with(&dir)).map(|(_, d)| d).collect();
        for entry in fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten() {
            let p = entry.path();
            if p.file_name().is_some_and(|n| n == LABEL_FILE) || nested.iter().any(|n| n.starts_with(&p)) {
                continue;
            }
            let r = if p.is_dir() && !p.is_symlink() { fs::remove_dir_all(&p) } else { fs::remove_file(&p) };
            r.map_err(|e| format!("cannot remove {}: {e}", p.display()))?;
            removed.push(p);
        }
    }
    let tagged_elsewhere = tagged_with(root, id, &dir)?;
    set_status(&dir, Status::Closed)?;
    event(
        root,
        json!({ "tool": "cpt close", "access": "compartment", "event": "closed", "compartment": id, "by": by,
                "removed": removed, "data_kept": !delete_data, "tagged_elsewhere": tagged_elsewhere }),
    )?;
    Ok(Closed { compartment: id.clone(), removed, secrets, data_kept: !delete_data, tagged_elsewhere })
}

/// Files outside `own_dir` that still carry information from `id`.
fn tagged_with(root: &Path, id: &CompartmentId, own_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let index = crate::index::load(root)?;
    let mut out = Vec::new();
    for p in index.files()?.into_iter().map(|(p, ..)| PathBuf::from(p)).filter(|p| !p.starts_with(own_dir) && p.exists()) {
        if origin::of_path_in(&index, &p)?.iter().any(|s| &s.owner == id) {
            out.push(p);
        }
    }
    Ok(out)
}

// ---- sessions --------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    Running,
    Ended,
    /// Its process went away without an end: crashed, killed, or the machine stopped.
    Aborted,
}

#[derive(Debug, Clone, Serialize)]
pub struct Run {
    pub run: String,
    pub compartment: CompartmentId,
    pub llm: String,
    pub pid: u32,
    /// When that process started, as the system tells (a pid may be reused later).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid_started: Option<String>,
    pub started: String,
    pub status: RunStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Record that session `run` starts in compartment `id` with LLM `llm`, as process `pid`.
pub fn start(root: &Path, id: &CompartmentId, run: &str, llm: &str, pid: u32) -> Result<(), String> {
    start_with(root, id, run, llm, pid, serde_json::Map::new())
}

const ACTIVE_LAUNCHES_DIR: &str = "active-launches";
const MAX_LAUNCH_RECORD: u64 = 65_536;

#[derive(serde::Deserialize)]
struct ActiveLaunch {
    run: String,
    pid: u32,
    pid_started: Option<String>,
}

fn validate_launch_process(pid: u32, started: Option<&str>) -> Result<(), String> {
    if !crate::platform::valid_record_pid(pid) || started.is_some_and(|s| s.trim().is_empty()) {
        return Err("invalid active launch process".into());
    }
    Ok(())
}

fn active_launch_file(state: &Path, run: &str) -> Option<PathBuf> {
    if !cpt_client::name::id_ok(run) {
        return None;
    }
    let name = if run.bytes().all(|b| !b.is_ascii_uppercase()) {
        format!("{run}.json")
    } else {
        format!("{}-{}.json", run.to_ascii_lowercase(), &crate::audit::sha256_hex(run.as_bytes())[..8])
    };
    Some(state.join(ACTIVE_LAUNCHES_DIR).join(name))
}

pub fn record_active_launch(state: &Path, root: &Path, run: &str, pid: u32, pid_started: Option<&str>) -> Result<(), String> {
    let file = active_launch_file(state, run).ok_or("invalid active launch id")?;
    validate_launch_process(pid, pid_started)?;
    let dir = state.join(ACTIVE_LAUNCHES_DIR);
    crate::platform::create_private_dir(&dir).and_then(|()| crate::platform::check_record_dir(&dir)).map_err(|e| format!("{}: {e}", dir.display()))?;
    let body = json!({ "run": run, "pid": pid, "pid_started": pid_started, "root": root }).to_string();
    if body.len() as u64 > MAX_LAUNCH_RECORD {
        return Err("active launch record exceeds 64 KiB".into());
    }
    cpt_client::files::replace_private(&file, body.as_bytes()).map_err(|e| format!("{}: {e}", file.display()))
}

pub fn clear_active_launch(state: &Path, run: &str) {
    if let Some(file) = active_launch_file(state, run) {
        if crate::platform::check_record_dir(&state.join(ACTIVE_LAUNCHES_DIR)).is_ok() {
            let _ = fs::remove_file(file);
        }
    }
}

/// PIDs of live launches recorded under `state/active-launches/` (across all managed trees),
/// failing closed on unreadable or malformed marker files.
pub fn active_launch_pids(state: &Path) -> Result<Vec<u32>, String> {
    let dir = state.join(ACTIVE_LAUNCHES_DIR);
    let rd = match crate::platform::check_record_dir(&dir) {
        Ok(()) => fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let canonical = state.canonicalize().map_err(|e| format!("{}: {e}", state.display()))?.join(ACTIVE_LAUNCHES_DIR);
    let mut pids = Vec::new();
    for entry in rd {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.ends_with(".json") {
            continue;
        }
        let path = canonical.join(entry.file_name());
        if !entry.file_type().map_err(|e| format!("{}: {e}", path.display()))?.is_file() {
            return Err(format!("{}: expected an ordinary launch record", path.display()));
        }
        let bytes = crate::access::read_judged(&path, MAX_LAUNCH_RECORD).map_err(|e| format!("cannot read active launch record: {e}"))?;
        let marker: ActiveLaunch = serde_json::from_slice(&bytes).map_err(|_| format!("{}: invalid launch record", path.display()))?;
        if active_launch_file(state, &marker.run).as_deref() != Some(entry.path().as_path()) {
            return Err(format!("{}: launch id does not match filename", path.display()));
        }
        let pid = marker.pid;
        validate_launch_process(pid, marker.pid_started.as_deref()).map_err(|e| format!("{}: {e}", path.display()))?;
        if crate::platform::pid_definitely_gone(pid) || !same_process(marker.pid_started.as_deref(), || process_started(pid)) {
            let _ = fs::remove_file(&path);
            continue;
        }
        pids.push(pid);
    }
    Ok(pids)
}

/// Serialize session admission with the last running-session check and
/// deletion of memory. The lock is per tree and compartment.
pub(crate) fn admission_lock(root: &Path, id: &CompartmentId) -> Result<crate::platform::Locked, String> {
    let dir = root.join(audit::AUDIT_DIR);
    fs::create_dir_all(&dir).map_err(cpt_client::files::failed("create", &dir))?;
    crate::platform::queued_lock_file(&dir.join(format!("admit-{}.lock", audit::sha256_hex(id.as_str().as_bytes()))))
}

/// [`start`], with more about the launch (its agent, the agent's folder, model and effort:
/// what [`crate::usage`] reads later).
pub fn start_with(root: &Path, id: &CompartmentId, run: &str, llm: &str, pid: u32, more: serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    let _admission = admission_lock(root, id)?;
    let mut e = json!({ "tool": "cpt run", "access": "session", "event": "start", "compartment": id, "run": run, "llm": llm, "pid": pid,
                        "pid_started": process_started(pid) });
    if let serde_json::Value::Object(m) = &mut e {
        for (k, v) in more {
            m.entry(k).or_insert(v);
        }
    }
    event(root, e)
}

/// After [`start`]: whether compartment `id` is still active. A `cpt close` may have begun
/// since the launch read the label; then the launch is recorded as ended and does not start.
/// (Close marks the label closing before its last look at the runs, so either it sees this
/// start or this sees its mark.)
pub fn confirm_start(root: &Path, id: &CompartmentId, run: &str) -> Result<(), String> {
    let status = folder_of(root, id).and_then(|d| Ok(read_label(&d)?)).map(|l| l.status);
    if let Ok(Status::Active) = status {
        return Ok(());
    }
    end(root, run, "the compartment was being closed")?;
    Err(match status {
        Ok(s) => format!("compartment '{id}' is {s}: a cpt close or restore began while this session started, so it does not start"),
        Err(e) => format!("the label of '{id}' cannot be read again, so the session does not start: {e}"),
    })
}

/// Record that session `run` ended (Claude Code's `SessionEnd`), once.
pub fn end(root: &Path, run: &str, reason: &str) -> Result<(), String> {
    let Some(r) = run_info(root, run)? else { return Ok(()) };
    let _capture = origin::disclosure_lock(root, &r.compartment)?;
    // Looked at under the lock: two that end the same launch at once (a sweep and the
    // starter's close, both stopping a talk peer) record its end once.
    if run_info(root, run)?.is_some_and(|r| r.status != RunStatus::Running) {
        return Ok(());
    }
    event(root, json!({ "tool": "cpt run", "access": "session", "event": "end", "compartment": r.compartment, "run": run, "reason": reason }))
}

/// What the log says of one launch: its start event, and whether someone outside it
/// stopped it (`cpt stop`) or it ended.
#[derive(Debug, Clone)]
pub struct Launch {
    pub start: serde_json::Value,
    pub stopped: Option<String>,
    pub ended: bool,
}

/// The variable that holds a launch's key: what a process shows to be taken for the launch
/// `CPT_RUN` names. cpt gives it to the agent it starts and to what that agent starts.
pub const KEY_ENV: &str = "CPT_RUN_KEY";

/// A new launch key: 32 random bytes, in hex. The launch's record keeps only its SHA-256
/// (`key_sha256`), so the log does not let its reader be the launch.
pub fn new_key() -> Result<String, String> {
    cpt_client::random_hex(32)
}

/// What a launch's record keeps of its key.
pub fn key_sha256(key: &str) -> String {
    crate::audit::sha256_hex(key.as_bytes())
}

impl Launch {
    /// Whether `key` is this launch's: a launch's name (`run-<time>-<pid>`) is no secret,
    /// its key is. A launch recorded without a key (before cpt gave one) has none to show.
    pub fn holds_key(&self, key: Option<&str>) -> Result<(), String> {
        let Some(want) = self.start["key_sha256"].as_str() else { return Ok(()) };
        let run = self.start["run"].as_str().unwrap_or_default();
        match key.filter(|k| !k.is_empty()) {
            None => Err(format!("this says it is the launch {run} but does not show its key ({KEY_ENV}); refused")),
            Some(k) if key_sha256(k) != want => Err(format!("this says it is the launch {run} but its key is another's; refused")),
            Some(_) => Ok(()),
        }
    }

    /// Whether what says it is this launch may act as it: it holds the launch's key, the
    /// launch has not ended, and the compartment and role it names are the recorded ones.
    pub fn claimed(&self, key: Option<&str>, compartment: Option<&str>, role: Option<&str>) -> Result<(), String> {
        self.holds_key(key)?;
        let run = self.start["run"].as_str().unwrap_or_default();
        if self.ended {
            return Err(format!("the launch {run} has ended: nothing acts as it any more; refused"));
        }
        if let (Some(said), Some(was)) = (compartment.filter(|s| !s.is_empty()), self.start["compartment"].as_str()) {
            if said != was {
                return Err(format!("this says it acts for '{said}' but the launch {run} was started for '{was}'; refused"));
            }
        }
        if let Some(said) = role.filter(|r| !r.is_empty()) {
            let was = self.start["role"].as_str();
            if was != Some(said) {
                return Err(format!(
                    "this says it is the role '{said}' but the launch {run} was started {}; refused",
                    was.map_or("without a role".to_owned(), |w| format!("as '{w}'"))
                ));
            }
        }
        Ok(())
    }
}

impl Launch {
    /// Whether what shows `key` may have what cpt gives only to a launch it started for
    /// `compartment` (the compartment's secrets, through `cpt __mcp-bridge` and
    /// `cpt __with-secrets`): as [`Launch::claimed`], and stricter in two ways. The record
    /// must hold a key (a launch recorded without one proves nothing here), and its
    /// compartment must be `compartment` itself.
    pub fn shown_for(&self, key: Option<&str>, compartment: &str) -> Result<(), String> {
        let run = self.start["run"].as_str().unwrap_or_default();
        if self.start["key_sha256"].as_str().is_none() {
            return Err(format!(
                "the launch {run} was recorded without a key, so nothing can show it is that launch: start a new session with cpt run; refused"
            ));
        }
        self.claimed(key, Some(compartment), None)?;
        match self.start["compartment"].as_str() {
            Some(was) if was == compartment => Ok(()),
            _ => Err(format!("the launch {run} was not started for '{compartment}'; refused")),
        }
    }

    /// Whether the bridge of `connection` told to run what hashes to `bridged`
    /// ([`crate::connect::bridged_sha256`]) is one this launch was started with: the
    /// record names the connector with that hash. A launch holds its own key, so the key
    /// alone would let its agent start a bridge around any program and read the secrets
    /// filled into it. A launch recorded before cpt kept the hashes has none to compare.
    pub fn runs_connector(&self, connection: &str, bridged: &str) -> Result<(), String> {
        let run = self.start["run"].as_str().unwrap_or_default();
        match self.start.get("connectors_sha256").and_then(Value::as_object) {
            None => Ok(()),
            Some(known) if known.get(connection).and_then(Value::as_str) == Some(bridged) => Ok(()),
            Some(known) if known.contains_key(connection) => Err(format!(
                "the connector '{connection}' is not as the launch {run} was started with it (its program, arguments, environment or URL differ); refused"
            )),
            Some(_) => Err(format!("the launch {run} was not started with a connector '{connection}'; refused")),
        }
    }
}

/// The variable that names cpt's own call to the bridge it starts ([`own_call`]): where in
/// the log its record is looked for from.
pub const OWN_CALL_ENV: &str = "CPT_OWN_CALL";

/// How long after cpt recorded its own call the bridge it started may still show it
/// (seconds): the bridge is started at once, so a record older than this is not its own.
const OWN_CALL_SECS: i64 = 120;

const OWN_CALL_ACCESS: &str = "own-call";

/// Record that cpt itself is about to start the bridge of `connection` for `compartment`,
/// outside any launch (a write a person or a rule decided, `cpt act read`). The bridge
/// carries without a launch's gate only for what holds the key of such a record
/// ([`own_call_shown`]): the log keeps the key's SHA-256, as a launch's does. What is
/// returned goes to the bridge alone: where to look ([`OWN_CALL_ENV`]) and the key
/// ([`KEY_ENV`]).
pub fn own_call(root: &Path, compartment: &CompartmentId, connection: &str) -> Result<(String, String), String> {
    let key = new_key()?;
    // The record is the next line or a later one: the log only grows.
    let from = crate::index::load(root)?.lines();
    event(
        root,
        json!({ "tool": "cpt act", "access": OWN_CALL_ACCESS, "event": "bridge", "compartment": compartment, "connection": connection, "key_sha256": key_sha256(&key) }),
    )?;
    Ok((from.to_string(), key))
}

/// Whether what shows `key` is the bridge cpt just started for its own call of
/// `connection` for `compartment`: the log of `root` holds that call's record at or after
/// `from` (what [`own_call`] returned), with this key's SHA-256, made within
/// [`OWN_CALL_SECS`].
pub fn own_call_shown(root: &Path, from: &str, key: Option<&str>, compartment: &str, connection: &str) -> Result<(), String> {
    let no = |why: &str| format!("this says it is cpt's own connector call but {why}; refused");
    let from: u64 = from.parse().map_err(|_| no("does not say where its record is"))?;
    let want = key.filter(|k| !k.is_empty()).map(key_sha256).ok_or_else(|| no(&format!("does not show its key ({KEY_ENV})")))?;
    let mut found = None;
    audit::scan_events(root, from, &mut |_, v| {
        if v["access"] == OWN_CALL_ACCESS && v["key_sha256"].as_str() == Some(want.as_str()) {
            found = Some(v);
        }
        Ok(found.is_none())
    })?;
    let v = found.ok_or_else(|| no("the audit log has no record of it"))?;
    if v["compartment"].as_str() != Some(compartment) || v["connection"].as_str() != Some(connection) {
        return Err(no("its record is of another compartment or connector"));
    }
    let made = v["time"].as_str().and_then(crate::clock::parse);
    if !made.is_some_and(|t| (0..=OWN_CALL_SECS).contains(&(crate::clock::now_unix() - t))) {
        return Err(no("its record is not of now"));
    }
    Ok(())
}

/// The launch `run`, if the log has its start.
pub fn launch(root: &Path, run: &str) -> Result<Option<Launch>, String> {
    let index = crate::index::load(root)?;
    Ok(index.launch(run)?.map(|e| Launch { start: e.start, stopped: e.stopped, ended: e.finished.is_some() }))
}

/// Stop the running launch `run` from outside it: recorded first (from then on the hook
/// refuses every call of the launch), then its agent is told to end (SIGTERM).
pub fn stop(root: &Path, run: &str, reason: &str, by: &str) -> Result<bool, crate::CptError> {
    let r = run_info(root, run)?.ok_or_else(|| crate::CptError::not_found(format!("no run '{run}' under {}; cpt sessions lists them", root.display())))?;
    if r.status != RunStatus::Running {
        return Err(format!(
            "the run '{run}' is not running (it is {})",
            serde_json::to_value(r.status).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
        )
        .into());
    }
    if reason.trim().is_empty() {
        return Err("give a reason".into());
    }
    event(root, json!({ "tool": "cpt stop", "access": "session", "event": "stop", "compartment": r.compartment, "run": run, "reason": reason, "by": by }))?;
    let signalled = running(&r) && crate::platform::stop(r.pid, crate::platform::Stop::Ask);
    Ok(signalled)
}

fn run_from_entry(run: String, e: crate::index::LaunchEntry) -> Result<Run, String> {
    let l = &e.start;
    let (status, reason) = match e.finished {
        Some((ev, reason)) => (if ev == "end" { RunStatus::Ended } else { RunStatus::Aborted }, reason),
        None => (RunStatus::Running, None),
    };
    Ok(Run {
        run,
        pid_started: l["pid_started"].as_str().map(str::to_owned),
        compartment: serde_json::from_value(l["compartment"].clone()).map_err(|e| e.to_string())?,
        llm: l["llm"].as_str().unwrap_or_default().to_owned(),
        pid: l["pid"].as_u64().unwrap_or(0) as u32,
        started: l["time"].as_str().unwrap_or_default().to_owned(),
        status,
        reason,
    })
}

/// One session's recorded lifecycle.
pub fn run_info(root: &Path, run: &str) -> Result<Option<Run>, String> {
    crate::index::load(root)?.launch(run)?.map(|entry| run_from_entry(run.into(), entry)).transpose()
}

/// The launch of the process `pid` that started at `started`: the latest run with both
/// (among the runs not ended only, with `running`). A run with the pid but another (or no)
/// start time is an older process's that had the same pid; with no start time to compare,
/// none is taken.
pub fn run_of_process(root: &Path, pid: u32, started: Option<&str>, running: bool) -> Result<Option<Run>, String> {
    let Some(started) = started else { return Ok(None) };
    crate::index::load(root)?.launch_of_process(pid, started, running)?.map(|(run, entry)| run_from_entry(run, entry)).transpose()
}

/// Every session recorded under `root`, oldest first.
pub fn runs(root: &Path) -> Result<Vec<Run>, String> {
    crate::index::load(root)?.launches()?.into_iter().map(|(run, entry)| run_from_entry(run, entry)).collect()
}

/// Recorded unfinished sessions; callers may check whether each OS process is alive.
pub fn unfinished_runs(root: &Path) -> Result<Vec<Run>, String> {
    crate::index::load(root)?.running()?.into_iter().map(|(run, entry)| run_from_entry(run, entry)).collect()
}

/// When process `pid` started, if it runs (see [`crate::platform::started`]).
pub fn process_started(pid: u32) -> Option<String> {
    crate::platform::started(pid)
}

/// Whether the launch's process still runs: its pid is alive and, when its start time was
/// recorded, started then (not a later process given the same pid). A live pid whose start
/// time cannot be read now (the program that tells failed) counts as running: a live
/// session never looks finished, which would let `cpt close` remove what it uses.
pub fn running(r: &Run) -> bool {
    alive(r.pid) && matches_launch_pid(r)
}

/// Exclude only proven PID reuse. An unreadable start time does not rule
/// out a launch when the caller is checking its own parent chain.
pub fn matches_launch_pid(r: &Run) -> bool {
    same_process(r.pid_started.as_deref(), || process_started(r.pid))
}

/// Whether a live pid is still the launch's process: its start time now is the one recorded.
/// Either one unknown: it may be, so it is.
fn same_process(recorded: Option<&str>, now: impl FnOnce() -> Option<String>) -> bool {
    let Some(then) = recorded else { return true };
    now().is_none_or(|now| now == then)
}

pub fn alive(pid: u32) -> bool {
    crate::platform::alive(pid)
}

/// A hook can precede both the agent's exit and its last background write.
/// Leave the launch unfinished until a sweep or the waiting client can close it.
pub(crate) fn defer_end(root: &Path, r: &Run, reason: &str) -> Result<bool, String> {
    if origin::foreign(root, &r.compartment, &r.run)? && (running(r) || crate::platform::launch_group_alive(r.pid)) {
        event(
            root,
            json!({ "tool": "cpt run", "access": "session", "event": "ending",
            "compartment": r.compartment, "run": r.run, "reason": reason }),
        )?;
        return Ok(true);
    }
    Ok(false)
}

/// Record that launch `l` ended for `reason`, if it still runs by the log: after the last look
/// at what shell commands wrote (with `state`), or left to the sweep while something of it
/// may still write under another compartment's information ([`defer_end`]).
pub(crate) fn record_end(root: &Path, state: Option<&Path>, l: &Run, reason: &str) -> Result<(), String> {
    if l.status != RunStatus::Running || defer_end(root, l, reason)? {
        return Ok(());
    }
    if let Some(state) = state {
        crate::diff::settle_run(root, state, &l.run, &l.compartment, "Bash", true)?;
    } else if origin::foreign(root, &l.compartment, &l.run)? {
        return Err(format!("cannot settle session {} without its state directory", l.run));
    }
    end(root, &l.run, reason)?;
    if let Some(state) = state {
        clear_active_launch(state, &l.run);
    }
    Ok(())
}

/// Stop the groups of `peers` (each heads its own, by the pid its launch recorded): asked
/// first (SIGTERM) and given until `until`, then killed; at once when `until` has passed, as
/// [`crate::stdio_rpc::Lines::stop`] does. The process itself is signalled with its group:
/// a peer caught between its record and its move into a group of its own
/// (`become_group_leader`) heads no group by its pid yet, and the group signal alone would
/// pass it by. A peer is signalled only while its group is still its own ([`group_left`]):
/// a pid given to another process since is left alone. The pids of the groups signalled.
pub(crate) fn stop_peers<'a>(peers: impl Iterator<Item = &'a Run>, until: Instant) -> Vec<u32> {
    let live: Vec<&Run> = peers.filter(|r| group_left(r)).collect();
    let pids: Vec<u32> = live.iter().map(|r| r.pid).collect();
    // Windows has no polite order for a group (see `platform::end`).
    if cfg!(unix) && Instant::now() < until {
        for pid in &pids {
            crate::platform::stop(*pid, crate::platform::Stop::AskTree);
            crate::platform::stop(*pid, crate::platform::Stop::Ask);
        }
        wait_gone(&pids, until);
    }
    for r in live {
        // Seen running just above, so its id names its group while any of the group is left;
        // a peer whose group is gone is not signalled by its id again.
        if crate::platform::launch_group_alive(r.pid) || running(r) {
            crate::platform::stop(r.pid, crate::platform::Stop::Tree);
            crate::platform::stop(r.pid, crate::platform::Stop::Force);
        }
    }
    pids
}

/// Whether the group launch `r` headed is still there and still its own: its process runs
/// ([`running`]), or no process has its pid any more but something of its group is left (a
/// peer that ended by itself, say when its input closed with its `cpt mcp`, leaves what it
/// started running in its group). A pid is not given to a new process while a group has it
/// as its id, so such a group is the launch's (unless its group had already ended and a later
/// process given the pid ended in turn leaving one, as [`sweep`]'s look at a group allows).
fn group_left(r: &Run) -> bool {
    running(r) || (!alive(r.pid) && crate::platform::launch_group_alive(r.pid))
}

/// Wait until `until` at most for the groups the processes `pids` headed to be gone.
pub(crate) fn wait_gone(pids: &[u32], until: Instant) {
    while crate::platform::launch_groups_alive(pids).iter().any(|alive| *alive) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Record as aborted every running session of `id` whose process is gone (but a talk peer
/// whose group is left, see [`group_left`]; an account command is recorded as ended), after tagging
/// what it wrote since its last snapshot (with `state_dir`, see [`crate::diff`]). Returns
/// their ids. Then stop the talk peers of `id` whose starter's launch has ended by the log
/// (see [`stop_orphaned_peers`]).
pub fn sweep(root: &Path, id: &CompartmentId, state_dir: Option<&Path>) -> Result<Vec<String>, String> {
    let mut gone = Vec::new();
    for r in unfinished_runs(root)?.into_iter().filter(|r| &r.compartment == id) {
        if !running(&r) {
            let _capture = origin::disclosure_lock(root, id)?;
            let Some(entry) = crate::index::load(root)?.launch(&r.run)? else { continue };
            if entry.finished.is_some() {
                continue;
            }
            // A talk peer that ended and left what it started in its group is not over: its
            // group is stopped and its end recorded with its starter's (below, or cpt ask's
            // close). Recorded as aborted here, it would no longer be found to stop.
            if entry.start["peer_of"].is_string() && group_left(&r) {
                continue;
            }
            if origin::foreign(root, id, &r.run)? && (state_dir.is_none() || crate::platform::launch_group_alive(r.pid)) {
                continue;
            }
            if let Some(s) = state_dir {
                crate::diff::settle_run(root, s, &r.run, id, "aborted session", true)?;
            }
            // An account command (`cpt run -- auth login`) starts no session: that its process
            // is gone is its end. Known from its arguments, never from hooks that did not
            // run: a session that died before its first hook is aborted.
            let account = entry.start["account_command"].is_string().then(|| ACCOUNT_COMMAND_ENDED.to_owned());
            if let Some(reason) = entry.pending_end.or(account) {
                event(root, json!({ "tool": "cpt run", "access": "session", "event": "end", "compartment": id, "run": r.run, "reason": reason }))?;
                if let Some(state) = state_dir {
                    clear_active_launch(state, &r.run);
                }
                continue;
            }
            event(
                root,
                json!({ "tool": "cpt run", "access": "session", "event": "aborted", "compartment": id, "run": r.run,
                        "reason": "the process ended without a SessionEnd" }),
            )?;
            if let Some(state) = state_dir {
                clear_active_launch(state, &r.run);
            }
            gone.push(r.run);
        }
    }
    stop_orphaned_peers(root, id, state_dir)?;
    Ok(gone)
}

/// Why the sweep ended a launch that ran an account command of its agent.
const ACCOUNT_COMMAND_ENDED: &str = "an account command, not a session";

/// Why the sweep ended a talk peer.
const ORPHANED_PEER: &str = "the session that started it to talk had ended; stopped by the sweep";

/// Stop the talk peers of `id` (launches recorded with `peer_of`) whose starter's launch has
/// ended by the log, and record their ends ([`ORPHANED_PEER`]). `cpt ask` stops its own
/// peers when it closes; a starter that ended outside `cpt ask` (its `cpt mcp` killed before
/// it could end its peers, then its agent gone) leaves them running, each in a group of its
/// own, with nobody to drive them. They are stopped as `cpt ask` stops its peers
/// ([`stop_peers`]): asked first (SIGTERM) and given [`crate::interrupt::INTERRUPT_GRACE`], as
/// under an interrupted `cpt ask`, then killed; only while the recorded pid is still the
/// peer's (pid and start time). A starter still running keeps its peers, though its `cpt mcp`
/// is gone: its agent may start another.
fn stop_orphaned_peers(root: &Path, id: &CompartmentId, state_dir: Option<&Path>) -> Result<(), String> {
    let peers = orphaned_peers(root, id)?;
    if peers.is_empty() {
        return Ok(());
    }
    let grace = crate::interrupt::INTERRUPT_GRACE;
    let stopped = stop_peers(peers.iter(), Instant::now() + grace);
    wait_gone(&stopped, Instant::now() + grace);
    for p in &peers {
        // Without the state folder a peer that read another compartment's information
        // cannot be settled: its end is left to a sweep that has it (recorded as aborted).
        if state_dir.is_some() || !origin::foreign(root, id, &p.run)? {
            record_end(root, state_dir, p, ORPHANED_PEER)?;
        }
    }
    Ok(())
}

/// The running launches of `id` started to talk by a launch that has ended by the log.
fn orphaned_peers(root: &Path, id: &CompartmentId) -> Result<Vec<Run>, String> {
    let index = crate::index::load(root)?;
    let mut peers = Vec::new();
    for (run, e) in index.running()? {
        let Some(starter) = e.start["peer_of"].as_str() else { continue };
        if index.launch(starter)?.is_some_and(|s| s.finished.is_some()) {
            peers.extend(Some(run_from_entry(run, e)?).filter(|r| &r.compartment == id));
        }
    }
    Ok(peers)
}

/// Remove what ended launches leave behind once `days` have passed since they ended: the
/// mark of a stopped launch, its snapshot and lock, its mailbox (the log keeps what was
/// sent and taken in). Copies a crash left half-written go after a day, and so do the
/// downloads of managed tools that a stopped install left. Returns the launches tidied.
pub fn tidy(root: &Path, state_dir: &Path, days: i64) -> Result<usize, String> {
    let now = crate::clock::now_unix();
    let old = |t: Option<&str>| t.and_then(cpt_adapter::unix_of_rfc3339).is_some_and(|t| now - t >= days * 86_400);
    let mut n = 0;
    for (run, e) in crate::index::load(root)?.launches()? {
        if e.finished.is_none() || !old(e.ended_at.as_deref()) {
            continue;
        }
        let safe = crate::name::id_ok(&run);
        if !safe {
            continue;
        }
        let mut any = false;
        for f in [
            state_dir.join("broken").join(&run),
            state_dir.join("snapshots").join(format!("{run}.json")),
            state_dir.join("snapshots").join(format!("{run}.lock")),
        ] {
            any |= fs::remove_file(f).is_ok();
        }
        any |= fs::remove_dir_all(root.join(audit::AUDIT_DIR).join("mail").join(&run)).is_ok();
        n += usize::from(any);
    }
    let stale = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() > 86_400);
    for dir in [
        state_dir.to_path_buf(),
        state_dir.join("snapshots"),
        state_dir.join("autonomy"),
        state_dir.join("intake"),
        state_dir.join("helpers"),
        state_dir.join("console"),
        state_dir.join(ACTIVE_LAUNCHES_DIR),
        root.join(audit::AUDIT_DIR),
    ] {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if ((name.starts_with(".cpt-") && name.ends_with(".tmp")) || name.ends_with(".tmp") || name.starts_with("index.build.")) && stale(&e.path()) {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    // Downloads of managed tools that a stopped install left.
    crate::runtime::tidy_downloads(state_dir);
    let _ = active_launch_pids(state_dir);
    Ok(n)
}

// ---- results ---------------------------------------------------------------------------

/// Where the reviewed content goes: the latest of `dest`, `name.v2.ext`, `name.v3.ext`... when it holds
/// the same content (nothing to write), otherwise the next free version.
pub(crate) fn version_for(dest: &Path, hash: &str, planned: &std::collections::BTreeMap<PathBuf, String>) -> Result<(PathBuf, bool), String> {
    let stem = dest.file_stem().and_then(|s| s.to_str()).unwrap_or("result").to_owned();
    let ext = dest.extension().and_then(|s| s.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    let nth = |n: u32| if n == 1 { dest.to_path_buf() } else { dest.with_file_name(format!("{stem}.v{n}{ext}")) };
    let mut n = 1;
    let exists = |p: &Path| -> Result<bool, String> { Ok(planned.contains_key(p) || p.try_exists().map_err(cpt_client::files::failed("inspect", p))?) };
    while exists(&nth(n + 1))? {
        n += 1;
    }
    let latest = nth(n);
    if !exists(&latest)? {
        return Ok((latest, true));
    }
    let same = match planned.get(&latest) {
        Some(h) => h == hash,
        None => crate::work::fingerprint_artifact(&latest)?.0 == hash,
    };
    Ok(if same { (latest, false) } else { (nth(n + 1), true) })
}

/// Copy `src` to `dest` (or its next version) and record the write with `tags`. `expect`:
/// the sha256 of the content that was decided on; other bytes are not copied.
#[allow(clippy::too_many_arguments)]
fn place(
    root: &Path,
    compartment: &CompartmentId,
    src: &Path,
    dest: &Path,
    tags: &Origin,
    tool: &str,
    by: &str,
    expect: Option<&str>,
) -> Result<PathBuf, String> {
    let bytes = crate::work::read_artifact(src).map_err(|e| format!("cannot read {}: {e}", src.display()))?;
    if expect.is_some_and(|h| h != audit::sha256_hex(&bytes)) {
        return Err(format!("{} changed since its evidence was recorded: nothing is copied; record its evidence again", src.display()));
    }
    let (dest, new) = version_for(dest, &audit::sha256_hex(&bytes), &Default::default())?;
    if new {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
    }
    reserve_origin(root, compartment, &dest, tags, by)?;
    if !new {
        return Ok(dest);
    }
    cpt_client::files::create_new(&dest, &bytes).map_err(cpt_client::files::failed("write", &dest))?;
    event(
        root,
        json!({ "tool": tool, "access": "write", "path": dest, "compartment": compartment, "from": src,
                "content_sha256": audit::sha256_hex(&bytes), "derived_from": tags, "by": by }),
    )?;
    Ok(dest)
}

// As in restore, persist provenance before exposing the copy. A failed write
// may leave a conservative tag. Equal bytes can have acquired new origins.
fn reserve_origin(root: &Path, compartment: &CompartmentId, dest: &Path, tags: &Origin, by: &str) -> Result<(), String> {
    if tags.is_empty() || tags.is_subset(&origin::of_path(root, dest)?) {
        return Ok(());
    }
    event(
        root,
        json!({"tool":"cpt origin","access":"write","event":"origin-reserved",
        "compartment":compartment,"files":[dest],"derived_from":tags,"by":by}),
    )
}

/// Move a file within a compartment, keeping its tags (they follow the path in the log).
pub fn move_tagged(root: &Path, compartment: &CompartmentId, src: &Path, dest: &Path, tool: &str, by: &str) -> Result<PathBuf, String> {
    let tags = origin::of_path(root, src)?;
    let to = place(root, compartment, src, dest, &tags, tool, by, None)?;
    fs::remove_file(src).map_err(|e| format!("cannot remove {}: {e}", src.display()))?;
    event(root, json!({ "tool": tool, "access": "delete", "path": src, "compartment": compartment, "moved_to": to, "by": by }))?;
    Ok(to)
}

pub(crate) fn output_path(dir: &Path, src: &Path) -> Result<Option<PathBuf>, String> {
    if fixed_area(dir, src).is_some_and(|a| a.0 == OUT) {
        return Ok(None);
    }
    let rel = src.strip_prefix(dir.join(WORK)).or_else(|_| src.strip_prefix(dir)).map_err(|_| format!("{} is outside compartment", src.display()))?;
    Ok(Some(dir.join(OUT).join(rel)))
}

// Caller holds the label lock from version selection through the verdict.
pub(crate) fn publish(p: &crate::work::Place, src: &Path, dest: &Path, sha: &str, new: bool, by: &str) -> Result<(), String> {
    let bytes = crate::work::read_artifact(src)?;
    if audit::sha256_hex(&bytes) != sha {
        return Err(format!("{} changed since its evidence was recorded: record its evidence again", src.display()));
    }
    let tags = origin::of_path(&p.root, src)?;
    reserve_origin(&p.root, &p.compartment, dest, &tags, by)?;
    if !new {
        if crate::work::fingerprint_artifact(dest)?.0 != sha {
            return Err("reused result changed".into());
        }
        return Ok(());
    }
    crate::platform::write_work_file(&p.root, &p.dir.join(OUT), dest, &bytes, false).map_err(cpt_client::files::failed("publish", dest))?;
    event(
        &p.root,
        json!({"tool":"cpt work accept","access":"write","path":dest,"compartment":p.compartment,"from":src,
        "content_sha256":sha,"derived_from":tags,"by":by}),
    )
}

/// Copy a single result under the same publication lock as batch acceptance.
pub fn promote(root: &Path, dir: &Path, compartment: &CompartmentId, src: &Path, by: &str, expect: Option<&str>) -> Result<PathBuf, String> {
    let _lock = crate::label::lock(root, compartment.as_str())?;
    crate::work::publication::ready(root, compartment)?;
    let Some(base) = output_path(dir, src)? else { return Ok(src.to_owned()) };
    let sha = match expect {
        Some(h) => h.to_owned(),
        None => crate::work::fingerprint_artifact(src)?.0,
    };
    let (dest, new) = version_for(&base, &sha, &Default::default())?;
    let p = crate::work::Place { root: root.into(), dir: dir.into(), compartment: compartment.clone() };
    publish(&p, src, &dest, &sha, new, by)?;
    Ok(dest)
}

/// Show an accepted result to compartment `to`: copy it from `out/` to `share/<to>/`.
/// Refused while it carries information from a compartment other than `to`; a person's
/// `cpt release` comes first.
/// `expect`: the sha256 of the content the filters and the decision were about: those bytes
/// are shared, or none.
pub fn share(file: &Path, to: &CompartmentId, cwd: &Path, by: &str, expect: Option<&str>) -> Result<PathBuf, crate::CptError> {
    share_as(file, to, cwd, by, expect, None)
}

pub(crate) fn share_as(
    file: &Path,
    to: &CompartmentId,
    cwd: &Path,
    by: &str,
    expect: Option<&str>,
    handoff: Option<(&str, &Path)>,
) -> Result<PathBuf, crate::CptError> {
    let r = locate(file, cwd)?;
    let Location::Compartment { label, label_dir, root } = &r.location else {
        return Err(crate::CptError::not_found(format!("{} is in no compartment", r.path.display())));
    };
    let _label = crate::label::lock(root, label.compartment.as_str())?;
    if fixed_area(label_dir, &r.path).is_none_or(|a| a.0 != OUT) || !r.path.is_file() {
        return Err(format!("only accepted results are shared: {} is not a file in out/", r.path.display()).into());
    }
    if &label.compartment == to {
        return Err("a compartment does not share with itself".into());
    }
    let to_dir = folder_of(root, to)?;
    let to_label = read_label(&to_dir)?;
    crate::expiry::allows_now(root, &to_label, crate::expiry::Use::Any).map_err(|why| format!("compartment '{to}' is not active: {why}"))?;
    let bytes = origin::capture_share(root, &label.compartment, &r.path, handoff.is_some(), &_label)?;
    let hash = audit::sha256_hex(&bytes);
    let tags = origin::of_content(root, &r.path, &hash)?;
    let foreign: Vec<String> = tags.iter().filter(|s| &s.owner != to).map(|s| format!("{} ({})", s.owner, s.agreement)).collect();
    if !foreign.is_empty() {
        return Err(crate::CptError::refused(format!(
            "{} carries information from {}; review it and run cpt release first",
            r.path.display(),
            foreign.join(", ")
        )));
    }
    if let Some(h) = expect {
        if hash != h {
            return Err(format!("{} changed since the filters read it: nothing is shared; run cpt share again", r.path.display()).into());
        }
    }
    let folder = label_dir.join(SHARE).join(to.as_str());
    if let Some((name, selected)) = handoff {
        if !name.strip_prefix("handoff-").is_some_and(cpt_client::is_sha256) {
            return Err("invalid handoff name".into());
        }
        let legacy = folder.join(name);
        let dest = if selected == legacy { legacy } else { crate::work::transfer::typed_path(&legacy, &r.path) };
        if dest != selected || locate(&dest, cwd)?.path != dest {
            return Err("handoff destination changed".into());
        }
        fs::create_dir_all(&folder).map_err(|_| "cannot prepare handoff folder")?;
        reserve_origin(root, &label.compartment, &dest, &tags, by)?;
        if let Err(e) = cpt_client::files::create_new_private(&dest, &bytes) {
            if e.kind() != std::io::ErrorKind::AlreadyExists
                || !crate::work::fingerprint_with_limit(&dest, crate::filter::MAX_CONTENT as u64).is_ok_and(|(h, _)| h == hash)
            {
                return Err("cannot publish handoff without overwriting an existing file".into());
            }
        }
        event(
            root,
            json!({"tool":"cpt share","access":"write","path":dest,"compartment":label.compartment,"from":r.path,"content_sha256":hash,"derived_from":tags,"by":by}),
        )?;
        return Ok(dest);
    }
    drop(bytes);
    let name = r.path.file_name().ok_or("no file name")?;
    let dest = folder.join(name);
    Ok(place(root, &label.compartment, &r.path, &dest, &tags, "cpt share", by, Some(&hash))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_guard_delays_session_start() {
        use std::sync::mpsc;
        use std::time::Duration;
        let root = tempfile::tempdir().unwrap();
        let id = CompartmentId::new("company-b").unwrap();
        let guard = admission_lock(root.path(), &id).unwrap();
        std::thread::scope(|scope| {
            let (tx, rx) = mpsc::channel();
            let path = root.path();
            scope.spawn(move || {
                tx.send(()).unwrap();
                start(path, &id, "run-1", "claude", std::process::id()).unwrap();
                tx.send(()).unwrap();
            });
            rx.recv().unwrap();
            assert_eq!(rx.recv_timeout(Duration::from_millis(100)), Err(mpsc::RecvTimeoutError::Timeout));
            drop(guard);
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
        });
    }

    /// A peer caught between its launch record and its move into a group of its own heads
    /// no group by its pid yet: the group signal alone cannot reach it, so the process
    /// itself is signalled too.
    #[cfg(unix)]
    #[test]
    fn stop_peers_stops_a_peer_that_has_not_headed_its_group_yet() {
        let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let pid = child.id();
        let run = Run {
            run: "run-test".into(),
            compartment: CompartmentId::new("company-a").unwrap(),
            llm: "claude".into(),
            pid,
            pid_started: crate::platform::started(pid),
            started: String::new(),
            status: RunStatus::Running,
            reason: None,
        };
        assert!(running(&run));
        stop_peers([&run].into_iter(), std::time::Instant::now());
        let gone = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while crate::platform::alive(pid) && std::time::Instant::now() < gone {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!crate::platform::alive(pid), "the peer that heads no group was not stopped");
        let _ = child.wait();
    }

    #[test]
    fn a_live_pid_is_the_launchs_process_unless_its_start_time_is_known_to_differ() {
        assert!(same_process(Some("t1"), || Some("t1".into())));
        assert!(!same_process(Some("t1"), || Some("t2".into())), "a later process given the same pid");
        assert!(same_process(Some("t1"), || None), "the start time could not be read: not taken as gone");
        assert!(same_process(None, || Some("t2".into())));
    }

    #[test]
    fn a_launch_ended_by_two_at_once_has_one_end() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::write(root.join(crate::label::ROOT_FILE), "").unwrap();
        let id = CompartmentId::new("company-a").unwrap();
        new_compartment(&root, &id, "person:me").unwrap();
        for n in 0..8 {
            let run = format!("r{n}");
            start(&root, &id, &run, "claude", std::process::id()).unwrap();
            let both: Vec<_> = (0..2)
                .map(|_| {
                    let (root, run) = (root.clone(), run.clone());
                    std::thread::spawn(move || end(&root, &run, "both").unwrap())
                })
                .collect();
            for t in both {
                t.join().unwrap();
            }
        }
        let log = crate::audit::read(&root, None, None).unwrap();
        let ends = log.iter().filter(|e| e["event"] == "end").count();
        assert_eq!(ends, 8, "one end per launch");
    }

    #[test]
    fn a_close_that_finds_a_session_started_meanwhile_refuses_and_leaves_the_compartment_closing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::write(root.join(crate::label::ROOT_FILE), "").unwrap();
        let id = CompartmentId::new("company-a").unwrap();
        let dir = new_compartment(&root, &id, "person:me").unwrap();
        let agents = root.join("state/agents");
        fs::create_dir_all(agents.join("company-a")).unwrap();
        // A launch that read the label active records its start between close's first look
        // at the runs and its mark: close sees it on its second look.
        let meanwhile = || start(&root, &id, "ra", "claude", std::process::id()).unwrap();
        let why = close_with(&root, &id, &agents, &root.join("config"), false, "me", &meanwhile).unwrap_err();
        assert!(why.contains("session ra started") && why.contains("stays closing"), "{why}");
        assert!(agents.join("company-a").exists(), "the memory of a running session stays");
        assert_eq!(read_label(&dir).unwrap().status, Status::Closing);
        // That session ends; close runs again and finishes.
        end(&root, "ra", "prompt_input_exit").unwrap();
        close(&root, &id, &agents, &root.join("config"), false, "me").unwrap();
        assert!(!agents.join("company-a").exists());
        assert_eq!(read_label(&dir).unwrap().status, Status::Closed);
    }
}
