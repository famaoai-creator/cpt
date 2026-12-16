//! An index of kits (`cpt.kit-index/1`): a worker that carries kit artifacts between cpt and
//! somewhere kits are shared (a folder, a git repository, a market's service), declared in
//! the operator's `kit-indexes.toml` (`[index.<name>]`: `command`, its `sha256`, required,
//! settings in `env`, `timeout_secs`). The declaration and the run are the shared worker
//! machinery ([`crate::worker`]); a worker's own settings start with `CPT_INDEX_`.
//!
//! **The index is named, never trusted.** `search` carries the index's claims for the person
//! to read. `fetch` has the worker write the artifact (the kit's files and their
//! `manifest.json`, `cpt.kit-bundle/1`) into a temporary folder, and cpt reads the tree back:
//! every file against the manifest (and no file unnamed, no links), the manifest's sha256
//! against the worker's answer and the person's expectation, the kit's own name and version
//! against what was asked. Only then is the artifact kept, under
//! `<state>/kit-fetches/<hash>/` — what is reviewed and installed is what was hashed. A tree
//! that fails any of it is removed, not kept.
//!
//! Network stays outside sessions: searching and fetching are operator's commands, and every
//! fetch is in the audit log with the index, the version, the hash and who did it.

use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = "cpt.kit-index/1";
pub const CONFIG_FILE: &str = "kit-indexes.toml";

/// A worker's own settings start with this (as cpt-kit-index-git reads `CPT_INDEX_REMOTE`).
pub const OWN_SETTINGS: &str = "CPT_INDEX_";

/// Where fetched artifacts are kept, one folder each, named by the manifest's sha256.
pub const FETCHES_DIR: &str = "kit-fetches";

/// The schema of a kit artifact's manifest: the bundle machinery's entries (path, size,
/// sha256) under the artifact's own kind, as backup and handover carry theirs.
pub const BUNDLE_SCHEMA: &str = "cpt.kit-bundle/1";

/// The most of a query.
const QUERY_MAX: usize = 200;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    #[serde(default)]
    index: BTreeMap<String, crate::worker::Worker>,
}

impl ConfigFile {
    fn parse(text: &str) -> Result<Self, String> {
        let mut f: ConfigFile = toml::from_str(text).map_err(|e| e.to_string())?;
        for (name, w) in &mut f.index {
            w.check("index", name, OWN_SETTINGS)?;
        }
        Ok(f)
    }

    /// `<config>/kit-indexes.toml`, checked; empty without it.
    fn load(config: &Path) -> Result<Self, String> {
        let p = config.join(CONFIG_FILE);
        match cpt_client::files::read_text_at_most(&p, crate::ext::MAX_CONFIG_TEXT as u64) {
            Ok(t) => Self::parse(&t).map_err(|e| format!("{}: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }
}

/// Whether `text` is a `kit-indexes.toml` cpt reads (for `cpt config put`).
pub fn check_config(text: &str) -> Result<(), String> {
    ConfigFile::parse(text).map(|_| ())
}

/// The indexes the operator declares (`[index.<name>]` of `<config>/kit-indexes.toml`).
pub fn workers(config: &Path) -> Result<BTreeMap<String, crate::worker::Worker>, String> {
    Ok(ConfigFile::load(config)?.index)
}

/// A kit's name is as a process's (`cpt kit install` checks the same).
fn name_ok(name: &str) -> bool {
    crate::process::name_ok(name)
}

/// What is fetched: the kit at its version, and the artifact's hash when the person expects one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub name: String,
    pub version: u32,
    pub expect: Option<String>,
}

impl Spec {
    /// `name@version` as the person writes it; a kit's name holds no `@`. `expect` is the
    /// artifact hash they mean to get, when they named one.
    pub fn parse(spec: &str, expect: Option<&str>) -> Result<Spec, String> {
        let (name, version) = spec.split_once('@').ok_or_else(|| format!("{spec:?}: write <kit>@<version>, as notes@3"))?;
        if !name_ok(name) {
            return Err(format!("{spec:?}: a kit's name is names of lowercase letters, digits, '-' and '_' joined by '.', at most 63"));
        }
        if version.contains('@') {
            return Err(format!("{spec:?}: one '@'"));
        }
        let v: u32 = version.parse().map_err(|_| format!("{spec:?}: version is a positive integer"))?;
        if v == 0 {
            return Err(format!("{spec:?}: version is a positive integer"));
        }
        let expect = match expect {
            Some(h) => Some(cpt_client::sha256_pin(h).ok_or("the hash is the artifact's SHA-256, 64 hex digits")?),
            None => None,
        };
        Ok(Spec { name: name.to_owned(), version: v, expect })
    }
}

/// `search` index `index` for `query`: the candidates it claims, carried for the person.
pub fn search(config: &Path, index: &str, query: &str) -> Result<Value, String> {
    if query.chars().count() > QUERY_MAX || query.chars().any(crate::name::control) {
        return Err(format!("a query is at most {QUERY_MAX} characters, without control characters (empty names everything)"));
    }
    let w = workers(config)?.remove(index).ok_or_else(|| format!("no [index.{index}] in {}", config.join(CONFIG_FILE).display()))?;
    let a = crate::worker::call("index", index, &w, SCHEMA, &json!({ "schema": SCHEMA, "op": "search", "index": index, "query": query }))?;
    if !a["candidates"].is_array() {
        return Err(format!("index worker '{index}': a search answers with its candidates, an array"));
    }
    let mut candidates = Vec::new();
    for c in a["candidates"].as_array().cloned().unwrap_or_default() {
        candidates.push(check_candidate(&c, index)?);
    }
    Ok(json!(candidates))
}

/// One candidate, shaped: the claims cpt carries are strings and numbers, the hash a pin.
fn check_candidate(c: &Value, index: &str) -> Result<Value, String> {
    let bad = |why: &str| format!("index worker '{index}': a candidate {why}");
    let name = c["name"].as_str().ok_or_else(|| bad("has no name"))?;
    if !name_ok(name) {
        return Err(bad("names a kit that is not a kit's name"));
    }
    if !c["version"].as_u64().is_some_and(|v| v > 0) {
        return Err(bad("has no positive integer version"));
    }
    match c["sha256"].as_str().and_then(cpt_client::sha256_pin) {
        Some(pin) if pin == c["sha256"].as_str().unwrap_or_default() => {}
        _ => return Err(bad("has no sha256 of 64 lowercase hex digits")),
    }
    for f in ["description", "publisher", "ref"] {
        if let Some(s) = c[f].as_str() {
            if s.chars().any(crate::name::control) {
                return Err(bad(&format!("has a control character in {f}")));
            }
        }
    }
    Ok(c.clone())
}

/// The tree written at `dir`, verified: a `cpt.kit-bundle/1` bundle whose files are all as
/// its manifest names them, nothing unnamed, no links (`bundle::check` is the one reading of
/// a bundle's integrity). Returns the manifest's sha256 — the artifact's name — or what is
/// wrong with it.
fn verify_tree(dir: &Path) -> Result<crate::bundle::Checked, String> {
    let c = crate::bundle::check(dir, &[BUNDLE_SCHEMA])?;
    if !c.problems.is_empty() {
        return Err(format!("the artifact is not what its manifest says: {}", c.problems.join("; ")));
    }
    Ok(c)
}

struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `fetch` the kit `spec` names from index `index`: the artifact kept at
/// `<state>/kit-fetches/<hash>/`, verified.
pub fn fetch(root: Option<&Path>, config: &Path, state: &Path, index: &str, spec: &Spec, by: &str) -> Result<Value, String> {
    let (name, version, expect) = (spec.name.as_str(), spec.version, spec.expect.clone());
    let w = workers(config)?.remove(index).ok_or_else(|| format!("no [index.{index}] in {}", config.join(CONFIG_FILE).display()))?;
    let base = state.join(FETCHES_DIR);
    crate::platform::create_private_dir(&base).map_err(|e| format!("{}: {e}", base.display()))?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    let tmp = base.join(format!(".fetch-{}-{nanos}", std::process::id()));
    let cleanup = Cleanup(tmp.clone());
    let a = crate::worker::call(
        "index",
        index,
        &w,
        SCHEMA,
        &json!({ "schema": SCHEMA, "op": "fetch", "index": index, "name": name, "version": version, "sha256": expect, "folder": tmp }),
    )?;
    let answered = a["sha256"].as_str().and_then(cpt_client::sha256_pin).filter(|p| Some(p.as_str()) == a["sha256"].as_str());
    if answered.is_none() {
        return Err(format!("index worker '{index}': a fetch answers the sha256 of the manifest it wrote, 64 lowercase hex digits"));
    }
    if !tmp.is_dir() {
        return Err(format!("index worker '{index}' answered ok but wrote nothing in its folder"));
    }
    let checked = verify_tree(&tmp)?;
    let hash = checked.manifest_sha256.clone().expect("a checked bundle");
    if Some(hash.as_str()) != answered.as_deref() {
        return Err(format!("index worker '{index}': it answered {} but wrote {hash} — the tree is not kept", answered.unwrap_or_default()));
    }
    if expect.as_deref().is_some_and(|e| e != hash) {
        return Err(format!("the artifact is {hash}, not the {} you asked for — the tree is not kept", expect.as_deref().unwrap_or_default()));
    }
    // The kit's own word: its manifest and its kit.toml say what cpt asked for.
    let kit_text = cpt_client::files::read_text_at_most(&tmp.join("kit.toml"), crate::ext::MAX_CONFIG_TEXT as u64).map_err(|e| format!("kit.toml: {e}"))?;
    let k = crate::kit::parse(&kit_text)?;
    if k.name != name {
        return Err(format!("the artifact holds kit '{}', not '{name}'", k.name));
    }
    if k.version != version {
        return Err(format!("the artifact holds version {}, not {version}", k.version));
    }
    let m = checked.manifest.clone().expect("a checked bundle");
    if m["name"].as_str() != Some(name) || m["version"].as_u64() != Some(version as u64) {
        return Err(format!("the artifact's manifest speaks of {}@{}, not {name}@{version}", m["name"], m["version"]));
    }
    let dest = base.join(&hash);
    if dest.is_dir() {
        // The same artifact fetched before: its name is its content.
        drop(cleanup);
    } else if let Err(e) = fs::rename(&tmp, &dest) {
        // Another fetch of the same artifact may have landed first: its name is its content,
        // so either is as good.
        if !dest.is_dir() {
            return Err(format!("{}: {e}", dest.display()));
        }
        drop(cleanup);
    } else {
        std::mem::forget(cleanup);
    }
    if let Some(root) = root {
        crate::audit::append(
            root,
            &json!({ "tool": "cpt kit", "access": "kit", "allowed": true, "event": "fetch", "index": index, "kit": name, "version": version, "sha256": hash, "by": by }),
        )?;
    }
    Ok(json!({
        "index": index, "name": name, "version": version, "sha256": hash, "path": dest,
        "next": format!("read it, then cpt kit check {} and cpt kit install {}", dest.display(), dest.display()),
    }))
}
