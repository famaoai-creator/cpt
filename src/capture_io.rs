//! Revocable invocations of continuous capture I/O.
//!
//! An invocation is not a capability and carries no secret: it only names one bounded use of
//! permissions the caller already has. Keeping it public lets an operator end it without
//! handling a bearer token; ending only narrows what may continue. The records live in
//! `<state>/capture-io/`, outside the managed tree; live uses expire with the recording segment and file replays with the event grant.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DIR: &str = "capture-io";
pub const LIVE: &str = "live";
pub const REPLAY: &str = "replay";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invocation {
    pub id: String,
    pub root: PathBuf,
    pub compartment: String,
    pub event: String,
    pub operation: String,
    pub destination: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub slot: i64,
    pub expires: i64,
    pub registration_sha256: String,
    pub opened_unix: i64,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_unix: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_by: Option<String>,
}

fn dir(state: &Path) -> PathBuf {
    state.join(DIR)
}

fn path(state: &Path, id: &str) -> PathBuf {
    dir(state).join(format!("{id}.json"))
}

fn id_ok(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn save(state: &Path, invocation: &Invocation) -> Result<(), String> {
    let value = serde_json::to_value(invocation).map_err(|e| e.to_string())?;
    crate::channel::write_json(&path(state, &invocation.id), &value)
}

/// Remove records whose bounded time is over. Ended records are kept until then so a repeated
/// end can be answered idempotently; the audit log is the long-term evidence.
fn prune(state: &Path) {
    let now = crate::clock::now_unix();
    let Ok(entries) = std::fs::read_dir(dir(state)) else { return };
    for entry in entries.flatten() {
        let expired = std::fs::read(entry.path())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Invocation>(&bytes).ok())
            .is_some_and(|invocation| invocation.expires <= now);
        if expired {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Open one bounded invocation. `operation` is `live` for device streaming/playback or
/// `replay` for an authorized file replay.
#[allow(clippy::too_many_arguments)]
pub fn open(
    state: &Path,
    root: &Path,
    compartment: &str,
    event: &str,
    operation: &str,
    destination: Option<&str>,
    file: Option<&str>,
    slot: i64,
    expires: i64,
    registration_sha256: &str,
) -> Result<Invocation, String> {
    if ![LIVE, REPLAY].contains(&operation) {
        return Err("invalid capture invocation operation".into());
    }
    if (operation == REPLAY) != file.is_some_and(|f| !f.is_empty()) {
        return Err("a capture invocation file must be present exactly for replay".into());
    }
    if expires <= slot {
        return Err("a capture invocation needs a positive time bound".into());
    }
    prune(state);
    for _ in 0..8 {
        let id = crate::life::new_key()?;
        if path(state, &id).exists() {
            continue;
        }
        let invocation = Invocation {
            id,
            root: root.to_path_buf(),
            compartment: compartment.to_owned(),
            event: event.to_owned(),
            operation: operation.to_owned(),
            destination: destination.map(str::to_owned),
            file: file.map(str::to_owned),
            slot,
            expires,
            registration_sha256: registration_sha256.to_owned(),
            opened_unix: crate::clock::now_unix(),
            status: "open".into(),
            ended_unix: None,
            ended_by: None,
        };
        save(state, &invocation)?;
        return Ok(invocation);
    }
    Err("could not allocate a capture invocation id".into())
}

/// Load an invocation by its public id.
pub fn load(state: &Path, id: &str) -> Result<Invocation, String> {
    if !id_ok(id) {
        return Err("invalid capture invocation id".into());
    }
    let bytes = std::fs::read(path(state, id)).map_err(|_| "no such capture invocation".to_owned())?;
    let invocation: Invocation = serde_json::from_slice(&bytes).map_err(|e| format!("a capture invocation record is broken: {e}"))?;
    if ![LIVE, REPLAY].contains(&invocation.operation.as_str())
        || !["open", "ended"].contains(&invocation.status.as_str())
        || (invocation.operation == REPLAY) != invocation.file.as_ref().is_some_and(|f| !f.is_empty())
    {
        return Err("a capture invocation record is broken".into());
    }
    Ok(invocation)
}

/// The invocation `id`, if it is open and exactly matches this use. `destination_must_match`
/// is false for local playback: one live invocation names the whole voice session, while the
/// playback command itself still checks the event's playback grant.
#[allow(clippy::too_many_arguments)]
pub fn validate(
    state: &Path,
    root: &Path,
    compartment: &str,
    event: &str,
    operation: &str,
    destination: Option<&str>,
    file: Option<&str>,
    destination_must_match: bool,
    slot: i64,
    expires: i64,
    registration_sha256: &str,
    id: &str,
) -> Result<Invocation, String> {
    let invocation = load(state, id)?;
    if invocation.status != "open" || crate::clock::now_unix() >= invocation.expires {
        return Err("capture invocation ended or expired".into());
    }
    let same = invocation.root == root
        && invocation.compartment == compartment
        && invocation.event == event
        && invocation.operation == operation
        && invocation.slot == slot
        && invocation.expires == expires
        && invocation.registration_sha256 == registration_sha256
        && (!destination_must_match || invocation.destination.as_deref() == destination)
        && invocation.file.as_deref() == file;
    if !same {
        return Err("capture invocation does not match this authorization".into());
    }
    Ok(invocation)
}

/// End an invocation. Ending is idempotent while the short-lived record remains, and never
/// widens a permission, so it is not a person-only operation.
pub fn end(state: &Path, root: &Path, compartment: &str, id: &str, by: &str) -> Result<Invocation, String> {
    let mut invocation = load(state, id)?;
    if invocation.root != root || invocation.compartment != compartment {
        return Err("no such capture invocation".into());
    }
    if invocation.status == "open" {
        invocation.status = "ended".into();
        invocation.ended_unix = Some(crate::clock::now_unix());
        invocation.ended_by = Some(by.to_owned());
        save(state, &invocation)?;
    }
    Ok(invocation)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("tree");
        let state = temp.path().join("state");
        std::fs::create_dir_all(&root).unwrap();
        (temp, root.canonicalize().unwrap(), state)
    }

    #[test]
    fn an_invocation_opens_validates_and_ends() {
        let (_temp, root, state) = fixture();
        let now = crate::clock::now_unix();
        let (slot, expires) = (now - 1, now + 60);
        let opened = open(&state, &root, "company-a", "e1", LIVE, Some("audio.example"), None, slot, expires, "reg").unwrap();
        assert!(validate(&state, &root, "company-a", "e1", LIVE, Some("audio.example"), None, true, slot, expires, "reg", &opened.id).is_ok());
        assert!(validate(&state, &root, "company-a", "e1", LIVE, None, None, true, slot, expires, "reg", &opened.id).is_err());
        assert!(validate(&state, &root, "company-a", "e1", LIVE, Some("audio.example"), None, true, slot + 1, expires, "reg", &opened.id).is_err());
        assert!(validate(&state, &root, "company-a", "e1", REPLAY, Some("audio.example"), None, true, slot, expires, "reg", &opened.id).is_err());
        let ended = end(&state, &root, "company-a", &opened.id, "operator:test").unwrap();
        assert_eq!(ended.status, "ended");
        assert!(validate(&state, &root, "company-a", "e1", LIVE, Some("audio.example"), None, true, slot, expires, "reg", &opened.id).is_err());
        // Ending again is the same narrowing answer while the bounded record remains.
        assert_eq!(end(&state, &root, "company-a", &opened.id, "operator:test").unwrap().status, "ended");
    }

    #[test]
    fn an_invocation_stays_inside_its_compartment_and_expires() {
        let (_temp, root, state) = fixture();
        let opened = open(&state, &root, "company-a", "e1", REPLAY, Some("audio.example"), Some("work/clips/replay.wav"), 10, 20, "reg").unwrap();
        assert!(end(&state, &root, "company-b", &opened.id, "operator:test").is_err());
        let mut expired = opened.clone();
        expired.expires = crate::clock::now_unix() - 1;
        save(&state, &expired).unwrap();
        assert!(
            validate(&state, &root, "company-a", "e1", REPLAY, Some("audio.example"), Some("work/clips/replay.wav"), true, 10, 20, "reg", &opened.id).is_err()
        );
    }
}
