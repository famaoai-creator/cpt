//! `cpt-notify`: the notification judgment layer.
//!
//! `tick` generates candidates from the state cpt reports, judges each one
//! against the person's policy (`<config>/ext/notify.toml`), records the
//! decisions in the ledger (`cpt store`, extension `notify`) and prints
//! them. The outlet is shadow by default and sends nothing; with
//! `[outlet] mode = "live"` and a route per compartment, `tick` also hands
//! notify decisions and due batch digests to the compartment's own channel
//! through `cpt send`, and records how each handing went. `candidates`
//! judges without recording; `decisions` and `deliveries` show the recorded
//! history; `check-settings` validates the policy file. `feedback`, `observe`
//! and `report` record what became of the judgments and sum it up. With a
//! `[[push.route]]`, `tick` also pushes notify and batch decisions to a
//! declared external destination (`push.rs`); `pushes` shows how that went.

#![forbid(unsafe_code)]

use cpt_client::Store;
use cpt_notify::feedback::{self, Feedback, Reaction};
use cpt_notify::outlet::{Fate, Handed, Processed, SendError, Sender};
use cpt_notify::push::{self, Attempts, Egress, PushOutcome};
use cpt_notify::round::{self, Round, Stores};
use cpt_notify::{generate, held, ledger, outlet, Candidate, Decision, Policy, Sources, EXT};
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
  cpt-notify deliveries [--compartment <c>] [--cpt <abs>] [--root <dir>]
  cpt-notify pushes [--compartment <c>] [--cpt <abs>] [--root <dir>]
  cpt-notify check-settings [--cpt <abs>] [--root <dir>]

The outlet is shadow unless [outlet] mode = \"live\" with a route per
compartment: then tick hands notifications to cpt send envelopes.
A [[push.route]] also pushes notify/batch decisions to a destination that
connections.toml declares external and the compartment's label allows.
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
    if !["tick", "candidates", "decisions", "deliveries", "pushes", "feedback", "observe", "report", "check-settings"].contains(&out.command.as_str()) {
        return Err(usage().to_owned());
    }
    if out.command == "feedback" {
        let target = out.target.as_deref().ok_or_else(|| usage().to_owned())?;
        if !cpt_client::name::line_ok(target, 512) {
            return Err("feedback: the fact key or candidate id is one line of at most 512 characters".to_owned());
        }
        let verdict = out.verdict.as_deref().ok_or_else(|| usage().to_owned())?;
        if Reaction::parse(verdict).is_none() {
            return Err(format!("feedback: --verdict {verdict:?}: useful, too-early, too-late, unneeded or acted"));
        }
        if let Some(note) = &out.note {
            if !cpt_client::name::line_ok(note, 500) {
                return Err("feedback: --note is one line of at most 500 characters".to_owned());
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
    cpt: PathBuf,
    /// Each compartment's folder: `cpt send` runs inside it, so the envelope
    /// belongs to that compartment and its channel.
    folders: BTreeMap<String, PathBuf>,
    /// The compartments to judge.
    compartments: Vec<String>,
    /// Compartments of the tree that `[cpt] scopes` does not list: not judged.
    unregistered: Vec<String>,
    /// Every store the registration gives, the unjudged compartments' too:
    /// without the operator's, the daily limit counts over all of them.
    stores: Stores<Store>,
    policy: Policy,
    /// Each compartment's label allow list, for the push egress check.
    label_allow: BTreeMap<String, Vec<String>>,
    /// Destinations declared `kind = "external"`, read only when push is on.
    external: BTreeSet<String>,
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
    let client = cpt_client::Cpt::new(cpt.clone()).in_dir(root);
    let settings = client.extension_settings(EXT).map_err(|e| {
        format!("ext/notify.toml: {e}\nregister the extension first: write <config>/ext/notify.toml with the policy and [cpt] scopes, then cpt ext accept")
    })?;
    let policy = Policy::from_settings(&settings)?;
    let labels = client.call_bounded(&["label", "show"], "cpt.labels/1", MAX_ANSWER_BYTES).map_err(|e| format!("label show: {e}"))?;
    let label_items = items(&labels.value);
    let labeled: BTreeSet<String> = label_items.iter().filter_map(|l| l["compartment"].as_str().map(str::to_owned)).collect();
    let folders: BTreeMap<String, PathBuf> =
        label_items.iter().filter_map(|l| Some((l["compartment"].as_str()?.to_owned(), PathBuf::from(l["folder"].as_str()?)))).collect();
    let label_allow: BTreeMap<String, Vec<String>> = label_items
        .iter()
        .filter_map(|l| {
            let allow = l["label"]["allow"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_owned)).collect();
            Some((l["compartment"].as_str()?.to_owned(), allow))
        })
        .collect();
    let external: BTreeSet<String> = if policy.push.enabled() {
        let connections = client.call_bounded(&["connections", "list"], "cpt.connections/1", MAX_ANSWER_BYTES).map_err(|e| format!("connections list: {e}"))?;
        items(&connections.value).iter().filter(|i| i["kind"] == "external").filter_map(|i| i["name"].as_str().map(str::to_owned)).collect()
    } else {
        BTreeSet::new()
    };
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
    Ok(World { client, cpt, folders, compartments, unregistered, stores, policy, label_allow, external })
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
fn judge_all(world: &World, now: i64, recording: bool) -> Result<(Vec<Candidate>, Round, usize, Vec<String>), String> {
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
    let mut own = BTreeSet::new();
    for compartment in &world.compartments {
        let envelopes = ledger::own_envelopes(&world.stores.compartments[compartment]).map_err(|e| format!("store: {e}"))?;
        own.extend(envelopes.iter().map(|e| format!("send:{compartment}:{e}")));
    }
    let (candidates, dropped) = generate(&Sources { queue: &queue, agenda: &agenda, loops: &loops, own: &own }, &world.compartments, &world.policy, now);
    let scopes: Vec<String> = holds.iter().filter_map(|h| h["scope"].as_str().map(str::to_owned)).collect();
    let scope_refs: Vec<&str> = scopes.iter().map(String::as_str).collect();
    let round = round::run(&candidates, &world.policy, &|c| held(c, &scope_refs), &world.stores, now, recording).map_err(|e| format!("store: {e}"))?;
    Ok((candidates, round, dropped, scopes))
}

/// The real outlet: `cpt send <channel> <to> --text ...` inside the
/// compartment's folder. cpt composes the envelope and applies its egress
/// checks; the person or a live `send` rule decides delivery, so the answer
/// may be "waiting" rather than "sent".
struct CptSender<'a> {
    world: &'a World,
}

/// cpt's own refusal or error says that nothing was composed; anything else
/// (killed, an answer cut short) leaves it open.
fn send_error(e: cpt_client::Error) -> SendError {
    let unknown = matches!(e.kind.as_str(), "protocol" | "timeout") || e.message.starts_with("cpt exited ");
    SendError { kind: e.kind, message: e.message, unknown }
}

impl CptSender<'_> {
    fn within(&self, compartment: &str) -> Result<cpt_client::Cpt, SendError> {
        let folder = self.world.folders.get(compartment).ok_or_else(|| SendError {
            kind: "no_folder".into(),
            message: format!("compartment {compartment:?} has no folder in this tree"),
            unknown: false,
        })?;
        Ok(cpt_client::Cpt::new(self.world.cpt.clone()).in_dir(folder.clone()))
    }
}

impl Sender for CptSender<'_> {
    fn send(&self, compartment: &str, channel: &str, to: &str, text: &str) -> Result<Handed, SendError> {
        let answer = self.within(compartment)?.call_bounded(&["send", channel, to, "--text", text], "cpt.send/1", MAX_ANSWER_BYTES).map_err(send_error)?.value;
        let envelope = answer["envelope"].as_str().unwrap_or_default().to_owned();
        if envelope.is_empty() {
            return Err(SendError { kind: "protocol".into(), message: "cpt send answered without an envelope id".into(), unknown: true });
        }
        Ok(Handed { envelope, delivered: answer["sent"] == true, why: answer["why"].as_str().map(str::to_owned) })
    }

    fn pending(&self, compartment: &str) -> Result<BTreeSet<String>, SendError> {
        let answer = self.world.client.call_bounded(&["send", "list"], "cpt.send-list/1", MAX_ANSWER_BYTES).map_err(send_error)?;
        Ok(items(&answer.value)
            .iter()
            .filter(|i| i["compartment"].as_str() == Some(compartment))
            .filter_map(|i| i["envelope"].as_str().map(str::to_owned))
            .collect())
    }

    fn fate(&self, compartment: &str, envelope: &str) -> Result<Fate, SendError> {
        let answer = self.within(compartment)?.call_bounded(&["send", "status", envelope], "cpt.send-status/1", MAX_ANSWER_BYTES).map_err(send_error)?;
        let fate = &answer.value["fate"];
        match fate["status"].as_str() {
            Some("pending") => Ok(Fate::Pending),
            Some("sending") => Ok(Fate::Sending(fate["at"].as_i64())),
            Some("sent") => Ok(Fate::Sent),
            Some("withdrawn") => Ok(Fate::Withdrawn),
            other => Err(SendError { kind: "protocol".into(), message: format!("cpt send status answered {other:?}"), unknown: true }),
        }
    }
}

/// Queue this tick's notify and batch decisions on the push routes and attempt
/// what is due. A compartment whose ledger fails does not stop the others.
fn push_all(world: &World, candidates: &[Candidate], decisions: &[Decision], scopes: &[&str], now: i64) -> (PushOutcome, Vec<(String, cpt_client::Error)>) {
    let (mut out, mut failed) = (PushOutcome::default(), Vec::new());
    if !world.policy.push.enabled() {
        return (out, failed);
    }
    let started = std::time::Instant::now();
    let by_fact: BTreeMap<&str, &Candidate> = candidates.iter().map(|c| (c.fact_key.as_str(), c)).collect();
    for compartment in &world.compartments {
        let db = &world.stores.compartments[compartment];
        let label_allow = world.label_allow.get(compartment).map(Vec::as_slice).unwrap_or_default();
        let with = Attempts {
            egress: Egress { compartment, label_allow, external: &world.external },
            held: &|c| held(c, scopes),
            secret: &|name| std::env::var(name).ok(),
            transport: &push::Https,
        };
        let now = now + started.elapsed().as_secs() as i64;
        let mut run = || -> Result<(), cpt_client::Error> {
            for decision in decisions.iter().filter(|d| &d.compartment == compartment) {
                push::enqueue(db, &world.policy.push, by_fact[decision.fact_key.as_str()], decision, &with.egress, now, &mut out)?;
            }
            push::attempt_due(db, &world.policy.push, &with, now, &mut out)
        };
        if let Err(e) = run() {
            failed.push((compartment.clone(), e));
        }
    }
    (out, failed)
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
                "outlet_mode": if world.policy.outlet.live { "live" } else { "shadow" },
                "outlet_routes": world.policy.outlet.routes.values().map(|r| json!({ "compartment": r.compartment, "channel": r.channel, "to": r.to })).collect::<Vec<_>>(),
                "push_routes": world.policy.push.routes.iter().map(|r| json!({
                    "destination": r.destination,
                    "declared_external": world.external.contains(&r.destination),
                    "compartments": r.compartments,
                    "verdicts": r.verdicts,
                })).collect::<Vec<_>>(),
            }));
        }
        "candidates" | "tick" => {
            let recorded = args.command == "tick";
            let (candidates, Round { decisions, mut failed }, dropped, scopes) = judge_all(&world, now, recorded)?;
            let cursor = if recorded { advance_cursor(&world) } else { None };
            let scope_refs: Vec<&str> = scopes.iter().map(String::as_str).collect();
            // Live outlet: hand due deliveries to cpt send. Shadow hands
            // nothing, and a candidates run never hands anything.
            let Processed { outcomes: deliveries, failed: outlet_failed } = if recorded && world.policy.outlet.live {
                let current: BTreeSet<String> = candidates.iter().map(|c| c.fact_key.clone()).collect();
                outlet::process(
                    &world.stores,
                    &world.compartments,
                    &world.policy,
                    &CptSender { world: &world },
                    (dropped == 0).then_some(&current),
                    &|c| held(c, &scope_refs),
                    now,
                )
            } else {
                Processed::default()
            };
            failed.extend(outlet_failed);
            let (pushed, push_failed) =
                if recorded { push_all(&world, &candidates, &decisions, &scope_refs, now) } else { (PushOutcome::default(), Vec::new()) };
            failed.extend(push_failed);
            let delivery_failed = deliveries.iter().any(|d| ["failed", "refused", "unknown"].contains(&d.state.as_str()));
            let counts: BTreeMap<&str, usize> =
                ["notify", "batch", "silent"].into_iter().map(|v| (v, decisions.iter().filter(|d| d.verdict.as_str() == v).count())).collect();
            print_json(&json!({
                "schema": cpt_notify::TICK_SCHEMA,
                "at_unix": now,
                "shadow": world.policy.shadow(),
                "recorded": recorded,
                "outlet": {
                    "mode": if world.policy.outlet.live { "live" } else { "shadow" },
                    "deliveries": deliveries,
                },
                "push": pushed,
                "frequency_scope": if world.stores.operator.is_some() { "operator" } else { "compartment" },
                "unregistered": world.unregistered,
                "dropped": dropped,
                "failed": failed.iter().map(|(c, e)| json!({ "compartment": c, "error": e.message })).collect::<Vec<_>>(),
                "audit_cursor": cursor,
                "counts": counts,
                "candidates": candidates,
                "decisions": decisions,
            }));
            if !failed.is_empty() || delivery_failed || pushed.failed + pushed.refused > 0 {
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
                "shadow": world.policy.shadow(),
                "recorded": false,
                "decisions": rows,
            }));
        }
        "deliveries" => {
            let mut rows = Vec::new();
            for compartment in &world.compartments {
                for d in ledger::newest_deliveries(&world.stores.compartments[compartment], MAX_DECISIONS_SHOWN).map_err(|e| format!("store: {e}"))? {
                    rows.push(json!({
                        "schema": cpt_notify::DELIVERY_SCHEMA,
                        "id": d.id,
                        "compartment": compartment,
                        "kind": d.kind,
                        "state": d.state,
                        "fact_key": d.fact_key,
                        "fact": d.candidate.fact,
                        "reason_code": d.decision.reason_code,
                        "channel": d.channel,
                        "destination": d.destination,
                        "envelope": d.envelope,
                        "attempts": d.attempts,
                        "due_at_unix": d.due_at,
                        "next_attempt_at_unix": d.next_attempt_at,
                        "last_error": d.last_error,
                        "created_at_unix": d.created_at,
                        "updated_at_unix": d.updated_at,
                    }));
                }
            }
            rows.sort_by_key(|v| std::cmp::Reverse(v["updated_at_unix"].as_i64().unwrap_or(0)));
            rows.truncate(MAX_DECISIONS_SHOWN);
            print_json(&json!({
                "schema": cpt_notify::TICK_SCHEMA,
                "at_unix": now,
                "shadow": world.policy.shadow(),
                "recorded": false,
                "deliveries": rows,
            }));
        }
        "pushes" => {
            let mut rows = Vec::new();
            for compartment in &world.compartments {
                for mut row in push::newest(&world.stores.compartments[compartment], MAX_DECISIONS_SHOWN).map_err(|e| format!("store: {e}"))? {
                    row["compartment"] = json!(compartment);
                    rows.push(row);
                }
            }
            rows.sort_by_key(|v| std::cmp::Reverse(v["created_at_unix"].as_i64().unwrap_or(0)));
            rows.truncate(MAX_DECISIONS_SHOWN);
            print_json(&json!({
                "schema": cpt_notify::TICK_SCHEMA,
                "at_unix": now,
                "shadow": world.policy.shadow(),
                "recorded": false,
                "pushes": rows,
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
            let (candidates, _, dropped, _) = judge_all(&world, now, false)?;
            if dropped > 0 {
                return Err(format!(
                    "observe: {dropped} candidates past the cap were left out, so what is missing cannot be told from what is resolved; nothing was recorded. \
                     Settle some of cpt queue, cpt agenda or cpt loop, or narrow with --compartment"
                ));
            }
            let mut observed = Vec::new();
            let mut recorded = 0;
            let mut truncated = false;
            for compartment in &world.compartments {
                let store = &world.stores.compartments[compartment];
                let decisions = ledger::decisions(store, ledger::LOAD_LIMIT).map_err(|e| format!("store: {e}"))?;
                let have = ledger::feedback(store, ledger::LOAD_LIMIT).map_err(|e| format!("store: {e}"))?;
                let current: BTreeSet<String> = candidates.iter().filter(|c| &c.compartment == compartment).map(|c| c.fact_key.clone()).collect();
                let delivered = ledger::delivered(store).map_err(|e| format!("store: {e}"))?;
                truncated |= decisions.len() >= ledger::LOAD_LIMIT || have.len() >= ledger::LOAD_LIMIT;
                let fresh = feedback::observe(&decisions, &have, &current, &delivered, now);
                recorded += ledger::record_feedback(store, &fresh, now).map_err(|e| format!("store: {e}"))?;
                observed.extend(fresh);
            }
            print_json(&json!({
                "schema": cpt_notify::REPORT_SCHEMA,
                "at_unix": now,
                "shadow": world.policy.shadow(),
                "truncated": truncated,
                "recorded": recorded,
                "observed": observed,
            }));
        }
        "report" => {
            let mut decisions = Vec::new();
            let mut recorded_feedback = Vec::new();
            let mut truncated = false;
            for compartment in &world.compartments {
                let store = &world.stores.compartments[compartment];
                let its = ledger::decisions(store, ledger::LOAD_LIMIT).map_err(|e| format!("store: {e}"))?;
                let reactions = ledger::feedback(store, ledger::LOAD_LIMIT).map_err(|e| format!("store: {e}"))?;
                truncated |= its.len() >= ledger::LOAD_LIMIT || reactions.len() >= ledger::LOAD_LIMIT;
                decisions.extend(its);
                recorded_feedback.extend(reactions);
            }
            let mut report = feedback::summarize(&decisions, &recorded_feedback, &world.policy);
            if let Some(table) = report.as_object_mut() {
                table.insert("schema".to_owned(), json!(cpt_notify::REPORT_SCHEMA));
                table.insert("at_unix".to_owned(), json!(now));
                table.insert("shadow".to_owned(), json!(world.policy.shadow()));
                table.insert("truncated".to_owned(), json!(truncated));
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
