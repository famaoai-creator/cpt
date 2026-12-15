//! Backend-independent retry, receipt and audit policy.
use super::*;
pub(super) type Publisher<'a> = dyn Fn(&Value, &str, bool) -> Result<(), String> + 'a;
pub(super) type RecordedOp<'a> = dyn FnMut(&mut dyn ReceiptBatch) -> Result<Value, String> + 'a;

/// All changes below share the same transaction as the user's statements.
pub(super) trait ReceiptBatch: Backend {
    fn receipt(&self, tree: &str, key: &str) -> Result<Option<(String, String)>, String>;
    fn enqueue(&self, tree: &str, id: &str, event: &Value) -> Result<(), String>;
    fn save(&self, tree: &str, key: &str, digest: &str, answer: &Value) -> Result<(), String>;
}
pub(super) trait Durable: Backend {
    fn flush_events(&self, publish: &Publisher, tree: &str) -> Result<(), String>;
    fn commit_recorded(&mut self, op: &mut RecordedOp<'_>) -> Result<Value, String>;
}
/// Run after grant, registration and scope checks. Replaying an operator request
/// with the same ID returns its original answer, even after a lost CLI response.
pub fn recorded(config: &Path, state: &Path, root: &Path, r: &Request) -> Result<Value, crate::CptError> {
    let write = writes(&r.op);
    if let Some(id) = &r.operation_id {
        if !write || r.grant.is_some() || id.is_empty() || id.len() > 128 || !id.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) {
            return Err(crate::CptError::usage("operation_id requires an operator write and 1-128 ASCII letters, digits, dots, underscores or hyphens"));
        }
    }

    let mut db = open_durable(config, state, &r.ext, &r.scope)?;
    let publish = |event: &Value, id: &str, attempted: bool| {
        if attempted {
            crate::audit::append_unless(root, event, |v| v["tool"] == "cpt store" && v["delivery_id"] == id)?;
        } else {
            crate::audit::append(root, event)?;
        }
        Ok(())
    };
    record_with(&mut *db, &publish, root, r)
}
fn record_with(db: &mut dyn Durable, publish: &Publisher, root: &Path, r: &Request) -> Result<Value, crate::CptError> {
    let write = writes(&r.op);
    let tree = tree_identity(root)?;
    let pending = db.flush_events(publish, &tree);
    if !write {
        let mut answer = call(db, r)?;
        if pending.is_err() {
            answer["audit_pending"] = json!(true);
        }
        return Ok(answer);
    }
    pending.map_err(|e| crate::CptError::audit_log(format!("earlier store audit pending, no new write attempted: {e}")))?;
    let digest = if r.operation_id.is_some() {
        let mut hash = cpt_client::Sha256::new();
        serde_json::to_writer(&mut hash, r).map_err(|e| e.to_string())?;
        hash.finish_hex()
    } else {
        String::new()
    };
    let id = cpt_client::random_hex(16)?;
    let mut answer = db
        .commit_recorded(&mut |b| {
            if let Some(key) = &r.operation_id {
                let receipt = b.receipt(&tree, key)?;
                if let Some((old, answer)) = receipt {
                    if old != digest {
                        return Err("operation_id was already used for a different request".into());
                    }
                    return serde_json::from_str(&answer).map_err(|e| e.to_string());
                }
            }
            let mut answer = call_one(b, r)?;

            if !(r.op == "migrate" && answer["applied"].as_array().is_some_and(Vec::is_empty)) {
                let event = audit_event(r, &answer, &id);
                b.enqueue(&tree, &id, &event)?;
            }
            if let Some(key) = &r.operation_id {
                answer["operation_id"] = json!(key);
                b.save(&tree, key, &digest, &answer)?;
            }
            Ok(answer)
        })
        .map_err(|e| if e.ends_with(REFUSED) { crate::CptError::refused(e) } else { e.into() })?;
    if let Err(e) = db.flush_events(publish, &tree) {
        answer["audit_pending"] = json!(true);
        if r.op == "migrate" {
            answer["committed"] = json!(true);
        }
        eprintln!("cpt store: audit pending, the next call will retry delivery: {e}");
    }
    Ok(answer)
}
