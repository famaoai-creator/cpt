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

pub use cpt_document::command::{OpRequest, OpResult};

struct CheckedInput {
    target: crate::locate::Resolved,
    decision: crate::access::Decision,
    bytes: Vec<u8>,
    id: Option<(u64, u64)>,
}

fn check_input(input: &Path, tool: &str, cwd: &Path, who: &Who) -> Result<CheckedInput, crate::CptError> {
    let (target, decision) = judge(who.session, Access::Read, input, cwd)?;
    hook::record(tool, who, Access::Read, &target, &decision, cwd)?;
    if !decision.allowed {
        return Err(crate::CptError::refused(decision.reason));
    }
    if who.session.is_some() && matches!(target.location, crate::locate::Location::Unmanaged) {
        return Err(format!("{} is outside the managed tree; a compartment's session reads only files in the tree", target.path.display()).into());
    }
    let io_error = |e: std::io::Error| format!("{}: {e}", target.path.display());
    let too_large = || format!("{} exceeds 256 MiB — too large for a document operation", target.path.display());
    let file = crate::platform::open_in_place(&target.path).map_err(io_error)?;
    let meta = file.metadata().map_err(io_error)?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", target.path.display()).into());
    }
    let id = crate::platform::file_id(&meta);
    let size = meta.len();
    if size > MAX_INPUT_BYTES as u64 {
        return Err(too_large().into());
    }
    // The file can grow after metadata was checked.
    let bytes = cpt_client::files::read_at_most(file, MAX_INPUT_BYTES as u64).map_err(|e| {
        if cpt_client::files::too_large(&e).is_some() {
            too_large()
        } else {
            io_error(e)
        }
    })?;
    Ok(CheckedInput { target, decision, bytes, id })
}

fn verify_unchanged(path: &Path, expected_id: Option<(u64, u64)>, expected_hash: &str) -> Result<(), String> {
    let f = crate::platform::open_in_place(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = f.metadata().map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() || crate::platform::file_id(&meta) != expected_id || cpt_client::sha256_file(path)? != expected_hash {
        return Err(format!("{} changed while it was read; refused", path.display()));
    }
    Ok(())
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
        let checked = check_input(input, &tool, cwd, who)?;
        input_events.push(json!({ "path": checked.target.path, "sha256": crate::audit::sha256_hex(&checked.bytes), "bytes": checked.bytes.len() }));
        inputs.push((checked.target, checked.decision, checked.bytes));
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
        if let (Some(key), Some(root)) = (who.run.or(who.agent_session), out_target.location.root()) {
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
    // Appear whole, and make the last non-existence check the same filesystem step as
    // publishing: another writer cannot slip between them.
    let written = if request.force { cpt_client::files::replace(&out, &result.bytes) } else { cpt_client::files::create_new(&out, &result.bytes) };
    if let Err(e) = written {
        if !request.force && e.kind() == std::io::ErrorKind::AlreadyExists {
            return Err(format!("{} appeared while writing; nothing overwritten", out.display()).into());
        }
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
    let checked = check_input(input, "cpt document digest", cwd, who)?;
    let sha256 = crate::audit::sha256_hex(&checked.bytes);
    let size = checked.bytes.len();
    drop(checked.bytes);
    let read = cpt_document::read_path(&checked.target.path)?;
    verify_unchanged(&checked.target.path, checked.id, &sha256)?;
    let mut result = cpt_document::summary::digest(&read);
    result["schema"] = json!("cpt.document-digest/1");
    result["input"] = json!({ "path": checked.target.path, "sha256": sha256, "bytes": size, "compartment": checked.target.location.compartment() });
    Ok(result)
}

/// Compare two documents as cpt reads them: identity, structure and a line diff of
/// their canonical Markdown. Both reads are judged and logged.
pub fn diff(before: &Path, after: &Path, cwd: &Path, who: &Who) -> Result<Value, String> {
    let tool = "cpt document diff";
    let before_in = check_input(before, tool, cwd, who)?;
    let after_in = check_input(after, tool, cwd, who)?;
    let identical = before_in.bytes == after_in.bytes;
    let before_hash = crate::audit::sha256_hex(&before_in.bytes);
    let after_hash = if identical { before_hash.clone() } else { crate::audit::sha256_hex(&after_in.bytes) };
    drop((before_in.bytes, after_in.bytes));

    let before_read = cpt_document::read_path(&before_in.target.path)?;
    verify_unchanged(&before_in.target.path, before_in.id, &before_hash)?;
    let after_read = cpt_document::read_path(&after_in.target.path)?;
    verify_unchanged(&after_in.target.path, after_in.id, &after_hash)?;
    let mut result = cpt_document::compare_reads(&before_read, &after_read);
    result["schema"] = json!("cpt.document-diff/1");
    result["before"] = json!({ "path": before_in.target.path, "sha256": before_hash, "compartment": before_in.target.location.compartment() });
    result["after"] = json!({ "path": after_in.target.path, "sha256": after_hash, "compartment": after_in.target.location.compartment() });
    result["identical"] = json!(identical);
    Ok(result)
}

/// Preflight a document as cpt reads it: deterministic checks over the canonical
/// form and over the file's own bytes, output as `cpt.document-check/1`. Read-only;
/// the input is a judged read, and the bytes checked are the bytes hashed.
pub fn check(file: &Path, cwd: &Path, who: &Who) -> Result<Value, String> {
    let checked = check_input(file, "cpt document check", cwd, who)?;
    let sha256 = crate::audit::sha256_hex(&checked.bytes);
    let read = cpt_document::read_path(&checked.target.path)?;
    verify_unchanged(&checked.target.path, checked.id, &sha256)?;
    // The package checks read the bytes that were hashed, not the file again.
    let mut result = cpt_document::summary::check_with_bytes(&read, &checked.bytes).map_err(|e| format!("{}: {e}", checked.target.path.display()))?;
    result["schema"] = json!("cpt.document-check/1");
    result["input"] = json!({ "path": checked.target.path, "sha256": sha256, "format": read.document.format });
    Ok(result)
}
