#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    source_instance: String,
    kyberion_root: PathBuf,
    source_data_root: Option<PathBuf>,
    source_namespace: Option<String>,
    pnpm: PathBuf,
    cpt: PathBuf,
    managed_root: PathBuf,
    compartment_folder: PathBuf,
    compartment: String,
    scope: Scope,
    control: Option<ControlTarget>,
    items: Vec<Selection>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ControlTarget {
    executable: PathBuf,
    database: PathBuf,
    project: String,
    actor: String,
}

impl ControlTarget {
    fn call(&self, action: &str, args: &[&str]) -> Result<Value> {
        Ok(serde_json::from_slice(&scoped_out(
            Command::new(&self.executable)
                .arg(action)
                .arg(&self.database)
                .args(args),
        )?)?)
    }

    fn verify(&self, mapping: &Mapping) -> Result<Value> {
        if !self.executable.is_absolute()
            || !self.database.is_absolute()
            || !token(&self.project)
            || !token(&self.actor)
        {
            return Err(
                "control mapping requires absolute paths and valid project and actor identifiers"
                    .into(),
            );
        }
        let data = self.call("project-info", &[&self.project])?;
        if data["schema"] != "cpt.control-project/1"
            || data["project"] != self.project
            || data["tenant"] != mapping.scope.tenant_slug
            || data["organization"] != mapping.scope.organization_id
            || data["managed_root"].as_str() != mapping.managed_root.canonicalize()?.to_str()
            || data["compartment"] != mapping.compartment
        {
            return Err("Control project does not match the source tenant and organization or CPT destination".into());
        }
        Ok(
            json!({ "mapping":self, "project":data, "database_identity": self.database.canonicalize()? }),
        )
    }
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Scope {
    tenant_slug: String,
    organization_id: String,
    project_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    item_id: String,
    artifact: PathBuf,
    acceptance: Vec<String>,
}

#[derive(Serialize)]
struct Row<'a> {
    item_id: &'a str,
    source_ref: String,
    source_sha256: Option<String>,
    version: Option<u64>,
    legacy_status: Option<&'a str>,
    blocked_by: Vec<&'static str>,
    artifact: &'a Path,
    acceptance: &'a [String],
}

fn token(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 128
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn scoped_out(command: &mut Command) -> Result<Vec<u8>> {
    const MAX_RESPONSE: u64 = 32 * 1024 * 1024;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut out = Vec::new();
    let result = child
        .stdout
        .take()
        .ok_or("missing command output")?
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut out);
    if result.is_err() || out.len() as u64 > MAX_RESPONSE {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    if out.len() as u64 > MAX_RESPONSE {
        return Err("scoped command response exceeds 32 MiB".into());
    }
    if !status.success() {
        return Err(format!(
            "{} failed while reading or registering scoped data",
            command.get_program().to_string_lossy()
        )
        .into());
    }
    Ok(out)
}

fn validate(mapping: &Mapping) -> Result<PathBuf> {
    if ![
        &mapping.source_instance,
        &mapping.compartment,
        &mapping.scope.tenant_slug,
        &mapping.scope.organization_id,
        &mapping.scope.project_id,
    ]
    .into_iter()
    .all(|text| token(text))
        || mapping.items.is_empty()
        || mapping.items.len() > 200
    {
        return Err(
            "mapping requires valid scope identifiers and 1–200 explicitly selected items".into(),
        );
    }
    if [
        &mapping.cpt,
        &mapping.pnpm,
        &mapping.kyberion_root,
        &mapping.managed_root,
        &mapping.compartment_folder,
    ]
    .into_iter()
    .any(|path| !path.is_absolute())
    {
        return Err("mapping paths must be absolute".into());
    }
    let folder = mapping.compartment_folder.canonicalize()?;
    let root = mapping.managed_root.canonicalize()?;
    if cpt_client::layout::managed_root(&folder)? != Some(root.clone()) {
        return Err("destination is outside the selected CPT managed tree".into());
    }
    let scope: Value = serde_json::from_slice(&scoped_out(
        Command::new(&mapping.cpt)
            .current_dir(&folder)
            .args(["which", "."]),
    )?)?;
    if scope["schema"] != "cpt.which/1"
        || scope["compartment"] != mapping.compartment
        || scope["label_dir"].as_str() != folder.to_str()
    {
        return Err("destination must be the selected compartment folder".into());
    }
    let mut ids = BTreeSet::new();
    let mut artifacts = BTreeSet::new();
    for selection in &mapping.items {
        if !token(&selection.item_id) || !ids.insert(&selection.item_id)
            || !artifacts.insert(&selection.artifact)
            || selection.artifact.components().count() < 2
            || !selection.artifact.starts_with("work")
            || selection.artifact.to_str().is_none_or(|path| path.contains('\\'))
            || !selection.artifact.components().all(|part| matches!(part, Component::Normal(name)
                if name.to_str().is_some_and(|text| !text.starts_with('.') && !text.chars().any(char::is_control))))
            || selection.acceptance.is_empty() || selection.acceptance.len() > 30
            || selection.acceptance.iter().any(|question| question.trim().is_empty() || question.len() > 2048)
        {
            return Err(format!("invalid or duplicate item, artifact, or acceptance for {:?}", selection.item_id).into());
        }
    }
    Ok(folder)
}

fn live_source(
    mapping: &Mapping,
    checkout: &Path,
    data_root: &Path,
) -> Result<(Value, BTreeSet<String>)> {
    let source_command = || {
        let mut command = Command::new(&mapping.pnpm);
        command
            .current_dir(checkout)
            .env("KYBERION_ROOT", data_root)
            .env(
                "KYBERION_WORK_COORDINATION_NAMESPACE",
                mapping.source_namespace.as_deref().unwrap_or_default(),
            );
        command
    };
    let bytes = scoped_out(source_command().args([
        "--silent",
        "work",
        "list-items",
        "--tenant-slug",
        &mapping.scope.tenant_slug,
        "--organization-id",
        &mapping.scope.organization_id,
        "--project-id",
        &mapping.scope.project_id,
        "--json",
    ]))?;
    let leases: Value = serde_json::from_slice(&scoped_out(source_command().args([
        "--silent",
        "work",
        "list-leases",
        "--json",
    ]))?)?;
    let active: BTreeSet<_> = leases["leases"]
        .as_array()
        .ok_or("expected Kyberion active lease data")?
        .iter()
        .map(|lease| {
            lease["item_id"]
                .as_str()
                .map(str::to_owned)
                .ok_or("active lease has no WorkItem ID")
        })
        .collect::<std::result::Result<_, _>>()?;
    Ok((serde_json::from_slice(&bytes)?, active))
}

fn plan<'a>(
    mapping: &'a Mapping,
    source: &'a Value,
    active: &BTreeSet<String>,
) -> Result<Vec<Row<'a>>> {
    let records = source["items"]
        .as_array()
        .ok_or("expected Kyberion work list-items data")?;
    let mut by_id = BTreeMap::new();
    let mut parents = BTreeSet::new();
    for record in records {
        let id = record["item_id"]
            .as_str()
            .ok_or("source WorkItem has no ID")?;
        if by_id.insert(id, record).is_some() {
            return Err("source has duplicate WorkItem IDs".into());
        }
        if let Some(parent) = record["parent_item_id"].as_str() {
            parents.insert(parent);
        }
    }
    let mut selected: Vec<_> = mapping.items.iter().collect();
    selected.sort_unstable_by_key(|item| &item.item_id);
    selected
        .into_iter()
        .map(|item| {
            let id = item.item_id.as_str();
            let reference = format!("kyberion:{}:{id}", mapping.source_instance);
            if reference.len() > 128 {
                return Err("derived CPT source reference exceeds 128 characters".into());
            }
            let mut row = Row {
                item_id: id,
                source_ref: reference,
                source_sha256: None,
                version: None,
                legacy_status: None,
                blocked_by: Vec::new(),
                artifact: &item.artifact,
                acceptance: &item.acceptance,
            };
            let Some(record) = by_id.get(id) else {
                row.blocked_by.push("missing-from-scoped-source");
                return Ok(row);
            };
            let scoped = serde_json::from_value::<Scope>(record["context"].clone())
                .is_ok_and(|scope| scope == mapping.scope)
                && record["project_id"].as_str() == Some(&mapping.scope.project_id);
            if !scoped {
                row.blocked_by.push("unverified-scope");
                return Ok(row);
            }
            row.source_sha256 = Some(sha(&serde_json::to_vec(record)?));
            row.version = record["version"].as_u64().filter(|n| *n > 0);
            row.legacy_status = record["status"].as_str();
            if row.legacy_status != Some("archived") {
                row.blocked_by.push("legacy-owner-still-active");
            }
            if row.version.is_none()
                || record["title"]
                    .as_str()
                    .is_none_or(|text| text.trim().is_empty() || text.len() > 4096)
                || !record["description"]
                    .as_str()
                    .is_some_and(|text| text.len() <= 16 * 1024)
            {
                row.blocked_by.push("invalid-source-revision");
            }
            if active.contains(id)
                || !record["lease_id"].is_null()
                || (!record["effect_ownership"].is_null()
                    && record["effect_ownership"]["state"] != "settled")
                || record["attempts"].as_array().is_some_and(|attempts| {
                    attempts
                        .iter()
                        .any(|attempt| attempt["status"] == "running")
                })
            {
                row.blocked_by.push("legacy-execution-ownership");
            }
            if parents.contains(id)
                || !record["parent_item_id"].is_null()
                || !record["context"]["mission_id"].is_null()
                || !record["context"]["task_id"].is_null()
                || ["dependencies", "depends_on"].into_iter().any(|field| {
                    !record[field].is_null() && !record[field].as_array().is_some_and(Vec::is_empty)
                })
            {
                row.blocked_by.push("linked-legacy-work");
            }
            Ok(row)
        })
        .collect()
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [action, file, rest @ ..] = args.as_slice() else {
        return Err("usage: cpt-kyberion-migrate preview <mapping.json> | apply <mapping.json> <plan-sha256>".into());
    };
    let expected = match (action.as_str(), rest) {
        ("preview", []) => None,
        ("apply", [hash]) => Some(hash),
        _ => return Err("invalid migration command".into()),
    };
    if [
        "CPT_SESSION",
        "CPT_RUN",
        "CPT_ROOT",
        "CPT_ROLE",
        "CPT_AGENT_HOME",
    ]
    .into_iter()
    .any(|name| std::env::var_os(name).is_some())
    {
        return Err("migration requires an operator process".into());
    }
    let mapping: Mapping = serde_json::from_reader(std::fs::File::open(file)?)?;
    let folder = validate(&mapping)?;
    let control = mapping
        .control
        .as_ref()
        .map(|target| target.verify(&mapping))
        .transpose()?;
    let checkout = mapping.kyberion_root.canonicalize()?;
    let configured_root = mapping.source_data_root.as_deref().unwrap_or(&checkout);
    if !configured_root.is_absolute()
        || mapping
            .source_namespace
            .as_deref()
            .is_some_and(|name| !token(name))
    {
        return Err(
            "source data root must be absolute and source namespace must be a valid identifier"
                .into(),
        );
    }
    let data_root = configured_root.canonicalize()?;
    if !data_root.is_dir() {
        return Err("source data root must be a directory".into());
    }
    let (source, active) = live_source(&mapping, &checkout, &data_root)?;
    let rows = plan(&mapping, &source, &active)?;
    let snapshot = json!({
        "schema": "cpt.kyberion-migration/1",
        "source_instance": mapping.source_instance, "source_root": checkout,
        "source_data_root": data_root, "source_namespace": mapping.source_namespace,
        "scope": mapping.scope, "compartment": mapping.compartment, "destination": folder, "control": control, "items": rows
    });
    let digest = sha(&serde_json::to_vec(&snapshot)?);
    let mut output = snapshot;
    output["plan_sha256"] = json!(digest);
    if let Some(expected) = expected {
        if expected != &digest {
            return Err("migration plan changed; review a new preview".into());
        }
        if rows.iter().any(|row| !row.blocked_by.is_empty()) {
            return Err("one or more selected WorkItems are not eligible for transfer".into());
        }
        let records: BTreeMap<_, _> = source["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|record| (record["item_id"].as_str().unwrap(), record))
            .collect();
        let mut imported = Vec::new();
        for row in &rows {
            let record = records[row.item_id];
            let title = record["title"].as_str().unwrap();
            let description = record["description"].as_str().unwrap();
            let goal = format!("{title}\n\n{description}");
            let mut command = Command::new(&mapping.cpt);
            command
                .current_dir(&folder)
                .args([
                    "work",
                    "open",
                    "--json",
                    "--goal",
                    &goal,
                    "--ref",
                    &row.source_ref,
                    "--source-sha256",
                    row.source_sha256.as_deref().unwrap(),
                    "--artifact",
                ])
                .arg(row.artifact);
            for question in row.acceptance {
                command.args(["--ask", question]);
            }
            let bytes = scoped_out(&mut command).map_err(|err| {
                format!(
                    "{}: {err}; reapplying the same verified plan reuses completed registrations",
                    row.item_id
                )
            })?;
            let receipt: Value = serde_json::from_slice(&bytes)?;
            let id = receipt["work"]
                .as_str()
                .ok_or("CPT Work receipt has no ID")?;
            let opening = receipt["opened_sha256"]
                .as_str()
                .ok_or("CPT Work receipt has no opening hash")?;
            if receipt["schema"] != "cpt.work-open/1"
                || receipt["compartment"] != mapping.compartment
                || receipt["managed_root"].as_str() != mapping.managed_root.canonicalize()?.to_str()
                || receipt["source"]["reference"] != row.source_ref
                || receipt["source"]["sha256"].as_str() != row.source_sha256.as_deref()
                || !id.strip_prefix('w').is_some_and(|suffix| {
                    !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
                })
            {
                return Err("CPT Work receipt does not correspond to the migration row".into());
            }
            if let Some(target) = &mapping.control {
                let binding = target.call("bind-work", &[&target.project, id, opening, &target.actor]).map_err(|err| {
                    format!("{} was opened as {id}; Control binding failed: {err}; reapply the same plan to resume registration", row.item_id)
                })?;
                if binding["schema"] != "cpt.project-work/1"
                    || binding["work"] != id
                    || binding["opened_sha256"] != opening
                    || binding["project"] != target.project
                    || binding["compartment"] != mapping.compartment
                    || binding["managed_root"] != receipt["managed_root"]
                {
                    return Err("Control returned an inconsistent project binding".into());
                }
            }
            imported.push(json!({
                "item_id":row.item_id,"source_ref":row.source_ref,"work":id,
                "opened_sha256":opening,"project":mapping.control.as_ref().map(|target| &target.project)
            }));
        }
        output["imported"] = json!(imported);
    }
    println!("{output}");
    Ok(())
}
