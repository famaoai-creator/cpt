#![forbid(unsafe_code)]

use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::error::Error;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    cpt: PathBuf,
    workflow: PathBuf,
    control: PathBuf,
    folder: PathBuf,
    managed_root: PathBuf,
    compartment: String,
    project: String,
    /// The seconds a program this one runs may take to read or record (status, plan,
    /// approval, submit, stop).
    #[serde(default = "call_secs")]
    call_timeout_secs: u64,
    /// The seconds a launch (`run`) may take: it lasts as long as the session it starts.
    #[serde(default = "run_secs")]
    run_timeout_secs: u64,
}

fn call_secs() -> u64 {
    300
}

fn run_secs() -> u64 {
    4 * 60 * 60
}

/// The longest limit a profile may give (a week): a limit is always there.
const MAX_TIMEOUT_SECS: u64 = 7 * 24 * 60 * 60;

impl Profile {
    fn validate(&self) -> Result<()> {
        for path in [&self.cpt, &self.workflow, &self.control, &self.folder, &self.managed_root] {
            if !path.is_absolute() {
                return Err("operator profile paths must be absolute".into());
            }
        }
        for (name, secs) in [("call_timeout_secs", self.call_timeout_secs), ("run_timeout_secs", self.run_timeout_secs)] {
            if !(1..=MAX_TIMEOUT_SECS).contains(&secs) {
                return Err(format!("operator profile: {name} is 1 to {MAX_TIMEOUT_SECS} seconds").into());
            }
        }
        let folder = self.folder.canonicalize()?;
        let root = self.managed_root.canonicalize()?;
        if cpt_client::layout::managed_root(&folder)? != Some(root) {
            return Err("operator folder and managed root do not match".into());
        }
        Ok(())
    }
}

/// A profile written before Control and Workflow moved into cpt's store names their
/// databases; say so by name.
fn refuse_old_databases(keys: &[&str]) -> Result<()> {
    if let Some(key) = keys.iter().find(|k| ["control_db", "workflow_db"].contains(k)) {
        return Err(
            format!("{key} is no longer used: Control and Workflow keep their tables in the store of the profile's cpt; remove it from the profile").into()
        );
    }
    Ok(())
}

/// Run a program to its end within `secs` seconds and read its JSON answer. One that takes
/// longer is stopped and said so: this program does not wait on it for ever.
fn call(command: &mut Command, secs: u64) -> Result<Value> {
    let program = command.get_program().to_string_lossy().into_owned();
    let limits = cpt_client::Limits { within: Some(Duration::from_secs(secs)), stdout: cpt_client::MAX_ANSWER as u64, stderr: 64 * 1024, own_group: false };
    let output = cpt_client::run_bounded(command, None, &limits).map_err(|e| match e {
        cpt_client::Stopped::TimedOut(_) => format!(
            "{program} took longer than {secs} s and was stopped; what it started may still run (see `cpt sessions`). The limit is call_timeout_secs or run_timeout_secs in the profile"
        ),
        other => format!("{program}: {other}"),
    })?;
    if !output.status.success() {
        return Err(failure(&program, output.status.code(), &output.stderr).into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

/// Why a program this one ran did not succeed, in one line: its exit code (a refusal is 1,
/// what did not run is 2) and the end of what it wrote to its error output, which is where
/// it says what to do.
fn failure(program: &str, code: Option<i32>, stderr: &[u8]) -> String {
    const KEEP: usize = 2000;
    let said = String::from_utf8_lossy(stderr);
    let said = said.trim();
    let from = said.char_indices().rev().nth(KEEP - 1).map_or(0, |(i, _)| i);
    let said: String = said[from..].chars().map(|c| if cpt_client::name::control(c) { ' ' } else { c }).collect();
    let code = code.map_or("was stopped by a signal".to_owned(), |c| format!("ended with exit code {c}"));
    if said.is_empty() {
        format!("{program} {code} and said nothing")
    } else {
        format!("{program} {code}: {said}")
    }
}

/// `cpt-control --settings <cpt> <verb> <args>`: Control keeps its tables in the store of
/// the profile's cpt.
fn control(profile: &Profile, verb: &str, args: &[&str]) -> Result<Value> {
    call(Command::new(&profile.control).arg("--settings").arg(&profile.cpt).arg(verb).args(args), profile.call_timeout_secs)
}

fn project_works(profile: &Profile) -> Result<Value> {
    let value = control(profile, "project-works", &[&profile.project])?;
    if value["schema"] != "cpt.project-works/1"
        || value["project"] != profile.project
        || value["compartment"] != profile.compartment
        || value["managed_root"].as_str() != profile.managed_root.canonicalize()?.to_str()
    {
        return Err("registered project does not match the profile's scope".into());
    }
    Ok(value)
}

fn inventory(profile: &Profile) -> Result<Value> {
    let answer = cpt_client::Cpt::new(&profile.cpt).in_dir(&profile.folder).call_within(
        &["work", "inventory"],
        "cpt.work-inventory/1",
        cpt_client::MAX_ANSWER,
        Duration::from_secs(profile.call_timeout_secs),
    )?;
    if !answer.held {
        return Err("CPT inventory did not complete".into());
    }
    let value = answer.value;
    if value["compartment"] != profile.compartment || value["managed_root"].as_str() != profile.managed_root.canonicalize()?.to_str() {
        return Err("CPT inventory does not match the profile's scope".into());
    }
    Ok(value)
}

fn board(profile: &Profile) -> Result<Value> {
    let registered = project_works(profile)?;
    let inventory = inventory(profile)?;
    let mut by_id = BTreeMap::new();
    for row in inventory["items"].as_array().ok_or("CPT inventory has no items")? {
        let id = row["work"].as_str().ok_or("Work inventory has no ID")?;
        if by_id.insert(id, row).is_some() {
            return Err("CPT inventory contains a duplicate Work ID".into());
        }
    }
    let mut items = Vec::new();
    let mut stale = 0;
    for binding in registered["items"].as_array().ok_or("project has no work registry items")? {
        let id = binding["work"].as_str().ok_or("registry has no Work ID")?;
        if let Some(record) = by_id.get(id).filter(|row| row["opened_sha256"].is_string() && row["opened_sha256"] == binding["opened_sha256"]) {
            items.push(json!({"work":id,"status":record["status"],"revision":record["revision"]}));
        } else {
            stale += 1;
        }
    }
    Ok(json!({"schema":"cpt.operator-board/1","project":profile.project,"compartment":profile.compartment,
        "items":items,"stale_bindings":stale}))
}

fn attach(profile: &Profile, id: &str) -> Result<Value> {
    project_works(profile)?;
    let records = inventory(profile)?;
    let work = records["items"]
        .as_array()
        .ok_or("CPT inventory has no items")?
        .iter()
        .find(|row| row["work"] == id)
        .ok_or("Work is unavailable in this compartment")?;
    let hash = work["opened_sha256"].as_str().ok_or("Work does not have an opening audit hash")?;
    let actor = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_else(|_| "operator".into());
    control(profile, "bind-work", &[&profile.project, id, hash, &actor])
}

fn work(profile: &Profile, id: &str) -> Result<Value> {
    let work = call(Command::new(&profile.workflow).args([&profile.cpt, &profile.folder]).args(["status", id]), profile.call_timeout_secs)?;
    if work["schema"] != "cpt.workflow/1" || work["compartment"] != profile.compartment || work["work"] != id {
        return Err("Work does not match this operator profile's scope".into());
    }
    Ok(work)
}

fn now(profile: &Profile, id: &str) -> Result<Value> {
    let root = profile.managed_root.to_str().ok_or("profile managed root must be UTF-8")?;
    let binding = control(profile, "work-owner", &[root, &profile.compartment, id])?;
    if binding["schema"] != "cpt.work-owner/1" || binding["work"] != id || (!binding["binding"].is_null() && binding["binding"]["project"] != profile.project) {
        return Err("Work does not belong to this operator profile's project".into());
    }
    let work = work(profile, id)?;
    if !binding["binding"].is_null() && binding["binding"]["opened_sha256"] != work["opened_sha256"] {
        return Err("Work opening record differs from the project binding".into());
    }
    let mut authority = Value::Null;
    let mut inconsistent = false;
    if let Some(reference) = work["attempt"]["ref"].as_str() {
        authority = control(profile, "lookup", &[reference])?;
        if authority["ref"] != reference {
            return Err("control returned a different reference".into());
        }
        match authority["schema"].as_str() {
            Some("cpt.control-approval/1") => {
                if authority["project"] != profile.project
                    || authority["compartment"] != profile.compartment
                    || authority["managed_root"].as_str() != profile.managed_root.canonicalize()?.to_str()
                {
                    return Err("control approval does not match this operator profile's scope".into());
                }
                inconsistent = authority["role"] != work["plan"]["role"]
                    || authority["task_sha256"] != work["plan"]["task_sha256"]
                    || (authority["work"].is_string() && (authority["work"] != id || authority["opened_sha256"] != work["opened_sha256"]))
                    || (work["attempt"]["run"].is_string() && authority["run"] != work["attempt"]["run"]);
            }
            Some("cpt.control-missing/1") => {}
            _ => return Err("unexpected control response".into()),
        }
    }
    let observed = work["attempt"]["observed_runs"].as_array().and_then(|runs| match runs.as_slice() {
        [run] => Some(run),
        _ => None,
    });
    let next = match (work["status"].as_str(), work["attempt"]["phase"].as_str(), authority["status"].as_str()) {
        _ if inconsistent || work["inputs_stale"] == true => "inspect-evidence",
        (Some("open"), _, _) if work["blocked_prerequisites"].as_array().is_some_and(|items| !items.is_empty()) => "await-prerequisites",
        (Some("open"), Some("planned"), _) if work["plan_stale"] == true || (binding["binding"].is_object() && work["plan"]["project"] != profile.project) => {
            "plan"
        }
        (Some("accepted" | "rejected"), _, _) => "closed",
        (Some("delivered"), _, _) => "review",
        (Some("open"), Some("planned"), Some("approved")) => "run",
        (Some("open"), Some("planned"), Some("missing")) => "approval",
        (Some("open"), Some("planned"), _) => "inspect-approval",
        (Some("open"), Some("ready"), _) => "submit",
        (Some("open"), Some("launching"), _) => match observed {
            Some(run) if run["status"] == "running" && run["stop_recorded"] == false => "stop-or-inspect",
            Some(run) if run["status"] == "running" => "inspect-stop",
            Some(_) => "inspect-result",
            None => "inspect-run",
        },
        (Some("open"), None, _) => "plan",
        _ => "inspect-evidence",
    };
    Ok(json!({
        "schema":"cpt.operator/1", "project": profile.project, "compartment":profile.compartment,
        "work": id, "revision": work["revision"], "status": work["status"],
        "attempt": work["attempt"], "plan": work["plan"], "authority": authority,
        "binding": binding["binding"], "opened_sha256": work["opened_sha256"],
        "blocked_prerequisites": work["blocked_prerequisites"], "observed_run": observed, "next":next
    }))
}

fn approve(profile: &Profile, id: &str, charter: &str, expires: &str) -> Result<Value> {
    let view = now(profile, id)?;
    let binding = &view["binding"];
    if binding["project"] != profile.project {
        return Err("attach the Work to this project before approving it".into());
    }
    if !matches!(view["next"].as_str(), Some("approval" | "run"))
        || view["plan"]["opened_sha256"] != view["opened_sha256"]
        || view["plan"]["project"] != profile.project
    {
        return Err("approval requires a current, unlaunched plan bound to the Work opening".into());
    }
    let actor = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_else(|_| "operator".into());
    control(
        profile,
        "approve-work",
        &[
            &profile.project,
            view["plan"]["role"].as_str().ok_or("plan has no role")?,
            id,
            view["opened_sha256"].as_str().ok_or("Work has no opening hash")?,
            view["attempt"]["ref"].as_str().ok_or("plan has no execution reference")?,
            charter,
            &actor,
            view["plan"]["task_sha256"].as_str().ok_or("plan has no task hash")?,
            expires,
        ],
    )
}

fn checked_launch(profile: &Profile, id: &str, view: &Value, pinned_gate: Option<&str>) -> Result<Value> {
    if view["next"] != "run"
        || view["plan"]["project"] != profile.project
        || view["authority"]["work"].as_str() != Some(id)
        || view["authority"]["opened_sha256"] != view["opened_sha256"]
    {
        return Err("run requires a current approval for this attached Work".into());
    }
    let role = view["plan"]["role"].as_str().ok_or("plan has no role")?;
    let mut cmd = Command::new(&profile.workflow);
    cmd.args([&profile.cpt, &profile.folder]);
    if let Some(gate) = pinned_gate {
        let reference = view["attempt"]["ref"].as_str().ok_or("plan has no reference")?;
        let llm = view["authority"]["llm"].as_str().ok_or("approval has no LLM connection")?;
        cmd.args(["run-approved", id, role, reference, gate, llm]);
    } else {
        cmd.args(["run", id, role]);
    }
    let result = call(&mut cmd, profile.run_timeout_secs)?;
    if result["schema"] != "cpt.workflow/1"
        || result["work"] != id
        || result["compartment"] != profile.compartment
        || result["opened_sha256"] != view["opened_sha256"]
    {
        return Err("Workflow returned a mismatched result".into());
    }
    Ok(result)
}

fn timestamp() -> Result<u64> {
    Ok(u64::try_from(cpt_client::now_unix())?)
}

fn tick_store(profile: &Profile) -> cpt_client::Store {
    cpt_client::Cpt::new(&profile.cpt).in_dir(&profile.folder).store("operator", &profile.compartment).tree_local()
}

/// A live tick's hold on its project, in the operator's store: given back when the tick ends,
/// and over by itself after [`TickLease::SECONDS`] when the process was killed.
struct TickLease<'a> {
    store: &'a cpt_client::Store,
    key: String,
    version: i64,
}

impl<'a> TickLease<'a> {
    const SECONDS: u64 = 3600;

    fn take(store: &'a cpt_client::Store, project: &str) -> Result<Option<Self>> {
        let key = format!("tick-lease:{project}");
        let now = timestamp()?;
        let held = store.get(&key)?;
        if held.value.as_ref().is_some_and(|v| v["until"].as_u64().is_some_and(|until| until > now)) {
            return Ok(None);
        }
        let lease = json!({"pid": std::process::id(), "until": now + Self::SECONDS});
        Ok(store.cas(&key, &lease, held.version)?.map(|version| TickLease { store, key, version }))
    }
}

impl Drop for TickLease<'_> {
    fn drop(&mut self) {
        // Only this tick's own lease: one that ran out and was taken since is left alone.
        let _ = self.store.cas(&self.key, &json!({"until": 0}), self.version);
    }
}

fn tick(profile: &Profile, live: bool) -> Result<bool> {
    const SCAN_LIMIT: usize = 25;
    let key = format!("tick:{}", profile.project);
    let store = tick_store(profile);
    // One tick at a time per project. The Workflow reservation itself remains durable.
    let _lease = if live {
        match TickLease::take(&store, &profile.project)? {
            Some(lease) => Some(lease),
            None => {
                println!(
                    "{}",
                    json!({"schema":"cpt.operator-tick/1","project":profile.project,
                    "status":"busy","at":timestamp()?})
                );
                return Ok(true);
            }
        }
    } else {
        None
    };

    let previous = if live { store.get(&key)?.value } else { None };
    let started = timestamp()?;
    let mut report = json!({"schema":"cpt.operator-tick/1","project":profile.project,
        "compartment":profile.compartment,"started_at":started,"mode":if live {"live"} else {"preview"},
        "status":"running","last_success_at":previous.as_ref().and_then(|state| state["last_success_at"].as_u64()),
        "previous_incomplete":previous.as_ref().is_some_and(|state| state["status"] == "running")});
    let cursor = previous.as_ref().and_then(|state| state["cursor"].as_str()).unwrap_or("");
    report["cursor"] = json!(cursor);
    let errors = previous.as_ref().and_then(|state| state["consecutive_failures"].as_u64()).unwrap_or(0);
    report["consecutive_failures"] = json!(errors);
    if live {
        store.put(&key, &report)?;
    }

    let result = (|| -> Result<()> {
        let board = board(profile)?;
        report["stale_bindings"] = board["stale_bindings"].clone();
        let mut candidates: Vec<&str> = board["items"]
            .as_array()
            .ok_or("invalid tick board")?
            .iter()
            .filter(|item| matches!(item["status"].as_str(), Some("open" | "delivered")))
            .map(|item| item["work"].as_str().ok_or("tick candidate has no Work ID"))
            .collect::<std::result::Result<_, _>>()?;
        candidates.sort_unstable();
        candidates.dedup();
        let first = candidates.partition_point(|id| *id <= cursor);
        candidates.rotate_left(first);
        report["candidates"] = json!(candidates.len());
        let mut scanned = Vec::new();
        for id in candidates.into_iter().take(SCAN_LIMIT) {
            report["cursor"] = json!(id);
            let view = match now(profile, id) {
                Ok(view) => view,
                Err(_) => {
                    scanned.push(json!({"work":id,"next":"inspect-evidence","outcome":"status-unavailable"}));
                    report["scanned"] = json!(scanned);
                    return Err("Work status or scoped approval could not be verified".into());
                }
            };
            let next = view["next"].as_str().ok_or("tick candidate has no next action")?;
            scanned.push(json!({"work":id,"next":next,"ref":view["attempt"]["ref"]}));
            report["scanned"] = json!(scanned);
            if !matches!(next, "run" | "submit") {
                continue;
            }
            report["action"] = json!({"work":id,"kind":next,"ref":view["attempt"]["ref"]});
            if live {
                if next == "run" {
                    let gate = serde_json::to_vec(&(&profile.control, "gate"))?;
                    let digest = cpt_client::sha256_hex(gate);
                    let gate_check = cpt_client::Cpt::new(&profile.cpt).in_dir(&profile.folder).call_within(
                        &["gate", "check-command", &digest],
                        "cpt.gate-command/1",
                        cpt_client::MAX_ANSWER,
                        Duration::from_secs(profile.call_timeout_secs),
                    )?;
                    if !gate_check.held || gate_check.value["sha256"] != digest {
                        return Err("CPT did not confirm the configured Control gate".into());
                    }
                    store.put(&key, &report)?;
                    let result = checked_launch(profile, id, &view, Some(&digest))?;
                    report["action"]["status"] = result["status"].clone();
                } else {
                    store.put(&key, &report)?;
                    let result = call(Command::new(&profile.workflow).args([&profile.cpt, &profile.folder]).args(["submit", id]), profile.call_timeout_secs)?;
                    if result["schema"] != "cpt.workflow/1"
                        || result["work"] != id
                        || result["compartment"] != profile.compartment
                        || result["opened_sha256"] != view["opened_sha256"]
                    {
                        return Err("Workflow returned a mismatched submission".into());
                    }
                    report["action"]["status"] = result["status"].clone();
                }
            }
            break;
        }
        if report["scanned"].is_null() {
            report["scanned"] = json!([]);
        }
        Ok(())
    })();

    let finished = timestamp()?;
    report["finished_at"] = json!(finished);
    if let Err(error) = &result {
        report["status"] = json!("failed");
        report["error"] = json!(error.to_string());
        report["consecutive_failures"] = json!(errors.saturating_add(1));
    } else {
        report["status"] = json!("ok");
        report["last_success_at"] = json!(finished);
        report["consecutive_failures"] = json!(0);
    }
    if live {
        store.put(&key, &report)?;
    }
    println!("{report}");
    Ok(result.is_ok())
}

fn main() -> Result<std::process::ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (verb, config, rest, registered) = match args.as_slice() {
        [flag, cpt, verb, rest @ ..] if flag == "--settings" => (verb, cpt, rest, true),
        [verb, config, rest @ ..] => (verb, config, rest, false),
        _ => return Err("usage: cpt-operator --settings <absolute-cpt> <command> [...] | cpt-operator <command> <profile.toml> [...]".into()),
    };
    if registered && matches!(verb.as_str(), "questions" | "answer") {
        let client = cpt_client::Cpt::new(config);
        let settings = client.extension_settings("operator")?;
        let folder = cpt_client::Cpt::path_setting(&settings, "folder")?;
        let dialog = client.in_dir(folder).dialog("operator");
        match (verb.as_str(), rest) {
            ("questions", []) => println!("{}", json!({"schema":"cpt.operator-questions/1","items":dialog.pending()?})),
            ("answer", [id, word, note @ ..]) if note.len() <= 1 => {
                if !std::io::stdin().is_terminal() {
                    return Err("answer requires a person's terminal".into());
                }
                let cpt_client::Asked::Answered { id, value, via } = dialog.answer(id, word, note.first().map_or("", String::as_str))? else {
                    return Err("CPT did not record the answer".into());
                };
                println!("{}", json!({"schema":"cpt.operator-answer/1","id":id,"value":value,"via":via}));
            }
            _ => return Err("expected questions or answer <id> <word> [note]".into()),
        }
        return Ok(std::process::ExitCode::SUCCESS);
    }
    let profile: Profile = if registered {
        let mut settings = cpt_client::Cpt::new(config).extension_settings("operator")?;
        if settings.get("cpt").is_some() {
            return Err("CPT executable is supplied on the command line".into());
        }
        settings["cpt"] = json!(config);
        refuse_old_databases(&settings.as_object().map(|o| o.keys().map(String::as_str).collect::<Vec<_>>()).unwrap_or_default())?;
        serde_json::from_value(settings)?
    } else {
        let text = std::fs::read_to_string(Path::new(config))?;
        let table = toml::from_str::<toml::Table>(&text).unwrap_or_default();
        refuse_old_databases(&table.keys().map(String::as_str).collect::<Vec<_>>())?;
        toml::from_str(&text)?
    };
    profile.validate()?;
    cpt_client::Cpt::new(&profile.cpt).in_dir(&profile.folder).require_operator("operator console")?;
    if verb == "tick" {
        let live = match rest {
            [] => false,
            [flag] if flag == "--live" => true,
            _ => return Err("expected tick [--live]".into()),
        };
        return Ok(if tick(&profile, live)? { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE });
    }
    if verb == "tick-status" && rest.is_empty() {
        let saved = tick_store(&profile).get(&format!("tick:{}", profile.project))?.value;
        println!("{}", json!({"schema":"cpt.operator-tick-status/1","project":profile.project,"last":saved}));
        return Ok(std::process::ExitCode::SUCCESS);
    }
    if verb == "board" {
        let board = board(&profile)?;
        match rest {
            [flag] if flag == "--json" => println!("{board}"),
            [] => {
                println!("Project {} / Compartment {}\n", json!(profile.project), json!(profile.compartment));
                let items = board["items"].as_array().ok_or("invalid board projection")?;
                if items.is_empty() {
                    println!("No bound Work items.");
                }
                for item in items {
                    println!(
                        "{:<10} {:<12} revision {}",
                        item["work"].as_str().unwrap_or_default(),
                        item["status"].as_str().unwrap_or_default(),
                        item["revision"]
                    );
                }
                if board["stale_bindings"] != 0 {
                    println!("\nStale bindings: {}", board["stale_bindings"]);
                }
            }
            _ => return Err("usage: cpt-operator board <profile.toml> [--json]".into()),
        }
        return Ok(std::process::ExitCode::SUCCESS);
    }
    let [id, options @ ..] = rest else {
        return Err("expected CPT Work ID".into());
    };
    if id.len() < 2 || !id.starts_with('w') || !id.as_bytes()[1..].iter().all(u8::is_ascii_digit) {
        return Err("expected CPT Work ID".into());
    }
    match (verb.as_str(), options) {
        ("plan", [role]) => {
            let view = now(&profile, id)?;
            if view["binding"]["project"] != profile.project || view["status"] != "open" {
                return Err("plan requires an open Work attached to the selected project".into());
            }
            let plan = call(
                Command::new(&profile.workflow).args([&profile.cpt, &profile.folder]).args(["plan-project", id, role, &profile.project]),
                profile.call_timeout_secs,
            )?;
            println!("{plan}");
        }
        ("approve", [charter, expires]) => println!("{}", approve(&profile, id, charter, expires)?),
        ("attach", []) => println!("{}", attach(&profile, id)?),
        ("now", []) => {
            let view = now(&profile, id)?;
            println!(
                "Project {}  /  Compartment {}\nWork {}  /  Revision {}\n\nStatus     {}\nAuthority  {}\nReference  {}\nRun        {}\n\nNext       {}",
                json!(profile.project),
                json!(profile.compartment),
                id,
                view["revision"],
                view["status"],
                view["authority"]["status"].as_str().unwrap_or("—"),
                view["attempt"]["ref"].as_str().map(|s| json!(s).to_string()).unwrap_or_else(|| "—".into()),
                view["attempt"]["run"].as_str().or_else(|| view["observed_run"]["run"].as_str()).map(|s| json!(s).to_string()).unwrap_or_else(|| "—".into()),
                view["next"].as_str().unwrap_or("inspect-evidence")
            );
        }
        ("now", [json_flag]) if json_flag == "--json" => println!("{}", now(&profile, id)?),
        ("run", []) => println!("{}", checked_launch(&profile, id, &now(&profile, id)?, None)?),
        ("stop", []) => {
            if now(&profile, id)?["next"] != "stop-or-inspect" {
                return Err("the profile has no uniquely correlated unstopped run".into());
            }
            let result = call(Command::new(&profile.workflow).args([&profile.cpt, &profile.folder]).args(["stop", id]), profile.call_timeout_secs)?;
            println!("{result}");
        }
        ("review", []) => {
            if now(&profile, id)?["next"] != "review" {
                return Err("Work requires a delivered status and consistent evidence before review".into());
            }
            // The person reviews at this terminal, through CPT as the client runs it.
            if !cpt_client::Cpt::new(&profile.cpt).in_dir(&profile.folder).command(&["work", "review", id]).status()?.success() {
                return Err("CPT review did not complete".into());
            }
        }
        _ => return Err("unknown operator command or option".into()),
    }
    Ok(std::process::ExitCode::SUCCESS)
}

#[cfg(test)]
mod old_profile_tests {
    use super::*;

    #[test]
    fn a_profile_naming_the_old_databases_is_refused_by_name() {
        assert!(refuse_old_databases(&["cpt", "folder", "project"]).is_ok());
        for key in ["control_db", "workflow_db"] {
            let err = refuse_old_databases(&["folder", key]).err().unwrap().to_string();
            assert!(err.starts_with(key) && err.contains("no longer used"), "{err}");
        }
    }
}

#[cfg(test)]
mod failure_tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_program_that_does_not_end_is_stopped_and_said_so() {
        let started = std::time::Instant::now();
        let e = call(Command::new("/bin/sh").args(["-c", "sleep 30"]), 1).unwrap_err().to_string();
        assert!(e.contains("took longer than 1 s") && e.contains("call_timeout_secs"), "{e}");
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        assert_eq!(call(Command::new("/bin/sh").args(["-c", "echo '{\"ok\":true}'"]), 5).unwrap(), json!({ "ok": true }));
    }

    #[test]
    fn a_profile_has_limits_and_may_set_them() {
        // Paths that are absolute on this system: Windows wants a drive.
        let r = if cfg!(windows) { "C:/" } else { "/" };
        let text = &format!("cpt='{r}c'\nworkflow='{r}w'\ncontrol='{r}k'\nfolder='{r}f'\nmanaged_root='{r}r'\ncompartment='a'\nproject='p'\n");
        let p: Profile = toml::from_str(text).unwrap();
        assert_eq!((p.call_timeout_secs, p.run_timeout_secs), (300, 4 * 60 * 60));
        let p: Profile = toml::from_str(&format!("{text}call_timeout_secs=0\n")).unwrap();
        assert!(p.validate().unwrap_err().to_string().contains("call_timeout_secs is 1 to"));
        let p: Profile = toml::from_str(&format!("{text}run_timeout_secs=99999999\n")).unwrap();
        assert!(p.validate().unwrap_err().to_string().contains("run_timeout_secs"));
    }

    #[test]
    fn a_failed_program_is_said_with_its_code_and_its_own_words() {
        let said = failure("/x/cpt-workflow", Some(1), b"cpt-workflow: the gate refused it: ask the operator\n");
        assert_eq!(said, "/x/cpt-workflow ended with exit code 1: cpt-workflow: the gate refused it: ask the operator");
        assert_eq!(failure("/x/cpt-control", Some(2), b""), "/x/cpt-control ended with exit code 2 and said nothing");
        assert!(failure("p", None, b"x").starts_with("p was stopped by a signal"));
        // The end of a long output, and nothing that steers a terminal.
        let long = format!("{}\u{1b}[2Kend", "a".repeat(5000));
        let said = failure("p", Some(2), long.as_bytes());
        assert!(said.ends_with(" [2Kend") && said.len() < 2100 && !said.contains('\u{1b}'), "{}", said.len());
    }
}
