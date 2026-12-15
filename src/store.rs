//! Where an extension keeps its state: `cpt store`, the contract `cpt.store/1`.
//!
//! A program built on cpt (a *client*: `projects/*`) keeps what it needs between calls —
//! attempts, approvals, plans — in a store cpt gives it, not in a database it opens itself.
//! cpt decides where it is, whose it is, and keeps it apart per compartment; the extension
//! brings its tables and its SQL.
//!
//! **Registered by the person.** An extension uses a store only if the person registered it:
//! `<config>/ext/<name>.toml` (one of the operator's governed files), whose `[cpt]` table
//! says which scopes it keeps state for:
//!
//! ```toml
//! # the extension's own settings (cpt settings <name>), before any table
//! endpoint = "https://bridge.example"
//!
//! [cpt]
//! scopes = ["company-a", "operator"]   # compartments, "operator", or "*" (every compartment)
//! surface = false                      # may it answer the person's questions (cpt dialog)?
//! ```
//!
//! **A scope is a database of its own.** Each (extension, scope) is a separate database: a
//! compartment's state is never in the same database as another's, so no query of the
//! extension can join them. `operator` is the scope for what holds no compartment's
//! information (an approval's reference, a schedule).
//!
//! **The backend is the person's choice, the SQL is the extension's.** `<config>/store.toml`
//! says which backend (`backend = "sqlite"`, the default; `"postgres"` for PostgreSQL or
//! Aurora is in the contract, not in this build yet). SQL is not hidden: each statement is
//! given per dialect (`{"sqlite": "...", "postgres": "..."}`, or one string for both), and
//! cpt uses the one of its backend; an extension without SQL for it is refused, by name.
//! What every backend gives: ordered migrations (each recorded with its sha256: a step that
//! changed after it ran is refused), a transaction of statements with expectations (`expect:
//! {"changed": 1}`: else nothing of it is kept — a one-time approval is consumed exactly
//! once), and a small portable key-value table (`kv.*`) for what needs no tables.
//!
//! **What SQL may do.** Tables, indexes, views, triggers, reads and writes of the
//! extension's own tables. Not: attaching another database, pragmas, virtual tables,
//! transactions of its own (cpt holds the transaction), cpt's tables (`cpt_*`). Every write
//! is a line in the audit log (the sha256 of its statements, not their values).
//!
//! **Only operator programs.** A session (an agent under `cpt run`) has no store: it keeps
//! its work in its compartment's files, where labels decide. The operator's gate is an
//! operator program that cpt itself starts inside a session's tool calls: when `gate.toml`
//! names its store (`store = "control"`), cpt gives each start of the gate a grant of its
//! own, in the request on the gate's standard input (never in a variable another process
//! could read). With it, and only for that extension, the operator's scope and the request's
//! compartment, `cpt store` answers the gate: reads at every point, writes only at `launch`
//! (before the session runs; a one-time approval is consumed there), never `migrate`. The
//! grant ends when the gate answers, or at its timeout.

use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::Value as Sql;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

/// `<config>/store.toml`.
pub const FILE: &str = "store.toml";
/// `<config>/ext/`: the extensions the person registered.
pub const EXT_DIR: &str = "ext";
/// The scope of what holds no compartment's information.
pub const OPERATOR: &str = "operator";
/// At most this many rows in one answer (the answer says `truncated`).
pub const MAX_ROWS: usize = 10_000;
/// A request is at most this large.
pub const MAX_REQUEST: u64 = 16 << 20;

// ---------------------------------------------------------------- registration

/// An extension as the person registered it.
#[derive(Debug, Clone)]
pub struct Registered {
    pub name: String,
    /// Its own settings: the file without `[cpt]`.
    pub settings: Value,
    pub scopes: Vec<String>,
    pub surface: bool,
    pub file: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CptPart {
    #[serde(default)]
    scopes: Vec<String>,
    #[serde(default)]
    surface: bool,
}

/// The registration of extension `name`, from `<config>/ext/<name>.toml`.
pub fn registered(config: &Path, name: &str) -> Result<Registered, crate::CptError> {
    if !crate::name::ok(name) {
        return Err(format!("invalid extension name {name:?}: lowercase letters, digits, '-' and '_', a letter or digit first, at most 63").into());
    }
    let file = config.join(EXT_DIR).join(format!("{name}.toml"));
    let bytes = match std::fs::read(&file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(crate::CptError::not_found(format!("extension '{name}' is not registered: the person writes {}", file.display())))
        }
        Err(e) => return Err(format!("{}: {e}", file.display()).into()),
    };
    Ok(parse_registration(name, &bytes, file)?)
}

/// A registration from its bytes, checked as cpt reads `<config>/ext/<name>.toml` (`file`
/// names it in errors). A proposed registration (`cpt ext propose`) is checked with this too.
pub fn parse_registration(name: &str, bytes: &[u8], file: PathBuf) -> Result<Registered, String> {
    if !crate::name::ok(name) {
        return Err(format!("invalid extension name {name:?}: lowercase letters, digits, '-' and '_', a letter or digit first, at most 63"));
    }
    if bytes.len() > 256 << 10 {
        return Err(format!("{}: larger than 256 KiB", file.display()));
    }
    let text = String::from_utf8(bytes.to_vec()).map_err(|_| format!("{}: not UTF-8", file.display()))?;
    let mut table: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let cpt: CptPart = match table.remove("cpt") {
        Some(v) => v.try_into().map_err(|e| format!("{}: [cpt]: {e}", file.display()))?,
        None => CptPart::default(),
    };
    for s in &cpt.scopes {
        if s != "*" && s != OPERATOR {
            crate::label::CompartmentId::new(s).map_err(|e| format!("{}: [cpt] scopes: {e}", file.display()))?;
        }
    }
    let settings = serde_json::to_value(&table).map_err(|e| e.to_string())?;
    Ok(Registered { name: name.into(), settings, scopes: cpt.scopes, surface: cpt.surface, file, sha256: crate::audit::sha256_hex(bytes) })
}

/// Every registered extension (a file that does not parse is an error, named).
pub fn all_registered(config: &Path) -> Result<Vec<Registered>, String> {
    let Ok(rd) = std::fs::read_dir(config.join(EXT_DIR)) else { return Ok(Vec::new()) };
    let mut names: Vec<String> = rd.flatten().filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".toml")).map(str::to_owned)).collect();
    names.sort();
    names.iter().map(|n| registered(config, n).map_err(String::from)).collect()
}

/// A managed tree's identity: the sha256 of its canonical path (native bytes).
pub fn tree_identity(root: &Path) -> Result<String, String> {
    let root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    Ok(crate::audit::sha256_hex(root.as_os_str().as_encoded_bytes()))
}

/// Where a request's database lives: per managed tree for a compartment (two trees may
/// both have a `company-a`, and they are not the same compartment), and for the operator's
/// scope when asked; machine-wide for the operator's scope otherwise.
pub fn state_for(state: &Path, root: &Path, scope: &str, tree_local: bool) -> Result<PathBuf, String> {
    if scope == OPERATOR && !tree_local {
        return Ok(state.to_path_buf());
    }
    Ok(state.join("tree-stores").join(tree_identity(root)?))
}

/// Whether `reg` may keep state for `scope` in the tree at `root`.
pub fn scope_ok(reg: &Registered, scope: &str, root: &Path) -> Result<(), crate::CptError> {
    if scope == OPERATOR {
        return if reg.scopes.iter().any(|s| s == OPERATOR) {
            Ok(())
        } else {
            Err(crate::CptError::refused(format!(
                "extension '{}' may not keep state for the operator: add \"operator\" to [cpt] scopes in {}",
                reg.name,
                reg.file.display()
            )))
        };
    }
    let c = crate::label::CompartmentId::new(scope)?;
    if !crate::run::compartments(root)?.iter().any(|(x, _)| *x == c) {
        return Err(crate::CptError::not_found(format!("no compartment '{scope}' in {}", root.display())));
    }
    if reg.scopes.iter().any(|s| s == "*" || s == scope) {
        Ok(())
    } else {
        Err(crate::CptError::refused(format!(
            "extension '{}' may not keep state for '{scope}': the person lists it in [cpt] scopes in {}",
            reg.name,
            reg.file.display()
        )))
    }
}

// ---------------------------------------------------------------- backend choice

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Postgres,
}

impl Dialect {
    pub fn word(self) -> &'static str {
        match self {
            Dialect::Sqlite => "sqlite",
            Dialect::Postgres => "postgres",
        }
    }
    /// The n-th (1-based) parameter in this dialect.
    pub fn param(self, n: usize) -> String {
        match self {
            Dialect::Sqlite => format!("?{n}"),
            Dialect::Postgres => format!("${n}"),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BackendFile {
    #[serde(default = "sqlite")]
    backend: String,
    /// postgres: the name of the cpt secret (of `self`) holding the connection URL.
    #[serde(default)]
    url_secret: Option<String>,
}

fn sqlite() -> String {
    "sqlite".into()
}

/// The backend the person chose in `<config>/store.toml`.
pub fn dialect(config: &Path) -> Result<Dialect, String> {
    let p = config.join(FILE);
    let f: BackendFile = match std::fs::read_to_string(&p) {
        Ok(t) => toml::from_str(&t).map_err(|e| format!("{}: {e}", p.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BackendFile { backend: sqlite(), url_secret: None },
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    match f.backend.as_str() {
        "sqlite" => Ok(Dialect::Sqlite),
        "postgres" => {
            if f.url_secret.is_none() {
                return Err(format!("{}: backend = \"postgres\" needs url_secret (a cpt secret of self holding the URL)", p.display()));
            }
            Ok(Dialect::Postgres)
        }
        other => Err(format!("{}: backend {other:?}: use sqlite or postgres", p.display())),
    }
}

// ---------------------------------------------------------------- the request

/// SQL for each dialect, or one text for all.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Text {
    Same(String),
    Per(BTreeMap<String, String>),
}

impl Text {
    pub fn of(&self, d: Dialect) -> Result<&str, String> {
        match self {
            Text::Same(s) => Ok(s),
            Text::Per(m) => {
                if let Some(k) = m.keys().find(|k| *k != "sqlite" && *k != "postgres") {
                    return Err(format!("unknown dialect {k:?}: sqlite or postgres"));
                }
                m.get(d.word()).map(String::as_str).ok_or_else(|| format!("this statement has no SQL for the {} backend the person chose", d.word()))
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub version: i64,
    pub sql: Text,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    /// Exactly this many rows changed.
    #[serde(default)]
    pub changed: Option<usize>,
    /// Rows returned (true) or none (false).
    #[serde(default)]
    pub rows: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    pub sql: Text,
    #[serde(default)]
    pub params: Vec<Value>,
    #[serde(default)]
    pub expect: Option<Expect>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema: String,
    pub op: String,
    pub ext: String,
    pub scope: String,
    /// The operator's scope only: keep it per managed tree too. (A compartment's state is
    /// always per tree: a compartment is one tree's.)
    #[serde(default)]
    pub tree_local: bool,
    #[serde(default)]
    pub steps: Vec<Step>,
    #[serde(default)]
    pub sql: Option<Text>,
    #[serde(default)]
    pub params: Vec<Value>,
    #[serde(default)]
    pub statements: Vec<Statement>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub prefix: Option<String>,
    #[serde(default)]
    pub value: Option<Value>,
    /// kv.cas: the version the caller read (0: the key must not exist).
    #[serde(default)]
    pub version: Option<i64>,
    /// The operator's gate only: the grant cpt gave it with its request (see [`grant`]).
    #[serde(default)]
    pub grant: Option<String>,
}

/// The ops of `cpt.store/1`, and whether each writes.
pub const OPS: &[(&str, bool)] = &[
    ("info", false),
    ("migrate", true),
    ("query", false),
    ("exec", true),
    ("tx", true),
    ("kv.get", false),
    ("kv.list", false),
    ("kv.put", true),
    ("kv.cas", true),
    ("kv.delete", true),
];

/// What a backend does; the SQLite one is built in.
pub trait Backend {
    fn dialect(&self) -> Dialect;
    /// Apply the steps not applied yet, in order; refuse a step that changed.
    fn migrate(&mut self, steps: &[(i64, String)]) -> Result<Value, String>;
    /// A read-only statement's rows.
    fn query(&mut self, sql: &str, params: &[Value]) -> Result<Value, String>;
    /// Statements in one transaction, kept only if every expectation holds.
    fn tx(&mut self, stmts: &[(String, Vec<Value>, Option<Expect>)], internal: bool) -> Result<Value, String>;
}

// ---------------------------------------------------------------- SQLite

const READ_ONLY: u8 = 1;
const WRITE: u8 = 2;
const INTERNAL: u8 = 3;

pub struct Sqlite {
    c: rusqlite::Connection,
    mode: Arc<AtomicU8>,
    migrate_lock: PathBuf,
}

/// The words a backend ends a refusal with: what an extension's SQL may not do. [`call`]
/// answers it as kind `refused`, not as a failure of the store.
pub const REFUSED: &str = ": refused (an extension's SQL may not attach, use pragmas, virtual tables or transactions of its own, or touch cpt_ tables)";

fn sqlerr(e: rusqlite::Error) -> String {
    let e = e.to_string();
    if e.contains("not authorized") || e.contains("authorization denied") || e.contains("is prohibited") {
        return format!("store: {e}{REFUSED}");
    }
    format!("store: {e}")
}

/// cpt's own tables. (SQLite's `sqlite_*` are SQLite's to keep: it refuses writes to them.)
fn ours(t: &str) -> bool {
    t.to_ascii_lowercase().starts_with("cpt_")
}

fn authorize(mode: u8, ctx: &AuthContext) -> Authorization {
    use AuthAction as A;
    if mode == INTERNAL {
        return Authorization::Allow;
    }
    let write = mode == WRITE;
    let ok = match ctx.action {
        A::Select | A::Recursive => true,
        A::Read { table_name, .. } => !ours(table_name),
        A::Function { function_name } => !function_name.eq_ignore_ascii_case("load_extension"),
        A::Insert { table_name } | A::Delete { table_name } | A::Update { table_name, .. } => write && !ours(table_name),
        A::CreateTable { table_name } | A::DropTable { table_name } | A::CreateTempTable { table_name } | A::DropTempTable { table_name } => {
            write && !ours(table_name)
        }
        A::CreateIndex { table_name, .. }
        | A::DropIndex { table_name, .. }
        | A::CreateTempIndex { table_name, .. }
        | A::DropTempIndex { table_name, .. }
        | A::CreateTrigger { table_name, .. }
        | A::DropTrigger { table_name, .. }
        | A::CreateTempTrigger { table_name, .. }
        | A::DropTempTrigger { table_name, .. }
        | A::AlterTable { table_name, .. } => write && !ours(table_name),
        A::CreateView { view_name } | A::DropView { view_name } | A::CreateTempView { view_name } | A::DropTempView { view_name } => write && !ours(view_name),
        A::Reindex { .. } | A::Analyze { .. } => write,
        // Attach, detach, pragmas, virtual tables, transactions and savepoints of its own,
        // and what this SQLite knows that this list does not.
        _ => false,
    };
    if ok {
        Authorization::Allow
    } else {
        Authorization::Deny
    }
}

impl Sqlite {
    /// The database of `ext` for `scope`, under `<state>/store/<ext>/`.
    pub fn open(state: &Path, ext: &str, scope: &str) -> Result<Sqlite, String> {
        let dir = state.join("store").join(ext);
        crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let file = dir.join(if scope == OPERATOR { "operator.sqlite".to_owned() } else { format!("c-{scope}.sqlite") });
        // Switching a new database to WAL can return SQLITE_BUSY even with a busy
        // timeout. Serialize initialization with other openers and migrations.
        let mut lock = file.as_os_str().to_os_string();
        lock.push(".migrate.lock");
        let migrate_lock = PathBuf::from(lock);
        let _opening = crate::platform::lock_file(&migrate_lock)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        let c = rusqlite::Connection::open(&file).map_err(sqlerr)?;
        c.busy_timeout(std::time::Duration::from_secs(10)).map_err(sqlerr)?;
        c.pragma_update(None, "journal_mode", "WAL").map_err(sqlerr)?;
        c.pragma_update(None, "foreign_keys", "ON").map_err(sqlerr)?;
        c.pragma_update(None, "trusted_schema", "OFF").map_err(sqlerr)?;
        c.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_ATTACHED, 0);
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS cpt_migrations (version INTEGER PRIMARY KEY, sha256 TEXT NOT NULL, at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS cpt_kv (key TEXT PRIMARY KEY, value TEXT NOT NULL, version INTEGER NOT NULL);",
        )
        .map_err(sqlerr)?;
        let mode = Arc::new(AtomicU8::new(READ_ONLY));
        let m = mode.clone();
        c.authorizer(Some(move |ctx: AuthContext<'_>| authorize(m.load(Ordering::SeqCst), &ctx)));
        Ok(Sqlite { c, mode, migrate_lock })
    }

    fn set(&self, m: u8) {
        self.mode.store(m, Ordering::SeqCst);
    }

    fn run_one(c: &rusqlite::Connection, sql: &str, params: &[Value]) -> Result<(Value, usize, usize), String> {
        let mut st = c.prepare(sql).map_err(sqlerr)?;
        let args: Vec<Sql> = params.iter().map(to_sql).collect();
        let names: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
        if names.is_empty() {
            let n = st.execute(rusqlite::params_from_iter(args)).map_err(sqlerr)?;
            return Ok((json!({ "changed": n }), n, 0));
        }
        let mut rows = st.query(rusqlite::params_from_iter(args)).map_err(sqlerr)?;
        let (mut out, mut truncated) = (Vec::new(), false);
        while let Some(r) = rows.next().map_err(sqlerr)? {
            if out.len() == MAX_ROWS {
                truncated = true;
                break;
            }
            let mut m = Map::new();
            for (i, n) in names.iter().enumerate() {
                m.insert(n.clone(), from_sql(r.get::<_, Sql>(i).map_err(sqlerr)?));
            }
            out.push(Value::Object(m));
        }
        let n = out.len();
        Ok((json!({ "columns": names, "rows": out, "truncated": truncated }), 0, n))
    }
}

fn to_sql(v: &Value) -> Sql {
    match v {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(i64::from(*b)),
        Value::Number(n) => n.as_i64().map(Sql::Integer).unwrap_or_else(|| Sql::Real(n.as_f64().unwrap_or_default())),
        Value::String(s) => Sql::Text(s.clone()),
        Value::Object(m) if m.len() == 1 && m.get("$blob").is_some_and(Value::is_string) => {
            Sql::Blob(hex_decode(m["$blob"].as_str().unwrap_or_default()).unwrap_or_default())
        }
        other => Sql::Text(other.to_string()),
    }
}

fn from_sql(v: Sql) -> Value {
    match v {
        Sql::Null => Value::Null,
        Sql::Integer(i) => json!(i),
        Sql::Real(f) => json!(f),
        Sql::Text(s) => json!(s),
        Sql::Blob(b) => json!({ "$blob": b.iter().map(|x| format!("{x:02x}")).collect::<String>() }),
    }
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

impl Backend for Sqlite {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    fn migrate(&mut self, steps: &[(i64, String)]) -> Result<Value, String> {
        // The migration table is read before any one step's transaction. Two programs that
        // start together would otherwise both read it as empty and the second would try the
        // same CREATE TABLE after the first committed it. Keep one file lock for the whole
        // migration of this database; the steps themselves still commit one at a time.
        let _migration = crate::platform::lock_file(&self.migrate_lock)?;
        self.set(INTERNAL);
        let applied: BTreeMap<i64, String> = {
            let mut st = self.c.prepare("SELECT version, sha256 FROM cpt_migrations").map_err(sqlerr)?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(sqlerr)?;
            rows.collect::<Result<_, _>>().map_err(sqlerr)?
        };
        let top = applied.keys().max().copied().unwrap_or(0);
        let mut done = Vec::new();
        let mut prev = 0;
        for (v, sql) in steps {
            if *v <= prev {
                return Err(format!("migration versions go up: {v} after {prev}"));
            }
            prev = *v;
            let sha = crate::audit::sha256_hex(sql.as_bytes());
            if let Some(was) = applied.get(v) {
                if *was != sha {
                    return Err(format!("migration {v} changed since it ran (sha256 {was}, now {sha}): add a new step instead"));
                }
                continue;
            }
            if *v < top {
                return Err(format!("migration {v} is older than the applied {top}: add a new step instead"));
            }
            let tx = rusqlite::Transaction::new_unchecked(&self.c, rusqlite::TransactionBehavior::Immediate).map_err(sqlerr)?;
            self.set(WRITE);
            let r = tx.execute_batch(sql).map_err(sqlerr);
            self.set(INTERNAL);
            r.map_err(|e| format!("migration {v}: {e}"))?;
            tx.execute("INSERT INTO cpt_migrations (version, sha256, at) VALUES (?1, ?2, ?3)", rusqlite::params![v, sha, crate::clock::now_unix()])
                .map_err(sqlerr)?;
            tx.commit().map_err(sqlerr)?;
            done.push(*v);
        }
        self.set(READ_ONLY);
        let version = prev.max(top);
        Ok(json!({ "applied": done, "version": version }))
    }

    fn query(&mut self, sql: &str, params: &[Value]) -> Result<Value, String> {
        self.set(READ_ONLY);
        Ok(Self::run_one(&self.c, sql, params)?.0)
    }

    fn tx(&mut self, stmts: &[(String, Vec<Value>, Option<Expect>)], internal: bool) -> Result<Value, String> {
        // IMMEDIATE: take the write lock now, so two callers' checks and writes do not interleave.
        self.set(INTERNAL);
        let tx = rusqlite::Transaction::new_unchecked(&self.c, rusqlite::TransactionBehavior::Immediate).map_err(sqlerr)?;
        let mut results = Vec::new();
        let mut failed = None;
        for (i, (sql, params, expect)) in stmts.iter().enumerate() {
            self.set(if internal { INTERNAL } else { WRITE });
            let r = Self::run_one(&tx, sql, params);
            self.set(INTERNAL);
            let (v, changed, rows) = r.map_err(|e| format!("statement {i}: {e}"))?;
            results.push(v);
            if let Some(x) = expect {
                let bad = x.changed.is_some_and(|n| n != changed) || x.rows.is_some_and(|want| want != (rows > 0));
                if bad {
                    failed = Some(json!({ "statement": i, "expected": { "changed": x.changed, "rows": x.rows }, "changed": changed, "rows": rows }));
                    break;
                }
            }
        }
        self.set(INTERNAL);
        let out = if let Some(f) = failed {
            tx.rollback().map_err(sqlerr)?;
            json!({ "committed": false, "failed": f, "results": results })
        } else {
            tx.commit().map_err(sqlerr)?;
            json!({ "committed": true, "results": results })
        };
        self.set(READ_ONLY);
        Ok(out)
    }
}

// ---------------------------------------------------------------- the call

/// Open the backend the person chose for `ext` in `scope`.
pub fn open(config: &Path, state: &Path, ext: &str, scope: &str) -> Result<Box<dyn Backend>, String> {
    match dialect(config)? {
        Dialect::Sqlite => Ok(Box::new(Sqlite::open(state, ext, scope)?)),
        Dialect::Postgres => {
            Err("the postgres backend is in the contract but not in this build of cpt yet (statements already carry their postgres SQL)".into())
        }
    }
}

fn kv_text(d: Dialect, what: &str) -> String {
    let p = |n| d.param(n);
    match what {
        "get" => format!("SELECT value, version FROM cpt_kv WHERE key = {}", p(1)),
        "list" => format!("SELECT key, value, version FROM cpt_kv WHERE substr(key, 1, length({})) = {} ORDER BY key", p(1), p(1)),
        "put" => format!(
            "INSERT INTO cpt_kv (key, value, version) VALUES ({}, {}, 1) ON CONFLICT (key) DO UPDATE SET value = excluded.value, version = cpt_kv.version + 1",
            p(1),
            p(2)
        ),
        "insert" => {
            format!("INSERT INTO cpt_kv (key, value, version) SELECT {}, {}, 1 WHERE NOT EXISTS (SELECT 1 FROM cpt_kv WHERE key = {})", p(1), p(2), p(1))
        }
        "cas" => format!("UPDATE cpt_kv SET value = {}, version = version + 1 WHERE key = {} AND version = {}", p(2), p(1), p(3)),
        "delete" => format!("DELETE FROM cpt_kv WHERE key = {}", p(1)),
        _ => unreachable!(),
    }
}

fn need<'a, T>(v: &'a Option<T>, what: &str, op: &str) -> Result<&'a T, String> {
    v.as_ref().ok_or_else(|| format!("{op} needs {what}"))
}

/// Do one request. `Ok((answer, wrote))`; an answer with `committed: false` is not an error
/// (an expectation that did not hold), but the caller exits 1 for it.
pub fn call(b: &mut dyn Backend, r: &Request) -> Result<Value, crate::CptError> {
    call_one(b, r).map_err(|e| if e.ends_with(REFUSED) { crate::CptError::refused(e) } else { e.into() })
}

fn call_one(b: &mut dyn Backend, r: &Request) -> Result<Value, String> {
    let d = b.dialect();
    let op = r.op.as_str();
    match op {
        "info" => Ok(json!({ "dialect": d.word(), "param": d.param(1) })),
        "migrate" => {
            let steps: Vec<(i64, String)> = r.steps.iter().map(|s| Ok((s.version, s.sql.of(d)?.to_owned()))).collect::<Result<_, String>>()?;
            if steps.is_empty() {
                return Err("migrate needs steps".into());
            }
            b.migrate(&steps)
        }
        "query" => b.query(need(&r.sql, "sql", op)?.of(d)?, &r.params),
        "exec" => b.tx(&[(need(&r.sql, "sql", op)?.of(d)?.to_owned(), r.params.clone(), None)], false),
        "tx" => {
            if r.statements.is_empty() {
                return Err("tx needs statements".into());
            }
            let s: Vec<_> = r.statements.iter().map(|s| Ok((s.sql.of(d)?.to_owned(), s.params.clone(), s.expect.clone()))).collect::<Result<_, String>>()?;
            b.tx(&s, false)
        }
        "kv.get" => {
            let key = need(&r.key, "key", op)?;
            let v = b.tx(&[(kv_text(d, "get"), vec![json!(key)], None)], true)?;
            let row = &v["results"][0]["rows"][0];
            if row.is_null() {
                return Ok(json!({ "key": key, "found": false, "version": 0 }));
            }
            let value: Value = serde_json::from_str(row["value"].as_str().unwrap_or("null")).unwrap_or(Value::Null);
            Ok(json!({ "key": key, "found": true, "value": value, "version": row["version"] }))
        }
        "kv.list" => {
            let prefix = r.prefix.clone().unwrap_or_default();
            let v = b.tx(&[(kv_text(d, "list"), vec![json!(prefix)], None)], true)?;
            let items: Vec<Value> = v["results"][0]["rows"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|x| json!({ "key": x["key"], "value": serde_json::from_str::<Value>(x["value"].as_str().unwrap_or("null")).unwrap_or(Value::Null), "version": x["version"] }))
                .collect();
            Ok(json!({ "items": items, "truncated": v["results"][0]["truncated"] }))
        }
        "kv.put" => {
            let (key, value) = (need(&r.key, "key", op)?, need(&r.value, "value", op)?);
            b.tx(&[(kv_text(d, "put"), vec![json!(key), json!(value.to_string())], None)], true)?;
            Ok(json!({ "key": key, "committed": true }))
        }
        "kv.cas" => {
            let (key, value, version) = (need(&r.key, "key", op)?, need(&r.value, "value", op)?, *need(&r.version, "version", op)?);
            let stmt = if version == 0 {
                (kv_text(d, "insert"), vec![json!(key), json!(value.to_string())], Some(Expect { changed: Some(1), rows: None }))
            } else {
                (kv_text(d, "cas"), vec![json!(key), json!(value.to_string()), json!(version)], Some(Expect { changed: Some(1), rows: None }))
            };
            let v = b.tx(&[stmt], true)?;
            Ok(json!({ "key": key, "committed": v["committed"], "version": if v["committed"] == true { json!(version + 1) } else { Value::Null } }))
        }
        "kv.delete" => {
            let key = need(&r.key, "key", op)?;
            let v = b.tx(&[(kv_text(d, "delete"), vec![json!(key)], None)], true)?;
            Ok(json!({ "key": key, "committed": true, "deleted": v["results"][0]["changed"] == 1 }))
        }
        other => Err(format!("unknown store op {other:?}: {}", OPS.iter().map(|o| o.0).collect::<Vec<_>>().join(", "))),
    }
}

/// Whether `op` writes.
pub fn writes(op: &str) -> bool {
    OPS.iter().any(|(o, w)| *o == op && *w)
}

/// The audit line of a write: what, by which extension, in which scope; the statements'
/// sha256, not their values.
pub fn audited(root: &Path, r: &Request, answer: &Value) -> Result<(), String> {
    let texts: Vec<String> = r
        .steps
        .iter()
        .map(|s| format!("{:?}", s.sql))
        .chain(r.sql.iter().map(|s| format!("{s:?}")))
        .chain(r.statements.iter().map(|s| format!("{:?}", s.sql)))
        .chain(r.key.iter().cloned())
        .collect();
    crate::audit::append(
        root,
        &json!({ "tool": "cpt store", "access": "write", "allowed": true, "event": "stored", "ext": r.ext, "scope": r.scope, "op": r.op,
                 "statements_sha256": crate::audit::sha256_hex(texts.join("\n").as_bytes()), "committed": answer.get("committed"),
                 "by": if r.grant.is_some() { "gate" } else { "operator" } }),
    )
    .map(|_| ())
}

// ---------------------------------------------------------------- the gate's grant

/// `<state>/store-grants/`: the grants given to running gates, by their token's sha256.
pub const GRANTS_DIR: &str = "store-grants";

/// What one start of the operator's gate may do in its store.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Grant {
    pub ext: String,
    /// The managed tree the gate was asked about.
    pub root: PathBuf,
    /// The compartment of the request; the operator's scope is always in the grant.
    pub compartment: String,
    /// Writes too (`launch`), or reads only (`tool`).
    pub write: bool,
    /// Unix milliseconds after which it is void.
    pub until_ms: u128,
}

impl Grant {
    /// Whether the grant covers `r`: its extension, the operator's scope or its compartment,
    /// and what the op does.
    pub fn covers(&self, r: &Request) -> Result<(), crate::CptError> {
        if r.ext != self.ext {
            return Err(crate::CptError::refused(format!("the gate's grant is for extension '{}', not '{}'", self.ext, r.ext)));
        }
        if r.scope != OPERATOR && r.scope != self.compartment {
            return Err(crate::CptError::refused(format!("the gate's grant reaches the operator's scope and '{}', not '{}'", self.compartment, r.scope)));
        }
        if r.op == "migrate" || (writes(&r.op) && !self.write) {
            return Err(crate::CptError::refused(format!(
                "the gate may not {} here: it reads at every point and writes only at launch (and never migrates; the operator's program does)",
                r.op
            )));
        }
        Ok(())
    }
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or_default()
}

fn grant_file(state: &Path, token: &str) -> PathBuf {
    state.join(GRANTS_DIR).join(format!("{}.json", crate::audit::sha256_hex(token.as_bytes())))
}

/// A grant held while the gate runs; dropped, it is gone.
pub struct Held {
    file: PathBuf,
    pub token: String,
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

/// Give a grant for `ttl_ms`: its token goes to the gate in its request; only its sha256
/// is kept, so reading the state folder gives no grant.
pub fn grant(state: &Path, g: &Grant) -> Result<Held, String> {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).map_err(|e| format!("no randomness: {e}"))?;
    let token: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let dir = state.join(GRANTS_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Grants a crashed hook left behind are void already; clear them out.
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let stale = std::fs::read(e.path()).ok().and_then(|b| serde_json::from_slice::<Grant>(&b).ok()).is_none_or(|x| x.until_ms < now_ms());
            if stale {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let file = grant_file(state, &token);
    let bytes = serde_json::to_vec(g).map_err(|e| e.to_string())?;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    std::io::Write::write_all(&mut o.open(&file).map_err(|e| format!("{}: {e}", file.display()))?, &bytes).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(Held { file, token })
}

/// The grant of `token`, if it is still held and not past its time.
pub fn redeem(state: &Path, token: &str) -> Result<Grant, crate::CptError> {
    let void = || crate::CptError::refused("no such grant: it ended when the gate answered, or at its timeout (only cpt's gate has one)");
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(void());
    }
    let bytes = std::fs::read(grant_file(state, token)).map_err(|_| void())?;
    let g: Grant = serde_json::from_slice(&bytes).map_err(|_| void())?;
    if g.until_ms < now_ms() {
        return Err(void());
    }
    Ok(g)
}
