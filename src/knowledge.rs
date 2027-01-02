//! Knowledge: what a compartment's sessions learn and keep, and what becomes everyone's.
//!
//! * A compartment's knowledge is notes in its own `knowledge/` folder: its sessions read and
//!   write them like any file of the compartment; no other compartment sees them.
//! * Common knowledge is `common/knowledge/`: every compartment reads it, none writes it.
//! * A note becomes common only when the person promotes it (`cpt knowledge promote`,
//!   at a terminal): the person reads it and judges that it holds nothing of the compartment
//!   that others must not know. A session may only propose (the cpt tool
//!   `propose_knowledge`); the proposal waits in the person's queue. A note that carries
//!   another compartment's information (by an agreement) is never promoted.
//!
//! Every promotion is in the audit log with the note's hash and where it came from.
//!
//! Skills are knowledge too (`knowledge/skills/<name>/`, see [`crate::skills`]): a skill is
//! proposed and promoted whole, as its folder.

use crate::label::CompartmentId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// The folder of knowledge in a compartment.
pub const DIR: &str = "knowledge";

/// A session's proposal to make a note common.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    #[serde(default)]
    pub tree: String,
    pub compartment: CompartmentId,
    /// The note, relative to the compartment's `knowledge/`.
    pub note: String,
    pub why: String,
    pub by: String,
    pub at: i64,
}

fn proposals_path(state: &Path) -> PathBuf {
    state.join("knowledge").join("proposed.json")
}

pub fn proposals(state: &Path) -> Result<Vec<Proposal>, String> {
    match fs::read(proposals_path(state)) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", proposals_path(state).display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

fn save(state: &Path, p: &[Proposal]) -> Result<(), String> {
    crate::channel::write_json(&proposals_path(state), &json!(p))
}

fn clean(note: &str) -> Result<String, String> {
    let n = note.trim().trim_start_matches("knowledge/").to_owned();
    if n.is_empty() || n.starts_with('/') || n.split('/').any(|x| x == ".." || x.is_empty() || x.starts_with('.')) || n.len() > 200 {
        return Err(format!("{note:?}: a note in the compartment's knowledge/ folder"));
    }
    Ok(n)
}

fn compartment_dir(root: &Path, c: &CompartmentId) -> Result<PathBuf, crate::CptError> {
    crate::run::compartments(root)?.into_iter().find(|(x, _)| x == c).map(|(_, d)| d).ok_or_else(|| crate::CptError::not_found(format!("no compartment '{c}'")))
}

fn common_dir(root: &Path) -> Result<PathBuf, String> {
    crate::run::compartments(root)?
        .into_iter()
        .find(|(c, _)| c.is_common())
        .map(|(_, d)| d)
        .ok_or_else(|| "this tree has no common compartment (common/.label.toml, compartment = \"common\")".into())
}

/// The notes of `c` (or of every compartment), with what they carry, and the common ones.
pub fn list(root: &Path, c: Option<&CompartmentId>) -> Result<Value, String> {
    let mut notes = Vec::new();
    for (id, dir) in crate::run::compartments(root)? {
        if c.is_some_and(|c| c != &id) {
            continue;
        }
        let k = dir.join(DIR);
        let mut files = Vec::new();
        files.extend(crate::life::plain_files(&k, usize::MAX));
        for rel in files {
            let p = k.join(&rel);
            let carries: Vec<_> = crate::origin::of_path(root, &p)?.into_iter().filter(|s| s.owner != id).collect();
            notes.push(json!({ "compartment": id, "note": rel, "path": p, "carries": carries, "common": id.is_common() }));
        }
    }
    Ok(json!({ "notes": notes }))
}

/// The intake source a compartment's knowledge flags land in: `inbox/flags/`, picked up by a
/// `[intake.flags] kind = "drop"` source and the recipes it opens (a curator's).
pub const FLAGS: &str = "flags";

/// The kinds of knowledge flag.
pub const FLAG_KINDS: &[&str] = &["wrong", "stale", "missing"];

/// A session reports knowledge it found wrong, stale or missing (`target` is a note or a
/// skill folder of its compartment's or common's `knowledge/`, or `missing`). Sessions do not
/// write `inbox/`, so cpt writes the flag there for it, as an item of the compartment's
/// `flags` drop source, with the tags of everything the session took in: a flag may repeat
/// what it read. Only a compartment whose label takes flags (`[intake.flags]`, a drop
/// source) gets them; one that does not has no one to read them.
#[allow(clippy::too_many_arguments)]
pub fn flag(
    root: &Path,
    c: &CompartmentId,
    run: &str,
    target: &str,
    kind: &str,
    what: &str,
    suggestion: Option<&str>,
    sha256: Option<&str>,
    now: i64,
) -> Result<String, String> {
    flag_for(root, c, run, run, Some(run), None, None, target, kind, what, suggestion, sha256, now)
}

/// Shared implementation for `flag_knowledge` (both internal `cpt run` sessions and scoped
/// external grants). `session_key` selects the origin tags inherited (`<run>` or `grant:<id>`).
#[allow(clippy::too_many_arguments)]
pub fn flag_for(
    root: &Path,
    c: &CompartmentId,
    session_key: &str,
    actor: &str,
    run: Option<&str>,
    grant: Option<&str>,
    destination: Option<&str>,
    target: &str,
    kind: &str,
    what: &str,
    suggestion: Option<&str>,
    sha256: Option<&str>,
    now: i64,
) -> Result<String, String> {
    let dir = compartment_dir(root, c)?;
    let label = crate::label::read(&dir)?;
    if !label.intake.get(FLAGS).is_some_and(|s| s.kind == crate::intake::Kind::Drop) {
        return Err(format!(
            "compartment '{c}' takes no knowledge flags: its label has no [intake.{FLAGS}] drop source (a person adds one, with the recipe that reads them). Say what you found in your answer instead"
        ));
    }
    if !FLAG_KINDS.contains(&kind) {
        return Err(format!("kind {kind:?}: one of {}", FLAG_KINDS.join(", ")));
    }
    let target = if target.trim() == "missing" { "missing".to_owned() } else { clean(target)? };
    let sha256 = match sha256 {
        None => None,
        Some(h) => Some(cpt_client::sha256_pin(h).ok_or("sha256: the version read, 64 hex digits (or leave it out)")?),
    };
    let one_line = |s: &str| s.lines().next().unwrap_or_default().chars().take(300).collect::<String>();
    let (what, suggestion) = (what.trim(), suggestion.map(str::trim).filter(|s| !s.is_empty()));
    if what.is_empty() || what.len() > 8_000 || suggestion.is_some_and(|s| s.len() > 8_000) {
        return Err("what (and suggestion): a short text, at most 8000 bytes each".into());
    }
    let mut text = format!("---\ntarget: {target}\nkind: {kind}\n");
    if let Some(h) = &sha256 {
        text.push_str(&format!("sha256: {h}\n"));
    }
    if run.is_some() {
        text.push_str(&format!("run: {}\n", one_line(actor)));
    } else {
        text.push_str(&format!("by: {}\n", one_line(actor)));
    }
    text.push_str(&format!("at: {now}\n---\n\n{what}\n"));
    if let Some(s) = suggestion {
        text.push_str(&format!("\n## Suggestion\n\n{s}\n"));
    }
    let folder = dir.join(crate::life::INBOX).join(FLAGS);
    fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let stem: String = session_key.chars().filter(|x| x.is_ascii_alphanumeric()).take(12).collect();
    let mut n = 0;
    let path = loop {
        let p = folder.join(format!("{now}-{stem}-{n}.md"));
        if !p.exists() {
            break p;
        }
        n += 1;
    };
    let carried = crate::origin::of_session(root, session_key)?;
    let mut event = json!({
        "tool": "cpt flag_knowledge",
        "access": "write",
        "allowed": true,
        "path": path,
        "session": c,
        "compartment": c,
        "derived_from": carried,
        "target": target,
        "kind": kind,
        "content_sha256": crate::audit::sha256_hex(text.as_bytes()),
    });
    if let Some(r) = run {
        event["run"] = json!(r);
    }
    if let Some(g) = grant {
        event["grant"] = json!(g);
    }
    if let Some(d) = destination {
        event["destination"] = json!(d);
    }
    crate::audit::append(root, &event)?;
    // Whole or not at all: the log's line above names these bytes.
    cpt_client::files::replace(&path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(format!("flagged ({kind}, {target}): it waits for this compartment's curator in inbox/{FLAGS}/"))
}

/// Resolve and containment-check a knowledge note or skill path inside `c`'s `knowledge/` folder.
pub fn note_path(root: &Path, c: &CompartmentId, note: &str) -> Result<PathBuf, String> {
    let note = clean(note)?;
    let k = compartment_dir(root, c).map_err(|e| e.message)?.join(DIR);
    let p = k.join(&note);
    match own(&k, &p) {
        Ok(real) => Ok(real),
        Err(e) if !e.is_empty() => Err(e),
        Err(_) => Err(format!("no note {note} in {c}'s knowledge/ (a skill is named by its folder, with its SKILL.md)")),
    }
}

/// How the knowledge loop runs, item by item (a note, or a skill folder), for the works and
/// launches of `scope` (the compartments whose use is counted: a session's own only, since
/// another compartment's activity is its own business; all of them for the person):
///
/// * `delivered`: launches that were given the skill (any version), `delivered_now` at its
///   current version.
/// * `used`: knowledge-used receipts (a person confirmed an accepted work used the note).
/// * `flags`: open flags on it (`inbox/flags/`): ones about the current version, or, without
///   a version, newer than its last change.
/// * `state`: `reported_problem` (open flags), `verified` (the current version was in an
///   accepted work: given to its run, or confirmed used), `changed_since_verified` (an older
///   one was), or `unverified`. Time alone never makes knowledge stale: only flags do.
///
/// The totals say whether the loop closes: what is common, what reached a session, what
/// was used.
/// Days a pending knowledge promotion proposal may wait before hygiene reports it stale.
pub const PROPOSAL_STALE_DAYS: i64 = 14;

/// How the knowledge loop runs, item by item, without reading promotion proposals.
pub fn health(root: &Path, scope: &[CompartmentId]) -> Result<Value, String> {
    health_with_proposals(root, None, scope, 0)
}

/// How the knowledge loop runs, item by item, plus a `hygiene` summary covering unused
/// knowledge (retirement candidates) and, when `state` is given, duplicate, superseded, and
/// stale promotion proposals scoped strictly to `scope` and this managed tree.
pub fn health_with_proposals(root: &Path, state: Option<&Path>, scope: &[CompartmentId], now: i64) -> Result<Value, String> {
    use std::collections::{BTreeMap, BTreeSet};
    /// A launch and the skills it was given: name → (from, sha256).
    type Given = (String, BTreeMap<String, (String, String)>);
    let all = crate::run::compartments(root)?;
    let index = crate::index::load(root)?;
    // Skills given to launches of the scope, and the runs of accepted works.
    let mut given: Vec<Given> = Vec::new();
    for (run, e) in index.launches()? {
        let Some(c) = e.start["compartment"].as_str() else { continue };
        if !scope.iter().any(|s| s.as_str() == c) {
            continue;
        }
        if let Some(m) = e.start["skills"].as_object() {
            let skills = m
                .iter()
                .map(|(n, v)| (n.clone(), (v["from"].as_str().unwrap_or_default().to_owned(), v["sha256"].as_str().unwrap_or_default().to_owned())))
                .collect();
            given.push((run, skills));
        }
    }
    let mut accepted_runs: BTreeSet<String> = BTreeSet::new();
    let mut receipts: Vec<(String, String, String)> = Vec::new();
    for c in scope {
        let accepted: BTreeSet<String> =
            crate::work::load(root, c)?.into_iter().filter(|(_, w)| w.status == crate::work::Status::Accepted).map(|(id, _)| id).collect();
        for row in index.works(c.as_str())? {
            let work = row["work"].as_str().unwrap_or_default();
            match row["event"].as_str() {
                Some("handoff") if accepted.contains(work) => {
                    if let Some(r) = row["run"].as_str() {
                        accepted_runs.insert(r.to_owned());
                    }
                }
                Some("knowledge-used") => {
                    let s = &row["receipt"]["source"];
                    receipts.push((
                        s["compartment"].as_str().unwrap_or_default().to_owned(),
                        s["note"].as_str().unwrap_or_default().to_owned(),
                        s["sha256"].as_str().unwrap_or_default().to_owned(),
                    ));
                }
                _ => {}
            }
        }
    }
    // Open flags of the scope, by target.
    let mut flags: Vec<(String, Option<String>, i64)> = Vec::new();
    for (id, dir) in all.iter().filter(|(id, _)| scope.contains(id)) {
        let folder = dir.join(crate::life::INBOX).join(FLAGS);
        let mut files = Vec::new();
        files.extend(crate::life::plain_files(&folder, usize::MAX));
        for rel in files {
            let Ok(t) = fs::read_to_string(folder.join(&rel)) else { continue };
            let head: Vec<&str> = t.lines().skip(1).take_while(|l| *l != "---").collect();
            let get = |k: &str| head.iter().find_map(|l| l.strip_prefix(&format!("{k}: ")).map(str::to_owned));
            if let Some(target) = get("target") {
                flags.push((format!("{id}\u{0}{target}"), get("sha256"), get("at").and_then(|a| a.parse().ok()).unwrap_or(0)));
            }
        }
    }
    let mut items = Vec::new();
    let (mut common_items, mut common_delivered, mut common_used) = (0, 0, 0);
    for (owner, dir) in all.iter().filter(|(id, _)| id.is_common() || scope.contains(id)) {
        let k = dir.join(DIR);
        let mut files = Vec::new();
        files.extend(crate::life::plain_files(&k, usize::MAX));
        let mut seen_skills = BTreeSet::new();
        for rel in files {
            let first = rel.split('/').next().unwrap_or_default();
            let is_skill_dir = first == crate::skills::DIR || first.starts_with(&format!("{}-", crate::skills::DIR));
            let (key, kind, path) = if is_skill_dir {
                let Some(name) = rel.split('/').nth(1) else { continue };
                let key = format!("{first}/{name}");
                if !seen_skills.insert(key.clone()) {
                    continue;
                }
                (key.clone(), "skill", k.join(&key))
            } else {
                (rel.clone(), "note", k.join(&rel))
            };
            let sha = if kind == "skill" {
                match crate::skills::fingerprint(&path) {
                    Ok((_, h)) => h,
                    Err(_) => continue,
                }
            } else {
                fs::read(&path).map(|b| crate::audit::sha256_hex(&b)).map_err(|e| e.to_string())?
            };
            // A skill changes when any file of it does.
            let mtime = |p: &Path| {
                fs::metadata(p)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0)
            };
            let changed_at = if kind == "skill" {
                let mut fs_ = Vec::new();
                fs_.extend(crate::life::plain_files(&path, usize::MAX));
                fs_.iter().map(|r| mtime(&path.join(r))).max().unwrap_or(0).max(mtime(&path))
            } else {
                mtime(&path)
            };
            let skill_name = key.split('/').nth(1).unwrap_or_default();
            let runs_given: Vec<&Given> = if kind == "skill" {
                given.iter().filter(|(_, m)| m.get(skill_name).is_some_and(|(from, _)| from == owner.as_str())).collect()
            } else {
                Vec::new()
            };
            let delivered = runs_given.len();
            let delivered_now = runs_given.iter().filter(|(_, m)| m[skill_name].1 == sha).count();
            let in_item = |note: &str| if kind == "skill" { note.starts_with(&format!("{key}/")) } else { note == key };
            let used: Vec<&(String, String, String)> = receipts.iter().filter(|(c, n, _)| c == owner.as_str() && in_item(n)).collect();
            let verified_now = runs_given.iter().any(|(r, m)| m[skill_name].1 == sha && accepted_runs.contains(r))
                || (kind == "note" && used.iter().any(|(_, _, h)| h == &sha));
            let verified_before = runs_given.iter().any(|(r, _)| accepted_runs.contains(r)) || !used.is_empty();
            // A flag names a path under knowledge/: its own compartment's first, else common's.
            let open: Vec<_> = flags
                .iter()
                .filter(|(t, h, at)| {
                    let (fc, target) = t.split_once('\u{0}').unwrap_or_default();
                    let mine = target == key || (kind == "note" && target == rel);
                    let whose = if fc == owner.as_str() {
                        true
                    } else {
                        owner.is_common() && !all.iter().any(|(id, d)| id.as_str() == fc && d.join(DIR).join(target).exists())
                    };
                    mine && whose
                        && match h {
                            Some(h) => h == &sha,
                            None => *at >= changed_at,
                        }
                })
                .collect();
            let state = if !open.is_empty() {
                "reported_problem"
            } else if verified_now {
                "verified"
            } else if verified_before {
                "changed_since_verified"
            } else {
                "unverified"
            };
            if owner.is_common() {
                common_items += 1;
                common_delivered += usize::from(delivered > 0);
                common_used += usize::from(verified_before);
            }
            items.push(json!({ "compartment": owner, "kind": kind, "item": key, "sha256": sha, "delivered": delivered,
                               "delivered_now": delivered_now, "used": used.len(), "flags": open.len(), "state": state }));
        }
    }
    let unused_common: Vec<String> = items
        .iter()
        .filter(|i| i["compartment"] == "common" && i["delivered"] == 0 && i["used"] == 0 && i["flags"] == 0 && i["state"] == "unverified")
        .filter_map(|i| i["item"].as_str().map(str::to_owned))
        .collect();
    let unused_compartment: Vec<String> = items
        .iter()
        .filter(|i| i["compartment"] != "common" && i["delivered"] == 0 && i["used"] == 0 && i["flags"] == 0 && i["state"] == "unverified")
        .filter_map(|i| Some(format!("{}/{}", i["compartment"].as_str()?, i["item"].as_str()?)))
        .collect();
    let mut duplicate_proposals = Vec::new();
    let mut superseded_proposals = Vec::new();
    let mut stale_proposals = Vec::new();
    if let Some(state_dir) = state {
        let tree = crate::store::tree_identity(root)?;
        let common_knowledge = all.iter().find(|(id, _)| id.is_common()).map(|(_, d)| d.join(DIR));
        let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
        for p in proposals(state_dir)? {
            if p.tree != tree || !scope.contains(&p.compartment) {
                continue;
            }
            *counts.entry((p.compartment.to_string(), p.note.clone())).or_default() += 1;
            let comp_dir = all.iter().find(|(id, _)| *id == p.compartment).map(|(_, d)| d.join(DIR));
            let source_exists = comp_dir.as_ref().is_some_and(|d| d.join(&p.note).exists());
            let already_common = common_knowledge.as_ref().is_some_and(|d| d.join(&p.note).exists());
            if !source_exists {
                superseded_proposals.push(json!({ "compartment": p.compartment, "note": p.note, "reason": "missing_source" }));
            } else if already_common {
                superseded_proposals.push(json!({ "compartment": p.compartment, "note": p.note, "reason": "already_common" }));
            }
            if now > 0 && now.saturating_sub(p.at) >= PROPOSAL_STALE_DAYS * 86_400 {
                stale_proposals.push(json!({
                    "compartment": p.compartment,
                    "note": p.note,
                    "age_days": now.saturating_sub(p.at) / 86_400,
                }));
            }
        }
        for ((comp, note), count) in counts {
            if count > 1 {
                duplicate_proposals.push(json!({ "compartment": comp, "note": note, "count": count }));
            }
        }
    }
    Ok(json!({
        "items": items,
        "common": { "items": common_items, "delivered": common_delivered, "used": common_used },
        "hygiene": {
            "unused_common": unused_common,
            "unused_compartment": unused_compartment,
            "duplicate_proposals": duplicate_proposals,
            "superseded_proposals": superseded_proposals,
            "stale_proposals": stale_proposals,
        },
        "scope": scope
    }))
}

/// A session proposes that a note of its compartment become common; it waits for the person.
pub fn propose(root: &Path, state: &Path, c: &CompartmentId, note: &str, why: &str, by: &str, now: i64) -> Result<String, String> {
    let note = clean(note)?;
    let k = compartment_dir(root, c)?.join(DIR);
    let p = k.join(&note);
    match own(&k, &p) {
        Err(e) if !e.is_empty() => return Err(e),
        _ => {}
    }
    if !p.is_file() && !is_skill(&p) {
        return Err(format!("no note {note} in {}'s knowledge/ (a skill is named by its folder, with its SKILL.md)", c));
    }
    let tree = crate::store::tree_identity(root)?;
    let mut all = proposals(state)?;
    if !all.iter().any(|x| x.tree == tree && &x.compartment == c && x.note == note) {
        all.push(Proposal { tree, compartment: c.clone(), note: note.clone(), why: why.chars().take(500).collect(), by: by.into(), at: now });
        save(state, &all)?;
    }
    Ok(format!("proposed: the person decides whether {c}/knowledge/{note} becomes common (it waits in their queue)"))
}

/// Drop a proposal (kept, not promoted).
pub fn keep(root: &Path, state: &Path, c: &CompartmentId, note: &str) -> Result<(), String> {
    let note = clean(note)?;
    let tree = crate::store::tree_identity(root)?;
    let mut all = proposals(state)?;
    all.retain(|x| !(x.tree == tree && &x.compartment == c && x.note == note));
    save(state, &all)
}

/// The person makes a note of `c` common: copied to `common/knowledge/<as>`. Refused when
/// it carries another compartment's information.
/// What the filters say before something becomes common (stage `promote`): a refusal stops
/// it; a hold waits for a person to let that content through (`cpt filter pass`); a flag
/// lets only a person promote it, not a rule.
fn screen(root: &Path, state: &Path, config: &Path, c: &CompartmentId, contents: &[(String, Vec<u8>)], by: &str) -> Result<(), crate::CptError> {
    let mut outcomes = Vec::new();
    for (path, bytes) in contents {
        outcomes.push(crate::filter::check(root, config, state, c, "promote", bytes, json!({ "knowledge": path }))?);
    }
    let held: Vec<&crate::filter::Outcome> = outcomes.iter().filter(|o| o.effective() != crate::filter::Verdict::Pass).collect();
    let (strongest, flags) = crate::filter::strongest(&outcomes);
    match strongest {
        crate::filter::Verdict::Pass => Ok(()),
        crate::filter::Verdict::Refuse => Err(crate::CptError::refused(format!("a filter refuses it ({}): it does not become common", flags.join(", ")))),
        crate::filter::Verdict::Hold => Err(crate::CptError::refused(format!(
            "a filter holds it ({}): a person looks and lets it through with cpt filter pass {} {}, then promotes it",
            flags.join(", "),
            c,
            held.iter().map(|o| &o.sha256[..12]).collect::<Vec<_>>().join(" ")
        ))),
        crate::filter::Verdict::Flag if !cpt_core::actor::Actor::parse(by).speaks_for_operator() => {
            Err(crate::CptError::refused(format!("a filter flagged it ({}): only a person promotes it, not a rule", flags.join(", "))))
        }
        crate::filter::Verdict::Flag => Ok(()),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn promote(root: &Path, state: &Path, config: &Path, c: &CompartmentId, note: &str, name: Option<&str>, by: &str) -> Result<Value, crate::CptError> {
    let note = clean(note)?;
    if c.is_common() {
        return Err("the note is common already".into());
    }
    let capture = crate::origin::disclosure_lock(root, c)?;
    crate::origin::check_disclosure(root, c).map_err(crate::CptError::refused)?;
    let k = compartment_dir(root, c)?.join(DIR);
    // Where it is in fact, checked; read there without following a link put on the way since.
    let src = own(&k, &k.join(&note)).map_err(|e| if e.is_empty() { format!("no note {note} in {c}'s knowledge/") } else { e })?;
    if is_skill(&src) {
        return promote_skill(root, state, config, c, &note, &src, name, by, capture);
    }
    // Read first, then the tags of those bytes: a tagged write is in the log before its bytes
    // land, so tags looked up after the read cover what was read (a release counts only if
    // it was of these bytes).
    let bytes = crate::work::read_artifact(&src).map_err(|e| format!("{c}/knowledge/{note}: {e}"))?;
    crate::origin::check_disclosure(root, c).map_err(crate::CptError::refused)?;
    drop(capture);
    let carries: Vec<String> = crate::origin::of_content(root, &src, &crate::audit::sha256_hex(&bytes))?
        .into_iter()
        .filter(|s| &s.owner != c)
        .map(|s| format!("{} ({})", s.owner, s.agreement))
        .collect();
    if !carries.is_empty() {
        return Err(crate::CptError::refused(format!("{c}/knowledge/{note} carries information from {}: it never becomes common", carries.join(", "))));
    }
    screen(root, state, config, c, &[(note.clone(), bytes.clone())], by)?;
    let to_name = clean(name.unwrap_or(&note))?;
    let dst = common_dir(root)?.join(DIR).join(&to_name);
    if dst.exists() {
        return Err(format!("common/knowledge/{to_name} exists: give another name (--as)").into());
    }
    if let Some(d) = dst.parent() {
        fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let sha = crate::audit::sha256_hex(&bytes);
    crate::audit::append(
        root,
        &json!({ "tool": "cpt knowledge", "access": "write", "allowed": true, "event": "promoted", "path": dst, "from": src,
                 "compartment": "common", "from_compartment": c, "content_sha256": sha, "derived_from": [], "by": by }),
    )?;
    // Whole or not at all: the log's line names these bytes.
    cpt_client::files::replace(&dst, &bytes).map_err(|e| format!("{}: {e}", dst.display()))?;
    keep(root, state, c, &note)?;
    Ok(json!({ "promoted": format!("{c}/knowledge/{note}"), "to": dst, "content_sha256": sha, "by": by }))
}

/// `p`, a note or skill under `knowledge` (the compartment's), checked to be there in fact:
/// no part of the path is a link out of it (to another compartment's files, say). Its real
/// path, which the caller reads with [`crate::work::read_artifact`]: a link put on the way
/// after this check fails that read. An empty error: it is not there.
fn own(knowledge: &Path, p: &Path) -> Result<PathBuf, String> {
    let (Ok(k), Ok(r)) = (knowledge.canonicalize(), p.canonicalize()) else { return Err(String::new()) };
    if !r.starts_with(&k) || fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("{} is a link: only the compartment's own notes and skills are proposed or promoted", p.display()));
    }
    Ok(r)
}

/// A skill: a folder (not a link) with its `SKILL.md`.
/// Bind a queue decision to the bytes of a note or every file of a skill.
pub(crate) fn version(root: &Path, p: &Proposal) -> Result<String, String> {
    let dir = compartment_dir(root, &p.compartment).map_err(|e| e.to_string())?.join(DIR);
    let src = own(&dir, &dir.join(clean(&p.note)?))?;
    let hash = |path: &Path| crate::work::read_artifact(path).map(|bytes| crate::audit::sha256_hex(&bytes)).map_err(|e| e.to_string());
    if !is_skill(&src) {
        return hash(&src);
    }
    let mut files = crate::life::plain_files(&src, usize::MAX).into_iter().collect::<Vec<_>>();
    files.sort();
    let mut hashed = String::new();
    for rel in files {
        hashed.push_str(&format!("{rel}\0{}\n", hash(&src.join(&rel))?));
    }
    Ok(crate::audit::sha256_hex(hashed.as_bytes()))
}

fn is_skill(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) && p.join("SKILL.md").is_file()
}

/// Promote a skill whole: every file of it is checked, and it is copied to the same place in
/// common's knowledge (`skills/<name>` or `skills-<agent>/<name>`, or `--as`).
#[allow(clippy::too_many_arguments)]
fn promote_skill(
    root: &Path,
    state: &Path,
    config: &Path,
    c: &CompartmentId,
    note: &str,
    src: &Path,
    name: Option<&str>,
    by: &str,
    capture: crate::platform::Locked,
) -> Result<Value, crate::CptError> {
    let mut files = Vec::new();
    files.extend(crate::life::plain_files(src, usize::MAX));
    files.sort();
    let mut hashed = String::new();
    let mut carries: Vec<String> = Vec::new();
    // Each file is read once: what is screened, hashed and copied are the same bytes.
    let mut contents: Vec<(String, Vec<u8>)> = Vec::new();
    for rel in &files {
        let p = src.join(rel);
        if fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{} is a link: a skill is promoted with its own files only", p.display()).into());
        }
        // Read first, then the tags of those bytes (as for a note).
        let bytes = crate::work::read_artifact(&p)?;
        carries.extend(
            crate::origin::of_content(root, &p, &crate::audit::sha256_hex(&bytes))?
                .into_iter()
                .filter(|s| &s.owner != c)
                .map(|s| format!("{} ({})", s.owner, s.agreement)),
        );
        hashed.push_str(&format!("{rel}\0{}\n", crate::audit::sha256_hex(&bytes)));
        contents.push((format!("{note}/{rel}"), bytes));
    }
    crate::origin::check_disclosure(root, c).map_err(crate::CptError::refused)?;
    drop(capture);
    if !carries.is_empty() {
        carries.sort();
        carries.dedup();
        return Err(crate::CptError::refused(format!("{c}/knowledge/{note} carries information from {}: it never becomes common", carries.join(", "))));
    }
    screen(root, state, config, c, &contents, by)?;
    let to_name = clean(name.unwrap_or(note))?;
    let dst = common_dir(root)?.join(DIR).join(&to_name);
    if dst.exists() {
        return Err(format!("common/knowledge/{to_name} exists: give another name (--as)").into());
    }
    let sha = crate::audit::sha256_hex(hashed.as_bytes());
    crate::audit::append(
        root,
        &json!({ "tool": "cpt knowledge", "access": "write", "allowed": true, "event": "promoted", "path": dst, "from": src,
                 "compartment": "common", "from_compartment": c, "content_sha256": sha, "files": files, "derived_from": [], "by": by }),
    )?;
    for (rel, (_, bytes)) in files.iter().zip(&contents) {
        let to = dst.join(rel);
        if let Some(d) = to.parent() {
            fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        cpt_client::files::replace(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    keep(root, state, c, note)?;
    Ok(json!({ "promoted": format!("{c}/knowledge/{note}"), "to": dst, "content_sha256": sha, "files": files.len(), "by": by }))
}

/// Export current UTF-8 knowledge notes to an operator process in its selected compartment.
/// Restrict enumeration to that compartment and common. Apply policy on the resolved file,
/// including the common provenance rule, before opening it.
pub fn snapshot(cwd: &Path, selected: Option<(&str, &str)>, emit: impl FnMut(Value) -> Result<(), String>) -> Result<(), String> {
    scan_notes(cwd, selected, None, emit).map(|_| ())
}

/// A session may request one exact revision. Never put the text in the launch arguments,
/// the receipt, or the audit log. The delivered bytes are the ones hashed by scan_notes.
pub(crate) fn read_revision(cwd: &Path, who: &crate::hook::Who, owner: &str, note: &str, pin: &str) -> Result<String, String> {
    let hash = cpt_client::sha256_pin(pin).ok_or("expected a SHA-256 revision")?;
    let run = who.run.ok_or("knowledge_read needs an active run")?;
    if !cpt_client::name::ok(owner) || note.len() > 1024 || !cpt_client::name::line_ok(note, 512) {
        return Err("invalid owner or note".into());
    }
    let mut body = None;
    let root = scan_notes(cwd, Some((owner, note)), Some((who, &hash)), |mut row| {
        if row["kind"] == "note" && row["sha256"] == hash {
            if let Value::String(text) = row["text"].take() {
                body = Some(text);
            }
        }
        Ok(())
    })?;
    let text = body.ok_or("requested knowledge revision is unavailable")?;

    crate::audit::append(
        &root,
        &json!({"event":"knowledge-read","tool":"knowledge_read","access":"read","allowed":true,
        "session":who.session,"run":run,"owner":owner,"note":note,"content_sha256":hash}),
    )?;
    Ok(text)
}

fn scan_notes(
    cwd: &Path,
    selected: Option<(&str, &str)>,
    session: Option<(&crate::hook::Who, &str)>,
    mut emit: impl FnMut(Value) -> Result<(), String>,
) -> Result<std::path::PathBuf, String> {
    use crate::access::{decide, Access, Context};
    use crate::locate::{locate, Location};

    const MAX_NOTE_BYTES: u64 = 1024 * 1024;
    let Location::Compartment { label, label_dir, root } = locate(cwd, cwd)?.location else {
        return Err("run the snapshot from the intended compartment".into());
    };
    crate::expiry::allows_now(&root, &label, crate::expiry::Use::Any).map_err(|why| format!("knowledge snapshot requires an active compartment: {why}"))?;
    let viewer = label.compartment;
    if let Some((who, _)) = session {
        if who.session != Some(&viewer) || selected.is_none() {
            return Err("knowledge session scope mismatch".into());
        }
        let launch = crate::life::launch(&root, who.run.ok_or("missing run")?)?.ok_or("unknown knowledge session")?;
        if launch.ended || launch.stopped.is_some() || launch.start["scoped_read_only"] == true || launch.start["compartment"] != viewer.as_str() {
            return Err("knowledge session is inactive or outside its scope".into());
        }
    }
    if let Some((owner, note)) = selected {
        if owner != viewer.as_str() && owner != "common" {
            return Err("the requested note is unavailable in this scope".into());
        }
        if note.is_empty()
            || note.contains('\\')
            || note.split('/').any(|part| part.is_empty() || part.starts_with('.'))
            || Path::new(note).components().any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return Err("expected a relative knowledge note name".into());
        }
    }
    let index = crate::index::load(&root)?;
    let today = crate::clock::today(&root)?;
    let dirs = crate::run::compartments(&root)?;
    if session.is_none() {
        crate::audit::append(
            &root,
            &json!({
                "tool": "cpt knowledge snapshot", "access": "read", "event": "snapshot",
                "compartment": viewer, "allowed": true
            }),
        )?;
        emit(json!({ "schema": "cpt.knowledge-snapshot/1", "kind": "scope", "compartment": viewer }))?;
    }
    for (owner, dir) in dirs.into_iter().filter(|(id, _)| *id == viewer || id.is_common()) {
        if selected.is_some_and(|(selected_owner, _)| selected_owner != owner.as_str()) {
            continue;
        }
        if owner == viewer && dir != label_dir {
            return Err("snapshot compartment changed".into());
        }
        let folder = dir.join(DIR);
        if !folder.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        let mut files = Vec::new();
        if let Some((_, note)) = selected {
            let path = folder.join(note);
            if path.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
                files.push(note.to_owned());
            }
        } else {
            files.extend(crate::life::plain_files(&folder, usize::MAX));
        }
        for note in files {
            let path = folder.join(&note);
            if !path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("txt")) {
                continue;
            }
            let Ok(target) = locate(&path, cwd) else { continue };
            if target.path != path || target.location.root() != Some(root.as_path()) || target.location.compartment() != Some(&owner) {
                continue;
            }
            let origin = crate::origin::of_path_in(&index, &target.path)?;
            let context = Context { agreements: &[], today: &today, origin: &origin, reader_open: true };
            let decision = decide(Some(&viewer), Access::Read, &target, &context);
            if !decision.allowed {
                if let Some((who, _)) = session {
                    crate::hook::record("knowledge_read", who, Access::Read, &target, &decision, cwd)?;
                }
                continue;
            }
            let file = crate::work::open_artifact(&target.path)?;
            let bytes = match cpt_client::files::read_at_most(file, MAX_NOTE_BYTES) {
                Ok(b) => b,
                Err(e) if cpt_client::files::too_large(&e).is_some() => continue,
                Err(e) => return Err(e.to_string()),
            };
            let Ok(text) = String::from_utf8(bytes) else { continue };
            let hash = crate::audit::sha256_hex(text.as_bytes());
            if let Some((who, pin)) = session {
                if pin != hash {
                    continue;
                }
                crate::hook::record("knowledge_read", who, Access::Read, &target, &decision, cwd)?;
            }
            emit(json!({
                "schema": "cpt.knowledge-snapshot/1", "kind": "note",
                "compartment": owner, "note": note, "sha256": hash,
                "derived_from": origin, "text": text
            }))?;
        }
    }
    Ok(root)
}

/// Record the terminal operator's attestation that an accepted artifact used this exact note.
/// A receipt names an acceptance event and two verified content hashes.
pub fn record_use(place: &crate::work::Place, work_id: &str, criterion: usize, owner: &str, note: &str, note_hash: &str, by: &str) -> Result<Value, String> {
    use crate::work;
    let _acceptance = work::lock_acceptance(place, work_id)?;
    let artifact = work::accepted_artifact(place, work_id, criterion)?;
    let mut source = None;
    let mut citation = None;
    snapshot(&place.dir, Some((owner, note)), |row| {
        if row["kind"] == "note" && row["sha256"] == note_hash {
            if let Some(text) = row["text"].as_str() {
                citation = citation_evidence(&place.dir.join(crate::life::OUT).join(&artifact.path), &artifact.sha256, text, note_hash)?;
            }
            source = Some(json!({
                "compartment": row["compartment"], "note": row["note"], "sha256": row["sha256"],
                "derived_from": row["derived_from"]
            }));
        }
        Ok(())
    })?;
    let source = source.ok_or("the specified note version is unavailable in this scope")?;
    let events = crate::index::load(&place.root)?.works(place.compartment.as_str())?;
    let receipt_core = json!({
        "compartment": place.compartment, "work": work_id, "acceptance_seq": artifact.acceptance_seq,
        "criterion": criterion, "source": source, "artifact": { "path": artifact.path, "sha256": artifact.sha256 },
    });
    let id = format!("use-{}", audit_hash(&receipt_core)?);
    if let Some(existing) = events.iter().find(|row| row["event"] == "knowledge-used" && row["receipt"]["id"] == id) {
        return Ok(existing["receipt"].clone());
    }
    let mut receipt = receipt_core;
    receipt["id"] = json!(id);
    receipt["attested_by"] = json!(by);
    if let Some(proof) = citation {
        receipt["citation"] = proof;
    }
    work::event(place, work_id, "knowledge-used", by, json!({ "receipt": receipt }))?;
    Ok(receipt)
}

/// Optional, reproducible evidence of a literal quotation. The attestation still
/// covers meaning and relevance. Keep the quote itself out of the audit log.
fn citation_evidence(path: &Path, artifact_hash: &str, note: &str, pin: &str) -> Result<Option<Value>, String> {
    let file = crate::work::open_artifact(path)?;
    let bytes = match cpt_client::files::read_at_most(file, 1024 * 1024) {
        Ok(bytes) => bytes,
        Err(e) if cpt_client::files::too_large(&e).is_some() => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if crate::audit::sha256_hex(&bytes) != artifact_hash {
        return Err("accepted artifact changed during citation verification".into());
    }
    let Ok(report) = std::str::from_utf8(&bytes) else { return Ok(None) };
    let marker = format!("[cpt-note:{pin}]");
    let mut lines = report.lines().enumerate().peekable();
    let mut quotes = std::collections::BTreeMap::new();
    while let Some((i, line)) = lines.next() {
        if let Some(quote) = line.strip_prefix("> ") {
            if !quote.trim().is_empty() && lines.peek().is_some_and(|(_, next)| *next == marker) {
                quotes.entry(quote).or_insert(i + 1);
            }
        }
    }
    Ok(note.lines().enumerate().find_map(|(i, line)| quotes.get(line).map(|n| json!({"kind":"exact-line","note_line":i+1,"artifact_line":n}))))
}

fn audit_hash(value: &Value) -> Result<String, String> {
    Ok(crate::audit::sha256_hex(&serde_json::to_vec(value).map_err(|err| err.to_string())?))
}
