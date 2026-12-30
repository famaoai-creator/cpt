//! A person's console: a program the person started at a terminal (cpt-console) acts for
//! that person, without a terminal of its own.
//!
//! At the terminal, the console runs `cpt console grant --pid <its pid>`: cpt checks that a
//! person is at that terminal (as every person's command does) and that the console is the
//! process that ran it, then gives the console a grant: an id and a secret. The state keeps
//! only the secret's SHA-256, the console's pid and when that process started.
//!
//! A cpt the console runs later (stdin not a terminal) is the person's when all hold:
//! `CPT_CONSOLE_GRANT=<id>.<secret>` names a grant whose secret matches; it has not expired
//! or been revoked; the console's process still runs (same pid, same start); the console is
//! among this process's parents; and no agent session is above it (checked by the caller).
//! An agent can neither start under the person's console nor make a grant without a person
//! at a terminal.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};

pub const ENV: &str = "CPT_CONSOLE_GRANT";
const DIR: &str = "console-grants";
const MAX_RECORD: u64 = 64 * 1024;

fn grant_id(id: &str) -> bool {
    id.strip_prefix("g-").is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_hexdigit())) && cpt_client::name::id_ok(id)
}

// The configured state root may itself be a link. Below it only ordinary
// records named for their own grant are eligible, including during cleanup.
fn load(state: &Path, id: &str) -> Option<Grant> {
    if !grant_id(id) {
        return None;
    }
    let p = path(state, id);
    if !std::fs::symlink_metadata(&p).ok()?.is_file() {
        return None;
    }
    let bytes = crate::access::read_judged(&p, MAX_RECORD).ok()?;
    let g: Grant = serde_json::from_slice(&bytes).ok()?;
    (g.id == id
        && crate::platform::valid_record_pid(g.pid)
        && cpt_client::is_sha256(&g.sha256)
        && g.root.is_absolute()
        && g.expires > g.created
        && g.expires - g.created <= MAX_HOURS * 3600)
        .then_some(g)
}

fn current_process(g: &Grant) -> bool {
    crate::life::alive(g.pid) && (g.pid_started.is_none() || crate::life::process_started(g.pid) == g.pid_started)
}

/// The longest a grant may last (hours).
pub const MAX_HOURS: u64 = 24;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Grant {
    pub id: String,
    pub sha256: String,
    pub pid: u32,
    pub pid_started: Option<String>,
    /// The tree it is for (canonical).
    pub root: PathBuf,
    pub by: String,
    pub created: u64,
    pub expires: u64,
}

fn now() -> u64 {
    u64::try_from(crate::clock::now_unix()).unwrap_or(0)
}

fn path(state: &Path, id: &str) -> PathBuf {
    state.join(DIR).join(format!("{id}.json"))
}

/// Make a grant for console `pid` in tree `root` (the caller checked a person is at the
/// terminal). Returns the grant and the secret to hand to the console (`<id>.<secret>`).
pub fn grant(root: &Path, state: &Path, pid: u32, hours: u64, by: &str) -> Result<(Grant, String), String> {
    if !(1..=MAX_HOURS).contains(&hours) {
        return Err(format!("a grant lasts 1 to {MAX_HOURS} hours"));
    }
    // The console asks for itself: it must be the process that ran this cpt.
    if crate::platform::parents(std::process::id(), 1).first() != Some(&pid) {
        return Err(format!("process {pid} did not start this cpt: a console asks for its own grant"));
    }
    let id = format!("g-{}", cpt_client::random_hex(6)?);
    let secret = cpt_client::random_hex(32)?;
    let root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    let t = now();
    let g = Grant {
        id: id.clone(),
        sha256: crate::audit::sha256_hex(secret.as_bytes()),
        pid,
        pid_started: crate::life::process_started(pid),
        root: root.clone(),
        by: by.to_owned(),
        created: t,
        expires: t + hours * 3600,
    };
    let dir = state.join(DIR);
    crate::platform::create_private_dir(&dir).and_then(|()| crate::platform::check_record_dir(&dir)).map_err(|e| format!("{}: {e}", dir.display()))?;
    let p = path(state, &id);
    let bytes = serde_json::to_vec_pretty(&g).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_RECORD {
        return Err("console grant exceeds 64 KiB".into());
    }
    cpt_client::files::create_new_private(&p, &bytes).map_err(|e| format!("{}: {e}", p.display()))?;
    if let Err(e) = crate::audit::append(
        &root,
        &json!({ "tool": "cpt console", "access": "person", "event": "console-grant", "grant": id, "pid": pid, "by": by, "hours": hours, "allowed": true }),
    ) {
        // Never return a token when the audit failed. Only undo this issuance.
        if let Err(cleanup) = std::fs::remove_file(&p) {
            if cleanup.kind() != std::io::ErrorKind::NotFound {
                return Err(format!("{e}; cannot remove unissued console grant {id}: {cleanup}"));
            }
        }
        return Err(e.to_string());
    }
    Ok((g, format!("{id}.{secret}")))
}

/// End grant `id` (the console ends, or the person ends it).
pub fn revoke(root: Option<&Path>, state: &Path, id: &str, by: &str) -> Result<bool, String> {
    if !grant_id(id) {
        return Err("the supplied identifier is not a grant".into());
    }
    if let Err(e) = crate::platform::check_record_dir(&state.join(DIR)) {
        if e.kind() == std::io::ErrorKind::NotFound {
            return Ok(false);
        }
        return Err(format!("cannot access console grants: {e}"));
    }
    // Concurrent removals can both report success on some filesystems.
    // Serialize just the removal so only one caller records the revocation.
    let guard = crate::platform::lock_file(&state.join("console-revoke.lock"))?;
    let p = path(state, id);
    if let Err(e) = std::fs::remove_file(&p) {
        if e.kind() == std::io::ErrorKind::NotFound {
            return Ok(false);
        }
        return Err(format!("{}: {e}", p.display()));
    }
    drop(guard);
    if let Some(r) = root {
        crate::audit::append(r, &json!({ "tool": "cpt console", "access": "person", "event": "console-revoke", "grant": id, "by": by, "allowed": true }))?;
    }
    Ok(true)
}

/// The grants there are (expired ones are removed).
pub fn list(state: &Path) -> Vec<Grant> {
    let mut out = Vec::new();
    let Ok(state) = state.canonicalize() else { return out };
    let dir = state.join(DIR);
    let Ok(rd) = crate::platform::check_record_dir(&dir).and_then(|()| std::fs::read_dir(&dir)) else { return out };
    let t = now();
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(id) = name.to_str().and_then(|s| s.strip_suffix(".json")) else { continue };
        let Some(g) = load(&state, id) else { continue };
        if g.expires <= t || crate::platform::pid_definitely_gone(g.pid) {
            let _ = std::fs::remove_file(e.path());
        } else if g.created <= t && current_process(&g) {
            out.push(g);
        }
    }
    out.sort_by_key(|g| g.created);
    out
}

/// The grant this process is given (`CPT_CONSOLE_GRANT`), if it holds for this process in
/// tree `root` (see the module's text). `None` otherwise, without saying why.
pub fn held(state: &Path, root: Option<&Path>) -> Option<Grant> {
    let v = std::env::var(ENV).ok()?;
    let (id, secret) = v.split_once('.')?;
    crate::platform::check_record_dir(&state.join(DIR)).ok()?;
    let g = load(&state.canonicalize().ok()?, id)?;
    let given = crate::audit::sha256_hex(secret.as_bytes());
    if !cpt_client::same_bytes(&given, &g.sha256) {
        return None;
    }
    let t = now();
    if t < g.created || t >= g.expires || !current_process(&g) {
        return None;
    }
    // The console runs cpt itself: it is this process's parent.
    if crate::platform::parents(std::process::id(), 1).first() != Some(&g.pid) {
        return None;
    }
    let r = root?;
    if r.canonicalize().ok()? != g.root {
        return None;
    }
    Some(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grant_is_only_for_the_process_that_asked() {
        let d = tempfile::tempdir().unwrap();
        let state = d.path().join("state");
        let root = d.path().join("tree");
        std::fs::create_dir_all(&root).unwrap();
        // Only the process that ran this cpt: not this one, not pid 1 (everyone's ancestor).
        assert!(grant(&root, &state, std::process::id(), 1, "person:t").is_err());
        assert!(grant(&root, &state, 1, 1, "person:t").is_err());
        assert!(grant(&root, &state, 1, 0, "person:t").is_err(), "hours 1 to 24");
        assert!(grant(&root, &state, 1, 25, "person:t").is_err());
    }
}
