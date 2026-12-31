//! A worker: a program the operator declares that answers one contract (`cpt.bundle-put/1`,
//! `cpt.kit-index/1`), run once per call. The declaration is the same shape for every kind
//! of worker (`command`, its `sha256`, `env`, `timeout_secs`), and so is the run: the pinned
//! copy of the program, a cleared environment with the worker's settings and nothing else of
//! the person's, the request file as the last argument, one JSON answer on stdout. What a
//! kind of worker may do is the contract's; this module only carries bytes and decides
//! nothing.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long a worker may take by default, and at most.
pub const TIMEOUT_DEFAULT: u64 = 600;
pub const TIMEOUT_MAX: u64 = 3_600;

/// The most of a worker's answer read.
pub const ANSWER_MAX: usize = 64 << 10;

/// `[<kind>.<name>]` of an operator's file: the program, its pin and its settings.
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
    /// Checked when the operator's file is read. `table` is the file's table of workers
    /// (`put`, `index`) for its messages, `own` the prefix of the worker's own settings
    /// (`CPT_PUT_`, `CPT_INDEX_`). Its pin is kept lowercase ([`cpt_client::sha256_pin`]).
    pub fn check(&mut self, table: &str, name: &str, own: &str) -> Result<(), String> {
        crate::name::check(&format!("{table} worker"), name)?;
        let say = |why: String| Err(format!("{table}.{name}: {why}"));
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
            if !plain || (crate::ext::loads_code(k) && !k.starts_with(own)) {
                return say(format!(
                    "env {k:?}: names are A-Z, 0-9 and '_', and not PATH, PYTHONPATH, LD_*, DYLD_*, XDG_* or CPT_* (they change which code runs, past its sha256); a worker's own settings are {own}*"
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

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Run worker `name` (a `{table} worker` in messages) on `req`: the answer it gave, checked
/// for the contract `schema` and `ok`. The answer itself is returned whole; what the caller
/// makes of it is the contract's. `_accepted`: the file that declares the worker was checked.
pub fn call(table: &str, name: &str, w: &Worker, schema: &str, req: &Value, _accepted: &crate::ext::Accepted) -> Result<Value, String> {
    let (prog, args) = w.command.split_first().ok_or_else(|| format!("{table} worker '{name}': no command"))?;
    // The worker that runs is the copy the pin was checked on, not whatever the path
    // holds by the time it starts.
    let (pinned_cmd, _pinned) = cpt_client::pinned::pinned_command(prog, &w.sha256).map_err(|e| format!("{table} worker '{name}': {e}"))?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    let dir = std::env::temp_dir().join(format!("cpt-{table}-{}-{nanos}", std::process::id()));
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let scratch = Scratch(dir);
    let req_path = scratch.0.join("request.json");
    std::fs::write(&req_path, req.to_string()).map_err(|e| format!("{}: {e}", req_path.display()))?;
    let mut c = pinned_cmd;
    c.args(args).arg(&req_path);
    crate::ext::program_env(&mut c);
    c.envs(&w.env).current_dir(&scratch.0);
    let o = crate::runtime::output_within(c, Duration::from_secs(w.timeout_secs.unwrap_or(TIMEOUT_DEFAULT)))
        .map_err(|e| format!("{table} worker '{name}': {e}"))?;
    let said = |b: &[u8]| String::from_utf8_lossy(b).chars().filter(|c| !crate::name::control(*c)).take(200).collect::<String>();
    if !o.status.success() {
        return Err(format!("{table} worker '{name}' failed ({}): {}", o.status, said(&o.stderr)));
    }
    if o.stdout.len() > ANSWER_MAX {
        return Err(format!("{table} worker '{name}': its answer is larger than 64 KiB"));
    }
    let a: Value = serde_json::from_slice(&o.stdout).map_err(|e| format!("{table} worker '{name}': not a {schema} answer: {e}"))?;
    if a["schema"] != schema {
        return Err(format!("{table} worker '{name}': not a {schema} answer"));
    }
    if a["ok"] != true {
        return Err(format!("{table} worker '{name}': {}", said(a["error"].as_str().unwrap_or("it did not say ok").as_bytes())));
    }
    Ok(a)
}
