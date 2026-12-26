//! Bounded literal search for sessions and scoped external clients.
//! Permits own compartment, `common`, or an active one-way agreement while
//! tracking origin tags for every searched scope and matched file.
use super::Server;
use crate::{access, audit, locate, origin, platform};
use cpt_core::pattern::Pattern;
use serde_json::json;
use std::path::Path;

const FILE_BYTES: u64 = 1 << 20;
const SCAN_BYTES: usize = 24 << 20;
const ENTRIES: usize = 4096;
const HITS: usize = 40;
const MAX_GLOB_BYTES: usize = 128;

#[derive(Default, Clone, Copy)]
pub(super) struct Options<'a> {
    pub ignore_case: bool,
    pub glob: Option<&'a str>,
}

impl Server {
    pub(super) fn search(&self, path: &str, query: &str, opts: Options<'_>) -> Result<String, String> {
        let me = self.me()?;
        let run = self.run.as_deref().ok_or("search requires a recorded launch")?;
        let root = self.root()?;
        let (text, _) = search_in(&root, &self.cwd, me, Some(run), None, path, query, opts)?;
        Ok(text)
    }
}

/// Bounded literal search within `me`'s visible files (own compartment, `common`, or an
/// active one-way agreement). Returns the JSON result string together with all origin tags
/// gathered from the searched scope and matching files so an external caller can enforce
/// egress rules before returning any matches.
#[allow(clippy::too_many_arguments)]
pub(super) fn search_in(
    root: &Path,
    cwd: &Path,
    me: &crate::label::CompartmentId,
    run: Option<&str>,
    grant: Option<&str>,
    path: &str,
    query: &str,
    opts: Options<'_>,
) -> Result<(String, origin::Origin), String> {
    if query.trim().is_empty() || query.len() > 256 || query.contains(['\r', '\n']) {
        return Err("give one nonblank literal of at most 256 bytes".into());
    }
    let glob = match opts.glob {
        None => None,
        Some(g) => {
            if !crate::name::line_ok(g, MAX_GLOB_BYTES) {
                return Err(format!("glob must be one nonblank line of at most {MAX_GLOB_BYTES} bytes without control characters"));
            }
            Some(Pattern::parse(g).map_err(|e| format!("invalid glob {g:?}: {e}"))?)
        }
    };
    let needle = if opts.ignore_case { query.to_lowercase() } else { query.to_owned() };
    let (top, decision) = access::judge(Some(me), cpt_adapter::Access::Read, Path::new(path), cwd)?;
    let same_root = |p: &locate::Resolved| p.location.root() == Some(root);
    let top_compartment = top.location.compartment().cloned();
    let is_own = same_root(&top) && top_compartment.as_ref() == Some(me);
    let is_common = same_root(&top) && top_compartment.as_ref().is_some_and(crate::label::CompartmentId::is_common);
    let is_agreed = same_root(&top) && decision.agreement.is_some();
    let visible = |p: &locate::Resolved| {
        matches!(&p.location, locate::Location::Compartment { label_dir, .. }
            if p.path.strip_prefix(label_dir).is_ok_and(|rel| rel.iter().all(|part| !part.to_string_lossy().starts_with('.'))))
    };
    let allowed = decision.allowed && top.path.exists() && visible(&top) && (is_own || is_common || is_agreed);
    // Like a shell read, conservatively carry the scope's origins even for a negative result.
    let mut tags = decision.origin;
    if let (Some(agreement), Some(owner)) = (&decision.agreement, &top_compartment) {
        tags.insert(origin::Source { owner: owner.clone(), agreement: agreement.clone() });
    }
    tags.retain(|s| &s.owner != me);
    let record = |tags: &origin::Origin| {
        let mut event = json!({
            "tool":"cpt search", "access":"read", "path":top.path, "session":me, "compartment":me,
            "run":run, "allowed":allowed, "derived_from":tags,
            "reason": if allowed {"literal search within readable scope"} else {"search requires a readable path in own compartment, common, or an active agreement"}
        });
        if let Some(g) = grant {
            event["grant"] = json!(g);
        }
        audit::append(root, &event)
    };
    if !allowed {
        record(&origin::Origin::new())?;
        return Err("search requires a visible path in your own compartment, common, or an active agreement".into());
    }
    let expected_agreement = decision.agreement.clone();
    let mut cache = if is_own { None } else { Some(access::JudgeCache::load(root)?) };
    let mut pending = vec![top.path.clone()];
    let mut hits = Vec::new();
    let mut result_bytes = 0;
    let mut remaining = ENTRIES;
    let mut bytes = 0;
    let mut skipped = 0;
    let mut truncated = false;
    let same_scope = |v: &locate::Resolved| same_root(v) && v.location.compartment() == top_compartment.as_ref();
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
            let ok = match &mut cache {
                None => locate::locate(&p, cwd).is_ok_and(|v| v.path == p && same_scope(&v) && visible(&v)),
                Some(c) => c
                    .judge(Some(me), cpt_adapter::Access::Read, &p, cwd)
                    .is_ok_and(|(v, d)| v.path == p && same_scope(&v) && visible(&v) && d.allowed && d.agreement == expected_agreement),
            };
            if !ok {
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
        let rel = if p == top.path {
            p.file_name().unwrap_or_default().to_string_lossy().into_owned()
        } else {
            p.strip_prefix(&top.path).unwrap_or(&p).to_string_lossy().into_owned()
        };
        if let Some(pat) = glob {
            let fname = p.file_name().unwrap_or_default().to_string_lossy();
            if !pat.matches(&rel) && !pat.matches(&fname) {
                continue;
            }
        }
        if let Some(c) = &mut cache {
            let ok = c
                .judge(Some(me), cpt_adapter::Access::Read, &p, cwd)
                .is_ok_and(|(v, d)| v.path == p && same_scope(&v) && visible(&v) && d.allowed && d.agreement == expected_agreement);
            if !ok {
                skipped += 1;
                continue;
            }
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
            let snippet = if opts.ignore_case {
                let lower = line.to_lowercase();
                let Some(pos) = lower.find(&needle) else { continue };
                if lower.len() == line.len() && line.is_char_boundary(pos) {
                    let start = line[..pos].char_indices().rev().nth(79).map_or(0, |(i, _)| i);
                    line[start..].chars().take(360).collect::<String>()
                } else {
                    line.chars().take(360).collect::<String>()
                }
            } else {
                let Some(pos) = line.find(&needle) else { continue };
                let start = line[..pos].char_indices().rev().nth(79).map_or(0, |(i, _)| i);
                line[start..].chars().take(360).collect::<String>()
            };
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
            tags.retain(|s| &s.owner != me);
        }
        if hits.len() >= HITS || result_bytes > 16 * 1024 {
            break;
        }
    }
    record(&tags)?;
    Ok((json!({"matches":hits,"truncated":truncated,"skipped":skipped}).to_string(), tags))
}
