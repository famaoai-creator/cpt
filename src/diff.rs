//! Writes no hook sees: a shell command (`cat > x <<EOF`, a script, a build) writes files
//! without passing a file tool. To tag them anyway, cpt keeps a snapshot of the
//! compartment's folder for each session (size, modification time and SHA-256 of every
//! file) and compares it after every shell command, at the session's end, and when an
//! aborted session is found. Every file that appeared or changed takes the tags of what
//! the session had read by then.
//!
//! It errs toward tagging: a file changed at the same moment by someone else (another
//! session, or a person) takes this session's tags too. Only a person's `cpt release`
//! clears tags.

use crate::audit;
use crate::label::{CompartmentId, LABEL_FILE};
use crate::origin;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    size: u64,
    mtime_ns: u128,
    sha256: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    files: BTreeMap<PathBuf, Entry>,
}

fn file_of(state_dir: &Path, run: &str) -> Result<PathBuf, String> {
    let safe = crate::name::id_ok(run);
    if !safe {
        return Err(format!("unexpected run id {run:?}"));
    }
    Ok(state_dir.join("snapshots").join(format!("{run}.json")))
}

/// Every regular file under `dir`, except labels, symlinks and the folders in `skip`
/// (compartments nested inside). Hashes are reused from `old` when size and time match.
fn take(dir: &Path, skip: &[PathBuf], old: &Snapshot, strict: bool) -> Result<Snapshot, String> {
    let mut files = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let entries = match fs::read_dir(&d) {
            Ok(entries) => entries,
            Err(e) if strict => return Err(format!("cannot settle {}: {e}", d.display())),
            Err(_) => continue,
        };
        for entry in entries {
            let e = match entry {
                Ok(e) => e,
                Err(e) if strict => return Err(format!("cannot settle {}: {e}", d.display())),
                Err(_) => continue,
            };
            let p = e.path();
            let meta = match fs::symlink_metadata(&p) {
                Ok(meta) => meta,
                Err(e) if strict => return Err(format!("cannot settle {}: {e}", p.display())),
                Err(_) => continue,
            };
            if meta.is_dir() {
                // (The audit log's `.cpt` is at the root, never in a compartment: a folder
                // of that name here is the session's like any other.)
                if !skip.iter().any(|s| s == &p) {
                    stack.push(p);
                }
                continue;
            }
            if !meta.is_file() || e.file_name() == LABEL_FILE {
                continue;
            }
            let size = meta.len();
            let mtime_ns = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
            let sha256 = match old.files.get(&p) {
                Some(o) if !strict && o.size == size && o.mtime_ns == mtime_ns => o.sha256.clone(),
                _ => match fs::read(&p) {
                    Ok(b) => audit::sha256_hex(&b),
                    Err(e) if strict => return Err(format!("cannot settle {}: {e}", p.display())),
                    Err(_) => continue,
                },
            };
            files.insert(p, Entry { size, mtime_ns, sha256 });
        }
    }
    Ok(Snapshot { files })
}

fn nested(root: &Path, dir: &Path) -> Result<Vec<PathBuf>, String> {
    Ok(crate::run::compartments(root)?.into_iter().map(|(_, d)| d).filter(|d| d != dir && d.starts_with(dir)).collect())
}

fn save(path: &Path, s: &Snapshot) -> Result<(), String> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).map_err(|e| format!("cannot create {}: {e}", p.display()))?;
    }
    // Whole or not at all: a snapshot cut short would fail every later look.
    cpt_client::files::replace(path, &serde_json::to_vec(s).map_err(|e| e.to_string())?).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// One look at a launch's snapshot at a time (shell commands of one launch end together:
/// its subagents share it).
fn hold(state_dir: &Path, run: &str) -> Result<fs::File, String> {
    let dir = state_dir.join("snapshots");
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let f = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(format!("{run}.lock")))
        .map_err(|e| format!("cannot lock the snapshot: {e}"))?;
    f.lock().map_err(|e| format!("cannot lock the snapshot: {e}"))?;
    Ok(f)
}

/// Take the starting snapshot of session `run` over `dir`, unless it already has one.
pub fn baseline(root: &Path, state_dir: &Path, run: &str, dir: &Path) -> Result<(), String> {
    let path = file_of(state_dir, run)?;
    let _held = hold(state_dir, run)?;
    if path.exists() {
        return Ok(());
    }
    save(&path, &take(dir, &nested(root, dir)?, &Snapshot::default(), false)?)
}

/// Compare `dir` with session `run`'s snapshot; tag every file that appeared or changed
/// with what the session has read (recorded as a write by `tool`). Keeps the new snapshot,
/// or with `last` removes it. Returns the files tagged. Without a snapshot, starts one.
pub fn settle(root: &Path, state_dir: &Path, run: &str, compartment: &CompartmentId, dir: &Path, tool: &str, last: bool) -> Result<Vec<PathBuf>, String> {
    let path = file_of(state_dir, run)?;
    let held = hold(state_dir, run)?;
    let foreign = origin::foreign(root, compartment, run)?;
    let old: Snapshot = match fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("bad snapshot {}: {e}", path.display()))?,
        Err(e) if foreign => return Err(format!("cannot settle session {run}: restore {}: {e}", path.display())),
        Err(_) if last => return Ok(Vec::new()),
        Err(_) => {
            drop(held);
            return baseline(root, state_dir, run, dir).map(|_| Vec::new());
        }
    };
    let now = take(dir, &nested(root, dir)?, &old, foreign && last)?;
    let changed: Vec<PathBuf> = now.files.iter().filter(|(p, e)| old.files.get(*p).is_none_or(|o| o.sha256 != e.sha256)).map(|(p, _)| p.clone()).collect();
    let tags = origin::of_session(root, run)?;
    // A file whose content was in a tagged file before (`cp`, `mv`, `cat a > b`) keeps that
    // file's tags, whatever the session read: a shell read is seen by no hook.
    let mut by_content: BTreeMap<&str, Vec<&PathBuf>> = BTreeMap::new();
    for (p, e) in &old.files {
        by_content.entry(e.sha256.as_str()).or_default().push(p);
    }
    // One line per set of tags, naming every file that takes it: a build that writes
    // thousands of files adds a line, not thousands.
    let mut groups: BTreeMap<String, (origin::Origin, Vec<serde_json::Value>, Vec<PathBuf>)> = BTreeMap::new();
    // What the earlier files of one content carry, and which of them: looked up once for each
    // content. A build leaves thousands of empty or equal files, and asking for each pair of
    // a new and an earlier one would ask millions of times. (A changed file is never among
    // the earlier files of its new content: it held another, or was not there.)
    let mut earlier: BTreeMap<&str, (origin::Origin, Vec<PathBuf>)> = BTreeMap::new();
    for p in changed {
        let sha = &now.files[&p].sha256;
        if !earlier.contains_key(sha.as_str()) {
            let (mut had, mut from) = (origin::Origin::new(), Vec::new());
            for src in by_content.get(sha.as_str()).into_iter().flatten() {
                let o = origin::of_path(root, src)?;
                if !o.is_empty() {
                    from.push((*src).clone());
                    had.extend(o);
                }
            }
            earlier.insert(sha.as_str(), (had, from));
        }
        let (had, from) = &earlier[sha.as_str()];
        let mut carried = tags.clone();
        carried.extend(had.iter().cloned());
        if carried.is_empty() {
            continue;
        }
        let key = serde_json::to_string(&carried).map_err(|e| e.to_string())?;
        let g = groups.entry(key).or_insert_with(|| (carried, Vec::new(), Vec::new()));
        let mut f = json!({ "path": p, "sha256": sha });
        if !from.is_empty() {
            f["same_content_as"] = json!(from);
        }
        g.1.push(f);
        g.2.push(p);
    }
    let mut tagged = Vec::new();
    for (_, (carried, files, paths)) in groups {
        audit::append(
            root,
            &json!({ "tool": tool, "access": "write", "allowed": true, "files": files, "compartment": compartment,
                     "run": run, "session": compartment, "derived_from": carried, "seen_by": "snapshot" }),
        )?;
        tagged.extend(paths);
    }
    // Retain the baseline through the end event so a crash can retry settlement.
    // life::tidy removes it with the other ended session files.
    if last && !foreign {
        let _ = fs::remove_file(&path);
    } else {
        save(&path, &now)?;
    }
    Ok(tagged)
}

/// [`settle`] for a session known only by its run id: finds its compartment's folder.
pub fn settle_run(root: &Path, state_dir: &Path, run: &str, compartment: &CompartmentId, tool: &str, last: bool) -> Result<Vec<PathBuf>, String> {
    let Some((_, dir)) = crate::run::compartments(root)?.into_iter().find(|(c, _)| c == compartment) else {
        if origin::foreign(root, compartment, run)? {
            return Err(format!("cannot settle session {run}: missing compartment {compartment}"));
        }
        return Ok(Vec::new());
    };
    settle(root, state_dir, run, compartment, &dir, tool, last)
}
