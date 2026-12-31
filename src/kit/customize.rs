//! Customizing an installed kit and moving between its versions.
//!
//! The working copies of what a kit brought may be customized: a process is forked into a
//! file of its own (the label's pin is the person's choice), a program into `kits-local/`,
//! a skill is edited in place in common's knowledge. The kit's pristine copy (`upstream/`)
//! never changes between upgrades, so three versions of every file can always be told
//! apart: upstream as forked, upstream as it is now, and the copy. An upgrade never breaks
//! a pin in use: new process versions land as files of their own (pinned as shadows, then
//! promoted), and a copy the operator changed is never overwritten.

use crate::audit;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Where a program's customized copy lives (`<config>/kits-local/<kit>/...`), beside the
/// fork ledger `forks.toml`.
pub(crate) const LOCAL: &str = "kits-local";
const LEDGER: &str = "forks.toml";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fork {
    /// `process`, `program` or `skill`.
    kind: String,
    /// The file in the kit (as kit.toml names it).
    kit_file: String,
    /// The copy: config-relative for a process or program, knowledge-relative for a skill.
    copy: String,
    /// The pristine file's hash when forked (the working copy's, without an upstream copy).
    upstream_sha256: String,
    copy_sha256: String,
    kit_version: u32,
    at: String,
    by: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Forks {
    #[serde(default)]
    fork: Vec<Fork>,
}

fn ledger_path(config: &Path, name: &str) -> PathBuf {
    config.join(LOCAL).join(name).join(LEDGER)
}

fn ledger(config: &Path, name: &str) -> Result<Forks, String> {
    let path = ledger_path(config, name);
    let text = match cpt_client::files::read_text_at_most(&path, crate::ext::MAX_CONFIG_TEXT as u64) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Forks::default()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    // A ledger that does not parse is not an empty one: treating it as empty would lose
    // every fork it tracks, the opposite of what it is for.
    toml::from_str(&text).map_err(|e| format!("{}: the fork ledger does not parse ({e}); repair or remove it, nothing of it is assumed", path.display()))
}

fn save_ledger(config: &Path, name: &str, forks: &Forks) -> Result<(), String> {
    let path = ledger_path(config, name);
    if let Some(d) = path.parent() {
        fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let text = toml::to_string(forks).map_err(|e| e.to_string())?;
    cpt_client::files::replace(&path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// The installed kit, or an error that names what is wrong (not installed, detached).
fn installed_kit(config: &Path, name: &str) -> Result<super::Kit, String> {
    if !crate::process::name_ok(name) {
        return Err(format!("{name:?} is not a kit name"));
    }
    if config.join(super::lifecycle::DETACHED).join(name).is_dir() {
        return Err(format!("kit {name} is detached; cpt kit reattach {name} first"));
    }
    super::installed(config, name).ok_or_else(|| format!("no kit installed at {}", config.join(super::DIR).join(name).display()))
}

fn sha_file(p: &Path) -> Result<String, String> {
    crate::runtime::sha256_file(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// The hash a working copy of `kind` is compared by: a file's sha256, a skill folder's
/// fingerprint.
fn working_hash(kind: &str, path: &Path) -> Result<String, String> {
    match kind {
        "skill" => crate::skills::fingerprint(path).map(|(_, sha)| sha),
        _ => sha_file(path),
    }
}

/// Where the working copy of a kit file lives: the process in `processes/` by its file
/// name, the program in the kit's home, the skill in common's knowledge.
fn working_copy(root: Option<&Path>, config: &Path, kit: &super::Kit, kind: &str, kit_file: &str) -> Result<PathBuf, String> {
    match kind {
        "process" => Ok(config.join(crate::process::DIR).join(Path::new(kit_file).file_name().ok_or("a process file has no name")?)),
        "program" => Ok(config.join(super::DIR).join(&kit.name).join(kit_file)),
        "skill" => {
            let root = root.ok_or("the kit's skills live in common's knowledge: work inside the managed tree")?;
            let common =
                crate::run::compartments(root)?.into_iter().find(|(c, _)| c.is_common()).map(|(_, d)| d).ok_or("this tree has no common compartment")?;
            Ok(common.join(crate::knowledge::DIR).join(kit_file.trim_end_matches('/')))
        }
        _ => Err(format!("{kind}: process, program or skill")),
    }
}

/// `cpt kit fork <name> <file> [--as <name>]`: copy a process or program of the kit into a
/// file of the operator's own, or record a skill's in-place customization, so upstream
/// updates keep flowing while the copy is theirs.
pub fn fork(root: Option<&Path>, config: &Path, name: &str, file: &str, as_name: Option<&str>, by: &str) -> Result<Value, String> {
    let k = installed_kit(config, name)?;
    // The ledger records the pristine hash as the fork's baseline: a halfway upgrade would
    // poison every fork made before it is named.
    halfway(config, name)?;
    let kind = if k.processes.iter().any(|p| p == file) {
        "process"
    } else if super::managed_programs(&k).iter().any(|p| p == file) {
        "program"
    } else if k.skills.iter().any(|s| s.trim_end_matches('/') == file.trim_end_matches('/')) {
        "skill"
    } else {
        return Err(format!("{file:?} is not a file of kit {name}: fork one of its processes, programs or skills (cpt kit check shows them)"));
    };
    // Inputs are validated before any state is looked at.
    if kind == "process" {
        if let Some(chosen) = as_name {
            let p = Path::new(chosen);
            if chosen.is_empty() || p.is_absolute() || p.components().count() != 1 || !matches!(p.components().next(), Some(Component::Normal(_))) {
                return Err(format!("{chosen:?}: the copy is a plain file name in the operator's processes folder"));
            }
        }
    } else if as_name.is_some() {
        return Err(format!("--as names a process copy; a {kind}'s copy keeps the kit's path so references to it stay readable"));
    }
    let working = working_copy(root, config, &k, kind, file)?;
    if !working.exists() {
        return Err(format!("{} is gone: there is nothing to fork", working.display()));
    }
    let upstream = super::upstream_dir(config, name).join(file);
    let upstream_sha256 = working_hash(kind, &upstream).or_else(|_| working_hash(kind, &working))?;
    let mut forks = ledger(config, name)?;
    if let Some(existing) = forks.fork.iter().find(|f| f.kit_file == file && f.kind == kind) {
        return Err(format!("{file} of kit {name} is forked already: the copy is {}", existing.copy));
    }

    let copy_rel: String;
    let copy_sha256: String;
    match kind {
        "process" => {
            let base = Path::new(file).file_name().and_then(|b| b.to_str()).ok_or("a process file has no name")?;
            let stem = base.strip_suffix(".toml").unwrap_or(base);
            let chosen = as_name.map(str::to_owned).unwrap_or_else(|| format!("{stem}-custom.toml"));
            copy_rel = format!("{}/{chosen}", crate::process::DIR);
            let dest = config.join(&copy_rel);
            if dest.exists() {
                return Err(format!("{} exists already: cpt does not overwrite it; give --as another name", dest.display()));
            }
            fs::copy(&working, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            copy_sha256 = sha_file(&dest)?;
        }
        "program" => {
            copy_rel = format!("{LOCAL}/{name}/{file}");
            let dest = config.join(&copy_rel);
            if dest.exists() {
                return Err(format!("{} exists already: cpt does not overwrite it", dest.display()));
            }
            if let Some(d) = dest.parent() {
                fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            fs::copy(&working, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            copy_sha256 = sha_file(&dest)?;
        }
        _ => {
            // A skill is edited where it lies: the fork only records it, so drift against
            // upstream can be told apart.
            copy_rel = file.trim_end_matches('/').to_owned();
            copy_sha256 = working_hash(kind, &working)?;
        }
    }
    forks.fork.push(Fork {
        kind: kind.to_owned(),
        kit_file: file.to_owned(),
        copy: copy_rel.clone(),
        upstream_sha256: upstream_sha256.clone(),
        copy_sha256: copy_sha256.clone(),
        kit_version: k.version,
        at: crate::clock::rfc3339(crate::clock::now_unix()),
        by: by.to_owned(),
    });
    save_ledger(config, name, &forks)?;
    if let Some(root) = root {
        audit::append(
            root,
            &json!({ "tool": "cpt kit", "access": "kit", "allowed": true, "event": "fork", "kit": name, "version": k.version, "file": file, "kind": kind, "copy": copy_rel, "upstream_sha256": upstream_sha256, "by": by }),
        )?;
    }
    let next = match kind {
        "process" => {
            format!(
                "edit {copy_rel} and pin it in the compartment's label yourself: [process.<name>] file = {:?} sha256 = {:?}",
                Path::new(&copy_rel).file_name().unwrap_or_default().to_string_lossy(),
                copy_sha256
            )
        }
        "program" => format!("edit {copy_rel} and point the source's or connection's entry at it (its sha256 is yours to pin)"),
        _ => format!("edit the skill in place; cpt kit diff {name} tells its drift from upstream"),
    };
    Ok(
        json!({ "kit": name, "version": k.version, "kind": kind, "kit_file": file, "copy": copy_rel, "upstream_sha256": upstream_sha256, "copy_sha256": copy_sha256, "next": next }),
    )
}

/// The drift between the kit's working copies, its pristine copy, and the operator's forks
/// (`cpt kit diff <name>`). Read only.
pub fn diff(root: Option<&Path>, config: &Path, name: &str) -> Result<Value, String> {
    let k = installed_kit(config, name)?;
    halfway(config, name)?;
    let up = super::upstream_dir(config, name);
    let has_upstream = up.is_dir();
    let upstream_of = |kind: &str, f: &str| -> Option<String> {
        if !has_upstream {
            return None;
        }
        working_hash(kind, &up.join(f)).ok()
    };
    let mut files = Vec::new();
    let mut managed: Vec<(&str, String)> = Vec::new();
    managed.extend(k.processes.iter().map(|f| ("process", f.clone())));
    managed.extend(super::managed_programs(&k).into_iter().map(|f| ("program", f)));
    managed.extend(k.skills.iter().map(|f| ("skill", f.trim_end_matches('/').to_owned())));
    for (kind, f) in managed {
        let working = working_copy(root, config, &k, kind, &f)?;
        let working_sha = if working.exists() { Some(working_hash(kind, &working)?) } else { None };
        let upstream_sha = upstream_of(kind, &f);
        let status = match (&working_sha, &upstream_sha) {
            (None, _) => "missing",
            (Some(_), None) => "unknown",
            (Some(w), Some(u)) if w == u => "unmodified",
            (Some(_), Some(_)) => "modified",
        };
        files.push(json!({ "kind": kind, "kit_file": f, "working": working.display().to_string(), "status": status,
                           "working_sha256": working_sha, "upstream_sha256": upstream_sha }));
    }
    let mut out_forks = Vec::new();
    for f in ledger(config, name)?.fork {
        let copy_path = if f.kind == "skill" { working_copy(root, config, &k, "skill", &f.kit_file)? } else { config.join(&f.copy) };
        let copy_sha_now = if copy_path.exists() { Some(working_hash(&f.kind, &copy_path)?) } else { None };
        let upstream_now = upstream_of(&f.kind, &f.kit_file);
        out_forks.push(json!({ "kind": f.kind, "kit_file": f.kit_file, "copy": copy_path.display().to_string(),
                               "copy_exists": copy_path.exists(), "copy_sha256_then": f.copy_sha256, "copy_sha256_now": copy_sha_now,
                               "upstream_sha256_then": f.upstream_sha256, "upstream_sha256_now": upstream_now,
                               "upstream_changed": upstream_now.as_ref().is_some_and(|n| *n != f.upstream_sha256),
                               "kit_version_then": f.kit_version, "kit_version_now": k.version, "forked_at": f.at, "forked_by": f.by }));
    }
    Ok(json!({ "kit": name, "version": k.version, "upstream": has_upstream, "files": files, "forks": out_forks }))
}

/// What an upgrade does with one program or skill.
#[derive(Debug, PartialEq)]
enum Placement {
    /// The kit is new to bring this file: placed, where nothing of other content sits there.
    Place,
    /// The working copy matches its pristine copy or is absent-but-pristine: it may be
    /// replaced (or there is nothing to do).
    Replace,
    Unchanged,
    /// The working copy differs from what was distributed: never overwritten. `merge`:
    /// whether upstream moved too, so the operator has a real three-way merge to do (where
    /// upstream did not move, the customization already is the newest word).
    Drift(&'static str, bool),
}

impl Placement {
    fn json(&self) -> Value {
        match self {
            Placement::Place => json!({ "action": "place" }),
            Placement::Replace => json!({ "action": "replace" }),
            Placement::Unchanged => json!({ "action": "unchanged" }),
            Placement::Drift(why, merge) => json!({ "action": "drift", "why": why, "merge": merge }),
        }
    }
}

/// Decide from the three versions (working, pristine, new) what may happen to a file that
/// the kit already brought.
fn placement(working: Option<String>, upstream: Option<String>, new: &str) -> Placement {
    let Some(w) = working else {
        return Placement::Drift("the working copy is gone: not recopied; a person restores it or removes what references it", false);
    };
    if w == new {
        return Placement::Unchanged;
    }
    match upstream {
        Some(u) if w == u => Placement::Replace,
        // Without the pristine copy of what the working copy was, there is no telling a
        // customization from an accident, and no baseline to merge against: not overwritten,
        // and what the operator reconciles is the copy against the new version directly.
        None => Placement::Drift("no pristine copy to compare with: not overwritten; reconcile the copy against the new version by hand", true),
        Some(u) if u == new => {
            Placement::Drift("the working copy was customized, and upstream did not change it: it stays as it is, there is nothing to merge", false)
        }
        _ => Placement::Drift(
            "the working copy was customized and upstream changed it: not overwritten; the three-way inputs are the copy, upstream.previous/ and upstream/",
            true,
        ),
    }
}

/// Where the file was already managed and the working copy exists, decide as before; where
/// the kit is new to bring it, it is placed unless other content sits in its way.
fn placement_of(in_old: bool, working: Option<String>, upstream: Option<String>, new: &str) -> Placement {
    if in_old {
        return placement(working, upstream, new);
    }
    match working {
        None => Placement::Place,
        Some(w) if w == new => Placement::Unchanged,
        Some(_) => Placement::Drift("the kit is new to bring this file, and what is already there has other content: not overwritten", false),
    }
}

/// Copy `src` over `dst` as one visible step: copied to a temporary file beside it (fs::copy
/// keeps the permissions, so a program stays executable), then moved over `dst` in one step.
/// A reader never sees half the file, and a link at `dst` is replaced rather than written
/// through.
fn copy_in_place(src: &Path, dst: &Path) -> Result<(), String> {
    let parent = dst.parent().ok_or_else(|| format!("{}: it has no folder", dst.display()))?;
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let tmp = tempfile::Builder::new().prefix(".cpt-copy-").suffix(".tmp").tempfile_in(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    fs::copy(src, tmp.path()).map_err(|e| format!("{}: {e}", tmp.path().display()))?;
    tmp.persist(dst).map_err(|e| format!("{}: {}", dst.display(), e.error))?;
    Ok(())
}

/// Whether the kit's pristine-copy bookkeeping is in a state an interrupted upgrade left
/// behind — and going on would compare against the wrong baseline or none. Named before any
/// of diff, fork or upgrade reads it.
fn halfway(config: &Path, name: &str) -> Result<(), String> {
    let home = config.join(super::DIR).join(name);
    let up = super::upstream_dir(config, name);
    let next_up = home.join("upstream.next");
    let previous = home.join(super::UPSTREAM_PREVIOUS);
    // The rotation is two moves: upstream/ aside, upstream.next/ into its place. Where the
    // first happened and the second did not, upstream/ is simply gone.
    if !up.is_dir() && (next_up.exists() || previous.exists()) {
        return Err(format!(
            "kit {name}: the pristine copy is missing but {} remains: a previous upgrade stopped inside the rotation. \
             To finish it: move upstream.next/ to upstream/ where it is still there, then copy upstream/kit.toml over {}; \
             to start over instead, remove upstream.next/ and upstream.previous/ — copies you changed are never overwritten",
            if next_up.exists() { "upstream.next/" } else { "upstream.previous/" },
            home.join("kit.toml").display()
        ));
    }
    // The pristine copy carries the manifest of the version it belongs to. When the two
    // disagree, a previous upgrade stopped between rotating the pristine copy and writing
    // the manifest.
    if up.is_dir() {
        let installed = super::installed(config, name).map(|k| k.version);
        let up_version = cpt_client::files::read_text_at_most(&up.join("kit.toml"), crate::ext::MAX_CONFIG_TEXT as u64)
            .ok()
            .and_then(|t| super::parse(&t).ok())
            .map(|u| u.version);
        if up_version != installed {
            let recovery = match (up_version, installed) {
                (Some(u), Some(i)) if u > i => format!(
                    "the rotation finished but the manifest did not: finish it by copying {} over {}",
                    up.join("kit.toml").display(),
                    home.join("kit.toml").display()
                ),
                _ => "the pristine copy is not the installed version's: remove the upstream/ folder of the kit and run the upgrade again; copies you changed are never overwritten".to_owned(),
            };
            return Err(format!(
                "kit {name}: the pristine copy is version {:?} but the kit is installed at {:?}: a previous upgrade stopped halfway; {recovery}",
                up_version, installed
            ));
        }
    }
    Ok(())
}

/// What an upgrade without a directory moves to: the newest version past the installed one
/// the kit's origin index claims. The search is all that has happened yet — carrying the
/// artifact is the decider's to allow, so the candidate answers with everything a decision
/// wants to know (index, version, the claimed hash). `None` when the installed version is
/// the newest the index claims of this kit, or the kit names no origin (an install from a
/// folder carries none).
pub fn newer_in_index(config: &Path, name: &str, accepted: &crate::ext::Accepted) -> Result<Option<Value>, String> {
    let home = config.join(super::DIR).join(name);
    let origin_path = home.join(super::index::ORIGIN_FILE);
    let text = match cpt_client::files::read_text_at_most(&origin_path, 4096) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "kit {name} names no index it came from (no {} in its home): upgrade it as cpt kit upgrade {name} <dir>, or install it from an index first",
                super::index::ORIGIN_FILE
            ));
        }
        Err(e) => return Err(format!("{}: {e}", origin_path.display())),
    };
    let origin: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", origin_path.display()))?;
    let index = origin["index"]
        .as_str()
        .filter(|i| crate::name::check("index", i).is_ok())
        .ok_or_else(|| format!("{}: an origin record names its index", origin_path.display()))?;
    let old = installed_kit(config, name)?;
    let found = super::index::search(config, index, name, accepted)?;
    let mut best: Option<(u32, String)> = None;
    for c in found.as_array().cloned().unwrap_or_default() {
        if c["name"].as_str() != Some(name) {
            continue;
        }
        let Some(version) = c["version"].as_u64().and_then(|v| u32::try_from(v).ok()).filter(|v| *v > old.version) else { continue };
        // search has already shaped every candidate (its hash is 64 lowercase hex digits, or the search itself errored).
        let Some(sha256) = c["sha256"].as_str().map(str::to_owned) else { continue };
        if best.as_ref().is_none_or(|(v, _)| version > *v) {
            best = Some((version, sha256));
        }
    }
    Ok(best.map(|(version, sha256)| json!({ "index": index, "name": name, "version": version, "sha256": sha256, "from_version": old.version })))
}

/// `cpt kit upgrade <name> <dir>`: move an installed kit to the version in `dir`, without
/// breaking a pin in use or overwriting a copy the operator changed.
pub fn upgrade(root: Option<&Path>, config: &Path, name: &str, dir: &Path, by: &str) -> Result<Value, String> {
    let old = installed_kit(config, name)?;
    let (new, _) = super::load(dir)?;
    if new.name != name {
        return Err(format!("{} is kit {:?}, not {name:?}", dir.join("kit.toml").display(), new.name));
    }
    if new.version <= old.version {
        return Err(format!("kit {name} is at version {} and this is {}: an upgrade moves to a later version", old.version, new.version));
    }
    halfway(config, name)?;
    let home = config.join(super::DIR).join(name);
    let up = super::upstream_dir(config, name);
    let has_upstream = up.is_dir();

    // Plan first: reads only, nothing written yet.
    struct ProcPlan {
        process: String,
        kit_file: String,
        sha: String,
        /// What the distributed version of this process reads as (the pristine copy's, the
        /// working file's where there is no pristine copy): the pin an upgrade moves on from.
        distributed_sha: Option<String>,
        placed: Option<(String, PathBuf)>,
    }
    let mut proc_plans = Vec::new();
    for f in &new.processes {
        let source = dir.join(f);
        let sha = sha_file(&source)?;
        let text = cpt_client::files::read_text_at_most(&source, crate::ext::MAX_CONFIG_TEXT as u64).map_err(|e| format!("{}: {e}", source.display()))?;
        let process = crate::process::Process::parse(&text).map_err(|e| format!("{f}: {e}"))?.name;
        let upstream_sha = if has_upstream { sha_file(&up.join(f)).ok() } else { None };
        let same_as_upstream = upstream_sha.as_deref() == Some(sha.as_str());
        if same_as_upstream {
            proc_plans.push(ProcPlan { process, kit_file: f.clone(), sha, distributed_sha: upstream_sha, placed: None });
            continue;
        }
        let base = Path::new(f).file_name().and_then(|b| b.to_str()).ok_or("a process file has no name")?;
        let stem = base.strip_suffix(".toml").unwrap_or(base);
        let natural = config.join(crate::process::DIR).join(base);
        // Where nothing holds the natural name yet (a process the kit is new to bring, or
        // one already there with this content), it takes its natural name: no pin can break,
        // no file is written. Where the name holds other content — the pin in use, the
        // operator's own declaration — the new version is a file of its own, pinned as a
        // shadow and promoted when it has been right long enough. Never in place.
        let natural_sha = sha_file(&natural).ok();
        if natural_sha.as_deref() == Some(sha.as_str()) {
            proc_plans.push(ProcPlan { process, kit_file: f.clone(), sha, distributed_sha: upstream_sha.or(natural_sha), placed: None });
            continue;
        }
        let placed = if natural_sha.is_none() { base.to_owned() } else { format!("{stem}.{}.toml", &sha[..12]) };
        let target = config.join(crate::process::DIR).join(&placed);
        if target.exists() && sha_file(&target).ok().as_deref() != Some(sha.as_str()) {
            return Err(format!("{} exists with other content: cpt does not overwrite the operator's declaration", target.display()));
        }
        proc_plans.push(ProcPlan { process, kit_file: f.clone(), sha, distributed_sha: upstream_sha.or(natural_sha), placed: Some((placed, target)) });
    }
    struct ProgPlan {
        kit_file: String,
        sha: String,
        target: PathBuf,
        placement: Placement,
    }
    let mut prog_plans = Vec::new();
    let old_programs = super::managed_programs(&old);
    for f in &super::managed_programs(&new) {
        let sha = sha_file(&dir.join(f))?;
        let target = home.join(f);
        let working = sha_file(&target).ok();
        let upstream = if has_upstream { sha_file(&up.join(f)).ok() } else { None };
        let in_old = old_programs.iter().any(|p| p == f);
        let placement = placement_of(in_old, working, upstream, &sha);
        prog_plans.push(ProgPlan { kit_file: f.clone(), sha, target, placement });
    }
    struct SkillPlan {
        rel: String,
        sha: String,
        target: PathBuf,
        placement: Placement,
    }
    let mut skill_plans = Vec::new();
    for f in &new.skills {
        let rel = f.trim_end_matches('/').to_owned();
        let sha = crate::skills::fingerprint(&dir.join(&rel)).map_err(|e| format!("skill {f}: {e}"))?.1;
        let target = working_copy(root, config, &new, "skill", &rel)?;
        let working = if target.exists() { Some(crate::skills::fingerprint(&target)?.1) } else { None };
        let upstream = if has_upstream { crate::skills::fingerprint(&up.join(&rel)).ok().map(|(_, s)| s) } else { None };
        let in_old = old.skills.iter().any(|s| s.trim_end_matches('/') == rel);
        skill_plans.push(SkillPlan { rel: rel.clone(), sha: sha.clone(), target, placement: placement_of(in_old, working, upstream, &sha) });
    }

    // A compartment pinning a fork's copy of a process follows the merge track for it, not
    // upstream's: the copies (base names) of the ledger's process forks.
    let fork_copies: Vec<String> = ledger(config, name)?
        .fork
        .iter()
        .filter(|f| f.kind == "process")
        .filter_map(|f| Path::new(&f.copy).file_name().map(|b| b.to_string_lossy().into_owned()))
        .collect();

    // Which compartments pin which process, read once for the whole upgrade. A shadow
    // proposal is for a compartment whose pin is the distributed version being replaced:
    // one pinning its own fork or declaration follows its own customization, not upstream.
    let mut pinners: Vec<(String, String, String)> = Vec::new();
    if let Some(root) = root {
        for (c, cdir) in crate::run::compartments(root)? {
            let label = cpt_client::files::read_text_at_most(&cdir.join(crate::label::LABEL_FILE), crate::ext::MAX_CONFIG_TEXT as u64)
                .ok()
                .and_then(|t| toml::from_str::<toml::Value>(&t).ok());
            if let Some(procs) = label.as_ref().and_then(|v| v.get("process")).and_then(|p| p.as_table()) {
                for (pname, u) in procs {
                    let pin = u.get("sha256").and_then(|s| s.as_str());
                    let file = u.get("file").and_then(|f| f.as_str());
                    if let (Some(sha), Some(file)) = (pin, file) {
                        if !fork_copies.iter().any(|fc| fc == file) {
                            pinners.push((c.as_str().to_owned(), pname.clone(), sha.to_owned()));
                        }
                    }
                }
            }
        }
    }

    // Write. The pristine copy of the new version is built first, so a fault in reading the
    // kit fails before anything of the operator's moves; the rotation and the manifest come
    // last, in the order the halfway check at the top of this function can name.
    let next_up = home.join("upstream.next");
    if next_up.exists() {
        fs::remove_dir_all(&next_up).map_err(|e| format!("{}: {e}", next_up.display()))?;
    }
    super::copy_upstream(dir, &next_up, &new)?;

    let mut wrote: Vec<String> = Vec::new();
    let mut processes_out = Vec::new();
    for p in &proc_plans {
        let mut shadow_proposals = Vec::new();
        if let Some((placed, target)) = &p.placed {
            if !target.exists() {
                copy_in_place(&dir.join(&p.kit_file), target)?;
            }
            wrote.push(target.display().to_string());
            if let Some(dist) = &p.distributed_sha {
                for (c, pname, sha) in &pinners {
                    if pname == &p.process && sha == dist {
                        shadow_proposals.push(json!({ "compartment": c, "shadow": { "file": placed, "sha256": p.sha } }));
                    }
                }
            }
        }
        processes_out.push(json!({ "process": p.process, "kit_file": p.kit_file, "sha256": p.sha,
                                   "action": if p.placed.is_some() { "place" } else { "unchanged" },
                                   "file": p.placed.as_ref().map(|(f, _)| f.clone()), "shadow_proposals": shadow_proposals }));
    }
    let mut programs_out = Vec::new();
    for p in &prog_plans {
        if matches!(p.placement, Placement::Replace | Placement::Place) {
            copy_in_place(&dir.join(&p.kit_file), &p.target)?;
            wrote.push(p.target.display().to_string());
        }
        let mut o = p.placement.json();
        o["kit_file"] = json!(p.kit_file);
        o["sha256"] = json!(p.sha);
        o["target"] = json!(p.target.display().to_string());
        programs_out.push(o);
    }
    // The pins of the kit's own source entries follow a program whose content is now the
    // new one (placed or replaced, or already the new content), but only where the entry
    // still pins what install pinned: an entry the operator changed is theirs.
    let mut sources_out = Vec::new();
    let sources_path = config.join(crate::matter::SOURCES_FILE);
    let sources_text = match cpt_client::files::read_text_at_most(&sources_path, crate::ext::MAX_CONFIG_TEXT as u64) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", sources_path.display())),
    };
    let mut sources: toml::Table = toml::from_str(&sources_text).map_err(|e| format!("{}: {e}", sources_path.display()))?;
    let mut sources_changed = false;
    for (id, entry) in &new.source {
        let prog = entry["command"].as_array().and_then(|c| c.first()).and_then(|p| p.as_str()).unwrap_or_default();
        let target = home.join(prog);
        let Some(plan) = prog_plans.iter().find(|p| p.target == target && !matches!(p.placement, Placement::Drift(..))) else { continue };
        let new_sha = plan.sha.clone();
        if let Some(toml::Value::Table(e)) = sources.get_mut("source").and_then(|t| t.get_mut(id)) {
            let pins_here =
                e.get("command").and_then(|c| c.as_array()).and_then(|c| c.first()).and_then(|p| p.as_str()) == Some(target.display().to_string().as_str());
            let pin_now = e.get("sha256").and_then(|s| s.as_str()).map(str::to_owned);
            let old_sha = sha_file(&up.join(prog)).ok();
            if pins_here && pin_now.is_some() && pin_now == old_sha && pin_now.as_deref() != Some(new_sha.as_str()) {
                e.insert("sha256".into(), toml::Value::String(new_sha.clone()));
                sources_changed = true;
                sources_out.push(json!({ "source": id, "sha256": new_sha, "updated": true }));
            } else {
                let why = if has_upstream {
                    "the entry was changed since install: its pin is the operator's"
                } else {
                    "no pristine copy to tell whether the entry is as install pinned it: its pin is left as it is"
                };
                sources_out.push(json!({ "source": id, "updated": false, "why": why }));
            }
        }
    }
    // A source the new version no longer brings is not removed either: its entry keeps
    // running what it pinned, and dropping it is the operator's narrowing step.
    for id in old.source.keys() {
        if !new.source.contains_key(id) {
            sources_out.push(
                json!({ "source": id, "removed": true, "why": "the kit no longer brings this source; its entry in sources.toml is the operator's to remove" }),
            );
        }
    }
    if sources_changed {
        let text = toml::to_string(&sources).map_err(|e| e.to_string())?;
        cpt_client::files::replace(&sources_path, text.as_bytes()).map_err(|e| format!("{}: {e}", sources_path.display()))?;
        wrote.push(sources_path.display().to_string());
    }
    let mut skills_out = Vec::new();
    for s in &skill_plans {
        if matches!(s.placement, Placement::Replace | Placement::Place) {
            // The copy being replaced matches the pristine one still kept in the old
            // upstream, so nothing the operator wrote is lost here.
            if s.target.exists() {
                fs::remove_dir_all(&s.target).map_err(|e| format!("{}: {e}", s.target.display()))?;
            }
            crate::skills::copy_to(&dir.join(&s.rel), &s.target)?;
            wrote.push(s.target.display().to_string());
        }
        let mut o = s.placement.json();
        o["skill"] = json!(s.rel);
        o["sha256"] = json!(s.sha);
        o["target"] = json!(s.target.display().to_string());
        skills_out.push(o);
    }
    // What the new version dropped: never removed under the operator (a pin may use it, a
    // customization may live in it), but named so nothing quietly orphans.
    let mut removed_out = Vec::new();
    for f in old.processes.iter().filter(|f| !new.processes.contains(f)) {
        let working = working_copy(root, config, &new, "process", f)?;
        removed_out.push(json!({ "kind": "process", "kit_file": f, "working": working.display().to_string(), "present": working.exists(),
                                 "why": "the kit no longer brings this process; the file stays — a pin may use it — and removing it is the operator's" }));
    }
    for f in old_programs.iter().filter(|f| !super::managed_programs(&new).contains(f)) {
        let working = home.join(f);
        removed_out.push(json!({ "kind": "program", "kit_file": f, "working": working.display().to_string(), "present": working.exists(),
                                 "why": "the kit no longer brings this program; the file stays and removing it is the operator's" }));
    }
    for f in old.skills.iter().map(|s| s.trim_end_matches('/').to_owned()).filter(|f| !new.skills.iter().any(|s| s.trim_end_matches('/') == f)) {
        let working = working_copy(root, config, &new, "skill", &f)?;
        removed_out.push(json!({ "kind": "skill", "kit_file": f, "working": working.display().to_string(), "present": working.exists(),
                                 "why": "the kit no longer brings this skill; the copy stays — a customization may live in it — and removing it is the operator's" }));
    }

    // Last: the pristine copy rotates and the manifest is written, the two steps the halfway
    // check at the top can recover. kit.toml inside the pristine copy is already the new
    // one, so finishing an interrupted rotation is copying it over the manifest.
    let previous = home.join(super::UPSTREAM_PREVIOUS);
    if has_upstream {
        if previous.exists() {
            fs::remove_dir_all(&previous).map_err(|e| format!("{}: {e}", previous.display()))?;
        }
        fs::rename(&up, &previous).map_err(|e| format!("{}: {e}", previous.display()))?;
    }
    fs::rename(&next_up, &up).map_err(|e| format!("{}: {e}", up.display()))?;
    let manifest = cpt_client::files::read_text_at_most(&dir.join("kit.toml"), crate::ext::MAX_CONFIG_TEXT as u64)
        .map_err(|e| format!("{}: {e}", dir.join("kit.toml").display()))?;
    cpt_client::files::replace(&home.join("kit.toml"), manifest.as_bytes()).map_err(|e| format!("{}: {e}", home.join("kit.toml").display()))?;
    // The upgraded artifact's origin follows it: newer versions of this kit are looked for
    // where this one came from.
    super::index::copy_origin_in(dir, &home)?;
    if let Some(root) = root {
        audit::append(
            root,
            &json!({ "tool": "cpt kit", "access": "kit", "allowed": true, "event": "upgrade", "kit": name, "from": old.version, "to": new.version,
                     "kit_sha256": audit::sha256_hex(manifest.as_bytes()), "wrote": wrote, "by": by }),
        )?;
    }
    let drifted = programs_out.iter().chain(skills_out.iter()).filter(|x| x["action"] == "drift").count();
    let merges = programs_out.iter().chain(skills_out.iter()).filter(|x| x["action"] == "drift" && x["merge"] == true).count();
    let proposals_any = processes_out.iter().any(|p| p["shadow_proposals"].as_array().is_some_and(|s| !s.is_empty()));
    let mut steps: Vec<String> = Vec::new();
    if proposals_any {
        steps.push("pin the new processes as shadows where they are proposed (the shadow_proposals)".to_owned());
    }
    if merges > 0 {
        steps.push(format!("merge what upstream moved: cpt kit diff {name}; the three-way inputs are the copy, upstream.previous/ and upstream/"));
    }
    steps.push(format!("cpt ext accept; the kit's requests may have changed: cpt kit status {name}"));
    let next = steps.join("; then ");
    Ok(json!({ "kit": name, "from": old.version, "to": new.version, "processes": processes_out, "programs": programs_out, "skills": skills_out,
               "sources": sources_out, "removed": removed_out, "wrote": wrote, "drifted": drifted, "next": next }))
}
