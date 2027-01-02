use crate::*;

/// `cpt llms ...`.
pub(crate) fn llms_cmd(a: &[&str], cwd: &Path, env_session: Option<&str>) -> Result<ExitCode, CptError> {
    match a {
        ["llms", "--compartment", id, rest @ ..] => {
            operator_program("cpt llms --compartment", env_session)?;
            let apply = match rest {
                [] => None,
                ["--apply", hash] => Some(cpt_client::sha256_pin(hash).ok_or_else(|| CptError::usage("--apply takes the plan SHA-256 (64 hex digits)"))?),
                _ => return Err(usage_of(a)),
            };
            let root = root_of(None, cwd)?;
            let (before, was) = cpt::label::edit_preview(&root, id, None, &[])?;
            let label = cpt::label::Label::parse(&before.text)?;
            let home = cpt_client::env::home().ok_or("HOME is not set")?;
            let config = config_folder()?;
            let connections = cpt::connect::Connections::load(&config)?;
            let plan = cpt::detect::discover_for(&home, &label, &connections, Some(&config));
            let hash = cpt::audit::sha256_hex(json!([id, was, plan.add]).to_string().as_bytes());
            let mut changed = false;
            if let Some(expected) = apply.as_deref() {
                if expected != hash {
                    return Err(CptError::refused(format!("label or eligible LLMs changed: repeat cpt llms --compartment {id}")));
                }
                if !plan.add.is_empty() {
                    let fragment = toml::to_string(&json!({"allow":plan.add})).map_err(|e| format!("LLM adoption: {e}"))?;
                    let preview = cpt::merge::edit(&before.text, Some(&fragment), &[])?;
                    let (by, widen) = label_authority(&root, id, &preview.text, env_session)?;
                    let r = cpt::label::edit(&root, id, Some(&fragment), &[], Some(&was), &|n| connections.kind(n).is_some(), &by, widen, None)?;
                    changed = r["changed"] == true;
                }
            }
            print_json(
                "cpt.llm-adoption/1",
                &json!({"compartment":id,"policy":label.llms,"add":plan.add,
                "skipped":plan.skipped,"plan_sha256":hash,"changed":changed,"applied":apply.is_some()}),
            );
            Ok(ExitCode::SUCCESS)
        }
        ["llms"] => {
            let home = cpt_client::env::home().ok_or("HOME is not set")?;
            let config = config_folder()?;
            let defined = cpt::connect::Connections::load(&config)?;
            let inventory = cpt::adapter::inventory(Some(&config));
            for error in &inventory.errors {
                cpt::diag::Diag::new("cpt llms").warn("llms.adapter", error);
            }
            let found = cpt::detect::Detection::new(&inventory).detect(&home);
            let mut missing = String::new();
            let rows: Vec<_> = found
                .iter()
                .map(|f| {
                    let known = f.allow_name.as_deref().is_some_and(|n| defined.kind(n).is_some());
                    if let (false, Some(c)) = (known, &f.connection) {
                        missing.push_str(c);
                        missing.push('\n');
                    }
                    let has_adapter = cpt::adapter::by_name(&f.name).is_some();
                    let generation: Vec<_> =
                        ["image", "video"].into_iter().filter(|kind| cpt::adapter::by_name(&f.name).is_some_and(|a| a.media_job(kind).is_some())).collect();
                    if !f.advertised_generation.is_empty() {
                        json!({ "found": f, "defined_in_connections": known, "generation": f.advertised_generation, "generation_source": "model-list" })
                    } else if has_adapter {
                        json!({ "found": f, "defined_in_connections": known, "generation": generation, "generation_source": "adapter" })
                    } else {
                        json!({ "found": f, "defined_in_connections": known, "generation": generation })
                    }
                })
                .collect();
            print_json("cpt.llms/1", &json!(rows));
            if !missing.is_empty() {
                super::connectors::missing_note(&config, &missing);
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(usage_of(a)),
    }
}
