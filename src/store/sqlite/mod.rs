//! SQLite access policy, migrations and transactions.
use super::*;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

mod delivery;
use super::delivery::{Durable, Publisher, ReceiptBatch, RecordedOp};

const READ_ONLY: u8 = 1;
const WRITE: u8 = 2;
const INTERNAL: u8 = 3;

pub struct Sqlite {
    c: rusqlite::Connection,
    mode: Arc<AtomicU8>,
    delivery_lock: PathBuf,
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
             CREATE TABLE IF NOT EXISTS cpt_kv (key TEXT PRIMARY KEY, value TEXT NOT NULL, version INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS cpt_outbox (tree TEXT NOT NULL, id TEXT PRIMARY KEY, event TEXT NOT NULL, attempted INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS cpt_receipts (tree TEXT NOT NULL, id TEXT NOT NULL, digest TEXT NOT NULL, answer TEXT NOT NULL, PRIMARY KEY(tree,id));",
        )
        .map_err(sqlerr)?;
        let mode = Arc::new(AtomicU8::new(READ_ONLY));
        let m = mode.clone();
        c.authorizer(Some(move |ctx: AuthContext<'_>| authorize(m.load(Ordering::SeqCst), &ctx)));
        Ok(Sqlite { c, mode, delivery_lock: file.with_extension("sqlite.delivery.lock") })
    }

    fn set(&self, m: u8) {
        self.mode.store(m, Ordering::SeqCst);
    }

    fn run_one(c: &rusqlite::Connection, sql: &str, params: &[Value]) -> Result<(Value, usize, usize), String> {
        cpt_client::sqlite::run_one(c, sql, params).map_err(sqlerr)
    }
}

// The user statements and their receipt share one IMMEDIATE transaction.
struct Batch<'a> {
    c: &'a rusqlite::Connection,
    mode: &'a AtomicU8,
}

impl Batch<'_> {
    fn set(&self, m: u8) {
        self.mode.store(m, Ordering::SeqCst);
    }
}

impl Sqlite {
    fn atomic<T>(&mut self, f: impl FnOnce(&mut Batch<'_>) -> Result<T, String>) -> Result<T, String> {
        self.set(INTERNAL);
        let result = (|| {
            let tx = self.c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(sqlerr)?;
            let value = f(&mut Batch { c: &tx, mode: &self.mode });
            self.mode.store(INTERNAL, Ordering::SeqCst);
            let value = value?;
            tx.commit().map_err(sqlerr)?;
            Ok(value)
        })();
        self.set(READ_ONLY);
        result
    }
}

impl Backend for Sqlite {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }
    fn migrate(&mut self, steps: &[(i64, String)]) -> Result<Value, String> {
        self.atomic(|b| b.migrate(steps))
    }
    fn query(&mut self, sql: &str, params: &[Value]) -> Result<Value, String> {
        self.set(READ_ONLY);
        Ok(Self::run_one(&self.c, sql, params)?.0)
    }
    fn tx(&mut self, stmts: &[(String, Vec<Value>, Option<Expect>)], internal: bool) -> Result<Value, String> {
        self.atomic(|b| b.tx(stmts, internal))
    }
}

impl Backend for Batch<'_> {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    fn migrate(&mut self, steps: &[(i64, String)]) -> Result<Value, String> {
        self.set(INTERNAL);
        let applied: BTreeMap<i64, String> = {
            let mut st = self.c.prepare("SELECT version, sha256 FROM cpt_migrations").map_err(sqlerr)?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(sqlerr)?;
            rows.collect::<Result<_, _>>().map_err(sqlerr)?
        };
        let version = applied.keys().chain(steps.iter().map(|(v, _)| v)).max().copied().unwrap_or(0);
        let mut done = Vec::new();
        for (v, sql, sha) in cpt_client::sqlite::migration_plan(&applied, steps)? {
            let tx = self.c;
            self.set(WRITE);
            let r = tx.execute_batch(sql).map_err(sqlerr);
            self.set(INTERNAL);
            r.map_err(|e| format!("migration {v}: {e}"))?;
            tx.execute("INSERT INTO cpt_migrations (version, sha256, at) VALUES (?1, ?2, ?3)", rusqlite::params![v, sha, crate::clock::now_unix()])
                .map_err(sqlerr)?;

            done.push(v);
        }

        Ok(json!({ "applied": done, "version": version }))
    }

    fn query(&mut self, sql: &str, params: &[Value]) -> Result<Value, String> {
        self.set(READ_ONLY);
        Ok(Sqlite::run_one(self.c, sql, params)?.0)
    }

    fn tx(&mut self, stmts: &[(String, Vec<Value>, Option<Expect>)], internal: bool) -> Result<Value, String> {
        // A failed expectation rolls back the statements, but the outer transaction
        // can still persist the failed outcome and its receipt.
        self.set(INTERNAL);
        let tx = self.c;
        tx.execute_batch("SAVEPOINT statements").map_err(sqlerr)?;
        let mut results = Vec::new();
        let mut failed = None;
        for (i, (sql, params, expect)) in stmts.iter().enumerate() {
            self.set(if internal { INTERNAL } else { WRITE });
            let r = Sqlite::run_one(tx, sql, params);
            self.set(INTERNAL);
            let (v, changed, rows) = r.map_err(|e| format!("statement {i}: {e}"))?;
            results.push(v);
            if let Some(x) = expect {
                let bad = cpt_client::sqlite::expectation_failed(x.changed, x.rows, changed, rows);
                if bad {
                    failed = Some(json!({ "statement": i, "expected": { "changed": x.changed, "rows": x.rows }, "changed": changed, "rows": rows }));
                    break;
                }
            }
        }
        self.set(INTERNAL);
        let out = if let Some(f) = failed {
            tx.execute_batch("ROLLBACK TO statements").map_err(sqlerr)?;
            json!({ "committed": false, "failed": f, "results": results })
        } else {
            json!({ "committed": true, "results": results })
        };
        tx.execute_batch("RELEASE statements").map_err(sqlerr)?;
        Ok(out)
    }
}
