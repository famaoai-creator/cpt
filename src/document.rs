//! `cpt document` write operations: a transformation of cpt-document (pure bytes in,
//! bytes out) inside the same judgement, audit and atomic-write rules a perception
//! write follows. The input's read is judged and logged, the output's write is judged,
//! tagged with the input's provenance and logged before any byte moves, and the file
//! appears whole (temporary sibling, then rename) — never partially written.

use crate::access::{judge, Access};
use crate::hook::{self, Who};
use crate::origin::{self, Origin, Source};
use serde_json::{json, Value};
use std::path::Path;

/// Largest input a document operation reads (must agree with cpt-document's cap).
const MAX_INPUT_BYTES: usize = cpt_document::ops::MAX_OP_INPUT_BYTES;

pub struct OpRequest<'a> {
    pub op: &'a str,
    pub inputs: &'a [&'a Path],
    pub output: &'a Path,
    pub force: bool,
}

/// What an operation needs written, beyond its bytes: the op-specific detail of the
/// receipt (pages, replacements, cells).
pub struct OpResult {
    pub bytes: Vec<u8>,
    pub detail: Value,
}

fn check_input(input: &Path, tool: &str, cwd: &Path, who: &Who) -> Result<(crate::locate::Resolved, crate::access::Decision, Vec<u8>), crate::CptError> {
    let (target, decision) = judge(who.session, Access::Read, input, cwd)?;
    hook::record(tool, who, Access::Read, &target, &decision, cwd)?;
    if !decision.allowed {
        return Err(crate::CptError::refused(decision.reason));
    }
    if who.session.is_some() && matches!(target.location, crate::locate::Location::Unmanaged) {
        return Err(format!("{} is outside the managed tree; a compartment's session reads only files in the tree", target.path.display()).into());
    }
    if !target.path.is_file() {
        return Err(format!("{} is not a file", target.path.display()).into());
    }
    let bytes = std::fs::read(&target.path).map_err(|e| format!("{}: {e}", target.path.display()))?;
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(format!("{} exceeds 256 MiB — too large for a document operation", target.path.display()).into());
    }
    Ok((target, decision, bytes))
}

/// Run `transform` as a governed document write operation. The transformation is pure:
/// it reads input bytes and produces output bytes, so a failure leaves nothing behind.
pub fn run_op<F>(request: &OpRequest, cwd: &Path, who: &Who, transform: F) -> Result<Value, crate::CptError>
where
    F: FnOnce(&[&[u8]]) -> Result<OpResult, String>,
{
    let tool = format!("cpt document {}", request.op);
    let mut inputs = Vec::new();
    let mut input_events = Vec::new();
    for input in request.inputs {
        let (target, decision, bytes) = check_input(input, &tool, cwd, who)?;
        input_events.push(json!({ "path": target.path, "sha256": crate::audit::sha256_hex(&bytes), "bytes": bytes.len() }));
        inputs.push((target, decision, bytes));
    }

    let (out_target, mut out_decision) = judge(who.session, Access::Write, request.output, cwd)?;
    if out_decision.allowed {
        let mut tags: Origin = Origin::default();
        for (target, decision, _) in &inputs {
            tags.extend(decision.origin.iter().cloned());
            if let (Some(a), Some(owner)) = (&decision.agreement, target.location.compartment()) {
                tags.insert(Source { agreement: a.clone(), owner: owner.clone() });
            }
        }
        if let (Some(key), Some(root)) = (who.run.or(who.claude_session), out_target.location.root()) {
            tags.extend(origin::of_session(root, key)?);
        }
        out_decision.origin = tags;
    }
    hook::record(&tool, who, Access::Write, &out_target, &out_decision, cwd)?;
    if !out_decision.allowed {
        return Err(crate::CptError::refused(out_decision.reason));
    }
    let out = out_target.path.clone();
    if out.exists() && !request.force {
        return Err(format!("{} already exists; pass --force to overwrite it", out.display()).into());
    }
    if out.extension().is_none() {
        return Err(format!("{} has no extension; name the output what it is (.pdf/.pptx/.docx/.xlsx)", out.display()).into());
    }

    let input_bytes: Vec<&[u8]> = inputs.iter().map(|(_, _, b)| b.as_slice()).collect();
    let result = transform(&input_bytes)?;
    if result.bytes.is_empty() {
        return Err("the transformation produced no bytes — nothing written".into());
    }

    if !out.parent().is_some_and(Path::is_dir) {
        return Err(format!("{}'s folder does not exist; make it first", out.display()).into());
    }
    // Appear whole: write a sibling temporary file, then rename over the target's
    // place. The pre-checked non-existence is checked once more at the last moment.
    let tmp = out.with_file_name(format!(".{}.cpt-tmp-{}", out.file_name().and_then(|n| n.to_str()).unwrap_or("out"), std::process::id()));
    std::fs::write(&tmp, &result.bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    if out.exists() && !request.force {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{} appeared while writing; nothing overwritten", out.display()).into());
    }
    if let Err(e) = std::fs::rename(&tmp, &out) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", out.display()).into());
    }

    let output_sha256 = crate::audit::sha256_hex(&result.bytes);
    if let Some(root) = out_target.location.root() {
        crate::audit::append(
            root,
            &json!({ "tool": tool, "access": "write", "event": "document-op", "op": request.op,
                "path": out, "compartment": out_target.location.compartment(), "inputs": input_events,
                "output_sha256": output_sha256, "bytes": result.bytes.len(), "detail": result.detail,
                "run": who.run, "session": who.session, "overwrite": request.force }),
        )?;
    }
    Ok(json!({
        "artifact": { "path": out, "sha256": output_sha256, "bytes": result.bytes.len(), "compartment": out_target.location.compartment() },
        "op": request.op,
        "inputs": input_events,
        "detail": result.detail,
    }))
}

/// Print an operation receipt in the schema consumers expect.
pub fn receipt(receipt: Value) -> Value {
    json!({ "schema": "cpt.document-op/1", "result": receipt })
}
/// A structured digest of one document: what it is, what it holds, whether the read
/// was complete. The read is judged and logged like any other.
pub fn digest(input: &Path, cwd: &Path, who: &Who) -> Result<Value, String> {
    let (target, _, bytes) = check_input(input, "cpt document digest", cwd, who)?;
    let read = cpt_document::read_path(&target.path)?;
    let document = &read.document;
    let headings: Vec<Value> = document
        .sections
        .iter()
        .filter_map(|s| s.title.as_ref().map(|t| json!({ "kind": s.kind, "index": s.index, "title": t, "hidden": s.hidden })))
        .collect();
    let mut kinds: serde_json::Map<String, Value> = serde_json::Map::new();
    for section in &document.sections {
        let count = kinds.entry(section.kind.clone()).or_insert_with(|| json!(0));
        *count = json!(count.as_u64().unwrap_or(0) + 1);
    }
    Ok(json!({
        "schema": "cpt.document-digest/1",
        "input": { "path": target.path, "sha256": crate::audit::sha256_hex(&bytes), "bytes": bytes.len(), "compartment": target.location.compartment() },
        "format": document.format,
        "title": document.title,
        "sections": kinds,
        "headings": headings,
        "tables": document.tables.len(),
        "images": document.images.len(),
        "ocr_segments": document.ocr.len(),
        "warnings": document.warnings,
        "truncated": document.truncated,
        "text": { "lines": read.markdown.lines().count(), "words": read.markdown.split_whitespace().count(), "chars": read.markdown.chars().count() },
    }))
}
/// A line in a diff hunk: what was removed (before) and added (after), grouped.
fn diff_hunks(before: &[&str], after: &[&str], max_hunks: usize) -> (usize, usize, Vec<Value>) {
    // LCS over lines; both sides capped by the caller. O(n*m) in the cap.
    let n = before.len();
    let m = after.len();
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if before[i] == after[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let (mut removed, mut added) = (0usize, 0usize);
    let mut hunks: Vec<Value> = Vec::new();
    let mut current: Option<(usize, usize, Vec<String>, Vec<String>)> = None;
    let mut gap = 0usize;
    let flush = |hunks: &mut Vec<Value>, cur: &mut Option<(usize, usize, Vec<String>, Vec<String>)>, max: usize| {
        if let Some((bs, as_, rem, add)) = cur.take() {
            if hunks.len() < max {
                hunks.push(json!({ "before_line": bs + 1, "after_line": as_ + 1, "removed": rem, "added": add }));
            }
        }
    };
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if before[i] == after[j] {
            gap += 1;
            if gap >= 3 {
                flush(&mut hunks, &mut current, max_hunks);
            }
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            let cur = current.get_or_insert((i, j, Vec::new(), Vec::new()));
            cur.2.push(before[i].to_string());
            removed += 1;
            gap = 0;
            i += 1;
        } else {
            let cur = current.get_or_insert((i, j, Vec::new(), Vec::new()));
            cur.3.push(after[j].to_string());
            added += 1;
            gap = 0;
            j += 1;
        }
    }
    while i < n {
        let cur = current.get_or_insert((i, j, Vec::new(), Vec::new()));
        cur.2.push(before[i].to_string());
        removed += 1;
        i += 1;
    }
    while j < m {
        let cur = current.get_or_insert((i, j, Vec::new(), Vec::new()));
        cur.3.push(after[j].to_string());
        added += 1;
        j += 1;
    }
    flush(&mut hunks, &mut current, max_hunks);
    (removed, added, hunks)
}

/// Compare two documents as cpt reads them: identity, structure and a line diff of
/// their canonical Markdown. Both reads are judged and logged.
pub fn diff(before: &Path, after: &Path, cwd: &Path, who: &Who) -> Result<Value, String> {
    let tool = "cpt document diff";
    let (before_target, _, before_bytes) = check_input(before, tool, cwd, who)?;
    let (after_target, _, after_bytes) = check_input(after, tool, cwd, who)?;
    let before_read = cpt_document::read_path(&before_target.path)?;
    let after_read = cpt_document::read_path(&after_target.path)?;

    const MAX_DIFF_LINES: usize = 2_000;
    let before_lines: Vec<&str> = before_read.markdown.lines().take(MAX_DIFF_LINES + 1).collect();
    let after_lines: Vec<&str> = after_read.markdown.lines().take(MAX_DIFF_LINES + 1).collect();
    let truncated = before_lines.len() > MAX_DIFF_LINES || after_lines.len() > MAX_DIFF_LINES;
    let before_lines = &before_lines[..before_lines.len().min(MAX_DIFF_LINES)];
    let after_lines = &after_lines[..after_lines.len().min(MAX_DIFF_LINES)];
    let (removed, added, hunks) = if before_lines.len() * after_lines.len() > 4_000_000 {
        // LCS is quadratic; huge inputs get counts only, no hunks.
        (usize::MAX, usize::MAX, Vec::new())
    } else {
        diff_hunks(before_lines, after_lines, 50)
    };
    let b = &before_read.document;
    let a = &after_read.document;
    Ok(json!({
        "schema": "cpt.document-diff/1",
        "before": { "path": before_target.path, "sha256": crate::audit::sha256_hex(&before_bytes), "compartment": before_target.location.compartment() },
        "after": { "path": after_target.path, "sha256": crate::audit::sha256_hex(&after_bytes), "compartment": after_target.location.compartment() },
        "identical": before_bytes == after_bytes,
        "format": { "before": b.format, "after": a.format, "same": b.format == a.format },
        "title": { "before": b.title, "after": a.title, "same": b.title == a.title },
        "counts": {
            "sections": [b.sections.len(), a.sections.len()],
            "tables": [b.tables.len(), a.tables.len()],
            "images": [b.images.len(), a.images.len()],
        },
        "text": {
            "lines": [before_lines.len(), after_lines.len()],
            "removed": if removed == usize::MAX { Value::Null } else { json!(removed) },
            "added": if added == usize::MAX { Value::Null } else { json!(added) },
            "hunks": hunks,
            "hunks_omitted": removed == usize::MAX,
            "truncated_input": truncated,
        },
    }))
}
/// Preflight a document as cpt reads it: deterministic checks over the canonical
/// form, output as `cpt.document-check/1`. Read-only; the input is a judged read.
pub fn check(file: &Path, cwd: &Path, who: &Who) -> Result<Value, String> {
    let (target, _, bytes) = check_input(file, "cpt document check", cwd, who)?;
    let read = cpt_document::read_path(&target.path)?;
    let findings = cpt_document::check_read(&read);
    let errors = findings.iter().filter(|f| f.severity == "error").count();
    let warnings = findings.iter().filter(|f| f.severity == "warning").count();
    Ok(json!({
        "schema": "cpt.document-check/1",
        "input": { "path": target.path, "sha256": crate::audit::sha256_hex(&bytes), "format": read.document.format },
        "ok": errors == 0 && warnings == 0,
        "counts": { "error": errors, "warning": warnings, "info": findings.iter().filter(|f| f.severity == "info").count() },
        "findings": findings,
        "reader_warnings": read.document.warnings,
    }))
}

