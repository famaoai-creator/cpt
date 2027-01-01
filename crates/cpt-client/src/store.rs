//! Program state (`cpt.store/1`): SQL dialects, migrations, transactions, KV, and local test backend.
use super::{Answer, Cpt, Error};
use serde_json::{json, Value};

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
    /// SQLite's text and PostgreSQL's from one: parameters `?N` become `$N` (outside quotes),
    /// and `WITHOUT ROWID` (SQLite's storage choice) goes. For statements written in the
    /// common subset of both.
    pub fn numbered(text: &str) -> Sql {
        let mut pg = String::with_capacity(text.len());
        let (mut chars, mut quoted) = (text.chars().peekable(), false);
        while let Some(c) = chars.next() {
            if c == '\'' {
                quoted = !quoted;
            }
            if c == '?' && !quoted && chars.peek().is_some_and(char::is_ascii_digit) {
                pg.push('$');
            } else {
                pg.push(c);
            }
        }
        Sql::per(text, &pg.replace(" WITHOUT ROWID", ""))
    }
    /// Only SQLite's (refused, by name, where the person chose postgres).
    pub fn sqlite(text: &str) -> Sql {
        Sql(json!({ "sqlite": text }))
    }
    /// Only PostgreSQL's.
    pub fn postgres(text: &str) -> Sql {
        Sql(json!({ "postgres": text }))
    }
    /// The text for `dialect` (`sqlite`, `postgres`), as cpt picks it.
    pub fn text(&self, dialect: &str) -> Option<&str> {
        self.0.as_str().or_else(|| self.0[dialect].as_str())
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
    /// Its SQL, parameters and expectation (`{"changed": n}` or `{"rows": bool}`).
    pub fn parts(&self) -> (&Sql, &[Value], Option<&Value>) {
        (&self.sql, &self.params, self.expect.as_ref())
    }
    pub fn new(sql: Sql) -> Statement {
        Statement { sql, params: Vec::new(), expect: None }
    }
    /// [`Sql::numbered`] text with its parameters, in order.
    pub fn numbered(text: &str, params: Vec<Value>) -> Statement {
        Statement { sql: Sql::numbered(text), params, expect: None }
    }
    pub fn param(mut self, v: impl Into<Value>) -> Statement {
        self.params.push(v.into());
        self
    }
    /// Kept only if exactly `n` rows changed.
    pub fn changed(mut self, n: usize) -> Statement {
        self.expect.get_or_insert_with(|| json!({}))["changed"] = json!(n);
        self
    }
    /// Kept only if it returns rows (`true`) or none (`false`).
    pub fn rows(mut self, some: bool) -> Statement {
        self.expect.get_or_insert_with(|| json!({}))["rows"] = json!(some);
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
    grant: Option<String>,
    operation_id: Option<String>,
}

pub type KvEntry = (String, Value, i64);
/// The typed result and whether a later call must finish audit delivery.
#[derive(Debug)]
pub struct StoreOutcome<T> {
    pub value: T,
    pub audit_pending: bool,
}

impl Cpt {
    /// The state of program `ext` for `scope` (a compartment, or [`crate::OPERATOR`]).
    pub fn store(&self, ext: &str, scope: &str) -> Store {
        Store { cpt: self.clone(), ext: ext.into(), scope: scope.into(), tree_local: false, grant: None, operation_id: None }
    }
}

impl Store {
    /// Use a fresh ID for one operator write. Reuse it only to retry that exact request.
    pub fn operation_id(mut self, id: &str) -> Self {
        self.operation_id = Some(id.to_owned());
        self
    }

    /// For the operator's scope: keep it per managed tree too. (A compartment's state is
    /// always per tree.)
    pub fn tree_local(mut self) -> Self {
        self.tree_local = true;
        self
    }

    /// For the operator's gate: the grant cpt gave this start of it (`store.grant` in its
    /// `cpt.gate/1` request). See [`Store::for_gate`].
    pub fn granted(mut self, grant: &str) -> Self {
        self.grant = Some(grant.to_owned());
        self
    }

    /// The operator's gate's store, from its `cpt.gate/1` request: `None` when gate.toml
    /// names no store. `scope`: [`crate::OPERATOR`] or the request's compartment.
    pub fn for_gate(request: &Value, scope: &str) -> Option<Store> {
        let s = &request["store"];
        let (ext, grant, cpt) = (s["ext"].as_str()?, s["grant"].as_str()?, s["cpt"].as_str()?);
        let mut cpt = Cpt::new(cpt);
        if let Some(root) = request["managed_root"].as_str() {
            cpt = cpt.in_dir(root);
        }
        Some(cpt.store(ext, scope).granted(grant))
    }

    fn req(&self, op: &str) -> Value {
        let mut request = json!({ "schema": "cpt.store/1", "op": op, "ext": self.ext, "scope": self.scope });
        if let Some(id) = &self.operation_id {
            request["operation_id"] = json!(id);
        }
        if self.tree_local {
            request["tree_local"] = json!(true);
        }
        if let Some(g) = &self.grant {
            request["grant"] = json!(g);
        }
        request
    }

    fn go(&self, r: &Value) -> Result<Answer, Error> {
        self.cpt.send(&["store"], r, "cpt.store/1")
    }

    /// The backend's dialect (`sqlite`, `postgres`).
    pub fn dialect(&self) -> Result<String, Error> {
        Ok(self.dialect_with_status()?.value)
    }
    pub fn dialect_with_status(&self) -> Result<StoreOutcome<String>, Error> {
        let answer = self.go(&self.req("info"))?;
        let audit_pending = answer.value["audit_pending"] == true;
        Ok(StoreOutcome { audit_pending, value: answer.value["dialect"].as_str().unwrap_or_default().to_owned() })
    }

    /// Apply the steps not applied yet (a step may hold several statements). A step that
    /// ran may not change: add a new one.
    pub fn migrate(&self, steps: &[(i64, Sql)]) -> Result<Vec<i64>, Error> {
        Ok(self.migrate_with_status(steps)?.value)
    }
    pub fn migrate_with_status(&self, steps: &[(i64, Sql)]) -> Result<StoreOutcome<Vec<i64>>, Error> {
        let mut r = self.req("migrate");
        r["steps"] = steps.iter().map(|(v, s)| json!({ "version": v, "sql": s.0 })).collect();
        let answer = self.go(&r)?;
        let audit_pending = answer.value["audit_pending"] == true;
        let a = answer;
        Ok(StoreOutcome { audit_pending, value: a.value["applied"].as_array().map(|x| x.iter().filter_map(Value::as_i64).collect()).unwrap_or_default() })
    }

    /// A read-only statement's rows (each an object by column name).
    pub fn query(&self, sql: Sql, params: &[Value]) -> Result<Vec<Value>, Error> {
        Ok(self.query_with_status(sql, params)?.value)
    }
    pub fn query_with_status(&self, sql: Sql, params: &[Value]) -> Result<StoreOutcome<Vec<Value>>, Error> {
        let mut r = self.req("query");
        r["sql"] = sql.0;
        r["params"] = json!(params);
        let answer = self.go(&r)?;
        let audit_pending = answer.value["audit_pending"] == true;
        Ok(StoreOutcome { audit_pending, value: answer.value["rows"].as_array().cloned().unwrap_or_default() })
    }

    /// One statement, its own transaction: how many rows changed.
    pub fn exec(&self, sql: Sql, params: &[Value]) -> Result<u64, Error> {
        Ok(self.exec_with_status(sql, params)?.value)
    }
    pub fn exec_with_status(&self, sql: Sql, params: &[Value]) -> Result<StoreOutcome<u64>, Error> {
        let mut r = self.req("exec");
        r["sql"] = sql.0;
        r["params"] = json!(params);
        let answer = self.go(&r)?;
        let audit_pending = answer.value["audit_pending"] == true;
        Ok(StoreOutcome { audit_pending, value: answer.value["results"][0]["changed"].as_u64().unwrap_or_default() })
    }

    /// Statements in one transaction, kept only if every expectation holds.
    pub fn tx(&self, statements: &[Statement]) -> Result<Tx, Error> {
        Ok(self.tx_with_status(statements)?.value)
    }
    pub fn tx_with_status(&self, statements: &[Statement]) -> Result<StoreOutcome<Tx>, Error> {
        let mut r = self.req("tx");
        r["statements"] = statements.iter().map(Statement::json).collect();
        let answer = self.go(&r)?;
        let audit_pending = answer.value["audit_pending"] == true;
        let a = answer;
        Ok(StoreOutcome {
            audit_pending,
            value: Tx {
                committed: a.value["committed"] == true,
                results: a.value["results"].as_array().cloned().unwrap_or_default(),
                failed: a.value.get("failed").cloned(),
            },
        })
    }

    pub fn get(&self, key: &str) -> Result<Kv, Error> {
        Ok(self.get_with_status(key)?.value)
    }
    pub fn get_with_status(&self, key: &str) -> Result<StoreOutcome<Kv>, Error> {
        let mut r = self.req("kv.get");
        r["key"] = json!(key);
        let answer = self.go(&r)?;
        let audit_pending = answer.value["audit_pending"] == true;
        let a = answer.value;
        Ok(StoreOutcome {
            audit_pending,
            value: Kv { value: if a["found"] == true { Some(a["value"].clone()) } else { None }, version: a["version"].as_i64().unwrap_or_default() },
        })
    }

    pub fn put(&self, key: &str, value: &Value) -> Result<(), Error> {
        self.put_with_status(key, value).map(|_| ())
    }
    pub fn put_with_status(&self, key: &str, value: &Value) -> Result<StoreOutcome<()>, Error> {
        let mut r = self.req("kv.put");
        r["key"] = json!(key);
        r["value"] = value.clone();
        let answer = self.go(&r)?;
        let audit_pending = answer.value["audit_pending"] == true;
        Ok(StoreOutcome { audit_pending, value: () })
    }

    /// Set `key` only if its version is still `version` (0: only if it does not exist):
    /// the new version, or `None` when someone changed it first.
    pub fn cas(&self, key: &str, value: &Value, version: i64) -> Result<Option<i64>, Error> {
        Ok(self.cas_with_status(key, value, version)?.value)
    }
    pub fn cas_with_status(&self, key: &str, value: &Value, version: i64) -> Result<StoreOutcome<Option<i64>>, Error> {
        let mut r = self.req("kv.cas");
        r["key"] = json!(key);
        r["value"] = value.clone();
        r["version"] = json!(version);
        let answer = self.go(&r)?;
        let audit_pending = answer.value["audit_pending"] == true;
        Ok(StoreOutcome { audit_pending, value: answer.value["version"].as_i64() })
    }

    /// Keys starting with `prefix`, in order: `(key, value, version)`.
    pub fn list(&self, prefix: &str) -> Result<Vec<(String, Value, i64)>, Error> {
        Ok(self.list_with_status(prefix)?.value)
    }
    pub fn list_with_status(&self, prefix: &str) -> Result<StoreOutcome<Vec<KvEntry>>, Error> {
        let mut r = self.req("kv.list");
        r["prefix"] = json!(prefix);
        let answer = self.go(&r)?;
        let audit_pending = answer.value["audit_pending"] == true;
        let a = answer.value;
        Ok(StoreOutcome {
            audit_pending,
            value: a["items"]
                .as_array()
                .map(|xs| {
                    xs.iter()
                        .map(|x| (x["key"].as_str().unwrap_or_default().to_owned(), x["value"].clone(), x["version"].as_i64().unwrap_or_default()))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    pub fn delete(&self, key: &str) -> Result<bool, Error> {
        Ok(self.delete_with_status(key)?.value)
    }
    pub fn delete_with_status(&self, key: &str) -> Result<StoreOutcome<bool>, Error> {
        let mut r = self.req("kv.delete");
        r["key"] = json!(key);
        let answer = self.go(&r)?;
        let audit_pending = answer.value["audit_pending"] == true;
        Ok(StoreOutcome { audit_pending, value: answer.value["deleted"] == true })
    }
}

/// What a program needs of its store: cpt's ([`Store`]), or, in its tests, a local SQLite
/// with the same semantics (`local::Local`, feature `local-store`).
pub trait Db {
    fn migrate(&self, steps: &[(i64, Sql)]) -> Result<Vec<i64>, Error>;
    fn query(&self, sql: Sql, params: &[Value]) -> Result<Vec<Value>, Error>;
    fn tx(&self, statements: &[Statement]) -> Result<Tx, Error>;
}

impl Db for Store {
    fn migrate(&self, steps: &[(i64, Sql)]) -> Result<Vec<i64>, Error> {
        Store::migrate(self, steps)
    }
    fn query(&self, sql: Sql, params: &[Value]) -> Result<Vec<Value>, Error> {
        Store::query(self, sql, params)
    }
    fn tx(&self, statements: &[Statement]) -> Result<Tx, Error> {
        Store::tx(self, statements)
    }
}

/// A store for a program's tests: SQLite in memory, kept as cpt's SQLite backend keeps it
/// (one IMMEDIATE transaction per `tx`, nothing kept when an expectation does not hold, the
/// same answers). It does not refuse what cpt refuses (ATTACH, pragmas, `cpt_*`): test
/// those against `cpt store`.
#[cfg(feature = "local-store")]
pub mod local {
    use super::{Db, Error, Sql, Statement, Tx};
    use crate::err;
    use serde_json::{json, Value};
    use std::sync::Mutex;

    pub struct Local(Mutex<rusqlite::Connection>);

    fn e(x: rusqlite::Error) -> Error {
        err("store", x.to_string())
    }

    /// `(answer, changed, rows)`, as cpt answers one statement.
    fn one(c: &rusqlite::Connection, text: &str, params: &[Value]) -> Result<(Value, usize, usize), Error> {
        crate::sqlite::run_one(c, text, params).map_err(e)
    }
    impl Local {
        /// An empty store with `steps` applied.
        pub fn new(steps: &[(i64, Sql)]) -> Local {
            let c = rusqlite::Connection::open_in_memory().expect("in-memory SQLite");
            c.pragma_update(None, "foreign_keys", "ON").expect("foreign keys");
            let l = Local(Mutex::new(c));
            l.migrate(steps).expect("the steps apply");
            l
        }
        /// Statements run as they are, for a test's setup.
        pub fn exec(&self, text: &str) {
            self.0.lock().unwrap().execute_batch(text).unwrap();
        }
        /// One value (the first column of the first row).
        pub fn value(&self, text: &str) -> Value {
            let c = self.0.lock().unwrap();
            one(&c, text, &[]).unwrap().0["rows"][0].as_object().and_then(|o| o.values().next().cloned()).unwrap_or(Value::Null)
        }
    }

    impl Db for Local {
        fn migrate(&self, steps: &[(i64, Sql)]) -> Result<Vec<i64>, Error> {
            let mut conn = self.0.lock().unwrap();
            let c = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(e)?;
            c.execute_batch("CREATE TABLE IF NOT EXISTS local_steps (version INTEGER PRIMARY KEY, sha256 TEXT NOT NULL)").map_err(e)?;
            let prior = {
                let mut st = c.prepare("SELECT version,sha256 FROM local_steps").map_err(e)?;
                let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
                rows.collect::<Result<_, _>>().map_err(e)?
            };
            let steps = steps
                .iter()
                .map(|(v, s)| s.text("sqlite").map(|sql| (*v, sql.to_owned())).ok_or_else(|| err("refused", "no sqlite text")))
                .collect::<Result<Vec<_>, _>>()?;
            let mut applied = Vec::new();
            for (v, sql, sha) in crate::sqlite::migration_plan(&prior, &steps).map_err(|msg| err("store", msg))? {
                c.execute_batch(sql).map_err(e)?;
                c.execute("INSERT INTO local_steps VALUES (?1,?2)", rusqlite::params![v, sha]).map_err(e)?;
                applied.push(v);
            }
            c.commit().map_err(e)?;
            Ok(applied)
        }
        fn query(&self, sql: Sql, params: &[Value]) -> Result<Vec<Value>, Error> {
            let c = self.0.lock().unwrap();
            let text = sql.text("sqlite").ok_or_else(|| err("refused", "no sqlite text"))?;
            if !c.prepare(text).map_err(e)?.readonly() {
                return Err(err("refused", "query must be read-only"));
            }
            Ok(one(&c, text, params)?.0["rows"].as_array().cloned().unwrap_or_default())
        }
        fn tx(&self, statements: &[Statement]) -> Result<Tx, Error> {
            let mut c = self.0.lock().unwrap();
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(e)?;
            let mut results = Vec::new();
            for (i, s) in statements.iter().enumerate() {
                let (sql, params, expect) = s.parts();
                let text = sql.text("sqlite").ok_or_else(|| err("refused", "no sqlite text"))?;
                let (v, changed, rows) = one(&tx, text, params).map_err(|x| err("store", format!("statement {i}: {}", x.message)))?;
                results.push(v);
                if let Some(x) = expect {
                    let bad = crate::sqlite::expectation_failed(x["changed"].as_u64().map(|n| n as usize), x["rows"].as_bool(), changed, rows);
                    if bad {
                        return Ok(Tx { committed: false, results, failed: Some(json!({ "statement": i, "expected": x, "changed": changed, "rows": rows })) });
                    }
                }
            }
            tx.commit().map_err(e)?;
            Ok(Tx { committed: true, results, failed: None })
        }
    }
}
