//! Where information came from, so that what a compartment was shown under an agreement
//! keeps its owner after it is copied or rewritten.
//!
//! The audit log is the record. A read allowed by an agreement brings the owner's data
//! into the session; every file that session later writes carries the agreement and the
//! owner as `derived_from`, and so does every file written by a session that read such a
//! file. Nothing is stored besides the log, so the same hash chain protects it.
//!
//! Only accesses that pass through the hook are seen. A shell command that copies data
//! leaves no trace here; `cpt run` therefore keeps agreement folders closed to the shell.

use crate::audit;
use crate::label::CompartmentId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// One origin: another compartment's information, seen under an agreement.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Source {
    pub agreement: String,
    pub owner: CompartmentId,
}

pub type Origin = BTreeSet<Source>;

/// Origins of `path`, or of anything below it when it is a folder: the union of
/// `derived_from` over every allowed write at or under it. Once tagged, a file stays
/// tagged, even if a later write replaces it: overwriting is not proof of a clean copy.
/// Only a person's [`release`] clears a file, and only while the file still holds the
/// exact content that was reviewed; any later write, or any change to the content, brings
/// every tag back.
pub fn of_path(root: &Path, path: &Path) -> Result<Origin, String> {
    // From the index of the log (see crate::index), which verifies what it reads.
    of_path_in(&*crate::index::load(root)?, path)
}

/// [`of_path`] with an index already loaded.
pub fn of_path_in(index: &crate::index::Index, path: &Path) -> Result<Origin, String> {
    // Per file: the tags so far, and the content hash of a release still in effect. The
    // files at or below `path` sit together in the sorted table, from its name on.
    let key = path.to_string_lossy().into_owned();
    let mut out = Origin::new();
    for (p, origin, released) in index.files_under(&key)? {
        if !Path::new(p.as_str()).starts_with(path) {
            continue;
        }
        let still_reviewed = match released {
            Some(h) => cpt_client::sha256_file(Path::new(&p)).is_ok_and(|got| got == h),
            None => false,
        };
        if !still_reviewed {
            out.extend(origin.iter().cloned());
        }
    }
    Ok(out)
}

/// The origins of the file `path` for the bytes with sha256 `content` that a caller read from
/// it: as [`of_path`], but a release counts only when it was of those bytes, not of what the
/// file holds by the time this is asked (it may have been rewritten and released since).
pub fn of_content(root: &Path, path: &Path, content: &str) -> Result<Origin, String> {
    of_content_in(&*crate::index::load(root)?, path, content)
}

pub(crate) fn of_content_in(index: &crate::index::Index, path: &Path, content: &str) -> Result<Origin, String> {
    let mut out = Origin::new();
    for (p, origin, released) in index.files_under(&path.to_string_lossy())? {
        if Path::new(p.as_str()) == path && released.as_deref() != Some(content) {
            out.extend(origin.iter().cloned());
        }
    }
    Ok(out)
}

/// The `access` of a release line in the audit log.
pub const RELEASE: &str = "release";

#[derive(Serialize)]
struct ReleaseEvent<'a> {
    tool: &'a str,
    access: &'a str,
    allowed: bool,
    path: &'a Path,
    compartment: &'a CompartmentId,
    /// The tags a person cleared.
    released: &'a Origin,
    /// The content that was reviewed. The release holds only while the file is unchanged.
    content_sha256: String,
    reviewer: &'a str,
    reason: &'a str,
}

/// A person has checked `path` and found none of the tagged information in it: record
/// that, with who and why, so the file may be passed on again. Files only, and only
/// files that carry a tag. Agent sessions must not reach this: the CLI refuses inside
/// `cpt run` and without a terminal, and the sandbox keeps the log out of their reach.
pub fn release(root: &Path, path: &Path, compartment: &CompartmentId, reviewer: &str, reason: &str) -> Result<Origin, String> {
    if reason.trim().is_empty() {
        return Err("give the reason for the release".into());
    }
    if !path.is_file() {
        return Err(format!("{} is not a file; release files one by one", path.display()));
    }
    let tags = of_path(root, path)?;
    if tags.is_empty() {
        return Err(format!("{} carries no tag; nothing to release", path.display()));
    }
    let sha = cpt_client::sha256_file(path).map_err(|e| format!("cannot read {e}"))?;
    let event = ReleaseEvent { tool: "cpt release", access: RELEASE, allowed: true, path, compartment, released: &tags, content_sha256: sha, reviewer, reason };
    audit::append(root, &event)?;
    Ok(tags)
}

/// What a session has taken in so far: the agreement and owner of every cross-compartment
/// read it was allowed, plus the origins of everything it read. `key` is a `cpt run`
/// launch (`run`) or an agent conversation id (the hook payload's `session_id`).
pub fn of_session(root: &Path, key: &str) -> Result<Origin, String> {
    crate::index::load(root)?.session(key)
}

/// Keep an unfinished launch visible until the caller has captured the bytes and
/// checked their tags. A concurrent intake can still begin, so check again after
/// capture. No lock is held while filters or external tools run.
pub(crate) fn disclosure_lock(root: &Path, owner: &CompartmentId) -> Result<crate::platform::Locked, String> {
    let dir = root.join(audit::AUDIT_DIR);
    fs::create_dir_all(&dir).map_err(cpt_client::files::failed("create", &dir))?;
    crate::platform::lock_file(&dir.join(format!("disclose-{}.lock", audit::sha256_hex(owner.as_str().as_bytes()))))
}

pub(crate) fn foreign(root: &Path, owner: &CompartmentId, run: &str) -> Result<bool, String> {
    Ok(of_session(root, run)?.iter().any(|s| &s.owner != owner))
}

/// Check before asking a reviewer and again when capturing the actual bytes.
pub fn check_disclosure(root: &Path, owner: &CompartmentId) -> Result<(), String> {
    if let Some(run) = crate::index::load(root)?.unsettled_reader(owner)? {
        return Err(format!(
            "disclosure from '{owner}' is held: session {run} has read outside information and its writes are unsettled. Wait for the session and background jobs to exit, run cpt sessions, then retry"
        ));
    }
    Ok(())
}

/// Capture bytes before a share filter sees them. The final copy checks their digest again.
pub fn read_for_share(root: &Path, owner: &CompartmentId, path: &Path) -> Result<Vec<u8>, crate::CptError> {
    capture_share(root, owner, path, false, &crate::label::lock(root, owner.as_str())?)
}

pub fn read_for_handoff(root: &Path, owner: &CompartmentId, path: &Path) -> Result<Vec<u8>, crate::CptError> {
    capture_share(root, owner, path, true, &crate::label::lock(root, owner.as_str())?)
}

pub(crate) fn capture_share(
    root: &Path,
    owner: &CompartmentId,
    path: &Path,
    bounded: bool,
    _label: &crate::platform::Locked,
) -> Result<Vec<u8>, crate::CptError> {
    crate::work::publication::ready(root, owner).map_err(crate::CptError::refused)?;
    let _capture = disclosure_lock(root, owner)?;
    check_disclosure(root, owner).map_err(crate::CptError::refused)?;
    let bytes = if bounded {
        cpt_client::files::read_at_most(crate::work::open_artifact(path)?, crate::filter::MAX_CONTENT as u64)
            .map_err(cpt_client::files::failed("read", path))?
    } else {
        crate::work::read_artifact(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?
    };
    check_disclosure(root, owner).map_err(crate::CptError::refused)?;
    Ok(bytes)
}
