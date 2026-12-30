//! Persistence for `cpt-resume` inside `cpt store` (extension `resume`).
//!
//! Stores only wait definitions, IDs, hashes, relative paths, statuses, and
//! bounded metadata — never raw Queue answers, drop contents, or model outputs.

use crate::model::{ContinueAction, DispatchResult, TriggerSummary, WaitRecord, WaitStatus, WaitTrigger};
use cpt_client::{Db, Kv, Sql, Statement, Store};
use serde_json::{json, Value};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// SQLite and PostgreSQL compatible SQL (`?N` -> `$N`, strips `WITHOUT ROWID`).
fn sql(text: &str) -> Sql {
    Sql::numbered(text)
}

fn st(text: &str, params: Vec<Value>) -> Statement {
    params.into_iter().fold(Statement::new(sql(text)), Statement::param)
}

/// Schema migrations (append-only; never alter an existing version).
pub fn migrations() -> Vec<(i64, Sql)> {
    vec![
        (
            1,
            sql("CREATE TABLE waits (
            id TEXT PRIMARY KEY,
            compartment TEXT NOT NULL,
            managed_root TEXT NOT NULL,
            dedup_key TEXT NOT NULL,
            trigger_json TEXT NOT NULL,
            action_json TEXT NOT NULL,
            status TEXT NOT NULL,
            note TEXT,
            created_unix BIGINT NOT NULL,
            updated_unix BIGINT NOT NULL,
            dispatch_ref TEXT,
            trigger_summary_json TEXT,
            result_json TEXT,
            blocked_reason TEXT,
            cancel_reason TEXT,
            retired_refs_json TEXT NOT NULL
        ) WITHOUT ROWID;"),
        ),
        (
            2,
            sql("ALTER TABLE waits ADD COLUMN expires_unix BIGINT;
        CREATE INDEX idx_waits_comp_status ON waits (compartment, status);
        CREATE INDEX idx_waits_dedup ON waits (compartment, managed_root, dedup_key);"),
        ),
    ]
}

pub fn migrate(db: &dyn Db) -> Result<(), cpt_client::Error> {
    db.migrate(&migrations())?;
    Ok(())
}

/// Lease store abstraction so unit tests can exercise race/expiry paths in memory.
pub trait LeaseStore {
    fn lease_get(&self, key: &str) -> Result<Kv, cpt_client::Error>;
    fn lease_cas(&self, key: &str, value: &Value, version: i64) -> Result<Option<i64>, cpt_client::Error>;
}

impl LeaseStore for Store {
    fn lease_get(&self, key: &str) -> Result<Kv, cpt_client::Error> {
        self.get(key)
    }

    fn lease_cas(&self, key: &str, value: &Value, version: i64) -> Result<Option<i64>, cpt_client::Error> {
        self.cas(key, value, version)
    }
}

pub fn lease_key(wait_id: &str) -> String {
    format!("resume-lease:{wait_id}")
}

pub fn lease_is_live(entry: &Kv, now_unix: i64) -> bool {
    entry.value.as_ref().is_some_and(|v| v["until"].as_i64().is_none_or(|until| until > now_unix))
}

fn parse_row(row: &Value) -> Result<WaitRecord, String> {
    let trigger: WaitTrigger =
        serde_json::from_str(row["trigger_json"].as_str().ok_or("missing trigger_json")?).map_err(|e| format!("bad trigger_json: {e}"))?;
    let action: ContinueAction =
        serde_json::from_str(row["action_json"].as_str().ok_or("missing action_json")?).map_err(|e| format!("bad action_json: {e}"))?;
    let status = WaitStatus::parse(row["status"].as_str().ok_or("missing status")?)?;
    let trigger_summary: Option<TriggerSummary> =
        row["trigger_summary_json"].as_str().map(serde_json::from_str).transpose().map_err(|e| format!("bad trigger_summary_json: {e}"))?;
    let result: Option<DispatchResult> = row["result_json"].as_str().map(serde_json::from_str).transpose().map_err(|e| format!("bad result_json: {e}"))?;
    let retired_refs: Vec<String> =
        serde_json::from_str(row["retired_refs_json"].as_str().ok_or("missing retired_refs_json")?).map_err(|e| format!("bad retired_refs_json: {e}"))?;
    Ok(WaitRecord {
        id: row["id"].as_str().ok_or("missing id")?.to_owned(),
        compartment: row["compartment"].as_str().ok_or("missing compartment")?.to_owned(),
        managed_root: row["managed_root"].as_str().ok_or("missing managed_root")?.to_owned(),
        trigger,
        action,
        status,
        note: row["note"].as_str().map(str::to_owned),
        created_unix: row["created_unix"].as_i64().ok_or("missing created_unix")?,
        updated_unix: row["updated_unix"].as_i64().ok_or("missing updated_unix")?,
        expires_unix: row.get("expires_unix").and_then(Value::as_i64),
        dispatch_ref: row["dispatch_ref"].as_str().map(str::to_owned),
        trigger_summary,
        result,
        blocked_reason: row["blocked_reason"].as_str().map(str::to_owned),
        cancel_reason: row["cancel_reason"].as_str().map(str::to_owned),
        retired_refs,
    })
}

pub fn count_active_waits(db: &dyn Db, compartment: &str) -> Result<usize, String> {
    let rows = db
        .query(sql("SELECT count(*) AS n FROM waits WHERE compartment=?1 AND status IN ('waiting','dispatching','blocked')"), &[json!(compartment)])
        .map_err(|e| e.to_string())?;
    let n = rows.first().and_then(|r| r["n"].as_u64()).unwrap_or(0);
    Ok(usize::try_from(n).unwrap_or(usize::MAX))
}

pub fn find_active_duplicate(db: &dyn Db, compartment: &str, managed_root: &str, dedup_key: &str) -> Result<Option<WaitRecord>, String> {
    let rows = db
        .query(
            sql("SELECT * FROM waits WHERE compartment=?1 AND managed_root=?2 AND dedup_key=?3 AND status IN ('waiting','dispatching','blocked') ORDER BY created_unix DESC LIMIT 1"),
            &[json!(compartment), json!(managed_root), json!(dedup_key)],
        )
        .map_err(|e| e.to_string())?;
    rows.first().map(parse_row).transpose()
}

pub fn insert_wait(db: &dyn Db, rec: &WaitRecord) -> Result<(), String> {
    let trigger_json = serde_json::to_string(&rec.trigger).map_err(|e| e.to_string())?;
    let action_json = serde_json::to_string(&rec.action).map_err(|e| e.to_string())?;
    let retired_refs_json = serde_json::to_string(&rec.retired_refs).map_err(|e| e.to_string())?;
    let t = db
        .tx(&[st(
            "INSERT INTO waits (id, compartment, managed_root, dedup_key, trigger_json, action_json, status, note, created_unix, updated_unix, expires_unix, dispatch_ref, trigger_summary_json, result_json, blocked_reason, cancel_reason, retired_refs_json)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
            vec![
                json!(rec.id),
                json!(rec.compartment),
                json!(rec.managed_root),
                json!(rec.trigger.dedup_key()),
                json!(trigger_json),
                json!(action_json),
                json!(rec.status.as_str()),
                json!(rec.note),
                json!(rec.created_unix),
                json!(rec.updated_unix),
                json!(rec.expires_unix),
                json!(rec.dispatch_ref),
                json!(rec.trigger_summary.as_ref().map(serde_json::to_string).transpose().map_err(|e| e.to_string())?),
                json!(rec.result.as_ref().map(serde_json::to_string).transpose().map_err(|e| e.to_string())?),
                json!(rec.blocked_reason),
                json!(rec.cancel_reason),
                json!(retired_refs_json),
            ],
        )
        .changed(1)])
        .map_err(|e| e.to_string())?;
    if !t.committed {
        return Err(format!("could not insert wait {}", rec.id));
    }
    Ok(())
}

pub fn get_wait(db: &dyn Db, id: &str) -> Result<Option<WaitRecord>, String> {
    let rows = db.query(sql("SELECT * FROM waits WHERE id=?1"), &[json!(id)]).map_err(|e| e.to_string())?;
    rows.first().map(parse_row).transpose()
}

pub fn list_waits(db: &dyn Db, compartment: &str, status: Option<WaitStatus>) -> Result<Vec<WaitRecord>, String> {
    let rows = match status {
        Some(s) => db
            .query(sql("SELECT * FROM waits WHERE compartment=?1 AND status=?2 ORDER BY created_unix ASC, id ASC"), &[json!(compartment), json!(s.as_str())])
            .map_err(|e| e.to_string())?,
        None => {
            db.query(sql("SELECT * FROM waits WHERE compartment=?1 ORDER BY created_unix ASC, id ASC"), &[json!(compartment)]).map_err(|e| e.to_string())?
        }
    };
    rows.iter().map(parse_row).collect()
}

/// Held lease guard returned when a wait is claimed for dispatch.
/// Renews the lease in a background heartbeat thread and stops cleanly on `Drop`.
pub struct ClaimedLease<L: LeaseStore + Clone + Send + 'static> {
    store: L,
    key: String,
    state: Arc<(Mutex<Option<i64>>, Condvar)>,
    heartbeat: Option<JoinHandle<()>>,
}

impl<L: LeaseStore + Clone + Send + 'static> Drop for ClaimedLease<L> {
    fn drop(&mut self) {
        let last = {
            let (lock, cvar) = &*self.state;
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            let ver = guard.take();
            cvar.notify_all();
            ver
        };
        if let Some(handle) = self.heartbeat.take() {
            let _ = handle.join();
        }
        if let Some(ver) = last {
            let _ = self.store.lease_cas(&self.key, &json!({"pid": std::process::id(), "until": 0}), ver);
        }
    }
}

/// Atomically claim a `waiting` record for dispatch using BOTH a CAS lease and
/// a transactional `waiting -> dispatching` update with `.changed(1)`.
pub fn claim_for_dispatch<L: LeaseStore + Clone + Send + 'static>(
    lease_store: &L,
    db: &dyn Db,
    wait_id: &str,
    dispatch_ref: &str,
    summary: &TriggerSummary,
    now_unix: i64,
    lease_seconds: u64,
) -> Result<Option<ClaimedLease<L>>, String> {
    let key = lease_key(wait_id);
    let current = lease_store.lease_get(&key).map_err(|e| e.to_string())?;
    if lease_is_live(&current, now_unix) {
        return Ok(None);
    }
    let lease_i64 = i64::try_from(lease_seconds).unwrap_or(3600);
    let until = now_unix.saturating_add(lease_i64);
    let Some(version) = lease_store.lease_cas(&key, &json!({"pid": std::process::id(), "until": until}), current.version).map_err(|e| e.to_string())? else {
        return Ok(None);
    };

    let state = Arc::new((Mutex::new(Some(version)), Condvar::new()));
    let summary_json = serde_json::to_string(summary).map_err(|e| e.to_string())?;
    let t = match db.tx(&[st(
        "UPDATE waits SET status='dispatching', dispatch_ref=?1, trigger_summary_json=?2, updated_unix=?3 WHERE id=?4 AND status='waiting'",
        vec![json!(dispatch_ref), json!(summary_json), json!(now_unix), json!(wait_id)],
    )
    .changed(1)])
    {
        Ok(t) => t,
        Err(e) => {
            let _ = lease_store.lease_cas(&key, &json!({"pid": std::process::id(), "until": 0}), version);
            return Err(e.to_string());
        }
    };
    if !t.committed {
        let _ = lease_store.lease_cas(&key, &json!({"pid": std::process::id(), "until": 0}), version);
        return Ok(None);
    }

    // Spawn heartbeat only after the DB transition commits so failed claims spawn no thread.
    let interval = Duration::from_secs((lease_seconds / 2).max(1));
    let bg_store = lease_store.clone();
    let bg_key = key.clone();
    let bg_state = Arc::clone(&state);
    let heartbeat = std::thread::spawn(move || {
        let (lock, cvar) = &*bg_state;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        while let Some(last) = *guard {
            let (next_guard, _) = match cvar.wait_timeout(guard, interval) {
                Ok(res) => res,
                Err(e) => e.into_inner(),
            };
            guard = next_guard;
            if guard.is_none() {
                break;
            }
            let next_until = cpt_client::now_unix().saturating_add(lease_i64);
            match bg_store.lease_cas(&bg_key, &json!({"pid": std::process::id(), "until": next_until}), last) {
                Ok(Some(updated)) => *guard = Some(updated),
                _ => break,
            }
        }
    });

    Ok(Some(ClaimedLease { store: lease_store.clone(), key, state, heartbeat: Some(heartbeat) }))
}

pub fn finish_dispatch(db: &dyn Db, wait_id: &str, dispatch_ref: &str, status: WaitStatus, result: &DispatchResult, now_unix: i64) -> Result<(), String> {
    let result_json = serde_json::to_string(result).map_err(|e| e.to_string())?;
    let t = db
        .tx(&[st(
            "UPDATE waits SET status=?1, result_json=?2, updated_unix=?3 WHERE id=?4 AND status='dispatching' AND dispatch_ref=?5",
            vec![json!(status.as_str()), json!(result_json), json!(now_unix), json!(wait_id), json!(dispatch_ref)],
        )
        .changed(1)])
        .map_err(|e| e.to_string())?;
    if !t.committed {
        return Err(format!("wait {wait_id} changed during dispatch completion"));
    }
    Ok(())
}

pub fn mark_blocked(db: &dyn Db, wait_id: &str, reason: &str, summary: Option<&TriggerSummary>, now_unix: i64) -> Result<bool, String> {
    let summary_json = summary.map(serde_json::to_string).transpose().map_err(|e| e.to_string())?;
    let t = db
        .tx(&[st(
            "UPDATE waits SET status='blocked', blocked_reason=?1, trigger_summary_json=COALESCE(?2, trigger_summary_json), updated_unix=?3 WHERE id=?4 AND status='waiting'",
            vec![json!(reason), json!(summary_json), json!(now_unix), json!(wait_id)],
        )
        .changed(1)])
        .map_err(|e| e.to_string())?;
    Ok(t.committed)
}

pub fn mark_cancelled(db: &dyn Db, wait_id: &str, reason: &str, now_unix: i64) -> Result<bool, String> {
    let t = db
        .tx(&[st(
            "UPDATE waits SET status='cancelled', cancel_reason=?1, updated_unix=?2 WHERE id=?3 AND status IN ('waiting','blocked','failed')",
            vec![json!(reason), json!(now_unix), json!(wait_id)],
        )
        .changed(1)])
        .map_err(|e| e.to_string())?;
    Ok(t.committed)
}

/// Reset a `dispatching`, `failed`, or `blocked` wait back to `waiting`, archiving its prior `dispatch_ref`.
/// If a partial `OpenWork` result already recorded `opened_work` + `opened_sha256`, preserve those two
/// fields so the next dispatch resumes that Work instead of opening a duplicate.
pub fn reset_for_retry(db: &dyn Db, rec: &WaitRecord, now_unix: i64) -> Result<(), String> {
    let mut retired = rec.retired_refs.clone();
    if let Some(old_ref) = &rec.dispatch_ref {
        retired.push(old_ref.clone());
    }
    let retired_json = serde_json::to_string(&retired).map_err(|e| e.to_string())?;
    let kept_result_json = rec.result.as_ref().and_then(|r| match (&r.opened_work, &r.opened_sha256) {
        (Some(id), Some(sha)) => Some(DispatchResult { opened_work: Some(id.clone()), opened_sha256: Some(sha.clone()), run_id: None, error: None }),
        _ => None,
    });
    let kept_result_json = kept_result_json.as_ref().map(serde_json::to_string).transpose().map_err(|e| e.to_string())?;
    let expected = rec.dispatch_ref.as_deref().unwrap_or("");
    let t = db
        .tx(&[st(
            "UPDATE waits SET status='waiting', dispatch_ref=NULL, blocked_reason=NULL, result_json=?1, retired_refs_json=?2, updated_unix=?3
             WHERE id=?4 AND status IN ('dispatching','failed','blocked') AND COALESCE(dispatch_ref, '')=?5",
            vec![json!(kept_result_json), json!(retired_json), json!(now_unix), json!(rec.id), json!(expected)],
        )
        .changed(1)])
        .map_err(|e| e.to_string())?;
    if !t.committed {
        return Err(format!("wait {} changed before retry could complete", rec.id));
    }
    Ok(())
}
