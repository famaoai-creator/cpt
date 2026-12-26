//! The ledger: the decisions, what was notified of each fact, and the
//! notifications of the last day, in `cpt store`. A compartment's decisions
//! and facts stay in its own scope; the operator's scope holds only opaque
//! ids and times, so the daily limit counts across compartments.
//!
//! Two ticks may run at once. A fact is written only as it was read (`rev`),
//! together with its decision, and a place under the daily limit is taken in
//! one transaction, so neither tick undoes what the other recorded.

use crate::candidate::{Candidate, Decision, Verdict};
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
    vec![
        (
            1,
            Sql::same(
                "CREATE TABLE fact (key TEXT PRIMARY KEY, rev BIGINT NOT NULL, last_notified_at BIGINT, notify_count BIGINT NOT NULL, updated_at BIGINT NOT NULL);
                 CREATE TABLE decision (id TEXT PRIMARY KEY, at BIGINT NOT NULL, sent_id TEXT, value TEXT NOT NULL);
                 CREATE INDEX decision_at ON decision (at);
                 CREATE TABLE sent (id TEXT PRIMARY KEY, at BIGINT NOT NULL);",
            ),
        ),
        (
            2,
            Sql::same(
                "CREATE TABLE delivery (id TEXT PRIMARY KEY, fact_key TEXT NOT NULL, kind TEXT NOT NULL, state TEXT NOT NULL,
                    candidate TEXT NOT NULL, decision TEXT NOT NULL, channel TEXT, destination TEXT, envelope TEXT,
                    attempts BIGINT NOT NULL, due_at BIGINT NOT NULL, next_attempt_at BIGINT NOT NULL, claim_until BIGINT,
                    last_error TEXT, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL);
                 CREATE INDEX delivery_open ON delivery (state, due_at);",
            ),
        ),
    ]
}

/// The id of the notification that follows `count` earlier ones of a fact. It
/// says nothing of the fact, and is the same when a tick that stopped half way
/// is run again, so that one notification never takes two places.
pub fn sent_id(fact_key: &str, count: u32) -> String {
    cpt_client::sha256_hex(format!("{fact_key}\n{count}"))
}

/// The id of a fact's place in the digest due at `due_at`: the same while
/// ticks repeat before that time, so the fact is queued once for it.
pub fn batch_id(fact_key: &str, due_at: i64) -> String {
    cpt_client::sha256_hex(format!("{fact_key}\nbatch\n{due_at}"))
}

/// What a live decision queues at the outlet, recorded in the same
/// transaction as the decision itself: a tick that stops between judging
/// and queueing loses neither.
pub struct DeliverySeed<'a> {
    pub id: String,
    pub candidate: &'a Candidate,
}

/// One queued or finished handing of a notification to `cpt send`.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivery {
    pub id: String,
    pub fact_key: String,
    /// `notify` (its own envelope) or `batch` (a place in a digest).
    pub kind: String,
    /// queued | composing | waiting | delivered | closed | failed |
    /// refused | expired | superseded
    pub state: String,
    pub candidate: Candidate,
    pub decision: Decision,
    pub channel: Option<String>,
    pub destination: Option<String>,
    pub envelope: Option<String>,
    pub attempts: u32,
    pub due_at: i64,
    pub next_attempt_at: i64,
    pub claim_until: Option<i64>,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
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

/// Record one compartment's decisions with the facts they were made from and
/// the deliveries they queue, all or none. False when a fact changed since
/// it was read: nothing was recorded.
pub fn record(db: &dyn Db, decided: &[(&Decision, &FactState, Option<&DeliverySeed>)], now: i64) -> Result<bool, Error> {
    let mut statements = Vec::new();
    for (d, fact, seed) in decided {
        let notified = d.verdict == Verdict::Notify;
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
                .param(value.clone()),
        );
        if let Some(seed) = seed {
            let due = if d.verdict == Verdict::Batch { d.next_review_at_unix.unwrap_or(now) } else { now };
            let candidate = serde_json::to_string(seed.candidate).map_err(|e| e.to_string())?;
            statements.push(
                Statement::new(sql(
                    "INSERT INTO delivery (id, fact_key, kind, state, candidate, decision, attempts, due_at, next_attempt_at, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, 'queued', ?4, ?5, 0, ?6, ?6, ?7, ?7) ON CONFLICT (id) DO NOTHING",
                ))
                .param(seed.id.as_str())
                .param(d.fact_key.as_str())
                .param(d.verdict.as_str())
                .param(candidate)
                .param(value)
                .param(due)
                .param(now),
            );
        }
    }
    // A test time (`--now`) ahead of the clock forgets nothing early.
    let clock = now.min(cpt_client::now_unix());
    statements.push(Statement::new(sql("DELETE FROM decision WHERE at < ?1")).param(clock - KEEP_DECISIONS));
    statements.push(Statement::new(sql("DELETE FROM fact WHERE updated_at < ?1")).param(clock - KEEP_FACTS));
    statements.push(
        Statement::new(sql("DELETE FROM delivery WHERE state IN ('delivered', 'closed', 'failed', 'refused', 'expired', 'superseded') AND updated_at < ?1"))
            .param(clock - KEEP_DECISIONS),
    );
    Ok(db.tx(&statements)?.committed)
}

/// The newest `limit` decisions, newest first.
pub fn newest(db: &dyn Db, limit: usize) -> Result<Vec<Value>, Error> {
    let rows = db.query(sql("SELECT value FROM decision ORDER BY at DESC, id LIMIT ?1"), &[json!(limit)])?;
    rows.iter().map(|r| serde_json::from_str(r["value"].as_str().unwrap_or_default()).map_err(|e| Error::from(format!("a recorded decision: {e}")))).collect()
}

fn delivery_of(r: &Value) -> Result<Delivery, Error> {
    fn parse<T: serde::de::DeserializeOwned>(r: &Value, key: &str) -> Result<T, Error> {
        serde_json::from_str(r[key].as_str().unwrap_or_default()).map_err(|e| Error::from(format!("a recorded delivery: {e}")))
    }
    Ok(Delivery {
        id: r["id"].as_str().unwrap_or_default().to_owned(),
        fact_key: r["fact_key"].as_str().unwrap_or_default().to_owned(),
        kind: r["kind"].as_str().unwrap_or_default().to_owned(),
        state: r["state"].as_str().unwrap_or_default().to_owned(),
        candidate: parse(r, "candidate")?,
        decision: parse(r, "decision")?,
        channel: r["channel"].as_str().map(str::to_owned),
        destination: r["destination"].as_str().map(str::to_owned),
        envelope: r["envelope"].as_str().map(str::to_owned),
        attempts: r["attempts"].as_u64().unwrap_or(0) as u32,
        due_at: r["due_at"].as_i64().unwrap_or(0),
        next_attempt_at: r["next_attempt_at"].as_i64().unwrap_or(0),
        claim_until: r["claim_until"].as_i64(),
        last_error: r["last_error"].as_str().map(str::to_owned),
        created_at: r["created_at"].as_i64().unwrap_or(0),
        updated_at: r["updated_at"].as_i64().unwrap_or(0),
    })
}

const DELIVERY_COLUMNS: &str =
    "id, fact_key, kind, state, candidate, decision, channel, destination, envelope, attempts, due_at, next_attempt_at, claim_until, last_error, created_at, updated_at";

/// Deliveries still open (queued, composing or waiting), oldest first.
pub fn open_deliveries(db: &dyn Db) -> Result<Vec<Delivery>, Error> {
    let rows = db.query(
        sql(&format!("SELECT {DELIVERY_COLUMNS} FROM delivery WHERE state IN ('queued', 'composing', 'waiting') ORDER BY due_at, created_at, id LIMIT 1000")),
        &[],
    )?;
    rows.iter().map(delivery_of).collect()
}

/// The newest `limit` deliveries, newest first.
pub fn newest_deliveries(db: &dyn Db, limit: usize) -> Result<Vec<Delivery>, Error> {
    let rows = db.query(sql(&format!("SELECT {DELIVERY_COLUMNS} FROM delivery ORDER BY updated_at DESC, id LIMIT ?1")), &[json!(limit)])?;
    rows.iter().map(delivery_of).collect()
}

/// Take queued deliveries for one handing attempt: all of them or none, so
/// two ticks never compose the same notification, nor split one digest into
/// two envelopes. The attempt counts here, so a tick that stops half way
/// has still spent it.
pub fn claim_many(db: &dyn Db, ids: &[&str], now: i64, claim_until: i64) -> Result<bool, Error> {
    let statements: Vec<Statement> = ids
        .iter()
        .map(|id| {
            Statement::new(sql(
                "UPDATE delivery SET state = 'composing', attempts = attempts + 1, claim_until = ?2, updated_at = ?3 WHERE id = ?1 AND state = 'queued'",
            ))
            .param(*id)
            .param(claim_until)
            .param(now)
            .changed(1)
        })
        .collect();
    Ok(db.tx(&statements)?.committed)
}

/// Move a delivery from `from` to `state`, recording how the attempt went.
/// False when it was no longer in `from`.
#[allow(clippy::too_many_arguments)]
pub fn finish(
    db: &dyn Db,
    id: &str,
    from: &str,
    state: &str,
    channel: Option<&str>,
    destination: Option<&str>,
    envelope: Option<&str>,
    last_error: Option<&str>,
    next_attempt_at: i64,
    now: i64,
) -> Result<bool, Error> {
    let tx = db.tx(&[Statement::new(sql("UPDATE delivery SET state = ?3, channel = COALESCE(?4, channel), destination = COALESCE(?5, destination), \
         envelope = COALESCE(?6, envelope), last_error = ?7, next_attempt_at = ?8, claim_until = NULL, updated_at = ?9 \
         WHERE id = ?1 AND state = ?2"))
    .param(id)
    .param(from)
    .param(state)
    .param(json!(channel))
    .param(json!(destination))
    .param(json!(envelope))
    .param(json!(last_error))
    .param(next_attempt_at)
    .param(now)
    .changed(1)])?;
    Ok(tx.committed)
}
