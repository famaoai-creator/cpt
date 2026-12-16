//! Durable handoff from the SQLite transaction to the tree's audit log.
//! Only the current, authorized tree is ever a delivery destination.
use super::*;
use rusqlite::{params, OptionalExtension};

impl Durable for Sqlite {
    fn flush_events(&self, publish: &Publisher, tree: &str) -> Result<(), crate::CptError> {
        self.set(INTERNAL);
        let result = self.deliver(publish, tree);
        self.set(READ_ONLY);
        result
    }

    fn commit_recorded(&mut self, op: &mut RecordedOp<'_>) -> Result<Value, crate::CptError> {
        self.atomic(|b| op(b))
    }
}

impl Sqlite {
    fn deliver(&self, publish: &Publisher, tree: &str) -> Result<(), crate::CptError> {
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
            if !attempted {
                self.c.execute("UPDATE cpt_outbox SET attempted=1 WHERE id=?", [&id]).map_err(sqlerr)?;
            }
            publish(&event, &id, attempted)?;
            self.c.execute("DELETE FROM cpt_outbox WHERE id=?", [&id]).map_err(sqlerr)?;
        }
    }
}

impl ReceiptBatch for Batch<'_> {
    fn receipt(&self, tree: &str, key: &str) -> Result<Option<(String, String)>, crate::CptError> {
        self.set(INTERNAL);
        self.c
            .query_row("SELECT digest,answer FROM cpt_receipts WHERE tree=? AND id=?", params![tree, key], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .optional()
            .map_err(sqlerr)
    }
    fn enqueue(&self, tree: &str, id: &str, event: &Value) -> Result<(), crate::CptError> {
        self.set(INTERNAL);
        self.c.execute("INSERT INTO cpt_outbox(tree,id,event) VALUES(?,?,?)", params![tree, id, event.to_string()]).map_err(sqlerr)?;
        Ok(())
    }
    fn save(&self, tree: &str, key: &str, digest: &str, answer: &Value) -> Result<(), crate::CptError> {
        self.set(INTERNAL);
        self.c.execute("INSERT INTO cpt_receipts(tree,id,digest,answer) VALUES(?,?,?,?)", params![tree, key, digest, answer.to_string()]).map_err(sqlerr)?;
        Ok(())
    }
}
