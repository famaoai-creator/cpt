//! For programs built on cpt (`projects/*`): one way to call cpt.
//!
//! cpt is reached as a program, never linked: the trust boundary is the process. This crate
//! runs the cpt binary the operator names (an absolute path), with a small environment,
//! sends versioned JSON, checks the answer's `schema`, and turns `cpt.error/1` into an
//! [`Error`] with its kind. On top of that:
//!
//! * [`Store`] — the program's state (`cpt.store/1`): migrations, queries, transactions with
//!   expectations, a key-value table. The SQL is the program's, per dialect ([`Sql`]); the
//!   backend (SQLite, PostgreSQL) is the person's choice.
//! * [`Dialog`] — questions to the person (`cpt.dialog/1`): asked at the terminal when the
//!   person is there, else queued.
//! * [`Cpt::settings`] — the program's settings as the person wrote them (read only).
//!
//! ```no_run
//! use cpt_client::{Cpt, Sql, Statement};
//! let cpt = Cpt::new("/usr/local/bin/cpt").in_dir("/work/company-a");
//! let store = cpt.store("workflow", "company-a");
//! store.migrate(&[(1, Sql::same("CREATE TABLE attempts (ref TEXT PRIMARY KEY, phase TEXT NOT NULL)"))])?;
//! let done = store.tx(&[Statement::new(Sql::per("UPDATE attempts SET phase = 'launching' WHERE ref = ?1 AND phase = 'planned'",
//!                                               "UPDATE attempts SET phase = 'launching' WHERE ref = $1 AND phase = 'planned'"))
//!     .param("w1:1").changed(1)])?;
//! if !done.committed { /* someone else launched it */ }
//! # Ok::<(), cpt_client::Error>(())
//! ```

use serde_json::{json, Value};
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What went wrong: `kind` is cpt's (`usage`, `refused`, `people_only`, `not_found`, ...),
/// or `spawn` / `protocol` for this side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub kind: String,
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.kind)
    }
}

impl std::error::Error for Error {}

fn err(kind: &str, message: impl Into<String>) -> Error {
    Error { kind: kind.into(), message: message.into() }
}

/// The variables a cpt call keeps (the rest is cleared).
const KEPT: &[&str] = &["PATH", "HOME", "USERPROFILE", "LANG", "LC_ALL", "TMPDIR", "TEMP", "SystemRoot", "CPT_CONFIG_DIR", "CPT_STATE_DIR", "CPT_SECRET_BACKEND", "USER", "USERNAME",
    "CPT_SESSION", "CPT_RUN", "CPT_ROOT", "CPT_ROLE", "CPT_AGENT_HOME"];

/// The variables a program started for cpt's sake keeps (cpt's own folders, the user's
/// basics), as they are in this process.
pub fn kept_env() -> Vec<(String, std::ffi::OsString)> {
    KEPT.iter().filter(|k| !k.starts_with("CPT_") || ["CPT_CONFIG_DIR", "CPT_STATE_DIR", "CPT_SECRET_BACKEND"].contains(k)).filter_map(|k| std::env::var_os(k).map(|v| (k.to_string(), v))).collect()
}

/// The cpt binary, and where it is run (a folder of the managed tree).
#[derive(Debug, Clone)]
pub struct Cpt {
    exe: PathBuf,
    dir: Option<PathBuf>,
    vars: Vec<(String, std::ffi::OsString)>,
}

/// An answer, and whether cpt said it held (exit 0) or not (exit 1, e.g. an expectation).
#[derive(Debug, Clone)]
pub struct Answer {
    pub value: Value,
    pub held: bool,
}

impl Cpt {
    pub fn new(exe: impl Into<PathBuf>) -> Cpt {
        Cpt { exe: exe.into(), dir: None, vars: Vec::new() }
    }

    /// Give cpt this variable too (e.g. `CPT_CONFIG_DIR`), over this process's.
    pub fn env(mut self, key: &str, value: impl Into<std::ffi::OsString>) -> Cpt {
        self.vars.push((key.into(), value.into()));
        self
    }

    pub fn in_dir(mut self, dir: impl Into<PathBuf>) -> Cpt {
        self.dir = Some(dir.into());
        self
    }

    /// The command that runs `cpt <args>` as this client does (cleared environment but for
    /// what cpt reads, in its folder): for answers that are not one JSON (JSON lines, a
    /// person's command with its own variables).
    pub fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(&self.exe);
        c.args(args).env_clear();
        for k in KEPT {
            if let Some(v) = std::env::var_os(k) {
                c.env(k, v);
            }
        }
        for (k, v) in &self.vars {
            c.env(k, v);
        }
        if let Some(d) = &self.dir {
            c.current_dir(d);
        }
        c
    }

    fn finish(out: std::process::Output, schema: &str) -> Result<Answer, Error> {
        let code = out.status.code();
        if code != Some(0) {
            // A refusal exits 1, an error 2; both say so in cpt.error/1. An exit 1 without it
            // is an answer that did not hold (a transaction's expectation).
            let stderr = String::from_utf8_lossy(&out.stderr);
            if let Some(v) = stderr.lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v["schema"] == "cpt.error/1") {
                return Err(err(v["kind"].as_str().unwrap_or("error"), v["error"].as_str().unwrap_or_default().trim()));
            }
            if code != Some(1) || out.stdout.is_empty() {
                return Err(err("error", format!("cpt exited {code:?}: {}", stderr.trim())));
            }
        }
        let value: Value = serde_json::from_slice(&out.stdout).map_err(|e| err("protocol", format!("cpt's answer is not JSON: {e}")))?;
        if value["schema"] != schema {
            return Err(err("protocol", format!("expected {schema}, cpt answered {}", value["schema"])));
        }
        Ok(Answer { value, held: code == Some(0) })
    }

    /// Run `cpt <args>` with no input; its answer must be `schema`.
    pub fn call(&self, args: &[&str], schema: &str) -> Result<Answer, Error> {
        let out = self.command(args).stdin(Stdio::null()).output().map_err(|e| err("spawn", format!("{}: {e}", self.exe.display())))?;
        Self::finish(out, schema)
    }

    /// Run a single JSON command with a hard stdout limit and bounded diagnostics.
    pub fn call_bounded(&self, args: &[&str], schema: &str, max_bytes: usize) -> Result<Answer, Error> {
        let mut child = self.command(args)
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
            .map_err(|e| err("spawn", format!("{}: {e}", self.exe.display())))?;
        let mut stderr = child.stderr.take().ok_or_else(|| err("spawn", "missing CPT stderr"))?;
        let drain = std::thread::spawn(move || -> io::Result<Vec<u8>> {
            let mut kept = Vec::new();
            stderr.by_ref().take(64 * 1024).read_to_end(&mut kept)?;
            io::copy(&mut stderr, &mut io::sink())?;
            Ok(kept)
        });
        let mut stdout = Vec::new();
        let read = child.stdout.take().ok_or_else(|| err("spawn", "missing CPT stdout"))?
            .take((max_bytes as u64).saturating_add(1)).read_to_end(&mut stdout);
        if read.is_err() || stdout.len() > max_bytes {
            let _ = child.kill();
        }
        let status = child.wait().map_err(|e| err("spawn", e.to_string()))?;
        let stderr = drain.join().map_err(|_| err("spawn", "CPT diagnostics reader stopped"))?
            .map_err(|e| err("spawn", e.to_string()))?;
        read.map_err(|e| err("spawn", e.to_string()))?;
        if stdout.len() > max_bytes {
            return Err(err("protocol", "CPT response exceeds the output size limit"));
        }
        Self::finish(std::process::Output { status, stdout, stderr }, schema)
    }

    /// Run a versioned JSON command while preserving the person's terminal.
    pub fn call_terminal(&self, args: &[&str], schema: &str) -> Result<Answer, Error> {
        if !std::io::stdin().is_terminal() {
            return Err(err("people_only", "this command requires a terminal"));
        }
        let out = self.command(args).stdin(Stdio::inherit()).stderr(Stdio::inherit())
            .output().map_err(|e| err("spawn", e.to_string()))?;
        Self::finish(out, schema)
    }

    /// Run `cpt <args>` with `request` on its standard input.
    pub fn send(&self, args: &[&str], request: &Value, schema: &str) -> Result<Answer, Error> {
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| err("spawn", format!("{}: {e}", self.exe.display())))?;
        let body = serde_json::to_vec(request).map_err(|e| err("protocol", e.to_string()))?;
        child.stdin.take().ok_or_else(|| err("spawn", "no stdin"))?.write_all(&body).map_err(|e| err("spawn", e.to_string()))?;
        let out = child.wait_with_output().map_err(|e| err("spawn", e.to_string()))?;
        Self::finish(out, schema)
    }

    /// Run `cpt <args> --in <file>` with this process's terminal: the person may be asked.
    fn at_terminal(&self, args: &[&str], request: &Value, schema: &str) -> Result<Answer, Error> {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("cpt-request-{}-{}.json", std::process::id(), nonce()));
        write_private(&path, &serde_json::to_vec(request).map_err(|e| err("protocol", e.to_string()))?).map_err(|e| err("spawn", format!("{}: {e}", path.display())))?;
        let p = path.to_string_lossy().into_owned();
        let mut a: Vec<&str> = args.to_vec();
        a.extend(["--in", p.as_str()]);
        let out = self.command(&a).stdin(Stdio::inherit()).stdout(Stdio::piped()).stderr(Stdio::inherit()).output();
        let _ = std::fs::remove_file(&path);
        let out = out.map_err(|e| err("spawn", format!("{}: {e}", self.exe.display())))?;
        let code = out.status.code();
        if code != Some(0) {
            // Its message went to the person's terminal; the kind follows cpt's exit code.
            let kind = if code == Some(1) { "refused" } else { "error" };
            return Err(err(kind, format!("cpt exited {code:?}; its message is above")));
        }
        Self::finish(out, schema)
    }

    /// The program `ext`'s settings, as the person wrote them in `<config>/ext/<ext>.toml`.
    pub fn settings(&self, ext: &str) -> Result<Value, Error> {
        Ok(self.call(&["settings", ext], "cpt.settings/1")?.value)
    }

    /// Read the content of the registered extension file, checking its identity and shape.
    pub fn extension_settings(&self, ext: &str) -> Result<Value, Error> {
        if !self.exe.is_absolute() {
            return Err(err("usage", "CPT executable must be an absolute path"));
        }
        if ["CPT_SESSION", "CPT_RUN", "CPT_ROOT", "CPT_ROLE", "CPT_AGENT_HOME"]
            .iter()
            .any(|key| std::env::var_os(key).is_some())
        {
            return Err(err("people_only", "extension settings require an operator process"));
        }
        let answer = self.settings(ext)?;
        if answer["ext"] != ext || !answer["settings"].is_object() {
            return Err(err("protocol", "settings response does not match the extension"));
        }
        Ok(answer["settings"].clone())
    }

    /// Read an absolute path setting required by a command.
    pub fn path_setting<'a>(settings: &'a Value, field: &str) -> Result<&'a str, Error> {
        settings[field]
            .as_str()
            .filter(|value| Path::new(value).is_absolute())
            .ok_or_else(|| err("usage", format!("extension settings require an absolute path in {field}")))
    }

    /// The state of program `ext` for `scope` (a compartment, or [`OPERATOR`]).
    pub fn store(&self, ext: &str, scope: &str) -> Store {
        Store { cpt: self.clone(), ext: ext.into(), scope: scope.into(), tree_local: false }
    }

    /// Program `ext`'s questions to the person.
    pub fn dialog(&self, ext: &str) -> Dialog {
        Dialog { cpt: self.clone(), ext: ext.into() }
    }
}

fn nonce() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default()
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)?.write_all(bytes)
}

/// The scope of what holds no compartment's information.
pub const OPERATOR: &str = "operator";

// ---------------------------------------------------------------- layout

/// Where cpt's managed trees are, by cpt's own rule, without calling cpt (a gate, called
/// inside sessions' tool calls, cannot). `tests/client.rs` checks it against `cpt which`.
pub mod layout {
    use super::{err, Error};
    use std::path::{Path, PathBuf};

    /// The file at a managed tree's root.
    pub const ROOT_FILE: &str = ".cpt-root.toml";
    /// The file of a compartment.
    pub const LABEL_FILE: &str = ".label.toml";

    fn start(path: &Path) -> Result<PathBuf, Error> {
        let real = path.canonicalize().map_err(|e| err("usage", format!("{}: {e}", path.display())))?;
        Ok(if real.is_dir() { real } else { real.parent().map(Path::to_path_buf).unwrap_or(real) })
    }

    /// The managed tree `path` (which exists) is in: the outermost `.cpt-root.toml` at or
    /// above it. A root file further down is an ordinary file.
    pub fn managed_root(path: &Path) -> Result<Option<PathBuf>, Error> {
        Ok(start(path)?.ancestors().filter(|d| d.join(ROOT_FILE).is_file()).last().map(Path::to_path_buf))
    }

    /// Whether `path` is somewhere cpt rules: in a managed tree, or under a label (a label
    /// outside a tree is still cpt's — an error to cpt, never an operator's folder). An
    /// operator's journal or database belongs where this is false.
    pub fn ruled_by_cpt(path: &Path) -> Result<bool, Error> {
        let s = start(path)?;
        Ok(managed_root(&s)?.is_some() || s.ancestors().any(|d| d.join(LABEL_FILE).is_file()))
    }

    /// Whether `root` is a managed tree's root (the outermost one).
    pub fn is_managed_root(root: &Path) -> Result<bool, Error> {
        let real = root.canonicalize().map_err(|e| err("usage", format!("{}: {e}", root.display())))?;
        Ok(managed_root(&real)?.as_deref() == Some(real.as_path()))
    }
}

// ---------------------------------------------------------------- store

/// A statement's SQL: one text for every dialect, or one per dialect.
#[derive(Debug, Clone)]
pub struct Sql(Value);

impl Sql {
    /// The same text for every backend (parameters as `?1` work only in sqlite; use
    /// [`Sql::per`] when a statement has parameters and must also run on postgres).
    pub fn same(text: &str) -> Sql {
        Sql(json!(text))
    }
    /// SQLite's text and PostgreSQL's.
    pub fn per(sqlite: &str, postgres: &str) -> Sql {
        Sql(json!({ "sqlite": sqlite, "postgres": postgres }))
    }
    /// Only SQLite's (refused, by name, where the person chose postgres).
    pub fn sqlite(text: &str) -> Sql {
        Sql(json!({ "sqlite": text }))
    }
    /// Only PostgreSQL's.
    pub fn postgres(text: &str) -> Sql {
        Sql(json!({ "postgres": text }))
    }
}

/// One statement of a transaction.
#[derive(Debug, Clone)]
pub struct Statement {
    sql: Sql,
    params: Vec<Value>,
    expect: Option<Value>,
}

impl Statement {
    pub fn new(sql: Sql) -> Statement {
        Statement { sql, params: Vec::new(), expect: None }
    }
    pub fn param(mut self, v: impl Into<Value>) -> Statement {
        self.params.push(v.into());
        self
    }
    /// Kept only if exactly `n` rows changed.
    pub fn changed(mut self, n: usize) -> Statement {
        self.expect = Some(json!({ "changed": n }));
        self
    }
    /// Kept only if it returns rows (`true`) or none (`false`).
    pub fn rows(mut self, some: bool) -> Statement {
        self.expect = Some(json!({ "rows": some }));
        self
    }
    fn json(&self) -> Value {
        let mut v = json!({ "sql": self.sql.0, "params": self.params });
        if let Some(e) = &self.expect {
            v["expect"] = e.clone();
        }
        v
    }
}

/// What a transaction did.
#[derive(Debug, Clone)]
pub struct Tx {
    pub committed: bool,
    /// Per statement: `{"changed": n}` or `{"columns", "rows", "truncated"}`.
    pub results: Vec<Value>,
    /// When not committed: the statement whose expectation did not hold.
    pub failed: Option<Value>,
}

/// A key's value and version (0: no such key).
#[derive(Debug, Clone)]
pub struct Kv {
    pub value: Option<Value>,
    pub version: i64,
}

/// A program's state in one scope.
#[derive(Debug, Clone)]
pub struct Store {
    cpt: Cpt,
    ext: String,
    scope: String,
    tree_local: bool,
}

impl Store {
    /// For the operator's scope: keep it per managed tree too. (A compartment's state is
    /// always per tree.)
    pub fn tree_local(mut self) -> Self {
        self.tree_local = true;
        self
    }

    fn req(&self, op: &str) -> Value {
        let mut request = json!({ "schema": "cpt.store/1", "op": op, "ext": self.ext, "scope": self.scope });
        if self.tree_local {
            request["tree_local"] = json!(true);
        }
        request
    }

    fn go(&self, r: &Value) -> Result<Answer, Error> {
        self.cpt.send(&["store"], r, "cpt.store/1")
    }

    /// The backend's dialect (`sqlite`, `postgres`).
    pub fn dialect(&self) -> Result<String, Error> {
        Ok(self.go(&self.req("info"))?.value["dialect"].as_str().unwrap_or_default().to_owned())
    }

    /// Apply the steps not applied yet (a step may hold several statements). A step that
    /// ran may not change: add a new one.
    pub fn migrate(&self, steps: &[(i64, Sql)]) -> Result<Vec<i64>, Error> {
        let mut r = self.req("migrate");
        r["steps"] = steps.iter().map(|(v, s)| json!({ "version": v, "sql": s.0 })).collect();
        let a = self.go(&r)?;
        Ok(a.value["applied"].as_array().map(|x| x.iter().filter_map(Value::as_i64).collect()).unwrap_or_default())
    }

    /// A read-only statement's rows (each an object by column name).
    pub fn query(&self, sql: Sql, params: &[Value]) -> Result<Vec<Value>, Error> {
        let mut r = self.req("query");
        r["sql"] = sql.0;
        r["params"] = json!(params);
        Ok(self.go(&r)?.value["rows"].as_array().cloned().unwrap_or_default())
    }

    /// One statement, its own transaction: how many rows changed.
    pub fn exec(&self, sql: Sql, params: &[Value]) -> Result<u64, Error> {
        let mut r = self.req("exec");
        r["sql"] = sql.0;
        r["params"] = json!(params);
        Ok(self.go(&r)?.value["results"][0]["changed"].as_u64().unwrap_or_default())
    }

    /// Statements in one transaction, kept only if every expectation holds.
    pub fn tx(&self, statements: &[Statement]) -> Result<Tx, Error> {
        let mut r = self.req("tx");
        r["statements"] = statements.iter().map(Statement::json).collect();
        let a = self.go(&r)?;
        Ok(Tx {
            committed: a.value["committed"] == true,
            results: a.value["results"].as_array().cloned().unwrap_or_default(),
            failed: a.value.get("failed").cloned(),
        })
    }

    pub fn get(&self, key: &str) -> Result<Kv, Error> {
        let mut r = self.req("kv.get");
        r["key"] = json!(key);
        let a = self.go(&r)?.value;
        Ok(Kv { value: if a["found"] == true { Some(a["value"].clone()) } else { None }, version: a["version"].as_i64().unwrap_or_default() })
    }

    pub fn put(&self, key: &str, value: &Value) -> Result<(), Error> {
        let mut r = self.req("kv.put");
        r["key"] = json!(key);
        r["value"] = value.clone();
        self.go(&r).map(|_| ())
    }

    /// Set `key` only if its version is still `version` (0: only if it does not exist):
    /// the new version, or `None` when someone changed it first.
    pub fn cas(&self, key: &str, value: &Value, version: i64) -> Result<Option<i64>, Error> {
        let mut r = self.req("kv.cas");
        r["key"] = json!(key);
        r["value"] = value.clone();
        r["version"] = json!(version);
        Ok(self.go(&r)?.value["version"].as_i64())
    }

    /// Keys starting with `prefix`, in order: `(key, value, version)`.
    pub fn list(&self, prefix: &str) -> Result<Vec<(String, Value, i64)>, Error> {
        let mut r = self.req("kv.list");
        r["prefix"] = json!(prefix);
        let a = self.go(&r)?.value;
        Ok(a["items"]
            .as_array()
            .map(|xs| xs.iter().map(|x| (x["key"].as_str().unwrap_or_default().to_owned(), x["value"].clone(), x["version"].as_i64().unwrap_or_default())).collect())
            .unwrap_or_default())
    }

    pub fn delete(&self, key: &str) -> Result<bool, Error> {
        let mut r = self.req("kv.delete");
        r["key"] = json!(key);
        Ok(self.go(&r)?.value["deleted"] == true)
    }
}

// ---------------------------------------------------------------- dialog

/// A question to the person.
#[derive(Debug, Clone)]
pub struct Question {
    kind: &'static str,
    prompt: String,
    options: Vec<String>,
    person_only: bool,
    carries: bool,
}

impl Question {
    /// Yes or no.
    pub fn confirm(prompt: &str) -> Question {
        Question { kind: "confirm", prompt: prompt.into(), options: Vec::new(), person_only: false, carries: false }
    }
    /// One of `options` (single words).
    pub fn choose(prompt: &str, options: &[&str]) -> Question {
        Question { kind: "choose", prompt: prompt.into(), options: options.iter().map(|s| s.to_string()).collect(), person_only: false, carries: false }
    }
    /// Free words.
    pub fn text(prompt: &str) -> Question {
        Question { kind: "text", prompt: prompt.into(), options: Vec::new(), person_only: false, carries: false }
    }
    /// Only the person answers it, at the terminal.
    pub fn person_only(mut self) -> Question {
        self.person_only = true;
        self
    }
    /// It holds another compartment's information: shown and answered at the terminal only.
    pub fn carries(mut self) -> Question {
        self.carries = true;
        self
    }
}

/// Where a question is.
#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    /// The person answered: the chosen option, or the text.
    Answered { id: String, value: Value, via: String },
    /// It waits in the person's queue: ask [`Dialog::status`] later.
    Queued { id: String },
    /// Closed without an answer.
    Closed { id: String },
}

fn asked(v: &Value) -> Asked {
    let id = v["id"].as_str().unwrap_or_default().to_owned();
    match v["status"].as_str() {
        Some("answered") => Asked::Answered { id, value: v["value"].clone(), via: v["answer"]["via"].as_str().unwrap_or_default().to_owned() },
        Some("closed") => Asked::Closed { id },
        _ => Asked::Queued { id },
    }
}

/// A program's questions to the person.
#[derive(Debug, Clone)]
pub struct Dialog {
    cpt: Cpt,
    ext: String,
}

impl Dialog {
    fn req(&self, op: &str) -> Value {
        json!({ "schema": "cpt.dialog/1", "op": op, "ext": self.ext })
    }

    fn put(&self, op: &str, scope: &str, q: &Question, reference: Option<&str>) -> Result<Asked, Error> {
        let mut r = self.req(op);
        r["scope"] = json!(scope);
        r["prompt"] = json!(q.prompt);
        if op == "ask" {
            r["kind"] = json!(q.kind);
            r["options"] = json!(q.options);
        }
        if let Some(reference) = reference {
            r["reference"] = json!(reference);
        }
        r["person_only"] = json!(q.person_only);
        r["carries"] = json!(q.carries);
        // The person is at this terminal: cpt asks there.
        let a = if std::io::stdin().is_terminal() { self.cpt.at_terminal(&["dialog"], &r, "cpt.dialog/1")? } else { self.cpt.send(&["dialog"], &r, "cpt.dialog/1")? };
        Ok(asked(&a.value))
    }

    /// Ask the person about `scope` (a compartment, or [`OPERATOR`]).
    pub fn ask(&self, scope: &str, q: &Question) -> Result<Asked, Error> {
        self.put("ask", scope, q, None)
    }

    /// Tell the person something; nothing to answer.
    pub fn inform(&self, scope: &str, text: &str) -> Result<Asked, Error> {
        self.notify(scope, text, None)
    }

    /// Reuse this notice in the same tree and scope if the program retries.
    pub fn inform_once(&self, scope: &str, reference: &str, text: &str) -> Result<Asked, Error> {
        self.notify(scope, text, Some(reference))
    }

    fn notify(&self, scope: &str, text: &str, reference: Option<&str>) -> Result<Asked, Error> {
        self.put("inform", scope, &Question { kind: "inform", prompt: text.into(), options: Vec::new(), person_only: false, carries: false }, reference)
    }

    /// Where question `id` is.
    pub fn status(&self, id: &str) -> Result<Asked, Error> {
        let mut r = self.req("status");
        r["id"] = json!(id);
        Ok(asked(&self.cpt.send(&["dialog"], &r, "cpt.dialog/1")?.value))
    }

    /// For a surface: the questions it shows.
    pub fn pending(&self) -> Result<Vec<Value>, Error> {
        Ok(self.cpt.send(&["dialog"], &self.req("pending"), "cpt.dialog/1")?.value["items"].as_array().cloned().unwrap_or_default())
    }

    /// For a surface: the person's answer to `id`.
    pub fn answer(&self, id: &str, word: &str, note: &str) -> Result<Asked, Error> {
        let mut r = self.req("answer");
        r["id"] = json!(id);
        r["word"] = json!(word);
        r["note"] = json!(note);
        Ok(asked(&self.cpt.send(&["dialog"], &r, "cpt.dialog/1")?.value))
    }
}
