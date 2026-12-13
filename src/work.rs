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

use crate::audit;
use crate::label::CompartmentId;
use crate::locate::{locate, Location};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use cpt_work::work::{Criterion, Evidence, FromRecipe, Said, SourceReference, Standing, Status, Verdict};
pub type Work = cpt_work::work::Work<CompartmentId>;

/// Who acts: a person at a terminal, or an agent (named by its run).
pub fn actor(person: bool, run: Option<&str>) -> String {
    match (person, run) {
        (true, _) => format!("person:{}", std::env::var("USER").unwrap_or_else(|_| "unknown".into())),
        (false, Some(r)) => format!("agent:{r}"),
        (false, None) => "agent".into(),
    }
}

/// Replay the log into the works of one compartment.
pub fn load(root: &Path, compartment: &CompartmentId) -> Result<BTreeMap<String, Work>, String> {
    // The index checks each line it takes in against the chain.
    let index = crate::index::load(root)?;
    let mut works = load_at(&index, compartment, index.lines())?;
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
    audit::append(root, &extra).map(|_| ())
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
    if !crate::name::reference_ok(reference) || source.sha256.len() != 64 || !source.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err("expected a stable source reference and lowercase SHA-256".into());
    }
    open_record(p, goal, criteria, by, None, Some(source))
}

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
    let mut checked = Vec::new();
    for c in criteria {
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
        if crate::index::load(&p.root)?.work_source_exists_elsewhere(p.compartment.as_str(), &source.reference)? {
            return Err("source reference already belongs to another Work in this tree".into());
        }
        if let Some(existing) = works.values().find(|work| work.source.as_ref().is_some_and(|other| other.reference == source.reference)) {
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
    if let Some((w, path)) =
        works.values().filter(|_| by.starts_with("agent:")).filter(|w| matches!(w.status, Status::Open | Status::Delivered)).find_map(|w| {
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
    let mut b = [0u8; 4];
    getrandom::getrandom(&mut b).map_err(|e| format!("no randomness: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// The verdict a reviewer's answer gives: "ok", "concerns", or none. Never guessed.
///
/// What is asked for is a line of its own, `VERDICT <token>: OK` or `VERDICT <token>:
/// CONCERNS`, anywhere in the answer (markdown around it is passed over). Lines that say
/// both give none. Without such a line there is none, whatever the first word is; only an
/// answer that was asked for `alone` is also read by its first word, and only when the
/// other word is nowhere in it.
pub fn verdict_of(answer: &str, token: &str, alone: bool) -> Option<&'static str> {
    let mut said = None;
    let head = format!("verdict {}:", token.to_lowercase());
    for line in answer.lines().filter(|_| !token.is_empty()) {
        let line = line.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        let word = match line.strip_prefix(&head).map(str::trim) {
            Some("ok") => "ok",
            Some("concerns") => "concerns",
            _ => continue,
        };
        if said.is_some_and(|s| s != word) {
            return None;
        }
        said = Some(word);
    }
    if said.is_some() || !alone {
        return said;
    }
    let first = match crate::autonomy::word_of(answer) {
        "none" => return None,
        w => w,
    };
    let other = if first == "ok" { "concerns" } else { "ok" };
    let both = answer.split(|c: char| !c.is_alphabetic()).any(|w| w.eq_ignore_ascii_case(other));
    (!both).then_some(first)
}

/// What a key that answers a question replied, asked for a line carrying `token` as a verdict
/// is (see [`verdict_of`]): `("answer", the text after the line ANSWER <token>: to the end)`,
/// or `("escalate", "")` for a line ESCALATE <token>:, which wins over an answer. None without
/// either line: a first word or a line without this token is not a reply.
pub fn reply_of(answer: &str, token: &str) -> Option<(&'static str, String)> {
    if token.is_empty() {
        return None;
    }
    let (said, escalate) = (format!("answer {token}:"), format!("escalate {token}:"));
    let mut found = None;
    let lines: Vec<&str> = answer.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let line = line.trim_start_matches(|c: char| !c.is_alphanumeric());
        let after = |p: &str| line.get(..p.len()).filter(|h| h.eq_ignore_ascii_case(p)).map(|_| &line[p.len()..]);
        if after(&escalate).is_some() {
            return Some(("escalate", String::new()));
        }
        if let (None, Some(rest)) = (&found, after(&said)) {
            found = Some((rest, i));
        }
    }
    found.map(|(rest, i)| {
        let body = std::iter::once(rest).chain(lines[i + 1..].iter().copied()).collect::<Vec<_>>().join("\n");
        ("answer", body.trim_start_matches(['*', ' ']).trim().to_owned())
    })
}

/// How much of an advice is kept, in characters.
const ADVICE_KEPT: usize = 20_000;
/// How much of that the answer to the second ask may take (it was asked for one line).
const AGAIN_KEPT: usize = 2_000;

/// The operation of the `rework` decision that gives a work more rounds: a rule takes it
/// only when its `what` names it.
pub const ROUNDS: &str = "rounds";
/// The longest reason for more rounds (characters).
const REASON_MAX: usize = 500;

/// Why `w` cannot be given `more` rounds for `reason`, if it cannot: only a recipe's work
/// that used its rounds up and still waits, [`cpt_work::work::MORE_ROUNDS`] at most in all.
pub fn more_rounds_refused(w: &Work, more: u32, reason: &str) -> Option<String> {
    use cpt_work::work::MORE_ROUNDS;
    let id = &w.id;
    let Some(f) = &w.from else {
        return Some(format!("{id} was opened by no recipe, so it has no rounds: cpt work run --role <role> {id} hands it on to an agent"));
    };
    if !matches!(w.status, Status::Open | Status::Delivered) {
        return Some(format!("{id} is {}; only work that is open or delivered is given rounds", format!("{:?}", w.status).to_lowercase()));
    }
    if let Some(why) = &w.matter_ended {
        return Some(format!("{id} waits for nobody ({why}): cpt work run {id} hands it on if you still want it"));
    }
    if w.handoffs < f.rounds {
        return Some(format!("{id} used {} of its {} rounds: it needs no more yet (cpt work run {id} hands it on)", w.handoffs, f.rounds));
    }
    let left = MORE_ROUNDS - w.more_rounds.min(MORE_ROUNDS);
    if left == 0 {
        return Some(format!("{id} was given {MORE_ROUNDS} rounds beyond its recipe's, the most a work gets: finish it by hand, or reject it"));
    }
    if more == 0 || more > left {
        return Some(format!("--more is 1 to {left} for {id} (a work gets at most {MORE_ROUNDS} rounds beyond its recipe's; it was given {})", w.more_rounds));
    }
    if !crate::name::line_ok(reason, REASON_MAX) {
        return Some(format!("give a reason: one line, at most {REASON_MAX} characters"));
    }
    None
}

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
    let verdict = Some(crate::autonomy::word_of(&h.answer)).filter(|w| *w != "none");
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
    load(&p.root, &p.compartment)?.remove(id).ok_or_else(|| crate::CptError::not_found(format!("no work {id} in compartment '{}'", p.compartment)))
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
    use sha2::{Digest, Sha256};
    let mut file = open_artifact(path)?;
    let mut hash = Sha256::new();
    let size = std::io::copy(&mut file, &mut hash).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((format!("{:x}", hash.finalize()), size))
}

/// Evidence for an artifact: cpt hashes the file itself; the caller only names it.
pub fn evidence(p: &Place, id: &str, criterion: usize, note: &str, by: &str) -> Result<Evidence, String> {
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
    append(&p.root, &p.compartment, id, "evidence", by, json!({ "criterion": criterion, "result": ev, "note": note }))?;
    Ok(ev)
}

/// Mark the work ready for review: every artifact needs evidence that still matches.
pub fn deliver(p: &Place, id: &str, note: &str, by: &str) -> Result<(), String> {
    // Checked and written under the work's lock: a deliver that read `open` before a
    // verdict does not land after it (an accepted work would read as delivered again).
    let _acceptance = lock_acceptance(p, id)?;
    let w = get(p, id)?;
    if w.status != Status::Open {
        return Err(format!("{id} is {:?}, not open", w.status).to_lowercase());
    }
    let gaps = artifact_gaps(&w);
    if !gaps.is_empty() {
        return Err(format!("{id} cannot be delivered: {}", gaps.join("; ")));
    }
    append(&p.root, &p.compartment, id, "deliver", by, json!({ "note": note }))
}

/// Artifacts without evidence, or changed since.
pub fn artifact_gaps(w: &Work) -> Vec<String> {
    let mut gaps = Vec::new();
    for (i, c) in w.criteria.iter().enumerate() {
        let Criterion::Artifact(path) = c else { continue };
        match w.evidence.get(&i) {
            Some(Evidence { ok: true, sha256: Some(h), .. }) => {
                let now = fingerprint_artifact(path).map(|(hash, _)| hash).ok();
                if now.as_deref() != Some(h.as_str()) {
                    gaps.push(format!("criterion {i}: {} changed since its evidence", path.display()));
                }
            }
            _ => gaps.push(format!("criterion {i}: no evidence for {}", path.display())),
        }
    }
    gaps
}

/// Record the reviewer's result for a check (its output) or a question (the answer).
pub fn check_result(p: &Place, id: &str, criterion: usize, ok: bool, output: &str, by: &str) -> Result<(), String> {
    let ev = Evidence { ok, sha256: Some(audit::sha256_hex(output.as_bytes())), detail: output.chars().take(2000).collect() };
    append(&p.root, &p.compartment, id, "evidence", by, json!({ "criterion": criterion, "result": ev }))
}

pub(crate) fn lock_acceptance(p: &Place, id: &str) -> Result<std::fs::File, String> {
    if !id.strip_prefix('w').is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())) {
        return Err("invalid Work ID".into());
    }
    let dir = p.root.join(crate::audit::AUDIT_DIR).join("acceptance");
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(format!("{}-{id}.lock", p.compartment)))
        .map_err(|err| err.to_string())?;
    file.lock().map_err(|err| err.to_string())?;
    Ok(file)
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
    let work = get(p, id)?;
    if work.status != Status::Accepted || !matches!(work.criteria.get(criterion), Some(Criterion::Artifact(_))) {
        return Err("an accepted Work artifact criterion is required".into());
    }
    let index = work.criteria[..criterion].iter().filter(|c| matches!(c, Criterion::Artifact(_))).count();
    let output = work.out.get(index).ok_or("missing accepted output reference")?;
    let path = output.strip_prefix(p.dir.join(crate::life::OUT)).map_err(|_| "artifact is outside accepted outputs")?;
    let (hash, _) = fingerprint_artifact(output)?;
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

pub(crate) fn verdict_locked(p: &Place, id: &str, v: Verdict, note: &str, by: &str, _acceptance: &std::fs::File) -> Result<Vec<PathBuf>, String> {
    let w = get(p, id)?;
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
    let mut out = Vec::new();
    if v == Verdict::Accept {
        for (i, c) in w.criteria.iter().enumerate() {
            if let Criterion::Artifact(path) = c {
                // The bytes the gaps were checked on: a write since is not accepted with them.
                let reviewed = w.evidence.get(&i).and_then(|e| e.sha256.as_deref());
                out.push(crate::life::promote(&p.root, &p.dir, &p.compartment, path, by, reviewed)?);
            }
        }
    }
    append(&p.root, &p.compartment, id, "verdict", by, json!({ "verdict": v, "note": note, "out": out }))?;
    Ok(out)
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
    let keep = p.dir.join(crate::life::WORK).join("retracted").join(id);
    let mut moved = Vec::new();
    for o in w.out.iter().filter(|o| o.is_file()) {
        let sha = audit::sha256_hex(&read_artifact(o)?);
        // Copies shared from out/ are the same bytes under share/<compartment>/.
        let mut copies = vec![o.clone()];
        if let Ok(rd) = std::fs::read_dir(p.dir.join(crate::life::SHARE)) {
            for to in rd.flatten() {
                let c = to.path().join(o.file_name().unwrap_or_default());
                if c.is_file() && read_artifact(&c).is_ok_and(|b| audit::sha256_hex(&b) == sha) {
                    copies.push(c);
                }
            }
        }
        for c in copies {
            let rel = c.strip_prefix(&p.dir).unwrap_or(&c).to_path_buf();
            moved.push(crate::life::move_tagged(&p.root, &p.compartment, &c, &keep.join(rel), "cpt work retract", by)?);
        }
    }
    append(&p.root, &p.compartment, id, "retract", by, json!({ "note": reason, "moved": moved }))?;
    Ok(moved)
}

pub fn show(p: &Place, id: &str) -> Result<Work, crate::CptError> {
    get(p, id)
}
