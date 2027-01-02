//! The work loop: a goal, the criteria that say it is done, evidence for each, and a
//! verdict. Kyberion's mission lifecycle reduced to its kernel: nothing is
//! delivered without evidence, and nothing is done until a person or delegated rule accepts it.
//!
//! Criteria are fixed when the work is opened:
//! * `artifact <path>`: the file exists in the compartment; its SHA-256 is the evidence,
//!   computed by cpt, and must still match at review.
//! * `check <command>`: run by the person at review, in the compartment folder, after they
//!   confirm the command.
//! * `ask <question>`: answered by the person at review.
//!
//! Every step is a line in the audit log of the managed tree, so the hash chain covers the
//! work history too. Works belong to one compartment and are seen only from it.

pub mod input;
pub(crate) mod publication;
pub mod transfer;
use crate::audit;
use crate::label::CompartmentId;
use crate::locate::{locate, Location};
use cpt_core::actor::Actor;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use cpt_work::work::{
    more_rounds_refused, reply_of, verdict_of, Criterion, Evidence, FromRecipe, InputState, Said, SourceReference, Standing, Status, Verdict,
};
pub type Work = cpt_work::work::Work<CompartmentId>;

/// Who acts: a person at a terminal, or an agent (named by its run).
pub fn actor(person: bool, run: Option<&str>) -> String {
    match (person, run) {
        (true, _) => Actor::Operator(&cpt_client::env::operator_name()).to_string(),
        (false, run) => Actor::Session(run).to_string(),
    }
}

/// Replay the log into the works of one compartment.
pub fn load(root: &Path, compartment: &CompartmentId) -> Result<BTreeMap<String, Work>, String> {
    // The index checks each line it takes in against the chain.
    let index = crate::index::load(root)?;
    load_selected(&index, compartment, None)
}

pub(crate) fn load_selected(index: &crate::index::Index, compartment: &CompartmentId, ids: Option<&[String]>) -> Result<BTreeMap<String, Work>, String> {
    let mut works = match ids {
        Some(ids) => cpt_work::work::fold(compartment, index.work_events(compartment.as_str(), ids)?)?,
        None => load_at(index, compartment, index.lines())?,
    };
    // A work of a matter that ended waits for nobody: read with the matters of the same
    // index, so no handoff sees the work without its matter's end. Nothing is recorded:
    // the work's own rows, its evidence and its files are as they were.
    let waits = |w: &Work| matches!(w.status, Status::Open | Status::Delivered) && w.opened_by.starts_with("matter:");
    if works.values().any(waits) {
        let matters = crate::matter::fold(&index.matters(compartment.as_str())?);
        for w in works.values_mut().filter(|w| waits(w)) {
            if let Some(why) = crate::matter::ended_why(&matters, &w.opened_by) {
                w.due = false;
                w.matter_ended = Some(why);
            }
        }
    }
    Ok(works)
}

pub(crate) fn load_at(index: &crate::index::Index, compartment: &CompartmentId, cutoff: u64) -> Result<BTreeMap<String, Work>, String> {
    cpt_work::work::fold(compartment, index.works_before(compartment.as_str(), cutoff)?)
}

fn append(root: &Path, compartment: &CompartmentId, work: &str, event: &str, by: &str, mut extra: Value) -> Result<(), String> {
    let base = json!({
        "tool": "cpt work", "access": "work", "allowed": true,
        "compartment": compartment, "work": work, "event": event, "by": by,
    });
    if let (Value::Object(e), Value::Object(b)) = (&mut extra, base) {
        e.extend(b);
    }
    audit::append(root, &extra).map(|_| ()).map_err(String::from)
}

/// Say which decisions of the compartment's ledger a work rests on. Each must stand now.
pub fn basis(p: &Place, id: &str, decisions: &[String], by: &str) -> Result<(), crate::CptError> {
    if !load(&p.root, &p.compartment)?.contains_key(id) {
        return Err(crate::CptError::not_found(format!("no work {id}")));
    }
    for d in decisions {
        if let Err(why) = crate::ledger::stands(&p.root, &p.compartment, d)? {
            return Err(format!("{d} does not stand ({why}): rest the work on the decision that does").into());
        }
    }
    Ok(append(&p.root, &p.compartment, id, "basis", by, json!({ "decisions": decisions }))?)
}

/// Record one more event of a work (an orchestrator's plan, a step, a directing session).
pub fn event(p: &Place, id: &str, kind: &str, by: &str, row: Value) -> Result<(), String> {
    if !["plan", "step", "direct", "knowledge-used"].contains(&kind) {
        return Err(format!("no work event {kind:?}"));
    }
    append(&p.root, &p.compartment, id, kind, by, row)
}

/// Where a session's works live: its compartment's folder and managed root.
#[derive(Debug, Clone)]
pub struct Place {
    pub compartment: CompartmentId,
    pub dir: PathBuf,
    pub root: PathBuf,
}

/// The compartment folder of `session` that contains, or sits above, `cwd`.
pub fn place(session: Option<&CompartmentId>, cwd: &Path) -> Result<Place, String> {
    let r = locate(cwd, cwd)?;
    match r.location {
        Location::Compartment { label, label_dir, root } if Some(&label.compartment) == session => {
            Ok(Place { compartment: label.compartment, dir: label_dir, root })
        }
        _ => Err(match session {
            Some(s) => format!("run this inside compartment '{s}''s folder"),
            None => "work items belong to a compartment: cd into its folder first".into(),
        }),
    }
}

pub fn open(p: &Place, goal: &str, criteria: Vec<Criterion>, by: &str) -> Result<String, String> {
    open_from(p, goal, criteria, by, None)
}

/// Open a work, recording the recipe that opened it.
pub fn open_from(p: &Place, goal: &str, criteria: Vec<Criterion>, by: &str, from: Option<&FromRecipe>) -> Result<String, String> {
    open_record(p, goal, criteria, by, from, None)
}

pub fn open_referenced(p: &Place, goal: &str, criteria: Vec<Criterion>, by: &str, source: SourceReference) -> Result<String, String> {
    let reference = &source.reference;
    if !crate::name::reference_ok(reference) || !cpt_client::is_sha256(&source.sha256) {
        return Err("expected a stable source reference and lowercase SHA-256".into());
    }
    open_record(p, goal, criteria, by, None, Some(source))
}

/// The longest goal of a work, and the longest check or question, in bytes; and how many
/// criteria one work has.
pub const MAX_GOAL_BYTES: usize = 64 << 10;
pub const MAX_CRITERION_BYTES: usize = 16 << 10;
pub const MAX_CRITERIA: usize = 256;

fn open_record(
    p: &Place,
    goal: &str,
    criteria: Vec<Criterion>,
    by: &str,
    from: Option<&FromRecipe>,
    source: Option<SourceReference>,
) -> Result<String, String> {
    if goal.trim().is_empty() || criteria.is_empty() {
        return Err("a work needs a goal and at least one criterion".into());
    }
    // Checked here, the one way a work is opened: a person reads the goal and its criteria
    // at a terminal and runs the checks, so none of it may steer the terminal.
    crate::name::text_check("the work's goal", goal, MAX_GOAL_BYTES)?;
    if criteria.len() > MAX_CRITERIA {
        return Err(format!("a work has at most {MAX_CRITERIA} criteria; this one has {}", criteria.len()));
    }
    let mut checked = Vec::new();
    for c in criteria {
        match &c {
            Criterion::Check(text) => crate::name::text_check("a check of the work", text, MAX_CRITERION_BYTES)?,
            Criterion::Ask(text) => crate::name::text_check("a question of the work", text, MAX_CRITERION_BYTES)?,
            Criterion::Artifact(_) => {}
        }
        checked.push(match c {
            // Artifacts must land in this compartment.
            Criterion::Artifact(path) => {
                let r = locate(&path, &p.dir)?;
                if r.location.compartment() != Some(&p.compartment) || r.location.root() != Some(p.root.as_path()) {
                    return Err(format!("artifact {} is outside compartment '{}'", r.path.display(), p.compartment));
                }
                Criterion::Artifact(r.path)
            }
            other => other,
        });
    }
    // The number is taken and the open row written under one lock: two writers (a poll and
    // a session) never take the same number.
    let lock_path = p.root.join(crate::audit::AUDIT_DIR).join("work.lock");
    std::fs::create_dir_all(lock_path.parent().expect("in a folder")).map_err(|e| format!("{}: {e}", lock_path.parent().expect("in a folder").display()))?;
    let _lock = crate::platform::lock_file(&lock_path)?;
    let works = load(&p.root, &p.compartment)?;
    if let Some(source) = &source {
        if let Some(id) = crate::index::load(&p.root)?.work_by_source(p.compartment.as_str(), &source.reference)? {
            let existing = works.get(&id).ok_or("missing referenced Work")?;
            if existing.source.as_ref() != Some(source) || existing.goal != goal || existing.criteria != checked {
                return Err("source reference already binds a different Work revision".into());
            }
            return Ok(existing.id.clone());
        }
    }
    // One item's content, one Work per recipe: an intake that opened it but could not note
    // that it did (a crash, a full disk) finds it again instead of opening a second.
    if let Some(f) = from.filter(|f| f.item_sha256.is_some()) {
        if let Some(w) = works.values().find(|w| w.from.as_ref().is_some_and(|x| x.recipe == f.recipe && x.item == f.item && x.item_sha256 == f.item_sha256)) {
            return Ok(w.id.clone());
        }
    }
    // One artifact, one Work under way: an agent asked to do Work w1 does not open w2 for
    // the same files, which would leave the person two reviews of one thing.
    if let Some((w, path)) = works
        .values()
        .filter(|_| matches!(Actor::parse(by), Actor::Session(Some(_)) | Actor::External(_)))
        .filter(|w| matches!(w.status, Status::Open | Status::Delivered))
        .find_map(|w| {
            checked.iter().find_map(|c| match c {
                Criterion::Artifact(path) if w.criteria.contains(c) => Some((w.id.clone(), path.clone())),
                _ => None,
            })
        })
    {
        return Err(format!("{} is already an artifact of Work {w}, which is under way: work on {w}, not a new Work", path.display()));
    }
    let id = format!("w{}", works.len() + 1);
    let mut row = json!({ "goal": goal, "criteria": checked });
    if let Some(source) = source {
        row["source"] = json!(source);
    }
    if let Some(f) = from {
        row.as_object_mut().expect("object").extend(serde_json::to_value(f).map_err(|e| e.to_string())?.as_object().expect("object").clone());
    }
    append(&p.root, &p.compartment, &id, "open", by, row)?;
    Ok(id)
}

/// What handing a work to an agent did.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Handed {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_state: Option<InputState>,
    pub role: String,
    pub llm: String,
    pub conversation: Option<String>,
    /// The `cpt run` launch (its record has what it read and wrote).
    pub run: Option<String>,
    pub error: Option<String>,
    /// The agent's plan refused the turn for its usage limit: until when no work of the
    /// compartment is handed to an agent by itself (worked out by the handoff from `limit`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limited_until: Option<String>,
    /// What the agent's adapter read of such a refusal.
    #[serde(skip)]
    pub limit: Option<cpt_adapter::UsageLimit>,
    /// What the agent answered (kept for advice; not in the handoff's record).
    #[serde(skip)]
    pub answer: String,
}

/// A token for one review's verdict line: 4 random bytes, in hex. It is made after the
/// files under review were written, so none of them can hold the line that gives a verdict.
pub fn verdict_token() -> Result<String, String> {
    cpt_client::random_hex(4)
}

/// How much of an advice is kept, in characters.
const ADVICE_KEPT: usize = 20_000;
/// How much of that the answer to the second ask may take (it was asked for one line).
const AGAIN_KEPT: usize = 2_000;

/// The operation of the `rework` decision that gives a work more rounds: a rule takes it
/// only when its `what` names it.
pub const ROUNDS: &str = "rounds";
/// Give a work whose rounds ran out `more` of them: a person's decision, or a rule's
/// (`rework` with `what = ["rounds"]`), recorded with its reason. The work is due again
/// when it is open; a delivered one has the rounds for its next rework.
pub fn more_rounds(p: &Place, id: &str, more: u32, reason: &str, by: &str) -> Result<Work, crate::CptError> {
    // Under the work's lock: two grants at once do not pass the most together.
    let _acceptance = lock_acceptance(p, id)?;
    if let Some(why) = more_rounds_refused(&get(p, id)?, more, reason) {
        return Err(crate::CptError::refused(why));
    }
    append(&p.root, &p.compartment, id, "rounds", by, json!({ "more": more, "note": reason }))?;
    get(p, id)
}

/// Record a reviewing agent's advice on a delivered work: shown to the person who reviews
/// it, as a note. `verdict` is "ok" or "concerns" (what the advice starts with), or null.
///
/// The advice's text quotes the work: it is kept in cpt's state folder, readable by the
/// person only (`<state>/advice/<compartment>/<work>-<n>.txt`); the log keeps its hash.
pub fn advise(p: &Place, state: &Path, id: &str, h: &Handed, by: &str) -> Result<(), String> {
    let verdict = Some(cpt_work::work::word_of(&h.answer)).filter(|w| *w != "none");
    record_advice(p, state, id, h, verdict, None, by)
}

/// Record the advice of a review asked with a verdict line of `token` (see [`verdict_of`]):
/// what a handoff's reviewer answered. `again`: what the same reviewer answered when asked
/// once more for the verdict alone, because its answer gave none. Then that answer gives
/// the verdict, or there is none and the note says so to the person. Both answers are kept
/// as the advice's text, and the row names the second launch (`verdict_run`).
pub fn advise_asked(p: &Place, state: &Path, id: &str, h: &Handed, token: &str, again: Option<&Handed>, by: &str) -> Result<(), String> {
    let verdict = match again {
        Some(a) => verdict_of(&a.answer, token, true).filter(|_| a.error.is_none()),
        None => verdict_of(&h.answer, token, false),
    };
    record_advice(p, state, id, h, verdict, again, by)
}

fn record_advice(p: &Place, state: &Path, id: &str, h: &Handed, verdict: Option<&'static str>, again: Option<&Handed>, by: &str) -> Result<(), String> {
    // The second answer is kept whole (to its own bound): a long first one is cut for it.
    let tail = again.map(|a| {
        let failed = a.error.as_ref().map(|e| format!(", which failed: {e}")).unwrap_or_default();
        let said: String = a.answer.trim().chars().take(AGAIN_KEPT).collect();
        format!("\n\n[cpt asked again for the verdict alone{failed}]\n{said}")
    });
    let tail: String = tail.unwrap_or_default().chars().take(ADVICE_KEPT / 2).collect();
    let mut text: String = h.answer.trim().chars().take(ADVICE_KEPT - tail.chars().count()).collect();
    text.push_str(&tail);
    let none = if again.is_some_and(|a| a.error.is_none()) { "no verdict, asked twice: the review is the person's" } else { "no verdict" };
    let dir = advice_dir(state, &p.compartment);
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let n = std::fs::read_dir(&dir).map(|r| r.count()).unwrap_or(0) + 1;
    let file = format!("{id}-{n}.txt");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    use std::io::Write;
    o.open(dir.join(&file)).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("{}: {e}", dir.join(&file).display()))?;
    let mut row = serde_json::to_value(h).map_err(|e| e.to_string())?;
    row["verdict"] = json!(verdict);
    row["advice"] = json!({ "file": file, "sha256": audit::sha256_hex(text.as_bytes()), "chars": text.chars().count() });
    row["note"] = json!(format!("advice from role {} ({}): cpt work review shows it", h.role, verdict.unwrap_or(none)));
    // The launch whose answer the verdict was read from, when it is not the review's own.
    if let Some(a) = again {
        row["verdict_run"] = json!(a.run);
    }
    append(&p.root, &p.compartment, id, "advice", by, row)?;
    // The advice as a judgment on the work's acceptance, settled by the person's verdict.
    let word = match (&h.error, verdict) {
        (None, Some(v)) => v,
        _ => "none",
    };
    let run = again.and_then(|a| a.run.clone()).or_else(|| h.run.clone());
    let error = again.and_then(|a| a.error.clone()).or_else(|| h.error.clone());
    let mut j = crate::judgment::of_word(&h.role, word, &text, run.clone(), error);
    j.engine = crate::judgment::engine_of_run(&p.root, run.as_deref());
    crate::judgment::record(&p.root, &p.compartment, "accept", &format!("{}:{id}", p.compartment), None, &j)
}

/// Where a compartment's advice texts are kept.
pub fn advice_dir(state: &Path, c: &CompartmentId) -> PathBuf {
    state.join("advice").join(c.as_str())
}

/// The text of the advice `a` (a work's `advice`), if it is there and unchanged.
pub fn advice_text(state: &Path, c: &CompartmentId, a: &Value) -> Result<String, String> {
    let file = a["file"].as_str().filter(|f| !f.contains(['/', '\\']) && !f.starts_with('.')).ok_or("no advice text")?;
    let t = std::fs::read_to_string(advice_dir(state, c).join(file)).map_err(|e| format!("the advice text is gone: {e}"))?;
    if a["sha256"].as_str() != Some(&audit::sha256_hex(t.as_bytes())) {
        return Err("the advice text changed since it was given".into());
    }
    Ok(t)
}

/// Record that a work was handed to an agent.
pub fn handoff(p: &Place, id: &str, h: &Handed, by: &str) -> Result<(), String> {
    append(&p.root, &p.compartment, id, "handoff", by, serde_json::to_value(h).map_err(|e| e.to_string())?)
}

fn get(p: &Place, id: &str) -> Result<Work, crate::CptError> {
    let index = crate::index::load(&p.root)?;
    load_selected(&index, &p.compartment, Some(&[id.to_owned()]))?
        .remove(id)
        .ok_or_else(|| crate::CptError::not_found(format!("no work {id} in compartment '{}'", p.compartment)))
}

/// The bytes of an artifact, read only where it was named: a link, or a folder on the way
/// swapped for one, would read another place (another compartment's file) under its name.
pub(crate) fn open_artifact(path: &Path) -> Result<std::fs::File, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("{} is not a plain file (a link or a folder); artifacts are files written in place", path.display()));
    }
    let real = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
    if real != path {
        return Err(format!("{} now leads to {}; artifacts are read only where they were named", path.display(), real.display()));
    }
    // Opened without following any link: checks of the path alone can be raced (a folder on
    // the way turned into a link to another compartment between them and back).
    let file = crate::platform::open_in_place(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let opened = file.metadata().map_err(|e| format!("{}: {e}", path.display()))?;
    if !opened.is_file() || crate::platform::file_id(&meta) != crate::platform::file_id(&opened) || path.canonicalize().ok().as_deref() != Some(path) {
        return Err(format!("{} changed while opening it", path.display()));
    }
    Ok(file)
}

pub fn read_artifact(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut file = open_artifact(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(bytes)
}

/// Fingerprint artifacts with bounded memory, regardless of their file size.
pub fn fingerprint_artifact(path: &Path) -> Result<(String, u64), String> {
    fingerprint_with_limit(path, u64::MAX)
}

pub(crate) fn fingerprint_with_limit(path: &Path, limit: u64) -> Result<(String, u64), String> {
    fingerprint_open_file(&open_artifact(path)?, path, limit)
}

fn fingerprint_open_file(file: &std::fs::File, path: &Path, limit: u64) -> Result<(String, u64), String> {
    use std::io::Read;
    let mut file = file.take(limit.saturating_add(1));
    let mut hash = cpt_client::Sha256::new();
    let size = std::io::copy(&mut file, &mut hash).map_err(|e| format!("{}: {e}", path.display()))?;
    if size > limit {
        return Err("handoff exceeds the send filter size limit".into());
    }
    Ok((hash.finish_hex(), size))
}

/// Evidence for an artifact: cpt hashes the file itself; the caller only names it.
pub fn evidence(p: &Place, id: &str, criterion: usize, note: &str, by: &str) -> Result<Evidence, String> {
    evidence_checked(p, id, criterion, note, by, |_, _| Ok(()))
}

/// Check disclosure of the exact fingerprint before recording it.
pub(crate) fn evidence_checked(
    p: &Place,
    id: &str,
    criterion: usize,
    note: &str,
    by: &str,
    check: impl FnOnce(&Work, &Evidence) -> Result<(), String>,
) -> Result<Evidence, String> {
    // Checked and written under the work's lock: no verdict comes in between.
    let _acceptance = lock_acceptance(p, id)?;
    let w = get(p, id)?;
    if w.status != Status::Open {
        return Err(format!("{id} is {:?}, not open", w.status).to_lowercase());
    }
    let ev = match w.criteria.get(criterion) {
        Some(Criterion::Artifact(path)) => match fingerprint_artifact(path) {
            Ok((sha256, size)) => Evidence { ok: true, sha256: Some(sha256), detail: format!("{size} bytes") },
            Err(e) => Evidence { ok: false, sha256: None, detail: e },
        },
        Some(_) => return Err("only artifact criteria take evidence before review; checks and questions are settled by the reviewer".into()),
        None => return Err(format!("{id} has no criterion {criterion}")),
    };
    check(&w, &ev)?;
    append(&p.root, &p.compartment, id, "evidence", by, json!({ "criterion": criterion, "result": ev, "note": note }))?;
    Ok(ev)
}

pub fn local_checkpoint(p: &Place, id: &str, value: Value, by: &str, run: Option<&str>) -> Result<(), String> {
    checkpoint(p, id, value, by, |_| {
        if !crate::ledger::session_carries(&p.root, &p.compartment, run)?.is_empty() {
            return Err("cannot save a checkpoint carrying another compartment's information".into());
        }
        Ok(())
    })
}

pub(crate) fn checkpoint(p: &Place, id: &str, value: Value, by: &str, check: impl FnOnce(&Work) -> Result<(), String>) -> Result<(), String> {
    let point: cpt_work::work::Checkpoint = serde_json::from_value(value).map_err(|_| "invalid checkpoint fields")?;
    let lines = [&point.reason, &point.tried, &point.next];
    if !crate::name::id_ok(id)
        || point.priority > 3
        || point.depends_on.len() > 16
        || point.depends_on.iter().any(|x| x == id || !crate::name::id_ok(x))
        || lines.into_iter().chain(point.wait_for.as_ref()).any(|s| !crate::name::line_ok(s, 512))
        || [point.revisit_at, point.deadline].into_iter().flatten().any(|t| t > 253402300799)
    {
        return Err("checkpoint needs single lines of 1–512 characters, priority 0–3, Unix seconds and up to 16 other local work ids".into());
    }
    let _lock = lock_acceptance(p, id)?;
    let w = get(p, id)?;
    check(&w)?;
    if w.status != Status::Open || w.matter_ended.is_some() {
        return Err("checkpoint needs open work in an active matter".into());
    }
    append(&p.root, &p.compartment, id, "checkpoint", by, json!({"checkpoint":point}))
}

/// Mark the work ready for review: every artifact needs evidence that still matches, and a
/// work that was sent back needs a changed one.
pub fn deliver(p: &Place, id: &str, note: &str, by: &str) -> Result<(), String> {
    deliver_or_answer(p, id, note, None, by)
}

/// [`deliver`]; with `unchanged`, a work that was sent back is delivered as it was, and this
/// is the answer to the reviewer (why nothing had to change), kept with the delivery.
pub fn deliver_or_answer(p: &Place, id: &str, note: &str, unchanged: Option<&str>, by: &str) -> Result<(), String> {
    deliver_checked(p, id, note, unchanged, by, |_| Ok(()))
}

/// The longest answer to a rework that changes nothing (characters, one line).
pub const MAX_UNCHANGED: usize = 500;

/// The `unchanged` argument of the `work_deliver` tools.
pub(crate) fn unchanged_option() -> Value {
    json!({ "type": "string", "maxLength": MAX_UNCHANGED,
            "description": "Only for a work that was sent back and whose artifacts rightly stay as they were: why nothing had to change, in one line. The reviewer reads it." })
}

pub(crate) fn deliver_checked(
    p: &Place,
    id: &str,
    note: &str,
    unchanged: Option<&str>,
    by: &str,
    check: impl FnOnce(&Work) -> Result<(), String>,
) -> Result<(), String> {
    // Checked and written under the work's lock: a deliver that read `open` before a
    // verdict does not land after it (an accepted work would read as delivered again).
    let _acceptance = lock_acceptance(p, id)?;
    let w = get(p, id)?;
    check(&w)?;
    if w.status != Status::Open {
        return Err(format!("{id} is {:?}, not open", w.status).to_lowercase());
    }
    let gaps = artifact_gaps(&w);
    if !gaps.is_empty() {
        return Err(format!("{id} cannot be delivered: {}", gaps.join("; ")));
    }
    // The evidence is of the files as they are (no gap), so it says whether one changed.
    match (unchanged, w.as_sent_back()) {
        (None, true) => {
            let asked = w.rework_note.as_deref().filter(|n| !n.trim().is_empty()).map(|n| format!(" ({})", cpt_client::clip(n, 320))).unwrap_or_default();
            return Err(format!(
                "{id} was sent back{asked} and no artifact changed since: change what the review asks for and record its evidence, or say why nothing has to change (--unchanged <why>; the unchanged argument of work_deliver)"
            ));
        }
        (Some(_), false) => {
            return Err(format!("unchanged is for a work that was sent back and whose artifacts are as they were: {id} is not; deliver it without"))
        }
        (Some(why), true) if !crate::name::line_ok(why, MAX_UNCHANGED) => {
            return Err(format!("say in one line of at most {MAX_UNCHANGED} characters why nothing has to change"));
        }
        _ => {}
    }
    let mut row = json!({ "note": note });
    if let Some(why) = unchanged {
        row["unchanged"] = json!(why);
    }
    if let Some(state) = input::observe(p, &w) {
        row["input_state"] = json!(state);
    }
    append(&p.root, &p.compartment, id, "deliver", by, row)
}

/// Artifacts without evidence, or changed since.
pub fn artifact_gaps(w: &Work) -> Vec<String> {
    indexed_artifact_gaps(w).into_iter().map(|(_, reason)| reason).collect()
}

pub(crate) fn indexed_artifact_gaps(w: &Work) -> Vec<(usize, String)> {
    let mut gaps = Vec::new();
    for (i, c) in w.criteria.iter().enumerate() {
        let Criterion::Artifact(path) = c else { continue };
        match w.evidence.get(&i) {
            Some(Evidence { ok: true, sha256: Some(h), .. }) => {
                let now = fingerprint_artifact(path).map(|(hash, _)| hash).ok();
                if now.as_deref() != Some(h.as_str()) {
                    gaps.push((i, format!("criterion {i}: {} changed since its evidence", path.display())));
                }
            }
            _ => gaps.push((i, format!("criterion {i}: no evidence for {}", path.display()))),
        }
    }
    gaps
}

/// Record the reviewer's result for a check (its output) or a question (the answer).
pub fn check_result(p: &Place, id: &str, criterion: usize, ok: bool, output: &str, by: &str) -> Result<(), String> {
    let seen = get(p, id)?;
    review_result(p, &seen, criterion, ok, output, by)
}

// A reviewer may spend minutes answering or running a check. Do not hold
// the lock across that interaction. Bind each write to the displayed delivery.
fn review_lock(p: &Place, seen: &Work) -> Result<(crate::platform::Locked, Work), String> {
    let guard = lock_acceptance(p, &seen.id)?;
    let current = get(p, &seen.id)?;
    if seen.status != Status::Delivered
        || current.status != Status::Delivered
        || seen.compartment != p.compartment
        || seen.opened_sha256 != current.opened_sha256
        || seen.delivery_hash.is_none()
        || current.delivery_hash != seen.delivery_hash
    {
        return Err("delivery changed or unavailable; refresh the work before reviewing".into());
    }
    Ok((guard, current))
}

pub fn review_result(p: &Place, seen: &Work, criterion: usize, ok: bool, output: &str, by: &str) -> Result<(), String> {
    let (_guard, current) = review_lock(p, seen)?;
    if !matches!(current.criteria.get(criterion), Some(Criterion::Check(_) | Criterion::Ask(_))) {
        return Err("review requires a check or question".into());
    }
    let id = &seen.id;
    let ev = Evidence { ok, sha256: Some(audit::sha256_hex(output.as_bytes())), detail: output.chars().take(2000).collect() };
    append(&p.root, &p.compartment, id, "evidence", by, json!({ "criterion": criterion, "result": ev }))
}

pub(crate) fn lock_acceptance(p: &Place, id: &str) -> Result<crate::platform::Locked, String> {
    if !id.strip_prefix('w').is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())) {
        return Err("invalid Work ID".into());
    }
    let dir = p.root.join(crate::audit::AUDIT_DIR).join("acceptance");
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    crate::platform::lock_file(&dir.join(format!("{}-{id}.lock", p.compartment)))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptedArtifact {
    pub work: String,
    pub criterion: usize,
    pub acceptance_seq: u64,
    /// Path relative to the compartment's out/ folder.
    pub path: PathBuf,
    pub sha256: String,
}

pub(crate) fn accepted_artifact(p: &Place, id: &str, criterion: usize) -> Result<AcceptedArtifact, String> {
    verify_artifact(p, &get(p, id)?, criterion, u64::MAX)
}

fn verify_artifact(p: &Place, work: &Work, criterion: usize, limit: u64) -> Result<AcceptedArtifact, String> {
    let id = work.id.as_str();
    if work.status != Status::Accepted || !matches!(work.criteria.get(criterion), Some(Criterion::Artifact(_))) {
        return Err("an accepted Work artifact criterion is required".into());
    }
    let index = work.criteria[..criterion].iter().filter(|c| matches!(c, Criterion::Artifact(_))).count();
    publication::ready(&p.root, &p.compartment)?;
    let output = work.out.get(index).ok_or("missing accepted output reference")?;
    let path = output.strip_prefix(p.dir.join(crate::life::OUT)).map_err(|_| "artifact is outside accepted outputs")?;
    let (hash, _) = fingerprint_with_limit(output, limit)?;
    if !work.evidence.get(&criterion).is_some_and(|e| e.ok && e.sha256.as_deref() == Some(hash.as_str())) {
        return Err("accepted artifact differs from its evidence".into());
    }
    let acceptance_seq = crate::index::load(&p.root)?.work_acceptance_seq(p.compartment.as_str(), id)?.ok_or("current Work acceptance event is unavailable")?;
    Ok(AcceptedArtifact { work: id.into(), criterion, acceptance_seq, path: path.to_path_buf(), sha256: hash })
}

/// Read the current accepted artifact while excluding concurrent verdicts and retraction.
pub fn accepted_artifact_proof(p: &Place, id: &str, criterion: usize) -> Result<AcceptedArtifact, String> {
    let _lock = lock_acceptance(p, id)?;
    accepted_artifact(p, id, criterion)
}

/// A person's or a rule's verdict on delivered work. An accept copies every artifact into `out/`
/// (see [`crate::life::promote`]) and returns where they went.
pub fn verdict(p: &Place, id: &str, v: Verdict, note: &str, by: &str) -> Result<Vec<PathBuf>, String> {
    let acceptance = lock_acceptance(p, id)?;
    verdict_locked(p, id, v, note, by, &acceptance)
}

pub fn review_verdict(p: &Place, seen: &Work, v: Verdict, note: &str, by: &str) -> Result<Vec<PathBuf>, String> {
    let (guard, current) = review_lock(p, seen)?;
    verdict_current(p, current, v, note, by, &guard)
}

pub(crate) fn verdict_locked(p: &Place, id: &str, v: Verdict, note: &str, by: &str, _acceptance: &crate::platform::Locked) -> Result<Vec<PathBuf>, String> {
    verdict_current(p, get(p, id)?, v, note, by, _acceptance)
}

fn verdict_current(p: &Place, w: Work, v: Verdict, note: &str, by: &str, _acceptance: &crate::platform::Locked) -> Result<Vec<PathBuf>, String> {
    let id = &w.id;
    if w.status != Status::Delivered {
        return Err(format!("{id} is {:?}; only delivered work gets a verdict", w.status).to_lowercase());
    }
    if v == Verdict::Accept {
        let mut gaps = artifact_gaps(&w);
        gaps.extend(w.pending_review().map(|i| format!("criterion {i}: not passed at review")));
        if !gaps.is_empty() {
            return Err(format!("cannot accept {id}: {}", gaps.join("; ")));
        }
    }
    let mut row = json!({ "verdict": v, "note": note });
    if v == Verdict::Accept {
        if let Some(state) = input::observe(p, &w) {
            row["input_state"] = json!(state);
        }
    }
    publication::verdict(p, &w, v, by, row)
}

/// Take back an accepted work: its results leave `out/` (and the copies shared from
/// there), kept with their tags under `work/retracted/<id>/`, and it waits for the
/// person's review again. Narrowing, so a program may do it as well as a person.
pub fn retract(p: &Place, id: &str, reason: &str, by: &str) -> Result<Vec<PathBuf>, String> {
    let _acceptance = lock_acceptance(p, id)?;
    let w = get(p, id)?;
    if w.status != Status::Accepted {
        return Err(format!("{id} is {}; only accepted work is retracted", format!("{:?}", w.status).to_lowercase()));
    }
    if reason.trim().is_empty() {
        return Err("give a reason".into());
    }
    let _label = crate::label::lock(&p.root, p.compartment.as_str())?;
    publication::start_retract(p, &w)?;
    let keep = p.dir.join(crate::life::WORK).join("retracted").join(id);
    let mut moved = Vec::new();
    for (slot, o) in w.out.iter().enumerate() {
        let sha = o.is_file().then(|| fingerprint_artifact(o)).transpose()?.map(|(hash, _)| hash);
        // A handoff has its own name bound to this opening, even when the
        // output went missing before a retraction could finish.
        let mut copies = Vec::new();
        let folder = p.dir.join(crate::life::SHARE);
        if folder.try_exists().map_err(|_| "cannot inspect outgoing shares")? {
            for entry in std::fs::read_dir(&folder).map_err(|_| "cannot list outgoing shares")? {
                let to = entry.map_err(|_| "cannot inspect shared folder")?;
                if !to.file_type().map_err(|_| "cannot inspect shared folder")?.is_dir() {
                    continue;
                }
                let named = to.path().join(o.file_name().unwrap_or_default());
                let linked = to.path().join(transfer::filename(&w.opened_sha256, slot, &to.file_name().to_string_lossy()));
                let typed = transfer::typed_path(&linked, o);
                if named != linked
                    && named != typed
                    && named.is_file()
                    && sha.as_ref().is_some_and(|expected| fingerprint_artifact(&named).is_ok_and(|(hash, _)| &hash == expected))
                {
                    copies.push(named);
                }
                if typed != linked && typed.try_exists().map_err(|_| "cannot inspect typed handoff copy")? {
                    copies.push(typed);
                }
                if linked.try_exists().map_err(|_| "cannot inspect handoff copy")? {
                    copies.push(linked);
                }
            }
        }
        if sha.is_some() {
            copies.push(o.clone());
        }
        for c in copies {
            let rel = c.strip_prefix(&p.dir).unwrap_or(&c).to_path_buf();
            moved.push(crate::life::move_tagged(&p.root, &p.compartment, &c, &keep.join(rel), "cpt work retract", by)?);
        }
    }
    append(&p.root, &p.compartment, id, "retract", by, json!({ "note": reason, "moved": moved }))?;
    publication::finish(p);
    Ok(moved)
}

pub fn show(p: &Place, id: &str) -> Result<Work, crate::CptError> {
    get(p, id)
}
