//! `cpt-notify`: the notification judgment layer, shadow stage.
//!
//! `tick` generates candidates from the state cpt reports, judges each one
//! against the person's policy (`<config>/ext/notify.toml`), records the
//! decisions in the ledger (`cpt store`, extension `notify`) and prints
//! them. Nothing is sent. `candidates` judges without recording;
//! `decisions` shows the recorded history; `check-settings` validates the
//! policy file.

#![forbid(unsafe_code)]

use cpt_client::Store;
use cpt_notify::feedback::{self, Feedback, Reaction};
use cpt_notify::round::{self, Round, Stores};
use cpt_notify::{generate, held, ledger, Candidate, Policy, Sources, EXT};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const MAX_ANSWER_BYTES: usize = 8 << 20;
const MAX_AUDIT_LINE: usize = 16 << 20;
const MAX_DECISIONS_SHOWN: usize = 100;

fn usage() -> &'static str {
    "usage:
  cpt-notify tick [--compartment <c>] [--now <unix>] [--cpt <abs>] [--root <dir>]
  cpt-notify candidates [--compartment <c>] [--now <unix>] [--cpt <abs>] [--root <dir>]
  cpt-notify decisions [--compartment <c>] [--cpt <abs>] [--root <dir>]
  cpt-notify feedback <fact-key|candidate-id> --verdict useful|too-early|too-late|unneeded|acted [--note <text>] [--compartment <c>] [--now <unix>] [--cpt <abs>] [--root <dir>]
  cpt-notify observe [--compartment <c>] [--now <unix>] [--cpt <abs>] [--root <dir>]
  cpt-notify report [--compartment <c>] [--now <unix>] [--cpt <abs>] [--root <dir>]
  cpt-notify check-settings [--cpt <abs>] [--root <dir>]

Shadow mode: decisions are recorded and shown, nothing is sent.
feedback records the person's reaction to a judged fact; observe derives
resolved / no-response reactions from the state; report aggregates both
and proposes policy changes (never applies them).
Policy and ledger registration live in <config>/ext/notify.toml, e.g.
  daily_limit = 3
  [cpt]
  scopes = [\"company-a\", \"operator\"]"
}

struct Args {
    command: String,
    target: Option<String>,
    verdict: Option<String>,
    note: Option<String>,
    compartment: Option<String>,
    now: Option<i64>,
    cpt: Option<PathBuf>,
    root: Option<PathBuf>,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut out = Args { command: String::new(), target: None, verdict: None, note: None, compartment: None, now: None, cpt: None, root: None };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let value = |i: &mut usize| -> Result<String, String> {
            *i += 1;
            args.get(*i).cloned().ok_or_else(|| format!("missing value for {a}"))
        };
        match a.as_str() {
            "--verdict" => out.verdict = Some(value(&mut i)?),
            "--note" => out.note = Some(value(&mut i)?),
            "--compartment" => out.compartment = Some(value(&mut i)?),
            "--now" => out.now = Some(value(&mut i)?.parse().map_err(|_| "--now takes Unix seconds".to_owned())?),
            "--cpt" => out.cpt = Some(PathBuf::from(value(&mut i)?)),
            "--root" => out.root = Some(PathBuf::from(value(&mut i)?)),
            "-h" | "--help" => return Err(usage().to_owned()),
            _ if out.command.is_empty() && !a.starts_with('-') => out.command = a.clone(),
            _ if out.command == "feedback" && out.target.is_none() && !a.starts_with('-') => out.target = Some(a.clone()),
            _ => return Err(format!("unexpected argument {a:?}\n{}", usage())),
        }
        i += 1;
    }
    if !["tick", "candidates", "decisions", "feedback", "observe", "report", "check-settings"].contains(&out.command.as_str()) {
        return Err(usage().to_owned());
    }
    if out.command == "feedback" {
        let target = out.target.as_deref().ok_or_else(|| usage().to_owned())?;
        if target.len() > 512 || target.chars().any(char::is_control) {
            return Err("feedback: the fact key or candidate id is too long or holds control characters".to_owned());
        }
        let verdict = out.verdict.as_deref().ok_or_else(|| usage().to_owned())?;
        if Reaction::parse(verdict).is_none() {
            return Err(format!("feedback: --verdict {verdict:?}: useful, too-early, too-late, unneeded or acted"));
        }
        if let Some(note) = &out.note {
            if note.len() > 500 || note.chars().any(char::is_control) {
                return Err("feedback: --note is at most 500 bytes and holds no control characters".to_owned());
            }
        }
    } else if out.verdict.is_some() || out.note.is_some() {
        return Err(format!("--verdict and --note are for feedback\n{}", usage()));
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
    /// The compartments to judge.
    compartments: Vec<String>,
    /// Compartments of the tree that `[cpt] scopes` does not list: not judged.
    unregistered: Vec<String>,
    /// Every store the registration gives, the unjudged compartments' too:
    /// without the operator's, the daily limit counts over all of them.
    stores: Stores<Store>,
    policy: Policy,
}

/// The store of `scope` with its tables, or none when the person did not
/// register the scope.
fn store_of(store: Store) -> Result<Option<Store>, String> {
    match store.migrate(&ledger::steps()) {
        Ok(_) => Ok(Some(store)),
        Err(e) if e.kind == "refused" => Ok(None),
        Err(e) => Err(format!("store: {e}")),
    }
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
    let labeled: BTreeSet<String> = items(&labels.value).into_iter().filter_map(|l| l["compartment"].as_str().map(str::to_owned)).collect();
    if let Some(c) = args.compartment.as_ref().filter(|c| !labeled.contains(*c)) {
        return Err(format!("compartment {c:?} is not labeled in this tree"));
    }
    let mut stores = Stores { compartments: BTreeMap::new(), operator: store_of(client.store(EXT, cpt_client::OPERATOR).tree_local())? };
    let mut unregistered = Vec::new();
    for c in labeled {
        match store_of(client.store(EXT, &c))? {
            Some(store) => drop(stores.compartments.insert(c, store)),
            None => unregistered.push(c),
        }
    }
    let compartments: Vec<String> = stores.compartments.keys().filter(|c| args.compartment.as_ref().is_none_or(|only| only == *c)).cloned().collect();
    if compartments.is_empty() {
        let what = args.compartment.as_ref().map_or_else(|| "no compartment of this tree is".to_owned(), |c| format!("compartment {c:?} is not"));
        return Err(format!("{what} listed in [cpt] scopes of <config>/ext/notify.toml; add it, then cpt ext accept"));
    }
    Ok(World { client, compartments, unregistered, stores, policy })
}

/// Advance the audit cursor (operator scope, per tree) and return the line
/// it reached. Best effort: candidate generation reads current state, the
/// cursor is the record of how far the judgment has seen.
fn advance_cursor(world: &World) -> Option<u64> {
    let operator = world.stores.operator.as_ref()?;
    let from = operator.get("audit-cursor").ok()?.value.and_then(|v| v["line"].as_u64()).unwrap_or(0);
    let lines = world.client.lines(&["audit", "follow", "--from", &from.to_string(), "--until-now"], "cpt.audit-follow/1", MAX_AUDIT_LINE).ok()?;
    let reached = lines.map_while(Result::ok).filter_map(|v| v["line"].as_u64()).fold(from, u64::max);
    if reached > from {
        operator.put("audit-cursor", &json!({ "line": reached })).ok()?;
    }
    Some(reached)
}

/// Judge the current state; with `recording`, write it to the ledger. The
/// last value is how many candidates were left out past the cap.
fn judge_all(world: &World, now: i64, recording: bool) -> Result<(Vec<Candidate>, Round, usize), String> {
    let call = |args: &[&str], schema: &str| -> Result<Vec<Value>, String> {
        let answer = world.client.call_bounded(args, schema, MAX_ANSWER_BYTES).map_err(|e| format!("{}: {e}", args.join(" ")))?;
        Ok(items(&answer.value))
    };
    let queue = call(&["queue", "list"], "cpt.queue/1")?;
    let holds = call(&["hold", "list"], "cpt.holds/1")?;
    let loops = call(&["loop", "list"], "cpt.loops/1")?;
    let mut agenda = Vec::new();
    for compartment in &world.compartments {
        agenda.extend(call(&["agenda", "--compartment", compartment], "cpt.agenda/1")?);
    }
    let (candidates, dropped) = generate(&Sources { queue: &queue, agenda: &agenda, loops: &loops }, &world.compartments, &world.policy, now);
    let scopes: Vec<&str> = holds.iter().filter_map(|h| h["scope"].as_str()).collect();
    let round = round::run(&candidates, &world.policy, &|c| held(c, &scopes), &world.stores, now, recording).map_err(|e| format!("store: {e}"))?;
    Ok((candidates, round, dropped))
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
                "unregistered": world.unregistered,
                "daily_limit": world.policy.daily_limit,
                "renotify_max": world.policy.renotify_max,
            }));
        }
        "candidates" | "tick" => {
            let recorded = args.command == "tick";
            let (candidates, Round { decisions, failed }, dropped) = judge_all(&world, now, recorded)?;
            let cursor = if recorded { advance_cursor(&world) } else { None };
            let counts: BTreeMap<&str, usize> =
                ["notify", "batch", "silent"].into_iter().map(|v| (v, decisions.iter().filter(|d| d.verdict.as_str() == v).count())).collect();
            print_json(&json!({
                "schema": cpt_notify::TICK_SCHEMA,
                "at_unix": now,
                "shadow": true,
                "recorded": recorded,
                "frequency_scope": if world.stores.operator.is_some() { "operator" } else { "compartment" },
                "unregistered": world.unregistered,
                "dropped": dropped,
                "failed": failed.iter().map(|(c, e)| json!({ "compartment": c, "error": e.message })).collect::<Vec<_>>(),
                "audit_cursor": cursor,
                "counts": counts,
                "candidates": candidates,
                "decisions": decisions,
            }));
            if !failed.is_empty() {
                return Ok(ExitCode::from(2));
            }
        }
        "decisions" => {
            let mut rows = Vec::new();
            for compartment in &world.compartments {
                rows.extend(ledger::newest(&world.stores.compartments[compartment], MAX_DECISIONS_SHOWN).map_err(|e| format!("store: {e}"))?);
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
        "feedback" => {
            let target = args.target.as_deref().unwrap_or_default();
            let reaction = Reaction::parse(args.verdict.as_deref().unwrap_or_default()).ok_or_else(|| usage().to_owned())?;
            let mut found = None;
            for compartment in &world.compartments {
                if let Some(decision) = ledger::decision_for(&world.stores.compartments[compartment], target).map_err(|e| format!("store: {e}"))? {
                    found = Some((compartment.clone(), decision));
                    break;
                }
            }
            let (compartment, decision) =
                found.ok_or_else(|| format!("feedback: no recorded decision for {target:?}; run cpt-notify tick first, or check cpt-notify decisions"))?;
            let record = Feedback::from_person(&decision, reaction, args.note.clone(), now);
            ledger::record_feedback(&world.stores.compartments[&compartment], std::slice::from_ref(&record), now).map_err(|e| format!("store: {e}"))?;
            print_json(&serde_json::to_value(&record).map_err(|e| e.to_string())?);
        }
        "observe" => {
            let (candidates, _, _) = judge_all(&world, now, false)?;
            let mut observed = Vec::new();
            let mut recorded = 0;
            for compartment in &world.compartments {
                let store = &world.stores.compartments[compartment];
                let decisions = ledger::decisions(store, ledger::LOAD_LIMIT).map_err(|e| format!("store: {e}"))?;
                let have = ledger::feedback(store, ledger::LOAD_LIMIT).map_err(|e| format!("store: {e}"))?;
                let current: BTreeSet<String> = candidates.iter().filter(|c| &c.compartment == compartment).map(|c| c.fact_key.clone()).collect();
                let fresh = feedback::observe(&decisions, &have, &current, now);
                recorded += ledger::record_feedback(store, &fresh, now).map_err(|e| format!("store: {e}"))?;
                observed.extend(fresh);
            }
            print_json(&json!({
                "schema": cpt_notify::REPORT_SCHEMA,
                "at_unix": now,
                "shadow": true,
                "recorded": recorded,
                "observed": observed,
            }));
        }
        "report" => {
            let mut decisions = Vec::new();
            let mut recorded_feedback = Vec::new();
            for compartment in &world.compartments {
                let store = &world.stores.compartments[compartment];
                decisions.extend(ledger::decisions(store, ledger::LOAD_LIMIT).map_err(|e| format!("store: {e}"))?);
                recorded_feedback.extend(ledger::feedback(store, ledger::LOAD_LIMIT).map_err(|e| format!("store: {e}"))?);
            }
            let mut report = feedback::summarize(&decisions, &recorded_feedback, &world.policy);
            if let Some(table) = report.as_object_mut() {
                table.insert("schema".to_owned(), json!(cpt_notify::REPORT_SCHEMA));
                table.insert("at_unix".to_owned(), json!(now));
                table.insert("shadow".to_owned(), json!(true));
                table.insert("compartments".to_owned(), json!(world.compartments));
            }
            print_json(&report);
        }
        _ => return Err(usage().to_owned()),
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    cpt_client::finish("cpt-notify", run())
}
