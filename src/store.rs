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
//!
//! [cpt.uses.transcribe]                # another extension's program it may use, by contract
//! contract = "cpt.transcribe/1"
//! need = "optional"
//! ```
//!
//! `[cpt.provides."<contract>"]` is the other side ([`cpt_services::uses`], `cpt ext resolve`).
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

use cpt_services::uses::{self, Provide, Use};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// `<config>/store.toml`.
pub const FILE: &str = "store.toml";
/// `<config>/ext/`: the extensions the person registered.
pub const EXT_DIR: &str = "ext";
/// The scope of what holds no compartment's information.
pub const OPERATOR: &str = "operator";
/// At most this many rows in one answer (the answer says `truncated`).
pub use cpt_client::sqlite::MAX_ROWS;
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
    /// The contracts its programs keep, and those of others it may use.
    pub provides: BTreeMap<String, Provide>,
    pub uses: BTreeMap<String, Use>,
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
    #[serde(default)]
    provides: BTreeMap<String, Provide>,
    #[serde(default)]
    uses: BTreeMap<String, Use>,
}

fn contract_ok(contract: &str) -> Result<(), String> {
    match crate::defs::type_ok(contract) {
        true => Ok(()),
        false => Err(format!("{contract:?} is not a contract: cpt.<name>/<version> (e.g. cpt.transcribe/1)")),
    }
}

/// What a use says of itself, wherever it is written: `[cpt.uses.<name>]`, or a kit's `[uses.<name>]`.
pub(crate) fn use_ok(name: &str, contract: &str, why: Option<&str>) -> Result<(), String> {
    crate::name::check("use", name)?;
    contract_ok(contract).map_err(|e| format!("uses.{name}: {e}"))?;
    if why.is_some_and(|w| !crate::name::line_ok(w, uses::MAX_WHY)) {
        return Err(format!("uses.{name}: why is one line of at most {} characters", uses::MAX_WHY));
    }
    Ok(())
}

impl CptPart {
    /// What it provides and uses, checked once, here (a pin is kept in lower case).
    fn check_uses(&mut self) -> Result<(), String> {
        if self.provides.len() > uses::MAX_DECLARED || self.uses.len() > uses::MAX_DECLARED {
            return Err(format!("provides and uses list at most {} each", uses::MAX_DECLARED));
        }
        for (contract, p) in &mut self.provides {
            contract_ok(contract)?;
            let at = format!("provides {contract:?}");
            if p.command.len() > uses::MAX_COMMAND || !p.command.iter().all(|w| crate::name::line_ok(w, uses::MAX_WORD)) {
                return Err(format!("{at}: command is at most {} words of at most {} characters", uses::MAX_COMMAND, uses::MAX_WORD));
            }
            if !p.command.first().is_some_and(|c| Path::new(c).is_absolute()) {
                return Err(format!("{at}: command is a list: the absolute path of a program, and its arguments"));
            }
            p.sha256 = cpt_client::sha256_pin(&p.sha256).ok_or_else(|| format!("{at}: sha256 is the program's sha256 (64 hex digits)"))?;
        }
        for (name, u) in &self.uses {
            use_ok(name, &u.contract, u.why.as_deref())?;
            let at = format!("uses.{name}");
            for provider in u.provider.iter().chain(u.provider_for.values()) {
                crate::name::check("provider", provider).map_err(|e| format!("{at}: {e}"))?;
            }
            for c in u.provider_for.keys() {
                crate::label::CompartmentId::new(c).map_err(|e| format!("{at}: provider_for: {e}"))?;
            }
        }
        Ok(())
    }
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
    let mut cpt: CptPart = match table.remove("cpt") {
        Some(v) => v.try_into().map_err(|e| format!("{}: [cpt]: {e}", file.display()))?,
        None => CptPart::default(),
    };
    for s in &cpt.scopes {
        if s != "*" && s != OPERATOR {
            crate::label::CompartmentId::new(s).map_err(|e| format!("{}: [cpt] scopes: {e}", file.display()))?;
        }
    }
    cpt.check_uses().map_err(|e| format!("{}: [cpt] {e}", file.display()))?;
    let settings = serde_json::to_value(&table).map_err(|e| e.to_string())?;
    Ok(Registered {
        name: name.into(),
        settings,
        scopes: cpt.scopes,
        surface: cpt.surface,
        provides: cpt.provides,
        uses: cpt.uses,
        file,
        sha256: crate::audit::sha256_hex(bytes),
    })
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
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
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

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub version: i64,
    pub sql: Text,
}

#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    /// Exactly this many rows changed.
    #[serde(default)]
    pub changed: Option<usize>,
    /// Rows returned (true) or none (false).
    #[serde(default)]
    pub rows: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    pub sql: Text,
    #[serde(default)]
    pub params: Vec<Value>,
    #[serde(default)]
    pub expect: Option<Expect>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema: String,
    pub op: String,
    #[serde(default)]
    pub operation_id: Option<String>,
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
    fn migrate(&mut self, steps: &[(i64, String)]) -> Result<Value, crate::CptError>;
    /// A read-only statement's rows.
    fn query(&mut self, sql: &str, params: &[Value]) -> Result<Value, crate::CptError>;
    /// Statements in one transaction, kept only if every expectation holds.
    fn tx(&mut self, stmts: &[(String, Vec<Value>, Option<Expect>)], internal: bool) -> Result<Value, crate::CptError>;
}

// ---------------------------------------------------------------- SQLite

mod delivery;
mod sqlite;
pub use delivery::recorded;
pub use sqlite::{Sqlite, REFUSED};

// ---------------------------------------------------------------- the call

/// Open the backend the person chose for `ext` in `scope`.
pub fn open(config: &Path, state: &Path, ext: &str, scope: &str) -> Result<Box<dyn Backend>, crate::CptError> {
    Ok(open_durable(config, state, ext, scope)?)
}

fn open_durable(config: &Path, state: &Path, ext: &str, scope: &str) -> Result<Box<dyn delivery::Durable>, crate::CptError> {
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
    call_one(b, r)
}

fn call_one(b: &mut dyn Backend, r: &Request) -> Result<Value, crate::CptError> {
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
        other => Err(crate::CptError::usage(format!("unknown store op {other:?}: {}", OPS.iter().map(|o| o.0).collect::<Vec<_>>().join(", ")))),
    }
}

/// Whether `op` writes.
pub fn writes(op: &str) -> bool {
    OPS.iter().any(|(o, w)| *o == op && *w)
}

/// The audit line of a write: what, by which extension, in which scope; the statements'
/// sha256, not their values.
fn audit_event(r: &Request, answer: &Value, id: &str) -> Value {
    let texts: Vec<String> = r
        .steps
        .iter()
        .map(|s| format!("{:?}", s.sql))
        .chain(r.sql.iter().map(|s| format!("{s:?}")))
        .chain(r.statements.iter().map(|s| format!("{:?}", s.sql)))
        .chain(r.key.iter().cloned())
        .collect();
    json!({ "delivery_id": id, "tool": "cpt store", "access": "write", "allowed": true, "event": "stored", "ext": r.ext, "scope": r.scope, "op": r.op,
                 "statements_sha256": crate::audit::sha256_hex(texts.join("\n").as_bytes()), "committed": answer.get("committed"),
                 "by": if r.grant.is_some() { "gate" } else { "operator" } })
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
    let token = cpt_client::random_hex(32)?;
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

/// Record a write made by a separate backend. SQLite CLI writes use [`recorded`]
/// to commit their delivery intent with their data.
pub fn audited(root: &Path, r: &Request, answer: &Value) -> Result<(), String> {
    crate::audit::append(root, &audit_event(r, answer, &cpt_client::random_hex(16)?)).map(drop).map_err(String::from)
}
