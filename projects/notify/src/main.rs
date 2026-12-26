//! `cpt-notify`: the notification judgment layer, shadow stage.
//!
//! `tick` generates candidates from the state cpt reports, judges each one
//! against the person's policy (`<config>/ext/notify.toml`), records the
//! decisions in the ledger (`cpt store`, extension `notify`) and prints
//! them. Nothing is sent. `candidates` judges without recording;
//! `decisions` shows the recorded history; `check-settings` validates the
//! policy file.

#![forbid(unsafe_code)]

use cpt_notify::{generate, judge, Candidate, Context, Decision, FactState, Policy, Sources, Verdict, EXT};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const MAX_ANSWER_BYTES: usize = 8 << 20;
const MAX_AUDIT_BYTES: usize = 1 << 20;
const MAX_DECISIONS_SHOWN: usize = 100;

fn usage() -> &'static str {
    "usage:
  cpt-notify tick [--compartment <c>] [--now <unix>] [--cpt <abs>] [--root <dir>]
  cpt-notify candidates [--compartment <c>] [--now <unix>] [--cpt <abs>] [--root <dir>]
  cpt-notify decisions [--compartment <c>] [--cpt <abs>] [--root <dir>]
  cpt-notify check-settings [--cpt <abs>] [--root <dir>]

Shadow mode: decisions are recorded and shown, nothing is sent.
Policy and ledger registration live in <config>/ext/notify.toml, e.g.
  daily_limit = 3
  [cpt]
  scopes = [\"company-a\", \"operator\"]"
}

struct Args {
    command: String,
    compartment: Option<String>,
    now: Option<i64>,
    cpt: Option<PathBuf>,
    root: Option<PathBuf>,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut out = Args { command: String::new(), compartment: None, now: None, cpt: None, root: None };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let value = |i: &mut usize| -> Result<String, String> {
            *i += 1;
            args.get(*i).cloned().ok_or_else(|| format!("missing value for {a}"))
        };
        match a.as_str() {
            "--compartment" => out.compartment = Some(value(&mut i)?),
            "--now" => out.now = Some(value(&mut i)?.parse().map_err(|_| "--now takes Unix seconds".to_owned())?),
            "--cpt" => out.cpt = Some(PathBuf::from(value(&mut i)?)),
            "--root" => out.root = Some(PathBuf::from(value(&mut i)?)),
            "-h" | "--help" => return Err(usage().to_owned()),
            _ if out.command.is_empty() && !a.starts_with('-') => out.command = a.clone(),
            _ => return Err(format!("unexpected argument {a:?}\n{}", usage())),
        }
        i += 1;
    }
    if !["tick", "candidates", "decisions", "check-settings"].contains(&out.command.as_str()) {
        return Err(usage().to_owned());
    }
    if let Some(c) = &out.compartment {
        cpt_client::name::check("compartment", c)?;
    }
    Ok(out)
}

fn find_cpt(named: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(p) = named {
        return if p.is_absolute() && p.is_file() {
            Ok(p.to_path_buf())
        } else {
            Err(format!("--cpt {}: must be an absolute path to an existing cpt binary", p.display()))
        };
    }
    let exe = if cfg!(windows) { "cpt.exe" } else { "cpt" };
    if let Some(beside) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(exe))).filter(|p| p.is_file()) {
        return Ok(beside);
    }
    std::env::var_os("PATH")
        .and_then(|p| cpt_client::platform::find_on(exe, &p))
        .ok_or_else(|| format!("cpt was not found: pass --cpt /absolute/path/cpt or put it on PATH ({})", cpt_client::platform::SEARCHED))
}

fn find_root(named: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(r) = named {
        return if r.join(cpt_client::layout::ROOT_FILE).is_file() { Ok(r.to_path_buf()) } else { Err(format!("--root {}: not a managed tree", r.display())) };
    }
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    cpt_client::layout::managed_root(&cwd)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{}: not inside a managed tree (pass --root <dir>)", cwd.display()))
}

fn items(v: &Value) -> Vec<Value> {
    v["items"].as_array().cloned().unwrap_or_default()
}

struct World {
    client: cpt_client::Cpt,
    compartments: Vec<String>,
    policy: Policy,
}

fn open(args: &Args) -> Result<World, String> {
    let cpt = find_cpt(args.cpt.as_deref())?;
    let root = find_root(args.root.as_deref())?;
    let client = cpt_client::Cpt::new(cpt).in_dir(root);
    let settings = client.extension_settings(EXT).map_err(|e| {
        format!("ext/notify.toml: {e}\nregister the extension first: write <config>/ext/notify.toml with the policy and [cpt] scopes, then cpt ext accept")
    })?;
    let policy = Policy::from_settings(&settings)?;
    let labels = client.call_bounded(&["label", "show"], "cpt.labels/1", MAX_ANSWER_BYTES).map_err(|e| format!("label show: {e}"))?;
    let mut compartments: Vec<String> = items(&labels.value).into_iter().filter_map(|l| l["compartment"].as_str().map(str::to_owned)).collect();
    compartments.sort();
    compartments.dedup();
    if let Some(c) = &args.compartment {
        if !compartments.contains(c) {
            return Err(format!("compartment {c:?} is not labeled in this tree"));
        }
        compartments.retain(|x| x == c);
    }
    Ok(World { client, compartments, policy })
}

/// A hold covers a compartment when its scope is `all`, the compartment
/// itself, or a scope inside it (the companion's reading).
fn hold_applies(scope: &str, compartment: &str) -> bool {
    scope == "all"
        || scope == compartment
        || scope == format!("compartment:{compartment}")
        || scope.starts_with(&format!("{compartment}:"))
        || scope.starts_with(&format!("ext:desk/{compartment}"))
}

fn fact_state(store: &cpt_client::Store, fact_key: &str) -> Result<FactState, String> {
    let kv = store.get(&format!("fact/{fact_key}")).map_err(|e| format!("store: {e}"))?;
    Ok(match kv.value {
        Some(v) => FactState { last_notified_at_unix: v["last_notified_at_unix"].as_i64(), notify_count: v["notify_count"].as_u64().unwrap_or(0) as u32 },
        None => FactState::default(),
    })
}

/// Notify verdicts in the rolling last 24 hours, from the operator scope
/// (counts only, no compartment content). Without the operator scope the
/// count falls back to this run's compartments' decision history.
fn sent_last_24h(world: &World, now: i64) -> (u32, &'static str) {
    let operator = world.client.store(EXT, cpt_client::OPERATOR).tree_local();
    if let Ok(kv) = operator.get("sent") {
        let times = kv.value.as_ref().and_then(|v| v["times"].as_array()).cloned().unwrap_or_default();
        let n = times.iter().filter(|t| t.as_i64().is_some_and(|t| now - t < 86_400)).count();
        return (n as u32, "operator");
    }
    let mut n = 0;
    for compartment in &world.compartments {
        if let Ok(rows) = world.client.store(EXT, compartment).list("decision/") {
            n += rows.iter().filter(|(_, v, _)| v["verdict"] == "notify" && v["decided_at_unix"].as_i64().is_some_and(|t| now - t < 86_400)).count();
        }
    }
    (n as u32, "compartment")
}

fn record_sent(world: &World, now: i64, added: u32) {
    if added == 0 {
        return;
    }
    let operator = world.client.store(EXT, cpt_client::OPERATOR).tree_local();
    if let Ok(kv) = operator.get("sent") {
        let mut times: Vec<i64> = kv
            .value
            .as_ref()
            .and_then(|v| v["times"].as_array())
            .map(|a| a.iter().filter_map(|t| t.as_i64()).filter(|t| now - t < 2 * 86_400).collect())
            .unwrap_or_default();
        times.extend(std::iter::repeat_n(now, added as usize));
        let _ = operator.put("sent", &json!({ "times": times }));
    }
}

/// Advance the audit cursor (operator scope, per tree) and return the line
/// it reached. Best effort: candidate generation reads current state, the
/// cursor is the record of how far the judgment has seen.
fn advance_cursor(world: &World) -> Option<u64> {
    let operator = world.client.store(EXT, cpt_client::OPERATOR).tree_local();
    let from = operator.get("audit-cursor").ok().and_then(|kv| kv.value).and_then(|v| v["line"].as_u64()).unwrap_or(0);
    let from_arg = from.to_string();
    let text = world.client.call_text(&["audit", "follow", "--from", &from_arg, "--until-now"], MAX_AUDIT_BYTES).ok()?;
    let mut reached = from;
    for line in text.lines() {
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            if let Some(n) = v["line"].as_u64() {
                reached = reached.max(n);
            }
        }
    }
    if reached > from {
        let _ = operator.put("audit-cursor", &json!({ "line": reached }));
    }
    Some(reached)
}

fn judge_all(world: &World, now: i64) -> Result<(Vec<Candidate>, Vec<Decision>, &'static str), String> {
    let queue = world.client.call_bounded(&["queue", "list"], "cpt.queue/1", MAX_ANSWER_BYTES).map_err(|e| format!("queue list: {e}"))?;
    let holds = world.client.call_bounded(&["hold", "list"], "cpt.holds/1", MAX_ANSWER_BYTES).map_err(|e| format!("hold list: {e}"))?;
    let loops = world.client.call_bounded(&["loop", "list"], "cpt.loops/1", MAX_ANSWER_BYTES).map_err(|e| format!("loop list: {e}"))?;
    let mut agenda_items = Vec::new();
    for compartment in &world.compartments {
        let agenda =
            world.client.call_bounded(&["agenda", "--compartment", compartment], "cpt.agenda/1", MAX_ANSWER_BYTES).map_err(|e| format!("agenda: {e}"))?;
        agenda_items.extend(items(&agenda.value));
    }
    let queue_items = items(&queue.value);
    let loop_items = items(&loops.value);
    let hold_items = items(&holds.value);
    let candidates = generate(&Sources { queue: &queue_items, agenda: &agenda_items, loops: &loop_items }, &world.compartments, &world.policy, now);

    let (mut sent, frequency_scope) = sent_last_24h(world, now);
    let mut decisions = Vec::new();
    for candidate in &candidates {
        let held = hold_items.iter().any(|h| h["scope"].as_str().is_some_and(|s| hold_applies(s, &candidate.compartment)));
        let fact = fact_state(&world.client.store(EXT, &candidate.compartment), &candidate.fact_key)?;
        let ctx = Context { now_unix: now, held, resolved: false, sent_last_24h: sent };
        let decision = judge(candidate, &world.policy, &fact, &ctx);
        if decision.verdict == Verdict::Notify {
            sent += 1;
        }
        decisions.push(decision);
    }
    Ok((candidates, decisions, frequency_scope))
}

fn record(world: &World, candidates: &[Candidate], decisions: &[Decision], now: i64) -> Result<u32, String> {
    let mut notified = 0;
    for (candidate, decision) in candidates.iter().zip(decisions) {
        let store = world.client.store(EXT, &candidate.compartment);
        store
            .put(
                &format!("decision/{}/{}/{}", decision.decided_at_unix, candidate.compartment, candidate.id),
                &serde_json::to_value(decision).map_err(|e| e.to_string())?,
            )
            .map_err(|e| format!("store: {e}"))?;
        let mut fact = fact_state(&store, &candidate.fact_key)?;
        if decision.verdict == Verdict::Notify {
            fact.last_notified_at_unix = Some(now);
            fact.notify_count += 1;
            notified += 1;
        }
        store
            .put(
                &format!("fact/{}", candidate.fact_key),
                &json!({
                    "last_notified_at_unix": fact.last_notified_at_unix,
                    "notify_count": fact.notify_count,
                    "last_verdict": decision.verdict.as_str(),
                    "last_reason_code": decision.reason_code,
                    "updated_at_unix": now,
                }),
            )
            .map_err(|e| format!("store: {e}"))?;
    }
    record_sent(world, now, notified);
    Ok(notified)
}

fn print_json(value: &Value) {
    println!("{}", serde_json::to_string(value).unwrap_or_else(|_| "{}".into()));
}

fn run() -> Result<ExitCode, String> {
    let args = parse_args(&std::env::args().skip(1).collect::<Vec<_>>())?;
    let world = open(&args)?;
    let now = args.now.unwrap_or_else(cpt_client::now_unix);
    match args.command.as_str() {
        "check-settings" => {
            print_json(&json!({
                "schema": "cpt.notify-settings/1",
                "ok": true,
                "compartments": world.compartments,
                "daily_limit": world.policy.daily_limit,
                "renotify_max": world.policy.renotify_max,
            }));
        }
        "candidates" | "tick" => {
            let (candidates, decisions, frequency_scope) = judge_all(&world, now)?;
            let recorded = args.command == "tick";
            let cursor = if recorded {
                record(&world, &candidates, &decisions, now)?;
                advance_cursor(&world)
            } else {
                None
            };
            let counts: BTreeMap<&str, usize> =
                ["notify", "batch", "silent"].into_iter().map(|v| (v, decisions.iter().filter(|d| d.verdict.as_str() == v).count())).collect();
            print_json(&json!({
                "schema": cpt_notify::TICK_SCHEMA,
                "at_unix": now,
                "shadow": true,
                "recorded": recorded,
                "frequency_scope": frequency_scope,
                "audit_cursor": cursor,
                "counts": counts,
                "candidates": candidates,
                "decisions": decisions,
            }));
        }
        "decisions" => {
            let mut rows = Vec::new();
            for compartment in &world.compartments {
                let store = world.client.store(EXT, compartment);
                for (_, value, _) in store.list("decision/").map_err(|e| format!("store: {e}"))? {
                    rows.push(value);
                }
            }
            rows.sort_by_key(|v| std::cmp::Reverse(v["decided_at_unix"].as_i64().unwrap_or(0)));
            rows.truncate(MAX_DECISIONS_SHOWN);
            print_json(&json!({
                "schema": cpt_notify::TICK_SCHEMA,
                "at_unix": now,
                "shadow": true,
                "recorded": false,
                "decisions": rows,
            }));
        }
        _ => return Err(usage().to_owned()),
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    cpt_client::finish("cpt-notify", run())
}
