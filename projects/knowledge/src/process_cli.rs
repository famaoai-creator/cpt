use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io::Read;
use std::process::{Command, Stdio};

#[derive(Deserialize)]
struct Observation {
    schema: String,
    compartment: String,
    managed_root: String,
    recipe: String,
    start_seq: u64,
    cutoff_seq: u64,
    adoption: Option<Value>,
    items: Vec<Work>,
}

#[derive(Deserialize, Serialize)]
struct Work {
    work: String,
    opened_seq: u64,
    status: State,
    reworks: u32,
    handoffs: u32,
    recipe_sha256: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Open,
    Delivered,
    Accepted,
    Rejected,
}

#[derive(Default, Serialize)]
struct Metrics {
    opened: usize,
    pending: usize,
    accepted: usize,
    rejected: usize,
    first_pass_accepted: usize,
    rework_rounds: u64,
    handoffs: u64,
    decided: usize,
    first_pass_rate: Option<f64>,
}

fn measure(items: &[&Work]) -> Metrics {
    let mut result = Metrics {
        opened: items.len(),
        ..Metrics::default()
    };
    for item in items {
        result.rework_rounds += u64::from(item.reworks);
        result.handoffs += u64::from(item.handoffs);
        match item.status {
            State::Open | State::Delivered => result.pending += 1,
            State::Accepted => {
                result.accepted += 1;
                result.first_pass_accepted += usize::from(item.reworks == 0);
            }
            State::Rejected => result.rejected += 1,
        }
    }
    result.decided = result.accepted + result.rejected;
    if result.decided > 0 {
        result.first_pass_rate = Some(result.first_pass_accepted as f64 / result.decided as f64);
    }
    result
}

fn observation(cpt: &str, folder: &str, args: &[&str], recipe: &str) -> Result<Observation> {
    const MAX: u64 = 8 * 1024 * 1024;
    let mut child = Command::new(cpt)
        .current_dir(folder)
        .arg("knowledge")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .ok_or("missing observation output")?
        .take(MAX + 1)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > MAX {
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    if bytes.len() as u64 > MAX || !status.success() {
        return Err("CPT observations failed or exceeded the output limit".into());
    }
    let response: Observation = serde_json::from_slice(&bytes)?;
    if response.schema != "cpt.recipe-observations/1"
        || response.recipe != recipe
        || response.items.iter().any(|item| {
            item.opened_seq < response.start_seq || item.opened_seq >= response.cutoff_seq
        })
    {
        return Err("CPT returned observations outside the requested recipe or history".into());
    }
    Ok(response)
}

fn compare(
    cpt: &str,
    folder: &str,
    baseline: &str,
    candidate: &str,
    start: u64,
    split: u64,
    cutoff: Option<u64>,
) -> Result<Value> {
    let (old_name, old_revision) = baseline
        .rsplit_once('@')
        .ok_or("expected baseline recipe@version")?;
    let (new_name, new_revision) = candidate
        .rsplit_once('@')
        .ok_or("expected candidate recipe@version")?;
    if old_name != new_name
        || old_revision.parse::<u32>()? >= new_revision.parse::<u32>()?
        || start >= split
    {
        return Err(
            "compare increasing versions of one recipe over ordered, separate cohorts".into(),
        );
    }
    let split_text = split.to_string();
    let cutoff_text = cutoff.map(|v| v.to_string());
    let mut args = vec!["recipe-observations", candidate, &split_text];
    if let Some(cutoff) = cutoff_text.as_deref() {
        args.push(cutoff);
    }
    let advanced = observation(cpt, folder, &args, candidate)?;
    let baseline = observation(
        cpt,
        folder,
        &[
            "recipe-observations",
            baseline,
            &start.to_string(),
            &advanced.cutoff_seq.to_string(),
        ],
        baseline,
    )?;
    if baseline.compartment != advanced.compartment
        || baseline.managed_root != advanced.managed_root
        || baseline.start_seq != start
        || advanced.start_seq != split
        || baseline.cutoff_seq != advanced.cutoff_seq
    {
        return Err("comparison observations did not share their scope and audit cutoff".into());
    }
    let old_rows: Vec<_> = baseline
        .items
        .iter()
        .filter(|item| item.opened_seq < split)
        .collect();
    let new_rows: Vec<_> = advanced.items.iter().collect();
    let definitions: BTreeSet<_> = new_rows
        .iter()
        .map(|item| item.recipe_sha256.as_deref())
        .collect();
    let old_definitions: BTreeSet<_> = old_rows
        .iter()
        .map(|item| item.recipe_sha256.as_deref())
        .collect();
    let candidate_sha = match definitions.iter().copied().collect::<Vec<_>>().as_slice() {
        [Some(hash)] => Some(*hash),
        _ => None,
    };
    let old_hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&old_rows)?));
    let new_hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&new_rows)?));
    let old = measure(&old_rows);
    let new = measure(&new_rows);
    let delta = old
        .first_pass_rate
        .zip(new.first_pass_rate)
        .map(|(prev, next)| 100.0 * (next - prev));
    Ok(json!({
        "schema": "cpt.recipe-comparison/1", "compartment": advanced.compartment, "managed_root": advanced.managed_root,
        "baseline_cohort_sha256": old_hash, "candidate_cohort_sha256": new_hash,
        "baseline": baseline.recipe, "candidate": advanced.recipe, "start_seq": start,
        "split_seq": split, "cutoff_seq": advanced.cutoff_seq,
        "baseline_metrics": old, "candidate_metrics": new, "first_pass_change_points": delta,
        "candidate_recipe_sha256": candidate_sha, "baseline_definition_count": old_definitions.len(),
        "candidate_definition_count": definitions.len(),
        "adoption_review_ready": candidate_sha.is_some() && old.decided > 0 && new.decided > 0,
    }))
}

pub(super) fn run(cpt: &str, folder: &str, action: &str, rest: &[String]) -> Result<()> {
    let client = cpt_client::Cpt::new(cpt).in_dir(folder);
    let load = |scope: &str, digest: &str| -> Result<Value> {
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return Err("expected a lowercase comparison SHA-256".into());
        }
        let saved = client
            .store("knowledge", scope)
            .tree_local()
            .get(&format!("comparison:{digest}"))?
            .value
            .ok_or("comparison not found in this tree and compartment")?;
        if saved["schema"] != "cpt.recipe-comparison/1"
            || saved["compartment"] != scope
            || format!("{:x}", Sha256::digest(serde_json::to_vec(&saved)?)) != digest
        {
            return Err("stored comparison is inconsistent".into());
        }
        Ok(saved)
    };
    match (action, rest) {
        ("compare" | "compare-save", [baseline, candidate, start, split]) => {
            let report = compare(cpt, folder, baseline, candidate, start.parse()?, split.parse()?, None)?;
            if action == "compare-save" {
                let scope = report["compartment"].as_str().ok_or("comparison is missing a compartment")?;
                let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&report)?));
                let store = client.store("knowledge", scope).tree_local();
                if store.cas(&format!("comparison:{digest}"), &report, 0)?.is_none()
                    && load(scope, &digest)? != report
                {
                    return Err("the existing comparison differs from the computed report".into());
                }
                println!("{}", json!({"schema":"cpt.saved-comparison/1","sha256":digest,"compartment":scope,"comparison":report}));
            } else {
                println!("{report}");
            }
        }
        ("comparison", [scope, digest]) => println!("{}", load(scope, digest)?),
        ("adopt", [_]) | ("adopt-saved", [_, _]) => {
            let expected: Value = match rest {
                [path] => serde_json::from_reader(std::fs::File::open(path)?.take(1024 * 1024))?,
                [scope, digest] => load(scope, digest)?,
                _ => unreachable!(),
            };
            let text = |key: &str| expected[key].as_str().ok_or("comparison is missing a required field");
            let number = |key: &str| expected[key].as_u64().ok_or("comparison is missing a sequence");
            let cutoff = number("cutoff_seq")?;
            let recomputed = compare(cpt, folder, text("baseline")?, text("candidate")?, number("start_seq")?, number("split_seq")?, Some(cutoff))?;
            if expected != recomputed || recomputed["adoption_review_ready"] != true {
                return Err("comparison changed or lacks decided work and a pinned candidate definition".into());
            }
            let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&recomputed)?));
            let status = Command::new(cpt).current_dir(folder).args(["knowledge", "adopt-recipe", text("candidate")?,
                text("candidate_recipe_sha256")?, &digest, &cutoff.to_string()]).status()?;
            if !status.success() {
                return Err("CPT did not record the recipe adoption".into());
            }
        }
        ("measure", [recipe]) => {
            let source = observation(cpt, folder, &["measure-recipe", recipe], recipe)?;
            let adoption = source.adoption.as_ref().ok_or("missing recipe adoption")?;
            let hash = adoption["recipe_sha256"].as_str().ok_or("missing adopted definition hash")?;
            let matching: Vec<_> = source.items.iter().filter(|item| item.recipe_sha256.as_deref() == Some(hash)).collect();
            println!("{}", json!({
                "schema":"cpt.recipe-followup/1", "compartment":source.compartment, "recipe":recipe,
                "adoption":adoption, "start_seq":source.start_seq, "cutoff_seq":source.cutoff_seq,
                "metrics":measure(&matching), "excluded_unmatched_definition":source.items.len() - matching.len(),
            }));
        }
        _ => return Err("expected compare <baseline@version> <candidate@version> <start-seq> <split-seq>, adopt <comparison.json>, or measure <recipe@version>".into()),
    }
    Ok(())
}
