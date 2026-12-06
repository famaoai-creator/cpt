#![forbid(unsafe_code)]

use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::error::Error;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    cpt: PathBuf,
    workflow: PathBuf,
    control: PathBuf,
    folder: PathBuf,
    managed_root: PathBuf,
    workflow_db: PathBuf,
    control_db: PathBuf,
    compartment: String,
    project: String,
}

impl Profile {
    fn validate(&self) -> Result<()> {
        for path in [
            &self.cpt,
            &self.workflow,
            &self.control,
            &self.folder,
            &self.managed_root,
            &self.workflow_db,
            &self.control_db,
        ] {
            if !path.is_absolute() {
                return Err("operator profile paths must be absolute".into());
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

fn call(command: &mut Command) -> Result<Value> {
    let output = command.stdin(Stdio::null()).output()?;
    if !output.status.success() {
        return Err(format!("{} failed", command.get_program().to_string_lossy()).into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn control(profile: &Profile, verb: &str, args: &[&str]) -> Result<Value> {
    call(
        Command::new(&profile.control)
            .arg(verb)
            .arg(&profile.control_db)
            .args(args),
    )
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
    let value = call(
        Command::new(&profile.cpt)
            .current_dir(&profile.folder)
            .args(["work", "inventory"]),
    )?;
    if value["schema"] != "cpt.work-inventory/1"
        || value["compartment"] != profile.compartment
        || value["managed_root"].as_str() != profile.managed_root.canonicalize()?.to_str()
    {
        return Err("CPT inventory does not match the profile's scope".into());
    }
    Ok(value)
}

fn board(profile: &Profile) -> Result<Value> {
    let registered = project_works(profile)?;
    let inventory = inventory(profile)?;
    let mut by_id = BTreeMap::new();
    for row in inventory["items"]
        .as_array()
        .ok_or("CPT inventory has no items")?
    {
        let id = row["work"].as_str().ok_or("Work inventory has no ID")?;
        if by_id.insert(id, row).is_some() {
            return Err("CPT inventory contains a duplicate Work ID".into());
        }
    }
    let mut items = Vec::new();
    let mut stale = 0;
    for binding in registered["items"]
        .as_array()
        .ok_or("project has no work registry items")?
    {
        let id = binding["work"].as_str().ok_or("registry has no Work ID")?;
        if let Some(record) = by_id.get(id).filter(|row| {
            row["opened_sha256"].is_string() && row["opened_sha256"] == binding["opened_sha256"]
        }) {
            items.push(json!({"work":id,"status":record["status"],"revision":record["revision"]}));
        } else {
            stale += 1;
        }
    }
    Ok(
        json!({"schema":"cpt.operator-board/1","project":profile.project,"compartment":profile.compartment,
        "items":items,"stale_bindings":stale}),
    )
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
    let hash = work["opened_sha256"]
        .as_str()
        .ok_or("Work does not have an opening audit hash")?;
    let actor = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "operator".into());
    control(profile, "bind-work", &[&profile.project, id, hash, &actor])
}

fn work(profile: &Profile, id: &str) -> Result<Value> {
    let work = call(
        Command::new(&profile.workflow)
            .args([&profile.cpt, &profile.folder, &profile.workflow_db])
            .args(["status", id]),
    )?;
    if work["schema"] != "cpt.workflow/1"
        || work["compartment"] != profile.compartment
        || work["work"] != id
    {
        return Err("Work does not match this operator profile's scope".into());
    }
    Ok(work)
}

fn now(profile: &Profile, id: &str) -> Result<Value> {
    let root = profile
        .managed_root
        .to_str()
        .ok_or("profile managed root must be UTF-8")?;
    let binding = control(profile, "work-owner", &[root, &profile.compartment, id])?;
    if binding["schema"] != "cpt.work-owner/1"
        || binding["work"] != id
        || (!binding["binding"].is_null() && binding["binding"]["project"] != profile.project)
    {
        return Err("Work does not belong to this operator profile's project".into());
    }
    let work = work(profile, id)?;
    if !binding["binding"].is_null() && binding["binding"]["opened_sha256"] != work["opened_sha256"]
    {
        return Err("Work opening record differs from the project binding".into());
    }
    let mut authority = Value::Null;
    let mut inconsistent = false;
    if let Some(reference) = work["attempt"]["ref"].as_str() {
        authority = call(
            Command::new(&profile.control)
                .arg("lookup")
                .arg(&profile.control_db)
                .arg(reference),
        )?;
        if authority["ref"] != reference {
            return Err("control returned a different reference".into());
        }
        match authority["schema"].as_str() {
            Some("cpt.control-approval/1") => {
                if authority["project"] != profile.project
                    || authority["compartment"] != profile.compartment
                    || authority["managed_root"].as_str()
                        != profile.managed_root.canonicalize()?.to_str()
                {
                    return Err(
                        "control approval does not match this operator profile's scope".into(),
                    );
                }
                inconsistent = authority["role"] != work["plan"]["role"]
                    || authority["task_sha256"] != work["plan"]["task_sha256"]
                    || (authority["work"].is_string()
                        && (authority["work"] != id
                            || authority["opened_sha256"] != work["opened_sha256"]))
                    || (work["attempt"]["run"].is_string()
                        && authority["run"] != work["attempt"]["run"]);
            }
            Some("cpt.control-missing/1") => {}
            _ => return Err("unexpected control response".into()),
        }
    }
    let observed = work["attempt"]["observed_runs"]
        .as_array()
        .and_then(|runs| match runs.as_slice() {
            [run] => Some(run),
            _ => None,
        });
    let next = match (
        work["status"].as_str(),
        work["attempt"]["phase"].as_str(),
        authority["status"].as_str(),
    ) {
        _ if inconsistent || work["inputs_stale"] == true => "inspect-evidence",
        (Some("open"), _, _)
            if work["blocked_prerequisites"]
                .as_array()
                .is_some_and(|items| !items.is_empty()) =>
        {
            "await-prerequisites"
        }
        (Some("open"), Some("planned"), _)
            if work["plan_stale"] == true
                || (binding["binding"].is_object()
                    && work["plan"]["project"] != profile.project) =>
        {
            "plan"
        }
        (Some("accepted" | "rejected"), _, _) => "closed",
        (Some("delivered"), _, _) => "review",
        (Some("open"), Some("planned"), Some("approved")) => "run",
        (Some("open"), Some("planned"), Some("missing")) => "approval",
        (Some("open"), Some("planned"), _) => "inspect-approval",
        (Some("open"), Some("ready"), _) => "submit",
        (Some("open"), Some("launching"), _) => match observed {
            Some(run) if run["status"] == "running" && run["stop_recorded"] == false => {
                "stop-or-inspect"
            }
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
        return Err(
            "approval requires a current, unlaunched plan bound to the Work opening".into(),
        );
    }
    let actor = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "operator".into());
    control(
        profile,
        "approve-work",
        &[
            &profile.project,
            view["plan"]["role"].as_str().ok_or("plan has no role")?,
            id,
            view["opened_sha256"]
                .as_str()
                .ok_or("Work has no opening hash")?,
            view["attempt"]["ref"]
                .as_str()
                .ok_or("plan has no execution reference")?,
            charter,
            &actor,
            view["plan"]["task_sha256"]
                .as_str()
                .ok_or("plan has no task hash")?,
            expires,
        ],
    )
}

fn main() -> Result<()> {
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
            ("questions", []) => println!(
                "{}",
                json!({"schema":"cpt.operator-questions/1","items":dialog.pending()?})
            ),
            ("answer", [id, word, note @ ..]) if note.len() <= 1 => {
                if !std::io::stdin().is_terminal() {
                    return Err("answer requires a person's terminal".into());
                }
                let cpt_client::Asked::Answered { id, value, via } =
                    dialog.answer(id, word, note.first().map_or("", String::as_str))?
                else {
                    return Err("CPT did not record the answer".into());
                };
                println!(
                    "{}",
                    json!({"schema":"cpt.operator-answer/1","id":id,"value":value,"via":via})
                );
            }
            _ => return Err("expected questions or answer <id> <word> [note]".into()),
        }
        return Ok(());
    }
    if [
        "CPT_SESSION",
        "CPT_RUN",
        "CPT_ROOT",
        "CPT_ROLE",
        "CPT_AGENT_HOME",
    ]
    .into_iter()
    .any(|key| std::env::var_os(key).is_some())
    {
        return Err("operator console requires an operator process".into());
    }
    let profile: Profile = if registered {
        let mut settings = cpt_client::Cpt::new(config).extension_settings("operator")?;
        if settings.get("cpt").is_some() {
            return Err("CPT executable is supplied on the command line".into());
        }
        settings["cpt"] = json!(config);
        serde_json::from_value(settings)?
    } else {
        toml::from_str(&std::fs::read_to_string(Path::new(config))?)?
    };
    profile.validate()?;
    if verb == "board" {
        let board = board(&profile)?;
        match rest {
            [flag] if flag == "--json" => println!("{board}"),
            [] => {
                println!(
                    "Project {} / Compartment {}\n",
                    json!(profile.project),
                    json!(profile.compartment)
                );
                let items = board["items"]
                    .as_array()
                    .ok_or("invalid board projection")?;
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
        return Ok(());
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
                Command::new(&profile.workflow)
                    .args([&profile.cpt, &profile.folder, &profile.workflow_db])
                    .args(["plan-project", id, role, &profile.project]),
            )?;
            println!("{plan}");
        }
        ("approve", [charter, expires]) => println!("{}", approve(&profile, id, charter, expires)?),
        ("attach", []) => println!("{}", attach(&profile, id)?),
        ("now", []) => {
            let view = now(&profile, id)?;
            println!(
                "Project {}  /  Compartment {}\nWork {}  /  Revision {}\n\nStatus     {}\nAuthority  {}\nReference  {}\nRun        {}\n\nNext       {}",
                json!(profile.project), json!(profile.compartment), id, view["revision"],
                view["status"], view["authority"]["status"].as_str().unwrap_or("—"),
                view["attempt"]["ref"].as_str().map(|s| json!(s).to_string()).unwrap_or_else(|| "—".into()),
                view["attempt"]["run"].as_str().or_else(|| view["observed_run"]["run"].as_str()).map(|s| json!(s).to_string()).unwrap_or_else(|| "—".into()),
                view["next"].as_str().unwrap_or("inspect-evidence")
            );
        }
        ("now", [json_flag]) if json_flag == "--json" => println!("{}", now(&profile, id)?),
        ("run", []) => {
            let view = now(&profile, id)?;
            if view["next"] != "run"
                || view["plan"]["project"] != profile.project
                || view["authority"]["work"].as_str() != Some(id.as_str())
                || view["authority"]["opened_sha256"] != view["opened_sha256"]
            {
                return Err("run requires a current approval for this attached Work".into());
            }
            let role = view["plan"]["role"].as_str().ok_or("plan has no role")?;
            let result = call(
                Command::new(&profile.workflow)
                    .args([&profile.cpt, &profile.folder, &profile.workflow_db])
                    .args(["run", id, role]),
            )?;
            println!("{result}");
        }
        ("stop", []) => {
            if now(&profile, id)?["next"] != "stop-or-inspect" {
                return Err("the profile has no uniquely correlated unstopped run".into());
            }
            let result = call(
                Command::new(&profile.workflow)
                    .args([&profile.cpt, &profile.folder, &profile.workflow_db])
                    .args(["stop", id]),
            )?;
            println!("{result}");
        }
        ("review", []) => {
            if now(&profile, id)?["next"] != "review" {
                return Err(
                    "Work requires a delivered status and consistent evidence before review".into(),
                );
            }
            if !Command::new(&profile.cpt)
                .current_dir(&profile.folder)
                .args(["work", "review", id])
                .status()?
                .success()
            {
                return Err("CPT review did not complete".into());
            }
        }
        _ => return Err("unknown operator command or option".into()),
    }
    Ok(())
}
