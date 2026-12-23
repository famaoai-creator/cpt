//! Shared multi-compartment resolution and alignment checks for `ext/media.toml`
//! and `ext/playground.toml`.
//!
//! Both files accept either a legacy top-level `folder` or `[compartments.<name>]`
//! slices, never both at once.

use super::{Cpt, Result, Scope, EXT};
use serde_json::Value;

/// Resolve `(compartment_name, folder)` from either legacy single-compartment settings
/// (`folder`) or multi-compartment settings (`[compartments.<name>]`).
pub(super) fn resolve_folder_named(client: &Cpt, settings: &Value, ext_name: &str, requested: Option<&str>) -> Result<(Option<String>, String)> {
    let has_folder = settings.get("folder").is_some();
    if let Some(comps_val) = settings.get("compartments") {
        if has_folder {
            return Err(format!("{ext_name}.toml may use either top-level folder or [compartments.<name>], not both").into());
        }
        let comps = comps_val.as_object().ok_or_else(|| format!("{ext_name}.toml [compartments] must be a table"))?;
        let chosen = match requested {
            Some(c) => {
                cpt_client::name::check("a compartment", c)?;
                c.to_owned()
            }
            None if comps.len() == 1 => comps.keys().next().cloned().ok_or("no compartment configured")?,
            None => {
                let cwd = std::env::current_dir()?;
                let scope = client.clone().in_dir(cwd.to_string_lossy().as_ref()).call_bounded(&["work", "scope"], "cpt.work-scope/1", 64 * 1024)?;
                let name = scope.value["compartment"].as_str().ok_or("pass --compartment <name> or run inside a compartment folder")?;
                name.to_owned()
            }
        };
        let slice = comps.get(&chosen).ok_or_else(|| {
            let mut names: Vec<&str> = comps.keys().map(String::as_str).collect();
            names.sort_unstable();
            format!("{ext_name}.toml has no [compartments.{chosen}] (configured: {})", names.join(", "))
        })?;
        return Ok((Some(chosen), Cpt::path_setting(slice, "folder")?.to_owned()));
    }
    let folder = Cpt::path_setting(settings, "folder")?.to_owned();
    if let Some(c) = requested {
        cpt_client::name::check("a compartment", c)?;
        let scope = client.clone().in_dir(&folder).call_bounded(&["work", "scope"], "cpt.work-scope/1", 64 * 1024)?;
        if !scope.held || scope.value["compartment"] != c {
            return Err(format!("{ext_name}.toml folder belongs to '{}', not '{c}'", scope.value["compartment"].as_str().unwrap_or("unknown")).into());
        }
    }
    Ok((requested.map(str::to_owned), folder))
}

pub(super) fn resolve_media_folder(client: &Cpt, media: &Value, requested: Option<&str>) -> Result<String> {
    resolve_folder_named(client, media, "media", requested).map(|(_, f)| f)
}

/// Resolve the effective `media.toml` JSON object for one compartment slice,
/// never inheriting top-level `grants` into a `[compartments.<name>]` entry.
pub(super) fn resolve_media_slice(raw: &Value, compartment: &str) -> Result<Value> {
    cpt_client::name::check("a compartment", compartment)?;
    if raw.get("folder").is_some() && raw.get("compartments").is_some() {
        return Err("media.toml may use either top-level folder or [compartments.<name>], not both".into());
    }
    let Some(comps) = raw.get("compartments").and_then(Value::as_object) else {
        return Ok(raw.clone());
    };
    let slice = comps.get(compartment).and_then(Value::as_object).ok_or_else(|| format!("media.toml has no [compartments.{compartment}]"))?;
    let mut merged = serde_json::Map::new();
    if let Some(obj) = raw.as_object() {
        for (k, v) in obj {
            if k != "compartments" && k != "grants" {
                merged.insert(k.clone(), v.clone());
            }
        }
    }
    for (k, v) in slice {
        merged.insert(k.clone(), v.clone());
    }
    Ok(Value::Object(merged))
}

/// Fail closed when both `playground.toml` and `media.toml` specify a folder for
/// the same compartment and their canonical paths disagree.
pub(super) fn check_aligned_folders(pg_slice: &Value, media: &Value, comp: &str) -> Result<()> {
    if let (Some(pg_f), Some(med_f)) = (pg_slice.get("folder").and_then(Value::as_str), media.get("folder").and_then(Value::as_str)) {
        let pg_canon = std::fs::canonicalize(pg_f).map_err(|e| format!("playground.toml [compartments.{comp}].folder {pg_f}: {e}"))?;
        let med_canon = std::fs::canonicalize(med_f).map_err(|e| format!("media.toml [compartments.{comp}].folder {med_f}: {e}"))?;
        if pg_canon != med_canon {
            return Err(
                format!("playground.toml [compartments.{comp}].folder ({}) does not match media.toml ({})", pg_canon.display(), med_canon.display()).into()
            );
        }
    }
    Ok(())
}

/// Fail closed if both `playground.toml` and `media.toml` define the resolved compartment
/// with different folders (including when `--compartment` was omitted).
pub(super) fn check_media_playground_alignment(client: &Cpt, resolved_compartment: Option<&str>, media_folder: &str) -> Result<()> {
    let Ok(pg) = client.extension_settings(EXT) else {
        return Ok(());
    };
    let pg_folder = if pg.get("compartments").is_some() {
        let comp = match resolved_compartment {
            Some(c) => c.to_owned(),
            None => {
                let scope = Scope::read(&client.clone().in_dir(media_folder))?;
                scope.compartment
            }
        };
        if pg["compartments"].get(&comp).is_some() {
            resolve_folder_named(client, &pg, EXT, Some(&comp))?.1
        } else {
            return Ok(());
        }
    } else if pg.get("folder").is_some() {
        Cpt::path_setting(&pg, "folder")?.to_owned()
    } else {
        return Ok(());
    };
    let media_canon = std::fs::canonicalize(media_folder).map_err(|e| format!("{media_folder}: {e}"))?;
    let pg_canon = std::fs::canonicalize(&pg_folder).map_err(|e| format!("{pg_folder}: {e}"))?;
    if media_canon != pg_canon {
        return Err(format!("playground.toml folder ({}) does not match media.toml folder ({})", pg_canon.display(), media_canon.display()).into());
    }
    Ok(())
}

/// Discover configured `(compartment_label, folder)` pairs from `ext/media.toml`.
pub(super) fn configured_compartments(client: &Cpt, media: &Value) -> Vec<(String, String)> {
    if let Some(comps) = media.get("compartments").and_then(Value::as_object) {
        let mut out: Vec<(String, String)> = comps.iter().filter_map(|(name, v)| Some((name.clone(), v.get("folder")?.as_str()?.to_owned()))).collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        return out;
    }
    let Some(folder) = media.get("folder").and_then(Value::as_str) else {
        return Vec::new();
    };
    let name = client
        .clone()
        .in_dir(folder)
        .call_bounded(&["work", "scope"], "cpt.work-scope/1", 64 * 1024)
        .ok()
        .and_then(|r| r.value["compartment"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "default".into());
    vec![(name, folder.to_owned())]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::abs;
    use serde_json::json;

    #[test]
    fn resolve_folder_rejects_mixed_and_missing() {
        let client = Cpt::new("/nonexistent/cpt");
        let mixed = json!({ "folder": abs("/a"), "compartments": { "a": { "folder": abs("/a") } } });
        assert!(resolve_folder_named(&client, &mixed, "media", Some("a")).is_err());
        let multi = json!({ "compartments": { "a": { "folder": abs("/tree/a") }, "b": { "folder": abs("/tree/b") } } });
        assert_eq!(resolve_folder_named(&client, &multi, "media", Some("b")).unwrap(), (Some("b".into()), abs("/tree/b")));
        assert!(resolve_folder_named(&client, &multi, "media", Some("c")).is_err());
        assert!(resolve_folder_named(&client, &multi, "media", Some("Bad")).is_err());
    }

    #[test]
    fn resolve_media_slice_isolates_grants_and_validates_names() {
        let mixed = json!({ "folder": abs("/a"), "compartments": { "a": { "folder": abs("/a") } } });
        assert!(resolve_media_slice(&mixed, "a").is_err());
        let multi = json!({
            "camera_fps": 30,
            "grants": [{"event": "leaked"}],
            "compartments": {
                "a": { "folder": abs("/tree/a"), "output": "work/a" },
                "b": { "folder": abs("/tree/b"), "output": "work/b", "grants": [{"event": "eb"}] }
            }
        });
        let a = resolve_media_slice(&multi, "a").unwrap();
        assert_eq!(a["camera_fps"], 30);
        assert_eq!(a["folder"], abs("/tree/a"));
        assert!(a.get("grants").is_none(), "top-level grants must not leak into compartment slice");
        let b = resolve_media_slice(&multi, "b").unwrap();
        assert_eq!(b["grants"][0]["event"], "eb");
        assert!(resolve_media_slice(&multi, "missing").is_err());
        assert!(resolve_media_slice(&multi, "Bad").is_err());
    }

    #[test]
    fn check_aligned_folders_detects_mismatch() {
        let tmp_a = std::env::temp_dir().join(format!("cpt-pg-align-a-{}", std::process::id()));
        let tmp_b = std::env::temp_dir().join(format!("cpt-pg-align-b-{}", std::process::id()));
        std::fs::create_dir_all(&tmp_a).unwrap();
        std::fs::create_dir_all(&tmp_b).unwrap();
        let a_str = tmp_a.to_string_lossy();
        let b_str = tmp_b.to_string_lossy();
        assert!(check_aligned_folders(&json!({"folder": a_str}), &json!({"folder": a_str}), "acme").is_ok());
        assert!(check_aligned_folders(&json!({"folder": a_str}), &json!({"folder": b_str}), "acme").is_err());
        let _ = std::fs::remove_dir_all(&tmp_a);
        let _ = std::fs::remove_dir_all(&tmp_b);
    }

    #[test]
    fn configured_compartments_sorts_multi_entries() {
        let client = Cpt::new("/nonexistent/cpt");
        let multi = json!({ "compartments": { "beta": { "folder": abs("/b") }, "alpha": { "folder": abs("/a") } } });
        assert_eq!(configured_compartments(&client, &multi), vec![("alpha".into(), abs("/a")), ("beta".into(), abs("/b"))]);
    }
}
