//! One pending publication per compartment. Writers take the Work lock then
//! the label lock. Readers can refuse on the marker without taking either.
//! The Work event is the commit record, including after a process restart.
use super::*;
use std::fs;

#[derive(Serialize, Deserialize)]
struct Pending {
    work: String,
    opening: String,
    retract: bool,
    // Only new allocations may be removed during recovery.
    files: BTreeMap<PathBuf, String>,
}

const LIMIT: u64 = 8 << 20;

fn marker(root: &Path, c: &CompartmentId) -> PathBuf {
    root.join(audit::AUDIT_DIR).join("acceptance").join(format!("{c}.pending"))
}

fn read(root: &Path, c: &CompartmentId) -> Result<Option<Pending>, String> {
    let path = marker(root, c);
    let bytes = match cpt_client::files::read_file_at_most(&path, LIMIT) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        other => other.map_err(cpt_client::files::failed("read", &path))?,
    };
    serde_json::from_slice(&bytes).map(Some).map_err(|_| format!("invalid pending publication for {c}"))
}

impl Pending {
    fn save(&self, p: &Place) -> Result<(), String> {
        let path = marker(&p.root, &p.compartment);
        let bytes = serde_json::to_vec(self).map_err(|e| format!("cannot encode publication plan: {e}"))?;
        if bytes.len() as u64 > LIMIT {
            return Err("publication plan too large".into());
        }
        cpt_client::files::create_new_private(&path, &bytes).map_err(cpt_client::files::failed("write", &path))
    }

    fn blocked(&self) -> String {
        let action = if self.retract { "retraction" } else { "verdict" };
        format!("publication pending for {}: retry its {action} before using results", self.work)
    }
}

pub(crate) fn ready(root: &Path, c: &CompartmentId) -> Result<(), String> {
    if let Some(tx) = read(root, c)? {
        // A crash can leave the marker after the commit. A reader must not
        // have to issue a second verdict to see an already committed result.
        let accepted = crate::index::load(root)?.work_acceptance_seq(c.as_str(), &tx.work)?.is_some();
        if accepted == tx.retract {
            return Err(tx.blocked());
        }
    }
    Ok(())
}

fn clear(p: &Place) -> Result<(), String> {
    let path = marker(&p.root, &p.compartment);
    fs::remove_file(&path).map_err(cpt_client::files::failed("clear", &path))
}

// Called only under the label lock. Never undo a committed verdict, even
// if append returned an error after the log write. Never remove reused files.
fn recover(p: &Place, resume: Option<&str>) -> Result<bool, String> {
    let Some(tx) = read(&p.root, &p.compartment)? else { return Ok(false) };
    let w = get(p, &tx.work)?;
    if w.opened_sha256 != tx.opening {
        return Err(tx.blocked());
    }
    if tx.retract && w.status == Status::Accepted {
        if resume == Some(tx.work.as_str()) {
            return Ok(true);
        }
        return Err(tx.blocked());
    }
    if !tx.retract && w.status != Status::Accepted {
        for (path, expected) in &tx.files {
            if !path.starts_with(p.dir.join(crate::life::OUT)) || path.components().any(|v| matches!(v, std::path::Component::ParentDir)) {
                return Err(tx.blocked());
            }
            if path.try_exists().map_err(|_| tx.blocked())? {
                if fingerprint_artifact(path)?.0 != *expected {
                    return Err(tx.blocked());
                }
                fs::remove_file(path).map_err(cpt_client::files::failed("roll back", path))?;
            }
        }
    }
    clear(p)?;
    Ok(false)
}

pub(super) fn start_retract(p: &Place, w: &Work) -> Result<(), String> {
    if recover(p, Some(&w.id))? {
        return Ok(());
    }
    Pending { work: w.id.clone(), opening: w.opened_sha256.clone(), retract: true, files: BTreeMap::new() }.save(p)
}

pub(super) fn finish(p: &Place) {
    // The audit event committed. A stale marker is harmless and the next
    // writer cleans it under the lock. Do not report the verdict as failed.
    let _ = clear(p);
}

pub(super) fn verdict(p: &Place, w: &Work, v: Verdict, by: &str, mut row: Value) -> Result<Vec<PathBuf>, String> {
    let _label = crate::label::lock(&p.root, p.compartment.as_str())?;
    recover(p, None)?;
    let mut files = BTreeMap::new();
    let mut out = Vec::new();
    let mut plan = Vec::new();
    if v == Verdict::Accept {
        for (i, c) in w.criteria.iter().enumerate() {
            let Criterion::Artifact(src) = c else { continue };
            let sha = w.evidence.get(&i).and_then(|e| e.sha256.as_ref()).ok_or("missing artifact evidence")?;
            let Some(base) = crate::life::output_path(&p.dir, src)? else {
                if fingerprint_artifact(src)?.0 != *sha {
                    return Err("existing output changed since review".into());
                }
                out.push(src.clone());
                continue;
            };
            let (dest, new) = crate::life::version_for(&base, sha, &files)?;
            if new {
                files.insert(dest.clone(), sha.clone());
            }
            plan.push((src, dest.clone(), sha, new));
            out.push(dest);
        }
    }
    // A planned file cannot also be a parent directory of another result.
    for path in files.keys() {
        if path.ancestors().skip(1).any(|dir| files.contains_key(dir)) {
            return Err(format!("conflicting output paths at {}", path.display()));
        }
    }
    row["out"] = json!(out);
    if plan.is_empty() {
        append(&p.root, &p.compartment, &w.id, "verdict", by, row)?;
        return Ok(out);
    }
    Pending { work: w.id.clone(), opening: w.opened_sha256.clone(), retract: false, files }.save(p)?;
    let result = (|| -> Result<(), String> {
        for (src, dest, sha, new) in plan {
            crate::life::publish(p, src, &dest, sha, new, by)?;
        }
        append(&p.root, &p.compartment, &w.id, "verdict", by, row)
    })();
    if let Err(err) = result {
        recover(p, None).map_err(|e| format!("{err}; recovery pending: {e}"))?;
        return Err(err);
    }
    finish(p);
    Ok(out)
}
