//! Putting a backup generation back into the tree (`cpt restore`): only files. The audit log
//! and the clock never go back; what was disposed of never comes back; restored files carry
//! their origins again.
//!
//! A generation ([`crate::backup`]) is checked first ([`crate::backup::verify`] against this
//! tree's log) and restored in one of three ways:
//!
//! - **`--as <name>`** makes a new compartment of it and leaves the one it came from as it
//!   is. Its label is the generation's, under the new name. An agreement binds the
//!   compartment it names, so another compartment's information goes back only into a
//!   compartment of the same name (a move to a new tree): elsewhere it stays out.
//! - **`--missing`** adds to the compartment the files it no longer has. It overwrites
//!   nothing: a file there that differs gets the generation's copy beside it
//!   (`name.restored-<generation>.ext`), and `out/` keeps its versions. Each file is linked
//!   in place only if nothing is there at that moment, so a session writing meanwhile loses
//!   nothing. Its label stays as it is.
//! - **`--replace`** puts the generation's files and label in place of the compartment's (the
//!   person, or a `restore` rule naming `replace`): what it holds now is backed up first, to the generation's place, and the
//!   label says `restoring` while files are written, so no session starts meanwhile (as
//!   `cpt close` does with `closing`). A closed compartment is reopened this way only.
//!
//! An agreement's part goes back only while the agreement is in force, names the
//! compartment as its reader, and has not been disposed of since the generation was made.
//! Each restored file carrying its information is tagged again in the log (a `write` line
//! with `derived_from`), before the file is placed. Secrets are never in a generation: their
//! names are listed for a person to set again.

use crate::backup::{Area, Part};
use crate::bundle::{Entry, Refused};
use crate::label::{CompartmentId, Label, Status};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// What a restore would do (`cpt restore plan`).
pub const PLAN_SCHEMA: &str = "cpt.restore-plan/1";
/// What a restore did.
pub const SCHEMA: &str = "cpt.restored/1";

/// How a generation goes back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// A new compartment of this name.
    As(CompartmentId),
    /// Only what the compartment no longer has.
    Missing,
    /// In place of what it has now (the person, or a `restore` rule naming `replace`).
    Replace,
}

impl Mode {
    pub fn name(&self) -> &'static str {
        match self {
            Mode::As(_) => "as",
            Mode::Missing => "missing",
            Mode::Replace => "replace",
        }
    }
}

/// How one file goes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    /// Where nothing is.
    New,
    /// Beside a file that differs (`--missing`).
    Beside,
    /// In place of a file that differs (`--replace`).
    Replace,
}

/// One file going back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Placed {
    /// Where, in the compartment's folder.
    pub path: String,
    /// Where it is in the generation.
    pub from: String,
    pub sha256: String,
    pub how: How,
    /// The agreement whose information it carries, and that agreement's owner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agreement: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<CompartmentId>,
    /// The agent whose folder it goes into (its memory): `path` is then in that folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

impl Placed {
    /// How it is named in what a restore says: `memory/<agent>/<path>` for an agent's.
    fn shown(&self) -> String {
        match &self.agent {
            Some(a) => format!("memory/{a}/{}", self.path),
            None => self.path.clone(),
        }
    }
}

/// What restoring a generation would do now (`cpt.restore-plan/1`).
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub schema: &'static str,
    pub generation: String,
    /// The compartment it was made of.
    pub compartment: CompartmentId,
    /// The compartment it goes into.
    pub into: CompartmentId,
    pub mode: &'static str,
    /// The generation's folder.
    pub path: PathBuf,
    /// Its backup place (`--replace` backs up there first).
    pub to: String,
    pub manifest_sha256: String,
    pub place: Vec<Placed>,
    /// Files there already, as the generation has them.
    pub same: usize,
    /// Files there already that it does not touch.
    pub kept: Vec<Refused>,
    /// What does not go back, and why (disposed of, ended, another compartment's agreement).
    pub refused: Vec<Refused>,
    /// `--replace`: files there now that the generation does not have, removed.
    pub remove: Vec<String>,
    /// What becomes of the label: `new` (`--as`), `kept` (`--missing`), `restored` or `same`.
    pub label: &'static str,
    /// `--replace` of a closed compartment: it opens again.
    pub reopens: bool,
    /// The label's until and where it is today: the clock never goes back, so a label past
    /// its until is past it as soon as it is back.
    pub until: Option<String>,
    #[serde(serialize_with = "crate::expiry::serialize_phase")]
    pub phase: crate::expiry::Phase,
    /// The names of its secrets, to set again (`cpt secret set`): never their values.
    pub secrets: Vec<String>,
    /// The digest of what it would do, compared again under the lock.
    pub digest: String,
    #[serde(skip)]
    label_bytes: Option<Vec<u8>>,
    #[serde(skip)]
    into_dir: PathBuf,
    /// The agents' folders of the compartment it goes into, by agent.
    #[serde(skip)]
    homes: BTreeMap<String, PathBuf>,
}

/// The log's line of generation `id`: made, and not removed since.
fn generation_line(root: &Path, id: &str) -> Result<Value, crate::CptError> {
    let lines = crate::backup::list(root, None)?;
    let line = lines
        .iter()
        .find(|l| l["event"] == "backup" && l["id"] == id)
        .cloned()
        .ok_or_else(|| crate::CptError::not_found(format!("this tree's log records no backup generation '{id}' (cpt backup list)")))?;
    if lines.iter().any(|l| l["event"] == "backup-removed" && l["id"] == id) {
        return Err(crate::CptError::refused(format!("generation '{id}' was removed (cpt backup list)")));
    }
    Ok(line)
}

/// The name of the copy beside `rel` that differs: `name.restored-<generation>.ext`.
fn beside(rel: &str, generation: &str) -> String {
    let (dir, file) = rel.rsplit_once('/').map_or(("", rel), |(d, f)| (d, f));
    let named = match file.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem}.restored-{generation}.{ext}"),
        _ => format!("{file}.restored-{generation}"),
    };
    if dir.is_empty() {
        named
    } else {
        format!("{dir}/{named}")
    }
}

/// The SHA-256 of the file at `p`, or `None` when nothing is there; something there that is
/// not a plain file reads as differing.
fn there(p: &Path) -> Result<Option<String>, String> {
    match fs::symlink_metadata(p) {
        Ok(md) if md.is_file() => Ok(Some(crate::audit::sha256_hex(&fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?))),
        Ok(_) => Ok(Some(String::new())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

/// The label text of `text` under the name `id` (its `compartment` line rewritten).
fn renamed(text: &str, id: &CompartmentId) -> Result<String, String> {
    let mut done = false;
    let mut lines: Vec<String> = Vec::new();
    for l in text.lines() {
        if !done && l.trim_start().starts_with("compartment") && l.contains('=') {
            lines.push(format!("compartment = \"{id}\""));
            done = true;
        } else {
            lines.push(l.to_owned());
        }
    }
    if !done {
        return Err("the generation's label names no compartment".into());
    }
    let out = lines.join("\n") + "\n";
    let l = Label::parse(&out)?;
    if l.compartment != *id {
        return Err("the generation's label could not be renamed".into());
    }
    Ok(out)
}

/// What restoring generation `generation` by `mode` would do on `today`. `folders`: cpt's
/// state, where the agents' memory goes back, and the operator's folder (the agents cpt
/// loads); without the state, no memory goes back.
pub fn plan(root: &Path, folders: crate::backup::Folders, generation: &str, mode: &Mode, today: &str) -> Result<Plan, crate::CptError> {
    let line = generation_line(root, generation)?;
    let c = CompartmentId::new(line["compartment"].as_str().unwrap_or_default())?;
    let to = line["to"].as_str().unwrap_or_default().to_owned();
    let gdir = PathBuf::from(line["path"].as_str().unwrap_or_default());
    let seq = line["seq"].as_u64().unwrap_or(0);
    let v = crate::backup::verify(&gdir, Some(root))?;
    if !v.ok || v.recorded != Some("matches") {
        let why = if v.problems.is_empty() { "this tree's log does not record it".to_owned() } else { v.problems.join("; ") };
        return Err(crate::CptError::refused(format!("generation '{generation}' at {} does not check out: {why}. Nothing is restored", gdir.display())));
    }
    let m: Value =
        serde_json::from_slice(&fs::read(gdir.join(crate::bundle::MANIFEST)).map_err(cpt_client::files::failed("read", gdir.join(crate::bundle::MANIFEST)))?)
            .map_err(|e| e.to_string())?;
    let entries: Vec<Entry> = serde_json::from_value(m["files"].clone()).map_err(|e| e.to_string())?;
    let parts: Vec<Part> = serde_json::from_value(m["parts"].clone()).unwrap_or_default();
    let include: Vec<Area> = serde_json::from_value(m["include"].clone()).unwrap_or_default();
    let secrets: Vec<String> = serde_json::from_value(m["secrets"].clone()).unwrap_or_default();

    let into = match mode {
        Mode::As(n) => n.clone(),
        _ => c.clone(),
    };
    let existing = crate::run::compartments(root)?.into_iter().find(|(id, _)| id == &into).map(|(_, d)| d);
    let (into_dir, now_label) = match (mode, existing) {
        (Mode::As(n), Some(_)) => return Err(crate::CptError::refused(format!("compartment '{n}' exists: restore --as another name"))),
        (Mode::As(n), None) => {
            // Beside the compartment it was made of, where that is still in the tree.
            let parent = crate::life::folder_of(root, &c).ok().and_then(|d| d.parent().map(Path::to_path_buf)).unwrap_or_else(|| root.to_path_buf());
            (parent.join(n.as_str()), None)
        }
        (_, None) => {
            return Err(crate::CptError::not_found(format!(
                "compartment '{c}' is not in this tree: cpt restore {generation} --as {c} makes it (a move to a new tree)"
            )))
        }
        (_, Some(d)) => {
            let l = crate::life::read_label(&d)?;
            (d, Some(l))
        }
    };
    if let (Mode::Missing, Some(l)) = (mode, &now_label) {
        if l.status != Status::Active {
            return Err(crate::CptError::refused(format!(
                "compartment '{c}' is {}: putting files back into it opens it again, which only cpt restore {generation} --replace does (the person, or a restore rule with what = [\"replace\"])",
                l.status
            )));
        }
    }

    let agreements = crate::agreement::load(root)?;
    // Agreements disposed of since the generation was made: their parts never come back.
    let mut disposed: BTreeSet<String> = BTreeSet::new();
    crate::audit::each(root, &mut |l| {
        if l["access"] == "dispose" && l["seq"].as_u64().is_some_and(|s| s > seq) {
            if let Some(a) = l["agreement"].as_str() {
                disposed.insert(a.to_owned());
            }
        }
        Ok(true)
    })?;

    let mut p = Plan {
        schema: PLAN_SCHEMA,
        generation: generation.to_owned(),
        compartment: c.clone(),
        into: into.clone(),
        mode: mode.name(),
        path: gdir.clone(),
        to: to.clone(),
        manifest_sha256: v.manifest_sha256.clone().unwrap_or_default(),
        place: Vec::new(),
        same: 0,
        kept: Vec::new(),
        refused: Vec::new(),
        remove: Vec::new(),
        label: "kept",
        reopens: false,
        until: None,
        phase: crate::expiry::Phase::Open,
        secrets,
        digest: String::new(),
        label_bytes: None,
        into_dir: into_dir.clone(),
        homes: BTreeMap::new(),
    };
    if let Some(state) = folders.state {
        for a in crate::adapter::every(folders.config) {
            p.homes.insert(a.describe().name, crate::hosted::home(&*a, state, &into));
        }
    }
    let mut refused_parts = BTreeSet::new();
    let mut named = BTreeSet::new();
    let mut gen_label: Option<Label> = None;
    for e in &entries {
        let (part, rel) = match e.path.strip_prefix(&format!("{}/", crate::backup::OWN)) {
            Some(rel) => (None, rel.to_owned()),
            None => match parts.iter().filter(|x| x.agreement.is_some()).find(|x| e.path.starts_with(&format!("{}/", x.dir))) {
                Some(x) => (Some(x), e.path[x.dir.len() + 1..].to_owned()),
                None => {
                    p.refused.push(Refused { path: e.path.clone(), why: "in no part of the generation".into() });
                    continue;
                }
            },
        };
        if !crate::bundle::plain_rel(&rel) {
            p.refused.push(Refused { path: e.path.clone(), why: "not a plain path".into() });
            continue;
        }
        named.insert(rel.clone());
        if rel == crate::LABEL_FILE && part.is_none() {
            let bytes = fs::read(gdir.join(&e.path)).map_err(|err| format!("{}: {err}", e.path))?;
            let text = String::from_utf8(bytes.clone()).map_err(|_| "the generation's label is not text".to_owned())?;
            gen_label = Some(Label::parse(&text)?);
            match mode {
                Mode::As(n) => {
                    let t = renamed(&text, n)?;
                    p.place.push(Placed {
                        path: rel,
                        from: e.path.clone(),
                        sha256: crate::audit::sha256_hex(t.as_bytes()),
                        how: How::New,
                        agreement: None,
                        owner: None,
                        agent: None,
                    });
                    p.label_bytes = Some(t.into_bytes());
                    p.label = "new";
                }
                Mode::Missing => p.label = "kept",
                Mode::Replace => {
                    let now = there(&into_dir.join(&rel))?;
                    p.label = if now.as_deref() == Some(e.sha256.as_str()) { "same" } else { "restored" };
                    p.label_bytes = Some(bytes);
                }
            }
            continue;
        }
        let memory = rel.strip_prefix("memory/").and_then(|m| m.split_once('/')).map(|(a, r)| (a.to_owned(), r.to_owned()));
        if memory.is_none() && !Area::ALL.iter().any(|a| rel.starts_with(&format!("{}/", a.folder()))) {
            p.refused.push(Refused { path: e.path.clone(), why: "in no area of a compartment".into() });
            continue;
        }
        if let Some(x) = part {
            let id = x.agreement.clone().unwrap_or_default();
            let why = if into != c {
                Some(format!("carries information of agreement {id}, which binds '{c}', not '{into}'"))
            } else {
                match agreements.iter().find(|a| a.id == id) {
                    None => Some(format!("carries information of agreement {id}, which {} no longer lists", crate::AGREEMENTS_FILE)),
                    Some(_) if disposed.contains(&id) => Some(format!("agreement {id} was disposed of since this generation")),
                    Some(a) if !a.in_force(today) => Some(format!("agreement {id} has ended")),
                    Some(a) if a.reader != c => Some(format!("agreement {id} no longer names '{c}' as its reader")),
                    Some(_) => None,
                }
            };
            if let Some(why) = why {
                if refused_parts.insert(x.dir.clone()) {
                    p.refused.push(Refused { path: x.dir.clone(), why });
                }
                named.remove(&rel);
                continue;
            }
        }
        // An agent's memory goes back into its folder, and never over what is there.
        if let Some((agent, path)) = memory {
            let Some(home) = p.homes.get(&agent) else {
                let why = if folders.state.is_none() { "no state folder to put the agents' memory in".to_owned() } else { format!("no agent '{agent}' here") };
                p.refused.push(Refused { path: e.path.clone(), why });
                continue;
            };
            match there(&home.join(&path))? {
                None => {}
                Some(sha) if sha == e.sha256 => {
                    p.same += 1;
                    continue;
                }
                Some(_) => {
                    p.kept.push(Refused { path: rel.clone(), why: "the agent's memory is never overwritten".into() });
                    continue;
                }
            }
            p.place.push(Placed {
                path,
                from: e.path.clone(),
                sha256: e.sha256.clone(),
                how: How::New,
                agreement: part.and_then(|x| x.agreement.clone()),
                owner: part.and_then(|x| x.owner.clone()),
                agent: Some(agent),
            });
            continue;
        }
        let target = into_dir.join(&rel);
        let now = if matches!(mode, Mode::As(_)) { None } else { there(&target)? };
        let (path, how) = match (&now, mode) {
            (None, _) => (rel.clone(), How::New),
            (Some(sha), _) if sha == &e.sha256 => {
                p.same += 1;
                continue;
            }
            (Some(_), _) if rel.starts_with(&format!("{}/", crate::life::OUT)) => {
                p.kept.push(Refused { path: rel.clone(), why: "out/ keeps its versions: never overwritten".into() });
                continue;
            }
            (Some(_), Mode::Replace) => (rel.clone(), How::Replace),
            (Some(_), _) => {
                let b = beside(&rel, generation);
                if there(&into_dir.join(&b))?.is_some() {
                    p.kept.push(Refused { path: rel.clone(), why: format!("differs, and {b} is there too") });
                    continue;
                }
                (b, How::Beside)
            }
        };
        p.place.push(Placed {
            path,
            from: e.path.clone(),
            sha256: e.sha256.clone(),
            how,
            agreement: part.and_then(|x| x.agreement.clone()),
            owner: part.and_then(|x| x.owner.clone()),
            agent: None,
        });
    }
    let gen_label = gen_label.ok_or("the generation holds no label")?;
    if gen_label.compartment != c {
        return Err(crate::CptError::refused(format!("the generation's label names '{}', not '{c}'", gen_label.compartment)));
    }

    if let Mode::Replace = mode {
        let now = now_label.as_ref().map(|l| l.status).unwrap_or_default();
        p.reopens = matches!(now, Status::Closing | Status::Closed) && gen_label.status == Status::Active;
        // What it holds now in the areas the generation takes, that the generation lacks
        // (out/ keeps its versions).
        for (rel, _) in crate::backup::listing(root, &into_dir, &include)? {
            if rel != crate::LABEL_FILE && !named.contains(&rel) && !rel.starts_with(&format!("{}/", crate::life::OUT)) {
                p.remove.push(rel);
            }
        }
        // It is backed up first: what that backup cannot hold must not be what goes.
        let label = now_label.as_ref().ok_or("no label")?;
        if !label.backup.contains_key(&to) {
            return Err(crate::CptError::refused(format!(
                "'{c}' has no backup.{to} now: --replace backs up what it holds there first (a person writes it in the label)"
            )));
        }
        let before = crate::backup::plan_before_restore(root, crate::backup::Folders::default(), &c, &to, today)?;
        let touched: BTreeSet<&str> =
            p.remove.iter().map(String::as_str).chain(p.place.iter().filter(|x| x.how == How::Replace).map(|x| x.path.as_str())).collect();
        let lost: Vec<String> = before.refused.iter().filter(|r| touched.contains(r.path.as_str())).map(|r| format!("{} ({})", r.path, r.why)).collect();
        if !lost.is_empty() {
            return Err(crate::CptError::refused(format!("--replace would lose what no backup holds first: {}", lost.join("; "))));
        }
    }
    let result_label = match mode {
        Mode::Missing => now_label.as_ref().unwrap_or(&gen_label),
        _ => &gen_label,
    };
    p.until = result_label.until.clone();
    p.phase = crate::expiry::phase(result_label, today);
    p.digest = crate::audit::sha256_hex(
        serde_json::to_string(&json!([p.into, p.mode, p.manifest_sha256, p.place, p.kept, p.refused, p.remove, p.label, p.reopens]))
            .map_err(|e| e.to_string())?
            .as_bytes(),
    );
    Ok(p)
}

/// What a restore did (`cpt.restored/1`).
#[derive(Debug, Clone, Serialize)]
pub struct Restored {
    pub schema: &'static str,
    pub generation: String,
    pub into: CompartmentId,
    pub mode: &'static str,
    pub placed: Vec<String>,
    pub beside: Vec<String>,
    /// Files that appeared meanwhile, left as they are (`--missing`).
    pub kept: Vec<Refused>,
    pub removed: Vec<String>,
    pub refused: Vec<Refused>,
    /// `--replace`: the generation made of what it held first.
    pub before: Option<String>,
    pub reopened: bool,
    pub until: Option<String>,
    #[serde(serialize_with = "crate::expiry::serialize_phase")]
    pub phase: crate::expiry::Phase,
    pub secrets: Vec<String>,
}

fn running(root: &Path, c: &CompartmentId) -> Result<Option<String>, String> {
    Ok(crate::life::unfinished_runs(root)?.into_iter().find(|r| &r.compartment == c && r.status == crate::life::RunStatus::Running).map(|r| r.run))
}

fn ensure_no_symlink_dirs(base: &Path, target: &Path) -> Result<PathBuf, String> {
    let rel = target.strip_prefix(base).map_err(|_| format!("{} is outside {}", target.display(), base.display()))?;
    if let Some(rel_parent) = rel.parent() {
        let mut cur = base.to_path_buf();
        for c in rel_parent.components() {
            let std::path::Component::Normal(part) = c else {
                return Err(format!("{}: invalid path component", target.display()));
            };
            cur.push(part);
            match fs::symlink_metadata(&cur) {
                Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
                    return Err(format!("{} leads out of the compartment's folder (a link): nothing is written there", cur.display()));
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    fs::create_dir(&cur).map_err(|e| format!("{}: {e}", cur.display()))?;
                }
                Err(e) => return Err(format!("{}: {e}", cur.display())),
            }
        }
    }
    let parent = target.parent().ok_or("no folder")?;
    let (real, home) = (
        parent.canonicalize().map_err(cpt_client::files::failed("resolve", parent))?,
        base.canonicalize().map_err(cpt_client::files::failed("resolve", base))?,
    );
    if !real.starts_with(&home) {
        return Err(format!("{} leads out of the compartment's folder (a link): nothing is written there", parent.display()));
    }
    Ok(real)
}

/// Put `bytes` at `target` in the compartment's folder `dir`: whole, via atomic replace or
/// create_new. `overwrite`: replaced atomically over what is there; otherwise created only
/// where nothing is there (`false` when something is). A folder on the way that leads out
/// of `dir` (a link) is refused: nothing is written outside the compartment.
fn put(dir: &Path, target: &Path, bytes: &[u8], overwrite: bool) -> Result<bool, String> {
    let real_parent = ensure_no_symlink_dirs(dir, target)?;
    let name = target.file_name().ok_or("no file name")?;
    let dest = real_parent.join(name);
    if overwrite {
        cpt_client::files::replace(&dest, bytes).map(|()| true).map_err(|e| format!("{}: {e}", target.display()))
    } else {
        match cpt_client::files::create_new(&dest, bytes) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(format!("{}: {e}", target.display())),
        }
    }
}

/// Restore what `p` plans, decided by `by`. Under the label lock of the compartment it goes
/// into, the plan is made again and must be the same; no session may run there. `config`:
/// the operator's folder, for the secrets' names of what `--replace` backs up first; that
/// backup may go through the operator's worker, so `--replace` needs their files `accepted`.
pub fn restore(root: &Path, folders: crate::backup::Folders, p: &Plan, by: &str, accepted: Option<&crate::ext::Accepted>) -> Result<Restored, crate::CptError> {
    let mode = match p.mode {
        "as" => Mode::As(p.into.clone()),
        "missing" => Mode::Missing,
        _ => Mode::Replace,
    };
    let _lock = crate::label::lock(root, p.into.as_str())?;
    crate::work::publication::ready(root, &p.into)?;
    let today = crate::clock::today(root)?;
    let again = plan(root, folders, &p.generation, &mode, &today)?;
    if again.digest != p.digest {
        return Err(crate::CptError::refused(format!("what restoring '{}' would do changed since the plan: plan again", p.generation)));
    }
    if let Some(run) = running(root, &p.into)? {
        return Err(crate::CptError::refused(format!("session {run} is running in '{}'; end it first", p.into)));
    }
    let mut out = Restored {
        schema: SCHEMA,
        generation: p.generation.clone(),
        into: p.into.clone(),
        mode: p.mode,
        placed: Vec::new(),
        beside: Vec::new(),
        kept: p.kept.clone(),
        removed: Vec::new(),
        refused: p.refused.clone(),
        before: None,
        reopened: p.reopens,
        until: p.until.clone(),
        phase: p.phase,
        secrets: p.secrets.clone(),
    };
    let dir = &p.into_dir;
    // Whole replacements mark the label restoring first and look at the runs again: a
    // session that recorded its start since the look above reads the mark and does not
    // start (see crate::life::confirm_start, and docs/formal/autonomy A13).
    let marks = !matches!(mode, Mode::Missing);
    match &mode {
        Mode::As(n) => {
            let parent = dir.parent().ok_or("no parent folder")?;
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            crate::life::new_compartment(parent, n, by)?;
        }
        Mode::Replace => {
            let accepted = accepted
                .ok_or_else(|| crate::CptError::refused("--replace backs up first, with the operator's files as accepted: check them (cpt ext status)"))?;
            let before = crate::backup::plan_before_restore(root, folders, &p.compartment, &p.to, &today)?;
            out.before = Some(crate::backup::pack_held(root, &before, by, true, accepted)?.id);
        }
        Mode::Missing => {}
    }
    if marks {
        crate::life::set_status(dir, Status::Restoring)?;
        crate::audit::append(
            root,
            &json!({ "tool": "cpt restore", "access": "compartment", "event": "restoring", "allowed": true, "compartment": p.into,
                     "generation": p.generation, "by": by }),
        )?;
        if let Some(run) = running(root, &p.into)? {
            return Err(crate::CptError::refused(format!(
                "session {run} started in '{}' while it was being restored; it stays restoring (no session uses it). End that session, then restore again",
                p.into
            )));
        }
    }
    // Where each goes: the compartment's folder, or its agent's.
    let base_of = |x: &Placed| x.agent.as_ref().and_then(|a| p.homes.get(a)).unwrap_or(dir).clone();
    // The tags first: a file placed carries its origin from the moment it is there.
    let mut by_agreement: BTreeMap<(String, CompartmentId), Vec<PathBuf>> = BTreeMap::new();
    for x in &p.place {
        if let (Some(a), Some(o)) = (&x.agreement, &x.owner) {
            by_agreement.entry((a.clone(), o.clone())).or_default().push(base_of(x).join(&x.path));
        }
    }
    for ((agreement, owner), files) in &by_agreement {
        crate::audit::append(
            root,
            &json!({ "tool": "cpt restore", "access": "write", "event": "restored", "allowed": true, "compartment": p.into,
                     "files": files, "derived_from": [crate::origin::Source { agreement: agreement.clone(), owner: owner.clone() }],
                     "generation": p.generation, "by": by }),
        )?;
    }
    crate::audit::append(
        root,
        &json!({ "tool": "cpt restore", "access": "restore", "event": "restore", "allowed": true, "compartment": p.into,
                 "from": p.compartment, "generation": p.generation, "path": p.path, "manifest_sha256": p.manifest_sha256,
                 "mode": p.mode, "placed": p.place.iter().map(Placed::shown).collect::<Vec<_>>(), "removed": p.remove,
                 "refused": p.refused.len(), "before": out.before, "reopens": p.reopens, "by": by }),
    )?;
    for x in &p.place {
        if x.path == crate::LABEL_FILE {
            continue; // the label goes last, below
        }
        let bytes = fs::read(p.path.join(&x.from)).map_err(|e| format!("{}: {e}", x.from))?;
        if crate::audit::sha256_hex(&bytes) != x.sha256 {
            return Err(crate::CptError::refused(format!("{} changed in the generation since the plan: nothing more is restored", x.from)));
        }
        let base = base_of(x);
        if x.agent.is_some() {
            fs::create_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
        }
        // An agent's memory never goes over what is there; whole replacements do.
        let overwrite = x.agent.is_none() && (x.how == How::Replace || marks);
        let placed = put(&base, &base.join(&x.path), &bytes, overwrite)?;
        match (placed, x.how) {
            (false, _) => out.kept.push(Refused { path: x.shown(), why: "appeared meanwhile: left as it is".into() }),
            (true, How::Beside) => out.beside.push(x.shown()),
            (true, _) => out.placed.push(x.shown()),
        }
    }
    for rel in &p.remove {
        let mut cur = dir.to_path_buf();
        let mut safe = true;
        for c in Path::new(rel).components() {
            let std::path::Component::Normal(part) = c else {
                safe = false;
                break;
            };
            cur.push(part);
            if fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(crate::CptError::refused(format!("{} is a link: not removed", cur.display())));
            }
        }
        if safe && fs::symlink_metadata(&cur).is_ok_and(|m| m.is_file()) {
            fs::remove_file(&cur).map_err(|e| format!("{}: {e}", cur.display()))?;
        }
        out.removed.push(rel.clone());
    }
    // The label last: it says active again (the generation's), or the new name's.
    if marks {
        let bytes = p.label_bytes.clone().ok_or("the generation holds no label")?;
        put(dir, &dir.join(crate::LABEL_FILE), &bytes, true)?;
        crate::audit::append(
            root,
            &json!({ "tool": "cpt restore", "access": "compartment", "event": "restored", "allowed": true, "compartment": p.into,
                     "generation": p.generation, "reopened": p.reopens, "by": by }),
        )?;
        out.placed.push(crate::LABEL_FILE.into());
    }
    Ok(out)
}

// ---- the audit log ---------------------------------------------------------------------

/// An audit log placed in a new tree (`cpt.audit-restored/1`).
#[derive(Debug, Clone, Serialize)]
pub struct AuditRestored {
    pub schema: &'static str,
    pub from: PathBuf,
    /// The lines and the head it holds: what was copied last, never what came after.
    pub lines: u64,
    pub head: String,
    pub segments: usize,
}

/// Whether the tree at `root` has an audit log: a line, a seal or a sealed segment.
fn has_log(root: &Path) -> bool {
    let open = fs::metadata(crate::audit::log_path(root)).is_ok_and(|m| m.len() > 0);
    let segs = root.join(crate::audit::AUDIT_DIR).join(crate::audit::SEGMENTS_DIR);
    open || fs::read_dir(&segs).is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().ends_with(".jsonl"))))
}

/// Place the copy of an audit log at `from` (`cpt backup audit`) as the log of the tree at
/// `root`, which has none (one chain per tree: a tree with a log never takes another). The
/// copy must verify and end where its `head.json` says; what came after that copy is not
/// there, and the line recording the restore says where the log stops.
pub fn audit_restore(root: &Path, from: &Path, by: &str) -> Result<AuditRestored, crate::CptError> {
    if has_log(root) {
        return Err(crate::CptError::refused(
            "this tree has an audit log: a restored one would make two chains. cpt audit restore is for a new tree, before anything is recorded in it",
        ));
    }
    if !crate::bundle::outside(root, from)? {
        return Err(crate::CptError::refused(format!("{} is inside the managed tree", from.display())));
    }
    let head: Value = serde_json::from_slice(&fs::read(from.join("head.json")).map_err(|e| format!("{}: {e}", from.join("head.json").display()))?)
        .map_err(|e| format!("head.json: {e}"))?;
    let segs = root.join(crate::audit::AUDIT_DIR).join(crate::audit::SEGMENTS_DIR);
    crate::platform::create_private_dir(&segs).map_err(|e| format!("{}: {e}", segs.display()))?;
    let mut placed = Vec::new();
    let mut copy = |src: PathBuf, dest: PathBuf| -> Result<(), String> {
        fs::copy(&src, &dest).map_err(|e| format!("{}: {e}", src.display()))?;
        placed.push(dest);
        Ok(())
    };
    let mut segments = 0;
    if let Ok(rd) = fs::read_dir(from.join("segments")) {
        let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for n in names {
            let sealed = n.starts_with("seg-") && n.ends_with(".jsonl");
            if sealed || n == "seals.jsonl" {
                copy(from.join("segments").join(&n), segs.join(&n))?;
                segments += usize::from(sealed);
            }
        }
    }
    copy(from.join("audit.jsonl"), crate::audit::log_path(root))?;
    let checked = crate::audit::verify(root).and_then(|v| {
        let (lines, h) = (head["lines"].as_u64(), head["head"].as_str());
        if lines != Some(v.lines) || h != Some(v.head.as_str()) {
            return Err(format!("the copy holds {} lines ending in {}, its head.json says {:?} and {:?}", v.lines, v.head, lines, h));
        }
        Ok(v)
    });
    let v = match checked {
        Ok(v) => v,
        Err(e) => {
            for p in placed {
                let _ = fs::remove_file(p);
            }
            return Err(crate::CptError::refused(format!("the copy at {} does not verify, so nothing is placed: {e}", from.display())));
        }
    };
    crate::index::rebuild(root)?;
    crate::audit::append(
        root,
        &json!({ "tool": "cpt audit restore", "access": "audit", "event": "audit-restored", "allowed": true, "compartment": "*",
                 "from": from, "lines": v.lines, "head": v.head, "copied_at": head["at"], "by": by,
                 "note": "the log goes on from this copy: what was recorded after it was made is not here" }),
    )?;
    Ok(AuditRestored { schema: "cpt.audit-restored/1", from: from.to_path_buf(), lines: v.lines, head: v.head, segments })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_that_differs_goes_beside_with_the_generations_name() {
        assert_eq!(beside("work/a.txt", "c-20261211-b1"), "work/a.restored-c-20261211-b1.txt");
        assert_eq!(beside("work/sub/README", "g"), "work/sub/README.restored-g");
        assert_eq!(beside("work/.env", "g"), "work/.env.restored-g");
    }

    #[test]
    fn a_label_is_renamed_only_on_its_compartment_line() {
        let id = CompartmentId::new("c2").unwrap();
        let t = renamed("# compartment = \"x\" is said here\ncompartment = \"c\"\nallow = []\n", &id).unwrap();
        assert!(t.starts_with("# compartment = \"x\""), "a comment is no compartment line");
        assert_eq!(Label::parse(&t).unwrap().compartment, id);
        let t = renamed("compartment = \"c\"\nallow = []\n", &id).unwrap();
        assert_eq!(Label::parse(&t).unwrap().compartment, id);
    }
}
