//! Operator-side review evidence. Each lookup uses the current Work, artifact and checker revision.
use super::{checker, json, sql, st, Cpt, Criterion, Db, Digest, Path, Result, Sha256, Value, Work, EXT};

pub(super) fn report(cpt: &Cpt, db: &dyn Db, work: &Work, name: &str, execute: bool) -> Result<Value> {
    let settings = cpt.client().extension_settings(EXT)?;
    let spec: checker::Spec = serde_json::from_value(settings["checks"].get(name).ok_or("unknown artifact check: see [checks] in ext/workflow.toml")?.clone())?;
    let Some(Criterion::Artifact(path)) = work.criteria.get(spec.criterion) else {
        return Err("the configured criterion does not name a Work artifact".into());
    };
    let location = cpt.output(&["which", "."], "cpt.which/1")?;
    let root = location["root"].as_str().map(Path::new).filter(|p| p.is_absolute()).ok_or("missing managed tree root")?;
    if location["compartment"] != work.compartment || location["label_dir"] != json!(cpt.compartment) || !cpt.compartment.starts_with(root) {
        return Err("Work scope differs from the managed compartment".into());
    }
    let mut result = json!({
        "schema":"cpt.workflow-check/1", "work":work.id, "revision":work.reworks,
        "opened_sha256":work.opened_sha256, "compartment":work.compartment, "check":name,
        "criterion":spec.criterion, "human":spec.human, "status":"incomplete",
        "findings":[], "next_action":"Run check for the current artifact and checker definition."
    });
    for file in [&spec.program, &spec.definition].into_iter().chain(&spec.dependencies) {
        if !file.is_absolute() || file.starts_with(root) {
            return Err("checker files must be installed at trusted absolute paths outside managed trees".into());
        }
        match cpt_client::layout::ruled_by_cpt(file) {
            Ok(false) => {}
            Ok(true) => return Err("checker files must be outside CPT-managed folders".into()),
            Err(_) => {
                result["next_action"] = json!("Restore the configured checker program, definition and dependencies, then run check.");
                return Ok(result);
            }
        }
    }
    if !path.starts_with(&cpt.compartment) || path.canonicalize().ok().as_ref() != Some(path) {
        result["next_action"] = json!("Restore the Work artifact at its declared path, then run check.");
        return Ok(result);
    }
    let artifact_location = cpt.output(&["which", path.to_str().ok_or("artifact path is not UTF-8")?], "cpt.which/1")?;
    if artifact_location["label_dir"] != json!(cpt.compartment) || artifact_location["compartment"] != work.compartment {
        return Err("artifact belongs to a different compartment".into());
    }
    let hashes = cpt.fingerprints(work)?;
    let Some(Some(hash)) = hashes.get(&spec.criterion) else {
        result["next_action"] = json!("Restore the Work artifact, then run check.");
        return Ok(result);
    };
    result["artifact_sha256"] = json!(hash);
    let identity = match checker::identity(&spec) {
        Ok(id) => id,
        Err(_) => {
            result["next_action"] = json!("Check the configured program and definition files, then rerun check.");
            return Ok(result);
        }
    };
    result["checker_sha256"] = json!(identity);
    let binding = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(
            &cpt.compartment,
            &work.compartment,
            &work.id,
            &work.opened_sha256,
            work.reworks,
            name,
            spec.criterion,
            hash,
            &identity,
        ))?)
    );
    if !execute {
        if let Some(row) = db.query(sql("SELECT result FROM artifact_checks WHERE binding=?1"), &[json!(binding)])?.first() {
            return Ok(serde_json::from_str(row["result"].as_str().ok_or("invalid stored checker result")?)?);
        }
        return Ok(result);
    }
    match checker::run(&spec, path, hash) {
        Ok((checked, findings)) if checked == identity => {
            let passed = findings.as_array().ok_or("invalid checker findings")?.is_empty();
            result["status"] = json!(if passed { "passed" } else { "findings" });
            result["next_action"] =
                json!(if passed { "Review the human question before accepting the Work." } else { "Correct the reported rules and lines, then rerun check." });
            result["findings"] = findings;
        }
        Ok(_) => result["next_action"] = json!("The checker inputs changed. Rerun check with the current definition."),
        Err(error) => {
            // Only display known diagnostic categories. A checker's prose can include artifact text.
            result["next_action"] = json!(match error.to_string().as_str() {
                "checker timed out" => "The checker exceeded 10 seconds. Check its runtime and rerun check.",
                "checker output exceeds the size limit" | "checker returned too many findings" =>
                    "Reduce the checker report to at most 128 findings and 1 MiB, then rerun check.",
                "checker returned an invalid report" => "Check the configured schema and the checker exit code, then rerun check.",
                "checker input exceeds the size limit" => "Check the input size limits, then rerun check.",
                _ => "Check the checker installation, definition and input, then rerun check.",
            });
        }
    }
    let current = cpt.work(&work.id)?;
    if current.opened_sha256 != work.opened_sha256
        || current.reworks != work.reworks
        || cpt.fingerprints(&current)?.get(&spec.criterion) != Some(&Some(hash.clone()))
    {
        return Err("Work or artifact changed during checking; rerun check".into());
    }
    let tx = db.tx(&[st(
        "INSERT INTO artifact_checks (binding,result) VALUES (?1,?2) ON CONFLICT (binding) DO UPDATE SET result=excluded.result",
        vec![json!(binding), json!(result.to_string())],
    )])?;
    if !tx.committed {
        return Err("check result could not be recorded; rerun check".into());
    }
    Ok(result)
}
