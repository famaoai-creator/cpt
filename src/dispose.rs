//! When an agreement ends: what the reader holds of the owner's information under it, and
//! its disposal.
//!
//! [`holdings`] lists, from the audit log, everything that carries the agreement's tag:
//! files in the tree, the agents' memory, and the conversation records of the sessions that
//! took it in (an agent's transcripts hold what it read; they carry no tag of their own).
//! [`dispose`] deletes them, a person deciding (`cpt agreement dispose`, at a terminal):
//! only after the agreement has ended and while no session that took the information in is
//! running. Each deletion is in the audit log with the content's hash.
//!
//! A file that carries other tags too is deleted all the same: it holds this agreement's
//! information. The owner's own folder is never touched.

use crate::audit;
use crate::label::CompartmentId;
use crate::origin::Origin;
use serde::Serialize;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct Held {
    pub path: PathBuf,
    /// `file` in the tree, `memory` in an agent's folder.
    pub kind: &'static str,
    /// Its other tags (they go with it).
    pub also: Origin,
}

#[derive(Debug, Clone, Serialize)]
pub struct Conversation {
    pub run: String,
    pub running: bool,
    pub conversation: Option<String>,
    pub agent_home: Option<PathBuf>,
    /// Its records in the agent's folder: files and folders named for the conversation.
    pub records: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Holdings {
    pub schema: &'static str,
    pub agreement: String,
    pub owner: CompartmentId,
    pub reader: CompartmentId,
    pub in_force: bool,
    pub until: Option<String>,
    pub held: Vec<Held>,
    pub conversations: Vec<Conversation>,
    /// The reader's backup generations holding its part (see [`crate::backup`]): (generation,
    /// its folder, the part's folder).
    pub backups: Vec<(String, PathBuf, String)>,
    /// Its part in generations handed to a worker, not removed there.
    pub put_backups: Vec<crate::backup::PutHeld>,
}

impl Holdings {
    /// Nothing left to dispose of.
    pub fn is_empty(&self) -> bool {
        self.held.is_empty() && self.conversations.iter().all(|c| c.records.is_empty()) && self.backups.is_empty() && self.put_backups.is_empty()
    }
}

/// Everything that carries agreement `id`'s tag.
pub fn holdings(root: &Path, id: &str, today: &str) -> Result<Holdings, crate::CptError> {
    let a = crate::agreement::load(root)?.into_iter().find(|a| a.id == id).ok_or_else(|| crate::CptError::not_found(format!("no agreement '{id}'")))?;
    let owner_dir = crate::run::compartments(root)?.into_iter().find(|(c, _)| c == &a.owner).map(|(_, d)| d);
    let index = crate::index::load(root)?;
    let mut held = Vec::new();
    for (p, tags, _) in &index.files()? {
        if !tags.iter().any(|s| s.agreement == id) {
            continue;
        }
        let path = PathBuf::from(p);
        if !path.is_file() || owner_dir.as_ref().is_some_and(|d| path.starts_with(d)) {
            continue;
        }
        // A person's release in effect clears it.
        let now = crate::origin::of_path_in(&index, &path)?;
        if !now.iter().any(|s| s.agreement == id) {
            continue;
        }
        let kind = if path.starts_with(root) { "file" } else { "memory" };
        held.push(Held { kind, also: now.into_iter().filter(|s| s.agreement != id).collect(), path });
    }
    // Sessions that took it in, by launch or by the agent's own conversation id.
    let took = |key: &str| index.session(key).is_ok_and(|o| o.iter().any(|s| s.agreement == id));
    let mut conversations = Vec::new();
    for (run, e) in &index.launches()? {
        let convs: Vec<String> = index.linked_to(run)?;
        if !took(run) && !convs.iter().any(|c| took(c)) {
            continue;
        }
        let home = e.start["agent_home"].as_str().map(PathBuf::from);
        let running = e.finished.is_none();
        if convs.is_empty() {
            conversations.push(Conversation { run: run.clone(), running, conversation: None, agent_home: home.clone(), records: Vec::new() });
        }
        for c in convs {
            let records = home.as_deref().map(|h| named_for(h, &c)).unwrap_or_default();
            conversations.push(Conversation { run: run.clone(), running, conversation: Some(c), agent_home: home.clone(), records });
        }
    }
    held.sort_by(|a, b| a.path.cmp(&b.path));
    let backups = crate::backup::holding(root, &a.reader, id)?;
    let put_backups = crate::backup::put_holding(root, &a.reader, id)?;
    Ok(Holdings {
        schema: "cpt.holdings/1",
        agreement: id.to_owned(),
        owner: a.owner.clone(),
        reader: a.reader.clone(),
        in_force: a.in_force(today),
        until: a.until.clone(),
        held,
        conversations,
        backups,
        put_backups,
    })
}

/// Files and folders under `home` named for conversation `id` (its transcript, its
/// folder), to a depth of 7. Ids shorter than 8 characters name nothing.
fn named_for(home: &Path, id: &str) -> Vec<PathBuf> {
    fn walk(dir: &Path, id: &str, depth: usize, out: &mut Vec<PathBuf>) {
        if depth > 7 {
            return;
        }
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            let Ok(t) = e.file_type() else { continue };
            if t.is_symlink() {
                continue;
            }
            if e.file_name().to_string_lossy().contains(id) {
                out.push(p);
            } else if t.is_dir() {
                walk(&p, id, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    if id.len() >= 8 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        walk(home, id, 0, &mut out);
    }
    out.sort();
    out
}

#[derive(Debug, Clone, Serialize)]
pub struct Disposed {
    pub schema: &'static str,
    pub agreement: String,
    pub deleted: Vec<PathBuf>,
    /// What could not be deleted, and why.
    pub kept: Vec<(PathBuf, String)>,
    /// Conversations whose records cpt found no file for (an agent that keeps them in a
    /// database): delete them with the agent, or close the compartment.
    pub unfound: Vec<String>,
    /// Its part removed from the reader's backup generations, and those not reached now
    /// (their place is not there: the next disposal tries again).
    pub backups: crate::backup::PartsRemoved,
}

/// Delete what [`holdings`] lists. The agreement must have ended, and no session that took
/// its information in may be running. `workers_of`: the operator's folder, where the
/// workers that were handed backups are declared, once its files were checked. Without it
/// everything else is deleted, and what a worker holds is left to the next disposal.
pub fn dispose(root: &Path, workers_of: Option<(&Path, &crate::ext::Accepted)>, id: &str, today: &str, by: &str) -> Result<Disposed, String> {
    let h = holdings(root, id, today)?;
    if h.in_force {
        return Err(format!(
            "agreement '{id}' is still in force{}; end it first (set until in {})",
            h.until.as_deref().map(|u| format!(" (until {u})")).unwrap_or_default(),
            crate::AGREEMENTS_FILE
        ));
    }
    let running: Vec<&str> = h.conversations.iter().filter(|c| c.running).map(|c| c.run.as_str()).collect();
    if !running.is_empty() {
        return Err(format!("sessions that took the information in are running: {}; stop them first (cpt stop)", running.join(", ")));
    }
    // The disposal itself, before anything goes: a restore reads it, even where nothing of
    // the agreement is left in the tree to delete (see crate::restore).
    audit::append(
        root,
        &json!({ "tool": "cpt agreement dispose", "access": "dispose", "event": "dispose", "allowed": true, "agreement": id,
                 "owner": h.owner, "compartment": h.reader, "by": by }),
    )?;
    let mut out = Disposed {
        schema: "cpt.disposed/1",
        agreement: id.to_owned(),
        deleted: Vec::new(),
        kept: Vec::new(),
        unfound: Vec::new(),
        backups: Default::default(),
    };
    let targets: Vec<PathBuf> = h.held.iter().map(|x| x.path.clone()).chain(h.conversations.iter().flat_map(|c| c.records.iter().cloned())).collect();
    for c in &h.conversations {
        if c.records.is_empty() {
            out.unfound.push(c.conversation.clone().unwrap_or_else(|| c.run.clone()));
        }
    }
    for p in targets {
        if p.starts_with(root.join(audit::AUDIT_DIR)) || p.file_name().is_some_and(|n| n == crate::LABEL_FILE) {
            out.kept.push((p, "cpt's own record".into()));
            continue;
        }
        let sha = fs::read(&p).ok().map(|b| audit::sha256_hex(&b));
        // Recorded before it goes: no deletion without its record.
        audit::append(
            root,
            &json!({ "tool": "cpt agreement dispose", "access": "dispose", "allowed": true, "agreement": id, "owner": h.owner,
                     "compartment": h.reader, "path": p, "content_sha256": sha, "by": by }),
        )?;
        let r = if p.is_dir() { fs::remove_dir_all(&p) } else { fs::remove_file(&p) };
        match r {
            Ok(()) => out.deleted.push(p),
            Err(e) => out.kept.push((p, e.to_string())),
        }
    }
    // The backups last: the reader's generations made while it was in force. Under the
    // reader's label lock, so none is being made now (one made after sees it ended).
    out.backups = crate::backup::remove_part(root, workers_of, &h.reader, id, by)?;
    Ok(out)
}
