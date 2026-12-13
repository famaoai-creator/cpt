//! What sessions used: tokens by model, for each `cpt run`, and `cpt cost`.
//!
//! An agent records its own use in its own folder (Claude Code's transcripts, Codex's
//! rollouts, Devin's database). Its adapter says where ([`Describe::usage`]) and reads
//! the lines; cpt finds the files (only in the agent's folder of that compartment), keeps
//! the calls of the launch (its time, and its conversations when the hook saw them), and
//! records the sum in the audit log as a `usage` event, once per launch. Agents prune old
//! records, so a launch is settled when the next one of its compartment starts, and by
//! `cpt cost`.
//!
//! The figure in money is the list price of those tokens (see [`crate::prices`]).

use crate::adapter::{Adapter, Usage, UsageSource};
use crate::label::CompartmentId;
use crate::prices::{Prices, Tokens};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Calls this close outside a launch's start and end still count as its own.
const SLACK: i64 = 5;

/// A launch, as the audit log tells it.
#[derive(Debug, Clone, Default)]
pub struct Launch {
    pub role: Option<String>,
    pub reference: Option<String>,
    pub run: String,
    pub compartment: String,
    pub llm: String,
    pub agent: Option<String>,
    pub agent_home: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub start: i64,
    pub end: Option<i64>,
    /// The agent's conversations the hook saw in it.
    pub conversations: BTreeSet<String>,
    /// Its `usage` event, once settled.
    pub usage: Option<Value>,
}

/// Every launch recorded under `root`, oldest first.
pub fn launches(root: &Path) -> Result<Vec<Launch>, String> {
    let time = |t: Option<&str>| t.and_then(cpt_adapter::unix_of_rfc3339);
    Ok(crate::index::load(root)?
        .launches()?
        .into_iter()
        .map(|(run, e)| {
            let l = &e.start;
            let s = |k: &str| l[k].as_str().map(str::to_owned);
            Launch {
                run,
                compartment: l["compartment"].as_str().unwrap_or_default().to_owned(),
                llm: l["llm"].as_str().unwrap_or_default().to_owned(),
                role: s("role"),
                reference: s("ref"),
                agent: s("agent"),
                agent_home: s("agent_home"),
                model: s("model"),
                effort: s("effort"),
                start: time(l["time"].as_str()).unwrap_or(0),
                end: time(e.ended_at.as_deref()),
                conversations: e.conversations,
                usage: e.usage,
            }
        })
        .collect())
}

/// The files of `source` in `home`: no symlink followed, nothing outside `home`.
fn files(home: &Path, source: &UsageSource, since: i64) -> Vec<(PathBuf, String)> {
    let Ok(base) = home.canonicalize() else { return Vec::new() };
    let pattern: Vec<&str> = source.glob.split('/').filter(|p| !p.is_empty()).collect();
    if pattern.contains(&"..") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut stack = vec![(base.clone(), String::new())];
    while let Some((dir, rel)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let Ok(meta) = std::fs::symlink_metadata(e.path()) else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            if meta.is_dir() {
                stack.push((e.path(), r));
            } else if meta.is_file() && glob(&pattern, &r.split('/').collect::<Vec<_>>()) {
                let secs = |m: std::io::Result<std::time::SystemTime>| {
                    m.ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
                };
                // A database in WAL mode takes new rows in its `-wal` file first.
                let wal = std::fs::symlink_metadata(e.path().with_file_name(format!("{}-wal", e.file_name().to_string_lossy())));
                let modified = secs(meta.modified()).max(wal.map_or(0, |w| secs(w.modified())));
                if modified + SLACK >= since {
                    out.push((e.path(), r));
                }
            }
        }
    }
    out.sort();
    out
}

/// `**` for any folders, `*` within a name.
fn glob(p: &[&str], path: &[&str]) -> bool {
    match (p.first(), path.first()) {
        (None, None) => true,
        (Some(&"**"), _) => glob(&p[1..], path) || (!path.is_empty() && glob(p, &path[1..])),
        (Some(a), Some(b)) => name_glob(a.as_bytes(), b.as_bytes()) && glob(&p[1..], &path[1..]),
        _ => false,
    }
}

fn name_glob(p: &[u8], s: &[u8]) -> bool {
    match (p.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => name_glob(&p[1..], s) || (!s.is_empty() && name_glob(p, &s[1..])),
        (Some(a), Some(b)) if a == b => name_glob(&p[1..], &s[1..]),
        _ => false,
    }
}

/// The records of one file: its lines, or the rows of the source's query.
fn records(path: &Path, source: &UsageSource) -> Result<Vec<String>, String> {
    match &source.sqlite {
        None => {
            let text = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            Ok(String::from_utf8_lossy(&text).lines().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect())
        }
        Some(query) => {
            use rusqlite::{limits::Limit, Connection, OpenFlags};
            let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
                .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
            // The adapter's query reads this database alone.
            db.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0);
            db.execute_batch("PRAGMA query_only = 1").map_err(|e| e.to_string())?;
            let mut st = db.prepare(query).map_err(|e| format!("{}: {e}", path.display()))?;
            if !st.readonly() || st.column_count() != 1 {
                return Err("a usage query reads one column and writes nothing".into());
            }
            let rows = st.query_map([], |r| r.get::<_, Option<String>>(0)).map_err(|e| e.to_string())?;
            Ok(rows.filter_map(|r| r.ok().flatten()).collect())
        }
    }
}

/// What a launch used, by model: the calls the agent recorded in `home` between `from` and
/// `to`, in the launch's conversations when cpt knows them and the records name them.
pub fn collect(adapter: &dyn Adapter, home: &Path, from: i64, to: i64, conversations: &BTreeSet<String>) -> Result<Vec<Usage>, String> {
    let (from, to) = (from - SLACK, to + SLACK);
    let mut all = Vec::new();
    for (i, source) in adapter.describe().usage.iter().enumerate() {
        for (path, rel) in files(home, source, from) {
            let recs = records(&path, source)?;
            all.extend(adapter.usage(i, &rel, &recs)?);
        }
    }
    let ours = all.iter().any(|u| u.conversation.as_ref().is_some_and(|c| conversations.contains(c)));
    all.retain(|u| !ours || u.conversation.as_ref().is_some_and(|c| conversations.contains(c)));
    // One call recorded several times: the last record.
    let mut calls: BTreeMap<(Option<String>, String), Usage> = BTreeMap::new();
    let mut plain = Vec::new();
    // A running total: the last one in the launch less the last one before it.
    let mut totals: BTreeMap<Option<String>, (Option<Usage>, Option<Usage>)> = BTreeMap::new();
    for u in all {
        let t = u.time.unwrap_or(i64::MIN);
        if u.cumulative {
            let e = totals.entry(u.conversation.clone()).or_default();
            if t < from {
                e.0 = Some(u);
            } else if t <= to {
                e.1 = Some(u);
            }
        } else if (from..=to).contains(&t) {
            match &u.id {
                Some(id) => {
                    calls.insert((u.conversation.clone(), id.clone()), u);
                }
                None => plain.push(u),
            }
        }
    }
    let mut out: Vec<Usage> = calls.into_values().chain(plain).collect();
    for (before, last) in totals.into_values() {
        let Some(last) = last else { continue };
        let b = before.unwrap_or_default();
        out.push(Usage {
            input: last.input.saturating_sub(b.input),
            output: last.output.saturating_sub(b.output),
            cache_read: last.cache_read.saturating_sub(b.cache_read),
            cache_write: last.cache_write.saturating_sub(b.cache_write),
            cache_write_1h: last.cache_write_1h.saturating_sub(b.cache_write_1h),
            ..last
        });
    }
    Ok(out)
}

fn tokens_of(u: &Usage) -> Tokens {
    Tokens {
        input: u.input,
        output: u.output,
        cache_read: u.cache_read,
        cache_write: u.cache_write,
        cache_write_1h: u.cache_write_1h,
        web_searches: u.web_searches,
    }
}

/// By model (and how it ran: fast mode, US-only inference): calls, tokens and their list
/// price, each call priced alone, so a long-context tier applies to the calls that reach
/// it; and the published rules used where the price file gave no rate.
pub fn by_model(usages: &[Usage], prices: Option<&Prices>) -> Value {
    #[derive(Default)]
    struct Part {
        calls: u64,
        tokens: Tokens,
        cost: Option<f64>,
        totals: bool,
        derived: BTreeSet<&'static str>,
    }
    let mut m = BTreeMap::new();
    for u in usages {
        let name = u.model.clone().unwrap_or_else(|| "unknown".into());
        let speed = u.speed.clone().filter(|s| s != "standard");
        let geo = u.geo.clone().filter(|g| g != "global");
        let t = tokens_of(u);
        let mode = crate::prices::Mode { per_call: !u.cumulative, speed: speed.as_deref(), geo: geo.as_deref() };
        let priced = prices.and_then(|p| p.cost(&name, &t, mode));
        // A missing cache rate on one call must not discard priced calls of the same model.
        let e = m.entry((name, speed, geo, priced.is_none())).or_insert_with(|| Part { cost: Some(0.0), ..Part::default() });
        e.calls += 1;
        e.tokens.add(&t);
        if let Some(p) = &priced {
            e.derived.extend(p.derived.iter().copied());
        }
        e.cost = e.cost.zip(priced.map(|p| p.cost)).map(|(a, b)| a + b);
        e.totals |= u.cumulative;
    }
    Value::Array(
        m.into_iter()
            .map(|((model, speed, geo, _), p)| {
                let mut v = json!({ "model": model, "tokens": p.tokens,
                                    "cost": if prices.is_some() { json!(p.cost) } else { Value::Null },
                                    "calls": if p.totals { Value::Null } else { json!(p.calls) } });
                if let Some(s) = speed {
                    v["speed"] = json!(s);
                }
                if let Some(g) = geo {
                    v["geo"] = json!(g);
                }
                if !p.derived.is_empty() {
                    v["derived"] = json!(p.derived);
                }
                v
            })
            .collect(),
    )
}

/// The launch's LLM is on this machine: its adapter names the setting that says where the
/// agent's calls go (`Describe::endpoint_setting`, the API agent's `url`), and the contract
/// sets it to `http://localhost` or `http://127.0.0.1`. Another agent's setting of the same
/// name is not where its calls go, and its calls are priced.
fn on_this_machine(l: &Launch, config_dir: &Path) -> bool {
    let Ok(c) = crate::connect::Connections::load(config_dir) else { return false };
    let Some(kind) = c.kind(&l.llm) else { return false };
    let crate::connect::Kind::Llm { settings, .. } = &kind else { return false };
    let Ok(adapter) = crate::adapter::resolve(&kind, config_dir) else { return false };
    let Some(setting) = adapter.describe().endpoint_setting else { return false };
    settings.get(&setting).and_then(Value::as_str).is_some_and(|u| u.starts_with("http://localhost") || u.starts_with("http://127.0.0.1"))
}

/// The adapter of a launch's LLM, and the agent's folder for it.
pub(crate) fn agent_of(l: &Launch, config_dir: &Path, state_dir: &Path) -> Result<(crate::adapter::Handle, PathBuf), String> {
    let connections = crate::connect::Connections::load(config_dir)?;
    let kind = connections.kind(&l.llm).ok_or_else(|| format!("the LLM '{}' is no longer defined", l.llm))?;
    let adapter = crate::adapter::resolve(&kind, config_dir)?;
    let home = match &l.agent_home {
        Some(h) => PathBuf::from(h),
        None => state_dir.join("agents").join(format!("{}{}", l.compartment, adapter.describe().home_suffix)),
    };
    Ok((adapter, home))
}

/// Record what every ended launch under `root` (of `only`, if given) used, once. Returns
/// the launches settled; one whose records cannot be read is left for later.
pub fn settle(root: &Path, config_dir: &Path, state_dir: &Path, only: Option<&CompartmentId>) -> Result<Vec<String>, String> {
    let prices = Prices::load(config_dir)?;
    let mut done = Vec::new();
    for l in launches(root)? {
        let Some(end) = l.end else { continue };
        if l.usage.is_some() || only.is_some_and(|c| c.as_str() != l.compartment) {
            continue;
        }
        let event = match agent_of(&l, config_dir, state_dir) {
            Ok((adapter, home)) => {
                let usages = match collect(&*adapter, &home, l.start, end, &l.conversations) {
                    Ok(mut u) => {
                        u.retain(|u| u.run.as_ref().is_none_or(|r| *r == l.run));
                        u
                    }
                    Err(e) => {
                        eprintln!("cpt: what {} used is not read yet: {e}", l.run);
                        continue;
                    }
                };
                let mut models = by_model(&usages, prices.as_ref());
                // A model served on this machine costs nothing by the token.
                if on_this_machine(&l, config_dir) {
                    for m in models.as_array_mut().into_iter().flatten() {
                        m["cost"] = json!(0.0);
                        m["on_this_machine"] = json!(true);
                    }
                }
                json!({ "models": models, "currency": prices.as_ref().map(|p| p.currency.clone()) })
            }
            Err(e) => json!({ "models": [], "error": e }),
        };
        let mut ev = json!({ "tool": "cpt run", "access": "usage", "event": "usage", "compartment": l.compartment,
                             "run": l.run, "llm": l.llm, "model_chosen": l.model, "effort": l.effort });
        if let (Value::Object(a), Value::Object(b)) = (&mut ev, event) {
            a.extend(b);
        }
        crate::audit::append(root, &ev)?;
        done.push(l.run);
    }
    Ok(done)
}

/// A handoff, its team steps and its independent review share one work reference.
pub(crate) fn work_key(reference: &str) -> Option<&str> {
    let key = reference.strip_prefix("work:")?.split(':').next()?;
    let (compartment, id) = key.split_once('/')?;
    let digits = id.strip_prefix('w')?;
    (!compartment.is_empty() && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then_some(key)
}

/// One row of `cpt cost`.
#[derive(Debug, Default, serde::Serialize)]
pub struct Row {
    pub key: BTreeMap<String, String>,
    pub launches: u64,
    pub tokens: Tokens,
    /// The list price, with every part priced; `None` when some part has none.
    pub cost: Option<f64>,
    /// Known spending still counts when other parts have no rate.
    pub priced_subtotal: f64,
    /// Models without a price in this row.
    pub unpriced: BTreeSet<String>,
}

/// Sum the settled launches between `since` and `until` (dates, inclusive) by `by`
/// (`compartment`, `llm`, `model`, `effort`, `role`, `work`, `run`, `day`, `month`). A part recorded
/// without a price is priced now, with the base rate.
pub fn report(root: &Path, prices: Option<&Prices>, by: &[&str], since: Option<&str>, until: Option<&str>) -> Result<Vec<Row>, String> {
    let mut rows: BTreeMap<Vec<String>, Row> = BTreeMap::new();
    for l in launches(root)? {
        let day = crate::clock::date(l.start);
        if since.is_some_and(|s| day.as_str() < s) || until.is_some_and(|u| day.as_str() > u) {
            continue;
        }
        let Some(u) = &l.usage else { continue };
        let mut counted = BTreeSet::new();
        for m in u["models"].as_array().into_iter().flatten() {
            let model = m["model"].as_str().unwrap_or("unknown").to_owned();
            let key: BTreeMap<String, String> = by
                .iter()
                .map(|k| {
                    let v = match *k {
                        "compartment" => l.compartment.clone(),
                        "llm" => l.llm.clone(),
                        "model" => model.clone(),
                        "effort" => l.effort.clone().unwrap_or_else(|| "default".into()),
                        "run" => l.run.clone(),
                        "role" => l.role.clone().unwrap_or_else(|| "default".into()),
                        "work" => l.reference.as_deref().and_then(work_key).unwrap_or("other").to_owned(),
                        "day" => day.clone(),
                        "month" => day[..7].to_owned(),
                        _ => String::new(),
                    };
                    ((*k).to_owned(), v)
                })
                .collect();
            let tokens = serde_json::from_value::<Tokens>(m["tokens"].clone()).ok();
            let mode = crate::prices::Mode { per_call: false, speed: m["speed"].as_str(), geo: m["geo"].as_str() };
            let cost = m["cost"].as_f64().filter(|n| *n >= 0.0).or_else(|| prices.and_then(|p| p.cost(&model, tokens.as_ref()?, mode)).map(|p| p.cost));
            let r = rows.entry(key.values().cloned().collect()).or_insert_with(|| Row { key, cost: Some(0.0), ..Row::default() });
            if counted.insert(r.key.values().cloned().collect::<Vec<_>>()) {
                r.launches += 1;
            }
            if let Some(t) = tokens {
                r.tokens.add(&t);
            }
            if let Some(amount) = cost {
                r.priced_subtotal += amount;
                if !r.priced_subtotal.is_finite() {
                    return Err("usage cost overflow: check model rates and usage counts".into());
                }
                r.cost = r.cost.map(|_| r.priced_subtotal);
            } else {
                r.cost = None;
                r.unpriced.insert(model);
            }
        }
    }
    Ok(rows.into_values().collect())
}

/// Completed media outputs have their own totals. A session may also have token
/// usage, so media prices never silently change session budgets or token totals.
pub fn generation_report(root: &Path, prices: Option<&Prices>, by: &[&str], since: Option<&str>, until: Option<&str>) -> Result<Value, String> {
    use crate::prices::MediaRate;
    #[derive(Default, serde::Serialize)]
    struct Summary {
        outputs: u64,
        reported_seconds: u64,
        reported_input_tokens: u64,
        reported_output_tokens: u64,
        unpriced: u64,
        priced_subtotal: f64,
    }
    let mut rows: BTreeMap<BTreeMap<String, String>, Summary> = BTreeMap::new();
    let mut total = Summary::default();
    let mut seen = BTreeSet::new();
    crate::audit::scan(root, 0, &mut |_, line| {
        if !line.contains("generation-usage") {
            return Ok(true);
        }
        let v: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
        if v["event"] != "generation-usage" {
            return Ok(true);
        }
        let day = v["time"].as_str().and_then(|t| t.get(..10)).filter(|d| crate::clock::is_date(d)).ok_or("invalid generation audit time")?;
        if since.is_some_and(|s| day < s) || until.is_some_and(|u| day > u) {
            return Ok(true);
        }
        if let Some(job) = v["job"].as_str() {
            if !seen.insert(job.to_owned()) {
                return Ok(true);
            }
        }
        let engine = v["engine"].as_str().ok_or("missing generation engine")?;
        let kind = v["kind"].as_str().ok_or("missing generation kind")?;
        let mut key = BTreeMap::from([("engine".to_string(), engine.to_owned()), ("kind".to_string(), kind.to_owned())]);
        for k in by {
            let value = match *k {
                "day" => day,
                "month" => &day[..7],
                _ => v[*k].as_str().unwrap_or("unknown"),
            };
            key.insert((*k).to_owned(), value.to_owned());
        }
        let usage = &v["usage"];
        let input = usage["input_tokens"].as_u64();
        let output = usage["output_tokens"].as_u64();
        let seconds = usage["seconds"].as_u64();
        let cost = prices
            .and_then(|p| match p.generation.get(engine)? {
                MediaRate::PerImage(rate) if kind == "image" => Some(*rate),
                MediaRate::PerVideo(rate) if kind == "video" => Some(*rate),
                MediaRate::PerSecond(rate) if kind == "video" => Some(*rate * seconds? as f64),
                MediaRate::Tokens => {
                    let tokens = Tokens { input: input?, output: output?, ..Default::default() };
                    tokens.input.checked_add(tokens.output)?;
                    p.cost(v["model"].as_str()?, &tokens, crate::prices::Mode { per_call: true, ..Default::default() }).map(|r| r.cost)
                }
                _ => None,
            })
            .filter(|n| n.is_finite() && *n >= 0.0);
        for item in [&mut total, rows.entry(key).or_default()] {
            item.outputs += 1;
            item.reported_seconds = item.reported_seconds.checked_add(seconds.unwrap_or(0)).ok_or("generation seconds overflow")?;
            item.reported_input_tokens = item.reported_input_tokens.checked_add(input.unwrap_or(0)).ok_or("generation input overflow")?;
            item.reported_output_tokens = item.reported_output_tokens.checked_add(output.unwrap_or(0)).ok_or("generation output overflow")?;
            if let Some(price) = cost {
                item.priced_subtotal += price;
                if !item.priced_subtotal.is_finite() {
                    return Err("generation cost overflow".into());
                }
            } else {
                item.unpriced += 1;
            }
        }
        Ok(true)
    })?;
    let rows: Vec<_> = rows.into_iter().map(|(key, summary)| json!({"key":key,"summary":summary})).collect();
    Ok(json!({"basis":"delivered outputs at configured generation rates","rows":rows,"total":total,
        "complete":total.unpriced==0,"currency":prices.map(|p|&p.currency)}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        let g = |p: &str, s: &str| glob(&p.split('/').collect::<Vec<_>>(), &s.split('/').collect::<Vec<_>>());
        assert!(g("projects/**/*.jsonl", "projects/a/b.jsonl"));
        assert!(g("projects/**/*.jsonl", "projects/a/b/subagents/c.jsonl"));
        assert!(!g("projects/**/*.jsonl", "projects/a/b.json"));
        assert!(!g("projects/**/*.jsonl", "other/a/b.jsonl"));
        assert!(g("data/devin/cli/sessions.db", "data/devin/cli/sessions.db"));
        assert!(!g("data/devin/cli/sessions.db", "data/devin/cli/sessions.db-wal"));
    }
}
