//! Kits: a way of working, packaged (a "software factory": issue → PR → CI → merge).
//!
//! A kit is a folder with `kit.toml` (`cpt.kit/1`, or `cpt.kit/2`, which may also say which
//! definitions it needs). It brings two kinds of things:
//!
//! * **What cannot grant**, which `cpt kit install` puts in place: process declarations
//!   (they only narrow) and pinned sources (programs that compute facts in cpt's box). They
//!   land in governed places (`processes/`, `sources.toml`, `kits/`), so nothing runs on its
//!   own until the person accepts the change (`cpt ext accept`).
//! * **What would grant**, which it only *requests*: label tables (recipes, intakes, the
//!   process pins), connection settings (a connector's `effects`) and autonomy rules. cpt
//!   never writes them; `cpt kit status` shows each request, whether the person's files
//!   already say it, and the exact text to adopt. A kit never grants.
//!
//! A kit may also bring **skills** (`skills = ["skills/fix-ci"]`, folders of the kit named as
//! they are placed: `skills/<name>` or `skills-<agent>/<name>`). They are knowledge, and go
//! to `common/knowledge/` (see [`crate::skills`]): every compartment's sessions get them at
//! their next launch. Like the rest, one of the same name with other content is not
//! overwritten.
//!
//! A `cpt.kit/2` kit may say which **definitions** (see [`crate::defs`]) it needs in a
//! compartment, by type, each `required` or `optional` (`[requires]`). It brings no
//! definitions: they are each compartment's own data, which the compartment adds itself
//! (`cpt def add`). Installing records the requirements with the kit; `cpt kit status
//! --compartment <c>` says, reading only, which of those types `c` has. cpt checks only the
//! shape of a type name and never reads what a type means.

use crate::audit;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const SCHEMA: &str = "cpt.kit/1";
/// `cpt.kit/1` with `[requires]`.
pub const SCHEMA_2: &str = "cpt.kit/2";
/// `cpt.kit/2` with `[uses]`.
pub const SCHEMA_3: &str = "cpt.kit/3";
pub const DIR: &str = "kits";
mod customize;
pub mod index;
mod lifecycle;
mod overview;
pub use customize::{diff, fork, newer_in_index, upgrade};
pub(crate) use lifecycle::check_install;
pub use lifecycle::relocate;
pub use overview::overview;
pub(crate) use overview::{configured, scoped};
/// The most definition types a kit may require.
pub const MAX_REQUIRES: usize = 32;
pub use cpt_services::uses::{Need, MAX_WHY};
use cpt_services::uses::{Use, MAX_DECLARED};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Kit {
    pub schema: String,
    pub name: String,
    pub version: u32,
    #[serde(default)]
    pub description: Option<String>,
    /// Process declarations in the kit's folder (relative paths).
    #[serde(default)]
    pub processes: Vec<String>,
    /// Sources: as in sources.toml, with `command[0]` a program in the kit's folder.
    #[serde(default)]
    pub source: BTreeMap<String, toml::Table>,
    #[serde(default)]
    pub request: Request,
    /// Skill folders of the kit, each placed at the same path in `common/knowledge/`.
    #[serde(default)]
    pub skills: Vec<String>,
    /// Programs of the kit (connector helpers and other governed programs), placed under
    /// `<config>/kits/<name>/` at the same relative path. They are not sources: cpt does
    /// not run them as fact programs.
    #[serde(default)]
    pub programs: Vec<String>,
    /// From `cpt.kit/2` on: the definition types the kit needs in a compartment.
    #[serde(default)]
    pub requires: Option<BTreeMap<String, Requirement>>,
    /// From `cpt.kit/3` on: the contracts the kit's programs use of other extensions. Shown
    /// only; what lets them is `[cpt.uses]` in `<config>/ext/<kit>.toml`, which the person writes.
    #[serde(default)]
    pub uses: Option<BTreeMap<String, KitUse>>,
}

/// One `[uses.<name>]`: no provider, which is the person's to name.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct KitUse {
    pub contract: String,
    pub need: Need,
    #[serde(default)]
    pub why: Option<String>,
}

/// One entry of `[requires]`: `"cpt.<type>/<n>" = { need = "required", why = "..." }`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub need: Need,
    #[serde(default)]
    pub why: Option<String>,
}

/// `kit.toml`'s text as a kit: a known schema, and `[requires]` (from `cpt.kit/2` on) and
/// `[uses]` (from `cpt.kit/3` on) well formed.
pub fn parse(text: &str) -> Result<Kit, String> {
    let k: Kit = toml::from_str(text).map_err(|e| format!("kit.toml: {e}"))?;
    if k.uses.is_some() && matches!(k.schema.as_str(), SCHEMA | SCHEMA_2) {
        return Err(format!("kit.toml: [uses] is {SCHEMA_3}; this kit says schema = {:?}", k.schema));
    }
    match k.schema.as_str() {
        SCHEMA => {
            if k.requires.is_some() {
                return Err(format!("kit.toml: [requires] is {SCHEMA_2}; this kit says schema = {SCHEMA:?}"));
            }
        }
        SCHEMA_2 | SCHEMA_3 => {
            let rs = k.requires.as_ref().map(BTreeMap::len).unwrap_or(0);
            if rs > MAX_REQUIRES {
                return Err(format!("kit.toml: [requires] lists at most {MAX_REQUIRES} definition types; this one lists {rs}"));
            }
            for (kind, r) in k.requires.iter().flatten() {
                if !crate::defs::type_ok(kind) {
                    return Err(format!(
                        "kit.toml: requires {kind:?}: a definition type cpt.<type>/<version>, the type lowercase letters, digits and '-' (e.g. cpt.glossary/1)"
                    ));
                }
                if r.why.as_ref().is_some_and(|w| w.len() > MAX_WHY || w.contains(['\n', '\r'])) {
                    return Err(format!("kit.toml: requires {kind:?}: why is one line of at most {MAX_WHY} bytes"));
                }
            }
        }
        other => return Err(format!("kit.toml: schema is {SCHEMA:?}, {SCHEMA_2:?} or {SCHEMA_3:?}, not {other:?}")),
    }
    let us = k.uses.as_ref().map_or(0, BTreeMap::len);
    if us > MAX_DECLARED {
        return Err(format!("kit.toml: [uses] lists at most {MAX_DECLARED}; this one lists {us}"));
    }
    if us > 0 {
        // Its uses are let by ext/<kit>.toml, so the kit's name has to be an extension's.
        crate::name::check("kit with [uses]", &k.name).map_err(|e| format!("kit.toml: {e}"))?;
    }
    for (name, u) in k.uses.iter().flatten() {
        crate::store::use_ok(name, &u.contract, u.why.as_deref()).map_err(|e| format!("kit.toml: {e}"))?;
    }
    Ok(k)
}

/// The requirements of `k`, as JSON (empty for a `cpt.kit/1` kit).
fn requires_json(k: &Kit) -> Value {
    json!(k.requires.iter().flatten().map(|(kind, r)| json!({ "type": kind, "need": r.need, "why": r.why })).collect::<Vec<_>>())
}

/// The uses of `k`, as JSON (empty before `cpt.kit/3`).
fn uses_json(k: &Kit) -> Value {
    json!(k.uses.iter().flatten().map(|(name, u)| json!({ "use": name, "contract": u.contract, "need": u.need, "why": u.why })).collect::<Vec<_>>())
}

/// What the kit asks the person to grant, as the text of each file.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// Tables of a compartment's label (`[recipe.fix]`, `[intake.issues]`).
    #[serde(default)]
    pub label: Option<String>,
    /// Tables of connections.toml (`[github] effects = {...}`).
    #[serde(default)]
    pub connections: Option<String>,
    /// Rules of autonomy.toml (`[[rule]] decision = "act" ...`).
    #[serde(default)]
    pub autonomy: Option<String>,
}

pub(crate) fn rel_ok(p: &str) -> bool {
    let p = Path::new(p);
    !p.as_os_str().is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// The file `rel` of the kit in `dir`, refusing links that escape the kit's folder: what a
/// kit brings is copied by content, and a link to a file outside would copy that file in.
/// Links inside the kit's folder resolve there and are taken as the file they name.
pub(crate) fn inside(dir: &Path, rel: &str) -> Result<PathBuf, String> {
    let p = dir.join(rel);
    let real = p.canonicalize().map_err(|e| format!("{rel}: {e}"))?;
    let home = dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))?;
    if !real.starts_with(&home) {
        return Err(format!("{rel} is a link out of the kit's folder: a kit carries its files, not links to others"));
    }
    Ok(real)
}

fn reserved_kit_path(rel: &str) -> bool {
    let first = Path::new(rel).components().next().and_then(|c| c.as_os_str().to_str()).unwrap_or("");
    matches!(first, "kit.toml" | "upstream" | "upstream.previous" | "upstream.next" | "origin.json")
}

/// The kit in `dir`, checked: its declarations pass `cpt process check`, its programs are
/// in its folder, its requests are TOML.
pub fn load(dir: &Path) -> Result<(Kit, Value), String> {
    let manifest_path = inside(dir, "kit.toml")?;
    let text = cpt_client::files::read_text_at_most(&manifest_path, crate::ext::MAX_CONFIG_TEXT as u64)
        .map_err(|e| format!("{}: {e}", dir.join("kit.toml").display()))?;
    let k = parse(&text)?;
    if !crate::process::name_ok(&k.name) {
        return Err("kit.toml: name is names of lowercase letters, digits, '-' and '_' joined by '.', at most 63".into());
    }
    let mut processes = Vec::new();
    let mut declarations = Vec::new();
    let mut basenames = std::collections::BTreeSet::new();
    for f in &k.processes {
        if !rel_ok(f) {
            return Err(format!("kit.toml: process {f:?} is a path in the kit's folder, without '..'"));
        }
        // Two processes of one kit under one file name would overwrite each other where they
        // are placed (processes/ is flat).
        let base = Path::new(f).file_name().ok_or_else(|| format!("kit.toml: process {f:?} has no file name"))?;
        if !basenames.insert(base.to_owned()) {
            return Err(format!("kit.toml: two processes are named {}: give them different file names", base.to_string_lossy()));
        }
        let real = inside(dir, f)?;
        let t = cpt_client::files::read_text_at_most(&real, crate::ext::MAX_CONFIG_TEXT as u64).map_err(|e| format!("{f}: {e}"))?;
        let r = crate::process::check(&t, None)?;
        if !r.ok {
            return Err(format!("{f}: {}", r.failed.join("; ")));
        }
        declarations.push((f.clone(), r.sha256.clone(), crate::process::Process::parse(&t)?));
        processes.push(json!({ "file": f, "process": r.process, "version": r.version, "sha256": r.sha256 }));
    }
    let mut sources = Vec::new();
    for (id, s) in &k.source {
        if !crate::process::name_ok(id) {
            return Err(format!("kit.toml: source {id:?}: names of lowercase letters, digits, '-' and '_' joined by '.', at most 63"));
        }
        let prog = s
            .get("command")
            .and_then(|c| c.as_array())
            .and_then(|c| c.first())
            .and_then(|p| p.as_str())
            .ok_or_else(|| format!("source '{id}': command = [\"<program in the kit>\", ...]"))?;
        if !rel_ok(prog) || reserved_kit_path(prog) {
            return Err(format!("source '{id}': its program {prog:?} is a path in the kit's folder"));
        }
        if s.contains_key("sha256") {
            return Err(format!("source '{id}': cpt pins the program when it installs it; give no sha256"));
        }
        let real = inside(dir, prog)?;
        let sha = crate::runtime::sha256_file(&real).map_err(|e| format!("source '{id}': {e}"))?;
        sources.push(json!({ "source": id, "program": prog, "sha256": sha }));
    }
    for (what, t) in [("label", &k.request.label), ("connections", &k.request.connections), ("autonomy", &k.request.autonomy)] {
        if let Some(t) = t {
            toml::from_str::<toml::Table>(t).map_err(|e| format!("kit.toml: request.{what} is not TOML: {e}"))?;
        }
    }
    // Semantic preflight: the requested label must parse once cpt fills the process pins.
    // This catches a role that widens the label (a connection or LLM missing from allow)
    // before the kit is installed and before the broken compartment silently disappears.
    if let Some(t) = &k.request.label {
        let mut v: toml::Value = toml::from_str(t).map_err(|e| format!("kit.toml: request.label is not TOML: {e}"))?;
        if let Some(ps) = v.get_mut("process").and_then(toml::Value::as_table_mut) {
            for (name, u) in ps.iter_mut() {
                let Some(file) = u.get("file").and_then(toml::Value::as_str) else { continue };
                if let Some((_, sha, _)) = declarations.iter().find(|(f, _, _)| Path::new(f).file_name().is_some_and(|b| b == Path::new(file))) {
                    let bad_pin = u.get("sha256").and_then(toml::Value::as_str).is_none_or(|x| cpt_client::sha256_pin(x).is_none());
                    if bad_pin {
                        u.as_table_mut()
                            .ok_or_else(|| format!("kit.toml: request.label process '{name}' is not a table"))?
                            .insert("sha256".into(), toml::Value::String(sha.clone()));
                    }
                }
            }
        }
        let filled = toml::to_string(&v).map_err(|e| e.to_string())?;
        crate::label::Label::parse(&format!("compartment = \"kit-check\"\n{filled}"))
            .map_err(|e| format!("kit.toml: request.label, with its process pins filled: {e}"))?;
    }
    // A connector program inside the kit must be one of its installed programs, and every
    // write a process may ask of a connector the kit declares must have an effect entry.
    if let Some(t) = &k.request.connections {
        let conns: toml::Value = toml::from_str(t).map_err(|e| format!("kit.toml: request.connections is not TOML: {e}"))?;
        let prefix = format!("<config>/kits/{}/", k.name);
        if let Some(cs) = conns.as_table() {
            for (cname, c) in cs {
                // A kit may complete a connector the operator already declared, so effects
                // alone still make its part connector-shaped.
                if c.get("kind").and_then(toml::Value::as_str) != Some("connector") && c.get("effects").is_none() {
                    continue;
                }
                if let Some(args) = c.get("args").and_then(toml::Value::as_array) {
                    for a in args.iter().filter_map(toml::Value::as_str) {
                        if let Some(rel) = a.strip_prefix(&prefix) {
                            if !k.programs.iter().any(|p| p == rel) {
                                return Err(format!(
                                    "kit.toml: connector '{cname}' uses {a:?}, but {rel:?} is not in programs = [...], so install would not place it"
                                ));
                            }
                        }
                    }
                }
                for (_, _, p) in &declarations {
                    for st in p.state.values() {
                        for a in &st.actions {
                            let Some((cn, tool)) = a.tool.split_once(':') else { continue };
                            if cn != cname {
                                continue;
                            }
                            let effects = c.get("effects").and_then(toml::Value::as_table);
                            let covered = effects.is_some_and(|es| es.keys().any(|p| cpt_core::pattern::matches(p, tool)));
                            if !covered {
                                return Err(format!(
                                    "kit.toml: process '{}' may ask for {}, but connector '{cname}' declares no effect covering '{tool}'",
                                    p.name, a.tool
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    let mut programs = Vec::new();
    for f in &k.programs {
        if !rel_ok(f) || reserved_kit_path(f) {
            return Err(format!("kit.toml: program {f:?} is a path in the kit's folder, without '..'"));
        }
        let real = inside(dir, f)?;
        let sha = crate::runtime::sha256_file(&real).map_err(|e| format!("program {f}: {e}"))?;
        programs.push(json!({ "program": f, "sha256": sha }));
    }
    let mut skills = Vec::new();
    for f in &k.skills {
        if !crate::skills::knowledge_path_ok(f) {
            return Err(format!("kit.toml: skill {f:?} is skills/<name> or skills-<agent>/<name>, a folder of the kit"));
        }
        let real = inside(dir, f)?;
        if !real.is_dir() {
            return Err(format!("kit.toml: skill {f:?} is not a folder of the kit"));
        }
        let (files, sha) = crate::skills::fingerprint(&dir.join(f)).map_err(|e| format!("skill {f}: {e}"))?;
        skills.push(json!({ "skill": f, "files": files.len(), "sha256": sha }));
    }
    let info = json!({ "kit": k.name, "version": k.version, "description": k.description, "processes": processes, "sources": sources, "skills": skills, "programs": programs, "requires": requires_json(&k), "uses": uses_json(&k) });
    Ok((k, info))
}

pub(crate) fn installed_dir(config: &Path, name: &str) -> PathBuf {
    config.join(DIR).join(name)
}

/// The pristine copy of what a kit brought, kept inside its home so the working copies can
/// always be compared with what was distributed (`upstream/`, and one generation back in
/// `upstream.previous/` after an upgrade). cpt-managed: only install and upgrade write it.
pub(crate) const UPSTREAM: &str = "upstream";
pub(crate) const UPSTREAM_PREVIOUS: &str = "upstream.previous";

pub(crate) fn upstream_dir(config: &Path, name: &str) -> PathBuf {
    installed_dir(config, name).join(UPSTREAM)
}

/// Every program file the kit manages: its `programs`, and each source's program (install
/// places and pins a source's `command[0]` whether or not it is also in `programs`).
pub(crate) fn managed_programs(k: &Kit) -> Vec<String> {
    let mut out: Vec<String> = k.programs.clone();
    for s in k.source.values() {
        if let Some(prog) = s["command"].as_array().and_then(|c| c.first()).and_then(|p| p.as_str()) {
            if !out.iter().any(|p| p == prog) {
                out.push(prog.to_owned());
            }
        }
    }
    out
}

/// Copy what the kit manages (its manifest, processes, programs and skills, each at its
/// path in the kit) from the kit's folder `dir` into `dst`, as distributed.
pub(crate) fn copy_upstream(dir: &Path, dst: &Path, k: &Kit) -> Result<(), String> {
    let mut managed: Vec<String> = vec!["kit.toml".to_owned()];
    managed.extend(k.processes.iter().cloned());
    managed.extend(managed_programs(k));
    for f in &managed {
        let target = dst.join(f);
        if let Some(p) = target.parent() {
            fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        fs::copy(dir.join(f), &target).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    for f in &k.skills {
        crate::skills::copy_to(&dir.join(f), &dst.join(f.trim_end_matches('/')))?;
    }
    Ok(())
}

/// The kit installed under this name, if its manifest is there and reads.
pub fn installed(config: &Path, name: &str) -> Option<Kit> {
    cpt_client::files::read_text_at_most(&installed_dir(config, name).join("kit.toml"), crate::ext::MAX_CONFIG_TEXT as u64).ok().and_then(|t| parse(&t).ok())
}

/// Install the kit in `dir`: its declarations into `<config>/processes/`, its programs into
/// `<config>/kits/<name>/`, its sources (pinned) into sources.toml. What would grant is not
/// written. A file of the same name with other content is not overwritten.
pub fn install(root: Option<&Path>, config: &Path, dir: &Path, by: &str) -> Result<Value, String> {
    let (k, info) = load(dir)?;
    check_install(config, &k.name)?;
    // Another version of the same kit is not a reinstall: moving between versions is the
    // upgrade's, so a copy the operator customized is never overwritten by mistake.
    if let Some(have) = installed(config, &k.name) {
        if have.version != k.version {
            return Err(format!(
                "kit {} is installed at version {}; this is version {}: moving between versions is cpt kit upgrade {} <dir>",
                k.name, have.version, k.version, k.name
            ));
        }
    }
    let home = installed_dir(config, &k.name);
    let pdir = config.join(crate::process::DIR);
    fs::create_dir_all(&pdir).map_err(|e| format!("{}: {e}", pdir.display()))?;
    // Check everything before writing anything.
    for f in &k.processes {
        let base = Path::new(f).file_name().ok_or("a process file has no name")?;
        let target = pdir.join(base);
        let new =
            cpt_client::files::read_file_at_most(&dir.join(f), crate::ext::MAX_CONFIG_TEXT as u64).map_err(|e| format!("{}: {e}", dir.join(f).display()))?;
        if target.exists() && cpt_client::files::read_file_at_most(&target, crate::ext::MAX_CONFIG_TEXT as u64).ok().as_deref() != Some(&new[..]) {
            return Err(format!("{} exists with other content: cpt does not overwrite the operator's declaration", target.display()));
        }
    }
    let sources_path = config.join(crate::matter::SOURCES_FILE);
    let sources_text = match cpt_client::files::read_text_at_most(&sources_path, crate::ext::MAX_CONFIG_TEXT as u64) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", sources_path.display())),
    };
    let mut sources: toml::Table = toml::from_str(&sources_text).map_err(|e| format!("{}: {e}", sources_path.display()))?;
    if !k.source.is_empty() && sources.get("source").is_some_and(|s| !s.is_table()) {
        return Err("sources.toml: source must be a table before installing a kit".into());
    }
    let mut entries = toml::Table::new();
    for (id, s) in &k.source {
        let prog = s["command"].as_array().and_then(|c| c.first()).and_then(|p| p.as_str()).unwrap_or_default();
        let target = home.join(prog);
        let mut e = s.clone();
        let mut cmd = e["command"].as_array().cloned().unwrap_or_default();
        cmd[0] = toml::Value::String(target.display().to_string());
        e.insert("command".into(), toml::Value::Array(cmd));
        e.insert("sha256".into(), toml::Value::String(crate::runtime::sha256_file(&dir.join(prog))?));
        toml::Value::Table(e.clone()).try_into::<crate::matter::Source>().map_err(|x| format!("source '{id}': {x}"))?;
        if let Some(old) = sources.get("source").and_then(|t| t.get(id)) {
            if old != &toml::Value::Table(e.clone()) {
                return Err(format!("source '{id}' is in sources.toml already, with other settings: cpt does not overwrite it"));
            }
        }
        entries.insert(id.clone(), toml::Value::Table(e));
    }
    for f in &managed_programs(&k) {
        let target = home.join(f);
        let new_sha = crate::runtime::sha256_file(&dir.join(f))?;
        if target.exists() && crate::runtime::sha256_file(&target).ok().as_deref() != Some(new_sha.as_str()) {
            return Err(format!("{} exists with other content: cpt does not overwrite a program", target.display()));
        }
    }
    // Skills go to common's knowledge: the tree is needed, and one of the same name must be
    // the same skill.
    let common_knowledge = if k.skills.is_empty() {
        None
    } else {
        let root = root.ok_or("the kit brings skills, which go to common/knowledge/: install it inside the managed tree")?;
        let common = crate::run::compartments(root)?
            .into_iter()
            .find(|(c, _)| c.is_common())
            .map(|(_, d)| d)
            .ok_or("the kit brings skills, which go to common/knowledge/, and this tree has no common compartment: run cpt new common in the managed root, then retry the install")?;
        Some(common.join(crate::knowledge::DIR))
    };
    let mut new_skills = Vec::new();
    if let Some(ck) = &common_knowledge {
        for f in &k.skills {
            let target = ck.join(f.trim_end_matches('/'));
            let (_, sha) = crate::skills::fingerprint(&dir.join(f))?;
            if target.exists() {
                if crate::skills::fingerprint(&target).ok().map(|x| x.1) != Some(sha) {
                    return Err(format!("{} exists with other content: cpt does not overwrite a skill", target.display()));
                }
            } else {
                new_skills.push((f.clone(), target));
            }
        }
    }
    // Write.
    let mut wrote = Vec::new();
    for f in &k.processes {
        let base = Path::new(f).file_name().ok_or("a process file has no name")?;
        let target = pdir.join(base);
        fs::copy(dir.join(f), &target).map_err(|e| format!("{}: {e}", target.display()))?;
        wrote.push(target.display().to_string());
    }
    for s in k.source.values() {
        let prog = s["command"].as_array().and_then(|c| c.first()).and_then(|p| p.as_str()).unwrap_or_default();
        let target = home.join(prog);
        if let Some(p) = target.parent() {
            fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        fs::copy(dir.join(prog), &target).map_err(|e| format!("{}: {e}", target.display()))?;
        wrote.push(target.display().to_string());
    }
    for f in &k.programs {
        let target = home.join(f);
        if let Some(p) = target.parent() {
            fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        fs::copy(dir.join(f), &target).map_err(|e| format!("{}: {e}", target.display()))?;
        wrote.push(target.display().to_string());
    }
    for (f, target) in &new_skills {
        crate::skills::copy_to(&dir.join(f), target)?;
        wrote.push(target.display().to_string());
    }
    if !entries.is_empty() {
        let table = sources.entry("source").or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if let toml::Value::Table(t) = table {
            t.extend(entries);
        }
        // Written whole, then put in place: a reader never sees half a file.
        let text = toml::to_string(&sources).map_err(|e| e.to_string())?;
        cpt_client::files::replace(&sources_path, text.as_bytes()).map_err(|e| format!("{}: {e}", sources_path.display()))?;
        wrote.push(sources_path.display().to_string());
    }
    fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
    let manifest = fs::read_to_string(dir.join("kit.toml")).map_err(|e| format!("{}: {e}", dir.join("kit.toml").display()))?;
    fs::write(home.join("kit.toml"), &manifest).map_err(|e| format!("{}: {e}", home.join("kit.toml").display()))?;
    // The pristine copy, so a customized working copy can always be compared with what was
    // distributed. Written from the kit's folder, never from the working copies.
    copy_upstream(dir, &upstream_dir(config, &k.name), &k)?;
    // Where the kit came from, when it is a fetched artifact: the fetch's origin record is
    // copied into the kit's home, so an upgrade knows which index to look for newer versions
    // in. An install from anywhere else leaves an older record standing: it is still the last
    // known provenance of the same content.
    index::copy_origin_in(dir, &home)?;
    if let Some(root) = root {
        audit::append(
            root,
            &json!({ "tool": "cpt kit", "access": "kit", "allowed": true, "event": "install", "kit": k.name, "version": k.version,
                                     "kit_sha256": audit::sha256_hex(manifest.as_bytes()), "wrote": wrote, "by": by }),
        )?;
    }
    // Definitions are each compartment's own: the kit installs none, and its requirements are
    // kept with its manifest; status says per compartment which are there.
    let mut next = if k.requires.as_ref().is_some_and(|r| !r.is_empty()) {
        format!("cpt ext accept (a person), then adopt the requests and add the definitions it needs to each compartment that uses it (cpt def add): cpt kit status {} --compartment <c>", k.name)
    } else {
        "cpt ext accept (a person), then adopt the requests: cpt kit status".to_owned()
    };
    if k.uses.as_ref().is_some_and(|u| !u.is_empty()) {
        next += &format!(
            "; its programs use other extensions, which the person lets in ext/{0}.toml: cpt kit status {0} --compartment <c> says what to write",
            k.name
        );
    }
    Ok(json!({ "installed": info, "wrote": wrote, "next": next }))
}

use crate::merge::says;

/// The requests of an installed kit, each with whether it is adopted and the text to adopt.
/// `compartment`: whose label to compare the label request with.
/// A TOML file the person or the operator keeps, as a value for [`says`] (`{}` when it is
/// not there or does not parse): read bounded, as everything the core reads.
fn file_value(p: &Path) -> toml::Value {
    toml::Value::Table(
        cpt_client::files::read_text_at_most(p, crate::ext::MAX_CONFIG_TEXT as u64).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default(),
    )
}

/// What adopting a kit asks of the person's files: the filled fragments (pins of its
/// declarations embedded in the label one, `<config>` and `<compartment>` replaced), as
/// `status` shows them and `adopt` merges them.
pub struct Fragments {
    pub label: Option<String>,
    pub connections: Option<String>,
    pub autonomy: Option<String>,
}

pub fn fragments(config: &Path, compartment: Option<&crate::intake::Compartment>, k: &Kit, info: &Value) -> Result<Fragments, String> {
    let fill = |t: &str| -> String {
        let t = t.replace("<config>", &config.display().to_string());
        match compartment {
            Some(c) => t.replace("<compartment>", c.id.as_str()),
            None => t,
        }
    };
    // The label: the kit's own tables, and the pins of its declarations (cpt fills the hash).
    let label_text = k.request.label.as_deref().map(fill);
    let mut label: toml::Table = label_text.as_deref().map(toml::from_str).transpose().map_err(|e| e.to_string())?.unwrap_or_default();
    for p in info["processes"].as_array().into_iter().flatten() {
        let mut pin = toml::Table::new();
        let base = Path::new(p["file"].as_str().unwrap_or_default()).file_name().and_then(|b| b.to_str()).unwrap_or_default().to_owned();
        pin.insert("file".into(), toml::Value::String(base));
        pin.insert("sha256".into(), toml::Value::String(p["sha256"].as_str().unwrap_or_default().to_owned()));
        let procs = label.entry("process").or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if let toml::Value::Table(t) = procs {
            t.insert(p["process"].as_str().unwrap_or_default().to_owned(), toml::Value::Table(pin));
        }
    }
    Ok(Fragments {
        label: (!label.is_empty()).then(|| toml::to_string(&label).unwrap_or_default()),
        connections: k.request.connections.as_deref().map(fill),
        autonomy: k.request.autonomy.as_deref().map(fill),
    })
}

/// The rules of a policy request `have` does not say yet, as TOML to propose (`None`: it says
/// them all). A rule the person narrowed is one it says, so it is never asked for again bare.
fn missing_rules(have: &toml::Value, want: &toml::Value) -> Option<String> {
    let missing: Vec<toml::Value> = want
        .get("rule")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|rule| !says(have, &toml::Value::Table(toml::Table::from_iter([("rule".to_owned(), toml::Value::Array(vec![(*rule).clone()]))]))))
        .cloned()
        .collect();
    (!missing.is_empty()).then(|| toml::to_string(&toml::Table::from_iter([("rule".to_owned(), toml::Value::Array(missing))])).unwrap_or_default())
}

/// `state` is where what the person accepted is kept: asked only for a kit with `[uses]`.
pub fn status(root: &Path, config: &Path, state: Option<&Path>, name: &str, compartment: Option<&crate::intake::Compartment>) -> Result<Value, String> {
    status_with(root, config, &mut crate::ext::uses::Inspection::new(state), name, compartment)
}

fn status_with(
    root: &Path,
    config: &Path,
    inspection: &mut crate::ext::uses::Inspection<'_>,
    name: &str,
    compartment: Option<&crate::intake::Compartment>,
) -> Result<Value, String> {
    if !crate::process::name_ok(name) {
        return Err(format!("{name:?} is not a kit name (names of lowercase letters, digits, '-' and '_' joined by '.', at most 63)"));
    }
    let home = installed_dir(config, name);
    let (k, info) = load_installed(&home)?;
    let fr = fragments(config, compartment, &k, &info)?;
    let mut out = Vec::new();
    if let Some(text) = &fr.label {
        let want: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
        let have = compartment.map(|c| file_value(&c.dir.join(crate::label::LABEL_FILE)));
        out.push(json!({ "file": compartment.map(|c| c.dir.join(crate::label::LABEL_FILE).display().to_string()).unwrap_or_else(|| "<compartment>/.label.toml (give --compartment)".into()),
                         "adopted": have.as_ref().map(|h| says(h, &want)), "text": text }));
    }
    for (what, path, text) in [("connections", config.join("connections.toml"), &fr.connections), ("autonomy", config.join("autonomy.toml"), &fr.autonomy)] {
        if let Some(t) = text {
            let want: toml::Value = toml::Value::Table(toml::from_str(t).map_err(|e| e.to_string())?);
            let have = file_value(&path);
            let mut r = json!({ "request": what, "file": path.display().to_string(), "adopted": says(&have, &want), "text": t });
            if what == "connections" {
                // Apart: what the file does not have, and what the person set otherwise (kept
                // by a merge, so not something still to add).
                let (missing, differs): (Vec<_>, Vec<_>) = crate::merge::divergences(&have, &want).into_iter().partition(|c| c.existing.is_empty());
                r["missing_paths"] = json!(missing.into_iter().map(|c| c.path).collect::<Vec<_>>());
                r["differs"] = json!(differs.into_iter().map(crate::ext::changes::without_secrets).collect::<Vec<_>>());
            }
            if what == "autonomy" {
                // What is left to propose: the whole text would double the rules it has.
                r["missing"] = json!(missing_rules(&have, &want));
            }
            out.push(r);
        }
    }
    // The definitions it needs: which of the types the compartment has (its own, readable
    // and in the right place), read only. Without a compartment, unknown.
    let mut requires = Vec::new();
    for (kind, r) in k.requires.iter().flatten() {
        let names = match compartment {
            Some(c) => Some(
                crate::defs::list(root, Some(std::slice::from_ref(&c.id)), Some(kind))?
                    .into_iter()
                    .filter(|d| d["error"].is_null())
                    .filter_map(|d| d["name"].as_str().map(str::to_owned))
                    .collect::<Vec<_>>(),
            ),
            None => None,
        };
        requires.push(json!({ "type": kind, "need": r.need, "why": r.why, "present": names.as_ref().map(|n| !n.is_empty()), "names": names }));
    }
    let missing: Vec<&str> = requires.iter().filter(|r| r["need"] == "required" && r["present"] != true).filter_map(|r| r["type"].as_str()).collect();
    // What its programs use of other extensions, apart from the definitions: one lacks data,
    // the other a program, and they are set right differently.
    let (uses, uses_text) = match (k.uses.as_ref().filter(|u| !u.is_empty()), compartment) {
        (None, _) => (json!([]), None),
        (Some(_), None) => (uses_json(&k), None),
        (Some(us), Some(c)) => {
            let of = |(name, u): (&String, &KitUse)| {
                let KitUse { contract, need, why } = u.clone();
                (name.clone(), Use { contract, need, why, provider: None, provider_for: BTreeMap::new() })
            };
            let w = inspection.wanted(config, &k.name, &us.iter().map(of).collect(), &c.id)?;
            (json!(w.items), w.text)
        }
    };
    let missing_uses: Vec<&str> =
        uses.as_array().into_iter().flatten().filter(|u| u["need"] == "required" && u["state"] != "ready").filter_map(|u| u["use"].as_str()).collect();
    let uses_satisfied = missing_uses.is_empty();
    let uses_request =
        uses_text.map(|t| json!({ "file": config.join(crate::store::EXT_DIR).join(format!("{}.toml", k.name)).display().to_string(), "text": t }));
    let uses_hint = (compartment.is_none() && !uses_satisfied).then_some("give --compartment <c> to see which it can use");
    let all = out.iter().all(|r| r["adopted"] == true);
    let satisfied = missing.is_empty();
    let hint = match (compartment, satisfied) {
        (_, true) => None,
        (None, false) => Some("give --compartment <c> to see which definitions it has".to_owned()),
        (Some(c), false) => Some(format!("'{}' lacks required definitions {}: add them with cpt def add {} <file>", c.id, missing.join(", "), c.id)),
    };
    // Without a compartment, a label request cannot be compared (its adopted is null), so
    // the kit does not count as adopted: say why, and how to compare.
    let hint_all = (compartment.is_none() && out.iter().any(|r| r["adopted"].is_null()))
        .then_some("the label request is compared with a compartment's label: give --compartment <c>");
    Ok(json!({ "kit": k.name, "version": k.version, "installed": info, "requests": out, "all_adopted": all, "hint": hint_all,
               "requires": requires, "requires_satisfied": satisfied, "missing_required": missing, "requires_hint": hint,
               "uses": uses, "uses_satisfied": uses_satisfied, "missing_uses": missing_uses, "uses_request": uses_request, "uses_hint": uses_hint,
               "ready": all && satisfied && uses_satisfied }))
}

/// Adopt the kit's requests into the person's files, each by the mechanism already its own:
/// connections merged by `cpt config put` first (the label's check reads them), then the
/// label merged by `cpt label edit` — written when `label_write` says who may (the person,
/// or a live rule), the merged whole proposed into the person's queue when not — and the
/// policy's rules proposed as `cpt autonomy propose` does. Idempotent: what a file already
/// says is `already`, and running it again converges. Conflicts are listed, never silently
/// resolved: they are the person's to reconcile.
///
/// `label_write(preview, widens)` decides the label part from the merged text as it would
/// be written and what it widens: `Some((who acts, may widen))` to write, `None` to propose.
#[allow(clippy::too_many_arguments)] // one per folder and actor of the operation it bundles
pub fn adopt(
    root: &Path,
    config: &Path,
    state: &Path,
    name: &str,
    compartment: &crate::intake::Compartment,
    label_write: impl FnOnce(&str, Option<&str>) -> Option<(String, bool)>,
    propose_by: &str,
    by: &str,
    now: i64,
) -> Result<Value, String> {
    if !crate::process::name_ok(name) {
        return Err(format!("{name:?} is not a kit name"));
    }
    let home = installed_dir(config, name);
    let (k, info) = load_installed(&home).map_err(|e| e.to_string())?;
    let fr = fragments(config, Some(compartment), &k, &info)?;
    let mut results = Vec::new();
    let why = format!("the kit {name} asks it (cpt kit adopt {name})");

    // connections.toml first: the label's check asks that the names it allows are defined.
    if let Some(text) = &fr.connections {
        let path = config.join("connections.toml");
        let want: toml::Value = toml::from_str(text).map_err(|e| format!("the kit's connections fragment: {e}"))?;
        let mut r = json!({ "request": "connections", "file": path.display().to_string() });
        if says(&file_value(&path), &want) {
            r["status"] = "already".into();
        } else {
            match crate::ext::config_merge(Some(root), config, state, "connections.toml", Some(text), &[], None, true, by) {
                Ok(v) if v["conflicts"].as_array().is_some_and(|c| !c.is_empty()) => {
                    // As for the label: nothing is written while the person has to reconcile.
                    r["status"] = "conflict".into();
                    r["conflicts"] = v["conflicts"].clone();
                    r["hint"] = json!("connections.toml already says these differently: reconcile them and adopt again");
                }
                Ok(v) => {
                    r["status"] = "applied".into();
                    r["conflicts"] = v["conflicts"].clone();
                    r["accept"] = json!("waits for cpt ext accept (or a config rule) as every change of the operator's files does");
                }
                Err(e) => {
                    r["status"] = "error".into();
                    r["error"] = e.to_string().into();
                }
            }
        }
        results.push(r);
    }

    // The label: merged in when who runs this may write it, proposed when they may not.
    if let Some(text) = &fr.label {
        let dir = compartment.dir.join(crate::label::LABEL_FILE);
        let mut r = json!({ "request": "label", "file": dir.display().to_string() });
        let want: toml::Value = toml::from_str(text).map_err(|e| format!("the kit's label fragment: {e}"))?;
        let have_text = crate::label::read_text(&compartment.dir).unwrap_or_default();
        let have: toml::Value = toml::from_str(&have_text).unwrap_or(toml::Value::Table(toml::Table::new()));
        if says(&have, &want) {
            r["status"] = "already".into();
        } else {
            match crate::label::edit_preview(root, compartment.id.as_str(), Some(text), &[]) {
                Err(e) => {
                    r["status"] = "error".into();
                    r["error"] = e.to_string().into();
                }
                Ok((outcome, _)) if !outcome.conflicts.is_empty() => {
                    // Proposing or writing a partial merge would hide what never merged:
                    // the person reconciles these first, then adopts again.
                    r["status"] = "conflict".into();
                    r["conflicts"] = serde_json::to_value(&outcome.conflicts).unwrap_or_default();
                    r["hint"] = json!("the label already says these differently: reconcile them (cpt label edit) and adopt again");
                }
                Ok((outcome, before)) => {
                    let widens = crate::label::narrows(root, compartment.id.as_str(), &outcome.text).ok().flatten();
                    match label_write(&outcome.text, widens.as_deref()) {
                        Some((wby, may_widen)) => {
                            let conn = crate::connect::Connections::load(config);
                            let known = |n: &str| conn.as_ref().ok().is_some_and(|c| c.kind(n).is_some());
                            match crate::label::edit(root, compartment.id.as_str(), Some(text), &[], Some(&before), &known, &wby, may_widen, None) {
                                Ok(v) => {
                                    r["status"] = "applied".into();
                                    r["conflicts"] = v["conflicts"].clone();
                                }
                                Err(e) => {
                                    r["status"] = "error".into();
                                    r["error"] = e.to_string().into();
                                }
                            }
                        }
                        None => match crate::proposal::propose_label(root, state, compartment.id.as_str(), &outcome.text, &why, propose_by, now) {
                            Ok(p) => {
                                r["status"] = "proposed".into();
                                r["proposal"] = p.id.clone().into();
                                r["hint"] = json!("waits for the person's one word in cpt queue");
                            }
                            Err(e) => {
                                r["status"] = "error".into();
                                r["error"] = e.to_string().into();
                            }
                        },
                    }
                }
            }
        }
        results.push(r);
    }

    // The policy's rules: only the ones it does not already say (narrowing keys the person
    // added count as saying), proposed as cpt autonomy propose does.
    if let Some(text) = &fr.autonomy {
        let path = config.join(crate::autonomy::POLICY_FILE);
        let mut r = json!({ "request": "autonomy", "file": path.display().to_string() });
        let want: toml::Value = toml::from_str(text).map_err(|e| format!("the kit's autonomy fragment: {e}"))?;
        let have = file_value(&path);
        if let Some(rules_text) = missing_rules(&have, &want) {
            match crate::proposal::propose_policy(root, config, state, &compartment.id, &rules_text, &why, propose_by, now) {
                Ok(p) => {
                    r["status"] = "proposed".into();
                    r["proposal"] = p.id.clone().into();
                    r["hint"] = json!("waits for the person's one word in cpt queue");
                }
                Err(e) => {
                    r["status"] = "error".into();
                    r["error"] = e.to_string().into();
                }
            }
        } else {
            r["status"] = "already".into();
        }
        results.push(r);
    }

    // The truth after it all, as status answers it, and what adopting still waits on.
    let post = status(root, config, Some(state), name, Some(compartment))?;
    let mut next: Vec<String> = Vec::new();
    for r in &results {
        let what = r["request"].as_str().unwrap_or_default();
        let file = r["file"].as_str().unwrap_or_default();
        if r["status"] == "conflict" {
            let at: Vec<&str> = r["conflicts"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str()).collect();
            next.push(format!("{what}: {file} already says {} differently: reconcile it, then adopt again", at.join(", ")));
        } else if r["status"] == "error" {
            next.push(format!("{what}: {}: fix it, then adopt again", r["error"].as_str().unwrap_or_default()));
        }
    }
    if results.iter().any(|r| r["status"] == "proposed") {
        next.push("cpt queue: apply the proposals (the person's one word each)".into());
    }
    if results.iter().any(|r| r["request"] == "connections" && r["status"] == "applied") {
        next.push("cpt ext status, then cpt ext accept: review and accept the operator files".into());
    }
    if post["requires_satisfied"] != true {
        if let Some(h) = post["requires_hint"].as_str() {
            next.push(h.to_owned());
        }
    }
    if let Some(file) = post["uses_request"]["file"].as_str() {
        next.push(format!("the person adds uses_request.text to {file}, if the kit's programs may use these, then cpt ext accept"));
    }
    for u in post["uses"].as_array().into_iter().flatten().filter(|u| u["need"] == "required") {
        if let Some(fix) = u["fix"].as_str() {
            next.push(format!("uses.{} ({}): {fix}", u["use"].as_str().unwrap_or_default(), u["contract"].as_str().unwrap_or_default()));
        }
    }
    Ok(json!({
        "kit": k.name,
        "compartment": compartment.id.as_str(),
        "requests": results,
        "all_adopted": post["all_adopted"],
        "requires_satisfied": post["requires_satisfied"],
        "uses_satisfied": post["uses_satisfied"],
        "uses_request": post["uses_request"],
        "next": next,
    }))
}

pub(crate) fn load_installed(home: &Path) -> Result<(Kit, Value), crate::CptError> {
    let text = cpt_client::files::read_text_at_most(&home.join("kit.toml"), crate::ext::MAX_CONFIG_TEXT as u64)
        .map_err(|_| crate::CptError::not_found(format!("no kit installed at {}", home.display())))?;
    let k = parse(&text)?;
    // Programs and declarations as installed.
    let pdir = home.parent().and_then(Path::parent).map(|c| c.join(crate::process::DIR)).ok_or("no config folder")?;
    let mut processes = Vec::new();
    for f in &k.processes {
        let base = Path::new(f).file_name().ok_or("a process file has no name")?;
        let path = pdir.join(base);
        let t = cpt_client::files::read_text_at_most(&path, crate::ext::MAX_CONFIG_TEXT as u64).map_err(cpt_client::files::failed("read", &path))?;
        let r = crate::process::check(&t, None)?;
        processes.push(json!({ "file": f, "process": r.process, "version": r.version, "sha256": r.sha256 }));
    }
    Ok((k.clone(), json!({ "kit": k.name, "version": k.version, "processes": processes, "requires": requires_json(&k), "uses": uses_json(&k) })))
}

/// The kits installed.
pub fn list(config: &Path) -> Vec<Value> {
    list_in(&config.join(DIR))
}

pub fn detached(config: &Path) -> Vec<Value> {
    list_in(&config.join(lifecycle::DETACHED))
}

fn list_in(dir: &Path) -> Vec<Value> {
    if !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return Vec::new();
    }
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<Value> = rd
        .flatten()
        .filter_map(|e| {
            let path = e.path().join("kit.toml");
            if !e.file_type().ok()?.is_dir() || !fs::symlink_metadata(&path).ok()?.is_file() {
                return None;
            }
            let text = fs::read_to_string(path).ok()?;
            let k = parse(&text).ok()?;
            Some(json!({ "kit": k.name, "version": k.version, "description": k.description, "requires": requires_json(&k), "uses": uses_json(&k), "sha256": audit::sha256_hex(text.as_bytes()) }))
        })
        .collect();
    v.sort_by(|a, b| a["kit"].as_str().cmp(&b["kit"].as_str()));
    v
}
