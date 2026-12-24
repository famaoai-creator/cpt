//! What a compartment's agents remember, made visible — and forgotten in meaning units.
//!
//! A compartment's memory is in two places: the notes its sessions keep in its own
//! `knowledge/` folder (plain files, in sight), and the agents' memory in `<state>/agents/
//! <compartment><suffix>` — what Claude Code, Codex and the others keep across sessions,
//! outside the compartment's folder, where nothing lists it. `cpt memory` lists both, with
//! each file's size and the other compartments whose information it carries (the origin
//! tags), so the person can see what the compartment remembers before it answers for it.
//!
//! `cpt memory forget` forgets memory units: whole memory notes or knowledge notes, named
//! as `cpt memory` lists them, or every note mentioning a text (`--about`). A note is the
//! meaning unit an agent keeps one memory in; forgetting one is forgetting that memory.
//! The transcripts (`*.jsonl`) are the record of what happened, counted for cost: they are
//! never forgotten here — a topic that reached them is reported as remaining. Skills are
//! folders a recipe may load: their files are shown, never forgotten file by file.
//!
//! Every forgotten file is recorded in the audit log with its content hash before it goes:
//! no deletion without its record. Forgetting is refused while a session of the
//! compartment runs — the memory is in use, and the session would write it again from what
//! it already holds. Who may forget: the person, or a live `memory` rule (`decision =
//! "memory"`), as with the other operations that were the person's alone.

use crate::label::CompartmentId;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// The most of one memory file read for matching (memory notes are small; larger is not read).
const MATCH_READ: u64 = 1 << 20;

/// One memory unit, as `cpt memory` lists it and `cpt memory forget` takes it.
#[derive(Debug, Clone)]
pub struct Unit {
    /// Its name: `<agent>/<path in the agent's folder>` or `knowledge/<path>`.
    pub unit: String,
    pub path: PathBuf,
    /// note | transcript | knowledge | skill
    pub kind: &'static str,
    pub bytes: u64,
    /// The other compartments whose information it carries (origin tags).
    pub carries: Vec<String>,
    /// Occurrences of the `--about` text, when counted.
    pub matches: Option<usize>,
}

impl Unit {
    fn row(&self) -> Value {
        let mut v = json!({ "unit": self.unit, "path": self.path, "kind": self.kind, "bytes": self.bytes });
        if !self.carries.is_empty() {
            v["carries"] = json!(self.carries);
        }
        if let Some(m) = self.matches {
            v["matches"] = json!(m);
        }
        v
    }
}

/// Whether a memory file is a transcript: the record of a session, counted for cost.
fn transcript(rel: &str) -> bool {
    rel.ends_with(".jsonl")
}

/// Occurrences of `about` in the file at `path`, case-insensitive; `None` when it is not
/// small UTF-8 text.
fn count_matches(path: &Path, about: &str) -> Option<usize> {
    let text = cpt_client::files::read_text_at_most(path, MATCH_READ).ok()?;
    let (haystack, needle) = (text.to_lowercase(), about.to_lowercase());
    if needle.is_empty() {
        return Some(0);
    }
    Some(haystack.matches(&needle).count())
}

/// Every memory unit of compartment `c`: its agents' memory files (transcripts and notes)
/// and its knowledge notes. `about`: count occurrences and mark the units that have none.
fn units(root: &Path, state: &Path, config: Option<&Path>, c: &CompartmentId, dir: &Path, about: Option<&str>) -> Result<Vec<Unit>, String> {
    let mut out: Vec<Unit> = Vec::new();
    let index = crate::index::load(root).ok();
    let carries_of = |path: &Path| -> Vec<String> {
        let mut v: Vec<String> = index
            .as_ref()
            .and_then(|i| crate::origin::of_path_in(i, path).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.owner.to_string())
            .filter(|o| o != c.as_str())
            .collect();
        v.sort();
        v.dedup();
        v
    };
    let finish = |unit: String, path: PathBuf, kind: &'static str, out: &mut Vec<Unit>| {
        let bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let matches = about.and_then(|a| count_matches(&path, a));
        out.push(Unit { unit, path: path.clone(), kind, bytes, carries: carries_of(&path), matches });
    };
    let mut seen = std::collections::HashSet::new();
    for adapter in crate::adapter::every(config) {
        let d = adapter.describe();
        let home = crate::hosted::home(&*adapter, state, c);
        if home.is_symlink() || !home.is_dir() {
            continue;
        }
        let name = if d.name.is_empty() { "agent".to_owned() } else { d.name.clone() };
        for m in &d.memory {
            let base = home.join(m.trim_end_matches('/'));
            if base.is_symlink() {
                continue;
            }
            let mut files: Vec<(String, PathBuf)> = if m.ends_with('/') {
                crate::life::plain_files(&base, usize::MAX).into_iter().map(|f| (format!("{}/{f}", m.trim_end_matches('/')), base.join(&f))).collect()
            } else if base.is_file() {
                vec![(m.clone(), base.clone())]
            } else {
                Vec::new()
            };
            files.sort();
            for (rel, abs) in files {
                if !seen.insert(abs.clone()) {
                    continue;
                }
                let kind = if transcript(&rel) { "transcript" } else { "note" };
                finish(format!("{name}/{rel}"), abs, kind, &mut out);
            }
        }
    }
    // The knowledge notes: in the compartment's folder, in sight of its sessions.
    let knowledge = dir.join(crate::knowledge::DIR);
    if knowledge.is_symlink() {
        return Err("knowledge must be a directory, not a link".into());
    }
    for f in crate::life::plain_files(&knowledge, usize::MAX) {
        let abs = knowledge.join(&f);
        let kind = if f.starts_with("skills/") { "skill" } else { "knowledge" };
        finish(format!("knowledge/{f}"), abs, kind, &mut out);
    }
    Ok(out)
}

fn unscanned(units: &[Unit], about: Option<&str>) -> Vec<String> {
    units.iter().filter(|u| about.is_some() && u.matches.is_none()).map(|u| u.unit.clone()).collect()
}

/// What the compartment remembers, as `cpt memory` shows it. `about`: only the units that
/// mention it, each with its count.
pub fn inventory(root: &Path, state: &Path, config: Option<&Path>, only: Option<&CompartmentId>, about: Option<&str>) -> Result<Value, String> {
    let mut compartments = Vec::new();
    for c in crate::intake::compartments(root)? {
        if only.is_some_and(|o| o != &c.id) {
            continue;
        }
        let mut all = units(root, state, config, &c.id, &c.dir, about)?;
        let unscanned = unscanned(&all, about);
        if about.is_some() {
            all.retain(|u| u.matches.unwrap_or(0) > 0);
        }
        let notes = all.iter().filter(|u| u.kind != "transcript").count();
        let transcripts = all.iter().filter(|u| u.kind == "transcript").count();
        compartments.push(json!({
            "compartment": c.id,
            "units": all.iter().map(Unit::row).collect::<Vec<_>>(),
            "notes": notes,
            "transcripts": transcripts,
            "unscanned": unscanned,
        }));
    }
    if let Some(o) = only {
        if compartments.is_empty() {
            return Err(format!("{o}: not an active compartment"));
        }
    }
    Ok(json!({ "compartments": compartments }))
}

/// Forget memory units of compartment `c`, in `by`'s name: the ones `files` name, and (with
/// `about`) every note or knowledge note mentioning the text. Transcripts are never
/// forgotten — what reached them is reported as remaining. Each file is recorded in the
/// audit log with its content hash before it goes. Refused while a session of the
/// compartment runs: the memory is in use.
pub fn forget(
    root: &Path,
    state: &Path,
    config: Option<&Path>,
    c: &CompartmentId,
    files: &[String],
    about: Option<&str>,
    by: &str,
) -> Result<Value, crate::CptError> {
    let refuse = crate::CptError::refused;
    let Some(co) = crate::intake::compartments(root)?.into_iter().find(|x| x.id == *c) else {
        return Err(refuse(format!("{c}: not an active compartment")));
    };
    crate::life::sweep(root, c, Some(state))?;
    let _admission = crate::life::admission_lock(root, c)?;
    if let Some(r) = crate::life::unfinished_runs(root)?.into_iter().find(|r| r.compartment == *c) {
        return Err(refuse(format!("session {} is running in '{c}'; end it first — its memory is in use, and it would write what it holds again", r.run)));
    }
    let all = units(root, state, config, c, &co.dir, about)?;
    let mut chosen: Vec<Unit> = Vec::new();
    let mut wrong: Vec<String> = Vec::new();
    for f in files {
        match all.iter().find(|u| &u.unit == f) {
            Some(u) if u.kind == "transcript" => {
                wrong.push(format!("{f}: a transcript is the record of what happened, not forgotten here (what it holds is reported with --about)"))
            }
            Some(u) if u.kind == "skill" => wrong.push(format!("{f}: a skill is a folder a recipe may load: not forgotten file by file")),
            Some(u) => {
                if !chosen.iter().any(|x| x.unit == u.unit) {
                    chosen.push(u.clone());
                }
            }
            None => wrong.push(format!("{f}: no such memory unit of '{c}' (cpt memory {c} lists them)")),
        }
    }
    if !wrong.is_empty() {
        return Err(refuse(wrong.join("; ")));
    }
    if about.is_some() {
        for u in all.iter().filter(|u| u.matches.unwrap_or(0) > 0) {
            if chosen.iter().any(|x| x.unit == u.unit) {
                continue;
            }
            if u.kind == "note" || u.kind == "knowledge" {
                chosen.push(u.clone());
            }
        }
    }
    let remaining: Vec<_> = all.iter().filter(|u| matches!(u.kind, "transcript" | "skill") && u.matches.unwrap_or(0) > 0).map(|u| &u.unit).collect();
    let unscanned = unscanned(&all, about);
    if chosen.is_empty() && remaining.is_empty() && unscanned.is_empty() {
        return Err(refuse("no matching memory notes; cpt memory lists the units".to_owned()));
    }
    let mut forgotten = Vec::new();
    let mut kept = Vec::new();
    for u in chosen {
        let mut event = json!({ "tool":"cpt memory", "access":"compartment", "compartment":c.as_str(),
            "unit":u.unit, "path":u.path, "bytes":u.bytes, "by":by });
        let sha = match cpt_client::sha256_file(&u.path) {
            Ok(sha) => sha,
            Err(_) => {
                event["event"] = json!("memory-forget-failed");
                event["allowed"] = json!(false);
                event["reason"] = json!("hash");
                crate::audit::append(root, &event)?;
                kept.push(json!({"unit":u.unit,"why":"could not hash file"}));
                continue;
            }
        };
        event["content_sha256"] = json!(sha);
        event["event"] = json!("memory-forget-requested");
        event["allowed"] = json!(true);
        crate::audit::append(root, &event)?;
        match fs::remove_file(&u.path) {
            Ok(()) => {
                event["event"] = json!("memory-forgotten");
                forgotten.push(json!({"unit":u.unit,"bytes":u.bytes,"content_sha256":sha}));
            }
            Err(e) => {
                event["event"] = json!("memory-forget-failed");
                event["allowed"] = json!(false);
                event["reason"] = json!("remove");
                kept.push(json!({"unit":u.unit,"why":e.to_string()}));
            }
        }
        crate::audit::append(root, &event).map_err(|e| {
            crate::CptError::audit_log(format!("{} for {} but could not record the outcome: {e}; check cpt memory before retrying", event["event"], u.unit))
        })?;
    }
    Ok(json!({ "compartment": c.as_str(), "forgotten": forgotten, "kept": kept, "remaining": remaining, "unscanned":unscanned }))
}
