//! Handing a compartment's things over to a place outside the managed tree, in a bundle
//! anyone verifies (`cpt handover`).
//!
//! The places are written in the label by a person (`[handover.<name>]`: adding one widens
//! the label, see [`crate::label`]). A bundle is a plain folder: `manifest.json`
//! ([`SCHEMA`]) names every file with its size and SHA-256; `files/<area>/...` are copies of
//! the compartment's areas the place takes; `agenda.json` and `audit.jsonl` are its agenda
//! and the lines of the log about it, when the place takes them. Secrets, the agents'
//! memory and their transcripts live outside the compartment's folder and are never in it.
//!
//! What goes is checked as `cpt share` checks it: a file carrying another compartment's
//! information stays (release it first), and the filters' `send` stage refuses or holds
//! what they find. The log records each bundle's manifest SHA-256: the sender's proof of
//! what went, when and on whose decision.

use crate::label::{CompartmentId, Label};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// A bundle's manifest.
pub const SCHEMA: &str = "cpt.handover/1";
/// What a bundle would hold (`cpt handover plan`).
pub const PLAN_SCHEMA: &str = "cpt.handover-plan/1";
pub const MANIFEST: &str = "manifest.json";
/// The bundle's folder of copied files.
pub const FILES: &str = "files";
const AGENDA: &str = "agenda.json";
const AUDIT: &str = "audit.jsonl";
/// The most files one bundle holds.
const MAX_FILES: usize = 10_000;

/// What a place takes of the compartment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    Out,
    Knowledge,
    Work,
    Inbox,
    Agenda,
    Audit,
}

impl Part {
    /// The compartment's folder it copies, if it is one.
    fn folder(self) -> Option<&'static str> {
        match self {
            Part::Out => Some(crate::life::OUT),
            Part::Knowledge => Some(crate::knowledge::DIR),
            Part::Work => Some(crate::life::WORK),
            Part::Inbox => Some(crate::life::INBOX),
            Part::Agenda | Part::Audit => None,
        }
    }
}

fn out_only() -> Vec<Part> {
    vec![Part::Out]
}

/// `[handover.<name>]` of a label: a place outside the tree its things may be handed to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dest {
    /// An absolute folder outside the managed tree (inside it, use `cpt share`).
    pub path: PathBuf,
    /// What it takes (`out` by default).
    #[serde(default = "out_only")]
    pub include: Vec<Part>,
    /// The other side's acknowledgement (`cpt handover ack`) is wanted before the
    /// compartment counts as handed over.
    #[serde(default)]
    pub ack: bool,
}

/// The label's places, checked when it is read.
pub fn check(l: &Label) -> Result<(), String> {
    for (name, d) in &l.handover {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
            return Err(format!("handover.{name}: a name of a-z, 0-9, - and _"));
        }
        if !d.path.is_absolute() || d.path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(format!("handover.{name}: path {} is an absolute folder, without ..", d.path.display()));
        }
        if d.include.is_empty() {
            return Err(format!("handover.{name}: include names what it takes (out, knowledge, work, inbox, agenda, audit)"));
        }
    }
    Ok(())
}

/// One thing a bundle holds: where it is in the bundle, its size and SHA-256.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// A thing that does not go, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refused {
    pub path: String,
    pub why: String,
}

/// What a bundle to a place would hold now (`cpt.handover-plan/1`).
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub schema: &'static str,
    pub compartment: CompartmentId,
    pub to: String,
    pub path: PathBuf,
    pub include: Vec<Part>,
    pub files: Vec<Entry>,
    pub refused: Vec<Refused>,
    /// The digest of the whole of `out/` when the bundle holds all of it (see [`out_digest`]):
    /// what a later look compares to tell whether `out/` was handed over as it is.
    pub out_sha256: Option<String>,
    /// Where each entry's bytes come from.
    #[serde(skip)]
    sources: Vec<Source>,
}

#[derive(Debug, Clone)]
enum Source {
    File(PathBuf),
    Bytes(Vec<u8>),
}

fn folder_of(root: &Path, c: &CompartmentId) -> Result<PathBuf, crate::CptError> {
    crate::run::compartments(root)?
        .into_iter()
        .find(|(id, _)| id == c)
        .map(|(_, d)| d)
        .ok_or_else(|| crate::CptError::not_found(format!("no compartment '{c}' under {}", root.display())))
}

fn label_of(dir: &Path) -> Result<Label, String> {
    let text = fs::read_to_string(dir.join(crate::label::LABEL_FILE)).map_err(|e| format!("cannot read label: {e}"))?;
    Label::parse(&text)
}

/// Plain files under `dir`, relative and `/`-separated: no links, no dot files.
fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    for e in rd {
        let e = e.map_err(|e| format!("{}: {e}", dir.display()))?;
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with('.') {
            continue;
        }
        let t = e.file_type().map_err(|e| e.to_string())?;
        if t.is_dir() {
            walk(base, &e.path(), out)?;
        } else if t.is_file() {
            let rel =
                e.path().strip_prefix(base).map_err(|e| e.to_string())?.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>();
            out.push(rel.join("/"));
        }
        if out.len() > MAX_FILES {
            return Err(format!("more than {MAX_FILES} files under {}", base.display()));
        }
    }
    Ok(())
}

/// The digest of `out/` as it is: its files' paths and SHA-256, in order.
pub fn out_digest(dir: &Path) -> Result<String, String> {
    let out = dir.join(crate::life::OUT);
    let mut files = Vec::new();
    walk(&out, &out, &mut files)?;
    files.sort();
    let mut lines = String::new();
    for f in files {
        let bytes = fs::read(out.join(&f)).map_err(|e| format!("{f}: {e}"))?;
        lines.push_str(&format!("{f}\t{}\n", crate::audit::sha256_hex(&bytes)));
    }
    Ok(crate::audit::sha256_hex(lines.as_bytes()))
}

/// Whether `dest` is outside the tree at `root`: by the nearest folder of it that exists,
/// with its links followed.
fn outside(root: &Path, dest: &Path) -> Result<bool, String> {
    let root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    let mut probe = dest.to_path_buf();
    let mut rest = Vec::new();
    while !probe.exists() {
        rest.push(probe.file_name().map(|n| n.to_owned()));
        if !probe.pop() {
            break;
        }
    }
    let mut real = probe.canonicalize().map_err(|e| format!("{}: {e}", probe.display()))?;
    for n in rest.into_iter().rev().flatten() {
        real.push(n);
    }
    Ok(!real.starts_with(&root) && !root.starts_with(&real))
}

/// What a bundle of compartment `c` to its place `to` would hold now. `filters`: the
/// operator's folder and cpt's state, when the filters' `send` stage is to look.
pub fn plan(root: &Path, filters: Option<(&Path, &Path)>, c: &CompartmentId, to: &str) -> Result<Plan, crate::CptError> {
    let dir = folder_of(root, c)?;
    let label = label_of(&dir)?;
    let dest = label.handover.get(to).ok_or_else(|| {
        crate::CptError::not_found(format!(
            "'{c}' has no handover place '{to}' (a person writes [handover.{to}] in its label; it has: {})",
            label.handover.keys().cloned().collect::<Vec<_>>().join(", ")
        ))
    })?;
    if label.status != crate::label::Status::Active {
        return Err(crate::CptError::refused(format!("compartment '{c}' is {}: nothing is handed over", label.status)));
    }
    if !outside(root, &dest.path)? {
        return Err(crate::CptError::refused(format!("handover.{to}: {} is inside the managed tree; between compartments use cpt share", dest.path.display())));
    }
    let index = crate::index::load(root)?;
    let mut p = Plan {
        schema: PLAN_SCHEMA,
        compartment: c.clone(),
        to: to.to_owned(),
        path: dest.path.clone(),
        include: dest.include.clone(),
        files: Vec::new(),
        refused: Vec::new(),
        out_sha256: None,
        sources: Vec::new(),
    };
    let mut include = dest.include.clone();
    include.sort();
    include.dedup();
    let mut out_whole = false;
    for part in &include {
        let Some(folder) = part.folder() else { continue };
        let base = dir.join(folder);
        let mut files = Vec::new();
        walk(&base, &base, &mut files)?;
        files.sort();
        let mut refused_here = false;
        for f in files {
            let rel = format!("{folder}/{f}");
            let abs = base.join(&f);
            let bytes = fs::read(&abs).map_err(|e| format!("{rel}: {e}"))?;
            let tags = crate::origin::of_path_in(&index, &abs)?;
            let foreign: Vec<String> = tags.iter().filter(|s| &s.owner != c).map(|s| format!("{} ({})", s.owner, s.agreement)).collect();
            let why = if !foreign.is_empty() {
                Some(format!("carries information from {}; review it and run cpt release first", foreign.join(", ")))
            } else if let Some((config, state)) = filters {
                let o = crate::filter::check(root, config, state, c, "send", &bytes, json!({ "handover": to, "file": rel }))?;
                match o.effective() {
                    crate::filter::Verdict::Refuse => Some(format!("a filter refuses it ({})", o.flags().join(", "))),
                    crate::filter::Verdict::Hold => Some(format!("a filter holds it for the person ({}): cpt filter lists it", o.flags().join(", "))),
                    _ => None,
                }
            } else {
                None
            };
            match why {
                Some(why) => {
                    refused_here = true;
                    p.refused.push(Refused { path: rel, why });
                }
                None => {
                    p.files.push(Entry { path: format!("{FILES}/{rel}"), size: bytes.len() as u64, sha256: crate::audit::sha256_hex(&bytes) });
                    p.sources.push(Source::File(abs));
                }
            }
        }
        if *part == Part::Out && !refused_here {
            out_whole = true;
        }
    }
    if out_whole {
        p.out_sha256 = Some(out_digest(&dir)?);
    }
    if include.contains(&Part::Agenda) {
        let w = crate::agenda::Window { closed: true, ..Default::default() };
        let items = crate::agenda::list(root, Some(std::slice::from_ref(c)), &w)?;
        let bytes = serde_json::to_vec_pretty(&json!({ "compartment": c, "items": items })).map_err(|e| e.to_string())?;
        p.files.push(Entry { path: AGENDA.into(), size: bytes.len() as u64, sha256: crate::audit::sha256_hex(&bytes) });
        p.sources.push(Source::Bytes(bytes));
    }
    if include.contains(&Part::Audit) {
        let mut bytes = Vec::new();
        for l in crate::audit::read(root, None, None)?.iter().filter(|l| l["compartment"].as_str() == Some(c.as_str())) {
            bytes.extend(serde_json::to_vec(l).map_err(|e| e.to_string())?);
            bytes.push(b'\n');
        }
        p.files.push(Entry { path: AUDIT.into(), size: bytes.len() as u64, sha256: crate::audit::sha256_hex(&bytes) });
        p.sources.push(Source::Bytes(bytes));
    }
    if p.files.len() > MAX_FILES {
        return Err(format!("more than {MAX_FILES} files to hand over").into());
    }
    Ok(p)
}

/// A bundle made (`cpt.handover-pack/1`).
#[derive(Debug, Clone, Serialize)]
pub struct Packed {
    pub schema: &'static str,
    pub id: String,
    pub compartment: CompartmentId,
    pub to: String,
    pub path: PathBuf,
    pub manifest_sha256: String,
    pub files: usize,
    pub refused: Vec<Refused>,
    pub out_sha256: Option<String>,
}

/// Make the bundle `p` plans, in its place, and record it. Every file is read again and must
/// be as planned. Holds the compartment's label lock, so a close waits for it.
pub fn pack(root: &Path, p: &Plan, by: &str) -> Result<Packed, crate::CptError> {
    let _lock = crate::label::lock(root, p.compartment.as_str())?;
    let dir = folder_of(root, &p.compartment)?;
    let label = label_of(&dir)?;
    if label.status != crate::label::Status::Active || label.handover.get(&p.to).map(|d| &d.path) != Some(&p.path) {
        return Err(crate::CptError::refused(format!("'{}' or its handover.{} changed since the plan: plan again", p.compartment, p.to)));
    }
    let now = crate::clock::now_unix();
    let day = crate::clock::date(now).replace('-', "");
    let n = list(root, Some(&p.compartment))?.iter().filter(|e| e["event"] == "handover-pack").count() + 1;
    let id = format!("{}-{day}-h{n}", p.compartment);
    fs::create_dir_all(&p.path).map_err(|e| format!("{}: {e}", p.path.display()))?;
    let tmp = p.path.join(format!(".{id}.{}.tmp", std::process::id()));
    let fin = p.path.join(&id);
    if fin.exists() {
        return Err(format!("{} is there already", fin.display()).into());
    }
    let made = (|| -> Result<String, String> {
        fs::create_dir(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        for (e, s) in p.files.iter().zip(&p.sources) {
            let bytes = match s {
                Source::File(f) => fs::read(f).map_err(|err| format!("{}: {err}", f.display()))?,
                Source::Bytes(b) => b.clone(),
            };
            if crate::audit::sha256_hex(&bytes) != e.sha256 {
                return Err(format!("{} changed since the plan: plan again", e.path));
            }
            let to = tmp.join(&e.path);
            fs::create_dir_all(to.parent().expect("in the bundle")).map_err(|err| err.to_string())?;
            fs::write(&to, &bytes).map_err(|err| format!("{}: {err}", to.display()))?;
        }
        let manifest = json!({
            "schema": SCHEMA, "id": id, "compartment": p.compartment, "to": p.to,
            "at": crate::clock::rfc3339(now), "by": by, "include": p.include,
            "files": p.files, "refused": p.refused.len(), "out_sha256": p.out_sha256,
        });
        let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
        fs::write(tmp.join(MANIFEST), &bytes).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &fin).map_err(|e| format!("{}: {e}", fin.display()))?;
        Ok(crate::audit::sha256_hex(&bytes))
    })();
    let manifest_sha256 = match made {
        Ok(s) => s,
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp);
            return Err(e.into());
        }
    };
    crate::audit::append(
        root,
        &json!({
            "tool": "cpt handover", "access": "handover", "event": "handover-pack", "allowed": true,
            "compartment": p.compartment, "to": p.to, "id": id, "path": fin, "manifest_sha256": manifest_sha256,
            "files": p.files.len(), "refused": p.refused.len(), "out_sha256": p.out_sha256, "by": by,
        }),
    )?;
    Ok(Packed {
        schema: "cpt.handover-pack/1",
        id,
        compartment: p.compartment.clone(),
        to: p.to.clone(),
        path: fin,
        manifest_sha256,
        files: p.files.len(),
        refused: p.refused.clone(),
        out_sha256: p.out_sha256.clone(),
    })
}

/// What a look at a bundle found (`cpt.handover-verify/1`).
#[derive(Debug, Clone, Serialize)]
pub struct Verified {
    pub schema: &'static str,
    pub path: PathBuf,
    pub ok: bool,
    pub id: Option<String>,
    pub compartment: Option<String>,
    pub manifest_sha256: Option<String>,
    pub files: usize,
    pub problems: Vec<String>,
    /// On the sending side: whether the tree's log records this manifest (`matches`,
    /// `differs`, `absent`); `None` outside a tree.
    pub recorded: Option<&'static str>,
}

fn plain_rel(p: &str) -> bool {
    !p.is_empty() && Path::new(p).components().all(|c| matches!(c, Component::Normal(_))) && !p.contains('\\')
}

/// Check bundle `dir` against its manifest: every file there, as named; nothing else. With
/// `root`, the sending tree's log is compared too.
pub fn verify(dir: &Path, root: Option<&Path>) -> Result<Verified, String> {
    let mut v = Verified {
        schema: "cpt.handover-verify/1",
        path: dir.to_path_buf(),
        ok: false,
        id: None,
        compartment: None,
        manifest_sha256: None,
        files: 0,
        problems: Vec::new(),
        recorded: None,
    };
    let bytes = match fs::read(dir.join(MANIFEST)) {
        Ok(b) => b,
        Err(e) => {
            v.problems.push(format!("{MANIFEST}: {e}"));
            return Ok(v);
        }
    };
    v.manifest_sha256 = Some(crate::audit::sha256_hex(&bytes));
    let m: Value = match serde_json::from_slice(&bytes) {
        Ok(m) => m,
        Err(e) => {
            v.problems.push(format!("{MANIFEST}: {e}"));
            return Ok(v);
        }
    };
    if m["schema"] != SCHEMA {
        v.problems.push(format!("{MANIFEST}: schema {} is not {SCHEMA}", m["schema"]));
        return Ok(v);
    }
    v.id = m["id"].as_str().map(str::to_owned);
    v.compartment = m["compartment"].as_str().map(str::to_owned);
    let entries: Vec<Entry> = match serde_json::from_value(m["files"].clone()) {
        Ok(e) => e,
        Err(e) => {
            v.problems.push(format!("{MANIFEST}: files: {e}"));
            return Ok(v);
        }
    };
    v.files = entries.len();
    let mut named = std::collections::BTreeSet::new();
    for e in &entries {
        if !plain_rel(&e.path) || e.path == MANIFEST {
            v.problems.push(format!("{}: not a plain path in the bundle", e.path));
            continue;
        }
        named.insert(e.path.clone());
        let f = dir.join(&e.path);
        match fs::symlink_metadata(&f) {
            Ok(md) if md.is_file() => {}
            _ => {
                v.problems.push(format!("{}: missing", e.path));
                continue;
            }
        }
        let b = fs::read(&f).map_err(|err| format!("{}: {err}", f.display()))?;
        if b.len() as u64 != e.size || crate::audit::sha256_hex(&b) != e.sha256 {
            v.problems.push(format!("{}: changed since it was packed", e.path));
        }
    }
    let mut there = Vec::new();
    walk_all(dir, dir, &mut there)?;
    for f in there {
        if f != MANIFEST && !named.contains(&f) {
            v.problems.push(format!("{f}: not in the manifest"));
        }
    }
    if let (Some(root), Some(id)) = (root, &v.id) {
        let packs = list(root, None)?;
        v.recorded = Some(match packs.iter().find(|e| e["event"] == "handover-pack" && e["id"] == id.as_str()) {
            Some(e) if e["manifest_sha256"].as_str() == v.manifest_sha256.as_deref() => "matches",
            Some(_) => {
                v.problems.push("the manifest is not the one this tree's log recorded".into());
                "differs"
            }
            None => "absent",
        });
    }
    v.ok = v.problems.is_empty();
    Ok(v)
}

/// Every entry under `dir` but folders, dot files included (a bundle holds only what it names).
fn walk_all(base: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    for e in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let e = e.map_err(|e| e.to_string())?;
        let t = e.file_type().map_err(|e| e.to_string())?;
        if t.is_dir() {
            walk_all(base, &e.path(), out)?;
        } else {
            let rel =
                e.path().strip_prefix(base).map_err(|e| e.to_string())?.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>();
            out.push(rel.join("/"));
        }
        if out.len() > MAX_FILES + 1 {
            return Err(format!("more than {MAX_FILES} files under {}", base.display()));
        }
    }
    Ok(())
}

/// The log's handover lines (`handover-pack`, `handover-ack`), of compartment `c` or all.
pub fn list(root: &Path, c: Option<&CompartmentId>) -> Result<Vec<Value>, String> {
    Ok(crate::audit::read(root, None, None)?
        .into_iter()
        .filter(|l| l["event"] == "handover-pack" || l["event"] == "handover-ack")
        .filter(|l| c.is_none_or(|c| l["compartment"].as_str() == Some(c.as_str())))
        .collect())
}

/// The `handover-pack` line of bundle `id`.
pub fn packed(root: &Path, id: &str) -> Result<Value, crate::CptError> {
    list(root, None)?
        .into_iter()
        .find(|l| l["event"] == "handover-pack" && l["id"] == id)
        .ok_or_else(|| crate::CptError::not_found(format!("no bundle '{id}' in this tree's log (cpt handover list)")))
}

/// Record that the other side has bundle `id`. Once: a second ack records nothing.
pub fn ack(root: &Path, id: &str, by: &str) -> Result<bool, crate::CptError> {
    let p = packed(root, id)?;
    if list(root, None)?.iter().any(|l| l["event"] == "handover-ack" && l["id"] == id) {
        return Ok(false);
    }
    crate::audit::append(
        root,
        &json!({ "tool": "cpt handover", "access": "handover", "event": "handover-ack", "allowed": true,
                 "compartment": p["compartment"], "to": p["to"], "id": id, "by": by }),
    )?;
    Ok(true)
}

/// Where compartment `c` stands with each of its places: whether the last bundle there holds
/// the whole of `out/` as it is now, and whether the other side acknowledged it (or the
/// place asks for no ack).
pub fn standing(root: &Path, c: &CompartmentId) -> Result<Vec<(String, bool, bool)>, String> {
    let dir = folder_of(root, c).map_err(|e| e.to_string())?;
    let label = label_of(&dir)?;
    let now = out_digest(&dir)?;
    let lines = list(root, Some(c))?;
    let mut out = Vec::new();
    for (name, d) in &label.handover {
        let last = lines.iter().rev().find(|l| l["event"] == "handover-pack" && l["to"] == name.as_str());
        let covers = last.is_some_and(|l| l["out_sha256"].as_str() == Some(now.as_str()));
        let acked = covers && (!d.ack || last.is_some_and(|last| lines.iter().any(|l| l["event"] == "handover-ack" && l["id"] == last["id"])));
        out.push((name.clone(), covers, acked));
    }
    Ok(out)
}

/// Whether compartment `c` is handed over: for one of its places, the last bundle holds the
/// whole of `out/` as it is now, and the other side acknowledged it where the place asks.
pub fn handed_over(root: &Path, c: &CompartmentId) -> Result<bool, String> {
    Ok(standing(root, c)?.iter().any(|(_, covers, acked)| *covers && *acked))
}

/// The paths a bundle's keys read (in the compartment): the plan's files there.
pub fn key_files(root: &Path, p: &Plan) -> Result<Vec<PathBuf>, String> {
    let dir = folder_of(root, &p.compartment).map_err(|e| e.to_string())?;
    Ok(p.files.iter().filter_map(|e| e.path.strip_prefix(&format!("{FILES}/"))).map(|r| dir.join(r)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A label with place `name` at `path` (a literal TOML string) and `rest`.
    fn label(name: &str, path: &str, rest: &str) -> Result<Label, String> {
        Label::parse(&format!("compartment = \"c\"\n[handover.{name}]\npath = '{path}'\n{rest}"))
    }

    #[test]
    fn a_place_is_an_absolute_folder_with_what_it_takes() {
        // Absolute on every system: on Windows, /srv is not (it has no drive).
        let abs = std::env::temp_dir().join("srv").display().to_string();
        let l = label("customer", &abs, "").unwrap();
        assert_eq!(l.handover["customer"].include, vec![Part::Out], "out by default");
        assert!(label("customer", "rel/h", "").unwrap_err().contains("absolute"));
        assert!(label("customer", &format!("{abs}/../h"), "").unwrap_err().contains("absolute"));
        assert!(label("customer", &abs, "include = []\n").unwrap_err().contains("include"));
        assert!(label("customer", &abs, "include = [\"secrets\"]\n").is_err(), "secrets are no part");
        assert!(label("Cust", &abs, "").unwrap_err().contains("a-z"));
    }

    #[test]
    fn only_plain_paths_are_in_a_bundle() {
        assert!(plain_rel("files/out/a.md"));
        for p in ["", "/etc/passwd", "../x", "files/../../x", "files\\x"] {
            assert!(!plain_rel(p), "{p}");
        }
    }
}
