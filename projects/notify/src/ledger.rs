//! The ledger: the decisions, what was notified of each fact, and the
//! notifications of the last day, in `cpt store`. A compartment's decisions
//! and facts stay in its own scope; the operator's scope holds only opaque
//! ids and times, so the daily limit counts across compartments.
//!
//! Two ticks may run at once. A fact is written only as it was read (`rev`),
//! together with its decision, and a place under the daily limit is taken in
//! one transaction, so neither tick undoes what the other recorded.

use crate::candidate::{Candidate, Decision, Verdict};
use crate::feedback::Feedback;
use crate::judge::FactState;
use crate::policy::Route;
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
/// How long feedback is kept. Longer than decisions: a pattern of
/// corrections takes longer to form than one judgment round.
const KEEP_FEEDBACK: i64 = 180 * DAY;
/// Most decisions or reactions of one compartment read for a report or an
/// observation; the output says `truncated` when there were more.
pub const LOAD_LIMIT: usize = 100_000;
/// Rows read at a time: cpt answers at most 10,000 and cuts the rest.
const PAGE: usize = 5_000;

fn sql(text: &str) -> Sql {
    Sql::numbered(text)
}

/// A step that has run is never edited, not even its spaces: cpt compares its
/// sha256 and refuses the ledger when it differs.
pub fn steps() -> Vec<(i64, Sql)> {
    vec![(1, Sql::same(STEP_1)), (2, Sql::same(STEP_2)), (3, step_3()), (4, Sql::same(STEP_4))]
}

const STEP_1: &str =
    "CREATE TABLE fact (key TEXT PRIMARY KEY, rev BIGINT NOT NULL, last_notified_at BIGINT, notify_count BIGINT NOT NULL, updated_at BIGINT NOT NULL);
             CREATE TABLE decision (id TEXT PRIMARY KEY, at BIGINT NOT NULL, sent_id TEXT, value TEXT NOT NULL);
             CREATE INDEX decision_at ON decision (at);
             CREATE TABLE sent (id TEXT PRIMARY KEY, at BIGINT NOT NULL);";

/// `fact.live` is 0 while the counts are of shadow decisions, which nobody received.
const STEP_2: &str = "ALTER TABLE fact ADD COLUMN live BIGINT NOT NULL DEFAULT 0;
    ALTER TABLE fact ADD COLUMN last_batched_at BIGINT;
    ALTER TABLE fact ADD COLUMN batch_count BIGINT NOT NULL DEFAULT 0;
    CREATE TABLE delivery (id TEXT PRIMARY KEY, fact_key TEXT NOT NULL, kind TEXT NOT NULL, state TEXT NOT NULL,
        candidate TEXT NOT NULL, decision TEXT NOT NULL, channel TEXT, destination TEXT, envelope TEXT,
        attempts BIGINT NOT NULL, due_at BIGINT NOT NULL, next_attempt_at BIGINT NOT NULL, claim_until BIGINT,
        last_error TEXT, created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL);
    CREATE INDEX delivery_state ON delivery (state, next_attempt_at);
    CREATE INDEX delivery_fact ON delivery (fact_key, state);
    CREATE INDEX delivery_envelope ON delivery (envelope);";

/// Feedback, and the columns that find the decision it is about. Decisions
/// recorded before are filled in from their value, so one query finds both.
fn step_3() -> Sql {
    let step = |field: fn(&str) -> String| {
        format!(
            "ALTER TABLE decision ADD COLUMN candidate_id TEXT;
    ALTER TABLE decision ADD COLUMN fact_key TEXT;
    ALTER TABLE decision ADD COLUMN verdict TEXT;
    UPDATE decision SET candidate_id = {}, fact_key = {}, verdict = {};
    CREATE INDEX decision_fact ON decision (fact_key);
    CREATE INDEX decision_candidate ON decision (candidate_id);
    CREATE TABLE feedback (id TEXT PRIMARY KEY, at BIGINT NOT NULL, fact_key TEXT NOT NULL, value TEXT NOT NULL);
    CREATE INDEX feedback_at ON feedback (at);",
            field("candidate_id"),
            field("fact_key"),
            field("verdict")
        )
    };
    Sql::per(&step(|f| format!("json_extract(value, '$.{f}')")), &step(|f| format!("value::json->>'{f}'")))
}

/// A notification goes to each route of its compartment as a delivery of its
/// own; `notice` says which notification they are, and one route has it once.
const STEP_4: &str = "ALTER TABLE delivery ADD COLUMN notice TEXT;
    UPDATE delivery SET notice = id;
    CREATE UNIQUE INDEX delivery_notice ON delivery (notice, channel, destination);";

/// States of a delivery that went out, or may have.
const WENT: &str = "('waiting', 'delivered', 'closed', 'unknown')";
/// States of a delivery that ended without going out.
const NEVER_WENT: &str = "('failed', 'expired')";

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

/// One queued or finished handing of a notification to `cpt send`, on one route.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivery {
    pub id: String,
    /// The notification it hands: `Decision::delivery_id`, the same on every route.
    pub notice: String,
    pub fact_key: String,
    /// `notify` (its own envelope) or `batch` (a place in a digest).
    pub kind: String,
    /// queued | composing | waiting | delivered | closed | unknown | failed |
    /// refused | expired | superseded (README)
    pub state: String,
    pub candidate: Candidate,
    pub decision: Decision,
    /// Its route, from the first try on.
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

/// What the ledger remembers of `keys`. Judging `live`, the counts of shadow
/// decisions are left out: nobody received those.
pub fn facts(db: &dyn Db, keys: &[&str], live: bool) -> Result<BTreeMap<String, FactState>, Error> {
    let mut out = BTreeMap::new();
    for keys in keys.chunks(CHUNK) {
        let places: Vec<String> = (1..=keys.len()).map(|i| format!("?{i}")).collect();
        let text =
            format!("SELECT key, rev, last_notified_at, notify_count, last_batched_at, batch_count, live FROM fact WHERE key IN ({})", places.join(", "));
        let params: Vec<Value> = keys.iter().map(|k| json!(k)).collect();
        for r in db.query(sql(&text), &params)? {
            let rev = r["rev"].as_i64().unwrap_or(0);
            let fact = if live && r["live"].as_i64() != Some(1) {
                FactState { rev, ..Default::default() }
            } else {
                FactState {
                    last_notified_at_unix: r["last_notified_at"].as_i64(),
                    notify_count: r["notify_count"].as_u64().unwrap_or(0) as u32,
                    last_batched_at_unix: r["last_batched_at"].as_i64(),
                    batch_count: r["batch_count"].as_u64().unwrap_or(0) as u32,
                    rev,
                }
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
pub fn record(db: &dyn Db, decided: &[(&Decision, &FactState, Option<&DeliverySeed>)], live: bool, now: i64) -> Result<bool, Error> {
    let mut statements = Vec::new();
    // A shadow decision that notifies nobody leaves live counts live.
    let kept = if live { "1" } else { "CASE WHEN notify_count = ?4 THEN live ELSE 0 END" };
    let update = format!(
        "UPDATE fact SET rev = rev + 1, last_notified_at = ?3, notify_count = ?4, updated_at = ?5, live = {kept}, \
         last_batched_at = ?6, batch_count = ?7 WHERE key = ?1 AND rev = ?2"
    );
    let insert = format!(
        "INSERT INTO fact (key, rev, last_notified_at, notify_count, updated_at, live, last_batched_at, batch_count) \
         VALUES (?1, ?2 + 1, ?3, ?4, ?5, {}, ?6, ?7) ON CONFLICT (key) DO NOTHING",
        i64::from(live)
    );
    for (d, fact, seed) in decided {
        let notified = d.verdict == Verdict::Notify;
        let last = if notified { Some(now) } else { fact.last_notified_at_unix };
        let count = fact.notify_count + u32::from(notified);
        let write = sql(if fact.rev == 0 { &insert } else { &update });
        statements.push(
            Statement::new(write)
                .param(d.fact_key.as_str())
                .param(fact.rev)
                .param(json!(last))
                .param(count)
                .param(now)
                .param(json!(fact.last_batched_at_unix))
                .param(fact.batch_count)
                .changed(1),
        );
        let counted = (notified && !d.urgent).then(|| sent_id(&d.fact_key, fact.notify_count));
        let value = serde_json::to_string(d).map_err(|e| e.to_string())?;
        statements.push(
            Statement::new(sql("INSERT INTO decision (id, at, sent_id, value, candidate_id, fact_key, verdict) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"))
                .param(format!("{}:{}", d.candidate_id, fact.rev + 1))
                .param(now)
                .param(json!(counted))
                .param(value.clone())
                .param(d.candidate_id.as_str())
                .param(d.fact_key.as_str())
                .param(d.verdict.as_str()),
        );
        if let Some(seed) = seed {
            if notified {
                // Queued again after no route took it: each route starts over.
                statements.push(
                    Statement::new(sql(&format!("DELETE FROM delivery WHERE notice = ?1 AND id <> ?1 AND state IN {NEVER_WENT}"))).param(seed.id.as_str()),
                );
            }
            let due = if d.verdict == Verdict::Batch { d.next_review_at_unix.unwrap_or(now) } else { now };
            let candidate = serde_json::to_string(seed.candidate).map_err(|e| e.to_string())?;
            statements.push(
                Statement::new(sql(
                    "INSERT INTO delivery (id, notice, fact_key, kind, state, candidate, decision, attempts, due_at, next_attempt_at, created_at, updated_at) \
                     VALUES (?1, ?1, ?2, ?3, 'queued', ?4, ?5, 0, ?6, ?6, ?7, ?7) \
                     ON CONFLICT (id) DO UPDATE SET state = 'queued', candidate = excluded.candidate, decision = excluded.decision, attempts = 0, \
                     due_at = excluded.due_at, next_attempt_at = excluded.next_attempt_at, last_error = NULL, channel = NULL, destination = NULL, \
                     created_at = excluded.created_at, updated_at = excluded.updated_at \
                     WHERE delivery.kind = 'notify' AND delivery.state IN ('failed', 'expired')",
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
        Statement::new(sql(
            "DELETE FROM delivery WHERE state IN ('delivered', 'closed', 'unknown', 'failed', 'refused', 'expired', 'superseded') AND updated_at < ?1",
        ))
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
        notice: r["notice"].as_str().or(r["id"].as_str()).unwrap_or_default().to_owned(),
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
    "id, notice, fact_key, kind, state, candidate, decision, channel, destination, envelope, attempts, due_at, next_attempt_at, claim_until, last_error, created_at, updated_at";

/// Most deliveries one tick reads of a kind; the rest wait for the next.
const MAX_OPEN: usize = 1000;

fn deliveries(db: &dyn Db, rest: &str, params: &[Value]) -> Result<Vec<Delivery>, Error> {
    db.query(sql(&format!("SELECT {DELIVERY_COLUMNS} FROM delivery WHERE {rest}")), params)?.iter().map(delivery_of).collect()
}

/// Deliveries of `kind` to hand now, oldest first.
pub fn due(db: &dyn Db, kind: &str, now: i64) -> Result<Vec<Delivery>, Error> {
    let rest = "state = 'queued' AND kind = ?1 AND next_attempt_at <= ?2 ORDER BY due_at, created_at, id LIMIT ?3";
    deliveries(db, rest, &[json!(kind), json!(now), json!(MAX_OPEN)])
}

/// Deliveries whose tick stopped while handing them.
pub fn abandoned(db: &dyn Db, now: i64) -> Result<Vec<Delivery>, Error> {
    deliveries(db, "state = 'composing' AND claim_until <= ?1 ORDER BY id LIMIT ?2", &[json!(now), json!(MAX_OPEN)])
}

/// The envelopes that waited when last looked at.
pub fn waiting_envelopes(db: &dyn Db) -> Result<BTreeSet<String>, Error> {
    Ok(ids(db.query(sql("SELECT DISTINCT envelope AS id FROM delivery WHERE state = 'waiting' AND envelope IS NOT NULL"), &[])?))
}

/// The waiting deliveries `envelope` carries.
pub fn waiting_in(db: &dyn Db, envelope: &str) -> Result<Vec<Delivery>, Error> {
    deliveries(db, "state = 'waiting' AND envelope = ?1 ORDER BY id", &[json!(envelope)])
}

/// Every envelope this ledger knows as the outlet's own.
pub fn own_envelopes(db: &dyn Db) -> Result<BTreeSet<String>, Error> {
    Ok(ids(db.query(sql("SELECT DISTINCT envelope AS id FROM delivery WHERE envelope IS NOT NULL"), &[])?))
}

/// Give a queued delivery whose route is not (or no longer) in the policy the
/// `routes` its notification has not taken yet: the first to itself, each other
/// to a delivery of its own. Empty when every route has it already; none when
/// another tick changed the delivery meanwhile.
pub fn assign(db: &dyn Db, d: &Delivery, routes: &[&Route], now: i64) -> Result<Option<Vec<Delivery>>, Error> {
    let others = db.query(sql("SELECT channel, destination FROM delivery WHERE notice = ?1 AND id <> ?2"), &[json!(d.notice), json!(d.id)])?;
    let taken = |r: &Route| others.iter().any(|o| o["channel"] == r.channel.as_str() && o["destination"] == r.to.as_str());
    let mut statements = Vec::new();
    let mut out = Vec::new();
    for r in routes.iter().filter(|r| !taken(r)) {
        let mut one = Delivery { channel: Some(r.channel.clone()), destination: Some(r.to.clone()), attempts: 0, last_error: None, ..d.clone() };
        if out.is_empty() {
            statements.push(
                Statement::new(sql("UPDATE delivery SET channel = ?2, destination = ?3, attempts = 0, last_error = NULL, updated_at = ?4 \
                     WHERE id = ?1 AND state = 'queued' AND COALESCE(channel, '') = ?5 AND COALESCE(destination, '') = ?6"))
                .param(d.id.as_str())
                .param(r.channel.as_str())
                .param(r.to.as_str())
                .param(now)
                .param(d.channel.as_deref().unwrap_or_default())
                .param(d.destination.as_deref().unwrap_or_default())
                .changed(1),
            );
        } else {
            one.id = cpt_client::sha256_hex(format!("{}\nroute\n{}\n{}\n{now}", d.notice, r.channel, r.to));
            statements.push(
                Statement::new(sql(
                    "INSERT INTO delivery (id, notice, fact_key, kind, state, candidate, decision, channel, destination, attempts, due_at, next_attempt_at, created_at, updated_at) \
                     SELECT ?2, notice, fact_key, kind, 'queued', candidate, decision, ?3, ?4, 0, due_at, next_attempt_at, created_at, ?5 FROM delivery WHERE id = ?1",
                ))
                .param(d.id.as_str())
                .param(one.id.as_str())
                .param(r.channel.as_str())
                .param(r.to.as_str())
                .param(now)
                .changed(1),
            );
        }
        out.push(one);
    }
    Ok((statements.is_empty() || db.tx(&statements)?.committed).then_some(out))
}

/// Whether a notification ended on every route without going out on any.
pub fn never_went(db: &dyn Db, notice: &str) -> Result<bool, Error> {
    let text = format!("SELECT id FROM delivery WHERE notice = ?1 AND state NOT IN {NEVER_WENT} LIMIT 1");
    Ok(db.query(sql(&text), &[json!(notice)])?.is_empty())
}

/// Queue again what had no route: the compartment has one now.
pub fn requeue_refused(db: &dyn Db, now: i64) -> Result<(), Error> {
    db.tx(&[Statement::new(sql("UPDATE delivery SET state = 'queued', next_attempt_at = ?1, updated_at = ?1 WHERE state = 'refused'")).param(now)]).map(drop)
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

/// Where a delivery goes next, and how that came about.
#[derive(Debug, Clone, Default)]
pub struct Step<'a> {
    pub state: &'a str,
    pub envelope: Option<&'a str>,
    pub error: Option<&'a str>,
    /// Not tried again before this.
    pub next_attempt_at: i64,
}

/// Move a delivery from the state `from`, and set the fact's counts right in
/// the same transaction: an item handed in a digest counts, one that went
/// drops the fact's other queued places, and one that never went out gives
/// its count back. The routes of one notification count once together. False when it was no longer in `from`.
pub fn advance(db: &dyn Db, d: &Delivery, from: &str, step: &Step, now: i64) -> Result<bool, Error> {
    let mut statements = vec![Statement::new(sql("UPDATE delivery SET state = ?3, \
         envelope = COALESCE(?4, envelope), last_error = ?5, next_attempt_at = ?6, claim_until = NULL, updated_at = ?7 \
         WHERE id = ?1 AND state = ?2"))
    .param(d.id.as_str())
    .param(from)
    .param(step.state)
    .param(json!(step.envelope))
    .param(json!(step.error))
    .param(step.next_attempt_at)
    .param(now)
    .changed(1)];
    let batch = d.kind == "batch";
    let no_other = |states: &str| format!("NOT EXISTS (SELECT 1 FROM delivery WHERE notice = ?2 AND id <> ?3 AND state {states})");
    // It went, or may have: only the step out of `composing` counts it, once.
    if from == "composing" && ["waiting", "delivered", "unknown"].contains(&step.state) {
        if batch {
            // One that quiet hours or the daily limit moved here stands in
            // for its own notification.
            let counts = if d.decision.moved_to_batch() {
                "last_notified_at = ?4, notify_count = notify_count + 1"
            } else {
                "last_batched_at = ?4, batch_count = batch_count + 1"
            };
            let text = format!("UPDATE fact SET rev = rev + 1, live = 1, {counts} WHERE key = ?1 AND {}", no_other(&format!("IN {WENT}")));
            statements.push(Statement::new(sql(&text)).param(d.fact_key.as_str()).param(d.notice.as_str()).param(d.id.as_str()).param(now));
        }
        statements.push(
            Statement::new(sql("UPDATE delivery SET state = 'superseded', last_error = 'the same fact went out already', updated_at = ?3 \
                 WHERE fact_key = ?1 AND notice <> ?2 AND state = 'queued'"))
            .param(d.fact_key.as_str())
            .param(d.notice.as_str())
            .param(now),
        );
    }
    // After a failure the renotify interval still paces the next try; a
    // reason that comes back is new.
    if !batch && ["failed", "expired"].contains(&step.state) {
        let last = if step.state == "expired" { "CASE WHEN notify_count <= 1 THEN NULL ELSE last_notified_at END" } else { "last_notified_at" };
        let alone = no_other(&format!("NOT IN {NEVER_WENT}"));
        let text = format!(
            "UPDATE fact SET rev = rev + 1, last_notified_at = {last}, notify_count = notify_count - 1 WHERE key = ?1 AND notify_count > 0 AND {alone}"
        );
        statements.push(Statement::new(sql(&text)).param(d.fact_key.as_str()).param(d.notice.as_str()).param(d.id.as_str()));
        let text = format!("UPDATE decision SET sent_id = NULL WHERE sent_id = ?1 AND {alone}");
        statements.push(Statement::new(sql(&text)).param(d.notice.as_str()).param(d.notice.as_str()).param(d.id.as_str()));
    }
    Ok(db.tx(&statements)?.committed)
}

/// Give back the place under the daily limit of a notification that never
/// went out.
pub fn release(operator: &dyn Db, id: &str) -> Result<(), Error> {
    operator.tx(&[Statement::new(sql("DELETE FROM sent WHERE id = ?1")).param(id)]).map(drop)
}

fn parse<T: serde::de::DeserializeOwned>(rows: &[Value], what: &str) -> Result<Vec<T>, Error> {
    rows.iter().map(|r| serde_json::from_str(r["value"].as_str().unwrap_or_default()).map_err(|e| Error::from(format!("a recorded {what}: {e}")))).collect()
}

/// The newest `limit` values of `table`, oldest first.
fn load<T: serde::de::DeserializeOwned>(db: &dyn Db, table: &str, limit: usize) -> Result<Vec<T>, Error> {
    let text = format!("SELECT id, at, value FROM {table} WHERE at < ?1 OR (at = ?1 AND id > ?2) ORDER BY at DESC, id LIMIT ?3");
    let (mut out, mut at, mut id) = (Vec::new(), i64::MAX, String::new());
    while out.len() < limit {
        let page = PAGE.min(limit - out.len());
        let rows = db.query(sql(&text), &[json!(at), json!(id), json!(page)])?;
        out.extend(parse::<T>(&rows, table)?);
        let Some(last) = rows.last().filter(|_| rows.len() == page) else { break };
        (at, id) = (last["at"].as_i64().unwrap_or(0), last["id"].as_str().unwrap_or_default().to_owned());
    }
    out.reverse();
    Ok(out)
}

/// The newest `limit` decisions of a compartment, oldest first.
pub fn decisions(db: &dyn Db, limit: usize) -> Result<Vec<Decision>, Error> {
    load(db, "decision", limit)
}

/// The decision a reaction to a fact key or a candidate id is about: the
/// newest that told the person, or else the newest. The ticks after a
/// notification record `already_notified`, which nobody reacts to.
pub fn decision_for(db: &dyn Db, target: &str) -> Result<Option<Decision>, Error> {
    let text = "SELECT value FROM decision WHERE fact_key = ?1 OR candidate_id = ?1 \
                ORDER BY CASE WHEN verdict = 'silent' THEN 1 ELSE 0 END, at DESC, id LIMIT 1";
    Ok(parse(&db.query(sql(text), &[json!(target)])?, "decision")?.pop())
}

/// The notifications cpt sent on at least one route.
pub fn delivered(db: &dyn Db) -> Result<BTreeSet<String>, Error> {
    Ok(ids(db.query(sql("SELECT DISTINCT COALESCE(notice, id) AS id FROM delivery WHERE state = 'delivered'"), &[])?))
}

/// Record feedback, skipping ids already recorded (observation is
/// idempotent). Returns how many were new.
pub fn record_feedback(db: &dyn Db, feedback: &[Feedback], now: i64) -> Result<usize, Error> {
    if feedback.is_empty() {
        return Ok(0);
    }
    let mut have = BTreeSet::new();
    for chunk in feedback.chunks(CHUNK) {
        let places: Vec<String> = (1..=chunk.len()).map(|i| format!("?{i}")).collect();
        let text = format!("SELECT id FROM feedback WHERE id IN ({})", places.join(", "));
        let params: Vec<Value> = chunk.iter().map(|f| json!(f.id)).collect();
        have.extend(ids(db.query(sql(&text), &params)?));
    }
    let fresh: Vec<&Feedback> = feedback.iter().filter(|f| !have.contains(&f.id)).collect();
    let mut statements = Vec::new();
    for f in &fresh {
        let value = serde_json::to_string(f).map_err(|e| e.to_string())?;
        statements.push(
            Statement::new(sql("INSERT INTO feedback (id, at, fact_key, value) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (id) DO NOTHING"))
                .param(f.id.as_str())
                .param(f.at_unix)
                .param(f.fact_key.as_str())
                .param(value),
        );
    }
    let clock = now.min(cpt_client::now_unix());
    statements.push(Statement::new(sql("DELETE FROM feedback WHERE at < ?1")).param(clock - KEEP_FEEDBACK));
    db.tx(&statements)?;
    Ok(fresh.len())
}

/// The newest `limit` feedback records of a compartment, oldest first.
pub fn feedback(db: &dyn Db, limit: usize) -> Result<Vec<Feedback>, Error> {
    load(db, "feedback", limit)
}
