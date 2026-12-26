//! The ledger: the decisions, what was notified of each fact, and the
//! notifications of the last day, in `cpt store`. A compartment's decisions
//! and facts stay in its own scope; the operator's scope holds only opaque
//! ids and times, so the daily limit counts across compartments.
//!
//! Two ticks may run at once. A fact is written only as it was read (`rev`),
//! together with its decision, and a place under the daily limit is taken in
//! one transaction, so neither tick undoes what the other recorded.

use crate::candidate::Decision;
use crate::judge::FactState;
use cpt_client::{Db, Error, Sql, Statement};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const DAY: i64 = 86_400;
/// How long decisions are kept.
pub const KEEP_DECISIONS: i64 = 30 * DAY;
/// How long a fact is kept after it was last judged. Longer than the longest
/// renotify interval, so forgetting one never notifies it early.
const KEEP_FACTS: i64 = 90 * DAY;
/// Keys asked for in one query.
const CHUNK: usize = 500;

fn sql(text: &str) -> Sql {
    Sql::numbered(text)
}

pub fn steps() -> Vec<(i64, Sql)> {
    vec![(
        1,
        Sql::same(
            "CREATE TABLE fact (key TEXT PRIMARY KEY, rev BIGINT NOT NULL, last_notified_at BIGINT, notify_count BIGINT NOT NULL, updated_at BIGINT NOT NULL);
             CREATE TABLE decision (id TEXT PRIMARY KEY, at BIGINT NOT NULL, sent_id TEXT, value TEXT NOT NULL);
             CREATE INDEX decision_at ON decision (at);
             CREATE TABLE sent (id TEXT PRIMARY KEY, at BIGINT NOT NULL);",
        ),
    )]
}

/// The id of the notification that follows `count` earlier ones of a fact. It
/// says nothing of the fact, and is the same when a tick that stopped half way
/// is run again, so that one notification never takes two places.
pub fn sent_id(fact_key: &str, count: u32) -> String {
    cpt_client::sha256_hex(format!("{fact_key}\n{count}"))
}

pub fn facts(db: &dyn Db, keys: &[&str]) -> Result<BTreeMap<String, FactState>, Error> {
    let mut out = BTreeMap::new();
    for keys in keys.chunks(CHUNK) {
        let places: Vec<String> = (1..=keys.len()).map(|i| format!("?{i}")).collect();
        let text = format!("SELECT key, rev, last_notified_at, notify_count FROM fact WHERE key IN ({})", places.join(", "));
        let params: Vec<Value> = keys.iter().map(|k| json!(k)).collect();
        for r in db.query(sql(&text), &params)? {
            let fact = FactState {
                last_notified_at_unix: r["last_notified_at"].as_i64(),
                notify_count: r["notify_count"].as_u64().unwrap_or(0) as u32,
                rev: r["rev"].as_i64().unwrap_or(0),
            };
            out.insert(r["key"].as_str().unwrap_or_default().to_owned(), fact);
        }
    }
    Ok(out)
}

fn ids(rows: Vec<Value>) -> BTreeSet<String> {
    rows.iter().filter_map(|r| r["id"].as_str().map(str::to_owned)).collect()
}

/// The notifications of the last 24 hours that count toward the daily limit,
/// from the operator's scope.
pub fn sent(operator: &dyn Db, now: i64) -> Result<BTreeSet<String>, Error> {
    Ok(ids(operator.query(sql("SELECT id FROM sent WHERE at > ?1"), &[json!(now - DAY)])?))
}

/// The same from one compartment's decisions, without the operator's scope.
pub fn sent_of_compartment(db: &dyn Db, now: i64) -> Result<BTreeSet<String>, Error> {
    Ok(ids(db.query(sql("SELECT DISTINCT sent_id AS id FROM decision WHERE sent_id IS NOT NULL AND at > ?1"), &[json!(now - DAY)])?))
}

/// Take a place under the daily limit for notification `id`: false when the
/// last 24 hours have none left.
pub fn reserve(operator: &dyn Db, id: &str, limit: u32, now: i64) -> Result<bool, Error> {
    let tx = operator.tx(&[
        Statement::new(sql("DELETE FROM sent WHERE at < ?1")).param(now.min(cpt_client::now_unix()) - 2 * DAY),
        Statement::new(sql("INSERT INTO sent (id, at) SELECT ?1, ?2 WHERE (SELECT COUNT(*) FROM sent WHERE at > ?3 AND id <> ?1) < ?4 \
             ON CONFLICT (id) DO UPDATE SET at = excluded.at"))
        .param(id)
        .param(now)
        .param(now - DAY)
        .param(limit)
        .changed(1),
    ])?;
    Ok(tx.committed)
}

/// Record one compartment's decisions with the facts they were made from, all
/// or none. False when a fact changed since it was read: nothing was recorded.
pub fn record(db: &dyn Db, decided: &[(&Decision, &FactState)], now: i64) -> Result<bool, Error> {
    let mut statements = Vec::new();
    for (d, fact) in decided {
        let notified = d.verdict == crate::Verdict::Notify;
        let last = if notified { Some(now) } else { fact.last_notified_at_unix };
        let count = fact.notify_count + u32::from(notified);
        let write = if fact.rev == 0 {
            sql("INSERT INTO fact (key, rev, last_notified_at, notify_count, updated_at) VALUES (?1, ?2 + 1, ?3, ?4, ?5) ON CONFLICT (key) DO NOTHING")
        } else {
            sql("UPDATE fact SET rev = rev + 1, last_notified_at = ?3, notify_count = ?4, updated_at = ?5 WHERE key = ?1 AND rev = ?2")
        };
        statements.push(Statement::new(write).param(d.fact_key.as_str()).param(fact.rev).param(json!(last)).param(count).param(now).changed(1));
        let counted = (notified && !d.urgent).then(|| sent_id(&d.fact_key, fact.notify_count));
        let value = serde_json::to_string(d).map_err(|e| e.to_string())?;
        statements.push(
            Statement::new(sql("INSERT INTO decision (id, at, sent_id, value) VALUES (?1, ?2, ?3, ?4)"))
                .param(format!("{}:{}", d.candidate_id, fact.rev + 1))
                .param(now)
                .param(json!(counted))
                .param(value),
        );
    }
    // A test time (`--now`) ahead of the clock forgets nothing early.
    let clock = now.min(cpt_client::now_unix());
    statements.push(Statement::new(sql("DELETE FROM decision WHERE at < ?1")).param(clock - KEEP_DECISIONS));
    statements.push(Statement::new(sql("DELETE FROM fact WHERE updated_at < ?1")).param(clock - KEEP_FACTS));
    Ok(db.tx(&statements)?.committed)
}

/// The newest `limit` decisions, newest first.
pub fn newest(db: &dyn Db, limit: usize) -> Result<Vec<Value>, Error> {
    let rows = db.query(sql("SELECT value FROM decision ORDER BY at DESC, id LIMIT ?1"), &[json!(limit)])?;
    rows.iter().map(|r| serde_json::from_str(r["value"].as_str().unwrap_or_default()).map_err(|e| Error::from(format!("a recorded decision: {e}")))).collect()
}
