//! `cpt-kit-index-folder`: a sample worker of cpt's kit indexes, a program that speaks
//! `cpt.kit-index/1` (schemas/cpt.kit-index-1.schema.json), outside the core. A plain folder
//! is the index, laid out as `kits/<name>/<version>/`, each version folder an artifact (the
//! kit's files and their `manifest.json`, cpt.kit-bundle/1). Install it:
//! `cargo install --path adapters/kit-index-folder`, and declare it in
//! `<config>/kit-indexes.toml`:
//!
//! ```toml
//! [index.company]
//! command = ["/Users/me/.cargo/bin/cpt-kit-index-folder"]
//! sha256 = "<its sha256>"
//! env = { CPT_INDEX_DIR = "/Volumes/shared/kits" }
//! ```
//!
//! cpt runs it once per call with a cleared environment and the request file as its last
//! argument; it answers one JSON object on stdout (`ok`, or `ok: false` and `error`).
//! * `CPT_INDEX_DIR`: the absolute folder that is the index.
//!
//! It only carries bytes: it decides nothing.

use cpt_client::files;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const SCHEMA: &str = "cpt.kit-index/1";

fn main() {
    let answer = match run() {
        Ok(extra) => {
            let mut a = json!({ "schema": SCHEMA, "ok": true });
            if let Some((k, v)) = extra {
                a[k] = v;
            }
            a
        }
        Err(e) => json!({ "schema": SCHEMA, "ok": false, "error": e }),
    };
    println!("{answer}");
}

/// The most a request file holds: a few names and paths.
const MAX_REQUEST: u64 = 1 << 20;
/// The most a kit's manifest holds.
const MAX_MANIFEST: u64 = 64 << 20;

/// One plain path piece (`meeting-minutes`): no separators, not `..`.
fn piece(s: &str) -> Result<&str, String> {
    match files::plain_relative(s) {
        Ok(p) if p.components().count() == 1 => Ok(s),
        _ => Err(format!("{s:?} is not one plain path piece")),
    }
}

fn sha256(bytes: &[u8]) -> String {
    cpt_client::sha256_hex(bytes)
}

/// Copy the folder `from` to `to` whole; a link or a special file does not travel in a kit.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    files::copy_tree(from, to).map_err(|e| e.to_string())
}

/// The artifacts the index holds: `<dir>/kits/<name>/<version>/` with a manifest.json.
fn entries(dir: &Path) -> Vec<(String, u64, PathBuf)> {
    let mut out = Vec::new();
    let kits = dir.join("kits");
    let Ok(rd) = fs::read_dir(&kits) else { return out };
    for name in rd.flatten() {
        if !name.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let Ok(versions) = fs::read_dir(name.path()) else { continue };
        for v in versions.flatten() {
            if !v.file_type().map(|t| t.is_dir()).unwrap_or(false) || !v.path().join("manifest.json").is_file() {
                continue;
            }
            if let (Some(n), Ok(ver)) = (name.file_name().to_str(), v.file_name().to_string_lossy().parse::<u64>()) {
                if ver > 0 {
                    out.push((n.to_owned(), ver, v.path()));
                }
            }
        }
    }
    out.sort();
    out
}

/// The manifest at `dir`, its sha256 and its claims.
fn manifest(dir: &Path) -> Result<(String, Value), String> {
    let bytes = files::read_file_at_most(&dir.join("manifest.json"), MAX_MANIFEST).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", dir.join("manifest.json").display()))?;
    Ok((sha256(&bytes), v))
}

fn run() -> Result<Option<(String, Value)>, String> {
    let file = std::env::args_os().last().ok_or("no request file")?;
    let req = files::read_file_at_most(Path::new(&file), MAX_REQUEST).map_err(|e| format!("the request: {e}"))?;
    let req: Value = serde_json::from_slice(&req).map_err(|e| format!("the request: {e}"))?;
    if req["schema"] != SCHEMA {
        return Err(format!("not a {SCHEMA} request"));
    }
    let dir = PathBuf::from(std::env::var_os("CPT_INDEX_DIR").ok_or("CPT_INDEX_DIR is not set")?);
    if !dir.is_absolute() {
        return Err("CPT_INDEX_DIR is an absolute folder".into());
    }
    match req["op"].as_str() {
        Some("search") => {
            let query = req["query"].as_str().unwrap_or_default().to_lowercase();
            let mut candidates = Vec::new();
            for (name, version, path) in entries(&dir) {
                let Ok((sha, m)) = manifest(&path) else { continue };
                let description = m["description"].as_str().unwrap_or_default();
                if !query.is_empty() && !name.to_lowercase().contains(&query) && !description.to_lowercase().contains(&query) {
                    continue;
                }
                candidates.push(json!({
                    "name": name, "version": version, "sha256": sha,
                    "description": description,
                    "publisher": m["publisher"].as_str().unwrap_or_default(),
                }));
            }
            Ok(Some(("candidates".into(), json!(candidates))))
        }
        Some("fetch") => {
            let name = piece(req["name"].as_str().ok_or("no name")?)?;
            let version = req["version"].as_u64().ok_or("no version")?;
            let from = dir.join("kits").join(name).join(version.to_string());
            if !from.join("manifest.json").is_file() {
                return Err(format!("the index has no {name} at version {version}"));
            }
            let (sha, _) = manifest(&from)?;
            let dest = PathBuf::from(req["folder"].as_str().ok_or("no folder")?);
            if dest.exists() {
                return Err(format!("{} exists already", dest.display()));
            }
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            copy(&from, &dest)?;
            Ok(Some(("sha256".into(), json!(sha))))
        }
        Some("publish") => {
            let name = piece(req["name"].as_str().ok_or("no name")?)?;
            let version = req["version"].as_u64().ok_or("no version")?;
            if version == 0 {
                return Err("version is a positive integer".into());
            }
            let from = PathBuf::from(req["folder"].as_str().ok_or("no folder")?);
            let (sha, m) = manifest(&from)?;
            if m["name"].as_str() != Some(name) || m["version"].as_u64() != Some(version) {
                return Err("the artifact's manifest does not say the name and version it is published as".into());
            }
            if sha != req["manifest_sha256"].as_str().unwrap_or_default() {
                return Err("the artifact's manifest is not the request's manifest_sha256".into());
            }
            let dest = dir.join("kits").join(name).join(version.to_string());
            if dest.exists() {
                // Already there: the same artifact, or a refusal.
                if manifest(&dest).map(|(s, _)| s) == Ok(sha.clone()) {
                    return Ok(Some(("ref".into(), json!(format!("kits/{name}/{version}")))));
                }
                return Err(format!("the index already holds a different {name} at version {version}"));
            }
            fs::create_dir_all(dest.parent().unwrap_or(&dir)).map_err(|e| format!("{}: {e}", dest.display()))?;
            // Whole or nothing: written beside, then renamed.
            let tmp = dir.join("kits").join(format!(".{name}-{version}-tmp-{}", std::process::id()));
            let _ = fs::remove_dir_all(&tmp);
            copy(&from, &tmp)?;
            fs::rename(&tmp, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            Ok(Some(("ref".into(), json!(format!("kits/{name}/{version}")))))
        }
        other => Err(format!("{other:?} is not an operation of {SCHEMA}")),
    }
}
