//! The person's questions: one queue for everything that waits on the person.
//!
//! A question is one of three kinds:
//! * `decide`: a decision only the person (or a rule) makes: accept a delivered work,
//!   send an envelope, dispatch an item a classifier proposed. These are not stored twice:
//!   [`sync`] reads them from where they live (works, envelopes, proposals) and gives
//!   each a stable id; answering one does what `cpt work review`, `cpt send deliver` or
//!   `cpt intake dispatch` would.
//! * `answer`: a session question for the operator or a delegated agent (the cpt tool `ask_person`).
//! * `inform`: something the person should know; nothing to answer.
//!
//! Questions are answered at the terminal (`cpt queue answer`), or on a channel of the
//! question's own compartment when the person's policy says so for that decision
//! (`[[via]]` in autonomy.toml). A compartment's questions are posted only on that compartment's
//! channels.

use crate::channel;
use crate::label::CompartmentId;
use crate::work::{self, Status as WorkStatus, Verdict};
use cpt_core::actor::Actor;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use cpt_services::queue::Decision;
pub use cpt_services::queue::{Answer, Decides, Kind, Posted, Said, State, StoredAnswer, Terminal, KEEP_DAYS};
pub type Question = cpt_services::queue::Question<CompartmentId>;
type Store = cpt_services::queue::Store<CompartmentId>;
type Waiting = cpt_services::queue::Waiting<CompartmentId>;
fn path(state: &Path) -> PathBuf {
    state.join("queue").join("queue.json")
}

/// Whether a question of `subject` was put to the person already (answered or not).
pub fn asked(root: &Path, state: &Path, subject: &str) -> Result<bool, String> {
    let tree = crate::store::tree_identity(root)?;
    Ok(load(state)?.questions.iter().any(|q| q.in_tree(&tree) && q.subject == subject))
}

fn load(state: &Path) -> Result<Store, String> {
    decode(state, snapshot(state)?.as_deref())
}

fn decode(state: &Path, bytes: Option<&[u8]>) -> Result<Store, String> {
    match bytes {
        Some(b) => serde_json::from_slice(b).map_err(|e| format!("{}: {e}", path(state).display())),
        None => Ok(Store { next: 1, questions: Vec::new() }),
    }
}

fn snapshot(state: &Path) -> Result<Option<Vec<u8>>, String> {
    let p = path(state);
    match fs::read(&p) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", p.display())),
    }
}

fn save(state: &Path, s: &Store) -> Result<(), String> {
    channel::write_json(&path(state), &serde_json::to_value(s).map_err(|e| e.to_string())?)
}

/// One lock for the queue: the watcher and the person's terminal may both change it.
fn locked<T>(state: &Path, f: impl FnOnce(&mut Store) -> Result<T, crate::CptError>) -> Result<T, crate::CptError> {
    let dir = state.join("queue");
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Decode the atomically replaced file outside the critical section. Compare the
    // actual bytes after locking (timestamps can collide). Never retry side effects.
    let bytes = snapshot(state)?;
    let prepared = decode(state, bytes.as_deref());
    let _lock = crate::platform::lock_file(&dir.join(".lock"))?;
    let latest = snapshot(state)?;
    let before = if bytes == latest { prepared? } else { decode(state, latest.as_deref())? };
    let mut s = before.clone();
    let out = f(&mut s)?;
    // Written only when something changed: every round syncs, most change nothing.
    if s != before {
        save(state, &s)?;
    }
    Ok(out)
}

/// `s` on one line (runs of white space made one space), cut to `n` characters.
fn clip(s: &str, n: usize) -> String {
    cpt_client::clip(&s.split_whitespace().collect::<Vec<_>>().join(" "), n)
}

fn digest(value: &impl serde::Serialize) -> Result<String, String> {
    Ok(crate::audit::sha256_hex(&serde_json::to_vec(value).map_err(|e| e.to_string())?))
}

fn work_version(w: &work::Work) -> Result<String, String> {
    digest(&(&w.opened_sha256, &w.delivery_hash, w))
}

/// What waits on the person now, read from where it lives.
/// `compartments`: the active ones, found once for the whole read (finding them walks the tree).
fn waiting(root: &Path, state: &Path, compartments: &[crate::intake::Compartment], scan: &crate::run::CompartmentScan) -> Result<Vec<Waiting>, String> {
    let tree = crate::store::tree_identity(root)?;
    // A queue sync can run minutes after the tick's walk. Before using a folder for work,
    // routing or retention, establish that it is still the same active compartment.
    let current = crate::intake::active_now(root, compartments);
    let compartments = current.as_slice();
    let mut out = Vec::new();
    for c in compartments {
        for w in work::load(root, &c.id)?.values().filter(|w| w.status == WorkStatus::Delivered) {
            let question = Decision::Work { id: &w.id, goal: clip(&w.goal, 160), ended: w.matter_ended.as_deref() };
            out.push(question.waiting(c.id.clone(), work_version(w)?));
        }
    }
    let sends = channel::pending_in(state, compartments)?;
    for (e, _) in &sends {
        if e.exact_review || channel::channel_of_in(root, compartments, &e.compartment, &e.channel).map(|(_, ch)| ch.exact_review).unwrap_or(true) {
            continue;
        }
        // The whole text: the person approves what goes out, not a part of it.
        let carries = channel::refusal_in(root, compartments, e).map(|r| r.is_some()).unwrap_or(true);
        let question = Decision::Send { id: &e.id, channel: &e.channel, to: &e.to, thread: e.thread.as_deref(), text: &e.text, carries };
        out.push(question.waiting(e.compartment.clone(), digest(e)?));
    }
    // Writes that wait on the person (or a rule): deliver or withdraw. One a filter holds
    // is asked about as the filter's question first.
    let mut held_shas: Vec<(CompartmentId, String)> = Vec::new();
    for (e, f) in crate::act::pending_in(state, scan)? {
        let now = crate::act::filtered_now(state, &e);
        if crate::filter::person_only_any(&now).is_some() {
            held_shas.extend(now.iter().filter(|o| o.effective() >= crate::filter::Verdict::Hold).map(|o| (e.compartment.clone(), o.sha256.clone())));
            continue;
        }
        let carries = e.derived_from.iter().any(|x| x.owner != e.compartment);
        let flags = crate::filter::strongest(&now).1;
        let args = serde_json::to_string(&e.args).unwrap_or_default();
        let waits = f.why.as_deref().map(|w| clip(w, 300));
        let question = Decision::Act {
            id: &e.id,
            effect: serde_json::to_value(e.effect).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default(),
            action: e.action(),
            matter: e.matter.as_deref(),
            flags,
            waits: waits.as_deref().unwrap_or_default(),
            args: clip(&args, 600),
            carries,
        };
        out.push(question.waiting(e.compartment.clone(), crate::act::pin(&e)?));
    }
    for (e, _) in &sends {
        if let Some(_why) = e.held(state) {
            held_shas.extend(
                crate::filter::now(state, &e.compartment, &e.filtered)
                    .into_iter()
                    .filter(|o| o.effective() >= crate::filter::Verdict::Hold)
                    .map(|o| (e.compartment.clone(), o.sha256)),
            );
        }
    }
    // What a filter holds: what came in (an agent does not read it yet), and what a write or
    // a message waits on. Only the person lets it through, at the terminal.
    for c in compartments {
        let shas: Vec<String> = held_shas.iter().filter(|(x, _)| x == &c.id).map(|(_, s)| s.clone()).collect();
        for o in crate::filter::held(&tree, state, &c.id, &["intake"], &shas) {
            let findings = o
                .findings
                .iter()
                .filter(|f| f.verdict >= crate::filter::Verdict::Hold)
                .map(|f| (f.kind.as_str(), f.filter.as_str(), f.note.as_str()))
                .collect();
            out.push(Decision::Filter { sha256: &o.sha256, stage: &o.stage, findings }.waiting(c.id.clone(), digest(&o)?));
        }
    }
    for k in crate::knowledge::proposals(state)?.into_iter().filter(|k| k.tree == tree) {
        let version = crate::knowledge::version(root, &k).ok();
        let question = Decision::Promote { note: &k.note, why: &k.why, by: &k.by, version_known: version.is_some() };
        out.push(question.waiting(k.compartment.clone(), digest(&(&k, version))?));
    }
    // Changes to a label, the policy, a grant or a definition that an agent or a program proposed.
    let config = cpt_client::env::config_dir().unwrap_or_default();
    for p in crate::proposal::waiting(state)?.into_iter().filter(|p| p.tree == tree) {
        let Ok(c) = CompartmentId::new(&p.compartment) else { continue };
        let question = Decision::Proposal { id: &p.id, decision: p.decision(), title: crate::proposal::title(root, &config, state, &p) };
        // What keys said of it changes nothing of what the person is asked: the title says it.
        out.push(question.waiting(c, digest(&crate::proposal::Proposal { keys_asked: false, key_no: None, turn: 0, ..p.clone() })?));
    }
    let ids: Vec<CompartmentId> = compartments.iter().map(|c| c.id.clone()).collect();
    for p in crate::agenda_in::waiting(state, &ids)?.into_iter().filter(|p| p.tree == tree) {
        let Ok(c) = CompartmentId::new(&p.compartment) else { continue };
        let question = Decision::Agenda { id: &p.id, action: p.action, source: &p.source, title: &p.title, start: &p.start, end: p.end.as_deref() };
        out.push(question.waiting(c, digest(&p)?));
    }
    for p in crate::classify::proposals_in(root, state, compartments)? {
        if p["state"] != "proposed" {
            continue;
        }
        let item = p["item"].as_str().unwrap_or_default().to_owned();
        let Some(c) = item.split('/').next().and_then(|c| CompartmentId::new(c).ok()) else { continue };
        let question = Decision::Dispatch {
            item: &item,
            proposed: p["proposed"].as_str().unwrap_or("?"),
            triage: p["triage"].as_str(),
            destinations: p["may_go_to"].as_array().into_iter().flatten().filter_map(Value::as_str).collect(),
        };
        out.push(question.waiting(c, digest(&p)?));
    }
    for (c, p) in crate::scout::waiting_in(root, state, compartments)? {
        let question = Decision::Scout { id: &p.id, title: clip(&crate::scout::title(&c, &p), 1900) };
        out.push(question.waiting(c, digest(&p)?));
    }
    Ok(out)
}

/// The subjects of cpt's own notes whose cause stands now: a hold not lifted, a work whose
/// rounds are still spent. Each is the subject its note was put under.
fn standing(root: &Path, state: &Path, compartments: &[crate::intake::Compartment]) -> Result<HashSet<String>, String> {
    let mut out: HashSet<String> = crate::autonomy::holds(state)?.into_iter().map(|h| hold_subject(&h)).collect();
    for c in compartments {
        for w in work::load(root, &c.id)?.values().filter(|w| w.rounds_spent()) {
            out.insert(rounds_subject(&c.id, &w.id, w.handoffs));
        }
        let unknown = channel::fates(state, &c.id)?.into_iter().filter(|(_, f)| f.status == channel::Status::Sending);
        out.extend(unknown.map(|(id, _)| unknown_send_subject(&c.id, &id)));
    }
    Ok(out)
}

/// Why cpt's own note of `q` no longer waits, if it does not. Only the notes cpt puts of
/// itself (put from their subject, [`inform_once`]): an extension's or a session's are not
/// cpt's to end.
fn ended(standing: &HashSet<String>, q: &Question) -> Option<String> {
    if q.from != q.subject || standing.contains(&q.subject) {
        return None;
    }
    if q.subject.starts_with("hold:") {
        Some("the hold was lifted".into())
    } else if q.subject.starts_with("rounds:") {
        Some("the work has rounds again, or was decided".into())
    } else if q.subject.starts_with("send-unknown:") {
        Some("the outcome was recorded".into())
    } else {
        None
    }
}

fn hold_subject(h: &crate::autonomy::Hold) -> String {
    format!("hold:{}:{}", h.scope, h.at)
}

/// The note that cpt does not know whether envelope `id` arrived.
pub(crate) fn unknown_send_subject(c: &CompartmentId, id: &str) -> String {
    format!("send-unknown:{c}:{id}")
}

pub(crate) fn rounds_subject(c: &CompartmentId, id: &str, handoffs: u32) -> String {
    format!("rounds:{c}:{id}:{handoffs}")
}

/// Bring the queue up to date with what waits: a new decision gets a question; a decision
/// made elsewhere (a person at `cpt work review`, a rule) closes its question; a note whose
/// cause is gone (a hold lifted, rounds given) is closed, with why.
pub fn sync(root: &Path, state: &Path, now: i64) -> Result<Vec<Question>, crate::CptError> {
    let scan = crate::run::CompartmentScan::scan(root)?;
    let compartments = crate::intake::compartments_from_scan(&scan);
    sync_in(root, state, now, &compartments, &scan)
}

/// Whether [`sync`] could end or drop `q` because its compartment is not among those it was
/// given: a decision that waits, a note whose cause is in the compartment's own ledgers (a
/// hold's is not), or one done so long ago that only the label's `keep` still holds it.
fn ends_without_compartment(q: &Question, now: i64) -> bool {
    match q.state {
        State::Open => q.kind == Kind::Decide || (q.kind == Kind::Inform && !q.subject.starts_with("hold:") && ended(&HashSet::new(), q).is_some()),
        _ => now - q.answer.as_ref().map_or(q.created, |a| a.at) >= KEEP_DAYS * 86_400,
    }
}

/// Whether `compartments` (active now) has the compartment of every question of the tree
/// that [`sync`] could end for want of it. An earlier walk does not have a compartment made,
/// moved or repaired since; that is no reason to end what waits there.
fn covers<'a>(compartments: &[crate::intake::Compartment], questions: impl IntoIterator<Item = &'a Question>, tree: &str, now: i64) -> bool {
    questions.into_iter().all(|q| !q.in_tree(tree) || !ends_without_compartment(q, now) || compartments.iter().any(|c| c.id == q.compartment))
}

/// [`sync`], using compartments found by a walk the caller already made. What waits is
/// still read from its own ledgers; the walk is not a cache of their contents. Where a
/// question would end because that walk lacks its compartment, the tree is walked again.
pub fn sync_in(
    root: &Path,
    state: &Path,
    now: i64,
    compartments: &[crate::intake::Compartment],
    scan: &crate::run::CompartmentScan,
) -> Result<Vec<Question>, crate::CptError> {
    let tree = crate::store::tree_identity(root)?;
    if !covers(&crate::intake::active_now(root, compartments), &load(state)?.questions, &tree, now) {
        let scan = crate::run::CompartmentScan::scan(root)?;
        return sync_found(root, state, now, &tree, &crate::intake::compartments_from_scan(&scan), &scan);
    }
    sync_found(root, state, now, &tree, compartments, scan)
}

fn sync_found(
    root: &Path,
    state: &Path,
    now: i64,
    tree: &str,
    compartments: &[crate::intake::Compartment],
    scan: &crate::run::CompartmentScan,
) -> Result<Vec<Question>, crate::CptError> {
    // A proposed label whose label changed since is asked as it stands now, as a new question.
    crate::proposal::renew(root, state, now)?;
    let w = waiting(root, state, compartments, scan)?;
    let keep: std::collections::HashMap<CompartmentId, i64> =
        crate::intake::active_now(root, compartments).into_iter().map(|c| (c.id.clone(), crate::keep::queue_secs(&c.label))).collect();
    locked(state, |s| {
        s.sync(tree, w, &keep, now);
        // Read under the queue's lock: a note put after a read outside it would be ended
        // with its cause standing, and never told again (docs/formal/work/inform_ends.py).
        let relevant = |q: &Question| q.tree.as_deref() == Some(tree) && q.kind == Kind::Inform && q.state == State::Open && q.from == q.subject;
        if s.questions.iter().any(relevant) {
            // A note may have been put since the walk, for a compartment it does not have.
            let current = crate::intake::active_now(root, compartments);
            let current = if covers(&current, s.questions.iter().filter(|q| relevant(q)), tree, now) { current } else { crate::intake::compartments(root)? };
            let standing = standing(root, state, &current)?;
            s.end_informs(|q| relevant(q).then(|| ended(&standing, q)).flatten(), now);
        }
        Ok(s.questions.iter().filter(|q| q.in_tree(tree)).cloned().collect())
    })
}

/// Close the loops' notes whose stall is over: the loop has run since, or stalls otherwise
/// now (that is told as a new note), or is no longer defined. `stalled` gives the subjects
/// of the stalls now; it is read under the queue's lock, as in [`sync`].
pub(crate) fn end_loop_informs(state: &Path, stalled: impl FnOnce() -> HashSet<String>, now: i64) -> Result<Vec<String>, crate::CptError> {
    locked(state, |s| {
        let stalled = stalled();
        let why =
            |q: &Question| (q.tree.is_none() && q.from == "cpt loop" && !stalled.contains(&q.subject)).then(|| "the loop no longer stalls as told".to_owned());
        Ok(s.end_informs(why, now))
    })
}

/// Close the open questions about `subject` (a note whose matter is done elsewhere).
pub(crate) fn close_subject(root: &Path, state: &Path, subject: &str, by: &str, now: i64) -> Result<(), crate::CptError> {
    decided_elsewhere(root, state, subject, "", by, now)
}

/// Close the open questions about `subject`, decided as `word` where it was looked at (`cpt
/// work review`, `cpt send`, `cpt act`): the queue then says who decided and how, not only
/// that it no longer waits.
pub fn decided_elsewhere(root: &Path, state: &Path, subject: &str, word: &str, by: &str, now: i64) -> Result<(), crate::CptError> {
    let tree = crate::store::tree_identity(root)?;
    locked(state, |s| {
        for q in s.questions.iter_mut().filter(|q| q.in_tree(&tree) && q.state == State::Open && q.subject == subject) {
            q.state = State::Closed;
            q.answer.get_or_insert(Answer { word: word.into(), note: Said::new("done", q.carries), by: by.into(), via: String::new(), at: now });
        }
        Ok(())
    })
}

/// Put a question of a session (`answer`) or a note (`inform`) to the person.
#[allow(clippy::too_many_arguments)]
pub fn put(
    root: &Path,
    state: &Path,
    c: &CompartmentId,
    kind: Kind,
    title: &str,
    options: &[String],
    from: &str,
    carries: bool,
    now: i64,
) -> Result<String, crate::CptError> {
    put_with(root, state, c, kind, title, options, from, carries, false, now)
}

/// [`put`], and whether only the person at the terminal may answer it.
#[allow(clippy::too_many_arguments)]
pub fn put_with(
    root: &Path,
    state: &Path,
    c: &CompartmentId,
    kind: Kind,
    title: &str,
    options: &[String],
    from: &str,
    carries: bool,
    person_only: bool,
    now: i64,
) -> Result<String, crate::CptError> {
    put_referenced(Some(root), state, c, kind, title, options, from, carries, person_only, now, None, false)
}

/// [`put_with`] with its subject (`from` when `None`); with `reuse`, a question of the same
/// subject asked before is given back (a retry asks once).
#[allow(clippy::too_many_arguments)]
pub(crate) fn put_referenced(
    root: Option<&Path>,
    state: &Path,
    c: &CompartmentId,
    kind: Kind,
    title: &str,
    options: &[String],
    from: &str,
    carries: bool,
    person_only: bool,
    now: i64,
    subject: Option<&str>,
    reuse: bool,
) -> Result<String, crate::CptError> {
    let tree = root.map(crate::store::tree_identity).transpose()?;
    locked(state, |s| put_locked(s, tree, c, kind, title, options, from, carries, person_only, now, subject, reuse))
}

/// A loop notice describes the first observation of this stall. Subsequent
/// observations may have a different exit code. Keep the original notice and
/// report its id only to the caller that actually enqueued it (model A6).
pub(crate) fn inform_loop(state: &Path, c: &CompartmentId, subject: &str, title: &str, now: i64) -> Result<Option<String>, crate::CptError> {
    locked(state, |s| {
        if s.questions.iter().any(|q| q.tree.is_none() && q.kind == Kind::Inform && q.from == "cpt loop" && q.compartment == *c && q.subject == subject) {
            return Ok(None);
        }
        put_locked(s, None, c, Kind::Inform, title, &[], "cpt loop", false, false, now, Some(subject), false).map(Some)
    })
}

#[allow(clippy::too_many_arguments)]
fn put_locked(
    s: &mut Store,
    tree: Option<String>,
    c: &CompartmentId,
    kind: Kind,
    title: &str,
    options: &[String],
    from: &str,
    carries: bool,
    person_only: bool,
    now: i64,
    subject: Option<&str>,
    reuse: bool,
) -> Result<String, crate::CptError> {
    if kind == Kind::Decide {
        return Err("decisions come from where they wait, not from put".into());
    }
    if title.trim().is_empty() || title.chars().count() > 2000 {
        return Err("a question is 1 to 2000 characters".into());
    }
    if let Some(existing) = subject.filter(|_| reuse).and_then(|subject| {
        s.questions.iter().find(|q| tree.as_ref().is_none_or(|id| q.in_tree(id)) && q.subject == subject && q.from == from && q.compartment == *c)
    }) {
        if existing.kind != kind
            || existing.title != Said::new(title, carries)
            || existing.options != options
            || existing.carries != carries
            || existing.person_only != person_only
        {
            return Err("dialog reference already belongs to a different request".into());
        }
        return Ok(existing.id.clone());
    }
    let id = s.next_id();
    let decision = if kind == Kind::Answer { "answer" } else { "inform" };
    s.questions.push(Question {
        tree,
        target_sha256: None,
        answer_attempt: None,
        id: id.clone(),
        compartment: c.clone(),
        kind,
        decision: decision.into(),
        subject: subject.unwrap_or(from).into(),
        title: Said::new(title, carries),
        options: options.to_vec(),
        created: now,
        from: from.into(),
        state: State::Open,
        answer: None,
        posted: Vec::new(),
        carries,
        reminded: None,
        person_only,
        decides: None,
    });
    Ok(id)
}

/// The issue `spec` (`<case>/<issue>` of `c`'s decisions ledger) as a question would decide
/// it: the decision that stands on it now is the one the answer replaces.
pub fn decides(root: &Path, c: &CompartmentId, spec: &str) -> Result<(Decides, String), String> {
    let (case, issue) = spec.split_once('/').ok_or(format!("decides {spec:?}: <case>/<issue>, as cpt decisions lists them"))?;
    let issues = crate::ledger::issues(root, c, Some(case), crate::ledger::View::default())?;
    let i = issues.into_iter().find(|i| i.issue == issue).ok_or(format!("no issue {issue} in case {case} of '{c}': raise it first (raise_issue)"))?;
    if i.state == "withdrawn" {
        return Err(format!("{case}/{issue} was withdrawn: only the person reopens it"));
    }
    let d = Decides { case: case.into(), issue: issue.into(), replaces: i.current.map(|x| x.event), recorded: None, not_decided: None };
    Ok((d, i.title))
}

/// Put a session's question whose answer decides `d`: the person's only (no rule and no
/// channel answers it), and its title starts with what the answer will do, so wherever it is
/// shown (the queue, a channel, the console, the terminal) the person sees it first.
#[allow(clippy::too_many_arguments)]
pub fn put_decides(
    root: &Path,
    state: &Path,
    c: &CompartmentId,
    question: &str,
    options: &[String],
    from: &str,
    carries: bool,
    d: Decides,
    issue_title: &str,
    now: i64,
) -> Result<String, crate::CptError> {
    let tree = Some(crate::store::tree_identity(root)?);
    let title = format!("{}\n{question}", d.notice(&clip(issue_title, 200)));
    locked(state, |s| {
        let id = put_locked(s, tree, c, Kind::Answer, &title, options, from, carries, true, now, None, false)?;
        // In the same lock as the question: it is never seen without what it decides.
        if let Some(q) = s.questions.iter_mut().find(|q| q.id == id) {
            q.decides = Some(d);
        }
        Ok(id)
    })
}

/// Record the person's answer `text` to `q` as the decision it decides. Only the person, at
/// the terminal, decides; and only over the decision they were shown. Otherwise the answer is
/// kept and decides nothing: the reason is what the asker is told.
#[allow(clippy::too_many_arguments)]
fn record_decision(root: &Path, config: &Path, q: &Question, d: &Decides, text: &str, by: &str, via: &str, now: i64) -> Result<String, String> {
    if via != "terminal" || !Actor::parse(by).speaks_for_operator() {
        return Err(format!("only the person decides it, at the terminal; this answer came from {by} via {via}"));
    }
    let (now_d, _) = decides(root, &q.compartment, &format!("{}/{}", d.case, d.issue))?;
    if now_d.replaces != d.replaces {
        let (was, is) = (d.replaces.as_deref().unwrap_or("none"), now_d.replaces.as_deref().unwrap_or("none"));
        return Err(format!("the decision that stands changed since it was asked (from {was} to {is}): ask again"));
    }
    let c = crate::intake::compartments(root)?.into_iter().find(|x| x.id == q.compartment).ok_or("the compartment is not active")?;
    let place = work::Place { compartment: c.id.clone(), dir: c.dir, root: root.to_path_buf() };
    let pol = crate::ledger::policy(Some(config), &c.id)?;
    let decision = crate::ledger::Decide {
        value: crate::ledger::value(text)?,
        options: (!q.options.is_empty()).then(|| json!(q.options)),
        decided_by: crate::ledger::Actor::parse(by, None)?,
        decided_at: crate::clock::rfc3339(now),
        via: None,
        evidence: Vec::new(),
        supersedes: d.replaces.clone(),
        change: d.replaces.as_ref().map(|_| "change".to_owned()),
        reason: Some(format!("the person's answer to question {} (cpt queue)", q.id)),
    };
    Ok(crate::ledger::decide(&place, &pol, &d.case, &d.issue, decision, by)?.0)
}

pub fn get(state: &Path, id: &str) -> Result<Question, crate::CptError> {
    load(state)?.questions.into_iter().find(|q| q.id == id).ok_or_else(|| crate::CptError::not_found(format!("no question {id}")))
}

/// Every question (open ones first when listed).
pub fn all(state: &Path) -> Result<Vec<Question>, String> {
    Ok(load(state)?.questions)
}

/// The answer to `q` as its asker reads it: the word and the note, and, for a question that
/// decides an issue, whether it was recorded as the decision. `None` until there is an answer
/// to tell: a deciding question's answer is saved before the ledger is written and what came
/// of it after, so between the two it is held back (told then, it would be told without the
/// outcome, and not again).
/// It carries what its question carries.
pub fn answer_text(q: &Question) -> Option<Said> {
    let a = q.answer.as_ref()?;
    let outcome = match &q.decides {
        Some(d) => format!(" ({})", d.outcome()?),
        None => String::new(),
    };
    let word = if a.word.is_empty() { String::new() } else { format!("{} ", a.word) };
    // Trimmed before the outcome is added, as it was told before.
    Some(a.note.framed(&word, "").framed("", &outcome))
}

/// Question `q` as the person's terminal shows it (`cpt queue`): all of it, whatever it
/// carries.
pub fn at_terminal(q: &Question) -> Value {
    json!(q.at_terminal(Terminal::person()))
}

/// Classify the recorded route, never the reply text or a claimed identity.
/// Display only. This is not evidence of a grant or of a person's identity.
pub fn answer_source(a: &Answer) -> &'static str {
    let by = Actor::parse(&a.by);
    if matches!(by, Actor::Rule(_)) && a.via.starts_with("rule:") {
        "agent"
    } else if by.speaks_for_operator() && a.via == "terminal" {
        "operator"
    } else if by.speaks_for_operator() && a.via.contains('/') {
        "channel"
    } else if a.via.starts_with("ext:") {
        "extension"
    } else {
        "unknown"
    }
}

/// Shared by the MCP inbox and Work history. Never match a run across compartments.
pub(crate) fn session_questions(tree: &str, state: &Path, compartment: &CompartmentId, include: impl Fn(&str) -> bool) -> Result<Vec<Question>, String> {
    Ok(all(state)?
        .into_iter()
        .filter(|q| q.in_tree(tree) && &q.compartment == compartment && q.kind == Kind::Answer && q.from.strip_prefix("run:").is_some_and(&include))
        .collect())
}

pub(crate) fn of_run(tree: &str, state: &Path, compartment: &CompartmentId, run: &str) -> Result<Vec<Question>, String> {
    session_questions(tree, state, compartment, |id| id == run)
}

/// Answer question `id` with `word` (and a note): do what the answer means. `by` and `via`
/// say who answered and where; the caller has checked that they may.
#[allow(clippy::too_many_arguments)]
pub fn answer(root: &Path, state: &Path, config: &Path, id: &str, word: &str, note: &str, by: &str, via: &str, now: i64) -> Result<Value, crate::CptError> {
    answer_until(root, state, config, id, word, note, by, via, now, None)
}

/// [`answer`]; `until`: what an applied change of a label adds is given until that unix second
/// only ([`crate::frame::lent`]). Any other question or word takes none.
#[allow(clippy::too_many_arguments)]
pub fn answer_until(
    root: &Path,
    state: &Path,
    config: &Path,
    id: &str,
    word: &str,
    note: &str,
    by: &str,
    via: &str,
    now: i64,
    until: Option<i64>,
) -> Result<Value, crate::CptError> {
    let tree = crate::store::tree_identity(root)?;
    // The person's (or a rule's) own words as given here; kept as carried when the question is.
    let mut given = (String::new(), String::new());
    // Taken under the lock before anything is done: a reply on a channel and the person at
    // the terminal at once do it once.
    let again = crate::proposal::replaces(root, state)?;
    let q = locked(state, |s| {
        let at = s.questions.iter().position(|q| q.id == id && q.in_tree(&tree));
        let at = at.ok_or_else(|| crate::CptError::not_found(format!("no question {id} in this tree; refresh cpt queue")))?;
        let old = &s.questions[at];
        let newer = |q: &&Question| {
            q.in_tree(&tree) && q.state == State::Open && q.kind == Kind::Decide && again.get(&q.subject).is_some_and(|r| r.contains(&old.subject))
        };
        if let (State::Closed, Some(next)) = (old.state, s.questions.iter().find(newer)) {
            return Err(
                format!("{id} is closed: the label changed, and the same change is asked as {} now (read it in cpt queue, and answer that)", next.id).into()
            );
        }
        let q = &mut s.questions[at];
        given = answer_gate(q, word, note, via)?;
        if until.is_some() && !(q.kind == Kind::Decide && q.subject.starts_with("proposal:")) {
            return Err(crate::CptError::usage("days is for a proposed change of a label"));
        }
        q.state = State::Answered;
        q.answer = Some(Answer { word: given.0.clone(), note: Said::new(given.1.clone(), q.carries), by: by.into(), via: via.into(), at: now });
        Ok(q.clone())
    })?;
    let (word, note) = given;
    let done = match q.kind {
        Kind::Inform => Ok(json!({ "seen": true })),
        Kind::Answer => Ok(json!({ "answer": if word.is_empty() { note } else { format!("{word} {note}").trim().to_owned() } })),
        Kind::Decide => decide(root, state, config, &q, &word, &note, by, now, until),
    };
    let mut done = match done {
        Ok(d) => d,
        Err(e) => {
            // Not done: the question waits again.
            locked(state, |s| {
                // Sync may already have reissued the pending decision while
                // its first claimant was outside the lock. Keep the newer id.
                if let Some(i) = s.questions.iter().position(|x| x.id == id && x.in_tree(&tree)) {
                    let replaced = s.questions[i + 1..]
                        .iter()
                        .any(|next| next.in_tree(&tree) && next.kind == Kind::Decide && next.compartment == q.compartment && next.subject == q.subject);
                    let x = &mut s.questions[i];
                    x.state = if replaced { State::Closed } else { State::Open };
                    x.answer = None;
                }
                Ok(())
            })?;
            return Err(e);
        }
    };
    // The answer stands either way; whether it decided its issue is what the asker is told.
    let mut decided = None;
    if let (Kind::Answer, Some(d)) = (q.kind, &q.decides) {
        let mut d = d.clone();
        match record_decision(root, config, &q, &d, done["answer"].as_str().unwrap_or_default(), by, via, now) {
            Ok(e) => d.recorded = Some(e),
            Err(why) => d.not_decided = Some(why),
        }
        done["decision"] = json!(d.outcome());
        decided = d.recorded.clone();
        locked(state, |s| {
            if let Some(x) = s.questions.iter_mut().find(|x| x.id == id) {
                x.decides = Some(d);
            }
            Ok(())
        })?;
    }
    let mut row = json!({ "tool": "cpt queue", "access": "queue", "allowed": true, "event": "answered", "question": id, "compartment": q.compartment,
                          "decision": q.decision, "subject": q.subject, "word": word, "by": by, "via": via });
    if let Some(e) = decided {
        row["decided"] = json!(e);
    }
    crate::audit::append(root, &row)?;
    // Only the operator's own word says whether a rule in the shadow chose as they do: a
    // surface may be the extension that asked. The answer stands if it cannot be kept.
    if q.kind == Kind::Answer && q.requires_choice() && Actor::parse(by).speaks_for_operator() {
        if let Err(e) = crate::autonomy::person_decided(state, &["answer"], id, &word, by) {
            crate::diag::note("queue", format!("{id}: whether a rule in the shadow chose the same is not recorded: {e}"));
        }
    }
    Ok(json!({ "question": id, "word": word, "by": by, "via": via, "done": done }))
}

/// Whether `q` takes this answer from `via`, and the word and note it records.
fn answer_gate(q: &Question, word: &str, note: &str, via: &str) -> Result<(String, String), crate::CptError> {
    use cpt_services::queue::Refused;
    q.answer_gate(word, note, via).map_err(|r| {
        let message = r.message(q);
        match r {
            Refused::Closed(_) => crate::CptError::from(message),
            Refused::Hidden | Refused::PersonOnly => crate::CptError::refused(message),
            Refused::NotAnOption => crate::CptError::usage(message),
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn decide(
    root: &Path,
    state: &Path,
    config: &Path,
    q: &Question,
    word: &str,
    note: &str,
    by: &str,
    now: i64,
    until: Option<i64>,
) -> Result<Value, crate::CptError> {
    let mut parts = q.subject.splitn(3, ':');
    let (kind, rest) = (parts.next().unwrap_or_default(), q.subject.split_once(':').map(|x| x.1).unwrap_or_default());
    let scan = crate::run::CompartmentScan::scan(root)?;
    let compartments = crate::intake::compartments_from_scan(&scan);
    if kind != "work"
        && !waiting(root, state, &compartments, &scan)?.iter().any(|(c, d, s, _, _, carries, hash)| {
            c == &q.compartment && d == &q.decision && s == &q.subject && *carries == q.carries && Some(hash) == q.target_sha256.as_ref()
        })
    {
        return Err("decision target changed; refresh cpt queue".into());
    }
    match kind {
        "work" => {
            let (_, c, wid) = (parts.next(), q.compartment.clone(), parts.next().ok_or("bad subject")?);
            let found = compartments.iter().find(|x| x.id == c).ok_or("not active")?;
            let current = crate::intake::active_here(root, &found.dir, &found.id)?;
            let place = work::place(Some(&c), &current.dir)?;
            let lock = work::lock_acceptance(&place, wid)?;
            let w = work::show(&place, wid)?;
            if w.status != WorkStatus::Delivered || q.target_sha256.as_ref() != Some(&work_version(&w)?) {
                return Err("delivery changed; refresh cpt queue and review the new delivery".into());
            }
            let open = w.pending_review().next().is_some();
            if word == "accept" && open {
                return Err(format!("work {wid} has a check to run or a question to answer: review it at the terminal (cpt work review {wid})").into());
            }
            let v = match word {
                "accept" => Verdict::Accept,
                "rework" => Verdict::Rework,
                _ => Verdict::Reject,
            };
            let out = work::verdict_locked(&place, wid, v, note, by, &lock)?;
            crate::autonomy::person_decided(state, &["accept", "rework"], &format!("{c}:{wid}"), word, by)?;
            Ok(json!({ "work": wid, "verdict": word, "accepted_into": out }))
        }
        "send" => {
            let eid = rest.rsplit(':').next().unwrap_or_default();
            let (_, e) = channel::load_envelope(root, &q.compartment, eid)?;
            let subject = format!("{}:{eid}", q.compartment);
            if word == "withdraw" {
                channel::withdraw(root, state, &q.compartment, eid, by, now)?;
                crate::autonomy::person_decided(state, &["send"], &subject, "withdraw", by)?;
                return Ok(json!({ "envelope": eid, "withdrawn": true }));
            }
            let posted = channel::deliver(root, state, config, &e, by, now)?;
            crate::autonomy::person_decided(state, &["send"], &subject, "send", by)?;
            Ok(json!({ "envelope": eid, "posted": posted }))
        }
        "act" => {
            let aid = rest.rsplit(':').next().unwrap_or_default();
            let subject = format!("{}:{aid}", q.compartment);
            if word == "withdraw" {
                crate::act::withdraw(root, state, &q.compartment, aid, by, now)?;
                crate::autonomy::person_decided(state, &["act"], &subject, "withdraw", by)?;
                return Ok(json!({ "act": aid, "withdrawn": true }));
            }
            // Rules answer sessions' questions only, so a decision's answer is the person's own, who
            // goes on: at the terminal, or on a channel a poll read once it was checked itself.
            let accepted = crate::ext::require(Some(root), config, state, true)?;
            // One its matter left behind is closed: there is nothing left to decide.
            let e = crate::act::load(root, &q.compartment, aid)?;
            if let Some(why) = crate::act::close_if_left(root, state, &e, now)? {
                return Err(crate::CptError::refused(format!("action {aid} is not made: {why} (it is closed)")));
            }
            crate::autonomy::person_decided(state, &["act"], &subject, e.effect.word(), by)?;
            let answer = crate::act::deliver(root, config, state, &q.compartment, aid, by, now, &accepted);
            Ok(json!({ "act": aid, "outcome": crate::act::outcome_of(&answer), "error": answer.as_ref().err() }))
        }
        "filter" => {
            let sha = rest.rsplit(':').next().unwrap_or_default();
            if word == "keep" {
                crate::filter::keep(root, state, &q.compartment, sha, by)?;
                return Ok(json!({ "sha256": sha, "passed": false }));
            }
            let reason = if note.is_empty() { "let through from the queue" } else { note };
            let n = crate::filter::pass(root, state, &q.compartment, sha, by, reason)?;
            Ok(json!({ "sha256": sha, "passed": n }))
        }
        "promote" => {
            let note = rest.split_once(':').map(|x| x.1).unwrap_or_default();
            if word == "keep" {
                crate::knowledge::keep(root, state, &q.compartment, note)?;
                return Ok(json!({ "note": note, "promoted": false }));
            }
            crate::knowledge::promote(root, state, config, &q.compartment, note, None, by)
        }
        "agenda" => {
            let pid = rest.rsplit(':').next().unwrap_or_default();
            if word == "decline" {
                let p = crate::agenda_in::decline(root, state, pid, (!note.is_empty()).then_some(note), by)?;
                return Ok(json!({ "proposal": pid, "state": p.state }));
            }
            let i = crate::agenda_in::accept(root, state, pid, &crate::agenda::Spec::default(), by)?;
            Ok(json!({ "proposal": pid, "entry": i.id }))
        }
        "proposal" => {
            let c = crate::connect::Connections::load(config)?;
            Ok(crate::proposal::decide_until(root, state, config, rest, word, by, &|n| c.kind(n).is_some(), until)?)
        }
        "dispatch" => {
            let d = if word == "keep" { crate::classify::Decide::Keep } else { crate::classify::Decide::To(CompartmentId::new(word)?) };
            crate::classify::decide(root, state, rest, d, by)
        }
        "scout" => {
            let (c, id) = rest.split_once(':').ok_or("bad subject")?;
            let d = if word == "take" { crate::scout::Decide::Take } else { crate::scout::Decide::Drop };
            Ok(crate::scout::decide(root, state, &CompartmentId::new(c)?, id, d, by)?)
        }
        _ => Err(format!("{}: cpt does not know how to answer this", q.subject).into()),
    }
}

/// Use the same restrictions for instructions and for the actual reply.
pub fn answers_here(root: &Path, state: &Path, config: &Path, policy: &crate::autonomy::Policy, q: &Question, name: &str) -> bool {
    crate::autonomy::accepted::answers_via(state, policy, &format!("{}/{name}", q.compartment), q)
        && (q.kind != Kind::Answer || !q.requires_choice() || crate::dialog::accepted_question(root, state, config, q).is_some())
}

/// Post every open question on its compartment's channels that take questions, once each.
pub fn post(root: &Path, state: &Path, config: &Path, policy: &crate::autonomy::Policy) -> Result<Vec<Value>, String> {
    let compartments = crate::intake::compartments(root)?;
    post_in(root, state, config, policy, &compartments)
}

/// [`post`], using compartments the caller already found. A channel is read again before
/// anything is posted on it.
pub fn post_in(
    root: &Path,
    state: &Path,
    config: &Path,
    policy: &crate::autonomy::Policy,
    compartments: &[crate::intake::Compartment],
) -> Result<Vec<Value>, String> {
    let mut done = Vec::new();
    let tree = crate::store::tree_identity(root)?;
    let open: Vec<Question> = load(state)?.questions.into_iter().filter(|q| q.state == State::Open && q.in_tree(&tree)).collect();
    // The place a question is posted to comes from the label: read it again, close to the
    // post, rather than trusting the shared listing minutes later.
    let current = crate::intake::active_now(root, compartments);
    let shared = channel::contested(&current);
    for q in open {
        let Some(co) = current.iter().find(|c| c.id == q.compartment) else { continue };
        if q.decision == "send" {
            let id = q.subject.rsplit(':').next().unwrap_or_default();
            let Ok((_, envelope)) = channel::load_envelope_in(&co.dir, &q.compartment, id) else { continue };
            if envelope.exact_review
                || channel::channel_of_in(root, compartments, &q.compartment, &envelope.channel).map(|(_, ch)| ch.exact_review).unwrap_or(true)
            {
                continue;
            }
        }
        for (name, ch) in &co.label.channel {
            let Some(place) = &ch.questions else { continue };
            if shared.contains(&channel::place_key(ch, place)) {
                continue;
            }
            if q.posted.iter().any(|p| &p.channel == name) {
                continue;
            }
            match channel::say_in(
                root,
                config,
                &q.compartment,
                name,
                place,
                None,
                &q.channel_text(answers_here(root, state, config, policy, &q, name)),
                &q.id,
                compartments,
            ) {
                Ok(posted) => {
                    locked(state, |s| {
                        if let Some(x) = s.questions.iter_mut().find(|x| x.id == q.id) {
                            x.posted.push(Posted { channel: name.clone(), place: place.clone(), id: posted.clone(), read: None });
                            if x.kind == Kind::Inform {
                                x.state = State::Closed;
                            }
                        }
                        Ok(())
                    })?;
                    done.push(json!({ "question": q.id, "channel": format!("{}/{name}", q.compartment), "posted": posted }));
                }
                Err(e) => done.push(json!({ "question": q.id, "channel": format!("{}/{name}", q.compartment), "error": e })),
            }
        }
    }
    Ok(done)
}

/// The open questions posted on channel `name` of `c`: (id, place, posted id, last read).
/// A question posted on a channel: (question, place, posted id, last reply read).
pub type PostedOpen = (String, String, String, Option<String>);

pub fn posted_open(root: &Path, state: &Path, c: &CompartmentId, name: &str) -> Result<Vec<PostedOpen>, String> {
    let tree = crate::store::tree_identity(root)?;
    Ok(load(state)?
        .questions
        .into_iter()
        .filter(|q| q.state == State::Open && &q.compartment == c && q.in_tree(&tree))
        .flat_map(|q| q.posted.into_iter().filter(|p| p.channel == name).map(move |p| (q.id.clone(), p.place, p.id, p.read)))
        .collect())
}

pub fn mark_read(state: &Path, id: &str, channel: &str, msg: &str) -> Result<(), crate::CptError> {
    locked(state, |s| {
        if let Some(p) = s.questions.iter_mut().find(|q| q.id == id).and_then(|q| q.posted.iter_mut().find(|p| p.channel == channel)) {
            p.read = Some(msg.into());
        }
        Ok(())
    })
}

/// Say again, in its threads, what has waited past `r.after_secs` (and then every
/// `r.every_secs`). A question nobody posted waits in `cpt queue` only.
pub fn remind(root: &Path, state: &Path, config: &Path, policy: &crate::autonomy::Policy, now: i64) -> Result<Vec<Value>, String> {
    if policy.remind.after_secs == 0 {
        return Ok(Vec::new());
    }
    let compartments = crate::intake::compartments(root)?;
    remind_in(root, state, config, policy, now, &compartments)
}

/// [`remind`], using compartments the caller already found.
pub fn remind_in(
    root: &Path,
    state: &Path,
    config: &Path,
    policy: &crate::autonomy::Policy,
    now: i64,
    compartments: &[crate::intake::Compartment],
) -> Result<Vec<Value>, String> {
    let mut done = Vec::new();
    let r = policy.remind;
    if r.after_secs == 0 {
        return Ok(done);
    }
    let tree = crate::store::tree_identity(root)?;
    let due: Vec<Question> = load(state)?
        .questions
        .into_iter()
        .filter(|q| {
            q.state == State::Open
                && q.in_tree(&tree)
                && !q.posted.is_empty()
                && now - q.created >= r.after_secs
                && q.reminded.is_none_or(|t| now - t >= r.every_secs)
        })
        .collect();
    for q in due {
        let hours = (now - q.created) / 3600;
        for p in &q.posted {
            let hint = if answers_here(root, state, config, policy, &q, &p.channel) {
                "Reply here, or at the terminal: cpt queue".to_owned()
            } else {
                q.reply_hint(false)
            };
            let text = format!("[cpt {}] still waits ({hours} h). {hint}", q.id);
            match channel::say_in(root, config, &q.compartment, &p.channel, &p.place, Some(&p.id), &text, &q.id, compartments) {
                Ok(_) => done.push(json!({ "question": q.id, "channel": format!("{}/{}", q.compartment, p.channel), "waited_hours": hours })),
                Err(e) => done.push(json!({ "question": q.id, "channel": format!("{}/{}", q.compartment, p.channel), "error": e })),
            }
        }
        locked(state, |s| {
            if let Some(x) = s.questions.iter_mut().find(|x| x.id == q.id) {
                x.reminded = Some(now);
            }
            Ok(())
        })?;
    }
    Ok(done)
}

/// Tell the person, once, what stopped on its own: a compartment held (by a breaker, a
/// program, anyone). An `inform` in the compartment's queue, posted on its channels.
pub fn inform_holds(root: &Path, state: &Path, now: i64) -> Result<Vec<String>, String> {
    let compartments = crate::intake::compartments(root)?;
    inform_holds_in(root, state, now, &compartments)
}

/// [`inform_holds`], using compartments the caller already found.
pub fn inform_holds_in(root: &Path, state: &Path, now: i64, compartments: &[crate::intake::Compartment]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for h in crate::autonomy::holds(state)? {
        let Some(found) = h.scope.strip_prefix("compartment:").and_then(|c| compartments.iter().find(|x| x.id.as_str() == c)) else { continue };
        let Ok(c) = crate::intake::active_here(root, &found.dir, &found.id) else { continue };
        let subject = hold_subject(&h);
        let title = format!("{} is held by {}: {} (cpt unhold {} at the terminal)", c.id, h.by, h.reason, h.scope);
        out.extend(inform_once(root, state, &c.id, &subject, &title, now)?);
    }
    Ok(out)
}

/// Tell the person of `subject`, once: an `inform` in the compartment's queue, unless one
/// about that subject was put before. Its id when it was put now.
pub fn inform_once(root: &Path, state: &Path, c: &CompartmentId, subject: &str, title: &str, now: i64) -> Result<Option<String>, String> {
    let tree = crate::store::tree_identity(root)?;
    if load(state)?.questions.iter().any(|q| q.in_tree(&tree) && q.subject == subject) {
        return Ok(None);
    }
    Ok(Some(put(root, state, c, Kind::Inform, title, &[], subject, false, now)?))
}

/// Conditions shared by queue previews, MCP and actual dispatch. Cache only
/// inputs used to select candidates. Commit always checks current authority.
pub struct AnswerBatch<'a> {
    root: &'a Path,
    state: &'a Path,
    config: &'a Path,
    pub tree: String,
    pub policy: crate::autonomy::Policy,
    compartments: std::collections::HashMap<CompartmentId, crate::intake::Compartment>,
    registrations: std::collections::HashMap<(String, CompartmentId), Option<String>>,
    legacy: std::collections::BTreeSet<String>,
}

pub struct Plan<'a> {
    pub ready: crate::autonomy::Ready,
    pub compartment: &'a crate::intake::Compartment,
    pub registration: Option<String>,
}

pub fn answer_request<'a>(q: &'a Question, source: Option<&'a str>) -> crate::autonomy::Ask<'a> {
    let what = match (q.reserved(), q.requires_choice()) {
        (true, _) => crate::autonomy::RESERVED,
        (_, true) => crate::autonomy::CHOICE,
        _ => "answer",
    };
    crate::autonomy::Ask { decision: "answer", source, compartment: q.compartment.as_str(), subject: &q.id, what, ..Default::default() }
}

impl<'a> AnswerBatch<'a> {
    pub fn load(root: &'a Path, state: &'a Path, config: &'a Path) -> Result<Self, String> {
        let compartments = crate::intake::compartments(root)?;
        Self::load_in(root, state, config, &compartments)
    }

    /// [`AnswerBatch::load`], using compartments the caller already found. As before, the
    /// batch is only a planning snapshot: launching and recording an answer re-check the
    /// current queue, key and compartment state.
    pub fn load_in(root: &'a Path, state: &'a Path, config: &'a Path, compartments: &[crate::intake::Compartment]) -> Result<Self, String> {
        let legacy = match fs::read(state.join("autonomy/answers-tried.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("cannot read answers-tried.json: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
            Err(e) => return Err(e.to_string()),
        };
        Ok(Self {
            root,
            state,
            config,
            tree: crate::store::tree_identity(root)?,
            policy: crate::autonomy::load(config)?,
            compartments: compartments
                .iter()
                .map(|c| (c.id.clone(), crate::intake::Compartment { id: c.id.clone(), dir: c.dir.clone(), label: c.label.clone() }))
                .collect(),
            registrations: Default::default(),
            legacy,
        })
    }

    pub fn plan(&mut self, q: &Question, now: i64) -> Result<Plan<'_>, (&'static str, bool)> {
        use crate::autonomy::{Considered, Mode};
        if !q.in_tree(&self.tree) || q.state != State::Open {
            return Err(("not_open_here", false));
        }
        if q.kind != Kind::Answer {
            return Err(("not_answer", false));
        }
        if q.carries {
            return Err(("cross_compartment", false));
        }
        if q.reply_scope() == cpt_services::queue::ReplyScope::PersonOnly && !q.reserved() {
            return Err(("person_only", false));
        }
        if !q.answer_candidate() {
            return Err(("human_choice", false));
        }
        if self.legacy.contains(&q.id) || q.answer_attempt.is_some() {
            return Err(("already_tried", false));
        }
        let source = q.from.starts_with("ext:").then(|| format!("{}/{}", q.compartment, q.from));
        let ready = match crate::autonomy::consider(self.state, &self.policy, &answer_request(q, source.as_deref()), now).map_err(|_| ("policy_error", true))? {
            // No rule names reserved questions, or choices: it is the person's.
            Considered::Person(why) if q.reserved() && why == "no rule delegates it" => return Err(("person_only", false)),
            Considered::Person(why) if q.requires_choice() && why == "no rule delegates it" => return Err(("human_choice", false)),
            Considered::Person(why) => return Err((if why == "no rule delegates it" { "no_matching_rule" } else { "policy_blocked" }, true)),
            Considered::Rule(r) => r,
        };
        let c = self.compartments.get(&q.compartment).ok_or(("compartment_unavailable", true))?;
        let registration = if let Some(ext) = q.from.strip_prefix("ext:") {
            let value = self
                .registrations
                .entry((ext.to_owned(), q.compartment.clone()))
                .or_insert_with(|| crate::dialog::registration(self.root, self.state, self.config, q));
            Some(value.clone().ok_or(("registration_unavailable", true))?)
        } else {
            None
        };
        // A choice's keys are asked in the shadow too: what they chose is what is compared.
        if ready.mode == Mode::Live || q.requires_choice() {
            for role in &ready.keys {
                let r = c.label.role(role).map_err(|_| ("role_not_found", true))?;
                if r.shell != Some(false) || r.write.as_ref().is_none_or(|w| !w.is_empty()) {
                    return Err(("role_must_only_read", true));
                }
            }
        }
        Ok(Plan { ready, compartment: c, registration })
    }
}

/// A single attempt per question across watchers. Check the latest row under the
/// queue lock. Only a confirmed failure before launch may clear a claim.
pub fn attempt(state: &Path, q: &Question, from: Option<&str>, to: Option<&str>) -> Result<bool, crate::CptError> {
    locked(state, |store| {
        let Some(current) = store.questions.iter_mut().find(|x| x.id == q.id) else { return Ok(false) };
        if !current.answer_candidate()
            || current.answer_attempt.as_deref() != from
            || current.tree != q.tree
            || current.subject != q.subject
            || current.compartment != q.compartment
            || current.title != q.title
            || current.options != q.options
            || current.from != q.from
        {
            return Ok(false);
        }
        current.answer_attempt = to.map(str::to_owned);
        Ok(true)
    })
}

pub fn automation(batch: Option<&mut AnswerBatch<'_>>, q: &Question, now: i64) -> Value {
    if q.kind != Kind::Answer {
        return Value::Null;
    }
    let result = match batch {
        Some(b) => b.plan(q, now).map(|p| p.ready.mode),
        None => Err(("policy_unavailable", true)),
    };
    let (eligible, reason, retryable) = match result {
        Ok(crate::autonomy::Mode::Live) => (true, "eligible", true),
        Ok(_) => (false, "shadow", false),
        Err((why, retry)) => (false, if why == "already_tried" { q.answer_attempt.as_deref().unwrap_or(why) } else { why }, retry),
    };
    json!({"eligible":eligible,"reason":reason,"retryable":retryable})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Kind as ErrorKind;

    fn question(kind: Kind, from: &str, options: &[&str]) -> Question {
        Question {
            tree: None,
            target_sha256: None,
            answer_attempt: None,
            id: "q-1".into(),
            compartment: CompartmentId::new("b").unwrap(),
            kind,
            decision: "accept".into(),
            subject: "work:b:w1".into(),
            title: Said::Own("t".into()),
            options: options.iter().map(|o| (*o).to_owned()).collect(),
            created: 0,
            from: from.into(),
            state: State::Open,
            answer: None,
            posted: Vec::new(),
            carries: false,
            reminded: None,
            person_only: false,
            decides: None,
        }
    }

    #[test]
    fn an_answer_is_taken_only_while_open_from_where_the_question_allows_and_with_one_of_its_words() {
        let fails = |q: &Question, word: &str, via: &str| answer_gate(q, word, "n", via).map_err(|e| (e.kind, e.message)).unwrap_err();
        let decide = question(Kind::Decide, "cpt", &["accept", "rework"]);
        assert_eq!(answer_gate(&decide, "  ACCEPT ", " looks good", "terminal").unwrap(), ("accept".into(), " looks good".into()));
        assert_eq!(answer_gate(&decide, "rework", "", "b/slack").unwrap(), ("rework".into(), String::new()));
        assert_eq!(fails(&decide, "maybe", "terminal"), (ErrorKind::Usage, "q-1 is answered with one of: accept, rework".into()));
        // A session's question: options are suggestions, the word goes in the note.
        let asked = question(Kind::Answer, "run:r1", &["yes", "no"]);
        assert_eq!(answer_gate(&asked, "Perhaps", "later ", "terminal").unwrap(), (String::new(), "Perhaps later".into()));
        assert_eq!(answer_gate(&asked, "", " as is ", "terminal").unwrap(), (String::new(), " as is ".into()));
        // A dialog's choices are a choice.
        let dialog = question(Kind::Answer, "ext:x", &["a", "b"]);
        assert_eq!(answer_gate(&dialog, "B", "", "terminal").unwrap(), ("b".into(), String::new()));
        assert_eq!(fails(&dialog, "c", "terminal").0, ErrorKind::Usage);
        let inform = question(Kind::Inform, "cpt loop", &[]);
        assert_eq!(answer_gate(&inform, "Seen", "x", "terminal").unwrap(), ("seen".into(), "x".into()));
        let mut closed = decide.clone();
        closed.state = State::Answered;
        assert_eq!(fails(&closed, "accept", "terminal"), (ErrorKind::Error, "q-1 is answered, not open".into()));
        let mut carries = decide.clone();
        carries.carries = true;
        assert_eq!(
            fails(&carries, "accept", "b/slack"),
            (ErrorKind::Refused, "q-1 is about another compartment's information: answer it at the terminal (cpt queue answer q-1 <word>)".into())
        );
        assert!(answer_gate(&carries, "accept", "", "terminal").is_ok());
        let mut person = decide.clone();
        person.person_only = true;
        assert_eq!(
            fails(&person, "accept", "b/slack"),
            (ErrorKind::Refused, "q-1 is the person's to answer: at the terminal (cpt queue answer q-1 <word>)".into())
        );
        assert!(answer_gate(&person, "accept", "", "terminal").is_ok());
    }
}
