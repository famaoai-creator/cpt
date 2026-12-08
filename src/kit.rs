//! Kits: a way of working, packaged (a "software factory": issue → PR → CI → merge).
//!
//! A kit is a folder with `kit.toml` (`cpt.kit/1`). It brings two kinds of things:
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

use crate::audit;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const SCHEMA: &str = "cpt.kit/1";
pub const DIR: &str = "kits";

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

fn rel_ok(p: &str) -> bool {
    let p = Path::new(p);
    !p.as_os_str().is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// The kit in `dir`, checked: its declarations pass `cpt process check`, its programs are
/// in its folder, its requests are TOML.
pub fn load(dir: &Path) -> Result<(Kit, Value), String> {
    let text = fs::read_to_string(dir.join("kit.toml")).map_err(|e| format!("{}: {e}", dir.join("kit.toml").display()))?;
    let k: Kit = toml::from_str(&text).map_err(|e| format!("kit.toml: {e}"))?;
    if k.schema != SCHEMA {
        return Err(format!("kit.toml: schema is {SCHEMA:?}"));
    }
    if !crate::process::name_ok(&k.name) {
        return Err("kit.toml: name is lowercase letters, digits, '-', '_' and '.'".into());
    }
    let mut processes = Vec::new();
    let mut declarations = Vec::new();
    for f in &k.processes {
        if !rel_ok(f) {
            return Err(format!("kit.toml: process {f:?} is a path in the kit's folder, without '..'"));
        }
        let t = fs::read_to_string(dir.join(f)).map_err(|e| format!("{f}: {e}"))?;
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
            return Err(format!("kit.toml: source {id:?}: a name of lowercase letters, digits, '-', '_' and '.'"));
        }
        let prog = s.get("command").and_then(|c| c.as_array()).and_then(|c| c.first()).and_then(|p| p.as_str()).ok_or_else(|| format!("source '{id}': command = [\"<program in the kit>\", ...]"))?;
        if !rel_ok(prog) {
            return Err(format!("source '{id}': its program {prog:?} is a path in the kit's folder"));
        }
        if s.contains_key("sha256") {
            return Err(format!("source '{id}': cpt pins the program when it installs it; give no sha256"));
        }
        let sha = crate::runtime::sha256_file(&dir.join(prog)).map_err(|e| format!("source '{id}': {e}"))?;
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
                    let bad_pin = u.get("sha256").and_then(toml::Value::as_str).is_none_or(|x| x.len() != 64 || !x.chars().all(|c| c.is_ascii_hexdigit()));
                    if bad_pin {
                        u.as_table_mut().ok_or_else(|| format!("kit.toml: request.label process '{name}' is not a table"))?.insert("sha256".into(), toml::Value::String(sha.clone()));
                    }
                }
            }
        }
        let filled = toml::to_string(&v).map_err(|e| e.to_string())?;
        crate::label::Label::parse(&format!("compartment = \"kit-check\"\n{filled}")).map_err(|e| format!("kit.toml: request.label, with its process pins filled: {e}"))?;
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
                                return Err(format!("kit.toml: connector '{cname}' uses {a:?}, but {rel:?} is not in programs = [...], so install would not place it"));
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
                            let covered = effects.is_some_and(|es| es.keys().any(|p| p == tool || (p.ends_with('*') && tool.starts_with(p.trim_end_matches('*')))));
                            if !covered {
                                return Err(format!("kit.toml: process '{}' may ask for {}, but connector '{cname}' declares no effect covering '{tool}'", p.name, a.tool));
                            }
                        }
                    }
                }
            }
        }
    }
    let mut programs = Vec::new();
    for f in &k.programs {
        if !rel_ok(f) {
            return Err(format!("kit.toml: program {f:?} is a path in the kit's folder, without '..'"));
        }
        let sha = crate::runtime::sha256_file(&dir.join(f)).map_err(|e| format!("program {f}: {e}"))?;
        programs.push(json!({ "program": f, "sha256": sha }));
    }
    let mut skills = Vec::new();
    for f in &k.skills {
        if !crate::skills::knowledge_path_ok(f) {
            return Err(format!("kit.toml: skill {f:?} is skills/<name> or skills-<agent>/<name>, a folder of the kit"));
        }
        let (files, sha) = crate::skills::fingerprint(&dir.join(f)).map_err(|e| format!("skill {f}: {e}"))?;
        skills.push(json!({ "skill": f, "files": files.len(), "sha256": sha }));
    }
    let info = json!({ "kit": k.name, "version": k.version, "description": k.description, "processes": processes, "sources": sources, "skills": skills, "programs": programs });
    Ok((k, info))
}

fn installed_dir(config: &Path, name: &str) -> PathBuf {
    config.join(DIR).join(name)
}

/// Install the kit in `dir`: its declarations into `<config>/processes/`, its programs into
/// `<config>/kits/<name>/`, its sources (pinned) into sources.toml. What would grant is not
/// written. A file of the same name with other content is not overwritten.
pub fn install(root: Option<&Path>, config: &Path, dir: &Path, by: &str) -> Result<Value, String> {
    let (k, info) = load(dir)?;
    let home = installed_dir(config, &k.name);
    let pdir = config.join(crate::process::DIR);
    fs::create_dir_all(&pdir).map_err(|e| e.to_string())?;
    // Check everything before writing anything.
    for f in &k.processes {
        let base = Path::new(f).file_name().ok_or("a process file has no name")?;
        let target = pdir.join(base);
        let new = fs::read(dir.join(f)).map_err(|e| e.to_string())?;
        if target.exists() && fs::read(&target).ok().as_deref() != Some(&new[..]) {
            return Err(format!("{} exists with other content: cpt does not overwrite the operator's declaration", target.display()));
        }
    }
    let sources_path = config.join(crate::matter::SOURCES_FILE);
    let sources_text = fs::read_to_string(&sources_path).unwrap_or_default();
    let mut sources: toml::Table = toml::from_str(&sources_text).map_err(|e| format!("{}: {e}", sources_path.display()))?;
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
    for f in &k.programs {
        let target = home.join(f);
        let new = fs::read(dir.join(f)).map_err(|e| format!("{}: {e}", dir.join(f).display()))?;
        if target.exists() && fs::read(&target).ok().as_deref() != Some(&new[..]) {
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
            .ok_or("the kit brings skills, which go to common/knowledge/, and this tree has no common compartment")?;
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
    // Two processes of one kit under one file name would overwrite each other.
    let mut names = std::collections::BTreeSet::new();
    for f in &k.processes {
        let base = Path::new(f).file_name().ok_or("a process file has no name")?;
        if !names.insert(base.to_owned()) {
            return Err(format!("two processes of the kit are named {}: give them different file names", base.to_string_lossy()));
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
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        fs::copy(dir.join(prog), &target).map_err(|e| format!("{}: {e}", target.display()))?;
        wrote.push(target.display().to_string());
    }
    for f in &k.programs {
        let target = home.join(f);
        if let Some(p) = target.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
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
        let tmp = sources_path.with_extension("toml.cpt-tmp");
        fs::write(&tmp, toml::to_string(&sources).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &sources_path).map_err(|e| e.to_string())?;
        wrote.push(sources_path.display().to_string());
    }
    fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    let manifest = fs::read_to_string(dir.join("kit.toml")).map_err(|e| e.to_string())?;
    fs::write(home.join("kit.toml"), &manifest).map_err(|e| e.to_string())?;
    if let Some(root) = root {
        audit::append(root, &json!({ "tool": "cpt kit", "access": "kit", "allowed": true, "event": "install", "kit": k.name, "version": k.version,
                                     "kit_sha256": audit::sha256_hex(manifest.as_bytes()), "wrote": wrote, "by": by }))?;
    }
    Ok(json!({ "installed": info, "wrote": wrote, "next": "cpt ext accept (a person), then adopt the requests: cpt kit status" }))
}

/// What a person may add to a requested rule and still have adopted it: what only narrows
/// it. Anything else (`irreversible = true`, another `tools`) is a different rule.
const NARROWING: &[&str] = &["keys", "key_record", "windows", "daily", "sample", "hours", "note", "id", "shadow_agreed", "via"];

/// Whether `have` already says everything `want` says: tables key by key, arrays of tables
/// element by element (each wanted element in `have`, with nothing added to it but what
/// narrows), values equal.
fn says(have: &toml::Value, want: &toml::Value) -> bool {
    match (have, want) {
        (toml::Value::Table(h), toml::Value::Table(w)) => w.iter().all(|(k, v)| {
            h.get(k).is_some_and(|x| {
                if k == "allow" {
                    if let (toml::Value::Array(h), toml::Value::Array(w)) = (x, v) {
                        return w.iter().all(|n| h.contains(n));
                    }
                }
                says(x, v)
            })
        }),
        (toml::Value::Array(h), toml::Value::Array(w)) if w.iter().all(toml::Value::is_table) => w.iter().all(|v| {
            h.iter().any(|x| {
                says(x, v)
                    && match (x, v) {
                        (toml::Value::Table(xt), toml::Value::Table(vt)) => xt.keys().all(|k| vt.contains_key(k) || NARROWING.contains(&k.as_str())),
                        _ => true,
                    }
            })
        }),
        _ => have == want,
    }
}

/// The requests of an installed kit, each with whether it is adopted and the text to adopt.
/// `compartment`: whose label to compare the label request with.
pub fn status(root: &Path, config: &Path, name: &str, compartment: Option<&crate::intake::Compartment>) -> Result<Value, String> {
    let home = installed_dir(config, name);
    let (k, info) = load_installed(&home)?;
    let file = |p: &Path| -> toml::Value { toml::Value::Table(fs::read_to_string(p).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()) };
    let fill = |t: &str| -> String {
        let t = t.replace("<config>", &config.display().to_string());
        match compartment {
            Some(c) => t.replace("<compartment>", c.id.as_str()),
            None => t,
        }
    };
    let mut out = Vec::new();
    // The label: the kit's own tables, and the pins of its declarations (cpt fills the hash).
    let label_text = k.request.label.as_deref().map(&fill);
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
    if !label.is_empty() {
        let have = compartment.map(|c| file(&c.dir.join(crate::label::LABEL_FILE)));
        out.push(json!({ "file": compartment.map(|c| c.dir.join(crate::label::LABEL_FILE).display().to_string()).unwrap_or_else(|| "<compartment>/.label.toml (give --compartment)".into()),
                         "adopted": have.as_ref().map(|h| says(h, &toml::Value::Table(label.clone()))), "text": toml::to_string(&label).unwrap_or_default() }));
    }
    for (what, path, text) in [("connections", config.join("connections.toml"), &k.request.connections), ("autonomy", config.join("autonomy.toml"), &k.request.autonomy)] {
        if let Some(raw) = text {
            let t = fill(raw);
            let want: toml::Value = toml::Value::Table(toml::from_str(&t).map_err(|e| e.to_string())?);
            out.push(json!({ "request": what, "file": path.display().to_string(), "adopted": says(&file(&path), &want), "text": t }));
        }
    }
    let _ = root;
    let all = out.iter().all(|r| r["adopted"] == true);
    Ok(json!({ "kit": k.name, "version": k.version, "installed": info, "requests": out, "all_adopted": all }))
}

fn load_installed(home: &Path) -> Result<(Kit, Value), String> {
    let text = fs::read_to_string(home.join("kit.toml")).map_err(|_| format!("no kit installed at {}", home.display()))?;
    let k: Kit = toml::from_str(&text).map_err(|e| format!("kit.toml: {e}"))?;
    // Programs and declarations as installed.
    let pdir = home.parent().and_then(Path::parent).map(|c| c.join(crate::process::DIR)).ok_or("no config folder")?;
    let mut processes = Vec::new();
    for f in &k.processes {
        let base = Path::new(f).file_name().ok_or("a process file has no name")?;
        let t = fs::read_to_string(pdir.join(base)).map_err(|e| format!("{}: {e}", pdir.join(base).display()))?;
        let r = crate::process::check(&t, None)?;
        processes.push(json!({ "file": f, "process": r.process, "version": r.version, "sha256": r.sha256 }));
    }
    Ok((k.clone(), json!({ "kit": k.name, "version": k.version, "processes": processes })))
}

/// The kits installed.
pub fn list(config: &Path) -> Vec<Value> {
    let Ok(rd) = fs::read_dir(config.join(DIR)) else { return Vec::new() };
    let mut v: Vec<Value> = rd
        .flatten()
        .filter_map(|e| {
            let text = fs::read_to_string(e.path().join("kit.toml")).ok()?;
            let k: Kit = toml::from_str(&text).ok()?;
            Some(json!({ "kit": k.name, "version": k.version, "description": k.description, "sha256": audit::sha256_hex(text.as_bytes()) }))
        })
        .collect();
    v.sort_by(|a, b| a["kit"].as_str().cmp(&b["kit"].as_str()));
    v
}
