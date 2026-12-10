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
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn path(state: &Path, id: &str) -> PathBuf {
    state.join(DIR).join(format!("{id}.json"))
}

fn random_hex(n: usize) -> Result<String, String> {
    let mut b = vec![0u8; n];
    getrandom::getrandom(&mut b).map_err(|e| format!("no randomness: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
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
    let id = format!("g-{}", random_hex(6)?);
    let secret = random_hex(32)?;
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
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    write_private(&path(state, &id), serde_json::to_string_pretty(&g).map_err(|e| e.to_string())?.as_bytes())?;
    crate::audit::append(
        &root,
        &json!({ "tool": "cpt console", "access": "person", "event": "console-grant", "grant": id, "pid": pid, "by": by, "hours": hours, "allowed": true }),
    )?;
    Ok((g, format!("{id}.{secret}")))
}

fn write_private(p: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(p).and_then(|mut f| f.write_all(bytes)).map_err(|e| format!("{}: {e}", p.display()))
}

/// End grant `id` (the console ends, or the person ends it).
pub fn revoke(root: Option<&Path>, state: &Path, id: &str, by: &str) -> Result<bool, String> {
    if !id.starts_with("g-") || !id[2..].chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("{id:?} is not a grant"));
    }
    let p = path(state, id);
    if !p.is_file() {
        return Ok(false);
    }
    std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    if let Some(r) = root {
        crate::audit::append(r, &json!({ "tool": "cpt console", "access": "person", "event": "console-revoke", "grant": id, "by": by, "allowed": true }))?;
    }
    Ok(true)
}

/// The grants there are (expired ones are removed).
pub fn list(state: &Path) -> Vec<Grant> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(state.join(DIR)) else { return out };
    let t = now();
    for e in rd.flatten() {
        let Ok(g) = std::fs::read_to_string(e.path()).map_err(|_| ()).and_then(|s| serde_json::from_str::<Grant>(&s).map_err(|_| ())) else { continue };
        if g.expires <= t || !crate::life::alive(g.pid) {
            let _ = std::fs::remove_file(e.path());
            continue;
        }
        out.push(g);
    }
    out.sort_by_key(|g| g.created);
    out
}

/// The grant this process is given (`CPT_CONSOLE_GRANT`), if it holds for this process in
/// tree `root` (see the module's text). `None` otherwise, without saying why.
pub fn held(state: &Path, root: Option<&Path>) -> Option<Grant> {
    let v = std::env::var(ENV).ok()?;
    let (id, secret) = v.split_once('.')?;
    if !id.starts_with("g-") || !id[2..].chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let g: Grant = serde_json::from_str(&std::fs::read_to_string(path(state, id)).ok()?).ok()?;
    let given = crate::audit::sha256_hex(secret.as_bytes());
    if given.len() != g.sha256.len() || given.bytes().zip(g.sha256.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) != 0 {
        return None;
    }
    if g.expires <= now() || !crate::life::alive(g.pid) {
        return None;
    }
    if g.pid_started.is_some() && crate::life::process_started(g.pid) != g.pid_started {
        return None;
    }
    // The console runs cpt itself: it is this process's parent.
    if crate::platform::parents(std::process::id(), 1).first() != Some(&g.pid) {
        return None;
    }
    if let Some(r) = root {
        if r.canonicalize().ok()? != g.root {
            return None;
        }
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
