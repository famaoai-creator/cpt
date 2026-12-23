//! Bounded literal search for sessions without a shell. Only the calling compartment,
//! never a grant, common knowledge from a different compartment, or an unmanaged path.
use super::Server;
use crate::{access, audit, locate, origin, platform};
use serde_json::json;
use std::path::Path;

const FILE_BYTES: u64 = 1 << 20;
const SCAN_BYTES: usize = 24 << 20;
const ENTRIES: usize = 4096;
const HITS: usize = 40;

impl Server {
    pub(super) fn search(&self, path: &str, query: &str) -> Result<String, String> {
        let me = self.me()?;
        let run = self.run.as_deref().ok_or("search requires a recorded launch")?;
        let root = self.root()?;
        let (text, _) = search_in(&root, &self.cwd, me, Some(run), None, path, query)?;
        Ok(text)
    }
}

/// Bounded literal search within `me`'s own visible files. Returns the JSON result string
/// together with all origin tags gathered from the searched scope and matching files so an
/// external caller can enforce egress rules before returning any matches.
pub(super) fn search_in(
    root: &Path,
    cwd: &Path,
    me: &crate::label::CompartmentId,
    run: Option<&str>,
    grant: Option<&str>,
    path: &str,
    query: &str,
) -> Result<(String, origin::Origin), String> {
    if query.trim().is_empty() || query.len() > 256 || query.contains(['\r', '\n']) {
        return Err("give one nonblank literal of at most 256 bytes".into());
    }
    let (top, decision) = access::judge(Some(me), cpt_adapter::Access::Read, Path::new(path), cwd)?;
    let own = |p: &locate::Resolved| p.location.root() == Some(root) && p.location.compartment() == Some(me);
    let allowed = decision.allowed
        && own(&top)
        && top.path.exists()
        && matches!(&top.location, locate::Location::Compartment { label_dir, .. }
        if top.path.strip_prefix(label_dir).is_ok_and(|rel| rel.iter().all(|part| !part.to_string_lossy().starts_with('.'))));
    // Like a shell read, conservatively carry the scope's origins even for a negative result.
    let mut tags = decision.origin;
    tags.retain(|s| &s.owner != me);
    let record = |tags: &origin::Origin| {
        let mut event = json!({
            "tool":"cpt search", "access":"read", "path":top.path, "session":me, "compartment":me,
            "run":run, "allowed":allowed, "derived_from":tags,
            "reason": if allowed {"literal search within own compartment"} else {"search requires an own visible path"}
        });
        if let Some(g) = grant {
            event["grant"] = json!(g);
        }
        audit::append(root, &event)
    };
    if !allowed {
        record(&origin::Origin::new())?;
        return Err("search requires a visible path in your own compartment".into());
    }
    let mut pending = vec![top.path.clone()];
    let mut hits = Vec::new();
    let mut result_bytes = 0;
    let mut remaining = ENTRIES;
    let mut bytes = 0;
    let mut skipped = 0;
    let mut truncated = false;
    while let Some(p) = pending.pop() {
        // Reject changed paths, links and nested compartments, even for a directory.
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            skipped += 1;
            continue;
        };
        if meta.is_symlink() {
            skipped += 1;
            continue;
        }
        if meta.is_dir() {
            // Verify each folder (`top.path` and subdirs, which could be nested compartments).
            if !locate::locate(&p, cwd).is_ok_and(|v| v.path == p && own(&v)) {
                skipped += 1;
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&p) else {
                skipped += 1;
                continue;
            };
            let start = pending.len();
            for item in entries {
                if remaining == 0 {
                    truncated = true;
                    break;
                }
                remaining -= 1;
                let Ok(entry) = item else {
                    skipped += 1;
                    continue;
                };
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !name.starts_with('.') && !matches!(&*name, "target" | "node_modules" | "__pycache__") {
                    pending.push(entry.path());
                }
            }
            pending[start..].sort_unstable_by(|a, b| b.cmp(a));
            continue;
        }
        if !meta.is_file() || meta.len() > FILE_BYTES {
            skipped += 1;
            continue;
        }
        if bytes >= SCAN_BYTES || meta.len() > (SCAN_BYTES - bytes) as u64 {
            truncated = true;
            break;
        }
        let Ok(file) = platform::open_in_place(&p) else {
            skipped += 1;
            continue;
        };
        let read = if file.metadata().is_ok_and(|m| m.is_file()) { Some(cpt_client::files::read_at_most(file, FILE_BYTES)) } else { None };
        let buf = match read {
            Some(Ok(buf)) => buf,
            // What was read of it still counts against the search's budget.
            Some(Err(e)) if cpt_client::files::too_large(&e).is_some() => {
                bytes += FILE_BYTES as usize + 1;
                skipped += 1;
                continue;
            }
            _ => {
                skipped += 1;
                continue;
            }
        };
        bytes += buf.len();
        if buf.contains(&0) {
            skipped += 1;
            continue;
        }
        let Ok(text) = std::str::from_utf8(&buf) else {
            skipped += 1;
            continue;
        };
        let before = hits.len();
        for (i, line) in text.lines().enumerate() {
            let Some(pos) = line.find(query) else { continue };
            let start = line[..pos].char_indices().rev().nth(79).map_or(0, |(i, _)| i);
            let snippet: String = line[start..].chars().take(360).collect();
            let rel =
                if p == top.path { p.file_name().unwrap_or_default().to_string_lossy() } else { p.strip_prefix(&top.path).unwrap_or(&p).to_string_lossy() };
            let hit = json!({"path":rel,"line":i+1,"text":snippet});
            result_bytes += hit.to_string().len();
            if result_bytes > 16 * 1024 {
                truncated = true;
                break;
            }
            hits.push(hit);
            if hits.len() >= HITS {
                truncated = true;
                break;
            }
        }
        if hits.len() != before {
            tags.extend(origin::of_content(root, &p, &audit::sha256_hex(&buf))?);
        }
        if hits.len() >= HITS || result_bytes > 16 * 1024 {
            break;
        }
    }
    record(&tags)?;
    Ok((json!({"matches":hits,"truncated":truncated,"skipped":skipped}).to_string(), tags))
}
