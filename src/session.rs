//! Session handles for continuous I/O: what runs continuously is not a daemon but a
//! session the host issued, bounded in time and scope, which the host or the person can
//! end at any moment.
//!
//! A session is a small record in `<state>/sessions/` (outside the managed tree, so no
//! compartment session can read or write it). Opening hands out a **handle** — a bearer
//! token `<id>-<secret>`; only the secret's hash is kept. The handle itself grants
//! nothing: the commands that take one (continuous device I/O, for now
//! `cpt meeting-audio stream` and `play-controlled`) still check their own permissions.
//! What the handle adds is a lifecycle the host enforces: the command re-checks it while
//! the device is open, and when the session is closed, revoked or expired the host —
//! not the client — stops the device backend. A session is never open-ended: it lasts at
//! most [`MAX_SECONDS`], there is no renewal, and reopening is a new session.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// The longest a session may last (12 hours, like a recording grant's window).
pub const MAX_SECONDS: i64 = 12 * 3600;

const DIR: &str = "sessions";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub id: String,
    pub sha256: String,
    pub root: PathBuf,
    pub compartment: String,
    pub kind: String,
    pub purpose: String,
    pub opened_unix: i64,
    pub expires_unix: i64,
    /// open, closed, revoked.
    pub status: String,
    pub by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_unix: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_why: Option<String>,
}

fn random_hex(n: usize) -> Result<String, String> {
    let mut b = vec![0u8; n];
    getrandom::getrandom(&mut b).map_err(|e| format!("no randomness: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn path(state: &Path, id: &str) -> PathBuf {
    state.join(DIR).join(format!("{id}.json"))
}

fn clean(what: &str, text: &str, max: usize) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() || t.len() > max || t.chars().any(|c| c.is_control()) {
        return Err(format!("{what}: 1 to {max} characters, no control characters"));
    }
    Ok(t.to_owned())
}

fn load(state: &Path, id: &str) -> Result<Session, String> {
    if id.len() > 16 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err("invalid session id".into());
    }
    let bytes = fs::read(path(state, id)).map_err(|_| "no such session".to_owned())?;
    serde_json::from_slice(&bytes).map_err(|e| format!("a session record is broken: {e}"))
}

fn save(state: &Path, s: &Session) -> Result<(), String> {
    crate::channel::write_json(&path(state, &s.id), &serde_json::to_value(s).map_err(|e| e.to_string())?)
}

/// Split a handle into its id and secret, checking the shape.
fn split(handle: &str) -> Result<(&str, &str), String> {
    let (id, secret) = handle.split_once('-').ok_or("a session handle is <id>-<secret>")?;
    if id.is_empty()
        || secret.len() != 64
        || !secret.bytes().all(|b| b.is_ascii_hexdigit())
        || !id.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err("a session handle is <id>-<secret>".into());
    }
    Ok((id, secret))
}

/// The state of a session as the host sees it now (expiry is lazy: an open session past
/// its time is over).
fn state_of(s: &Session, now: i64) -> String {
    match s.status.as_str() {
        "open" if now >= s.expires_unix => "expired".to_owned(),
        other => other.to_owned(),
    }
}

/// Open a session for `compartment` in `root`: `kind` is what it is for (a free shape the
/// using command narrows, e.g. `meeting-audio`), `purpose` short operator metadata (like a
/// meeting event id — recorded, not a content). Returns the record and the handle to hand
/// out (shown once; only its hash is kept).
pub fn open(
    state: &Path,
    root: &Path,
    compartment: &str,
    kind: &str,
    purpose: &str,
    seconds: i64,
    by: &str,
) -> Result<(Session, String), String> {
    if !(1..=MAX_SECONDS).contains(&seconds) {
        return Err(format!("a session lasts 1 to {MAX_SECONDS} seconds (no open-ended sessions)"));
    }
    let kind = clean("a session kind", kind, 32)?;
    if !kind.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        return Err("a session kind is lowercase letters, digits and dashes".into());
    }
    let purpose = clean("a session purpose", purpose, 200)?;
    crate::label::CompartmentId::new(compartment).map_err(|e| format!("the compartment: {e}"))?;
    let root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    let id = random_hex(8)?;
    let secret = random_hex(32)?;
    let now = crate::clock::now_unix();
    let s = Session {
        id: id.clone(),
        sha256: crate::audit::sha256_hex(secret.as_bytes()),
        root,
        compartment: compartment.to_owned(),
        kind,
        purpose,
        opened_unix: now,
        expires_unix: now + seconds,
        status: "open".into(),
        by: by.to_owned(),
        ended_unix: None,
        end_why: None,
    };
    save(state, &s)?;
    Ok((s, format!("{id}-{secret}")))
}

/// The session a handle names, if it is still usable for `compartment` and `kind` — the
/// check continuous I/O re-runs while a device is open. Wrong secrets, other compartments
/// and ended sessions are all the same refusal (a handle is a bearer token; nothing about
/// it is enumerated here).
pub fn valid(state: &Path, handle: &str, compartment: &str, kind: &str) -> Result<Session, String> {
    let (id, secret) = split(handle)?;
    let s = load(state, id)?;
    if s.sha256 != crate::audit::sha256_hex(secret.as_bytes()) {
        return Err("no such session".into());
    }
    let refused = || "the session is closed, revoked or expired".to_owned();
    if state_of(&s, crate::clock::now_unix()) != "open" {
        return Err(refused());
    }
    if s.compartment != compartment {
        return Err("the session belongs to a different compartment".into());
    }
    if s.kind != kind {
        return Err(format!("the session is for '{}', not '{kind}'", s.kind));
    }
    Ok(s)
}

/// What `cpt session check` answers: whether the handle is usable now, and the session's
/// shape. Does not say why a wrong secret fails beyond not authorized.
pub fn check(state: &Path, handle: &str) -> Value {
    let now = crate::clock::now_unix();
    let found = split(handle).ok().and_then(|(id, secret)| {
        let s = load(state, id).ok()?;
        if s.sha256 != crate::audit::sha256_hex(secret.as_bytes()) {
            return None;
        }
        Some(s)
    });
    match found {
        Some(s) => json!({
            "authorized": state_of(&s, now) == "open",
            "session": s.id, "compartment": s.compartment, "kind": s.kind,
            "status": state_of(&s, now), "expires_unix": s.expires_unix,
        }),
        None => json!({ "authorized": false, "status": "unknown" }),
    }
}

fn end(state: &Path, s: &mut Session, status: &str, why: &str) -> Result<(), String> {
    s.status = status.into();
    s.ended_unix = Some(crate::clock::now_unix());
    s.end_why = Some(why.to_owned());
    save(state, s)
}

/// Close a session normally (the holder's end of the lifecycle). Closing twice is fine;
/// a revoked session stays revoked.
pub fn close(state: &Path, handle: &str) -> Result<Session, String> {
    let (id, secret) = split(handle)?;
    let mut s = load(state, id)?;
    if s.sha256 != crate::audit::sha256_hex(secret.as_bytes()) {
        return Err("no such session".into());
    }
    if s.status == "revoked" {
        return Err("the session is revoked".into());
    }
    if s.status == "open" {
        end(state, &mut s, "closed", "holder")?;
    }
    Ok(s)
}

/// Revoke a session (the person's safety control, checked by the command layer).
pub fn revoke(state: &Path, id: &str, why: &str) -> Result<Session, String> {
    let mut s = load(state, id)?;
    if s.status == "open" {
        end(state, &mut s, "revoked", why)?;
    }
    Ok(s)
}

/// The sessions of this machine, newest first, with expiry applied lazily.
pub fn list(state: &Path) -> Vec<Value> {
    let now = crate::clock::now_unix();
    let mut out: Vec<Session> = fs::read_dir(state.join(DIR))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| serde_json::from_slice(&fs::read(e.path()).ok()?).ok())
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|s| -s.opened_unix);
    out.iter()
        .map(|s| {
            json!({
                "session": s.id, "compartment": s.compartment, "kind": s.kind,
                "purpose": s.purpose, "status": state_of(s, now), "opened_unix": s.opened_unix,
                "expires_unix": s.expires_unix, "ended_unix": s.ended_unix, "by": s.by,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("tree");
        let state = t.path().join("state");
        fs::create_dir_all(&root).unwrap();
        (t, root.canonicalize().unwrap(), state)
    }

    #[test]
    fn a_session_opens_checks_and_closes() {
        let (_t, root, state) = fixture();
        let (s, handle) = open(&state, &root, "company-b", "meeting-audio", "standup", 60, "person:test").unwrap();
        assert!(state_of(&s, crate::clock::now_unix()) == "open");
        let info = check(&state, &handle);
        assert!(info["authorized"] == true && info["kind"] == "meeting-audio");
        // The secret is not in what is kept.
        let kept = fs::read_to_string(path(&state, &s.id)).unwrap();
        assert!(!kept.contains(handle.split_once('-').unwrap().1));
        // It validates for its compartment and kind only.
        assert!(valid(&state, &handle, "company-b", "meeting-audio").is_ok());
        assert!(valid(&state, &handle, "other", "meeting-audio").is_err());
        assert!(valid(&state, &handle, "company-b", "other").is_err());
        close(&state, &handle).unwrap();
        assert!(check(&state, &handle)["authorized"] == false);
        assert!(valid(&state, &handle, "company-b", "meeting-audio").is_err());
        // A wrong secret is the same unknown as a wrong id.
        let wrong = format!("{}-{}", s.id, "0".repeat(64));
        assert!(check(&state, &wrong)["authorized"] == false);
    }

    #[test]
    fn a_session_is_bounded_and_expires() {
        let (_t, root, state) = fixture();
        assert!(open(&state, &root, "company-b", "meeting-audio", "x", 0, "test").is_err());
        assert!(open(&state, &root, "company-b", "meeting-audio", "x", MAX_SECONDS + 1, "test").is_err());
        assert!(open(&state, &root, "company-b", "bad kind!", "x", 60, "test").is_err());
        assert!(open(&state, &root, "company-b", "meeting-audio", "line\nbreak", 60, "test").is_err());
        let (s, handle) = open(&state, &root, "company-b", "meeting-audio", "x", 1, "test").unwrap();
        let mut expired = load(&state, &s.id).unwrap();
        expired.expires_unix = crate::clock::now_unix() - 1;
        save(&state, &expired).unwrap();
        assert!(check(&state, &handle)["status"] == "expired");
        assert!(valid(&state, &handle, "company-b", "meeting-audio").is_err());
    }

    #[test]
    fn a_revoked_session_stays_revoked() {
        let (_t, root, state) = fixture();
        let (s, handle) = open(&state, &root, "company-b", "meeting-audio", "x", 60, "test").unwrap();
        revoke(&state, &s.id, "person").unwrap();
        assert!(valid(&state, &handle, "company-b", "meeting-audio").is_err());
        assert!(close(&state, &handle).is_err());
        assert!(list(&state)[0]["status"] == "revoked");
    }
}
