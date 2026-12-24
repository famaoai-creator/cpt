//! `cpt-kit-index-git`: a sample worker of cpt's kit indexes, a program that speaks
//! `cpt.kit-index/1` (schemas/cpt.kit-index-1.schema.json), outside the core. A git
//! repository is the index, laid out as `kits/<name>/<version>/`, each version folder an
//! artifact (the kit's files and their `manifest.json`, cpt.kit-bundle/1). Install it:
//! `cargo install --path adapters/kit-index-git`, and declare it in `<config>/kit-indexes.toml`:
//!
//! ```toml
//! [index.company]
//! command = ["/Users/me/.cargo/bin/cpt-kit-index-git"]
//! sha256 = "<its sha256>"
//! env = { CPT_INDEX_REMOTE = "git@git.example.com:kits/index.git" }
//! ```
//!
//! cpt runs it once per call with a cleared environment and the request file as its last
//! argument; it answers one JSON object on stdout (`ok`, or `ok: false` and `error`).
//! * `CPT_INDEX_REMOTE` (required): the repository's URL or path.
//! * `CPT_INDEX_BRANCH`: the branch read; the remote's default branch without it.
//! * `CPT_INDEX_CACHE`: where the mirror is kept (`$HOME/.cache/cpt-kit-index-git` without it).
//!
//! The mirror is kept so a search or a fetch reads the network once; when the network is
//! down it answers from the mirror it has (what is fetched is hash-verified either way, by
//! cpt). It only carries bytes: it decides nothing. Publishing is not in this version.

use serde_json::{json, Value};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const SCHEMA: &str = "cpt.kit-index/1";

/// The most bytes one file of a kit may be for this worker to carry it.
const FILE_MAX: usize = 64 << 20;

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

fn sha256(bytes: &[u8]) -> String {
    cpt_client::sha256_hex(bytes)
}

fn git(mirror: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let o = Command::new("git").arg("-C").arg(mirror).args(args).output().map_err(|e| format!("git: {e}"))?;
    if !o.status.success() {
        return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).chars().take(200).collect::<String>()));
    }
    Ok(o.stdout)
}

/// The mirror of the remote, cloned the first time and fetched when the network allows:
/// the commit the branch is at.
fn mirror(remote: &str, branch: Option<&str>) -> Result<(PathBuf, String), String> {
    if remote.chars().any(|c| c.is_control()) {
        return Err("CPT_INDEX_REMOTE has a control character".into());
    }
    let cache = match std::env::var_os("CPT_INDEX_CACHE") {
        Some(c) => PathBuf::from(c),
        None => PathBuf::from(std::env::var_os("HOME").ok_or("neither CPT_INDEX_CACHE nor HOME is set")?).join(".cache/cpt-kit-index-git"),
    };
    let mirror = cache.join(sha256(remote.as_bytes()));
    if mirror.join("HEAD").exists() {
        // Best effort: what is here already is used when the network is down.
        let _ = Command::new("git").arg("-C").arg(&mirror).args(["fetch", "--prune", "origin"]).output();
    } else {
        fs::create_dir_all(&cache).map_err(|e| format!("{}: {e}", cache.display()))?;
        let tmp = cache.join(format!(".clone-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let o = Command::new("git").args(["clone", "--mirror", remote]).arg(&tmp).output().map_err(|e| format!("git clone: {e}"))?;
        if !o.status.success() {
            let _ = fs::remove_dir_all(&tmp);
            return Err(format!("git clone: {}", String::from_utf8_lossy(&o.stderr).chars().take(200).collect::<String>()));
        }
        if mirror.exists() {
            let _ = fs::remove_dir_all(&tmp);
        } else {
            fs::rename(&tmp, &mirror).map_err(|e| format!("{}: {e}", mirror.display()))?;
        }
    }
    let reference = match branch {
        Some(b) if b.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/')) => format!("refs/heads/{b}"),
        Some(_) => return Err("CPT_INDEX_BRANCH is letters, digits and ._-/".into()),
        None => "HEAD".to_owned(),
    };
    let commit = git(&mirror, &["rev-parse", &reference]).map_err(|e| format!("the branch: {e}"))?;
    let commit = String::from_utf8_lossy(&commit).trim().to_owned();
    if !commit.chars().all(|c| c.is_ascii_hexdigit()) || commit.len() != 40 {
        return Err("the branch did not resolve to a commit".into());
    }
    Ok((mirror, commit))
}

/// A path inside the repository: no `..`, not absolute, no control characters, no backslash
/// (a separator on some platforms, so an artifact's paths are the same on every platform).
fn safe(s: &str) -> bool {
    !s.is_empty() && !s.contains('\\') && Path::new(s).components().all(|c| matches!(c, Component::Normal(_))) && !s.chars().any(|c| c.is_control())
}

/// The paths of `kits/` in the tree at `commit`.
fn kit_paths(mirror: &Path, commit: &str) -> Result<Vec<String>, String> {
    let raw = git(mirror, &["ls-tree", "-r", "-z", "--name-only", commit, "--", "kits"])?;
    Ok(raw
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .filter(|p| p.starts_with("kits/") && safe(p))
        .collect())
}

/// The artifacts the tree holds: `kits/<name>/<version>/manifest.json` entries as
/// (name, version, manifest's path).
fn entries(mirror: &Path, commit: &str) -> Result<Vec<(String, u64, String)>, String> {
    let mut out = Vec::new();
    for p in kit_paths(mirror, commit)? {
        let parts: Vec<&str> = p.split('/').collect();
        if let ["kits", name, version, "manifest.json"] = parts.as_slice() {
            if let Ok(v) = version.parse::<u64>() {
                if v > 0 {
                    out.push((name.to_string(), v, p));
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

fn show(mirror: &Path, commit: &str, path: &str) -> Result<Vec<u8>, String> {
    let bytes = git(mirror, &["show", &format!("{commit}:{path}")])?;
    if bytes.len() > FILE_MAX {
        return Err(format!("{path}: larger than {FILE_MAX} bytes"));
    }
    Ok(bytes)
}

fn run() -> Result<Option<(String, Value)>, String> {
    let file = std::env::args_os().last().ok_or("no request file")?;
    // A request is a few names and paths.
    let req = cpt_client::files::read_file_at_most(Path::new(&file), 1 << 20).map_err(|e| format!("the request: {e}"))?;
    let req: Value = serde_json::from_slice(&req).map_err(|e| format!("the request: {e}"))?;
    if req["schema"] != SCHEMA {
        return Err(format!("not a {SCHEMA} request"));
    }
    let remote = std::env::var("CPT_INDEX_REMOTE").map_err(|_| "CPT_INDEX_REMOTE is not set")?;
    let branch = std::env::var("CPT_INDEX_BRANCH").ok();
    let (mirror, commit) = mirror(&remote, branch.as_deref())?;
    match req["op"].as_str() {
        Some("search") => {
            let query = req["query"].as_str().unwrap_or_default().to_lowercase();
            let mut candidates = Vec::new();
            for (name, version, path) in entries(&mirror, &commit)? {
                let bytes = show(&mirror, &commit, &path)?;
                let Ok(m) = serde_json::from_slice::<Value>(&bytes) else { continue };
                let description = m["description"].as_str().unwrap_or_default();
                if !query.is_empty() && !name.to_lowercase().contains(&query) && !description.to_lowercase().contains(&query) {
                    continue;
                }
                candidates.push(json!({
                    "name": name, "version": version, "sha256": sha256(&bytes),
                    "description": description,
                    "publisher": m["publisher"].as_str().unwrap_or_default(),
                }));
            }
            Ok(Some(("candidates".into(), json!(candidates))))
        }
        Some("fetch") => {
            let name = req["name"].as_str().ok_or("no name")?;
            if name.is_empty() || name.contains('/') || name.contains('\\') {
                return Err("a kit's name is one plain path piece".into());
            }
            let version = req["version"].as_u64().ok_or("no version")?;
            let prefix = format!("kits/{name}/{version}/");
            let files: Vec<String> = kit_paths(&mirror, &commit)?.into_iter().filter(|p| p.starts_with(&prefix)).collect();
            if files.iter().all(|p| !p.ends_with("manifest.json")) {
                return Err(format!("the index has no {name} at version {version}"));
            }
            let dest = PathBuf::from(req["folder"].as_str().ok_or("no folder")?);
            if dest.exists() {
                return Err(format!("{} exists already", dest.display()));
            }
            fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            let mut manifest_sha = String::new();
            for p in files {
                let rel = p.strip_prefix(&prefix).unwrap_or(&p);
                if rel.is_empty() || !safe(rel) {
                    continue;
                }
                let bytes = show(&mirror, &commit, &p)?;
                let target = dest.join(rel);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
                }
                fs::write(&target, &bytes).map_err(|e| format!("{}: {e}", target.display()))?;
                if rel == "manifest.json" {
                    manifest_sha = sha256(&bytes);
                }
            }
            Ok(Some(("sha256".into(), json!(manifest_sha))))
        }
        Some("publish") => Err("publishing to a git index is not in this version".into()),
        other => Err(format!("{other:?} is not an operation of {SCHEMA}")),
    }
}
