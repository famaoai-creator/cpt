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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "spec", rename_all = "lowercase")]
pub enum Criterion {
    Artifact(PathBuf),
    Check(String),
    Ask(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Open,
    Delivered,
    Accepted,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Done.
    Accept,
    /// Not yet: back to open.
    Rework,
    /// Will not be done.
    Reject,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Work {
    pub id: String,
    pub compartment: CompartmentId,
    pub goal: String,
    #[serde(skip)]
    pub(crate) opened_seq: u64,
    pub opened_sha256: String,
    pub criteria: Vec<Criterion>,
    pub opened_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceReference>,
    pub status: Status,
    /// Latest evidence per criterion (index into `criteria`).
    pub evidence: BTreeMap<usize, Evidence>,
    pub notes: Vec<String>,
    /// The recipe (`name@version`) that opened it, and whose agent does it.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub from: Option<FromRecipe>,
    /// Times it was handed to an agent, and the conversation to continue.
    pub handoffs: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// The role the conversation was with: another role starts a new one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_role: Option<String>,
    pub reworks: u32,
    /// Waits for its agent: opened by a recipe with `run`, or sent back for rework since
    /// it was last handed on.
    pub due: bool,
    /// Why it waits for nobody: the matter that opened it ended (was abandoned, or reached
    /// a final state) while it was open or delivered. Such a work is never `due`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matter_ended: Option<String>,
    /// The reviewer's note of the last rework: what the agent is told next.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rework_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// The reviewing agent's advice on the last delivery: its first word (ok, concerns),
    /// and the text. The person decides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advice: Option<Value>,
    /// When it was handed on (the log's times).
    #[serde(skip)]
    pub handed_at: Vec<String>,
    /// An orchestrator's last plan (its steps' ids, roles and files), and the steps run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Value>,
    /// Where the last accept put the results in `out/`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub out: Vec<PathBuf>,
    /// The decisions it rests on (`<case>/<E-id>` of the ledger): when one no longer
    /// stands, `cpt decisions affected` names the work.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<String>,
}

/// One externally owned revision imported into CPT Work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceReference {
    pub reference: String,
    pub sha256: String,
}

/// What a recipe says of the works it opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FromRecipe {
    pub recipe: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe_sha256: Option<String>,
    /// The role of the label its agent runs as.
    #[serde(rename = "run_as", skip_serializing_if = "Option::is_none", default)]
    pub run: Option<String>,
    pub rounds: u32,
    /// The role whose agent advises the reviewer.
    #[serde(rename = "review_by", skip_serializing_if = "Option::is_none", default)]
    pub review: Option<String>,
    /// The role whose agent plans the work and directs the team (instead of run).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub orchestrate: Option<String>,
    /// The item it was opened for (`inbox/<source>/<file>`, in the compartment's folder):
    /// what cpt's filters look at before an agent reads it.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub item: Option<String>,
    /// The item's hash when an intake opened it: one work per recipe, item and content,
    /// even when the intake's own note of it was not saved.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub item_sha256: Option<String>,
}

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
    let mut works: BTreeMap<String, Work> = BTreeMap::new();
    for l in index.works_before(compartment.as_str(), cutoff)? {
        if l["access"] != "work" || l["compartment"] != compartment.as_str() {
            continue;
        }
        let id = l["work"].as_str().unwrap_or_default().to_owned();
        let by = l["by"].as_str().unwrap_or_default().to_owned();
        match l["event"].as_str() {
            // A second open of one id (a log written before ids were taken under a lock)
            // does not replace the first.
            Some("open") if works.contains_key(&id) => {}
            Some("open") => {
                let criteria: Vec<Criterion> = serde_json::from_value(l["criteria"].clone()).map_err(|e| e.to_string())?;
                let from: Option<FromRecipe> = l.get("recipe").and_then(|_| serde_json::from_value(l.clone()).ok());
                let due = from.as_ref().is_some_and(|f| f.run.is_some() || f.orchestrate.is_some());
                works.insert(
                    id.clone(),
                    Work {
                        id,
                        opened_seq: l["seq"].as_u64().ok_or("work event has no sequence")?,
                        opened_sha256: l["hash"].as_str().ok_or("work event has no hash")?.to_owned(),
                        compartment: compartment.clone(),
                        goal: l["goal"].as_str().unwrap_or_default().into(),
                        criteria,
                        opened_by: by,
                        source: l.get("source").map(|value| serde_json::from_value(value.clone())).transpose().map_err(|err| err.to_string())?,
                        status: Status::Open,
                        evidence: BTreeMap::new(),
                        notes: Vec::new(),
                        from,
                        handoffs: 0,
                        conversation: None,
                        last_role: None,
                        reworks: 0,
                        due,
                        matter_ended: None,
                        rework_note: None,
                        last_error: None,
                        advice: None,
                        handed_at: Vec::new(),
                        plan: None,
                        steps: Vec::new(),
                        out: Vec::new(),
                        decisions: Vec::new(),
                    },
                );
            }
            Some(ev) => {
                let w = works.get_mut(&id).ok_or_else(|| format!("audit log names unknown work {id}"))?;
                if let Some(n) = l["note"].as_str().filter(|n| !n.is_empty()) {
                    w.notes.push(format!("{ev} by {by}: {n}"));
                }
                match ev {
                    "basis" => {
                        for d in l["decisions"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                            if !w.decisions.iter().any(|x| x == d) {
                                w.decisions.push(d.to_owned());
                            }
                        }
                    }
                    "evidence" => {
                        let i = l["criterion"].as_u64().unwrap_or(u64::MAX) as usize;
                        let e: Evidence = serde_json::from_value(l["result"].clone()).map_err(|e| e.to_string())?;
                        w.evidence.insert(i, e);
                    }
                    "deliver" => {
                        w.status = Status::Delivered;
                        w.advice = None;
                    }
                    "advice" => {
                        w.advice = Some(json!({ "by": by, "role": l["role"], "verdict": l["verdict"], "run": l["run"], "error": l["error"],
                                                "file": l["advice"]["file"], "sha256": l["advice"]["sha256"], "chars": l["advice"]["chars"] }))
                    }
                    "plan" if l["steps"].is_array() => w.plan = Some(json!({ "round": l["round"], "steps": l["steps"], "role": l["role"] })),
                    "step" | "direct" | "plan" => {
                        w.steps.push(json!({ "event": l["event"], "step": l["step"], "role": l["role"], "outcome": l["outcome"],
                                             "mode": l["mode"], "error": l["error"], "run": l["run"], "time": l["time"] }));
                    }
                    "handoff" => {
                        w.handoffs += 1;
                        w.handed_at.push(l["time"].as_str().unwrap_or_default().to_owned());
                        // A handoff that ended in error delivered nothing, so the work is due
                        // for a bounded retry (rounds and the recipe's daily limit still apply).
                        // A completed turn that simply wrote nothing stays stuck for a person.
                        w.due =
                            l["error"].is_string() && w.from.as_ref().is_some_and(|f| (f.run.is_some() || f.orchestrate.is_some()) && w.handoffs < f.rounds);
                        if let Some(c) = l["conversation"].as_str() {
                            w.conversation = Some(c.to_owned());
                        }
                        w.last_role = l["role"].as_str().map(str::to_owned);
                        w.last_error = l["error"].as_str().map(str::to_owned);
                    }
                    "retract" => {
                        // A withdrawn acceptance invalidates the previous review.
                        w.advice = None;
                        w.status = Status::Delivered;
                        w.out.clear();
                    }
                    "verdict" => {
                        if let Ok(out) = serde_json::from_value::<Vec<PathBuf>>(l["out"].clone()) {
                            w.out = out;
                        }
                        w.status = match serde_json::from_value(l["verdict"].clone()).map_err(|e| e.to_string())? {
                            Verdict::Accept => Status::Accepted,
                            Verdict::Reject => Status::Rejected,
                            Verdict::Rework => {
                                w.reworks += 1;
                                w.rework_note = l["note"].as_str().map(str::to_owned);
                                w.due = w.from.as_ref().is_some_and(|f| (f.run.is_some() || f.orchestrate.is_some()) && w.handoffs < f.rounds);
                                // Answers and check results belong to the review that gave
                                // them: the next delivery is reviewed afresh.
                                let criteria = &w.criteria;
                                w.evidence.retain(|i, _| matches!(criteria.get(*i), Some(Criterion::Artifact(_))));
                                Status::Open
                            }
                        }
                    }
                    _ => {}
                }
            }
            None => {}
        }
    }
    Ok(works)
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
    /// What the agent answered (kept for advice; not in the handoff's record).
    #[serde(skip)]
    pub answer: String,
}

/// Record a reviewing agent's advice on a delivered work: shown to the person who reviews
/// it, as a note. `verdict` is "ok" or "concerns" (what the advice starts with), or null.
///
/// The advice's text quotes the work: it is kept in cpt's state folder, readable by the
/// person only (`<state>/advice/<compartment>/<work>-<n>.txt`); the log keeps its hash.
pub fn advise(p: &Place, state: &Path, id: &str, h: &Handed, by: &str) -> Result<(), String> {
    // Its first word, past markdown (`**OK.**`, `# CONCERNS`).
    let first = h.answer.trim_start_matches(|c: char| !c.is_alphabetic()).split(|c: char| !c.is_alphabetic()).next().unwrap_or_default().to_lowercase();
    let verdict = ["ok", "concerns"].contains(&first.as_str()).then_some(first);
    let text: String = h.answer.trim().chars().take(20_000).collect();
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
    row["note"] = json!(format!("advice from role {} ({}): cpt work review shows it", h.role, verdict.as_deref().unwrap_or("no verdict")));
    append(&p.root, &p.compartment, id, "advice", by, row)?;
    // The advice as a judgment on the work's acceptance, settled by the person's verdict.
    let word = match (&h.error, verdict.as_deref()) {
        (None, Some(v)) => v,
        _ => "none",
    };
    let mut j = crate::judgment::of_word(&h.role, word, &text, h.run.clone(), h.error.clone());
    j.engine = crate::judgment::engine_of_run(&p.root, h.run.as_deref());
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
        for (i, c) in w.criteria.iter().enumerate() {
            if !matches!(c, Criterion::Artifact(_)) && !w.evidence.get(&i).is_some_and(|e| e.ok) {
                gaps.push(format!("criterion {i}: not passed at review"));
            }
        }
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
