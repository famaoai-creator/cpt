//! The person's questions: one queue for everything that waits on the person.
//!
//! A question is one of three kinds:
//! * `decide`: a decision only the person (or a rule) makes: accept a delivered work,
//!   send an envelope, dispatch an item a classifier proposed. These are not stored twice:
//!   [`sync`] reads them from where they live (works, envelopes, proposals) and gives
//!   each a stable id; answering one does what `cpt work review`, `cpt send deliver` or
//!   `cpt intake dispatch` would.
//! * `answer`: a question a session asked the person (the cpt tool `ask_person`).
//! * `inform`: something the person should know; nothing to answer.
//!
//! Questions are answered at the terminal (`cpt queue answer`), or on a channel of the
//! question's own compartment when the person's policy says so for that decision
//! (`[[via]]` in autonomy.toml). A compartment's questions are posted only on that compartment's
//! channels.

use crate::channel;
use crate::label::CompartmentId;
use crate::work::{self, Criterion, Status as WorkStatus, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Decide,
    Answer,
    Inform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Open,
    Answered,
    /// Decided elsewhere, or no longer waiting.
    Closed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Answer {
    pub word: String,
    #[serde(default)]
    pub note: String,
    pub by: String,
    /// `terminal`, or `<compartment>/<channel>`.
    pub via: String,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Posted {
    pub channel: String,
    pub place: String,
    /// The posted message's id: replies in its thread are answers.
    pub id: String,
    /// The last reply read.
    #[serde(default)]
    pub read: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub compartment: CompartmentId,
    pub kind: Kind,
    /// For `decide`: the decision (accept, send, dispatch); `answer` and `inform` otherwise.
    pub decision: String,
    /// What it is about: `work:<c>:<id>`, `send:<c>:<id>`, `dispatch:<item>`, or a run.
    pub subject: String,
    pub title: String,
    #[serde(default)]
    pub options: Vec<String>,
    pub created: i64,
    pub from: String,
    pub state: State,
    #[serde(default)]
    pub answer: Option<Answer>,
    #[serde(default)]
    pub posted: Vec<Posted>,
    /// It holds (or is about) another compartment's information: it is shown, and answered,
    /// at the terminal only; a channel gets only that it waits.
    #[serde(default)]
    pub carries: bool,
    /// When it was last said again because it waits.
    #[serde(default)]
    pub reminded: Option<i64>,
    /// Only the person answers it, at the terminal (an extension asked so: `cpt dialog`).
    /// It may be shown elsewhere; an answer from elsewhere is refused.
    #[serde(default)]
    pub person_only: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    next: u64,
    questions: Vec<Question>,
}

fn path(state: &Path) -> PathBuf {
    state.join("queue").join("queue.json")
}

/// Whether a question of `subject` was put to the person already (answered or not).
pub fn asked(state: &Path, subject: &str) -> Result<bool, String> {
    Ok(load(state)?.questions.iter().any(|q| q.subject == subject))
}

fn load(state: &Path) -> Result<Store, String> {
    let p = path(state);
    match fs::read(&p) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store { next: 1, questions: Vec::new() }),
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
    let l = fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(".lock")).map_err(|e| e.to_string())?;
    l.lock().map_err(|e| format!("cannot lock the questions: {e}"))?;
    let mut s = load(state)?;
    let before = serde_json::to_value(&s).map_err(|e| e.to_string())?;
    let out = f(&mut s)?;
    // Written only when something changed: every round syncs, most change nothing.
    if serde_json::to_value(&s).map_err(|e| e.to_string())? != before {
        save(state, &s)?;
    }
    Ok(out)
}

/// How long an answered or closed question is kept in the queue (the audit log keeps
/// what was answered, by whom, for good).
pub const KEEP_DAYS: i64 = 30;

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Open => "open",
            State::Answered => "answered",
            State::Closed => "closed",
        }
    }
}

fn clip(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > n {
        format!("{}…", one.chars().take(n).collect::<String>())
    } else {
        one
    }
}

/// What waits on the person now, read from where it lives.
/// One decision that waits: (compartment, decision, subject, title, options).
/// One decision that waits: (compartment, decision, subject, title, options, carries).
type Waiting = (CompartmentId, String, String, String, Vec<String>, bool);

fn waiting(root: &Path, state: &Path) -> Result<Vec<Waiting>, String> {
    let mut out = Vec::new();
    for c in crate::intake::compartments(root)? {
        for w in work::load(root, &c.id)?.values().filter(|w| w.status == WorkStatus::Delivered) {
            out.push((
                c.id.clone(),
                "accept".into(),
                format!("work:{}:{}", c.id, w.id),
                format!("work {}: {}", w.id, clip(&w.goal, 160)),
                vec!["accept".into(), "rework".into(), "reject".into()],
                false,
            ));
        }
    }
    for (e, _) in channel::pending(root, state)? {
        if e.exact_review || channel::channel_of(root, &e.compartment, &e.channel).map(|(_, ch)| ch.exact_review).unwrap_or(true) {
            continue;
        }
        // The whole text: the person approves what goes out, not a part of it.
        let carries = channel::refusal(root, &e).map(|r| r.is_some()).unwrap_or(true);
        out.push((
            e.compartment.clone(),
            "send".into(),
            format!("send:{}:{}", e.compartment, e.id),
            format!("send {} on {} to {}{}:\n{}", e.id, e.channel, e.to, e.thread.as_deref().map(|t| format!(" (thread {t})")).unwrap_or_default(), e.text),
            vec!["send".into(), "withdraw".into()],
            carries,
        ));
    }
    // Writes that wait on the person (or a rule): deliver or withdraw. One a filter holds
    // is asked about as the filter's question first.
    let mut held_shas: Vec<(CompartmentId, String)> = Vec::new();
    for (e, _) in crate::act::pending(root, state)? {
        let now = crate::act::filtered_now(state, &e);
        if crate::filter::person_only_any(&now).is_some() {
            held_shas.extend(now.iter().filter(|o| o.effective() >= crate::filter::Verdict::Hold).map(|o| (e.compartment.clone(), o.sha256.clone())));
            continue;
        }
        let carries = e.derived_from.iter().any(|x| x.owner != e.compartment);
        let flags = crate::filter::strongest(&now).1;
        let args = serde_json::to_string(&e.args).unwrap_or_default();
        out.push((
            e.compartment.clone(),
            "act".into(),
            format!("act:{}:{}", e.compartment, e.id),
            format!(
                "write {} ({}) as {}{}{}:\n{}",
                e.id,
                serde_json::to_value(e.effect).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default(),
                e.action(),
                e.matter.as_deref().map(|m| format!(" for matter {m}")).unwrap_or_default(),
                if flags.is_empty() { String::new() } else { format!(" — a filter flagged: {}", flags.join(", ")) },
                clip(&args, 600)
            ),
            vec!["deliver".into(), "withdraw".into()],
            carries,
        ));
    }
    for (e, _) in channel::pending(root, state)? {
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
    for c in crate::intake::compartments(root)? {
        let shas: Vec<String> = held_shas.iter().filter(|(x, _)| x == &c.id).map(|(_, s)| s.clone()).collect();
        for o in crate::filter::held(state, &c.id, &["intake"], &shas) {
            let found: Vec<String> =
                o.findings.iter().filter(|f| f.verdict >= crate::filter::Verdict::Hold).map(|f| format!("{} ({}): {}", f.kind, f.filter, f.note)).collect();
            out.push((
                c.id.clone(),
                "filter".into(),
                format!("filter:{}:{}", c.id, o.sha256),
                format!(
                    "a filter holds content at {} ({}): {}. pass lets it through; keep leaves it held. cpt filter list --compartment {} shows it",
                    o.stage,
                    &o.sha256[..12],
                    found.join("; "),
                    c.id
                ),
                vec!["pass".into(), "keep".into()],
                false,
            ));
        }
    }
    for k in crate::knowledge::proposals(state)? {
        out.push((
            k.compartment.clone(),
            "promote".into(),
            format!("promote:{}:{}", k.compartment, k.note),
            format!("make {}/knowledge/{} common (every compartment reads it): {} — proposed by {}", k.compartment, k.note, k.why, k.by),
            vec!["promote".into(), "keep".into()],
            false,
        ));
    }
    // Changes to a label or to the policy that an agent or a program proposed.
    let config = crate::secrets::config_dir_from_env().unwrap_or_default();
    for p in crate::proposal::waiting(state)? {
        let Ok(c) = CompartmentId::new(&p.compartment) else { continue };
        out.push((
            c,
            p.what_word().into(),
            format!("proposal:{}", p.id),
            crate::proposal::title(root, &config, &p),
            vec!["apply".into(), "reject".into()],
            false,
        ));
    }
    let compartments: Vec<CompartmentId> = crate::intake::compartments(root)?.into_iter().map(|c| c.id).collect();
    for p in crate::agenda_in::waiting(state, &compartments)? {
        let Ok(c) = CompartmentId::new(&p.compartment) else { continue };
        let what = match p.action {
            crate::agenda_in::Action::Add => "add to",
            crate::agenda_in::Action::Change => "change on",
            crate::agenda_in::Action::Cancel => "cancel on",
        };
        let when = match &p.end {
            Some(e) => format!("{} – {e}", p.start),
            None => p.start.clone(),
        };
        out.push((
            c.clone(),
            "agenda".into(),
            format!("agenda:{c}:{}", p.id),
            format!("{what} {c}'s agenda (from {}): {} — {when}", p.source, p.title),
            vec!["accept".into(), "decline".into()],
            false,
        ));
    }
    for p in crate::classify::proposals(root, state)? {
        if p["state"] != "proposed" {
            continue;
        }
        let item = p["item"].as_str().unwrap_or_default().to_owned();
        let Some(c) = item.split('/').next().and_then(|c| CompartmentId::new(c).ok()) else { continue };
        let mut options: Vec<String> = p["may_go_to"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        options.push("keep".into());
        out.push((
            c,
            "dispatch".into(),
            format!("dispatch:{item}"),
            format!(
                "item {item}: proposed for {}{}",
                p["proposed"].as_str().unwrap_or("?"),
                p["triage"].as_str().map(|t| format!(" — {t}")).unwrap_or_default()
            ),
            options,
            false,
        ));
    }
    Ok(out)
}

/// Bring the queue up to date with what waits: a new decision gets a question; a decision
/// made elsewhere (a person at `cpt work review`, a rule) closes its question.
pub fn sync(root: &Path, state: &Path, now: i64) -> Result<Vec<Question>, crate::CptError> {
    let w = waiting(root, state)?;
    let waits: std::collections::HashSet<String> = w.iter().map(|x| x.2.clone()).collect();
    let keep: std::collections::HashMap<CompartmentId, i64> =
        crate::intake::compartments(root)?.into_iter().map(|c| (c.id, crate::keep::queue_secs(&c.label))).collect();
    locked(state, |s| {
        for q in s.questions.iter_mut().filter(|q| q.state == State::Open && q.kind == Kind::Decide) {
            if let Some(x) = w.iter().find(|x| x.2 == q.subject) {
                q.carries = x.5;
            }
            if !waits.contains(&q.subject) {
                q.state = State::Closed;
                q.answer.get_or_insert(Answer { word: String::new(), note: "decided elsewhere".into(), by: String::new(), via: String::new(), at: now });
            }
        }
        // What is done is kept a while, then left to the audit log.
        s.questions.retain(|q| {
            let limit = keep.get(&q.compartment).copied().unwrap_or(KEEP_DAYS * 86_400);
            q.state == State::Open || now - q.answer.as_ref().map(|a| a.at).unwrap_or(q.created) < limit
        });
        let mut open: std::collections::HashSet<String> = s.questions.iter().filter(|q| q.state == State::Open).map(|q| q.subject.clone()).collect();
        for (c, decision, subject, title, options, carries) in w {
            if !open.insert(subject.clone()) {
                continue;
            }
            let id = format!("q{}", s.next.max(1));
            s.next = s.next.max(1) + 1;
            // Letting held content through is the person's, at the terminal.
            // An extension grant too: applied at the terminal, never on a channel.
            let person_only = decision == "filter" || decision == "ext";
            s.questions.push(Question {
                id,
                compartment: c,
                kind: Kind::Decide,
                decision,
                subject,
                title,
                options,
                created: now,
                from: "cpt".into(),
                state: State::Open,
                answer: None,
                posted: Vec::new(),
                carries,
                reminded: None,
                person_only,
            });
        }
        Ok(s.questions.clone())
    })
}

/// Close the open questions about `subject` (a note whose matter is done elsewhere).
pub(crate) fn close_subject(state: &Path, subject: &str, by: &str, now: i64) -> Result<(), crate::CptError> {
    locked(state, |s| {
        for q in s.questions.iter_mut().filter(|q| q.state == State::Open && q.subject == subject) {
            q.state = State::Closed;
            q.answer.get_or_insert(Answer { word: String::new(), note: "done".into(), by: by.into(), via: String::new(), at: now });
        }
        Ok(())
    })
}

/// Put a question of a session (`answer`) or a note (`inform`) to the person.
#[allow(clippy::too_many_arguments)]
pub fn put(
    state: &Path,
    c: &CompartmentId,
    kind: Kind,
    title: &str,
    options: &[String],
    from: &str,
    carries: bool,
    now: i64,
) -> Result<String, crate::CptError> {
    put_with(state, c, kind, title, options, from, carries, false, now)
}

/// [`put`], and whether only the person at the terminal may answer it.
#[allow(clippy::too_many_arguments)]
pub fn put_with(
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
    put_referenced(state, c, kind, title, options, from, carries, person_only, now, None, false)
}

/// [`put_with`] with its subject (`from` when `None`); with `reuse`, a question of the same
/// subject asked before is given back (a retry asks once).
#[allow(clippy::too_many_arguments)]
pub(crate) fn put_referenced(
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
    if kind == Kind::Decide {
        return Err("decisions come from where they wait, not from put".into());
    }
    if title.trim().is_empty() || title.chars().count() > 2000 {
        return Err("a question is 1 to 2000 characters".into());
    }
    locked(state, |s| {
        if let Some(existing) =
            subject.filter(|_| reuse).and_then(|subject| s.questions.iter().find(|q| q.subject == subject && q.from == from && q.compartment == *c))
        {
            if existing.kind != kind
                || existing.title != title
                || existing.options != options
                || existing.carries != carries
                || existing.person_only != person_only
            {
                return Err("dialog reference already belongs to a different request".into());
            }
            return Ok(existing.id.clone());
        }
        let id = format!("q{}", s.next.max(1));
        s.next = s.next.max(1) + 1;
        let decision = if kind == Kind::Answer { "answer" } else { "inform" };
        s.questions.push(Question {
            id: id.clone(),
            compartment: c.clone(),
            kind,
            decision: decision.into(),
            subject: subject.unwrap_or(from).into(),
            title: title.into(),
            options: options.to_vec(),
            created: now,
            from: from.into(),
            state: State::Open,
            answer: None,
            posted: Vec::new(),
            carries,
            reminded: None,
            person_only,
        });
        Ok(id)
    })
}

pub fn get(state: &Path, id: &str) -> Result<Question, crate::CptError> {
    load(state)?.questions.into_iter().find(|q| q.id == id).ok_or_else(|| crate::CptError::not_found(format!("no question {id}")))
}

/// Every question (open ones first when listed).
pub fn all(state: &Path) -> Result<Vec<Question>, String> {
    Ok(load(state)?.questions)
}

/// The questions a run asked, with their answers.
pub fn of_run(state: &Path, run: &str) -> Result<Vec<Question>, String> {
    Ok(load(state)?.questions.into_iter().filter(|q| q.kind == Kind::Answer && q.from == format!("run:{run}")).collect())
}

/// Answer question `id` with `word` (and a note): do what the answer means. `by` and `via`
/// say who answered and where; the caller has checked that they may.
#[allow(clippy::too_many_arguments)]
pub fn answer(root: &Path, state: &Path, config: &Path, id: &str, word: &str, note: &str, by: &str, via: &str, now: i64) -> Result<Value, crate::CptError> {
    let word = word.trim().to_lowercase();
    let given = Answer { word: word.clone(), note: note.into(), by: by.into(), via: via.into(), at: now };
    // Taken under the lock before anything is done: a reply on a channel and the person at
    // the terminal at once do it once.
    let q = locked(state, |s| {
        let q = s.questions.iter_mut().find(|q| q.id == id).ok_or_else(|| crate::CptError::not_found(format!("no question {id}")))?;
        if q.state != State::Open {
            return Err(format!("{id} is {}, not open", q.state.word()).into());
        }
        if q.carries && via != "terminal" {
            return Err(crate::CptError::refused(format!(
                "{id} is about another compartment's information: answer it at the terminal (cpt queue answer {id} <word>)"
            )));
        }
        if q.person_only && via != "terminal" {
            return Err(crate::CptError::refused(format!("{id} is the person's to answer: at the terminal (cpt queue answer {id} <word>)")));
        }
        // A session's question takes any answer; a decision's and an extension's, one of its options.
        let free = q.kind == Kind::Answer && !q.from.starts_with("ext:");
        if !q.options.is_empty() && !q.options.contains(&word) && !free {
            return Err(crate::CptError::usage(format!("{id} is answered with one of: {}", q.options.join(", "))));
        }
        q.state = State::Answered;
        q.answer = Some(given.clone());
        Ok(q.clone())
    })?;
    let done = match q.kind {
        Kind::Inform => Ok(json!({ "seen": true })),
        Kind::Answer => Ok(json!({ "answer": if word.is_empty() { note.to_owned() } else { format!("{word} {note}").trim().to_owned() } })),
        Kind::Decide => decide(root, state, config, &q, &word, note, by, now),
    };
    let done = match done {
        Ok(d) => d,
        Err(e) => {
            // Not done: the question waits again.
            locked(state, |s| {
                if let Some(x) = s.questions.iter_mut().find(|x| x.id == id) {
                    x.state = State::Open;
                    x.answer = None;
                }
                Ok(())
            })?;
            return Err(e);
        }
    };
    crate::audit::append(
        root,
        &json!({ "tool": "cpt queue", "access": "queue", "allowed": true, "event": "answered", "question": id, "compartment": q.compartment,
                 "decision": q.decision, "subject": q.subject, "word": word, "by": by, "via": via }),
    )?;
    Ok(json!({ "question": id, "word": word, "by": by, "via": via, "done": done }))
}

#[allow(clippy::too_many_arguments)]
fn decide(root: &Path, state: &Path, config: &Path, q: &Question, word: &str, note: &str, by: &str, now: i64) -> Result<Value, crate::CptError> {
    let mut parts = q.subject.splitn(3, ':');
    let (kind, rest) = (parts.next().unwrap_or_default(), q.subject.split_once(':').map(|x| x.1).unwrap_or_default());
    match kind {
        "work" => {
            let (_, c, wid) = (parts.next(), q.compartment.clone(), parts.next().ok_or("bad subject")?);
            let place = work::place(Some(&c), &crate::intake::compartments(root)?.into_iter().find(|x| x.id == c).ok_or("not active")?.dir)?;
            let w = work::show(&place, wid)?;
            let open = w.criteria.iter().enumerate().any(|(i, x)| !matches!(x, Criterion::Artifact(_)) && !w.evidence.get(&i).is_some_and(|e| e.ok));
            if word == "accept" && open {
                return Err(format!("work {wid} has a check to run or a question to answer: review it at the terminal (cpt work review {wid})").into());
            }
            let v = match word {
                "accept" => Verdict::Accept,
                "rework" => Verdict::Rework,
                _ => Verdict::Reject,
            };
            let out = work::verdict(&place, wid, v, note, by)?;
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
            crate::autonomy::person_decided(state, &["act"], &subject, "deliver", by)?;
            let answer = crate::act::deliver(root, config, state, &q.compartment, aid, by, now);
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
                crate::knowledge::keep(state, &q.compartment, note)?;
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
            Ok(crate::proposal::decide(root, state, config, rest, word, by, &|n| c.kind(n).is_some())?)
        }
        "dispatch" => {
            let d = if word == "keep" { crate::classify::Decide::Keep } else { crate::classify::Decide::To(CompartmentId::new(word)?) };
            crate::classify::decide(root, state, rest, d, by)
        }
        _ => Err(format!("{}: cpt does not know how to answer this", q.subject).into()),
    }
}

/// The text cpt posts for a question.
pub fn text_of(q: &Question) -> String {
    let how = match q.kind {
        Kind::Decide => format!("Reply in this thread with one word: {} (and a note after it, if you like).", q.options.join(" | ")),
        Kind::Answer => "Reply in this thread with your answer.".into(),
        Kind::Inform => "Nothing to answer.".into(),
    };
    if q.person_only && !q.carries {
        return format!(
            "[cpt {}] {} — {}\n{}\nOnly the person answers this, at the terminal: cpt queue answer {} <word>",
            q.id, q.compartment, q.decision, q.title, q.id
        );
    }
    if q.carries {
        return format!(
            "[cpt {}] {} — {}\nIt is about another compartment's information, so it is shown and answered at the terminal only: cpt queue",
            q.id, q.compartment, q.decision
        );
    }
    format!("[cpt {}] {} — {}\n{}\n{how}", q.id, q.compartment, q.decision, q.title)
}

/// Post every open question on its compartment's channels that take questions, once each.
pub fn post(root: &Path, state: &Path, config: &Path) -> Result<Vec<Value>, String> {
    let mut done = Vec::new();
    let open: Vec<Question> = load(state)?.questions.into_iter().filter(|q| q.state == State::Open).collect();
    let compartments = crate::intake::compartments(root)?;
    let shared = channel::contested(&compartments);
    for q in open {
        if q.decision == "send" {
            let id = q.subject.rsplit(':').next().unwrap_or_default();
            let Ok((_, envelope)) = channel::load_envelope(root, &q.compartment, id) else { continue };
            if envelope.exact_review || channel::channel_of(root, &q.compartment, &envelope.channel).map(|(_, ch)| ch.exact_review).unwrap_or(true) {
                continue;
            }
        }
        let Some(co) = compartments.iter().find(|c| c.id == q.compartment) else { continue };
        for (name, ch) in &co.label.channel {
            let Some(place) = &ch.questions else { continue };
            if shared.contains(&channel::place_key(ch, place)) {
                continue;
            }
            if q.posted.iter().any(|p| &p.channel == name) {
                continue;
            }
            match channel::say(root, config, &q.compartment, name, place, None, &text_of(&q), &q.id) {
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

pub fn posted_open(state: &Path, c: &CompartmentId, name: &str) -> Result<Vec<PostedOpen>, String> {
    Ok(load(state)?
        .questions
        .into_iter()
        .filter(|q| q.state == State::Open && &q.compartment == c)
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
pub fn remind(root: &Path, state: &Path, config: &Path, r: crate::autonomy::Remind, now: i64) -> Result<Vec<Value>, String> {
    let mut done = Vec::new();
    if r.after_secs == 0 {
        return Ok(done);
    }
    let due: Vec<Question> = load(state)?
        .questions
        .into_iter()
        .filter(|q| q.state == State::Open && !q.posted.is_empty() && now - q.created >= r.after_secs && q.reminded.is_none_or(|t| now - t >= r.every_secs))
        .collect();
    for q in due {
        let hours = (now - q.created) / 3600;
        for p in &q.posted {
            let text = format!(
                "[cpt {}] still waits ({hours} h). {}",
                q.id,
                if q.carries { "Answer at the terminal: cpt queue" } else { "Reply here, or at the terminal: cpt queue" }
            );
            match channel::say(root, config, &q.compartment, &p.channel, &p.place, Some(&p.id), &text, &q.id) {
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
    let mut out = Vec::new();
    let compartments = crate::intake::compartments(root)?;
    for h in crate::autonomy::holds(state)? {
        let Some(c) = h.scope.strip_prefix("compartment:").and_then(|c| compartments.iter().find(|x| x.id.as_str() == c)) else { continue };
        let subject = format!("hold:{}:{}", h.scope, h.at);
        if load(state)?.questions.iter().any(|q| q.subject == subject) {
            continue;
        }
        let id = put(
            state,
            &c.id,
            Kind::Inform,
            &format!("{} is held by {}: {} (cpt unhold {} at the terminal)", c.id, h.by, h.reason, h.scope),
            &[],
            &subject,
            false,
            now,
        )?;
        out.push(id);
    }
    Ok(out)
}
