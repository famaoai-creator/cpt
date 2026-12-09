#![forbid(unsafe_code)]
//! cpt-desk: the person talks to one agent, the desk of a compartment. Behind it, the
//! desk's coordinator opens, continues and closes threads; each thread is a long-lived
//! conversation of a role, and each of its turns is one bounded `cpt ask`.
//!
//! What stays is the ledger (cpt's store) and the person's label, not a process: `say`
//! answers one message, `tick` (an OS timer) runs what was queued. Each is bounded:
//!
//! * One `say` or `tick` at a time per compartment (a lane in the store, over by itself
//!   after [`LANE_SECONDS`] when the process was killed).
//! * The coordinator only writes text: one JSON plan, which the desk checks and carries
//!   out. Its role must not write or use a shell. Threads run as the roles the person lists.
//! * At most `max_turns` thread turns per `say` or `tick`, `daily_turns` in 24 hours, and
//!   `max_open` threads open at once. A thread runs one turn at a time (a claim); a turn
//!   cut off by a killed process is `interrupted`, never rerun by itself.
//! * Holds stop it: `all`, `compartment:<c>`, `ext:desk/<c>` stop the desk;
//!   `ext:desk/<c>/<thread>` stops one thread.
//!
//! What a thread may change is what its role may write. A role the person gives
//! `write = ["roles"]` may improve the compartment's own procedures; nothing here makes
//! anything common to other compartments (that is `cpt knowledge adopt`, a decision).

use cpt_client::{Db, Sql, Statement};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const EXT: &str = "desk";
/// A lane taken by a process that was killed is free again after this long.
const LANE_SECONDS: i64 = 3600;
/// A thread's claim on its turn (a turn of `cpt ask` is at most 10 minutes per task).
const CLAIM_SECONDS: i64 = 1800;
/// Actions the coordinator may give in one answer.
const MAX_ACTIONS: usize = 6;
/// How much of a text the desk keeps (a report, a goal, a reply).
const MAX_TEXT: usize = 4000;
/// How much of a thread's report the coordinator hears right after the turn (seen: at 600
/// a report's last points were cut off and the coordinator could not tell the person).
const REPORT_TO_COORDINATOR: usize = 2000;

#[derive(Debug, Clone)]
struct Settings {
    compartment: String,
    coordinator: String,
    roles: Vec<String>,
    /// What each thread role may do, as the label says ("writer: writes work/; no shell"):
    /// the coordinator picks a role that can do the work. Filled from the label at start.
    reach: Vec<String>,
    max_open: i64,
    max_turns: usize,
    daily_turns: i64,
}

impl Settings {
    fn from(v: &Value) -> Result<Settings> {
        let compartment = v["compartment"].as_str().ok_or("desk settings: compartment")?.to_owned();
        let roles: Vec<String> = v["roles"]
            .as_array()
            .ok_or("desk settings: roles (the roles threads may run as)")?
            .iter()
            .map(|r| r.as_str().map(str::to_owned).ok_or("desk settings: roles are names"))
            .collect::<std::result::Result<_, _>>()?;
        let coordinator = v["coordinator"].as_str().unwrap_or("coordinator").to_owned();
        if roles.is_empty() || roles.contains(&coordinator) {
            return Err("desk settings: roles lists at least one role, not the coordinator's".into());
        }
        let int = |k: &str, d: i64, max: i64| -> Result<i64> {
            match v.get(k) {
                None => Ok(d),
                Some(x) => x.as_i64().filter(|n| (1..=max).contains(n)).ok_or_else(|| format!("desk settings: {k} is 1 to {max}").into()),
            }
        };
        Ok(Settings {
            compartment,
            coordinator,
            reach: roles.clone(),
            roles,
            max_open: int("max_open", 8, 50)?,
            max_turns: int("max_turns", 3, 20)? as usize,
            daily_turns: int("daily_turns", 50, 1000)?,
        })
    }
}

/// One bounded turn of an agent: what `cpt ask` does for the desk.
struct Turned {
    answer: String,
    conversation: Option<String>,
    error: Option<String>,
}

trait Agent {
    fn turn(&self, role: &str, resume: Option<&str>, text: &str) -> Result<Turned>;
}

/// What the desk needs of cpt besides its store: turns, holds.
trait Host: Agent {
    /// The hold scopes in force now.
    fn holds(&self) -> Result<Vec<String>>;
}

struct Cpt(cpt_client::Cpt);

impl Agent for Cpt {
    fn turn(&self, role: &str, resume: Option<&str>, text: &str) -> Result<Turned> {
        let mut args = vec!["ask", "--role", role];
        if let Some(c) = resume {
            args.extend(["--resume", c]);
        }
        args.push(text);
        let a = self.0.call(&args, "cpt.ask/1")?.value;
        let turn = &a["turns"][0];
        Ok(Turned {
            answer: turn["answer"].as_str().unwrap_or_default().to_owned(),
            conversation: a["conversation"].as_str().map(str::to_owned),
            error: turn["error"].as_str().map(str::to_owned).or_else(|| turn.is_null().then(|| "no turn".to_owned())),
        })
    }
}

impl Host for Cpt {
    fn holds(&self) -> Result<Vec<String>> {
        let a = self.0.call(&["hold", "list"], "cpt.holds/1")?.value;
        Ok(a["items"]
            .as_array()
            .or(a.as_array())
            .into_iter()
            .flatten()
            .filter_map(|h| h["scope"].as_str().map(str::to_owned))
            .collect())
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()
}

/// A token naming this process's lane and claims (not a secret: it only tells them apart).
fn token() -> String {
    let n = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    format!("{}-{n:x}", std::process::id())
}

fn sql(text: &str) -> Sql {
    Sql::numbered(text)
}

fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_owned(),
    }
}

fn steps() -> Vec<(i64, Sql)> {
    vec![(
        1,
        sql("CREATE TABLE threads (id TEXT PRIMARY KEY, title TEXT NOT NULL, role TEXT NOT NULL, \
             status TEXT NOT NULL, conversation TEXT, pending TEXT, report TEXT, \
             turns INTEGER NOT NULL DEFAULT 0, claim TEXT, claim_until INTEGER, \
             created INTEGER NOT NULL, updated INTEGER NOT NULL); \
             CREATE TABLE log (seq INTEGER PRIMARY KEY, at INTEGER NOT NULL, who TEXT NOT NULL, text TEXT NOT NULL); \
             CREATE TABLE lanes (name TEXT PRIMARY KEY, owner TEXT NOT NULL, until INTEGER NOT NULL); \
             CREATE TABLE front (name TEXT PRIMARY KEY, conversation TEXT NOT NULL)"),
    )]
}

fn one(db: &dyn Db, statement: Statement) -> Result<bool> {
    let t = db.tx(&[statement])?;
    Ok(t.committed)
}

/// The log's name for what the person did at the desk's command line, not in a message.
const BY_HAND: &str = "person:cli";

/// What the person did by hand since the coordinator's last answer (seen: the coordinator
/// found a thread gone from the ledger and could only guess why).
fn by_hand(db: &dyn Db) -> Result<Vec<String>> {
    let rows = db.query(
        sql("SELECT text FROM log WHERE who = ?1 AND seq > (SELECT coalesce(max(seq), 0) FROM log WHERE who = 'desk') ORDER BY seq"),
        &[json!(BY_HAND)],
    )?;
    Ok(rows.iter().filter_map(|r| r["text"].as_str().map(str::to_owned)).collect())
}

fn log(db: &dyn Db, who: &str, text: &str) -> Result<()> {
    db.tx(&[Statement::new(sql("INSERT INTO log (seq, at, who, text) SELECT coalesce(max(seq), 0) + 1, ?1, ?2, ?3 FROM log"))
        .param(now())
        .param(who)
        .param(clip(text, MAX_TEXT))
        .changed(1)])?;
    Ok(())
}

/// The lane of one `say` or `tick` at a time: taken when free or run out.
struct Lane<'a> {
    db: &'a dyn Db,
    owner: String,
}

impl<'a> Lane<'a> {
    fn take(db: &'a dyn Db) -> Result<Option<Lane<'a>>> {
        let owner = token();
        let t = now();
        let taken = one(
            db,
            Statement::new(sql("INSERT INTO lanes (name, owner, until) VALUES ('desk', ?1, ?2) \
                 ON CONFLICT (name) DO UPDATE SET owner = excluded.owner, until = excluded.until WHERE lanes.until <= ?3"))
            .param(owner.as_str())
            .param(t + LANE_SECONDS)
            .param(t)
            .changed(1),
        )?;
        Ok(taken.then_some(Lane { db, owner }))
    }
}

impl Drop for Lane<'_> {
    fn drop(&mut self) {
        // Only its own: a lane that ran out and was taken since is left alone.
        let _ = self.db.tx(&[Statement::new(sql("UPDATE lanes SET until = 0 WHERE name = 'desk' AND owner = ?1")).param(self.owner.as_str())]);
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Action {
    Open { title: String, role: String, goal: String },
    Continue { thread: String, say: String },
    Close { thread: String },
}

/// The coordinator's answer: its reply to the person and its actions. An answer that is
/// not the JSON asked for is all reply, with no actions.
fn plan_of(answer: &str) -> (String, Vec<Value>) {
    let parsed = answer
        .find('{')
        .zip(answer.rfind('}'))
        .filter(|(a, b)| a < b)
        .and_then(|(a, b)| serde_json::from_str::<Value>(&answer[a..=b]).ok())
        .filter(|v| v.is_object());
    match parsed {
        Some(v) => (
            v["reply"].as_str().unwrap_or_default().to_owned(),
            v["actions"].as_array().cloned().unwrap_or_default(),
        ),
        None => (answer.trim().to_owned(), Vec::new()),
    }
}

fn text_of(v: &Value, key: &str, max: usize) -> std::result::Result<String, String> {
    let t = v[key].as_str().map(str::trim).unwrap_or_default();
    if t.is_empty() || t.chars().count() > max {
        return Err(format!("{key}: 1 to {max} characters"));
    }
    Ok(t.to_owned())
}

fn action_of(v: &Value, s: &Settings) -> std::result::Result<Action, String> {
    if let Some(o) = v.get("open") {
        let role = text_of(o, "role", 64)?;
        if !s.roles.contains(&role) {
            return Err(format!("role {role:?} is not one the desk may run threads as ({})", s.roles.join(", ")));
        }
        return Ok(Action::Open { title: text_of(o, "title", 80)?, role, goal: text_of(o, "goal", MAX_TEXT)? });
    }
    if let Some(c) = v.get("continue") {
        return Ok(Action::Continue { thread: text_of(c, "thread", 16)?, say: text_of(c, "say", MAX_TEXT)? });
    }
    if let Some(c) = v.get("close") {
        return Ok(Action::Close { thread: text_of(c, "thread", 16)? });
    }
    Err("an action is open, continue or close".into())
}

fn thread(db: &dyn Db, id: &str) -> Result<Option<Value>> {
    Ok(db.query(sql("SELECT * FROM threads WHERE id = ?1"), &[json!(id)])?.into_iter().next())
}

/// Carry out one checked action: what was done, or why not.
fn apply(db: &dyn Db, s: &Settings, a: &Action) -> Result<std::result::Result<String, String>> {
    let t = now();
    Ok(match a {
        Action::Open { title, role, goal } => {
            let open = db.query(sql("SELECT count(*) AS n FROM threads WHERE status <> 'closed'"), &[])?;
            if open[0]["n"].as_i64().unwrap_or_default() >= s.max_open {
                return Ok(Err(format!("{} threads are open (max_open)", s.max_open)));
            }
            let n = db.query(sql("SELECT count(*) AS n FROM threads"), &[])?[0]["n"].as_i64().unwrap_or_default();
            let id = format!("t{}", n + 1);
            let made = one(
                db,
                Statement::new(sql("INSERT INTO threads (id, title, role, status, pending, created, updated) VALUES (?1, ?2, ?3, 'queued', ?4, ?5, ?5)"))
                    .param(id.as_str())
                    .param(title.as_str())
                    .param(role.as_str())
                    .param(goal.as_str())
                    .param(t)
                    .changed(1),
            )?;
            if made { Ok(format!("opened {id}")) } else { Err("could not open the thread".into()) }
        }
        Action::Continue { thread: id, say } => {
            let done = one(
                db,
                Statement::new(sql("UPDATE threads SET status = 'queued', pending = ?2, updated = ?3 \
                     WHERE id = ?1 AND status IN ('idle', 'failed', 'interrupted')"))
                .param(id.as_str())
                .param(say.as_str())
                .param(t)
                .changed(1),
            )?;
            if done {
                Ok(format!("queued {id}"))
            } else {
                Err(match thread(db, id)? {
                    None => format!("no thread {id}"),
                    Some(th) => format!("{id} is {}", th["status"].as_str().unwrap_or("?")),
                })
            }
        }
        Action::Close { thread: id } => {
            let done = one(
                db,
                Statement::new(sql("UPDATE threads SET status = 'closed', pending = NULL, updated = ?2 WHERE id = ?1 AND status <> 'running'"))
                    .param(id.as_str())
                    .param(t)
                    .changed(1),
            )?;
            if done { Ok(format!("closed {id}")) } else { Err(format!("{id}: no such thread, or it is running")) }
        }
    })
}

/// Threads whose turn a killed process left: interrupted, for the coordinator or the
/// person to continue (never rerun by itself: a turn may have done things).
fn sweep(db: &dyn Db) -> Result<()> {
    db.tx(&[Statement::new(sql("UPDATE threads SET status = 'interrupted', claim = NULL, updated = ?1 WHERE status = 'running' AND claim_until < ?1"))
        .param(now())])?;
    Ok(())
}

fn held(host: &dyn Host, scopes: &[String]) -> Result<Option<String>> {
    let holds = host.holds()?;
    Ok(scopes.iter().find(|s| holds.contains(s)).cloned())
}

fn desk_scopes(s: &Settings) -> Vec<String> {
    vec!["all".into(), format!("compartment:{}", s.compartment), format!("ext:desk/{}", s.compartment)]
}

/// Run the queued thread turns, at most `max_turns` (and what is left of `daily_turns`).
fn run_threads(db: &dyn Db, host: &dyn Host, s: &Settings) -> Result<Vec<Value>> {
    let mut ran = Vec::new();
    let since = now() - 86_400;
    let today = db.query(sql("SELECT count(*) AS n FROM log WHERE who LIKE 'thread:%' AND at >= ?1"), &[json!(since)])?[0]["n"]
        .as_i64()
        .unwrap_or_default();
    let budget = (s.daily_turns - today).clamp(0, s.max_turns as i64) as usize;
    let queued = db.query(sql("SELECT * FROM threads WHERE status = 'queued' ORDER BY updated, id"), &[])?;
    if budget < queued.len().min(s.max_turns) {
        ran.push(json!({"note": format!("{} thread turns in the last 24 hours (daily_turns {})", today, s.daily_turns)}));
    }
    for th in queued.into_iter().take(budget) {
        let id = th["id"].as_str().unwrap_or_default().to_owned();
        if let Some(h) = held(host, &[desk_scopes(s), vec![format!("ext:desk/{}/{id}", s.compartment)]].concat())? {
            ran.push(json!({"thread": id, "held": h}));
            continue;
        }
        let claim = token();
        let t = now();
        let claimed = one(
            db,
            Statement::new(sql("UPDATE threads SET status = 'running', claim = ?2, claim_until = ?3, updated = ?4 WHERE id = ?1 AND status = 'queued'"))
                .param(id.as_str())
                .param(claim.as_str())
                .param(t + CLAIM_SECONDS)
                .param(t)
                .changed(1),
        )?;
        if !claimed {
            continue;
        }
        let pending = th["pending"].as_str().unwrap_or_default();
        let conversation = th["conversation"].as_str();
        let text = if conversation.is_none() {
            format!(
                "You work on thread {id} (\"{}\") for this compartment's desk.\n\nGoal:\n{pending}\n\n\
                 End your answer with a short report for the desk: what you did, what is left, and what you need.",
                th["title"].as_str().unwrap_or_default()
            )
        } else {
            format!("{pending}\n\nEnd your answer with a short report for the desk: what you did, what is left, and what you need.")
        };
        let role = th["role"].as_str().unwrap_or_default();
        let (status, report, conv) = match host.turn(role, conversation, &text) {
            Ok(Turned { answer, conversation, error: None }) => ("idle", answer, conversation),
            Ok(Turned { answer, conversation, error: Some(e) }) => ("failed", format!("{e}\n{answer}"), conversation),
            Err(e) => ("failed", e.to_string(), None),
        };
        let report = clip(report.trim(), MAX_TEXT);
        let kept = one(
            db,
            Statement::new(sql("UPDATE threads SET status = ?3, report = ?4, conversation = coalesce(?5, conversation), pending = NULL, \
                 turns = turns + 1, claim = NULL, updated = ?6 WHERE id = ?1 AND status = 'running' AND claim = ?2"))
            .param(id.as_str())
            .param(claim.as_str())
            .param(status)
            .param(report.as_str())
            .param(conv.map_or(Value::Null, Value::from))
            .param(now())
            .changed(1),
        )?;
        log(db, &format!("thread:{id}"), &report)?;
        ran.push(json!({"thread": id, "status": if kept { status } else { "superseded" }, "report": clip(&report, REPORT_TO_COORDINATOR)}));
    }
    Ok(ran)
}

fn ledger(db: &dyn Db) -> Result<String> {
    let rows = db.query(sql("SELECT id, title, role, status, turns, report FROM threads WHERE status <> 'closed' ORDER BY id"), &[])?;
    if rows.is_empty() {
        return Ok("(no open threads)".into());
    }
    Ok(rows
        .iter()
        .map(|r| {
            format!(
                "- {} [{}] role {} · {} turns · \"{}\"\n  last report: {}",
                r["id"].as_str().unwrap_or_default(),
                r["status"].as_str().unwrap_or_default(),
                r["role"].as_str().unwrap_or_default(),
                r["turns"].as_i64().unwrap_or_default(),
                r["title"].as_str().unwrap_or_default(),
                clip(r["report"].as_str().unwrap_or("-"), 400).replace('\n', " ")
            )
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

const CONTRACT: &str = "Answer with ONE JSON object and nothing else:\n\
{\"reply\": \"what you tell the person\", \"actions\": [ ... ]}\n\
Actions (at most 6):\n\
  {\"open\": {\"title\": \"short title\", \"role\": \"<role>\", \"goal\": \"what the thread should do\"}}\n\
  {\"continue\": {\"thread\": \"t1\", \"say\": \"what to tell the thread next\"}}\n\
  {\"close\": {\"thread\": \"t1\"}}\n\
You do not do the work yourself: open a thread for work, continue one that already covers it, \
answer quick questions in the reply. Give work to a role that may do it (what it may write, \
whether it has a shell). A thread that delivered stays open: a follow-up on its work continues \
it, in the same conversation. Close a thread only when the person says its matter is finished \
or it is no longer needed.";

/// Who the coordinator answers: the person, or the threads' reports.
#[derive(Clone, Copy, PartialEq)]
enum Heard {
    Person,
    Reports,
}

fn coordinate(db: &dyn Db, host: &dyn Host, s: &Settings, heard: Heard, message: &str) -> Result<(String, Vec<Value>)> {
    let front = db.query(sql("SELECT conversation FROM front WHERE name = 'coordinator'"), &[])?;
    let resume = front.first().and_then(|r| r["conversation"].as_str().map(str::to_owned));
    let hand = by_hand(db)?;
    let hand = if hand.is_empty() { String::new() } else { format!("Since your last answer, the person by hand: {}.\n\n", hand.join("; ")) };
    let prompt = format!(
        "You are the desk of compartment {}: the one agent the person talks to. You coordinate threads.\n\
         Roles threads may run as (what each may do):\n{}\n\
         Every thread, shell or not, has cpt's tools: read and list (files it may read), inspect (a \
         file's form without its text: bytes, byte order mark, UTF-8, line endings), work_* (work items).\n\nThreads now:\n{}\n\n{hand}{}\n\n{}",
        s.compartment,
        s.reach.iter().map(|r| format!("- {r}")).collect::<Vec<_>>().join("\n"),
        ledger(db)?,
        message,
        CONTRACT
    );
    let turned = host.turn(&s.coordinator, resume.as_deref(), &prompt)?;
    if let Some(c) = &turned.conversation {
        db.tx(&[Statement::new(sql("INSERT INTO front (name, conversation) VALUES ('coordinator', ?1) \
             ON CONFLICT (name) DO UPDATE SET conversation = excluded.conversation"))
        .param(c.as_str())])?;
    }
    if let Some(e) = turned.error {
        return Err(format!("the coordinator's turn failed: {e}").into());
    }
    let (reply, raw) = plan_of(&turned.answer);
    let mut done = Vec::new();
    for (i, v) in raw.iter().enumerate() {
        let outcome = if i >= MAX_ACTIONS {
            Err(format!("more than {MAX_ACTIONS} actions"))
        } else {
            match action_of(v, s) {
                // A delivered thread stays open for the person's follow-ups: only their
                // word closes one (seen: a model closes every thread that reports).
                Ok(Action::Close { .. }) if heard == Heard::Reports => {
                    Err("a thread closes when the person says its matter is finished, not on its report".into())
                }
                Ok(a) => apply(db, s, &a)?,
                Err(e) => Err(e),
            }
        };
        done.push(match outcome {
            Ok(d) => json!({"action": v, "done": d}),
            Err(e) => json!({"action": v, "refused": e}),
        });
    }
    Ok((reply, done))
}

fn reports(ran: &[Value], refused: &[Value]) -> String {
    let mut lines = vec!["Since your last answer:".to_owned()];
    for r in ran {
        lines.push(format!("- {}", r));
    }
    for r in refused {
        lines.push(format!("- refused: {}", r));
    }
    lines.push(
        "Tell the person what happened. Threads that delivered stay open for follow-ups; do not close them now. \
         Actions you give now are queued and run at the next tick."
            .into(),
    );
    lines.join("\n")
}

/// The person's message: the coordinator plans, the queued thread turns run, and the
/// coordinator tells the person what came of them.
fn say(db: &dyn Db, host: &dyn Host, s: &Settings, message: &str) -> Result<Value> {
    db.migrate(&steps())?;
    if let Some(h) = held(host, &desk_scopes(s))? {
        return Err(format!("the desk is held ({h})").into());
    }
    let Some(_lane) = Lane::take(db)? else {
        return Err("the desk is busy with another message or tick".into());
    };
    sweep(db)?;
    log(db, "person", message)?;
    let (reply, actions) = coordinate(db, host, s, Heard::Person, &format!("The person says:\n{message}"))?;
    log(db, "desk", &reply)?;
    let ran = run_threads(db, host, s)?;
    let refused: Vec<Value> = actions.iter().filter(|a| a.get("refused").is_some()).cloned().collect();
    let mut answer = json!({"schema": "cpt.desk/1", "compartment": s.compartment, "reply": reply, "actions": actions, "ran": ran});
    // The coordinator hears back when a thread reported or an action was refused.
    if ran.iter().any(|r| r.get("report").is_some()) || !refused.is_empty() {
        // The person's reply and the threads' work stand even if this turn fails.
        match coordinate(db, host, s, Heard::Reports, &reports(&ran, &refused)) {
            Ok((report, later)) => {
                log(db, "desk", &report)?;
                answer["report"] = json!(report);
                answer["queued"] = json!(later);
            }
            Err(e) => answer["report_error"] = json!(e.to_string()),
        }
    }
    Ok(answer)
}

/// What an OS timer runs: the queued turns, and the coordinator's word on them.
fn tick(db: &dyn Db, host: &dyn Host, s: &Settings) -> Result<Value> {
    db.migrate(&steps())?;
    let mut answer = json!({"schema": "cpt.desk/1", "compartment": s.compartment, "at": now()});
    if let Some(h) = held(host, &desk_scopes(s))? {
        answer["held"] = json!(h);
        return Ok(answer);
    }
    let Some(_lane) = Lane::take(db)? else {
        answer["busy"] = json!(true);
        return Ok(answer);
    };
    sweep(db)?;
    let ran = run_threads(db, host, s)?;
    answer["ran"] = json!(ran);
    if ran.iter().any(|r| r.get("report").is_some()) {
        let (report, later) = coordinate(db, host, s, Heard::Reports, &reports(&ran, &[]))?;
        log(db, "desk", &report)?;
        answer["report"] = json!(report);
        answer["queued"] = json!(later);
    }
    Ok(answer)
}

/// The coordinator's role may only answer: no writes, no shell (the person's label says).
/// Returns what each thread role may do, for the coordinator's prompt.
fn check_coordinator(client: &cpt_client::Cpt, s: &Settings) -> Result<Vec<String>> {
    let labels = client.call(&["label", "show"], "cpt.labels/1")?.value;
    let mine = labels["items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|i| i["compartment"] == s.compartment.as_str())
        .ok_or_else(|| format!("no compartment {}", s.compartment))?;
    let roles: Vec<&Value> = mine["label"]["roles"].as_array().into_iter().flatten().collect();
    let role = roles
        .iter()
        .find(|r| r["name"] == s.coordinator.as_str())
        .ok_or_else(|| format!("the label of {} has no role {}", s.compartment, s.coordinator))?;
    let writes = role["write"].as_array().is_none_or(|w| !w.is_empty());
    if writes || role["shell"] != false {
        return Err(format!("role {} must not write or use a shell (write = [], shell = false): it only coordinates", s.coordinator).into());
    }
    s.roles
        .iter()
        .map(|name| {
            let r = roles.iter().find(|r| r["name"] == name.as_str()).ok_or_else(|| format!("the label of {} has no role {name}", s.compartment))?;
            Ok(reach_of(name, r))
        })
        .collect()
}

/// "writer: writes work/; no shell" from a label role.
fn reach_of(name: &str, role: &Value) -> String {
    let write: Vec<&str> = role["write"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let write = if write.is_empty() { "writes nothing".to_owned() } else { format!("writes {}", write.iter().map(|w| format!("{}/", w.trim_end_matches('/'))).collect::<Vec<_>>().join(", ")) };
    let shell = if role["shell"] == true { "has a shell" } else { "no shell" };
    format!("{name}: {write}; {shell}")
}

fn main() -> Result<std::process::ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: cpt-desk --settings <absolute-cpt> say <message> | tick | threads | thread <id> | log [n] | close <id>";
    let [flag, exe, verb, rest @ ..] = args.as_slice() else { return Err(usage.into()) };
    if flag != "--settings" {
        return Err(usage.into());
    }
    let base = cpt_client::Cpt::new(exe);
    let settings = base.extension_settings(EXT)?;
    let folder = cpt_client::Cpt::path_setting(&settings, "folder")?.to_owned();
    let mut s = Settings::from(&settings)?;
    let client = base.in_dir(&folder);
    let store = client.store(EXT, &s.compartment);
    let db: &dyn Db = &store;
    let host = Cpt(client.clone());
    let out = match (verb.as_str(), rest) {
        ("say", words) if !words.is_empty() => {
            s.reach = check_coordinator(&client, &s)?;
            say(db, &host, &s, &words.join(" "))?
        }
        ("tick", []) => {
            s.reach = check_coordinator(&client, &s)?;
            tick(db, &host, &s)?
        }
        ("threads", []) => {
            db.migrate(&steps())?;
            json!({"schema": "cpt.desk-threads/1", "items": db.query(sql("SELECT id, title, role, status, turns, updated FROM threads ORDER BY id"), &[])?})
        }
        ("thread", [id]) => {
            db.migrate(&steps())?;
            json!({"schema": "cpt.desk-thread/1", "thread": thread(db, id)?.ok_or_else(|| format!("no thread {id}"))?})
        }
        ("log", n) if n.len() <= 1 => {
            db.migrate(&steps())?;
            let n: i64 = n.first().map_or(Ok(20), |x| x.parse()).map_err(|_| "log [n]")?;
            let mut items = db.query(sql("SELECT seq, at, who, text FROM log ORDER BY seq DESC LIMIT ?1"), &[json!(n.clamp(1, 500))])?;
            items.reverse();
            json!({"schema": "cpt.desk-log/1", "items": items})
        }
        ("close", [id]) => {
            db.migrate(&steps())?;
            let done = apply(db, &s, &Action::Close { thread: id.clone() })?;
            if done.is_ok() {
                // The coordinator hears of it at its next turn (see `by_hand`).
                log(db, BY_HAND, &format!("closed {id} at the desk's command line"))?;
            }
            json!({"schema": "cpt.desk-close/1", "thread": id, "closed": done.is_ok(), "why": done.err()})
        }
        _ => return Err(usage.into()),
    };
    println!("{out}");
    Ok(std::process::ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpt_client::local::Local;
    use std::cell::RefCell;

    /// An agent that answers from a script, by role, and remembers what it was told.
    struct Scripted {
        answers: RefCell<Vec<(String, String)>>,
        told: RefCell<Vec<(String, Option<String>, String)>>,
        holds: Vec<String>,
    }

    impl Scripted {
        fn new(answers: &[(&str, &str)]) -> Scripted {
            Scripted {
                answers: RefCell::new(answers.iter().rev().map(|(r, a)| (r.to_string(), a.to_string())).collect()),
                told: RefCell::new(Vec::new()),
                holds: Vec::new(),
            }
        }
    }

    impl Agent for Scripted {
        fn turn(&self, role: &str, resume: Option<&str>, text: &str) -> Result<Turned> {
            self.told.borrow_mut().push((role.into(), resume.map(str::to_owned), text.into()));
            let (r, a) = self.answers.borrow_mut().pop().ok_or("no more answers")?;
            assert_eq!(r, role, "turn for {role}, script has {r}: {text}");
            if a == "!fail" {
                return Ok(Turned { answer: String::new(), conversation: None, error: Some("refused".into()) });
            }
            Ok(Turned { answer: a, conversation: Some(format!("conv-{role}")), error: None })
        }
    }

    impl Host for Scripted {
        fn holds(&self) -> Result<Vec<String>> {
            Ok(self.holds.clone())
        }
    }

    fn settings() -> Settings {
        Settings::from(&json!({"compartment": "tenant", "roles": ["writer"], "max_open": 2, "max_turns": 2, "daily_turns": 3})).unwrap()
    }

    fn db() -> Local {
        Local::new(&steps())
    }

    fn status(db: &Local, id: &str) -> String {
        thread(db, id).unwrap().unwrap()["status"].as_str().unwrap().to_owned()
    }

    #[test]
    fn the_person_talks_to_one_desk_that_opens_runs_and_reports_threads() {
        let db = db();
        let s = settings();
        let host = Scripted::new(&[
            ("coordinator", r#"Sure. {"reply": "I'll have a writer draft it.", "actions": [{"open": {"title": "Draft", "role": "writer", "goal": "Draft the memo"}}]}"#),
            ("writer", "Drafted work/memo.md. Left: numbers. Need: nothing."),
            ("coordinator", r#"{"reply": "The draft is in work/memo.md.", "actions": []}"#),
        ]);
        let a = say(&db, &host, &s, "Write the memo").unwrap();
        assert_eq!(a["reply"], "I'll have a writer draft it.");
        assert_eq!(a["ran"][0]["thread"], "t1");
        assert_eq!(a["report"], "The draft is in work/memo.md.");
        assert_eq!(status(&db, "t1"), "idle");
        let told = host.told.borrow();
        // The thread got its goal; the coordinator saw the thread's report, in its own conversation.
        assert!(told[1].2.contains("Draft the memo") && told[1].1.is_none());
        assert!(told[2].2.contains("Drafted work/memo.md") && told[2].1.as_deref() == Some("conv-coordinator"));
        drop(told);

        // The next message continues the same thread, in the thread's conversation.
        let host = Scripted::new(&[
            ("coordinator", r#"{"reply": "On it.", "actions": [{"continue": {"thread": "t1", "say": "Add the numbers"}}]}"#),
            ("writer", "Added the numbers."),
            ("coordinator", r#"{"reply": "Done.", "actions": [{"close": {"thread": "t1"}}]}"#),
        ]);
        let a = say(&db, &host, &s, "Add the numbers").unwrap();
        assert_eq!(host.told.borrow()[1].1.as_deref(), Some("conv-writer"));
        // A report does not close the thread that made it: the person may follow up.
        assert!(a["queued"][0]["refused"].as_str().unwrap().contains("person says"), "{a}");
        assert_eq!(status(&db, "t1"), "idle");

        // The person's word does.
        let host = Scripted::new(&[("coordinator", r#"{"reply": "Closed.", "actions": [{"close": {"thread": "t1"}}]}"#)]);
        say(&db, &host, &s, "That's all, thanks").unwrap();
        assert_eq!(status(&db, "t1"), "closed");
        let log = db.query(sql("SELECT who FROM log ORDER BY seq"), &[]).unwrap();
        let who: Vec<&str> = log.iter().map(|r| r["who"].as_str().unwrap()).collect();
        assert_eq!(who, ["person", "desk", "thread:t1", "desk", "person", "desk", "thread:t1", "desk", "person", "desk"]);
    }

    #[test]
    fn the_coordinator_cannot_go_beyond_what_the_desk_allows() {
        let db = db();
        let s = settings();
        let host = Scripted::new(&[
            (
                "coordinator",
                r#"{"reply": "ok", "actions": [
                    {"open": {"title": "A", "role": "admin", "goal": "x"}},
                    {"open": {"title": "B", "role": "writer", "goal": "x"}},
                    {"open": {"title": "C", "role": "writer", "goal": "x"}},
                    {"open": {"title": "D", "role": "writer", "goal": "x"}},
                    {"continue": {"thread": "t9", "say": "x"}},
                    {"delete": {"thread": "t1"}},
                    {"close": {"thread": "t1"}}]}"#,
            ),
            ("writer", "b"),
            ("writer", "c"),
            ("coordinator", r#"{"reply": "two ran"}"#),
        ]);
        let a = say(&db, &host, &s, "go").unwrap();
        let refused: Vec<&str> = a["actions"].as_array().unwrap().iter().filter_map(|x| x["refused"].as_str()).collect();
        // A role not listed, past max_open, an unknown thread, an unknown action, past six.
        assert_eq!(refused.len(), 5, "{refused:?}");
        assert!(refused[0].contains("admin") && refused[1].contains("max_open") && refused[2].contains("t9"));
        assert_eq!(a["ran"].as_array().unwrap().len(), 2);
        // An answer that is not JSON is a reply, with no actions.
        assert_eq!(plan_of("just words"), ("just words".to_owned(), vec![]));
    }

    #[test]
    fn turns_are_bounded_per_message_and_per_day_and_the_rest_waits_for_a_tick() {
        let db = db();
        let mut s = settings();
        s.max_open = 5;
        s.max_turns = 1;
        let open3 = r#"{"reply": "three", "actions": [
            {"open": {"title": "A", "role": "writer", "goal": "a"}},
            {"open": {"title": "B", "role": "writer", "goal": "b"}},
            {"open": {"title": "C", "role": "writer", "goal": "c"}}]}"#;
        let host = Scripted::new(&[("coordinator", open3), ("writer", "a done"), ("coordinator", r#"{"reply": "1 of 3"}"#)]);
        say(&db, &host, &s, "three things").unwrap();
        assert_eq!((status(&db, "t1").as_str(), status(&db, "t2").as_str()), ("idle", "queued"));
        let host = Scripted::new(&[("writer", "b done"), ("coordinator", r#"{"reply": "2 of 3"}"#)]);
        let t = tick(&db, &host, &s).unwrap();
        assert_eq!(t["ran"][0]["thread"], "t2");
        let host = Scripted::new(&[("writer", "c done"), ("coordinator", r#"{"reply": "3 of 3"}"#)]);
        tick(&db, &host, &s).unwrap();
        // daily_turns = 3 is used up: the next tick runs nothing and says why.
        let host = Scripted::new(&[("coordinator", r#"{"reply": "again", "actions": [{"continue": {"thread": "t1", "say": "more"}}]}"#)]);
        let a = say(&db, &host, &s, "more").unwrap();
        assert!(a["ran"][0]["note"].as_str().unwrap().contains("daily_turns"));
        assert_eq!(status(&db, "t1"), "queued");
    }

    #[test]
    fn holds_and_a_busy_lane_stop_the_desk_and_a_cut_off_turn_is_not_rerun() {
        let db = db();
        let s = settings();
        let mut host = Scripted::new(&[]);
        host.holds = vec!["ext:desk/tenant".into()];
        assert!(say(&db, &host, &s, "x").unwrap_err().to_string().contains("held"));
        assert_eq!(tick(&db, &host, &s).unwrap()["held"], "ext:desk/tenant");

        // A hold on one thread: that thread waits, the desk goes on.
        let mut host = Scripted::new(&[
            ("coordinator", r#"{"reply": "ok", "actions": [{"open": {"title": "A", "role": "writer", "goal": "a"}}]}"#),
            ("coordinator", r#"{"reply": "t1 is held"}"#),
        ]);
        host.holds = vec!["ext:desk/tenant/t1".into()];
        let a = say(&db, &host, &s, "x").unwrap();
        assert_eq!(a["ran"][0]["held"], "ext:desk/tenant/t1");
        assert_eq!(status(&db, "t1"), "queued");

        // Another process holds the lane: busy.
        let lane = Lane::take(&db).unwrap().unwrap();
        assert_eq!(tick(&db, &Scripted::new(&[]), &s).unwrap()["busy"], true);
        drop(lane);

        // A turn whose process was killed: interrupted, and only a continue runs it again.
        db.tx(&[Statement::new(sql("UPDATE threads SET status = 'running', claim = 'gone', claim_until = 1 WHERE id = 't1'"))]).unwrap();
        let t = tick(&db, &Scripted::new(&[]), &s).unwrap();
        assert_eq!(t["ran"], json!([]));
        assert_eq!(status(&db, "t1"), "interrupted");
        // A failed turn is recorded as failed, for the coordinator to see.
        let host = Scripted::new(&[
            ("coordinator", r#"{"reply": "retry", "actions": [{"continue": {"thread": "t1", "say": "again"}}]}"#),
            ("writer", "!fail"),
            ("coordinator", r#"{"reply": "it failed"}"#),
        ]);
        say(&db, &host, &s, "retry").unwrap();
        assert_eq!(status(&db, "t1"), "failed");
    }

    #[test]
    fn the_coordinator_hears_what_the_person_did_by_hand_once() {
        let db = db();
        let s = settings();
        let host = Scripted::new(&[
            ("coordinator", r#"{"reply": "ok", "actions": [{"open": {"title": "A", "role": "writer", "goal": "x"}}]}"#),
            ("writer", "done"),
            ("coordinator", r#"{"reply": "done"}"#),
        ]);
        say(&db, &host, &s, "go").unwrap();
        apply(&db, &s, &Action::Close { thread: "t1".into() }).unwrap().unwrap();
        log(&db, BY_HAND, "closed t1 at the desk's command line").unwrap();
        let host = Scripted::new(&[("coordinator", r#"{"reply": "noted"}"#), ("coordinator", r#"{"reply": "again"}"#)]);
        say(&db, &host, &s, "status?").unwrap();
        say(&db, &host, &s, "and now?").unwrap();
        let told = host.told.borrow();
        assert!(told[0].2.contains("the person by hand: closed t1"), "{}", told[0].2);
        assert!(!told[1].2.contains("by hand"), "{}", told[1].2);
    }

    #[test]
    fn a_roles_reach_reads_from_its_label() {
        assert_eq!(reach_of("writer", &json!({"write": ["work"], "shell": false})), "writer: writes work/; no shell");
        assert_eq!(reach_of("ops", &json!({"write": [], "shell": true})), "ops: writes nothing; has a shell");
    }

    #[test]
    fn the_settings_keep_the_coordinator_out_of_the_thread_roles() {
        assert!(Settings::from(&json!({"compartment": "c", "roles": ["coordinator"]})).is_err());
        assert!(Settings::from(&json!({"compartment": "c", "roles": []})).is_err());
        assert!(Settings::from(&json!({"compartment": "c", "roles": ["w"], "max_turns": 0})).is_err());
        assert!(Settings::from(&json!({"compartment": "c", "roles": ["w"]})).is_ok());
    }
}
