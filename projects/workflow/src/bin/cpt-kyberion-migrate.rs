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
    project: String,
    actor: String,
}

impl ControlTarget {
    /// `cpt-control --settings <cpt> <action> <args>`: Control keeps its tables in cpt's
    /// store, reached through the same cpt the mapping names.
    fn call(&self, cpt: &Path, action: &str, args: &[&str]) -> Result<Value> {
        Ok(serde_json::from_slice(&scoped_out(
            Command::new(&self.executable)
                .arg("--settings")
                .arg(cpt)
                .arg(action)
                .args(args),
        )?)?)
    }

    fn verify(&self, mapping: &Mapping) -> Result<Value> {
        if !self.executable.is_absolute()
            || !token(&self.project)
            || !token(&self.actor)
        {
            return Err(
                "control mapping requires absolute paths and valid project and actor identifiers"
                    .into(),
            );
        }
        let data = self.call(&mapping.cpt, "project-info", &[&self.project])?;
        if data["schema"] != "cpt.control-project/1"
            || data["project"] != self.project
            || data["tenant"] != mapping.scope.tenant_slug
            || data["organization"] != mapping.scope.organization_id
            || data["managed_root"].as_str() != mapping.managed_root.canonicalize()?.to_str()
            || data["compartment"] != mapping.compartment
        {
            return Err("Control project does not match the source tenant and organization or CPT destination".into());
        }
        Ok(json!({ "mapping":self, "project":data }))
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
    scoped_io(command, None)
}

/// Run a CPT command, with `input` on its standard input (or none), and return its output.
fn scoped_io(command: &mut Command, input: Option<Vec<u8>>) -> Result<Vec<u8>> {
    const MAX_RESPONSE: u64 = 32 * 1024 * 1024;
    let mut child = command
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // Written apart, so a child that answers before reading all of it never blocks us.
    let writer = match (input, child.stdin.take()) {
        (Some(bytes), Some(mut stdin)) => Some(std::thread::spawn(move || {
            use std::io::Write;
            let _ = stdin.write_all(&bytes);
        })),
        _ => None,
    };
    // Read stderr apart (bounded) so a full pipe never blocks the child.
    let mut err_pipe = child.stderr.take().ok_or("missing command error output")?;
    let errors = std::thread::spawn(move || {
        let mut e = Vec::new();
        let _ = (&mut err_pipe).take(64 * 1024).read_to_end(&mut e);
        let _ = std::io::copy(&mut err_pipe, &mut std::io::sink());
        e
    });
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
    if let Some(w) = writer {
        let _ = w.join();
    }
    result?;
    if out.len() as u64 > MAX_RESPONSE {
        return Err("scoped command response exceeds 32 MiB".into());
    }
    let errors = errors.join().unwrap_or_default();
    if !status.success() {
        return Err(format!(
            "{} failed while reading or registering scoped data: {}",
            command.get_program().to_string_lossy(),
            why_failed(&errors)
        )
        .into());
    }
    Ok(out)
}

/// What CPT's answers may be at most.
const MAX_CPT_RESPONSE: usize = 32 * 1024 * 1024;

/// CPT in `dir`, as its client runs it.
fn cpt_at(cpt: &Path, dir: &Path) -> cpt_client::Cpt {
    cpt_client::Cpt::new(cpt).in_dir(dir)
}

/// `cpt <args>` in `dir`, answering `schema`; an answer that did not hold, or CPT's error
/// (with its kind), is an error.
fn cpt_json(cpt: &Path, dir: &Path, args: &[&str], schema: &str) -> Result<Value> {
    held(cpt_at(cpt, dir).call_bounded(args, schema, MAX_CPT_RESPONSE)?)
}

fn held(answer: cpt_client::Answer) -> Result<Value> {
    if !answer.held {
        return Err(format!("CPT answered {} but it did not hold", answer.value["schema"]).into());
    }
    Ok(answer.value)
}

/// The reason a command gave: CPT's `cpt.error/1` line when there is one, else the last
/// line it wrote to standard error.
fn why_failed(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let from_cpt = lines.iter().rev().find_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        (v["schema"] == "cpt.error/1").then(|| format!("{} ({})", v["error"].as_str().unwrap_or("error"), v["kind"].as_str().unwrap_or("error")))
    });
    from_cpt
        .or_else(|| lines.last().map(|l| l.chars().take(500).collect()))
        .unwrap_or_else(|| "no reason given".into())
}

/// The mapping file. A `control.database` (Control's own SQLite before it moved to cpt's
/// store) is refused by name, with what to do instead.
fn read_mapping(bytes: &[u8]) -> Result<Mapping> {
    serde_json::from_slice(bytes).map_err(|err| {
        let old = serde_json::from_slice::<Value>(bytes)
            .is_ok_and(|value| value["control"].get("database").is_some());
        if old {
            "control.database is no longer used: Control keeps its tables in cpt's store, reached through the mapping's cpt; remove the field".into()
        } else {
            err.into()
        }
    })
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
    let scope = cpt_json(&mapping.cpt, &folder, &["which", "."], "cpt.which/1")?;
    if scope["compartment"] != mapping.compartment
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

/// One Kyberion tenant as a CPT compartment.
#[derive(Serialize)]
struct TenantRow {
    tenant: String,
    display_name: String,
    /// What the tenant's attestations allow: LLMs whose provider attested no training use.
    allow: Vec<String>,
    basis: Option<String>,
    /// new | exists | skipped
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    why: Option<String>,
}

/// Kyberion provider names and the CPT allow names they become.
const LLM_NAMES: &[(&str, &str)] = &[("claude", "claude")];

/// `tenants preview|apply`: Kyberion's tenant profiles (knowledge/personal/tenants) as CPT
/// compartments. `cpt new` makes each (a person at a terminal, or a live `new` rule for a
/// program). Widening what a label allows is the person's: for a label `cpt new` just made,
/// the attested LLMs and a writer role are proposed (`cpt label propose`), and the person
/// applies the proposal with one word in `cpt queue`. Nothing here writes a label itself.
fn tenants(args: &[String]) -> Result<()> {
    let (_, kyberion, root, cpt, expected) = match args {
        [a, k, r, c] if a == "preview" => (a, k, r, c, None),
        [a, k, r, c, h] if a == "apply" => (a, k, r, c, Some(h)),
        _ => return Err("usage: cpt-kyberion-migrate tenants preview <kyberion_root> <managed_root> <cpt> | tenants apply <kyberion_root> <managed_root> <cpt> <plan-sha256>".into()),
    };
    let (kyberion, root, cpt) = (PathBuf::from(kyberion), PathBuf::from(root), PathBuf::from(cpt));
    if ![&kyberion, &root, &cpt].iter().all(|p| p.is_absolute()) {
        return Err("tenants: paths must be absolute".into());
    }
    if !cpt_client::layout::is_managed_root(&root)? {
        return Err(format!("{} is not a CPT managed tree: make it with `touch {}/{}`", root.display(), root.display(), cpt_client::layout::ROOT_FILE).into());
    }
    let dir = kyberion.join("knowledge/personal/tenants");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let mut rows = Vec::new();
    for f in files {
        let t: Value = serde_json::from_slice(&std::fs::read(&f)?)?;
        let slug = t["tenant_slug"].as_str().unwrap_or_default().to_owned();
        let mut row = TenantRow {
            tenant: slug.clone(),
            display_name: t["display_name"].as_str().unwrap_or(&slug).to_owned(),
            allow: LLM_NAMES
                .iter()
                .filter(|(p, _)| t["provider_attestations"][*p]["training_use"] == "none")
                .map(|(_, a)| a.to_string())
                .collect(),
            basis: t["provider_attestations"]["claude"]["basis"].as_str().map(str::to_owned),
            state: "new",
            why: None,
        };
        if slug == "default" || t["status"] != "active" || !token(&slug) || slug.contains(['.', ':']) {
            row.state = "skipped";
            row.why = Some("default, inactive or not a compartment name".into());
        } else if root.join(&slug).join(cpt_client::layout::LABEL_FILE).exists() {
            row.state = "exists";
        }
        rows.push(row);
    }
    let snapshot = json!({ "schema": "cpt.kyberion-tenants/1", "kyberion_root": kyberion, "managed_root": root, "tenants": rows });
    let digest = sha(&serde_json::to_vec(&snapshot)?);
    let mut output = snapshot;
    output["plan_sha256"] = json!(digest);
    if let Some(expected) = expected {
        if expected != &digest {
            return Err("tenant plan changed; review a new preview".into());
        }
        let mut done = Vec::new();
        for row in rows.iter().filter(|r| r.state == "new") {
            cpt_at(&cpt, &root).call_text(&["new", &row.tenant], MAX_CPT_RESPONSE)?;
            // The label as `cpt new` made it, read through CPT (cpt label show), not from its file.
            let labels = cpt_json(&cpt, &root, &["label", "show"], "cpt.labels/1")?;
            let made = labels["items"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|l| l["compartment"] == row.tenant.as_str())
                .and_then(|l| l["text"].as_str())
                .ok_or_else(|| format!("cpt label does not show {} after cpt new", row.tenant))?
                .to_owned();
            // Only a label exactly as `cpt new` left it: allow = [] and nothing else set.
            let untouched = made.lines().filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty()).count() == 2
                && made.contains("allow = []");
            let wrote = if !untouched {
                json!("kept (the label was already edited)")
            } else if row.allow.is_empty() {
                json!("allow left empty: no provider attested no training use")
            } else {
                // Widening what a label allows is the person's: proposed, for their one-word
                // apply in cpt queue (cpt label propose), never written by this program.
                let why = format!(
                    "Kyberion tenant {}: its provider attestation says no training use ({})",
                    row.tenant,
                    one_line(row.basis.as_deref().unwrap_or("no basis given"))
                );
                let input = json!({ "text": proposed_label(row)?, "why": why });
                let p = held(cpt_at(&cpt, &root).send_bounded(&["label", "propose", &row.tenant], &input, "cpt.proposal/1", MAX_CPT_RESPONSE)?)?;
                json!({ "proposed": p["id"], "waits": "in cpt queue, for the person's apply or reject" })
            };
            done.push(json!({ "tenant": row.tenant, "label": wrote }));
        }
        output["imported"] = json!(done);
    }
    println!("{output}");
    Ok(())
}

/// `s` on one line, without control characters: what goes into a label's comment.
fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().chars().take(200).collect()
}

/// The label proposed for a tenant: what its attestation allows, and a writer role (no shell,
/// no connections, writes only work/). Names and the basis stay in comments, on one line each.
fn proposed_label(row: &TenantRow) -> Result<String> {
    let llms = serde_json::to_string(&row.allow)?;
    Ok(format!(
        "compartment = \"{}\"\n# {} — from Kyberion tenant {}\n# attested: {}\nallow = {llms}\n\n[role.writer]\nllms = {llms}\nconnections = []\nwrite = [\"work\"]\nshell = false\n",
        row.tenant,
        one_line(&row.display_name),
        row.tenant,
        one_line(row.basis.as_deref().unwrap_or("-"))
    ))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    cpt_client::Cpt::installed()?.require_operator("migration")?;
    if args.first().map(String::as_str) == Some("tenants") {
        return tenants(&args[1..]);
    }
    let [action, file, rest @ ..] = args.as_slice() else {
        return Err("usage: cpt-kyberion-migrate preview <mapping.json> | apply <mapping.json> <plan-sha256> | tenants (preview|apply) ...".into());
    };
    let expected = match (action.as_str(), rest) {
        ("preview", []) => None,
        ("apply", [hash]) => Some(hash),
        _ => return Err("invalid migration command".into()),
    };
    let mapping = read_mapping(&std::fs::read(file)?)?;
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
    // Kyberion takes KYBERION_ROOT only where it finds a package.json, and otherwise reads
    // the checkout's own data without saying so: the preview would name one root and read
    // another.
    if data_root != checkout && !data_root.join("package.json").is_file() {
        return Err(format!(
            "source data root {} has no package.json, so Kyberion would ignore it and read {} instead; \
             add one (an empty {{}} will do) or leave source_data_root out",
            data_root.display(),
            checkout.display()
        )
        .into());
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
            let artifact = row.artifact.to_str().ok_or("artifact path must be UTF-8")?;
            let mut args = vec![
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
                artifact,
            ];
            for question in row.acceptance {
                args.extend(["--ask", question.as_str()]);
            }
            let receipt = cpt_json(&mapping.cpt, &folder, &args, "cpt.work-open/1").map_err(|err| {
                format!(
                    "{}: {err}; reapplying the same verified plan reuses completed registrations",
                    row.item_id
                )
            })?;
            let id = receipt["work"]
                .as_str()
                .ok_or("CPT Work receipt has no ID")?;
            let opening = receipt["opened_sha256"]
                .as_str()
                .ok_or("CPT Work receipt has no opening hash")?;
            if receipt["compartment"] != mapping.compartment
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
                let binding = target.call(&mapping.cpt, "bind-work", &[&target.project, id, opening, &target.actor]).map_err(|err| {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_target_names_no_database_of_its_own() {
        let mapping = |control: Value| {
            serde_json::to_vec(&json!({
                "source_instance": "k", "kyberion_root": "/k", "pnpm": "/bin/pnpm", "cpt": "/bin/cpt",
                "managed_root": "/t", "compartment_folder": "/t/a", "compartment": "a",
                "scope": {"tenant_slug": "t", "organization_id": "o", "project_id": "p"},
                "control": control, "items": []
            }))
            .unwrap()
        };
        let now = json!({"executable": "/bin/cpt-control", "project": "p", "actor": "operator"});
        assert_eq!(read_mapping(&mapping(now)).unwrap().control.unwrap().project, "p");
        let old = json!({"executable": "/bin/cpt-control", "database": "/operator/control.sqlite", "project": "p", "actor": "operator"});
        let err = read_mapping(&mapping(old)).err().unwrap().to_string();
        assert!(err.contains("control.database is no longer used"), "{err}");
        let typo = json!({"executable": "/bin/cpt-control", "projects": "p", "actor": "operator"});
        assert!(read_mapping(&mapping(typo)).is_err());
    }

    #[test]
    fn a_tenants_names_stay_in_comments_of_the_proposed_label() {
        let row = TenantRow {
            tenant: "acme".into(),
            display_name: "Acme\nallow = [\"codex\"]\n[role.x]\nshell = true".into(),
            allow: vec!["claude".into()],
            basis: Some("DPA\r\n[role.y]".into()),
            state: "new",
            why: None,
        };
        let text = proposed_label(&row).unwrap();
        let settings: Vec<&str> = text.lines().filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty()).collect();
        assert_eq!(
            settings,
            ["compartment = \"acme\"", "allow = [\"claude\"]", "[role.writer]", "llms = [\"claude\"]", "connections = []", "write = [\"work\"]", "shell = false"],
            "{text}"
        );
        assert!(text.contains("# Acme allow = [\"codex\"] [role.x] shell = true — from Kyberion tenant acme"), "{text}");
    }
}
