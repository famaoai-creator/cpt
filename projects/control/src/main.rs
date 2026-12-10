#![forbid(unsafe_code)]
//! CPT Control: business projects, charters and one-time approvals, decided by cpt's gate.
//!
//! Its tables are in the store cpt gives it (`cpt store`, extension `control`, the operator's
//! scope): the operator's commands migrate and write them; the gate, which cpt starts inside a
//! session's tool calls, reads them with the grant cpt gives each start of it, and consumes an
//! approval at launch (the only point where the grant writes).

use cpt_client::{Db, Sql, Statement, OPERATOR};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::error::Error;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The extension's name, as the person registers it (`<config>/ext/control.toml`).
const EXT: &str = "control";

/// SQLite's text and PostgreSQL's from one (`?N` → `$N`, no `WITHOUT ROWID`).
fn sql(text: &str) -> Sql {
    Sql::numbered(text)
}

/// The steps of the tables, in order. A step that ran may not change: add one.
fn steps() -> Vec<(i64, Sql)> {
    vec![
        (
            1,
            sql("CREATE TABLE projects (
                id TEXT PRIMARY KEY, tenant TEXT NOT NULL, organization TEXT NOT NULL,
                compartment TEXT NOT NULL, managed_root TEXT NOT NULL
            ) WITHOUT ROWID;
            CREATE TABLE charters (
                id TEXT PRIMARY KEY, project TEXT NOT NULL REFERENCES projects(id), role TEXT NOT NULL,
                llm TEXT NOT NULL, expires BIGINT NOT NULL, max_launches BIGINT NOT NULL CHECK(max_launches > 0),
                by_actor TEXT NOT NULL, revoked BIGINT
            ) WITHOUT ROWID;
            CREATE TABLE approvals (
                reference TEXT PRIMARY KEY, charter TEXT NOT NULL REFERENCES charters(id),
                expires BIGINT NOT NULL, by_actor TEXT NOT NULL, task_sha256 TEXT NOT NULL, revoked BIGINT,
                run TEXT UNIQUE, started BIGINT
            ) WITHOUT ROWID;
            CREATE INDEX approvals_by_charter_on_run ON approvals(charter) WHERE run IS NOT NULL;"),
        ),
        (
            2,
            sql("CREATE TABLE project_work (
                managed_root TEXT NOT NULL, compartment TEXT NOT NULL, work TEXT NOT NULL,
                opened_sha256 TEXT NOT NULL, project TEXT NOT NULL REFERENCES projects(id),
                by_actor TEXT NOT NULL, bound_at BIGINT NOT NULL,
                PRIMARY KEY (managed_root, compartment, work)
            ) WITHOUT ROWID;
            CREATE INDEX project_work_by_project ON project_work(project, work);"),
        ),
        (
            3,
            sql("CREATE TABLE approval_work (
                reference TEXT PRIMARY KEY REFERENCES approvals(reference),
                work TEXT NOT NULL, opened_sha256 TEXT NOT NULL
            ) WITHOUT ROWID;"),
        ),
    ]
}

/// One statement, its own transaction: whether it changed exactly one row.
fn one(db: &dyn Db, text: &str, params: Vec<Value>) -> Result<bool> {
    let mut s = Statement::new(sql(text)).changed(1);
    for p in params {
        s = s.param(p);
    }
    Ok(db.tx(&[s])?.committed)
}

fn statement(text: &str, params: Vec<Value>) -> Statement {
    params.into_iter().fold(Statement::new(sql(text)), Statement::param)
}

/// A column that SQLite answers 0/1 and PostgreSQL true/false.
fn truth(v: &Value) -> bool {
    v.as_bool().unwrap_or_else(|| v.as_i64() == Some(1))
}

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
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs().try_into()?)
}

fn token(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Every Work an approval was bound to is still bound, with the same opening, to the
/// approval's project (`a`: the approval, `p`: its project).
const WORK_STILL_BOUND: &str = "NOT EXISTS (
    SELECT 1 FROM approval_work aw WHERE aw.reference=a.reference AND NOT EXISTS (
        SELECT 1 FROM project_work w WHERE w.managed_root=p.managed_root AND w.compartment=p.compartment
          AND w.project=p.id AND w.work=aw.work AND w.opened_sha256=aw.opened_sha256
    )
)";

fn decide(db: &dyn Db, req: &Request, time: i64) -> Result<bool> {
    let (Some(reference), Some(run), Some(role), Some(llm)) = (&req.reference, &req.run, &req.role, &req.llm) else {
        return Ok(false);
    };
    if req.schema != "cpt.gate/1" || ![reference.as_str(), run, role, llm, &req.compartment].into_iter().all(token) {
        return Ok(false);
    }
    let Some(root) = req.managed_root.to_str().filter(|_| req.managed_root.is_absolute()) else {
        return Ok(false);
    };
    match req.point {
        Point::Launch => {
            let Some(task_sha256) = req.task_sha256.as_deref().filter(|hash| valid_hash(hash)) else {
                return Ok(false);
            };
            // One conditional write both takes the one-time approval and reserves the
            // charter's launch budget; the store serializes competing launches.
            one(
                db,
                &format!(
                    "UPDATE approvals SET run=?2, started=?6
                     WHERE reference=?1 AND run IS NULL AND revoked IS NULL AND expires>?6 AND task_sha256=?8
                     AND (substr(?1, 1, 17) <> 'workflow:project:' OR EXISTS (SELECT 1 FROM approval_work x WHERE x.reference=?1))
                     AND EXISTS (
                        SELECT 1 FROM approvals a JOIN charters c ON c.id=a.charter JOIN projects p ON p.id=c.project
                        WHERE a.reference=?1 AND c.revoked IS NULL AND c.expires>?6
                        AND c.role=?3 AND c.llm=?4 AND p.compartment=?5 AND p.managed_root=?7
                        AND {WORK_STILL_BOUND}
                        AND c.max_launches > (SELECT count(*) FROM approvals used WHERE used.charter=c.id AND used.run IS NOT NULL)
                     )"
                ),
                vec![json!(reference), json!(run), json!(role), json!(llm), json!(req.compartment), json!(time), json!(root), json!(task_sha256)],
            )
        }
        Point::Tool => {
            // This deployment profile handles local file work. Socket/HTTP/MCP and shell
            // operations need their own governed route.
            let Some(reach) = req.reach.as_object() else {
                return Ok(false);
            };
            if reach.len() != 1 || !reach.get("files").and_then(Value::as_array).is_some_and(|files| !files.is_empty()) {
                return Ok(false);
            }
            let rows = db.query(
                sql(&format!(
                    "SELECT EXISTS(
                        SELECT 1 FROM approvals a JOIN charters c ON c.id=a.charter JOIN projects p ON p.id=c.project
                        WHERE a.reference=?1 AND a.run=?2 AND c.role=?3 AND c.llm=?4
                          AND p.compartment=?5 AND p.managed_root=?7 AND a.expires>?6 AND c.expires>?6
                          AND a.revoked IS NULL AND c.revoked IS NULL AND {WORK_STILL_BOUND}
                     ) AS allowed"
                )),
                &[json!(reference), json!(run), json!(role), json!(llm), json!(req.compartment), json!(time), json!(root)],
            )?;
            Ok(rows.first().is_some_and(|r| truth(&r["allowed"])))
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

fn view(db: &dyn Db, reference: &str, time: i64, optional: bool) -> Result<Value> {
    let rows = db.query(
        sql("SELECT p.tenant, p.organization, p.id AS project, p.compartment, c.id AS charter, c.role, c.llm,
                CASE WHEN a.expires < c.expires THEN a.expires ELSE c.expires END AS expires,
                a.by_actor, a.run, a.revoked AS approval_revoked, c.revoked AS charter_revoked, a.started, a.task_sha256,
                c.max_launches - (SELECT count(*) FROM approvals used WHERE used.charter=c.id AND used.run IS NOT NULL) AS remaining,
                p.managed_root, aw.work, aw.opened_sha256
             FROM approvals a JOIN charters c ON a.charter=c.id JOIN projects p ON p.id=c.project
                LEFT JOIN approval_work aw ON aw.reference=a.reference
             WHERE a.reference=?1"),
        &[json!(reference)],
    )?;
    let Some(r) = rows.into_iter().next() else {
        return if optional { Ok(json!({"schema":"cpt.control-missing/1","ref":reference,"status":"missing"})) } else { Err("approval not found".into()) };
    };
    let expires = r["expires"].as_i64().ok_or("approval without expiry")?;
    let remaining = r["remaining"].as_i64().unwrap_or_default();
    let revoked = !r["approval_revoked"].is_null() || !r["charter_revoked"].is_null();
    let run = r["run"].clone();
    let status = if revoked {
        "revoked"
    } else if expires <= time {
        "expired"
    } else if !run.is_null() {
        "consumed"
    } else if remaining <= 0 {
        "budget_exhausted"
    } else {
        "approved"
    };
    Ok(json!({
        "schema": "cpt.control-approval/1", "ref": reference,
        "tenant": r["tenant"], "organization": r["organization"], "project": r["project"], "compartment": r["compartment"],
        "charter": r["charter"], "role": r["role"], "llm": r["llm"], "expires_at": expires, "approved_by": r["by_actor"],
        "run": run, "started_at": r["started"], "task_sha256": r["task_sha256"], "status": status,
        "remaining_launches": remaining, "managed_root": r["managed_root"], "work": r["work"], "opened_sha256": r["opened_sha256"]
    }))
}

fn project_row(db: &dyn Db, id: &str) -> Result<Value> {
    db.query(sql("SELECT managed_root, compartment, tenant, organization FROM projects WHERE id=?1"), &[json!(id)])?
        .into_iter()
        .next()
        .ok_or_else(|| format!("no project '{id}'").into())
}

fn project_info(db: &dyn Db, id: &str) -> Result<Value> {
    let p = project_row(db, id)?;
    Ok(json!({
        "schema":"cpt.control-project/1", "project":id, "managed_root":p["managed_root"], "compartment":p["compartment"],
        "tenant":p["tenant"], "organization":p["organization"]
    }))
}

fn project_works(db: &dyn Db, project: &str) -> Result<Value> {
    let p = project_row(db, project)?;
    let items: Vec<Value> = db
        .query(sql("SELECT work, opened_sha256, by_actor, bound_at FROM project_work WHERE project=?1 ORDER BY work"), &[json!(project)])?
        .into_iter()
        .map(|r| json!({"work":r["work"], "opened_sha256":r["opened_sha256"], "bound_by":r["by_actor"], "bound_at":r["bound_at"]}))
        .collect();
    Ok(json!({"schema":"cpt.project-works/1","project":project,"compartment":p["compartment"],"managed_root":p["managed_root"],"items":items}))
}

fn work_owner(db: &dyn Db, root: &str, compartment: &str, work: &str) -> Result<Option<Value>> {
    Ok(db
        .query(
            sql("SELECT project, opened_sha256 FROM project_work WHERE managed_root=?1 AND compartment=?2 AND work=?3"),
            &[json!(root), json!(compartment), json!(work)],
        )?
        .into_iter()
        .next()
        .map(|r| json!({"project":r["project"], "opened_sha256":r["opened_sha256"]})))
}

fn bind_work(db: &dyn Db, project: &str, work: &str, hash: &str, actor: &str, time: i64) -> Result<Value> {
    if !work.strip_prefix('w').is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())) || !valid_hash(hash) {
        return Err("expected a Work ID and its opening audit hash".into());
    }
    let p = project_row(db, project)?;
    let (root, compartment) = (p["managed_root"].as_str().unwrap_or_default(), p["compartment"].as_str().unwrap_or_default());
    // Bound once: a second binding of the same Work keeps the first, then both are compared.
    db.tx(&[statement(
        "INSERT INTO project_work (managed_root, compartment, work, opened_sha256, project, by_actor, bound_at)
         SELECT managed_root, compartment, ?2, ?3, id, ?4, ?5 FROM projects WHERE id=?1
         ON CONFLICT DO NOTHING",
        vec![json!(project), json!(work), json!(hash), json!(actor), json!(time)],
    )])?;
    match work_owner(db, root, compartment, work)? {
        Some(b) if b["project"] == project && b["opened_sha256"] == hash => {}
        _ => return Err("this Work ID already has a different project or opening record".into()),
    }
    Ok(json!({"schema":"cpt.project-work/1","project":project,"compartment":compartment,"managed_root":root,"work":work,"opened_sha256":hash}))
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

impl WorkApproval<'_> {
    /// Whether `existing` (a view) is this approval, recorded before.
    fn same_as(&self, existing: &Value) -> bool {
        existing["project"] == self.project
            && existing["role"] == self.role
            && existing["work"] == self.work
            && existing["opened_sha256"] == self.opening
            && existing["charter"] == self.charter
            && existing["approved_by"] == self.actor
            && existing["task_sha256"] == self.task_sha256
            && existing["expires_at"] == self.expires
    }
}

fn approve_work(db: &dyn Db, a: WorkApproval<'_>, time: i64) -> Result<Value> {
    if !valid_hash(a.task_sha256) || !valid_hash(a.opening) {
        return Err("planned task and Work opening hashes must be lowercase SHA-256".into());
    }
    let identity = format!("{:x}", Sha256::digest(serde_json::to_vec(&(a.project, a.opening))?));
    let prefix = format!("workflow:project:{identity}:");
    if !a.reference.strip_prefix(&prefix).is_some_and(|nonce| nonce.len() == 32 && nonce.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))) {
        return Err("execution reference is not bound to this project and Work opening".into());
    }
    let recorded = |existing: Value| -> Result<Value> {
        if a.same_as(&existing) {
            Ok(existing)
        } else {
            Err("this execution reference already has a different approval".into())
        }
    };
    let existing = view(db, a.reference, time, true)?;
    if existing["schema"] != "cpt.control-missing/1" {
        return recorded(existing);
    }
    // The approval and its Work, together or not at all.
    let done = db.tx(&[
        statement(
            "INSERT INTO approvals (reference, charter, expires, by_actor, task_sha256)
             SELECT ?1, c.id, ?2, ?3, ?4 FROM charters c JOIN projects p ON p.id=c.project
                JOIN project_work w ON w.project=p.id AND w.managed_root=p.managed_root AND w.compartment=p.compartment
             WHERE c.id=?5 AND p.id=?6 AND c.role=?7 AND w.work=?8 AND w.opened_sha256=?9
                   AND c.expires>=?2 AND c.revoked IS NULL",
            vec![
                json!(a.reference),
                json!(a.expires),
                json!(a.actor),
                json!(a.task_sha256),
                json!(a.charter),
                json!(a.project),
                json!(a.role),
                json!(a.work),
                json!(a.opening),
            ],
        )
        .changed(1),
        statement("INSERT INTO approval_work (reference, work, opened_sha256) VALUES (?1, ?2, ?3)", vec![json!(a.reference), json!(a.work), json!(a.opening)]),
    ]);
    match done {
        Ok(t) if t.committed => view(db, a.reference, time, false),
        Ok(_) => Err("Charter, planned role and registered Work must belong to the same project".into()),
        // Recorded by another caller in between: the same approval is that one.
        Err(e) => match view(db, a.reference, time, true)? {
            v if v["schema"] == "cpt.control-missing/1" => Err(e.into()),
            v => recorded(v),
        },
    }
}

const USAGE: &str = "usage: cpt-control [--settings <absolute cpt>] <init|project|project-info|project-works|work-owner|bind-work|charter|approve|approve-work|revoke|status|lookup|gate> [...]";

/// The gate: cpt's request on standard input, the store through the grant in it.
fn gate() -> Result<()> {
    const MAX_REQUEST: u64 = 64 * 1024;
    let mut input = Vec::new();
    io::stdin().lock().take(MAX_REQUEST + 1).read_to_end(&mut input)?;
    if input.len() as u64 > MAX_REQUEST {
        return Err("gate request exceeds the input limit".into());
    }
    let raw: Value = serde_json::from_slice(&input)?;
    let store = cpt_client::Store::for_gate(&raw, OPERATOR)
        .ok_or("cpt gave the gate no store: write store = \"control\" in gate.toml (beside command = [\"cpt-control\", \"gate\"])")?;
    let req: Request = serde_json::from_value(raw)?;
    if decide(&store, &req, now()?)? {
        println!("{}", json!({"decision": "allow"}));
    } else {
        println!("{}", json!({"decision": "deny", "reason": "no matching current business authority or the operation is outside the local-work profile"}));
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (client, args) = match args.as_slice() {
        [flag, cpt, rest @ ..] if flag == "--settings" => (Some(cpt_client::Cpt::new(cpt)), rest.to_vec()),
        _ => (None, args),
    };
    let [verb, tail @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    // The gate is what cpt itself asks inside a session's tool calls, with its grant.
    if verb == "gate" {
        if !tail.is_empty() {
            return Err("the gate takes no arguments: its store comes with cpt's request (store = \"control\" in gate.toml)".into());
        }
        return gate();
    }
    // Everything else is the operator's, as cpt decides it (not from variables a session
    // can remove).
    let client = match client {
        Some(c) => c,
        None => cpt_client::Cpt::installed()?,
    };
    client.require_operator(EXT)?;
    if verb != "work-owner" && tail.first().is_some_and(|a| Path::new(a).is_absolute() && Path::new(a).is_file()) {
        return Err(format!("cpt-control keeps its tables in cpt's store now: drop the database argument ({USAGE})").into());
    }
    let store = client.store(EXT, OPERATOR);
    let db: &dyn Db = &store;
    db.migrate(&steps())?;
    let time = now()?;
    if !tail.iter().enumerate().all(|(index, part)| (verb == "project" && index == 4) || (verb == "work-owner" && index == 0) || token(part)) {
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
            if !one(
                db,
                "INSERT INTO projects VALUES (?1, ?2, ?3, ?4, ?5)",
                vec![json!(id), json!(tenant), json!(organization), json!(compartment), json!(root)],
            )? {
                return Err("the project was not recorded".into());
            }
            json!({"schema":"cpt.control/1","project":id,"compartment":compartment,"managed_root":root})
        }
        ("project-info", [project]) => project_info(db, project)?,
        ("project-works", [project]) => project_works(db, project)?,
        ("work-owner", [root, compartment, work]) => {
            let root = Path::new(root).canonicalize()?;
            let root = root.to_str().ok_or("managed root must be UTF-8")?;
            json!({"schema":"cpt.work-owner/1","work":work,"binding":work_owner(db, root, compartment, work)?})
        }
        ("bind-work", [project, work, hash, actor]) => bind_work(db, project, work, hash, actor, time)?,
        ("charter", [id, project, role, llm, expires, limit, actor]) => {
            let (expires, limit) = (positive_expiry(expires, time)?, limit.parse::<u32>()?);
            if !one(
                db,
                "INSERT INTO charters (id, project, role, llm, expires, max_launches, by_actor, revoked) SELECT ?1, id, ?3, ?4, ?5, ?6, ?7, NULL FROM projects WHERE id=?2",
                vec![json!(id), json!(project), json!(role), json!(llm), json!(expires), json!(limit), json!(actor)],
            )? {
                return Err(format!("no project '{project}'").into());
            }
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
            if !one(
                db,
                "INSERT INTO approvals (reference, charter, expires, by_actor, task_sha256)
                 SELECT ?1, id, ?3, ?4, ?5 FROM charters WHERE id=?2 AND expires>=?3 AND revoked IS NULL",
                vec![json!(reference), json!(charter), json!(expires), json!(actor), json!(task_sha256)],
            )? {
                return Err("approval must fit an active charter's expiry".into());
            }
            view(db, reference, time, false)?
        }
        ("approve-work", [project, role, work, opening, reference, charter, actor, task_sha256, expires]) => {
            let expires = positive_expiry(expires, time)?;
            approve_work(db, WorkApproval { project, role, work, opening, reference, charter, actor, task_sha256, expires }, time)?
        }
        ("revoke", [kind, id]) => {
            let text = match kind.as_str() {
                "approval" => "UPDATE approvals SET revoked=coalesce(revoked, ?2) WHERE reference=?1",
                "charter" => "UPDATE charters SET revoked=coalesce(revoked, ?2) WHERE id=?1",
                _ => return Err("revoke expects approval or charter".into()),
            };
            if !one(db, text, vec![json!(id), json!(time)])? {
                return Err("record to revoke does not exist".into());
            }
            json!({"schema":"cpt.control/1","revoked":id,"kind":kind})
        }
        ("status" | "lookup", [reference]) => view(db, reference, time, verb == "lookup")?,
        _ => return Err(format!("invalid control command or arguments ({USAGE})").into()),
    };
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpt_client::local::Local;

    fn local() -> Local {
        Local::new(&steps())
    }

    fn count(db: &Local, table: &str) -> i64 {
        db.value(&format!("SELECT count(*) FROM {table}")).as_i64().unwrap()
    }

    #[test]
    fn the_sql_is_given_for_both_dialects() {
        let s = sql("SELECT ?1, ?12 FROM t WHERE x = '?' ) WITHOUT ROWID");
        assert_eq!(s.text("sqlite"), Some("SELECT ?1, ?12 FROM t WHERE x = '?' ) WITHOUT ROWID"));
        assert_eq!(s.text("postgres"), Some("SELECT $1, $12 FROM t WHERE x = '?' )"));
        // Every step has both: none is refused on postgres for want of its text.
        assert!(steps().iter().all(|(_, s)| s.text("postgres").is_some_and(|t| !t.contains("WITHOUT ROWID"))));
    }

    #[test]
    fn approval_binds_scope_task_run_and_budget_and_revocation_takes_effect() {
        let db = local();
        let root = std::env::temp_dir();
        let r = root.to_str().unwrap();
        db.exec(&format!("INSERT INTO projects VALUES('p','t','o','a','{r}')"));
        db.exec("INSERT INTO charters VALUES('pilot','p','writer','local',100,1,'owner',NULL)");
        let hash = "a".repeat(64);
        db.exec(&format!("INSERT INTO approvals(reference,charter,expires,by_actor,task_sha256) VALUES('one','pilot',80,'reviewer','{hash}'),('two','pilot',80,'reviewer','{hash}')"));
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
        assert!(!decide(&db, &request, 71).unwrap(), "once");
        request.run = Some("run-two".into());
        request.reference = Some("two".into());
        assert!(!decide(&db, &request, 71).unwrap(), "the charter's one launch is used");
        request.point = Point::Tool;
        request.reference = Some("one".into());
        assert!(!decide(&db, &request, 71).unwrap());
        request.run = Some("run-one".into());
        assert!(decide(&db, &request, 71).unwrap());
        assert!(!decide(&db, &request, 80).unwrap());
        request.reach = json!({"connection":"mail"});
        assert!(!decide(&db, &request, 71).unwrap());
        request.reach = json!({"files":[{"access":"read","path":"note"}]});
        db.exec("UPDATE charters SET revoked=72 WHERE id='pilot'");
        assert!(!decide(&db, &request, 72).unwrap());
    }

    #[test]
    fn project_binding_is_idempotent_and_excludes_other_projects_in_the_same_compartment() {
        let db = local();
        db.exec("INSERT INTO projects VALUES('one','t','o','a','/tree'),('two','t','o','a','/tree')");
        let original = "a".repeat(64);
        let bound = bind_work(&db, "one", "w1", &original, "person", 20).unwrap();
        assert_eq!(bind_work(&db, "one", "w1", &original, "person", 30).unwrap(), bound);
        assert!(bind_work(&db, "two", "w1", &original, "person", 30).is_err());
        assert!(bind_work(&db, "one", "w1", &"b".repeat(64), "person", 30).is_err());
        assert!(bind_work(&db, "nobody", "w2", &original, "person", 30).unwrap_err().to_string().contains("no project"));
        let one = project_works(&db, "one").unwrap();
        assert_eq!(one["items"][0]["bound_at"], 20, "the first binding is kept");
        assert_eq!(project_works(&db, "two").unwrap()["items"], json!([]));
    }

    #[test]
    fn project_approval_rejects_another_work_identity_and_persists_idempotently() {
        let db = local();
        // An absolute path on this OS (on Windows, /tree has no drive and is not one).
        let root = if cfg!(windows) { r"C:\tree" } else { "/tree" };
        db.exec(&format!("INSERT INTO projects VALUES('p','t','o','tenant','{root}'),('other','t','o','tenant','{root}')"));
        db.exec("INSERT INTO charters VALUES('pilot','p','writer','local',100,2,'operator',NULL),('wrong','other','writer','local',100,2,'operator',NULL)");
        let opening = "a".repeat(64);
        let task = "c".repeat(64);
        bind_work(&db, "p", "w1", &opening, "operator", 10).unwrap();
        let identity = format!("{:x}", Sha256::digest(serde_json::to_vec(&("p", &opening)).unwrap()));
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
        assert!(approve_work(&db, issue("other", "wrong", "writer"), 40).is_err());
        assert!(approve_work(&db, issue("p", "pilot", "reader"), 40).is_err());
        assert_eq!((count(&db, "approvals"), count(&db, "approval_work")), (0, 0), "a refused approval leaves nothing");
        let receipt = approve_work(&db, issue("p", "pilot", "writer"), 40).unwrap();
        assert_eq!(receipt["work"], "w1");
        assert_eq!(receipt["opened_sha256"], opening);
        assert_eq!(receipt["status"], "approved");
        assert_eq!(approve_work(&db, issue("p", "pilot", "writer"), 40).unwrap(), receipt);
        assert_eq!(count(&db, "approvals"), 1);
        let req = Request {
            schema: "cpt.gate/1".into(),
            point: Point::Launch,
            compartment: "tenant".into(),
            managed_root: PathBuf::from(root),
            reference: Some(reference.clone()),
            run: Some("run-1".into()),
            role: Some("writer".into()),
            llm: Some("local".into()),
            reach: Value::Null,
            task_sha256: Some(task.clone()),
        };
        assert!(decide(&db, &req, 41).unwrap());
        assert!(!decide(&db, &req, 42).unwrap());
        assert_eq!(view(&db, &reference, 42, false).unwrap()["status"], "consumed");
        // A Work reference without its Work record is never launched.
        db.exec("DELETE FROM approval_work");
        db.exec("UPDATE approvals SET run=NULL, started=NULL");
        assert!(!decide(&db, &Request { run: Some("run-2".into()), ..req }, 43).unwrap());
    }
}
