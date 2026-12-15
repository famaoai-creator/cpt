//! SQLite statement results and migration rules shared by the host and in-memory tests.
//! Authorization, locking and transaction lifetime belong to the caller.
use rusqlite::types::Value as Sql;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub const MAX_ROWS: usize = 10_000;

pub fn expectation_failed(expected: Option<usize>, any: Option<bool>, changed: usize, rows: usize) -> bool {
    expected.is_some_and(|n| n != changed) || any.is_some_and(|want| want != (rows > 0))
}

pub fn migration_plan<'a>(applied: &BTreeMap<i64, String>, steps: &'a [(i64, String)]) -> Result<Vec<(i64, &'a str, String)>, String> {
    let top = applied.keys().max().copied().unwrap_or(0);
    let mut done = Vec::new();
    let mut prev = 0;
    for (v, sql) in steps {
        if *v <= prev {
            return Err(format!("migration versions go up: {v} after {prev}"));
        }
        prev = *v;
        let sha = crate::sha256_hex(sql.as_bytes());
        if let Some(was) = applied.get(v) {
            if *was != sha {
                return Err(format!("migration {v} changed since it ran (sha256 {was}, now {sha}): add a new step instead"));
            }
            continue;
        }
        if *v < top {
            return Err(format!("migration {v} is older than the applied {top}: add a new step instead"));
        }
        done.push((*v, sql.as_str(), sha));
    }
    Ok(done)
}
pub fn run_one(c: &rusqlite::Connection, sql: &str, params: &[Value]) -> Result<(Value, usize, usize), rusqlite::Error> {
    let before = c.total_changes();
    let mut st = c.prepare(sql)?;
    let args: Vec<Sql> = params.iter().map(to_sql).collect();
    let names: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
    if names.is_empty() {
        st.execute(rusqlite::params_from_iter(args))?;
        let n = if c.total_changes() == before { 0 } else { c.changes() as usize };
        return Ok((json!({ "changed": n }), n, 0));
    }
    let mut rows = st.query(rusqlite::params_from_iter(args))?;
    let (mut out, mut truncated) = (Vec::new(), false);
    while let Some(r) = rows.next()? {
        if out.len() == MAX_ROWS {
            truncated = true;
            break;
        }
        let mut m = Map::new();
        for (i, n) in names.iter().enumerate() {
            m.insert(n.clone(), from_sql(r.get::<_, Sql>(i)?));
        }
        out.push(Value::Object(m));
    }
    // Reset RETURNING even when the display limit stopped row collection.
    drop(rows);
    let n = out.len();
    let changed = if c.total_changes() == before { 0 } else { c.changes() as usize };
    let mut result = json!({ "columns": names, "rows": out, "truncated": truncated });
    if !st.readonly() {
        result["changed"] = json!(changed);
    }
    Ok((result, changed, n))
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
        Sql::Blob(b) => json!({ "$blob": crate::hex(b) }),
    }
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}
