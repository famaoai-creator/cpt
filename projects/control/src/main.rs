#![forbid(unsafe_code)]

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::error::Error;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const DDL: &str = "
CREATE TABLE projects (
    id TEXT PRIMARY KEY, tenant TEXT NOT NULL, organization TEXT NOT NULL,
    compartment TEXT NOT NULL, managed_root TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE charters (
    id TEXT PRIMARY KEY, project TEXT NOT NULL REFERENCES projects(id), role TEXT NOT NULL,
    llm TEXT NOT NULL, expires INTEGER NOT NULL, max_launches INTEGER NOT NULL CHECK(max_launches > 0),
    by_actor TEXT NOT NULL, revoked INTEGER
) WITHOUT ROWID;
CREATE TABLE approvals (
    reference TEXT PRIMARY KEY, charter TEXT NOT NULL REFERENCES charters(id),
    expires INTEGER NOT NULL, by_actor TEXT NOT NULL, task_sha256 TEXT NOT NULL, revoked INTEGER,
    run TEXT UNIQUE, started INTEGER
) WITHOUT ROWID;
CREATE INDEX approvals_by_charter_on_run ON approvals(charter) WHERE run IS NOT NULL;
PRAGMA user_version = 1;";

const WORK_REGISTRY: &str = "
CREATE TABLE project_work (
    managed_root TEXT NOT NULL, compartment TEXT NOT NULL, work TEXT NOT NULL,
    opened_sha256 TEXT NOT NULL, project TEXT NOT NULL REFERENCES projects(id),
    by_actor TEXT NOT NULL, bound_at INTEGER NOT NULL,
    PRIMARY KEY (managed_root, compartment, work)
) WITHOUT ROWID;
CREATE INDEX project_work_by_project ON project_work(project, work);
PRAGMA user_version = 2;";

const WORK_APPROVALS: &str = "
CREATE TABLE approval_work (
    reference TEXT PRIMARY KEY REFERENCES approvals(reference),
    work TEXT NOT NULL, opened_sha256 TEXT NOT NULL
) WITHOUT ROWID;
PRAGMA user_version = 3;";

#[derive(Deserialize)]
struct Request {
    schema: String,
    point: Point,
    compartment: String,
    managed_root: PathBuf,
    #[serde(rename = "ref")]
    reference: Option<String>,
    run: Option<String>,
    role: Option<String>,
    llm: Option<String>,
    #[serde(default)]
    reach: Value,
    task_sha256: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Point {
    Launch,
    Tool,
}

fn now() -> Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_secs()
        .try_into()?)
}

fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn database(path: &Path, init: bool) -> Result<Connection> {
    let base = path
        .parent()
        .ok_or("database has no parent directory")?
        .canonicalize()?;
    if !path.is_absolute()
        || path.is_symlink()
        || cpt_client::layout::ruled_by_cpt(&base)?
    {
        return Err(
            "use an absolute database path in an operator-only directory outside CPT trees".into(),
        );
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let mut db = Connection::open_with_flags(
        path,
        if init {
            flags | OpenFlags::SQLITE_OPEN_CREATE
        } else {
            flags
        },
    )?;
    db.busy_timeout(Duration::from_millis(250))?;
    db.pragma_update(None, "foreign_keys", true)?;
    if init {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if tx.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))? == 0 {
            tx.execute_batch(DDL)?;
        }
        tx.commit()?;
    }
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))? == 1 {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if tx.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))? == 1 {
            tx.execute_batch(WORK_REGISTRY)?;
        }
        tx.commit()?;
    }
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))? == 2 {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if tx.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))? == 2 {
            tx.execute_batch(WORK_APPROVALS)?;
        }
        tx.commit()?;
    }
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))? != 3 {
        return Err("unrecognized control database version".into());
    }
    Ok(db)
}

fn decide(db: &Connection, req: &Request, time: i64) -> Result<bool> {
    let (Some(reference), Some(run), Some(role), Some(llm)) =
        (&req.reference, &req.run, &req.role, &req.llm)
    else {
        return Ok(false);
    };
    if req.schema != "cpt.gate/1"
        || ![reference.as_str(), run, role, llm, &req.compartment]
            .into_iter()
            .all(token)
    {
        return Ok(false);
    }
    let Some(root) = req
        .managed_root
        .to_str()
        .filter(|_| req.managed_root.is_absolute())
    else {
        return Ok(false);
    };
    if reference.starts_with("workflow:project:")
        && !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM approval_work WHERE reference=?1)",
            [reference],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Ok(false);
    }
    let inputs = params![reference, run, role, llm, &req.compartment, time, root];
    // The conditional write both acquires the one-shot approval and reserves the charter's
    // launch budget. SQLite serializes competing launch writes.
    match req.point {
        Point::Launch => {
            let Some(task_sha256) = req.task_sha256.as_deref().filter(|hash| valid_hash(hash))
            else {
                return Ok(false);
            };
            Ok(db.execute(
            "UPDATE approvals SET run=?2, started=?6
             WHERE reference=?1 AND run IS NULL AND revoked IS NULL AND expires>?6 AND task_sha256=?8
             AND EXISTS (
                SELECT 1 FROM charters c JOIN projects p ON p.id=c.project
                WHERE c.id=approvals.charter AND c.revoked IS NULL AND c.expires>?6
                AND c.role=?3 AND c.llm=?4 AND p.compartment=?5 AND p.managed_root=?7
                AND NOT EXISTS (
                    SELECT 1 FROM approval_work aw WHERE aw.reference=approvals.reference AND NOT EXISTS (
                        SELECT 1 FROM project_work w WHERE w.managed_root=p.managed_root AND w.compartment=p.compartment
                          AND w.project=p.id AND w.work=aw.work AND w.opened_sha256=aw.opened_sha256
                    )
                )
                AND c.max_launches > (SELECT count(*) FROM approvals used
                    WHERE used.charter=c.id AND used.run IS NOT NULL)
             )",
            params![reference, run, role, llm, &req.compartment, time, root, task_sha256],
        )? == 1)
        }
        Point::Tool => {
            // This deployment profile handles local file work. Socket/HTTP/MCP and shell
            // operations need their own governed route.
            let Some(reach) = req.reach.as_object() else {
                return Ok(false);
            };
            if reach.len() != 1
                || !reach
                    .get("files")
                    .and_then(Value::as_array)
                    .is_some_and(|files| !files.is_empty())
            {
                return Ok(false);
            }
            Ok(db.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM approvals a JOIN charters c ON c.id=a.charter
                      JOIN projects p ON p.id=c.project
                    WHERE a.reference=?1 AND a.run=?2 AND c.role=?3 AND c.llm=?4
                      AND p.compartment=?5 AND p.managed_root=?7 AND a.expires>?6 AND c.expires>?6
                      AND a.revoked IS NULL AND c.revoked IS NULL
                      AND NOT EXISTS (
                          SELECT 1 FROM approval_work aw WHERE aw.reference=a.reference AND NOT EXISTS (
                              SELECT 1 FROM project_work w WHERE w.managed_root=p.managed_root AND w.compartment=p.compartment
                                AND w.project=p.id AND w.work=aw.work AND w.opened_sha256=aw.opened_sha256
                          )
                      )
                 )",
                inputs,
                |row| row.get(0),
            )?)
        }
    }
}

fn positive_expiry(s: &str, time: i64) -> Result<i64> {
    let expiry = s.parse()?;
    if expiry <= time {
        return Err("expiry must be a future Unix timestamp in seconds".into());
    }
    Ok(expiry)
}

fn view(db: &Connection, reference: &str, time: i64, optional: bool) -> Result<Value> {
    db.query_row(
        "SELECT p.tenant,p.organization,p.id,p.compartment,c.id,c.role,c.llm,
            min(a.expires,c.expires),a.by_actor,a.run,a.revoked,c.revoked,a.started,a.task_sha256,
            c.max_launches - (SELECT count(*) FROM approvals used WHERE used.charter=c.id AND used.run IS NOT NULL), p.managed_root,
            aw.work, aw.opened_sha256
         FROM approvals a JOIN charters c ON a.charter=c.id JOIN projects p ON p.id=c.project
            LEFT JOIN approval_work aw ON aw.reference=a.reference
         WHERE a.reference=?1",
        [reference],
        |r| {
            let expires: i64 = r.get(7)?;
            let revoked = r.get::<_, Option<i64>>(10)?.is_some() || r.get::<_, Option<i64>>(11)?.is_some();
            let run: Option<String> = r.get(9)?;
            let remaining: i64 = r.get(14)?;
            Ok(json!({
                "schema": "cpt.control-approval/1", "ref": reference,
                "tenant": r.get::<_, String>(0)?, "organization": r.get::<_, String>(1)?,
                "project": r.get::<_, String>(2)?, "compartment": r.get::<_, String>(3)?,
                "charter": r.get::<_, String>(4)?, "role": r.get::<_, String>(5)?,
                "llm": r.get::<_, String>(6)?, "expires_at": expires, "approved_by": r.get::<_, String>(8)?,
                "run": run, "started_at": r.get::<_, Option<i64>>(12)?, "task_sha256": r.get::<_, String>(13)?,
                "status": if revoked { "revoked" } else if expires <= time { "expired" }
                    else if run.is_some() { "consumed" } else if remaining <= 0 { "budget_exhausted" } else { "approved" },
                "remaining_launches": remaining, "managed_root": r.get::<_, String>(15)?,
                "work": r.get::<_, Option<String>>(16)?, "opened_sha256": r.get::<_, Option<String>>(17)?
            }))
        },
    ).optional()?.map_or_else(
        || if optional { Ok(json!({"schema":"cpt.control-missing/1","ref":reference,"status":"missing"})) }
            else { Err("approval not found".into()) },
        Ok,
    )
}

fn project_info(db: &Connection, id: &str) -> Result<Value> {
    Ok(db.query_row(
        "SELECT managed_root,compartment,tenant,organization FROM projects WHERE id=?1",
        [id],
        |row| {
            Ok(json!({
                "schema":"cpt.control-project/1", "project":id,
                "managed_root":row.get::<_,String>(0)?, "compartment":row.get::<_,String>(1)?,
                "tenant":row.get::<_,String>(2)?, "organization":row.get::<_,String>(3)?
            }))
        },
    )?)
}

fn project_works(db: &Connection, project: &str) -> Result<Value> {
    let (root, compartment): (String, String) = db.query_row(
        "SELECT managed_root,compartment FROM projects WHERE id=?1",
        [project],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut stmt = db.prepare_cached(
        "SELECT work,opened_sha256,by_actor,bound_at FROM project_work WHERE project=?1 ORDER BY work",
    )?;
    let items = stmt
        .query_map([project], |row| {
            Ok(
                json!({"work":row.get::<_,String>(0)?, "opened_sha256":row.get::<_,String>(1)?,
            "bound_by":row.get::<_,String>(2)?, "bound_at":row.get::<_,i64>(3)?}),
            )
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(
        json!({"schema":"cpt.project-works/1","project":project,"compartment":compartment,"managed_root":root,"items":items}),
    )
}

fn bind_work(
    db: &mut Connection,
    project: &str,
    work: &str,
    hash: &str,
    actor: &str,
    time: i64,
) -> Result<Value> {
    if !work
        .strip_prefix('w')
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        || !valid_hash(hash)
    {
        return Err("expected a Work ID and its opening audit hash".into());
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let (root, compartment): (String, String) = tx.query_row(
        "SELECT managed_root,compartment FROM projects WHERE id=?1",
        [project],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let existing: Option<(String, String)> = tx.query_row(
        "SELECT project,opened_sha256 FROM project_work WHERE managed_root=?1 AND compartment=?2 AND work=?3",
        params![root,compartment,work], |row| Ok((row.get(0)?,row.get(1)?)),
    ).optional()?;
    if let Some((owner, opened)) = existing {
        if owner != project || opened != hash {
            return Err("this Work ID already has a different project or opening record".into());
        }
    } else {
        tx.execute(
            "INSERT INTO project_work VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![root, compartment, work, hash, project, actor, time],
        )?;
    }
    tx.commit()?;
    Ok(
        json!({"schema":"cpt.project-work/1","project":project,"compartment":compartment,"managed_root":root,
        "work":work,"opened_sha256":hash}),
    )
}

struct WorkApproval<'a> {
    project: &'a str,
    role: &'a str,
    work: &'a str,
    opening: &'a str,
    reference: &'a str,
    charter: &'a str,
    actor: &'a str,
    task_sha256: &'a str,
    expires: i64,
}

fn approve_work(db: &mut Connection, a: WorkApproval<'_>, time: i64) -> Result<Value> {
    if !valid_hash(a.task_sha256) || !valid_hash(a.opening) {
        return Err("planned task and Work opening hashes must be lowercase SHA-256".into());
    }
    let identity = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(a.project, a.opening))?)
    );
    let prefix = format!("workflow:project:{identity}:");
    if !a.reference.strip_prefix(&prefix).is_some_and(|nonce| {
        nonce.len() == 32
            && nonce
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }) {
        return Err("execution reference is not bound to this project and Work opening".into());
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let existing = view(&tx, a.reference, time, true)?;
    if existing["schema"] != "cpt.control-missing/1" {
        if existing["project"] == a.project
            && existing["role"] == a.role
            && existing["work"] == a.work
            && existing["opened_sha256"] == a.opening
            && existing["charter"] == a.charter
            && existing["approved_by"] == a.actor
            && existing["task_sha256"] == a.task_sha256
            && existing["expires_at"] == a.expires
        {
            return Ok(existing);
        }
        return Err("this execution reference already has a different approval".into());
    }
    let inserted = tx.execute(
        "INSERT INTO approvals(reference,charter,expires,by_actor,task_sha256)
         SELECT ?1,c.id,?2,?3,?4 FROM charters c JOIN projects p ON p.id=c.project
            JOIN project_work w ON w.project=p.id AND w.managed_root=p.managed_root AND w.compartment=p.compartment
         WHERE c.id=?5 AND p.id=?6 AND c.role=?7 AND w.work=?8 AND w.opened_sha256=?9
               AND c.expires>=?2 AND c.revoked IS NULL",
        params![a.reference, a.expires, a.actor, a.task_sha256, a.charter, a.project, a.role, a.work, a.opening],
    )?;
    if inserted != 1 {
        return Err(
            "Charter, planned role and registered Work must belong to the same project".into(),
        );
    }
    tx.execute(
        "INSERT INTO approval_work VALUES (?1,?2,?3)",
        params![a.reference, a.work, a.opening],
    )?;
    let receipt = view(&tx, a.reference, time, false)?;
    tx.commit()?;
    Ok(receipt)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = match args.as_slice() {
        [flag, _, verb, ..] if flag == "--settings" && verb == "gate" => {
            // cpt calls the gate inside a session's tool calls, where `cpt settings` is the
            // operator's only and refused: the gate names its database directly.
            return Err("the gate names its database directly in gate.toml: cpt-control gate <absolute-db>".into());
        }
        [flag, cpt, verb, rest @ ..] if flag == "--settings" => {
            let settings = cpt_client::Cpt::new(cpt).extension_settings("control")?;
            let mut configured = vec![
                verb.clone(),
                cpt_client::Cpt::path_setting(&settings, "database")?.into(),
            ];
            configured.extend_from_slice(rest);
            configured
        }
        _ => args,
    };
    let [verb, path, tail @ ..] = args.as_slice() else {
        return Err("usage: cpt-control <init|project|project-works|bind-work|charter|approve|revoke|status|gate> <absolute-db> [...]".into());
    };
    if [
        "CPT_SESSION",
        "CPT_RUN",
        "CPT_ROOT",
        "CPT_ROLE",
        "CPT_AGENT_HOME",
    ]
    .into_iter()
    .any(|key| std::env::var_os(key).is_some())
    {
        return Err("control requires an operator process".into());
    }
    let time = now()?;
    let mut db = database(Path::new(path), verb == "init" && tail.is_empty())?;
    if verb == "gate" && tail.is_empty() {
        const MAX_REQUEST: u64 = 64 * 1024;
        let mut input = Vec::new();
        io::stdin()
            .lock()
            .take(MAX_REQUEST + 1)
            .read_to_end(&mut input)?;
        if input.len() as u64 > MAX_REQUEST {
            return Err("gate request exceeds the input limit".into());
        }
        let req: Request = serde_json::from_slice(&input)?;
        if decide(&db, &req, time)? {
            println!("{}", json!({"decision": "allow"}));
        } else {
            println!(
                "{}",
                json!({"decision": "deny", "reason": "no matching current business authority or the operation is outside the local-work profile"})
            );
        }
        return Ok(());
    }
    if !tail.iter().enumerate().all(|(index, part)| {
        (verb == "project" && index == 4) || (verb == "work-owner" && index == 0) || token(part)
    }) {
        return Err("expected identifiers or numeric values up to 128 ASCII characters".into());
    }
    let result = match (verb.as_str(), tail) {
        ("init", []) => json!({"schema":"cpt.control/1","initialized":true}),
        ("project", [id, tenant, organization, compartment, managed_root]) => {
            let root = Path::new(managed_root).canonicalize()?;
            if !cpt_client::layout::is_managed_root(&root)? {
                return Err("project must refer to the outermost CPT managed root".into());
            }
            let root = root.to_str().ok_or("managed root must be UTF-8")?;
            db.execute(
                "INSERT INTO projects VALUES(?1,?2,?3,?4,?5)",
                params![id, tenant, organization, compartment, root],
            )?;
            json!({"schema":"cpt.control/1","project":id,"compartment":compartment,"managed_root":root})
        }
        ("project-info", [project]) => project_info(&db, project)?,
        ("project-works", [project]) => project_works(&db, project)?,
        ("work-owner", [root, compartment, work]) => {
            let root = Path::new(root).canonicalize()?;
            let root = root.to_str().ok_or("managed root must be UTF-8")?;
            let record: Option<Value> = db.query_row(
                "SELECT project,opened_sha256 FROM project_work WHERE managed_root=?1 AND compartment=?2 AND work=?3",
                params![root, compartment, work], |row| Ok(json!({"project":row.get::<_,String>(0)?, "opened_sha256":row.get::<_,String>(1)?})),
            ).optional()?;
            json!({"schema":"cpt.work-owner/1","work":work,"binding":record})
        }
        ("bind-work", [project, work, hash, actor]) => {
            bind_work(&mut db, project, work, hash, actor, time)?
        }
        ("charter", [id, project, role, llm, expires, limit, actor]) => {
            db.execute(
                "INSERT INTO charters VALUES(?1,?2,?3,?4,?5,?6,?7,NULL)",
                params![
                    id,
                    project,
                    role,
                    llm,
                    positive_expiry(expires, time)?,
                    limit.parse::<u32>()?,
                    actor
                ],
            )?;
            json!({"schema":"cpt.control/1","charter":id})
        }
        ("approve", [reference, charter, expires, actor, task_sha256]) => {
            if reference.starts_with("workflow:project:") {
                return Err("project execution references require a Work-bound approval".into());
            }
            if !valid_hash(task_sha256) {
                return Err("invalid task SHA-256".into());
            }
            let expires = positive_expiry(expires, time)?;
            if db.execute(
                "INSERT INTO approvals(reference,charter,expires,by_actor,task_sha256)
                 SELECT ?1,id,?3,?4,?5 FROM charters WHERE id=?2 AND expires>=?3 AND revoked IS NULL",
                params![reference, charter, expires, actor, task_sha256],
            )? != 1
            {
                return Err("approval must fit an active charter's expiry".into());
            }
            view(&db, reference, time, false)?
        }
        (
            "approve-work",
            [project, role, work, opening, reference, charter, actor, task_sha256, expires],
        ) => {
            let expiry = positive_expiry(expires, time)?;
            approve_work(
                &mut db,
                WorkApproval {
                    project,
                    role,
                    work,
                    opening,
                    reference,
                    charter,
                    actor,
                    task_sha256,
                    expires: expiry,
                },
                time,
            )?
        }
        ("revoke", [kind, id]) => {
            let sql = match kind.as_str() {
                "approval" => {
                    "UPDATE approvals SET revoked=coalesce(revoked,?2) WHERE reference=?1"
                }
                "charter" => "UPDATE charters SET revoked=coalesce(revoked,?2) WHERE id=?1",
                _ => return Err("revoke expects approval or charter".into()),
            };
            if db.execute(sql, params![id, time])? != 1 {
                return Err("record to revoke does not exist".into());
            }
            json!({"schema":"cpt.control/1","revoked":id,"kind":kind})
        }
        ("status" | "lookup", [reference]) => view(&db, reference, time, verb == "lookup")?,
        _ => return Err("invalid control command or arguments".into()),
    };
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_binds_scope_task_run_and_budget_and_revocation_takes_effect() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(DDL).unwrap();
        db.execute_batch(WORK_REGISTRY).unwrap();
        db.execute_batch(WORK_APPROVALS).unwrap();
        let root = std::env::temp_dir();
        db.execute(
            "INSERT INTO projects VALUES('p','t','o','a',?1)",
            [root.to_str().unwrap()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO charters VALUES('pilot','p','writer','local',100,1,'owner',NULL)",
            [],
        )
        .unwrap();
        let hash = "a".repeat(64);
        db.execute(
            "INSERT INTO approvals(reference,charter,expires,by_actor,task_sha256)
            VALUES('one','pilot',80,'reviewer',?1),('two','pilot',80,'reviewer',?1)",
            [&hash],
        )
        .unwrap();
        let mut request = Request {
            schema: "cpt.gate/1".into(),
            point: Point::Launch,
            compartment: "a".into(),
            managed_root: root.clone(),
            role: Some("writer".into()),
            llm: Some("local".into()),
            run: Some("run-one".into()),
            reference: Some("one".into()),
            reach: json!({"files":[{"access":"read","path":"note"}]}),
            task_sha256: Some("b".repeat(64)),
        };
        assert!(!decide(&db, &request, 70).unwrap());
        request.task_sha256 = Some(hash);
        request.managed_root = root.join("other");
        assert!(!decide(&db, &request, 70).unwrap());
        request.managed_root = root;
        assert!(decide(&db, &request, 70).unwrap());
        assert!(!decide(&db, &request, 71).unwrap());
        request.run = Some("run-two".into());
        request.reference = Some("two".into());
        assert!(!decide(&db, &request, 71).unwrap());
        request.point = Point::Tool;
        request.reference = Some("one".into());
        assert!(!decide(&db, &request, 71).unwrap());
        request.run = Some("run-one".into());
        assert!(decide(&db, &request, 71).unwrap());
        assert!(!decide(&db, &request, 80).unwrap());
        request.reach = json!({"connection":"mail"});
        assert!(!decide(&db, &request, 71).unwrap());
        request.reach = json!({"files":[{"access":"read","path":"note"}]});
        db.execute("UPDATE charters SET revoked=72 WHERE id='pilot'", [])
            .unwrap();
        assert!(!decide(&db, &request, 72).unwrap());
    }
    #[test]
    fn project_binding_is_idempotent_and_excludes_other_projects_in_the_same_compartment() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(DDL).unwrap();
        db.execute_batch(WORK_REGISTRY).unwrap();
        db.execute_batch(WORK_APPROVALS).unwrap();
        db.execute(
            "INSERT INTO projects VALUES('one','t','o','a','/tree'),('two','t','o','a','/tree')",
            [],
        )
        .unwrap();
        let original = "a".repeat(64);
        let bound = bind_work(&mut db, "one", "w1", &original, "person", 20).unwrap();
        assert_eq!(
            bind_work(&mut db, "one", "w1", &original, "person", 30).unwrap(),
            bound
        );
        assert!(bind_work(&mut db, "two", "w1", &original, "person", 30).is_err());
        assert!(bind_work(&mut db, "one", "w1", &"b".repeat(64), "person", 30).is_err());
        let one = project_works(&db, "one").unwrap();
        assert_eq!(one["items"][0]["bound_at"], 20);
        assert_eq!(project_works(&db, "two").unwrap()["items"], json!([]));
    }
    #[test]
    fn project_approval_rejects_another_work_identity_and_persists_idempotently() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(DDL).unwrap();
        db.execute_batch(WORK_REGISTRY).unwrap();
        db.execute_batch(WORK_APPROVALS).unwrap();
        // An absolute path on this OS (on Windows, /tree has no drive and is not one).
        let root = if cfg!(windows) { r"C:\tree" } else { "/tree" };
        db.execute(&format!("INSERT INTO projects VALUES('p','t','o','tenant','{root}'),('other','t','o','tenant','{root}')"), []).unwrap();
        db.execute(
            "INSERT INTO charters VALUES('pilot','p','writer','local',100,2,'operator',NULL),
            ('wrong','other','writer','local',100,2,'operator',NULL)",
            [],
        )
        .unwrap();
        let opening = "a".repeat(64);
        let task = "c".repeat(64);
        bind_work(&mut db, "p", "w1", &opening, "operator", 10).unwrap();
        let identity = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&("p", &opening)).unwrap())
        );
        let reference = format!("workflow:project:{identity}:{}", "f".repeat(32));
        let issue = |project, charter, role| WorkApproval {
            project,
            role,
            work: "w1",
            opening: &opening,
            reference: &reference,
            charter,
            actor: "operator",
            task_sha256: &task,
            expires: 80,
        };
        assert!(approve_work(&mut db, issue("other", "wrong", "writer"), 40).is_err());
        assert!(approve_work(&mut db, issue("p", "pilot", "reader"), 40).is_err());
        let receipt = approve_work(&mut db, issue("p", "pilot", "writer"), 40).unwrap();
        assert_eq!(receipt["work"], "w1");
        assert_eq!(receipt["opened_sha256"], opening);
        assert_eq!(
            approve_work(&mut db, issue("p", "pilot", "writer"), 40).unwrap(),
            receipt
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM approvals", [], |row| row
                .get::<_, u64>(0))
                .unwrap(),
            1
        );
        let req = Request {
            schema: "cpt.gate/1".into(),
            point: Point::Launch,
            compartment: "tenant".into(),
            managed_root: PathBuf::from(root),
            reference: Some(reference),
            run: Some("run-1".into()),
            role: Some("writer".into()),
            llm: Some("local".into()),
            reach: Value::Null,
            task_sha256: Some(task),
        };
        assert!(decide(&db, &req, 41).unwrap());
        assert!(!decide(&db, &req, 42).unwrap());
    }
}
