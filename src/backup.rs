//! Backing a compartment up to a place outside the managed tree (`cpt backup`), in
//! generations anyone can check, and the audit log copied beside them.
//!
//! The places are written in the label by a person (`[backup.<name>]`: adding or changing
//! one widens the label, see [`crate::label`]). A generation is a bundle ([`crate::bundle`]):
//! `manifest.json` ([`SCHEMA`]) names every file; `own/` holds what is the compartment's
//! own (its label always, and the areas the place takes); `agreements/<agreement>/` holds
//! what carries one agreement's information, apart, so that disposing of it reaches every
//! generation ([`remove_part`]). Secrets are never copied, only their names.
//!
//! **Another compartment's information** goes in only on a basis: the owner's consent in the
//! agreement (`backup = true`), or, where the owner said nothing, the reader person's claim
//! in the place (`[backup.<name>.claims]`, a line saying why the contract allows it). The
//! runtime is per person and relies on what is inspected later, so a recorded claim is
//! enough; the owner's `backup = false` wins over it, and a pack's
//! `backup_requires_owner_consent` keeps claims out of what a rule backs up. Each generation
//! records its basis per agreement in the log. An agreement that ended goes in no more.
//!
//! Generations past the place's `keep` are removed when a new one is made. Each step is a
//! line in the audit log: `backup`, `backup-removed`, `backup-part-removed`, `backup-audit`.
//!
//! **Elsewhere than a folder.** A place that names a worker (`put = "<worker>"`, declared in
//! the operator's `backup.toml`, see [`crate::put`]) has each generation carried on from its
//! folder, under the label lock as it is made, and a disposal removes the agreement's part
//! there too: `backup-put` (before it is handed over, so a disposal reaches it even when the
//! worker failed half way), `backup-put-done`, `backup-put-part-removed`. A part the worker
//! did not confirm removed is tried again by the next disposal.

use crate::bundle::{Entry, Refused, Source, MAX_FILES};
use crate::label::{CompartmentId, Label};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// A generation's manifest.
pub const SCHEMA: &str = "cpt.backup/1";
/// What a generation would hold (`cpt backup plan`).
pub const PLAN_SCHEMA: &str = "cpt.backup-plan/1";
/// The operator's file naming where the audit log is copied (`[audit.<name>] path`).
pub const CONFIG_FILE: &str = "backup.toml";
/// A generation's folder of the compartment's own things.
pub const OWN: &str = "own";
/// A generation's folder of the parts carrying an agreement's information.
pub const AGREEMENTS: &str = "agreements";
/// The longest claim, in characters.
const CLAIM_MAX: usize = 500;
/// The shortest `every`.
const EVERY_MIN_SECS: i64 = 3_600;

/// An area of the compartment's folder a place takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Area {
    Inbox,
    Work,
    Out,
    Share,
    Defs,
    Knowledge,
}

impl Area {
    pub const ALL: [Area; 6] = [Area::Inbox, Area::Work, Area::Out, Area::Share, Area::Defs, Area::Knowledge];

    pub fn folder(self) -> &'static str {
        match self {
            Area::Inbox => crate::life::INBOX,
            Area::Work => crate::life::WORK,
            Area::Out => crate::life::OUT,
            Area::Share => crate::life::SHARE,
            Area::Defs => crate::defs::DIR,
            Area::Knowledge => crate::knowledge::DIR,
        }
    }
}

fn every_area() -> Vec<Area> {
    Area::ALL.to_vec()
}

/// `[backup.<name>]` of a label: a place outside the tree its generations go to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    /// An absolute folder outside the managed tree.
    pub path: PathBuf,
    /// The areas it takes besides the label (every area by default).
    #[serde(default = "every_area")]
    pub include: Vec<Area>,
    /// How often `cpt autonomy tick` makes one, by a backup rule (`"1d"`); absent: only
    /// when a person or a rule runs `cpt backup pack`.
    #[serde(default)]
    pub every: Option<String>,
    /// How many generations stay there (the oldest go first); absent: all.
    #[serde(default)]
    pub keep: Option<u32>,
    /// It also takes the agents' memory and their sessions' records (what each agent's
    /// adapter names in its folder of the compartment: never its sign-ins).
    #[serde(default)]
    pub memory: bool,
    /// A worker of the operator's `backup.toml` (`[put.<worker>]`) that carries each
    /// generation on from `path` (see [`crate::put`]).
    #[serde(default)]
    pub put: Option<String>,
    /// The reader person's claims: agreement id = why the contract allows a backup.
    #[serde(default)]
    pub claims: BTreeMap<String, String>,
}

/// The label's places, checked when it is read.
pub fn check(l: &Label) -> Result<(), String> {
    for (name, p) in &l.backup {
        crate::bundle::check_place("backup", name, &p.path)?;
        if p.include.is_empty() {
            return Err(format!("backup.{name}: include names the areas it takes (inbox, work, out, share, defs, knowledge)"));
        }
        if let Some(e) = &p.every {
            every_secs(e).map_err(|e| format!("backup.{name}: {e}"))?;
        }
        if p.keep == Some(0) {
            return Err(format!("backup.{name}: keep is at least 1 (leave it out to keep all)"));
        }
        if let Some(w) = &p.put {
            crate::name::check(&format!("backup.{name}: put worker"), w)?;
        }
        for (id, why) in &p.claims {
            if !crate::name::line_ok(id, 128) || id.trim().is_empty() {
                return Err(format!("backup.{name}.claims: {id:?} is no agreement id"));
            }
            if why.trim().is_empty() || !crate::name::line_ok(why, CLAIM_MAX) {
                return Err(format!("backup.{name}.claims.{id}: one line saying why the contract allows it, at most {CLAIM_MAX} characters"));
            }
        }
    }
    Ok(())
}

/// Seconds of an `every` (`"1d"`, `"12h"`): an hour at least.
pub fn every_secs(v: &str) -> Result<i64, String> {
    let s = crate::intake::duration(v).map_err(|e| format!("every: {e}"))?;
    if s < EVERY_MIN_SECS {
        return Err("every: an hour at least (1h)".into());
    }
    Ok(s)
}

/// A part of a generation: the compartment's own, or one agreement's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    /// Its folder in the generation (`own`, `agreements/<id>`).
    pub dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<CompartmentId>,
    /// Why it may be here: `owner` (the agreement says `backup = true`) or `claim`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_sha256: Option<String>,
    pub files: usize,
}

/// What a generation to a place would hold now (`cpt.backup-plan/1`).
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub schema: &'static str,
    pub compartment: CompartmentId,
    pub to: String,
    pub path: PathBuf,
    pub include: Vec<Area>,
    pub files: Vec<Entry>,
    pub parts: Vec<Part>,
    pub refused: Vec<Refused>,
    /// The names of its secrets: never their values. A person sets them again after a restore.
    pub secrets: Vec<String>,
    /// The digest of everything a backup can hold of it, when this one holds all of it (see
    /// [`content_digest`]): what [`backed_up`] compares.
    pub covers: Option<String>,
    /// Every agreement part rests on the owner's consent (true when there is none).
    pub owner_consent: bool,
    /// How many agreement parts rest on a claim.
    pub claimed: usize,
    /// The agents' memory goes too (`memory = true`).
    pub memory: bool,
    /// The worker that carries the generation on from its folder (`put`).
    pub put: Option<String>,
    #[serde(skip)]
    worker: Option<crate::put::Worker>,
    #[serde(skip)]
    sources: Vec<Source>,
    /// The agreements' terms as planned, checked again when packing.
    #[serde(skip)]
    bases: Vec<(String, Option<bool>, Option<String>)>,
}

/// Every file a backup of compartment folder `dir` takes from `areas`: its label first,
/// then each area's plain files, nothing inside another compartment's folder.
pub(crate) fn listing(root: &Path, dir: &Path, areas: &[Area]) -> Result<Vec<(String, PathBuf)>, String> {
    let inner: Vec<PathBuf> = crate::run::compartments(root)?.into_iter().map(|(_, d)| d).filter(|d| d != dir && d.starts_with(dir)).collect();
    let mut out = vec![(crate::LABEL_FILE.to_owned(), dir.join(crate::LABEL_FILE))];
    let mut areas = areas.to_vec();
    areas.sort();
    areas.dedup();
    for a in areas {
        let base = dir.join(a.folder());
        let mut files = crate::life::plain_files(&base, usize::MAX);
        files.sort();
        for f in files {
            let abs = base.join(&f);
            if inner.iter().any(|d| abs.starts_with(d)) {
                continue;
            }
            out.push((format!("{}/{f}", a.folder()), abs));
        }
        if out.len() > MAX_FILES {
            return Err(format!("more than {MAX_FILES} files under {}", dir.display()));
        }
    }
    Ok(out)
}

fn digest_of(items: &[(String, String)]) -> String {
    let mut lines = String::new();
    for (rel, sha) in items {
        lines.push_str(&format!("{rel}\t{sha}\n"));
    }
    crate::audit::sha256_hex(lines.as_bytes())
}

/// The digest of everything a backup can hold of compartment `c` now: its label and every
/// area, by path and SHA-256.
pub fn content_digest(root: &Path, c: &CompartmentId) -> Result<String, String> {
    let dir = crate::life::folder_of(root, c).map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    for (rel, abs) in listing(root, &dir, &Area::ALL)? {
        let bytes = fs::read(&abs).map_err(|e| format!("{rel}: {e}"))?;
        items.push((rel, crate::audit::sha256_hex(&bytes)));
    }
    Ok(digest_of(&items))
}

/// An agreement's folder in a generation: its id where that is safe in a path, else a digest.
fn part_dir(agreement: &str) -> String {
    if crate::name::id_ok(agreement) {
        format!("{AGREEMENTS}/{agreement}")
    } else {
        format!("{AGREEMENTS}/a-{}", &crate::audit::sha256_hex(agreement.as_bytes())[..16])
    }
}

/// cpt's own folders a plan reads besides the tree: the operator's (`config`: the secrets'
/// names, the agents cpt loads) and cpt's state (`state`: the agents' folders, for a place
/// that takes their memory).
#[derive(Debug, Clone, Copy, Default)]
pub struct Folders<'a> {
    pub config: Option<&'a Path>,
    pub state: Option<&'a Path>,
}

/// What a generation of compartment `c` to its place `to` would hold on `today`.
/// `claims`: whether a claim is a basis (false where a pack wants the owner's consent for
/// what a rule backs up).
pub fn plan(root: &Path, folders: Folders, c: &CompartmentId, to: &str, today: &str, claims: bool) -> Result<Plan, crate::CptError> {
    plan_of(root, folders, c, to, today, claims, false)
}

/// [`plan`] of what a compartment holds before a restore replaces it ([`crate::restore`]),
/// whatever its status: a closed one is backed up too before it is reopened.
pub(crate) fn plan_before_restore(root: &Path, folders: Folders, c: &CompartmentId, to: &str, today: &str) -> Result<Plan, crate::CptError> {
    plan_of(root, folders, c, to, today, true, true)
}

/// A file that may go into a generation.
struct Candidate {
    /// Its path in the generation's part: `<area>/...`, `memory/<agent>/...`.
    rel: String,
    abs: PathBuf,
    /// The agreements whose information it carries, with their owners.
    foreign: Vec<(String, CompartmentId)>,
    /// Memory that may carry another compartment's information no disposal could find.
    unknown: bool,
}

/// The agents' memory a place with `memory = true` takes of compartment `c`: each file their
/// adapters name ([`crate::adapter::Describe::memory`]) in their folders under `state`, as
/// (`memory/<agent>/<path>`, the file, the agreements whose information it carries). A
/// session's record carries the agreements its session took in (as a disposal finds it);
/// memory that names no session carries what any session of `c` took in, which cannot be
/// told apart: it goes in only while no session of `c` took another compartment's
/// information in.
fn memory_of(root: &Path, folders: Folders, c: &CompartmentId, today: &str) -> Result<Vec<Candidate>, crate::CptError> {
    let Some(state) = folders.state else { return Ok(Vec::new()) };
    let mut records: Vec<(PathBuf, String, CompartmentId)> = Vec::new();
    let mut took_in = false;
    for a in crate::agreement::load(root)?.into_iter().filter(|a| &a.reader == c) {
        let h = crate::dispose::holdings(root, &a.id, today)?;
        took_in |= !h.conversations.is_empty();
        // What a session wrote into the agent's memory is tagged where it lies.
        records.extend(h.held.iter().filter(|x| x.kind == "memory").map(|x| (x.path.clone(), a.id.clone(), a.owner.clone())));
        for conv in &h.conversations {
            records.extend(conv.records.iter().map(|r| (r.clone(), a.id.clone(), a.owner.clone())));
        }
    }
    let mut out = Vec::new();
    for adapter in crate::adapter::every(folders.config) {
        let d = adapter.describe();
        let home = crate::hosted::home(&*adapter, state, c);
        for m in &d.memory {
            let base = home.join(m.trim_end_matches('/'));
            let files: Vec<(String, PathBuf)> = if m.ends_with('/') {
                let mut f = crate::life::plain_files(&base, usize::MAX);
                f.sort();
                f.into_iter().map(|f| (format!("{}/{f}", m.trim_end_matches('/')), base.join(f))).collect()
            } else if fs::symlink_metadata(&base).is_ok_and(|md| md.is_file()) {
                vec![(m.clone(), base.clone())]
            } else {
                Vec::new()
            };
            for (rel, abs) in files {
                let mut foreign: Vec<(String, CompartmentId)> =
                    records.iter().filter(|(r, ..)| abs.starts_with(r)).map(|(_, id, owner)| (id.clone(), owner.clone())).collect();
                foreign.sort();
                foreign.dedup();
                let unknown = foreign.is_empty() && took_in;
                out.push(Candidate { rel: format!("memory/{}/{rel}", d.name), abs, foreign, unknown });
            }
        }
        if out.len() > MAX_FILES {
            return Err(format!("more than {MAX_FILES} files of the agents' memory of '{c}'").into());
        }
    }
    Ok(out)
}

fn plan_of(root: &Path, folders: Folders, c: &CompartmentId, to: &str, today: &str, claims: bool, any_status: bool) -> Result<Plan, crate::CptError> {
    crate::work::publication::ready(root, c)?;
    let dir = crate::life::folder_of(root, c)?;
    let label = crate::life::read_label(&dir)?;
    let place = label.backup.get(to).ok_or_else(|| {
        crate::CptError::not_found(format!(
            "'{c}' has no backup place '{to}' (a person writes [backup.{to}] in its label; it has: {})",
            label.backup.keys().cloned().collect::<Vec<_>>().join(", ")
        ))
    })?;
    if label.status != crate::label::Status::Active && !any_status {
        return Err(crate::CptError::refused(format!("compartment '{c}' is {}: nothing is backed up", label.status)));
    }
    if !crate::bundle::outside(root, &place.path)? {
        return Err(crate::CptError::refused(format!("backup.{to}: {} is inside the managed tree", place.path.display())));
    }
    let worker = match &place.put {
        None => None,
        Some(w) => {
            let config = folders.config.ok_or_else(|| format!("backup.{to} puts through '{w}', and there is no operator's folder to find it in"))?;
            let found = workers(config)?.remove(w);
            Some(found.ok_or_else(|| {
                crate::CptError::not_found(format!(
                    "backup.{to} puts through '{w}': the operator declares no [put.{w}] in {}",
                    config.join(CONFIG_FILE).display()
                ))
            })?)
        }
    };
    let agreements = crate::agreement::load(root)?;
    let index = crate::index::load(root)?;
    let mut p = Plan {
        schema: PLAN_SCHEMA,
        compartment: c.clone(),
        to: to.to_owned(),
        path: place.path.clone(),
        include: place.include.clone(),
        files: Vec::new(),
        parts: Vec::new(),
        refused: Vec::new(),
        secrets: Vec::new(),
        covers: None,
        owner_consent: true,
        memory: place.memory,
        claimed: 0,
        put: place.put.clone(),
        worker,
        sources: Vec::new(),
        bases: Vec::new(),
    };
    let mut items = Vec::new();
    let mut own = 0usize;
    let mut held: BTreeMap<String, Part> = BTreeMap::new();
    // The label and the areas, by their tags; then the agents' memory, by the sessions'
    // records (see memory_of).
    let mut candidates: Vec<Candidate> = Vec::new();
    for (rel, abs) in listing(root, &dir, &place.include)? {
        let tags = crate::origin::of_path_in(&index, &abs)?;
        let mut foreign: Vec<(String, CompartmentId)> = tags.iter().filter(|s| &s.owner != c).map(|s| (s.agreement.clone(), s.owner.clone())).collect();
        foreign.sort();
        foreign.dedup();
        candidates.push(Candidate { rel, abs, foreign, unknown: false });
    }
    let areas = candidates.len();
    if place.memory {
        candidates.extend(memory_of(root, folders, c, today)?);
    }
    let mut area_refused = None;
    for (i, Candidate { rel, abs, foreign, unknown }) in candidates.into_iter().enumerate() {
        if i == areas {
            area_refused = Some(p.refused.len());
        }
        let bytes = fs::read(&abs).map_err(|e| format!("{rel}: {e}"))?;
        let sha = crate::audit::sha256_hex(&bytes);
        if i < areas {
            items.push((rel.clone(), sha.clone()));
        }
        let refuse = |p: &mut Plan, why: String| p.refused.push(Refused { path: rel.clone(), why });
        if unknown {
            refuse(&mut p, "the agent's memory, while sessions here took in another compartment's information: no disposal could find what it carries".into());
            continue;
        }
        let dir_in = match foreign.as_slice() {
            [] => {
                own += 1;
                OWN.to_owned()
            }
            [(id, owner)] => {
                let Some(a) = agreements.iter().find(|a| &a.id == id) else {
                    refuse(&mut p, format!("carries information of agreement {id}, which {} no longer lists", crate::AGREEMENTS_FILE));
                    continue;
                };
                if !a.in_force(today) {
                    refuse(&mut p, format!("carries information of agreement {id}, which has ended: dispose of it (cpt agreement dispose)"));
                    continue;
                }
                let claim = place.claims.get(id);
                let basis = match (a.backup, claim) {
                    (Some(false), _) => {
                        refuse(&mut p, format!("the owner {owner} says backup = false in agreement {id}"));
                        continue;
                    }
                    (Some(true), _) => "owner",
                    (None, Some(_)) if claims => "claim",
                    (None, Some(_)) => {
                        refuse(
                            &mut p,
                            format!("agreement {id} rests on a claim, and a pack wants the owner's consent (backup = true) for what a rule backs up"),
                        );
                        continue;
                    }
                    (None, None) => {
                        refuse(&mut p, format!("carries information of agreement {id} ({owner}): its owner's consent (backup = true) or your claim in [backup.{to}.claims] lets it in"));
                        continue;
                    }
                };
                let d = part_dir(id);
                let part = held.entry(d.clone()).or_insert_with(|| {
                    let claim = (basis == "claim").then(|| claim.cloned()).flatten();
                    Part {
                        dir: d.clone(),
                        agreement: Some(id.clone()),
                        owner: Some(owner.clone()),
                        basis: Some(basis.into()),
                        claim_sha256: claim.as_deref().map(|c| crate::audit::sha256_hex(c.as_bytes())),
                        claim,
                        files: 0,
                    }
                });
                part.files += 1;
                d
            }
            more => {
                let ids: Vec<&str> = more.iter().map(|(id, _)| id.as_str()).collect();
                refuse(&mut p, format!("carries information of several agreements ({}): none could be disposed of alone", ids.join(", ")));
                continue;
            }
        };
        p.files.push(Entry { path: format!("{dir_in}/{rel}"), size: bytes.len() as u64, sha256: sha });
        p.sources.push(Source::File(abs));
    }
    p.parts.push(Part { dir: OWN.into(), agreement: None, owner: None, basis: None, claim: None, claim_sha256: None, files: own });
    for part in held.into_values() {
        if part.basis.as_deref() == Some("claim") {
            p.claimed += 1;
            p.owner_consent = false;
        }
        let id = part.agreement.clone().unwrap_or_default();
        let a = agreements.iter().find(|a| a.id == id);
        p.bases.push((id, a.and_then(|a| a.backup), part.claim.clone()));
        p.parts.push(part);
    }
    let area_refused = area_refused.unwrap_or(p.refused.len());
    let mut include = place.include.clone();
    include.sort();
    include.dedup();
    // What it covers is the label and the areas: the agents' memory left out does not count.
    if include == Area::ALL.to_vec() && area_refused == 0 {
        p.covers = Some(digest_of(&items));
    }
    if let Some(config) = folders.config {
        let store = crate::secrets::Store::host(config).unwrap_or_else(|_| crate::secrets::Store::new(config, crate::secrets::Backend::File));
        p.secrets = store.list(c).map(|v| v.into_iter().map(|i| i.name).collect()).unwrap_or_default();
    }
    Ok(p)
}

/// A generation made (`cpt.backup-pack/1`).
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
    pub covers: Option<String>,
    /// Older generations removed past the place's keep.
    pub removed: Vec<String>,
    /// The worker that carried it on, and the reference it gave it.
    pub put: Option<String>,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
}

/// Make the generation `p` plans, in its place, record it, and remove what the place's
/// `keep` no longer keeps. Holds the compartment's label lock (as a close and a disposal
/// do): the agreements' terms are read again under it, so a generation never holds an
/// agreement that has ended, and a disposal after it reaches it. `accepted`: `backup.toml`,
/// which declares the worker that carries it on, was checked.
pub fn pack(root: &Path, p: &Plan, by: &str, accepted: &crate::ext::Accepted) -> Result<Packed, crate::CptError> {
    let _lock = crate::label::lock(root, p.compartment.as_str())?;
    pack_held(root, p, by, false, accepted)
}

/// [`pack`], with the label lock already held by the caller. `for_restore`: a restore
/// backing up what it replaces, whatever the compartment's status; it removes no older
/// generation (the one being restored among them): the next backup does.
pub(crate) fn pack_held(root: &Path, p: &Plan, by: &str, for_restore: bool, accepted: &crate::ext::Accepted) -> Result<Packed, crate::CptError> {
    crate::work::publication::ready(root, &p.compartment)?;
    let dir = crate::life::folder_of(root, &p.compartment)?;
    let label = crate::life::read_label(&dir)?;
    let place = label.backup.get(&p.to).filter(|d| d.path == p.path && d.put == p.put && (for_restore || label.status == crate::label::Status::Active));
    let Some(place) = place else {
        return Err(crate::CptError::refused(format!("'{}' or its backup.{} changed since the plan: plan again", p.compartment, p.to)));
    };
    let today = crate::clock::today(root)?;
    let agreements = crate::agreement::load(root)?;
    for (id, backup, claim) in &p.bases {
        let now = agreements.iter().find(|a| &a.id == id);
        // A claim it rests on must still be the person's word, as planned.
        let same = now.is_some_and(|a| a.in_force(&today) && a.backup == *backup) && (claim.is_none() || place.claims.get(id) == claim.as_ref());
        if !same {
            return Err(crate::CptError::refused(format!("agreement {id} changed or ended since the plan: plan again")));
        }
    }
    let now = crate::clock::now_unix();
    let day = crate::clock::date(now).replace('-', "");
    let n = list(root, Some(&p.compartment))?.iter().filter(|e| e["event"] == "backup").count() + 1;
    let id = format!("{}-{day}-b{n}", p.compartment);
    let head = crate::audit::verify_open(root)?;
    let manifest = json!({
        "schema": SCHEMA, "kind": "backup", "id": id, "compartment": p.compartment, "to": p.to,
        "at": crate::clock::rfc3339(now), "by": by, "include": p.include,
        "files": p.files, "parts": p.parts, "refused": p.refused.len(), "secrets": p.secrets,
        "covers": p.covers, "audit_head": { "lines": head.lines, "head": head.head },
    });
    let (fin, manifest_sha256) = crate::bundle::write(&p.path, &id, &p.files, &p.sources, &manifest)?;
    let parts: Vec<Value> = p
        .parts
        .iter()
        .filter(|x| x.agreement.is_some())
        .map(|x| json!({ "dir": x.dir, "agreement": x.agreement, "owner": x.owner, "basis": x.basis, "claim_sha256": x.claim_sha256, "files": x.files }))
        .collect();
    crate::audit::append(
        root,
        &json!({
            "tool": "cpt backup", "access": "backup", "event": "backup", "allowed": true,
            "compartment": p.compartment, "to": p.to, "id": id, "path": fin, "manifest_sha256": manifest_sha256,
            "files": p.files.len(), "refused": p.refused.len(), "covers": p.covers, "parts": parts, "by": by,
        }),
    )?;
    let mut removed = Vec::new();
    if let Some(keep) = place.keep.filter(|_| !for_restore) {
        let mine: Vec<Generation> = generations(root, &p.compartment)?.into_iter().filter(|g| g.to == p.to).collect();
        let extra = mine.len().saturating_sub(keep as usize);
        for g in mine.into_iter().take(extra) {
            if g.path.is_dir() {
                fs::remove_dir_all(&g.path).map_err(|e| format!("{}: {e}", g.path.display()))?;
            }
            crate::audit::append(
                root,
                &json!({ "tool": "cpt backup", "access": "backup", "event": "backup-removed", "allowed": true,
                         "compartment": p.compartment, "to": p.to, "id": g.id, "path": g.path, "why": format!("keep = {keep}"), "by": by }),
            )?;
            removed.push(g.id);
        }
    }
    let mut reference = None;
    if let (Some(name), Some(w)) = (&p.put, &p.worker) {
        let parts: Vec<crate::put::PartRef> = p.parts.iter().map(|x| crate::put::PartRef { dir: x.dir.clone(), agreement: x.agreement.clone() }).collect();
        // Recorded before it is handed over: a disposal reaches whatever got there.
        crate::audit::append(
            root,
            &json!({ "tool": "cpt backup", "access": "backup", "event": "backup-put", "allowed": true, "compartment": p.compartment,
                     "to": p.to, "id": id, "put": name, "parts": parts, "by": by }),
        )?;
        let r = crate::put::put(name, w, p.compartment.as_str(), &id, &fin, &manifest_sha256, &parts, accepted);
        crate::audit::append(
            root,
            &json!({ "tool": "cpt backup", "access": "backup", "event": "backup-put-done", "allowed": r.is_ok(), "compartment": p.compartment,
                     "to": p.to, "id": id, "put": name, "ok": r.is_ok(), "ref": r.as_ref().ok().cloned().flatten(), "error": r.as_ref().err(), "by": by }),
        )?;
        match r {
            Ok(x) => reference = x,
            Err(e) => {
                return Err(crate::CptError::from(format!(
                    "generation {id} is made at {}, but it did not reach '{name}': {e} (it does not count as backed up; back up again)",
                    fin.display()
                )))
            }
        }
    }
    Ok(Packed {
        schema: "cpt.backup-pack/1",
        id,
        compartment: p.compartment.clone(),
        to: p.to.clone(),
        path: fin,
        manifest_sha256,
        files: p.files.len(),
        refused: p.refused.clone(),
        covers: p.covers.clone(),
        removed,
        put: p.put.clone(),
        reference,
    })
}

/// The log's backup lines (`backup`, `backup-removed`, `backup-part-removed`, and a
/// worker's `backup-put`, `backup-put-done`, `backup-put-part-removed`), of compartment `c`
/// or all.
pub fn list(root: &Path, c: Option<&CompartmentId>) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    crate::audit::each(root, &mut |l| {
        if l["access"] == "backup"
            && matches!(
                l["event"].as_str(),
                Some("backup" | "backup-removed" | "backup-part-removed" | "backup-put" | "backup-put-done" | "backup-put-part-removed")
            )
            && c.is_none_or(|c| l["compartment"].as_str() == Some(c.as_str()))
        {
            out.push(l);
        }
        Ok(true)
    })?;
    Ok(out)
}

/// When the last generation at place `to` was made, among the backup lines of one
/// compartment ([`list`]).
pub fn last_at(lines: &[Value], to: &str) -> Option<i64> {
    lines.iter().rev().find(|l| l["event"] == "backup" && l["to"] == to).and_then(|l| l["time"].as_str().and_then(crate::clock::parse))
}

/// The log's copies of the audit log (`backup-audit`), oldest first.
pub fn list_audit(root: &Path) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    crate::audit::each(root, &mut |l| {
        if l["access"] == "backup" && l["event"] == "backup-audit" {
            out.push(l);
        }
        Ok(true)
    })?;
    Ok(out)
}

/// A generation the log says is there: made and not removed.
#[derive(Debug, Clone, Serialize)]
pub struct Generation {
    pub id: String,
    pub to: String,
    pub path: PathBuf,
    pub covers: Option<String>,
    /// Its agreement parts not yet removed: (folder, agreement).
    pub parts: Vec<(String, String)>,
    /// Where its place has a worker: whether the worker carried it on.
    pub put: Option<bool>,
}

/// Compartment `c`'s generations, oldest first.
pub fn generations(root: &Path, c: &CompartmentId) -> Result<Vec<Generation>, String> {
    let lines = list(root, Some(c))?;
    let mut out: Vec<Generation> = Vec::new();
    for l in &lines {
        let id = l["id"].as_str().unwrap_or_default().to_owned();
        match l["event"].as_str() {
            Some("backup") => out.push(Generation {
                id,
                to: l["to"].as_str().unwrap_or_default().to_owned(),
                path: PathBuf::from(l["path"].as_str().unwrap_or_default()),
                covers: l["covers"].as_str().map(str::to_owned),
                parts: l["parts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| Some((x["dir"].as_str()?.to_owned(), x["agreement"].as_str()?.to_owned())))
                    .collect(),
                put: None,
            }),
            Some(e @ ("backup-put" | "backup-put-done")) => {
                if let Some(g) = out.iter_mut().find(|g| g.id == id) {
                    g.put = Some(e == "backup-put-done" && l["ok"] == true);
                }
            }
            Some("backup-removed") => out.retain(|g| g.id != id),
            Some("backup-part-removed") => {
                let d = l["dir"].as_str().unwrap_or_default();
                if let Some(g) = out.iter_mut().find(|g| g.id == id) {
                    g.parts.retain(|(dir, _)| dir != d);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Whether compartment `c` is backed up as it is now: at one of its places, the last
/// generation holds everything a backup can hold of it, unchanged since.
pub fn backed_up(root: &Path, c: &CompartmentId) -> Result<bool, String> {
    let dir = crate::life::folder_of(root, c).map_err(|e| e.to_string())?;
    let label = crate::life::read_label(&dir)?;
    let gens = generations(root, c)?;
    let now = content_digest(root, c)?;
    Ok(label.backup.keys().any(|to| gens.iter().rev().find(|g| &g.to == to).is_some_and(|g| g.covers.as_deref() == Some(now.as_str()) && g.put != Some(false))))
}

/// Compartment `c`'s generations holding agreement `agreement`'s part, as (generation, its
/// folder, the part's folder).
pub fn holding(root: &Path, c: &CompartmentId, agreement: &str) -> Result<Vec<(String, PathBuf, String)>, String> {
    Ok(generations(root, c)?
        .into_iter()
        .flat_map(|g| g.parts.iter().filter(|(_, a)| a == agreement).map(|(d, _)| (g.id.clone(), g.path.clone(), d.clone())).collect::<Vec<_>>())
        .collect())
}

/// A part of a generation a worker was handed and has not confirmed removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PutHeld {
    pub id: String,
    /// The worker (`[put.<name>]`).
    pub put: String,
    pub dir: String,
}

/// Compartment `c`'s generations handed to a worker with agreement `agreement`'s part, and
/// not removed there: whether the worker finished or not, and whether the generation is
/// still in its folder or not (a worker keeps what it was given).
pub fn put_holding(root: &Path, c: &CompartmentId, agreement: &str) -> Result<Vec<PutHeld>, String> {
    let mut out: Vec<PutHeld> = Vec::new();
    for l in list(root, Some(c))? {
        let id = l["id"].as_str().unwrap_or_default();
        match l["event"].as_str() {
            Some("backup-put") => {
                for x in l["parts"].as_array().into_iter().flatten().filter(|x| x["agreement"].as_str() == Some(agreement)) {
                    let (Some(put), Some(dir)) = (l["put"].as_str(), x["dir"].as_str()) else { continue };
                    out.push(PutHeld { id: id.to_owned(), put: put.to_owned(), dir: dir.to_owned() });
                }
            }
            Some("backup-put-part-removed") => out.retain(|h| !(h.id == id && Some(h.dir.as_str()) == l["dir"].as_str())),
            _ => {}
        }
    }
    Ok(out)
}

/// What removing an agreement's part from the generations did.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PartsRemoved {
    /// (generation, part folder) removed.
    pub removed: Vec<(String, String)>,
    /// (generation, worker) where a worker removed the part.
    pub put_removed: Vec<(String, String)>,
    /// (generation, why) not reached: its place is not there now, or its worker did not
    /// confirm (try again later).
    pub unreached: Vec<(String, String)>,
}

/// Remove agreement `agreement`'s part from every generation of compartment `c` (its
/// disposal reaching the backups), each recorded before it goes; then from what workers
/// were handed (the operator's workers in `workers_of`, checked), each recorded once the worker confirms.
/// A generation whose place is not there now (a disk not mounted), or whose worker does not
/// confirm, is not reached and is tried again by the next disposal. Under the label lock,
/// as a backup is made.
pub fn remove_part(
    root: &Path,
    workers_of: Option<(&Path, &crate::ext::Accepted)>,
    c: &CompartmentId,
    agreement: &str,
    by: &str,
) -> Result<PartsRemoved, String> {
    let _lock = crate::label::lock(root, c.as_str())?;
    let mut out = PartsRemoved::default();
    for (gen, path, dir) in holding(root, c, agreement)? {
        let place = path.parent().map(Path::to_path_buf).unwrap_or_default();
        if !path.is_dir() && !place.is_dir() {
            out.unreached.push((gen, format!("{} is not there", place.display())));
            continue;
        }
        let part = path.join(&dir);
        crate::audit::append(
            root,
            &json!({ "tool": "cpt agreement dispose", "access": "backup", "event": "backup-part-removed", "allowed": true,
                     "compartment": c, "id": gen, "dir": dir, "agreement": agreement, "path": part, "by": by }),
        )?;
        if part.exists() {
            fs::remove_dir_all(&part).map_err(|e| format!("{}: {e}", part.display()))?;
        }
        out.removed.push((gen, dir));
    }
    let held = put_holding(root, c, agreement)?;
    if held.is_empty() {
        return Ok(out);
    }
    let known = workers_of
        .ok_or_else(|| "its worker is not used now: there is no operator's folder, or its files wait for cpt ext accept".to_owned())
        .and_then(|(config, accepted)| Ok((workers(config)?, accepted)));
    for h in held {
        let r = known.as_ref().map_err(String::clone).and_then(|(ws, accepted)| {
            let w = ws.get(&h.put).ok_or_else(|| format!("the operator declares no [put.{}] now", h.put))?;
            crate::put::remove(&h.put, w, c.as_str(), &h.id, Some(&crate::put::PartRef { dir: h.dir.clone(), agreement: Some(agreement.to_owned()) }), accepted)
        });
        match r {
            Ok(()) => {
                crate::audit::append(
                    root,
                    &json!({ "tool": "cpt agreement dispose", "access": "backup", "event": "backup-put-part-removed", "allowed": true,
                             "compartment": c, "id": h.id, "dir": h.dir, "agreement": agreement, "put": h.put, "by": by }),
                )?;
                out.put_removed.push((h.id, h.put));
            }
            Err(e) => out.unreached.push((format!("{} at {}", h.id, h.put), e)),
        }
    }
    Ok(out)
}

/// What a look at a generation found (`cpt.backup-verify/1`).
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
    /// Agreement parts no longer there: disposed of (with a tree, its log says so).
    pub removed_parts: Vec<String>,
    /// With a tree: whether its log records this manifest (`matches`, `differs`, `absent`).
    pub recorded: Option<&'static str>,
}

/// Check generation `dir` against its manifest. An agreement part wholly gone counts as
/// disposed of; with `root`, the tree's log must say so, and must record the manifest.
pub fn verify(dir: &Path, root: Option<&Path>) -> Result<Verified, String> {
    let c = crate::bundle::check(dir, &[SCHEMA])?;
    let mut v = Verified {
        schema: "cpt.backup-verify/1",
        path: dir.to_path_buf(),
        ok: false,
        id: None,
        compartment: None,
        manifest_sha256: c.manifest_sha256.clone(),
        files: c.files,
        problems: c.problems.clone(),
        removed_parts: Vec::new(),
        recorded: None,
    };
    let Some(m) = &c.manifest else {
        return Ok(v);
    };
    v.id = m["id"].as_str().map(str::to_owned);
    v.compartment = m["compartment"].as_str().map(str::to_owned);
    let parts: Vec<Part> = serde_json::from_value(m["parts"].clone()).unwrap_or_default();
    let entries: Vec<Entry> = serde_json::from_value(m["files"].clone()).unwrap_or_default();
    let logged = match (root, &v.compartment) {
        (Some(root), Some(c)) => Some(list(root, Some(&CompartmentId::new(c).map_err(|e| e.to_string())?))?),
        _ => None,
    };
    for part in parts.iter().filter(|p| p.agreement.is_some()) {
        let prefix = format!("{}/", part.dir);
        let in_part: Vec<&Entry> = entries.iter().filter(|e| e.path.starts_with(&prefix)).collect();
        let gone = !dir.join(&part.dir).exists() && in_part.iter().all(|e| c.missing.contains(&e.path));
        if !gone {
            continue;
        }
        if let Some(lines) = &logged {
            let said = lines.iter().any(|l| l["event"] == "backup-part-removed" && l["id"].as_str() == v.id.as_deref() && l["dir"] == part.dir.as_str());
            if !said {
                v.problems.push(format!("{}: gone, and this tree's log records no disposal of it", part.dir));
                continue;
            }
        }
        let missing: Vec<String> = in_part.iter().map(|e| format!("{}: missing", e.path)).collect();
        v.problems.retain(|p| !missing.contains(p));
        v.removed_parts.push(part.dir.clone());
    }
    if let (Some(lines), Some(id)) = (&logged, &v.id) {
        v.recorded = Some(match lines.iter().find(|e| e["event"] == "backup" && e["id"] == id.as_str()) {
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

// ---- the audit log ---------------------------------------------------------------------

/// `[audit.<name>]` of the operator's `backup.toml`: where the audit log is copied.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditPlace {
    pub path: PathBuf,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    #[serde(default)]
    audit: BTreeMap<String, AuditPlace>,
    #[serde(default)]
    put: BTreeMap<String, crate::put::Worker>,
}

impl ConfigFile {
    fn parse(text: &str) -> Result<Self, String> {
        let mut f: ConfigFile = toml::from_str(text).map_err(|e| e.to_string())?;
        for (name, a) in &f.audit {
            crate::bundle::check_place("audit", name, &a.path)?;
        }
        for (name, w) in &mut f.put {
            w.check("put", name, crate::put::OWN_SETTINGS)?;
        }
        Ok(f)
    }

    /// `<config>/backup.toml`, checked; empty without it.
    fn load(config: &Path) -> Result<Self, String> {
        let p = config.join(CONFIG_FILE);
        match fs::read_to_string(&p) {
            Ok(t) => Self::parse(&t).map_err(|e| format!("{}: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }
}

/// Whether `text` is a `backup.toml` cpt reads (for `cpt config put`).
pub fn check_config(text: &str) -> Result<(), String> {
    ConfigFile::parse(text).map(|_| ())
}

/// The workers the operator declares (`[put.<name>]` of `<config>/backup.toml`).
pub fn workers(config: &Path) -> Result<BTreeMap<String, crate::put::Worker>, String> {
    Ok(ConfigFile::load(config)?.put)
}

/// The folder of an audit copy: the operator's `[audit.<place>]`, or `place` itself when it
/// is an absolute folder.
pub fn audit_folder(config: &Path, place: &str) -> Result<PathBuf, crate::CptError> {
    match audit_places(config)?.remove(place) {
        Some(p) => Ok(p.path),
        None if Path::new(place).is_absolute() => Ok(PathBuf::from(place)),
        None => Err(crate::CptError::not_found(format!("no [audit.{place}] in {}, and {place} is no absolute folder", config.join(CONFIG_FILE).display()))),
    }
}

/// The places the operator names for the audit log (`<config>/backup.toml`); none without it.
pub fn audit_places(config: &Path) -> Result<BTreeMap<String, AuditPlace>, String> {
    Ok(ConfigFile::load(config)?.audit)
}

/// The audit log copied (`cpt.backup-audit/1`).
#[derive(Debug, Clone, Serialize)]
pub struct AuditCopied {
    pub schema: &'static str,
    pub to: String,
    pub path: PathBuf,
    /// Sealed segments copied now, and those already there (checked against their seals).
    pub copied: Vec<String>,
    pub already: usize,
    /// The lines and the head the copy holds: write the head down elsewhere too.
    pub lines: u64,
    pub head: String,
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    cpt_client::files::replace(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// A copy of the audit log held against the tree's (`cpt.audit-against/1`).
#[derive(Debug, Clone, Serialize)]
pub struct AuditAgainst {
    pub schema: &'static str,
    pub copy: PathBuf,
    /// The lines and the head the copy holds (its `head.json`).
    pub copy_lines: u64,
    pub copy_head: String,
    /// The tree's log now.
    pub lines: u64,
    pub head: String,
    /// Whether the tree's log goes on from the copy: its line where the copy ends has the
    /// copy's head, and the seals both hold agree. `None`: the tree no longer keeps that
    /// line (its segment pruned) and no seal ends there.
    pub matches: Option<bool>,
    pub problems: Vec<String>,
}

/// Hold the copy of the audit log at `copy` ([`audit_copy`]) against the tree's log: a log
/// rewritten whole, so that it verifies on its own, no longer goes on from the head written
/// down outside the tree. The tree's log is verified first.
pub fn audit_against(root: &Path, copy: &Path) -> Result<AuditAgainst, String> {
    let v = crate::audit::verify(root)?;
    let hp = copy.join("head.json");
    let h: Value = serde_json::from_slice(&fs::read(&hp).map_err(|e| format!("{}: {e}", hp.display()))?).map_err(|e| format!("{}: {e}", hp.display()))?;
    let (Some(n), Some(head)) = (h["lines"].as_u64(), h["head"].as_str()) else {
        return Err(format!("{} names no lines and head", hp.display()));
    };
    let mut a = AuditAgainst {
        schema: "cpt.audit-against/1",
        copy: copy.to_path_buf(),
        copy_lines: n,
        copy_head: head.to_owned(),
        lines: v.lines,
        head: v.head.clone(),
        matches: None,
        problems: Vec::new(),
    };
    let seals = crate::audit::seals(root)?;
    // The seals the copy holds: each must be the tree's seal of the same lines.
    let copied = fs::read_to_string(copy.join("segments").join("seals.jsonl")).unwrap_or_default();
    for (i, l) in copied.lines().enumerate() {
        let Ok(c) = serde_json::from_str::<crate::audit::Seal>(l) else {
            a.problems.push(format!("the copy's seals.jsonl line {}: not a seal", i + 1));
            continue;
        };
        match seals.iter().find(|s| s.first == c.first) {
            Some(s) if *s == c => {}
            Some(_) => a.problems.push(format!("the seal of lines {}-{} differs from the copy's", c.first + 1, c.last + 1)),
            None => a.problems.push(format!("the tree has no seal of lines {}-{}, which the copy holds", c.first + 1, c.last + 1)),
        }
    }
    let at = if n == 0 {
        Some(crate::audit::genesis().to_owned())
    } else if v.lines < n {
        a.problems.push(format!("the tree's log has {} lines, fewer than the {n} the copy holds: lines were removed", v.lines));
        None
    } else if let Some(s) = seals.iter().find(|s| s.last == n - 1) {
        Some(s.head.clone())
    } else {
        let mut found = None;
        crate::audit::scan(root, n - 1, &mut |seq, line| {
            if seq == n - 1 {
                found = serde_json::from_str::<Value>(line).ok().and_then(|l| l["hash"].as_str().map(str::to_owned));
            }
            Ok(false)
        })?;
        found
    };
    match at {
        Some(h) if h == head => {}
        Some(_) => a.problems.push(format!("line {n} of the tree's log is not the one the copy ends with: the log was rewritten since the copy")),
        None if v.lines >= n => {
            a.problems.push(format!("the tree no longer keeps line {n} (its segment was pruned): compare the head with a later copy"));
            a.matches = None;
            return Ok(a);
        }
        None => {}
    }
    a.matches = Some(a.problems.is_empty());
    Ok(a)
}

/// Copy the tree's audit log to place `to` at `dest`: the sealed segments not there yet
/// (they never change; those there are checked against their seals), the seals, and the
/// open segment's whole lines, whose chain is recomputed: the copy's head is recorded.
pub fn audit_copy(root: &Path, to: &str, dest: &Path, by: &str) -> Result<AuditCopied, crate::CptError> {
    if !crate::bundle::outside(root, dest)? {
        return Err(crate::CptError::refused(format!("audit.{to}: {} is inside the managed tree", dest.display())));
    }
    // A copy there already is evidence: the log must go on from it before it is replaced.
    if dest.join("head.json").is_file() {
        let a = audit_against(root, dest)?;
        if a.matches == Some(false) {
            return Err(crate::CptError::refused(format!(
                "the tree's log does not go on from the copy at {}: {}. The copy is kept as it is (cpt audit verify --against)",
                dest.display(),
                a.problems.join("; ")
            )));
        }
    }
    let segs = dest.join("segments");
    fs::create_dir_all(&segs).map_err(|e| format!("{}: {e}", segs.display()))?;
    let seals = crate::audit::seals(root)?;
    let mut copied = Vec::new();
    let mut already = 0;
    for s in &seals {
        let there = segs.join(s.file_name());
        if there.is_file() {
            let b = fs::read(&there).map_err(|e| format!("{}: {e}", there.display()))?;
            if crate::audit::sha256_hex(&b) != s.sha256 {
                return Err(format!("{} differs from its seal: the copy was changed", there.display()).into());
            }
            already += 1;
            continue;
        }
        let src = crate::audit::segment_path(root, s);
        let Ok(b) = fs::read(&src) else { continue }; // pruned here: kept only where it was copied before
        if crate::audit::sha256_hex(&b) != s.sha256 {
            return Err(format!("{} differs from its seal: cpt audit verify", src.display()).into());
        }
        write_file(&there, &b)?;
        copied.push(s.file_name());
    }
    let mut seal_lines = Vec::new();
    for s in &seals {
        seal_lines.extend(serde_json::to_vec(s).map_err(|e| e.to_string())?);
        seal_lines.push(b'\n');
    }
    write_file(&segs.join("seals.jsonl"), &seal_lines)?;
    let open = fs::read(crate::audit::log_path(root)).unwrap_or_default();
    let whole = match open.iter().rposition(|b| *b == b'\n') {
        Some(n) => &open[..n + 1],
        None => &open[..0],
    };
    let (mut seq, mut prev) = crate::audit::open_start(&seals);
    for line in String::from_utf8_lossy(whole).lines() {
        let (_, h) = crate::audit::check_line(&prev, seq, line)?;
        prev = h;
        seq += 1;
    }
    write_file(&dest.join("audit.jsonl"), whole)?;
    let at = crate::clock::rfc3339(crate::clock::now_unix());
    write_file(&dest.join("head.json"), &serde_json::to_vec_pretty(&json!({ "lines": seq, "head": prev, "at": at })).map_err(|e| e.to_string())?)?;
    crate::audit::append(
        root,
        &json!({ "tool": "cpt backup", "access": "backup", "event": "backup-audit", "allowed": true, "compartment": "*",
                 "to": to, "path": dest, "lines": seq, "head": prev, "copied": copied.len(), "by": by }),
    )?;
    Ok(AuditCopied { schema: "cpt.backup-audit/1", to: to.to_owned(), path: dest.to_path_buf(), copied, already, lines: seq, head: prev })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(rest: &str) -> Result<Label, String> {
        let abs = std::env::temp_dir().join("srv").display().to_string();
        Label::parse(&format!("compartment = \"c\"\n[backup.nas]\npath = '{abs}'\n{rest}"))
    }

    #[test]
    fn a_place_takes_every_area_by_default_and_checks_its_fields() {
        let l = label("").unwrap();
        assert_eq!(l.backup["nas"].include, Area::ALL.to_vec());
        assert!(label("include = []\n").unwrap_err().contains("include"));
        assert!(label("include = [\"secrets\"]\n").is_err(), "secrets are no area");
        assert!(label("every = \"10m\"\n").unwrap_err().contains("hour"));
        assert!(label("every = \"1d\"\n").is_ok());
        assert!(label("keep = 0\n").unwrap_err().contains("keep"));
        assert!(label("[backup.nas.claims]\nnda-1 = \"\"\n").unwrap_err().contains("why"));
        assert!(label("[backup.nas.claims]\nnda-1 = \"NDA 5: copies to our own storage\"\n").is_ok());
        assert!(label("memory = true\n").unwrap().backup["nas"].memory);
        assert!(!label("").unwrap().backup["nas"].memory, "not by default");
    }

    #[test]
    fn an_agreements_part_is_named_safely() {
        assert_eq!(part_dir("nda-2026-ab"), "agreements/nda-2026-ab");
        assert!(part_dir("../x").starts_with("agreements/a-"));
        assert!(part_dir("NDA 2026/A").starts_with("agreements/a-"));
    }
}
