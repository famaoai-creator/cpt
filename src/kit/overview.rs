//! Compact setup diagnostics. Never serialize a request, path, parser error or definition name.
use super::*;
use crate::ext::uses::Inspection;
use crate::intake::Compartment;

const LIMIT: usize = 128;

pub fn overview(root: &Path, config: &Path, state: &Path, c: &Compartment, accepted: bool) -> Result<Value, String> {
    collect(root, config, state, c, accepted, false)
}

pub(crate) fn scoped(root: &Path, config: &Path, state: &Path, c: &Compartment, accepted: bool) -> Result<Value, String> {
    collect(root, config, state, c, accepted, true)
}

fn collect(root: &Path, config: &Path, state: &Path, c: &Compartment, accepted: bool, scoped: bool) -> Result<Value, String> {
    let mut inspection = Inspection::new(Some(state));
    let mut kits = Vec::new();
    let mut has_unadopted = false;
    let dir = config.join(DIR);
    if (!scoped || accepted) && dir.try_exists().map_err(|_| "cannot inspect kit directory")? {
        if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            return Err("invalid kit directory".into());
        }
        let entries: Vec<_> = fs::read_dir(dir).map_err(|_| "cannot list kits")?.take(LIMIT + 1).collect();
        if entries.len() > LIMIT {
            return Err("too many kit entries for overview".into());
        }
        for entry in entries {
            let entry = entry.map_err(|_| "cannot inspect kit entry")?;
            let Some(name) = entry.file_name().to_str().filter(|n| crate::process::name_ok(n)).map(str::to_owned) else { continue };
            if !entry.file_type().is_ok_and(|m| m.is_dir()) || !fs::symlink_metadata(entry.path().join("kit.toml")).is_ok_and(|m| m.is_file()) {
                continue;
            }
            match row(root, config, &mut inspection, c, &name, accepted, scoped) {
                Ok(Some(v)) => kits.push(v),
                Ok(None) => {
                    if scoped && accepted {
                        has_unadopted = true;
                    }
                }
                Err(_) if scoped => (),
                Err(_) => kits.push(json!({"kit":name,"next":"inspect"})),
            }
        }
    }
    kits.sort_by(|a, b| a["kit"].as_str().cmp(&b["kit"].as_str()));
    let mut out = json!({"schema":"cpt.kit-overview/1","compartment":c.id,"extensions_accepted":accepted,"kits":kits});
    if scoped && accepted {
        out["has_unadopted_kits"] = json!(has_unadopted);
    }
    Ok(out)
}

/// Inspect only the requested installation during the locked handoff.
pub(crate) fn configured(root: &Path, config: &Path, state: &Path, c: &Compartment, name: &str, version: u32) -> Result<bool, String> {
    let home = installed_dir(config, name);
    if !fs::symlink_metadata(config.join(DIR)).is_ok_and(|m| m.is_dir())
        || !fs::symlink_metadata(&home).is_ok_and(|m| m.is_dir())
        || !fs::symlink_metadata(home.join("kit.toml")).is_ok_and(|m| m.is_file())
    {
        return Ok(false);
    }
    Ok(row(root, config, &mut Inspection::new(Some(state)), c, name, true, false)?.is_some_and(|v| v["version"] == version && v["next"] == "configured"))
}

fn row(
    root: &Path,
    config: &Path,
    inspection: &mut Inspection<'_>,
    c: &Compartment,
    name: &str,
    accepted: bool,
    scoped: bool,
) -> Result<Option<Value>, String> {
    let st = status_with(root, config, inspection, name, Some(c))?;
    if st["kit"] != name {
        return Err("wrong kit name".into());
    }
    let request = st["requests"].as_array().and_then(|rs| rs.iter().find(|r| r["request"].is_null()));
    let text = request.and_then(|r| r["text"].as_str()).unwrap_or_default();
    let label: toml::Table = toml::from_str(text).map_err(|_| "invalid request")?;
    let recipes = label.get("recipe").and_then(toml::Value::as_table);
    if scoped && !(request.is_some_and(|r| r["adopted"] == true) && recipes.is_some_and(|rs| rs.keys().any(|k| c.label.recipe.contains_key(k)))) {
        return Ok(None);
    }
    let mut conflicts = std::collections::BTreeSet::new();
    if let Some(rs) = recipes {
        for source in rs.values().filter_map(|r| r.get("on")?.as_array()).flatten().filter_map(toml::Value::as_str) {
            if crate::name::ok(source) && c.label.recipe.iter().any(|(n, r)| !rs.contains_key(n) && r.on.iter().any(|s| s == source)) {
                conflicts.insert(source);
            }
        }
    }
    let label_conflict = request.is_some_and(|r| r["adopted"] != true) && {
        let current = crate::label::read_text(&c.dir).map_err(|_| "cannot inspect label")?;
        !crate::merge::edit(&current, Some(text), &[])?.conflicts.is_empty()
    };
    let next = if !accepted {
        "extensions"
    } else if label_conflict || !conflicts.is_empty() {
        "conflict"
    } else if st["all_adopted"] != true {
        "adopt"
    } else if st["requires_satisfied"] != true {
        "define"
    } else if st["ready"] != true {
        "uses"
    } else {
        "configured"
    };
    Ok(Some(
        json!({"kit":name,"version":st["version"],"all_adopted":st["all_adopted"],"missing_required":st["missing_required"],"conflicting_sources":conflicts,"next":next}),
    ))
}
