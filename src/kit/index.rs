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

/// Where packed artifacts are kept, one folder each, named by the manifest's sha256.
pub const PACKS_DIR: &str = "kit-packs";

/// The schema of a kit artifact's manifest: the bundle machinery's entries (path, size,
/// sha256) under the artifact's own kind, as backup and handover carry theirs.
pub const BUNDLE_SCHEMA: &str = "cpt.kit-bundle/1";

/// The schema of a fetch's origin record (`<state>/kit-fetches/<hash>.origin.json`): which
/// index the artifact came from, so an upgrade can look for newer versions there. Written
/// when the fetch is kept, beside the artifact's folder (never inside it: the tree is the
/// hashed content, nothing of cpt's own).
pub const ORIGIN_SCHEMA: &str = "cpt.kit-origin/1";

/// The record's file name, beside the artifact in `kit-fetches` and inside the kit's home.
pub const ORIGIN_FILE: &str = "origin.json";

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
pub fn search(config: &Path, index: &str, query: &str, accepted: &crate::ext::Accepted) -> Result<Value, String> {
    if query.chars().count() > QUERY_MAX || query.chars().any(crate::name::control) {
        return Err(format!("a query is at most {QUERY_MAX} characters, without control characters (empty names everything)"));
    }
    let w = workers(config)?.remove(index).ok_or_else(|| format!("no [index.{index}] in {}", config.join(CONFIG_FILE).display()))?;
    let a = crate::worker::call("index", index, &w, SCHEMA, &json!({ "schema": SCHEMA, "op": "search", "index": index, "query": query }), accepted)?;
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
/// The compartment context kit filtering runs in. A kit is not any compartment's own, so
/// the filters that look at it are the ones the operator declared for every compartment,
/// plus any scoped to 'kit' on purpose (`compartments = ["kit"]` in filters.toml). A hold
/// is let through with `cpt filter pass kit <sha256>`, as for any stage.
pub const FILTER_AS: &str = "kit";

/// What the filters say about an artifact's text files at stage `kit` (the concept's 2c:
/// a planted instruction is the market's first danger). Only strictly-UTF-8 files are
/// screened — the concept's "text files"; a binary program is pinned and boxed instead.
/// A refusal stops the fetch or the publish; a hold waits for the person to let that
/// content through; a flag lets only a person carry on, never a rule or a program.
fn screen(root: &Path, config: &Path, state: &Path, dir: &Path, manifest: &Value, by: &str) -> Result<(), String> {
    let c = crate::label::CompartmentId::new(FILTER_AS).expect("a valid name");
    let mut outcomes = Vec::new();
    for f in manifest["files"].as_array().cloned().unwrap_or_default() {
        let Some(rel) = f["path"].as_str() else { continue };
        // Bounded, as every read of outside bytes is: one past the filters' own ceiling.
        // A whole file that is not UTF-8 is a binary and is not screened (the concept's
        // "text files"); one at the ceiling goes to the filters anyway — it may be text
        // cut mid-letter — where its size is the filters' "unchecked", held for a person.
        // Artifact files are fixed by their hashes, so what is checked of one is always
        // the same content.
        let cap = crate::filter::MAX_CONTENT as u64 + 1;
        let Ok(file) = fs::File::open(dir.join(rel)) else { continue };
        let mut bounded = cpt_client::files::read_at_most(file, cap).unwrap_or_default();
        if (bounded.len() as u64) < cap && std::str::from_utf8(&bounded).is_err() {
            continue;
        }
        outcomes.push(crate::filter::check(root, config, state, &c, "kit", &std::mem::take(&mut bounded), json!({ "kit": rel }))?);
    }
    if outcomes.is_empty() {
        return Ok(());
    }
    let held: Vec<&crate::filter::Outcome> = outcomes.iter().filter(|o| o.effective() != crate::filter::Verdict::Pass).collect();
    let (strongest, flags) = crate::filter::strongest(&outcomes);
    match strongest {
        crate::filter::Verdict::Pass => Ok(()),
        crate::filter::Verdict::Refuse => Err(format!("a filter refuses it ({}): it goes nowhere", flags.join(", "))),
        crate::filter::Verdict::Hold => Err(format!(
            "a filter holds it ({}): a person looks and lets it through with cpt filter pass {} {}, then runs the command again",
            flags.join(", "),
            FILTER_AS,
            held.iter().map(|o| &o.sha256[..12]).collect::<Vec<_>>().join(" ")
        )),
        crate::filter::Verdict::Flag if !cpt_core::actor::Actor::parse(by).speaks_for_operator() => {
            Err(format!("a filter flagged it ({}): only a person carries it in or out, not a rule", flags.join(", ")))
        }
        _ => Ok(()),
    }
}

pub fn fetch(root: &Path, config: &Path, state: &Path, index: &str, spec: &Spec, by: &str, accepted: &crate::ext::Accepted) -> Result<Value, String> {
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
        accepted,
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
    screen(root, config, state, &tmp, &m, by)?;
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
    write_origin(&base, index, name, version, &hash)?;
    crate::audit::append(
        root,
        &json!({ "tool": "cpt kit", "access": "kit", "allowed": true, "event": "fetch", "index": index, "kit": name, "version": version, "sha256": hash, "by": by }),
    )?;
    Ok(json!({
        "index": index, "name": name, "version": version, "sha256": hash, "path": dest,
        "next": format!("read it, then cpt kit check {} and cpt kit install {}", dest.display(), dest.display()),
    }))
}

/// The origin record of a kept fetch, beside the artifact's folder (read back at install
/// and upgrade, where it is copied into the kit's home: which index newer versions of this
/// kit are to be looked for in).
fn write_origin(fetches: &Path, index: &str, name: &str, version: u32, hash: &str) -> Result<(), String> {
    let v = json!({ "schema": ORIGIN_SCHEMA, "index": index, "name": name, "version": version, "sha256": hash });
    let path = fetches.join(format!("{hash}.{ORIGIN_FILE}"));
    cpt_client::files::replace(&path, serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// A fetch's origin record, read back at install or upgrade: the folder's name is the
/// artifact's hash, it sits in a `kit-fetches` folder, and the record beside it must agree
/// with that hash. A small bounded read, as every file a worker's world may have touched.
/// Anything else is not a fetched artifact and reads as no origin (never an error).
pub fn read_origin(dir: &Path) -> Result<Option<Value>, String> {
    let Some(hash) = dir.file_name().and_then(|n| n.to_str()) else { return Ok(None) };
    let in_fetches = dir.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()) == Some(FETCHES_DIR);
    if cpt_client::sha256_pin(hash).is_none() || !in_fetches {
        return Ok(None);
    }
    let path = dir.parent().unwrap_or(dir).join(format!("{hash}.{ORIGIN_FILE}"));
    let text = match cpt_client::files::read_text_at_most(&path, 4096) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if v["schema"] != ORIGIN_SCHEMA || v["sha256"] != hash {
        return Err(format!("{}: an origin record answers its artifact's hash, 64 lowercase hex digits", path.display()));
    }
    let index = v["index"].as_str().unwrap_or_default();
    let name = v["name"].as_str().unwrap_or_default();
    if crate::name::check("index", index).is_err() || crate::name::check("kit", name).is_err() || !v["version"].is_u64() {
        return Err(format!("{}: an origin record is an index, a kit's name, its version and its hash", path.display()));
    }
    Ok(Some(v))
}

/// Copy a fetched artifact's origin record into a kit's home (`install` and `upgrade`):
/// which index newer versions of this kit are to be looked for in. Answers false where the
/// kit is not a fetched artifact, leaving any older record standing.
pub fn copy_origin_in(dir: &Path, home: &Path) -> Result<bool, String> {
    let Some(origin) = read_origin(dir)? else { return Ok(false) };
    let text = serde_json::to_string_pretty(&origin).map_err(|e| e.to_string())?;
    cpt_client::files::replace(&home.join(ORIGIN_FILE), text.as_bytes()).map_err(|e| format!("{}: {e}", home.join(ORIGIN_FILE).display()))?;
    Ok(true)
}

/// The paths of a kit folder that never travel in an artifact: cpt's own machinery of an
/// installed kit (the pristine copies), and a manifest already there (pack writes a fresh one).
fn travels(rel: &str) -> bool {
    let first = rel.split('/').next().unwrap_or("");
    !matches!(first, "upstream" | "upstream.previous" | "upstream.next" | ORIGIN_FILE) && rel != crate::bundle::MANIFEST
}

/// `pack` the kit in `dir` as an artifact at `<state>/kit-packs/<hash>/`: every plain file
/// of the folder but cpt's machinery (dotfiles and links do not travel, as in every bundle),
/// with its `manifest.json` written by the bundle machinery and read back. The kit must be
/// one `cpt kit load` accepts, and the artifact must carry everything the kit declares: a
/// process, program or skill that a dotfile's or a link's place would drop is an error, not
/// a silent loss. The artifact's name is the manifest's sha256: what is reviewed and
/// published is what was hashed.
pub fn pack(state: &Path, dir: &Path, publisher: Option<&str>) -> Result<Value, String> {
    let (k, _) = crate::kit::load(dir)?;
    let mut rels = crate::life::plain_files(dir, usize::MAX);
    rels.retain(|r| travels(r));
    rels.sort();
    // Nothing declared may be missing: a file the walk dropped (a dotfile, a link) that the
    // kit names as a process, program or skill would publish a kit that cannot work.
    let mut declared: Vec<String> = k.processes.clone();
    declared.extend(crate::kit::managed_programs(&k));
    declared.extend(k.skills.iter().map(|s| format!("{s}/SKILL.md")));
    for d in &declared {
        if !rels.iter().any(|r| r == d || r.starts_with(&format!("{d}/"))) {
            return Err(format!("{d}: the kit declares it, but it does not travel (a dotfile or a link carries nothing) — put a plain file there"));
        }
    }
    if rels.len() > crate::bundle::MAX_FILES {
        return Err(format!("more than {} files in one artifact", crate::bundle::MAX_FILES));
    }
    let mut entries = Vec::new();
    let mut sources = Vec::new();
    for r in &rels {
        let f = dir.join(r);
        let size = fs::metadata(&f).map_err(|e| format!("{r}: {e}"))?.len();
        entries.push(crate::bundle::Entry { path: r.clone(), size, sha256: crate::runtime::sha256_file(&f).map_err(|e| format!("{r}: {e}"))? });
        sources.push(crate::bundle::Source::File(f));
    }
    let mut manifest = json!({
        "schema": BUNDLE_SCHEMA, "name": k.name, "version": k.version,
        "description": k.description.unwrap_or_default(), "files": entries,
    });
    if let Some(p) = publisher {
        if p.chars().any(crate::name::control) {
            return Err("the publisher's name holds no control characters".into());
        }
        manifest["publisher"] = json!(p);
    }
    let base = state.join(PACKS_DIR);
    crate::platform::create_private_dir(&base).map_err(|e| format!("{}: {e}", base.display()))?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    let scratch = format!(".pack-{}-{nanos}", std::process::id());
    let (fin, sha) = crate::bundle::write(&base, &scratch, &entries, &sources, &manifest)?;
    // Read back: the artifact is what its manifest says, or it is not kept.
    let c = crate::bundle::check(&fin, &[BUNDLE_SCHEMA])?;
    if !c.problems.is_empty() {
        let _ = fs::remove_dir_all(&fin);
        return Err(format!("the artifact written is not what its manifest says: {}", c.problems.join("; ")));
    }
    let dest = base.join(&sha);
    if dest.is_dir() {
        // The same artifact packed before: its name is its content.
        let _ = fs::remove_dir_all(&fin);
    } else {
        fs::rename(&fin, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    Ok(json!({
        "name": k.name, "version": k.version, "sha256": sha, "path": dest, "files": entries.len(),
        "next": "read it — publishing is a disclosure that cannot be taken back — then cpt kit publish <the kit's folder> --to <index>".to_owned(),
    }))
}

/// `publish` the kit of `dir` to the index `index`: provenance first (a file marked with a
/// compartment's information does not go out), then packed as the artifact a `cpt kit pack`
/// of the same content makes — its hash is what the index carries — screened at the filter
/// stage `kit`, and carried by the worker's `publish`. Publishing is a disclosure: once an
/// index holds the artifact, copies of it are outside every wall cpt keeps, so the judgment
/// (a person, or a rule of the policy) happens in the CLI before this is called, and `by`
/// here is who decided. A key of a rule cannot read a machine-level artifact yet (keys read
/// inside their compartment): a rule naming keys does not delegate a publish today.
/// What a publish is carried out as: the index it goes to, who decided (`by`, person or
/// rule), the publisher claim the manifest records, and the artifact hash the decision was
/// about (`decided_of`, the CLI packs first so the decision's context can carry it). A kit
/// that changed while deciding packs to another hash and is not published on this decision:
/// what goes out is what was decided on.
pub struct Publishing<'a> {
    pub index: &'a str,
    pub by: &'a str,
    pub publisher: Option<&'a str>,
    pub decided_of: Option<&'a str>,
}

pub fn publish(root: &Path, config: &Path, state: &Path, dir: &Path, p: Publishing<'_>, accepted: &crate::ext::Accepted) -> Result<Value, String> {
    let (index, by, publisher, decided_of) = (p.index, p.by, p.publisher, p.decided_of);
    // What the kit carries of another compartment's information, by the tree's record. The
    // marks live on the paths in the tree; files placed outside it carry no trace here, and
    // a shell copy never leaves one — this check is the first wall, not the only one.
    let canon = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    // A record that cannot be read is not a clean record: a disclosure gate fails closed.
    let origin = crate::origin::of_path(root, &canon).map_err(|e| format!("the origins of its files cannot be told ({e}): publishing nothing"))?;
    if !origin.is_empty() {
        let whom: Vec<String> = origin.iter().map(|s| format!("{} of {}", s.agreement, s.owner)).collect();
        return Err(format!(
            "a file in it carries information that came from {}: publishing it would disclose what is not yours to disclose — make the kit of your own work only",
            whom.join(", ")
        ));
    }
    let packed = pack(state, dir, publisher)?;
    let sha = packed["sha256"].as_str().ok_or("pack answers no sha256")?.to_owned();
    if decided_of.is_some_and(|d| d != sha) {
        return Err(format!("the kit changed while the decision was made (it is {sha} now): run the command again so what is decided on is what goes out"));
    }
    let artifact = state.join(PACKS_DIR).join(&sha);
    let manifest_bytes = cpt_client::files::read_file_at_most(&artifact.join(crate::bundle::MANIFEST), crate::filter::MAX_CONTENT as u64)
        .map_err(|e| format!("{}: {e}", artifact.join(crate::bundle::MANIFEST).display()))?;
    let m: Value = serde_json::from_slice(&manifest_bytes).map_err(|e| format!("the artifact's manifest does not parse: {e}"))?;
    screen(root, config, state, &artifact, &m, by)?;
    let w = workers(config)?.remove(index).ok_or_else(|| format!("no [index.{index}] in {}", config.join(CONFIG_FILE).display()))?;
    let k = crate::kit::load(dir)?.0;
    let a = crate::worker::call(
        "index",
        index,
        &w,
        SCHEMA,
        &json!({ "schema": SCHEMA, "op": "publish", "index": index, "name": k.name, "version": k.version, "folder": artifact, "manifest_sha256": sha }),
        accepted,
    )?;
    crate::audit::append(
        root,
        &json!({ "tool": "cpt kit", "access": "kit", "allowed": true, "event": "publish", "index": index, "kit": k.name, "version": k.version, "sha256": sha, "by": by }),
    )?;
    Ok(json!({
        "index": index, "name": k.name, "version": k.version, "sha256": sha, "ref": a["ref"],
        "note": "published — a disclosure that cannot be taken back: copies of it may now live outside every wall cpt keeps",
    }))
}
