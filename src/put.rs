//! Putting a backup generation somewhere else than a plain folder (`cpt.bundle-put/1`):
//! encrypted storage, a cloud bucket, a backup tool. cpt writes only plain folders; the
//! operator declares a program (a worker) that carries a generation from there, and removes
//! it, or one agreement's part of it, when a disposal says so.
//!
//! **The worker** is declared in the operator's `backup.toml` (`[put.<name>]`: `command`, its
//! `sha256`, required, settings in `env`, `timeout_secs`); a label's place names it
//! (`[backup.<name>] put = "<worker>"`: a person's change, as any place is). It is run with a
//! cleared environment, its settings and nothing else of the person's, and the request file
//! as its last argument; it answers one JSON object on stdout.
//!
//! **The contract** has two operations:
//! - `put`: the generation's folder (with its `manifest.json`), to be carried as it is.
//! - `remove`: one part of a generation (`agreements/<id>`), or the whole generation when no
//!   part is named. Removing what is not there is no error: a worker answers `ok`.
//!
//! The worker carries only what cpt hands it: it decides nothing. What may go in a generation
//! is decided before it exists (see [`crate::backup`]).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SCHEMA: &str = "cpt.bundle-put/1";

/// How long a worker may take by default, and at most.
const TIMEOUT_DEFAULT: u64 = 600;
const TIMEOUT_MAX: u64 = 3_600;

/// The most of a worker's answer read.
const ANSWER_MAX: usize = 64 << 10;

/// A worker's own settings start with this (as cpt-bundle-put-folder reads `CPT_PUT_DIR`).
const OWN_SETTINGS: &str = "CPT_PUT_";

/// `[put.<name>]` of the operator's `backup.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Worker {
    /// The program (an absolute path) and its arguments; the request file comes last.
    pub command: Vec<String>,
    /// The program's sha256: it runs only while it matches.
    pub sha256: String,
    /// Settings set in its otherwise cleared environment (where to put, which bucket). Not
    /// for secrets: a worker keeps its credentials in its own store.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Seconds it may take (600 by default, 3600 at most).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

impl Worker {
    /// Checked when `backup.toml` is read.
    /// Its pin is kept lowercase ([`cpt_client::sha256_pin`]).
    pub fn check(&mut self, name: &str) -> Result<(), String> {
        crate::name::check("put worker", name)?;
        let say = |why: String| Err(format!("put.{name}: {why}"));
        match self.command.first() {
            Some(p) if Path::new(p).is_absolute() => {}
            _ => return say("command starts with the program's absolute path".into()),
        }
        if self.command.iter().any(|a| a.chars().any(crate::name::control)) {
            return say("command has a control character".into());
        }
        match cpt_client::sha256_pin(&self.sha256) {
            Some(pin) => self.sha256 = pin,
            None => return say("sha256 is the program's SHA-256, 64 hex digits (cpt runs no worker unpinned)".into()),
        }
        for (k, v) in &self.env {
            let plain = !k.is_empty() && k.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
            if !plain || (crate::ext::loads_code(k) && !k.starts_with(OWN_SETTINGS)) {
                return say(format!(
                    "env {k:?}: names are A-Z, 0-9 and '_', and not PATH, PYTHONPATH, LD_*, DYLD_*, XDG_* or CPT_* (they change which code runs, past its sha256); a worker's own settings are {OWN_SETTINGS}*"
                ));
            }
            if v.chars().any(crate::name::control) {
                return say(format!("env {k}: the value has a control character"));
            }
        }
        if self.timeout_secs.is_some_and(|t| t == 0 || t > TIMEOUT_MAX) {
            return say(format!("timeout_secs is 1 to {TIMEOUT_MAX}"));
        }
        Ok(())
    }
}

/// A part of a generation handed to a worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PartRef {
    pub dir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agreement: Option<String>,
}

/// `put` generation `generation` of compartment `compartment`, written at `folder`: the
/// reference the worker gives it, if any.
pub fn put(
    name: &str,
    w: &Worker,
    compartment: &str,
    generation: &str,
    folder: &Path,
    manifest_sha256: &str,
    parts: &[PartRef],
) -> Result<Option<String>, String> {
    call(
        name,
        w,
        &json!({ "schema": SCHEMA, "op": "put", "place": name, "compartment": compartment, "generation": generation,
                 "folder": folder, "manifest_sha256": manifest_sha256, "parts": parts }),
    )
}

/// `remove` part `part` of generation `generation` there (the whole generation for `None`).
pub fn remove(name: &str, w: &Worker, compartment: &str, generation: &str, part: Option<&PartRef>) -> Result<(), String> {
    call(
        name,
        w,
        &json!({ "schema": SCHEMA, "op": "remove", "place": name, "compartment": compartment, "generation": generation,
                 "part": part.map(|p| &p.dir), "agreement": part.and_then(|p| p.agreement.as_ref()) }),
    )
    .map(|_| ())
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Run worker `name` on `req`: what it answered `ok` with (its reference), or why not.
fn call(name: &str, w: &Worker, req: &Value) -> Result<Option<String>, String> {
    let (prog, args) = w.command.split_first().ok_or_else(|| format!("put worker '{name}': no command"))?;
    // The worker that runs is the copy the pin was checked on, not whatever the path
    // holds by the time it starts.
    let (pinned_cmd, _pinned) = cpt_client::pinned::pinned_command(prog, &w.sha256).map_err(|e| format!("put worker '{name}': {e}"))?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    let dir = std::env::temp_dir().join(format!("cpt-put-{}-{nanos}", std::process::id()));
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let scratch = Scratch(dir);
    let req_path = scratch.0.join("request.json");
    std::fs::write(&req_path, req.to_string()).map_err(|e| format!("{}: {e}", req_path.display()))?;
    let mut c = pinned_cmd;
    c.args(args).arg(&req_path);
    crate::ext::program_env(&mut c);
    c.envs(&w.env).current_dir(&scratch.0);
    let o =
        crate::runtime::output_within(c, Duration::from_secs(w.timeout_secs.unwrap_or(TIMEOUT_DEFAULT))).map_err(|e| format!("put worker '{name}': {e}"))?;
    let said = |b: &[u8]| String::from_utf8_lossy(b).chars().filter(|c| !crate::name::control(*c)).take(200).collect::<String>();
    if !o.status.success() {
        return Err(format!("put worker '{name}' failed ({}): {}", o.status, said(&o.stderr)));
    }
    if o.stdout.len() > ANSWER_MAX {
        return Err(format!("put worker '{name}': its answer is larger than 64 KiB"));
    }
    let a: Value = serde_json::from_slice(&o.stdout).map_err(|e| format!("put worker '{name}': not a {SCHEMA} answer: {e}"))?;
    if a["schema"] != SCHEMA {
        return Err(format!("put worker '{name}': not a {SCHEMA} answer"));
    }
    if a["ok"] != true {
        return Err(format!("put worker '{name}': {}", said(a["error"].as_str().unwrap_or("it did not say ok").as_bytes())));
    }
    match a["ref"].as_str() {
        None => Ok(None),
        Some(r) if crate::name::reference_ok(r) => Ok(Some(r.to_owned())),
        Some(_) => Err(format!("put worker '{name}': its ref is letters, digits and ._:/- (at most {})", crate::name::ID_MAX)),
    }
}
