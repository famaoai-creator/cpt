//! Durable handoff from the SQLite transaction to the tree's audit log.
//! Only the current, authorized tree is ever a delivery destination.
use super::*;
use rusqlite::{params, OptionalExtension};

impl Sqlite {
    fn flush_events(&self, root: &Path, tree: &str) -> Result<(), String> {
        self.set(INTERNAL);
        let result = self.deliver(root, tree);
        self.set(READ_ONLY);
        result
    }

    fn deliver(&self, root: &Path, tree: &str) -> Result<(), String> {
        let _lock = crate::platform::lock_file(&self.delivery_lock)?;
        loop {
            let row = self
                .c
                .query_row("SELECT id,event,attempted FROM cpt_outbox WHERE tree=? ORDER BY rowid LIMIT 1", [tree], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?))
                })
                .optional()
                .map_err(sqlerr)?;
            let Some((id, text, attempted)) = row else { return Ok(()) };
            let event: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            // A crash after append but before DELETE leaves an ambiguous delivery.
            // Only this recovery path needs to search the retained log.
            if attempted {
                crate::audit::append_unless(root, &event, |v| v["tool"] == "cpt store" && v["delivery_id"] == id)?;
            } else {
                self.c.execute("UPDATE cpt_outbox SET attempted=1 WHERE id=?", [&id]).map_err(sqlerr)?;
                crate::audit::append(root, &event)?;
            }
            self.c.execute("DELETE FROM cpt_outbox WHERE id=?", [&id]).map_err(sqlerr)?;
        }
    }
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
    let mut db = open_sqlite(config, state, &r.ext, &r.scope)?;
    let tree = tree_identity(root)?;
    let pending = db.flush_events(root, &tree);
    if !write {
        let mut answer = call(&mut db, r)?;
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
        .atomic(|b| {
            if let Some(key) = &r.operation_id {
                let receipt =
                    b.c.query_row("SELECT digest,answer FROM cpt_receipts WHERE tree=? AND id=?", params![tree, key], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })
                    .optional()
                    .map_err(sqlerr)?;
                if let Some((old, answer)) = receipt {
                    if old != digest {
                        return Err("operation_id was already used for a different request".into());
                    }
                    return serde_json::from_str(&answer).map_err(|e| e.to_string());
                }
            }
            let mut answer = call_one(b, r)?;
            b.set(INTERNAL);
            if !(r.op == "migrate" && answer["applied"].as_array().is_some_and(Vec::is_empty)) {
                let event = audit_event(r, &answer, &id);
                b.c.execute("INSERT INTO cpt_outbox(tree,id,event) VALUES(?,?,?)", params![tree, id, event.to_string()]).map_err(sqlerr)?;
            }
            if let Some(key) = &r.operation_id {
                answer["operation_id"] = json!(key);
                b.c.execute("INSERT INTO cpt_receipts(tree,id,digest,answer) VALUES(?,?,?,?)", params![tree, key, digest, answer.to_string()])
                    .map_err(sqlerr)?;
            }
            Ok(answer)
        })
        .map_err(|e| if e.ends_with(REFUSED) { crate::CptError::refused(e) } else { e.into() })?;
    if let Err(e) = db.flush_events(root, &tree) {
        answer["audit_pending"] = json!(true);
        if r.op == "migrate" {
            answer["committed"] = json!(true);
        }
        eprintln!("cpt store: audit pending, the next call will retry delivery: {e}");
    }
    Ok(answer)
}
