//! How long a compartment's things are kept: `[keep]` in its label, written by the person.
//!
//! ```toml
//! [keep]
//! inbox = "90d"     # files in its drop sources (and what channels landed there), once taken
//! sent = "30d"      # envelopes sent or withdrawn
//! queue = "30d"     # answered and closed questions of the compartment (default 30d)
//! threads = "14d"   # conversed threads, read no more after this long quiet (default 14d)
//! ```
//!
//! Each removal is a line in the audit log (what, its hash, by the label). The log itself
//! is kept as the person's tree-wide `prune` rule says; nothing here removes a line of it.
//! Nothing is removed that was not taken yet: an inbox file no poll has read stays.

use crate::label::{CompartmentId, Label};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keep {
    #[serde(default)]
    pub inbox: Option<String>,
    #[serde(default)]
    pub sent: Option<String>,
    #[serde(default)]
    pub queue: Option<String>,
    #[serde(default)]
    pub threads: Option<String>,
}

/// The checks of `[keep]` (called by `Label::parse`).
pub fn check(l: &Label) -> Result<(), String> {
    let Some(k) = &l.keep else { return Ok(()) };
    for (name, v) in [("inbox", &k.inbox), ("sent", &k.sent), ("queue", &k.queue), ("threads", &k.threads)] {
        if let Some(v) = v {
            let secs = crate::intake::duration(v).map_err(|e| format!("keep.{name}: {e}"))?;
            if secs < 86_400 {
                return Err(format!("keep.{name}: at least a day (1d)"));
            }
        }
    }
    Ok(())
}

fn secs(v: &Option<String>) -> Option<i64> {
    v.as_deref().and_then(|v| crate::intake::duration(v).ok())
}

/// How long a compartment keeps its answered questions, and its quiet threads.
pub fn queue_secs(l: &Label) -> i64 {
    l.keep.as_ref().and_then(|k| secs(&k.queue)).unwrap_or(crate::queue::KEEP_DAYS * 86_400)
}

pub fn thread_secs(l: &Label) -> i64 {
    l.keep.as_ref().and_then(|k| secs(&k.threads)).unwrap_or(crate::channel::THREAD_DAYS * 86_400)
}

fn removed(root: &Path, c: &CompartmentId, what: &str, path: &Path, bytes: &[u8]) -> Result<(), String> {
    crate::audit::append(
        root,
        &json!({ "tool": "cpt keep", "access": "delete", "allowed": true, "event": "expired", "compartment": c, "what": what,
                 "path": path, "content_sha256": crate::audit::sha256_hex(bytes), "by": format!("label:{c} [keep]") }),
    )
    .map(|_| ())
    .map_err(String::from)
}

/// Remove what each compartment's label no longer keeps. Returns what was removed.
pub fn apply(root: &Path, state: &Path, now: i64) -> Result<Vec<Value>, String> {
    let compartments = crate::intake::compartments(root)?;
    apply_in(root, state, now, &compartments)
}

/// [`apply`], using compartments the caller already found. Only what the ledgers and files
/// say now is removed; the list decides nowhere to look, never what may be removed.
pub fn apply_in(root: &Path, state: &Path, now: i64, compartments: &[crate::intake::Compartment]) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    // `[keep]` removes files, so the label that permits removal is read again here.
    for co in crate::intake::active_now(root, compartments) {
        let Some(k) = &co.label.keep else { continue };
        if let Some(limit) = secs(&k.inbox) {
            for (name, src) in &co.label.intake {
                if src.kind != crate::intake::Kind::Drop {
                    continue;
                }
                let folder = co.dir.join(crate::life::INBOX).join(name);
                let ledger = crate::intake::Ledger::load(state, &co.id, name)?;
                let Ok(rd) = fs::read_dir(&folder) else { continue };
                for e in rd.flatten() {
                    let p = e.path();
                    let Ok(m) = fs::symlink_metadata(&p) else { continue };
                    let age = m.modified().ok().and_then(|t| t.elapsed().ok()).map_or(0, |d| d.as_secs() as i64);
                    if !m.is_file() || age < limit {
                        continue;
                    }
                    let rel = e.file_name().to_string_lossy().into_owned();
                    let Ok(bytes) = fs::read(&p) else { continue };
                    // Only what a poll has taken, as it is now.
                    if ledger.seen_hash(&rel) != Some(crate::audit::sha256_hex(&bytes).as_str()) {
                        continue;
                    }
                    // Never expire a drop file waiting for classification, dispatch, or filter release.
                    if crate::classify::is_pending(root, state, &co.id, name, &rel)? {
                        continue;
                    }
                    removed(root, &co.id, "inbox", &p, &bytes)?;
                    fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                    out.push(json!({ "compartment": co.id, "inbox": p }));
                }
            }
        }
        if let Some(limit) = secs(&k.sent) {
            for id in crate::channel::expire(state, &co.id, now - limit)? {
                let p = crate::channel::envelope_path(&co.dir, &id);
                if let Ok(bytes) = fs::read(&p) {
                    removed(root, &co.id, "envelope", &p, &bytes)?;
                    let _ = fs::remove_file(&p);
                }
                out.push(json!({ "compartment": co.id, "envelope": id }));
            }
        }
    }
    Ok(out)
}
