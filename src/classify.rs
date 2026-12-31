//! The classifier: an agent that reads an item no route decided and says which compartment it
//! is for (Kyberion's intake classification, kept to what cpt allows).
//!
//! Rules kept here:
//! * Routes a person wrote decide first. The classifier reads only what they left, in
//!   the compartment the item came into (the person's own inbox, say), as a role that
//!   only reads.
//! * It chooses only among the compartments whose labels accept from that source, and
//!   their `about` (a person's words) is all it is told of them.
//! * What its word does is the receiver's choice: `classified = "auto"` takes the item at
//!   once; otherwise (the default) it is a proposal a person confirms or overrides
//!   (`cpt intake dispatch`). Until then, or when it says none, the item stays where it
//!   came in, and that compartment's recipes open their works once it is decided.
//! * Whoever decides (the receiver's `auto`, a rule, a person), the receiver's filters are
//!   asked before the item lands there, and before a rule or its keys are asked: what they
//!   hold waits where it came in until a person lets it through ([`release_held`]).
//! * The log has what was decided and by which launch, and hashes; not the item, not the
//!   classifier's reasons (kept in the state folder, the person's to read).
use crate::audit;
use crate::handoff::Agent;
use crate::intake::{self, compartments, Compartment, Ctx};
use crate::label::CompartmentId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// One item waiting for, or given, the classifier's word.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pending {
    pub id: String,
    pub hash: String,
    /// Where it is, in the compartment it came into (`inbox/<source>/<sid>.json`).
    pub path: String,
    pub at: i64,
    #[serde(default)]
    pub tries: u32,
    /// The compartment the classifier named, waiting for a person.
    #[serde(default)]
    pub proposed: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub run: Option<String>,
    /// What the classifier said it asks of whom (kept with the item where it goes).
    #[serde(default)]
    pub triage: Option<crate::triage::Triage>,
    /// The compartment it is for, kept back by a filter of that compartment until a person
    /// lets it through (`cpt filter pass`): it stays where it came in, with no work opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_for: Option<String>,
    /// Who had decided that it goes there (a route, a rule, the receiver's `auto`, a person):
    /// let through, it goes on in that name. `None`: nobody yet; it is a proposal again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_by: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Book {
    #[serde(default)]
    items: Vec<Pending>,
    /// The day (YYYY-MM-DD) and how many the classifier read on it.
    #[serde(default)]
    day: String,
    #[serde(default)]
    read_today: u32,
}

fn book_path(state: &Path, c: &CompartmentId, source: &str) -> PathBuf {
    state.join("intake").join(c.as_str()).join(format!("{source}.classify.json"))
}

fn load(root: &Path, state: &Path, c: &CompartmentId, source: &str) -> Result<Book, String> {
    let p = book_path(&state.join("trees").join(crate::store::tree_identity(root)?), c, source);
    match fs::read_to_string(&p) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Book::default()),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

fn save(root: &Path, state: &Path, c: &CompartmentId, source: &str, b: &Book) -> Result<(), String> {
    let p = book_path(&state.join("trees").join(crate::store::tree_identity(root)?), c, source);
    let dir = p.parent().expect("in a folder");
    crate::platform::create_private_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    intake::write_whole(&p, serde_json::to_string(b).map_err(|e| e.to_string())?.as_bytes())
}

/// The book of one source, locked while it is changed.
fn with_book<T>(root: &Path, state: &Path, c: &CompartmentId, source: &str, f: impl FnOnce(&mut Book) -> Result<T, String>) -> Result<T, String> {
    let lock_path = state.join("intake").join(c.as_str()).join(format!("{source}.classify.lock"));
    crate::platform::create_private_dir(lock_path.parent().expect("in a folder"))
        .map_err(|e| format!("{}: {e}", lock_path.parent().expect("in a folder").display()))?;
    let _lock = crate::platform::lock_file(&lock_path)?;
    let mut b = load(root, state, c, source)?;
    let out = f(&mut b)?;
    save(root, state, c, source, &b)?;
    Ok(out)
}

/// Note an item for the classifier (a poll does, holding the intake lock).
#[allow(clippy::too_many_arguments)]
pub(crate) fn wait(root: &Path, state: &Path, c: &CompartmentId, source: &str, id: &str, hash: &str, path: &str, now: i64) -> Result<(), String> {
    note(root, state, c, source, id, hash, path, now, None)
}

/// Note an item a route sent to `to` and a filter of `to` kept back (a poll does, holding
/// the intake lock): it waits where it came in until a person lets it through.
#[allow(clippy::too_many_arguments)]
pub(crate) fn hold(
    root: &Path,
    state: &Path,
    c: &CompartmentId,
    source: &str,
    id: &str,
    hash: &str,
    path: &str,
    to: &CompartmentId,
    by: &str,
    now: i64,
) -> Result<(), String> {
    note(root, state, c, source, id, hash, path, now, Some((to.as_str(), by)))?;
    held_row(root, c, source, path, hash, to, by)
}

#[allow(clippy::too_many_arguments)]
fn note(
    root: &Path,
    state: &Path,
    c: &CompartmentId,
    source: &str,
    id: &str,
    hash: &str,
    path: &str,
    now: i64,
    held: Option<(&str, &str)>,
) -> Result<(), String> {
    with_book(root, state, c, source, |b| {
        b.items.retain(|p| p.id != id);
        b.items.push(Pending {
            id: id.into(),
            hash: hash.into(),
            path: path.into(),
            at: now,
            tries: 0,
            proposed: None,
            reason: None,
            run: None,
            triage: None,
            held_for: held.map(|(to, _)| to.to_owned()),
            held_by: held.map(|(_, by)| by.to_owned()),
        });
        Ok(())
    })
}

/// The log's line of an item kept back: where it is, its hash, where it was going. What the
/// filter found is on the filter's own line (the receiver's), never the item's text.
fn held_row(root: &Path, c: &CompartmentId, source: &str, path: &str, hash: &str, to: &CompartmentId, by: &str) -> Result<(), String> {
    audit::append(
        root,
        &json!({ "tool": "cpt intake", "access": "intake", "event": "held", "allowed": false, "compartment": c, "source": source,
                 "path": path, "sha256": hash, "for": to, "by": by }),
    )
    .map(|_| ())
    .map_err(String::from)
}

/// The item's bytes, as they came in.
fn body_of(c: &Compartment, p: &Pending) -> Result<Vec<u8>, String> {
    let from_path = c.dir.join(&p.path);
    let body = fs::read(&from_path).map_err(|e| format!("{}: {e}", from_path.display()))?;
    if audit::sha256_hex(&body) != p.hash {
        return Err(format!("{} changed since it came in: nothing sent", p.path));
    }
    Ok(body)
}

/// Where `p` lands in `x`.
fn rel_in(x: &Candidate, p: &Pending) -> String {
    intake::routed_rel(&x.source, &p.id, &p.path)
}

/// Whether `id` is still tracked in `c`'s classifier book for `source` (waiting, proposed,
/// or held by a receiver filter).
pub(crate) fn is_pending(root: &Path, state: &Path, c: &CompartmentId, source: &str, id: &str) -> Result<bool, String> {
    Ok(load(root, state, c, source)?.items.iter().any(|p| p.id == id))
}

/// Why a filter of `x` keeps `p` from going there now, if one does. The item is then noted
/// as held for `x`; `decided_by`: who decided that it goes (kept for when it is let through).
fn kept_back(root: &Path, state: &Path, c: &Compartment, source: &str, p: &Pending, x: &Candidate, decided_by: Option<&str>) -> Result<Option<String>, String> {
    let Some(why) = intake::stops_at(root, state, &x.compartment, &body_of(c, p)?, &rel_in(x, p))? else {
        return Ok(None);
    };
    let fresh = with_book(root, state, &c.id, source, |b| {
        let Some(i) = b.items.iter_mut().find(|i| i.id == p.id) else { return Ok(false) };
        let fresh = i.held_for.as_deref() != Some(x.compartment.as_str());
        i.held_for = Some(x.compartment.to_string());
        if let Some(by) = decided_by {
            i.held_by = Some(by.to_owned());
        }
        Ok(fresh)
    })?;
    if fresh {
        held_row(root, &c.id, source, &p.path, &p.hash, &x.compartment, decided_by.unwrap_or("cpt"))?;
    }
    Ok(Some(why))
}

/// A compartment the classifier may name: its id, the routed source that accepts, what that
/// source says, and what the classifier's word does there.
#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub compartment: CompartmentId,
    pub source: String,
    pub about: Option<String>,
    pub classified: intake::Classified,
}

/// The compartments whose labels accept from `c`'s source `source`.
pub fn candidates(all: &[Compartment], c: &CompartmentId, source: &str) -> Vec<Candidate> {
    all.iter()
        .filter(|x| &x.id != c)
        .filter_map(|x| {
            x.label
                .intake
                .iter()
                .find(|(_, s)| s.kind == intake::Kind::Routed && s.upstream() == Some((c.clone(), source.to_owned())))
                .map(|(n, s)| Candidate { compartment: x.id.clone(), source: n.clone(), about: s.about.clone(), classified: s.classified })
        })
        .collect()
}

/// What the classifier is asked: where the item is, the compartments, how to answer. No
/// text of the item.
pub fn task_of(c: &CompartmentId, source: &str, path: &str, cands: &[Candidate]) -> String {
    cpt_services::triage::task(c.as_str(), source, path, cands.iter().map(|x| (x.compartment.as_str(), x.about.as_deref())))
}

/// The compartment the answer names (`Ok(None)`: none), or why it names nothing usable.
pub fn parse(answer: &str, cands: &[Candidate]) -> Result<Option<CompartmentId>, String> {
    Ok(cpt_services::triage::named(answer, cands.iter().map(|x| x.compartment.as_str()))?.map(|i| cands[i].compartment.clone()))
}

/// What became of one item.
#[derive(Debug, Clone, Serialize)]
pub struct Classified {
    pub compartment: String,
    pub source: String,
    pub id: String,
    /// sent (to `to`), proposed (to `to`), held (for `to`: a filter of `to` keeps it back),
    /// kept (stays, its works opened), waiting (asked again next time), error.
    pub outcome: &'static str,
    pub to: Option<String>,
    pub run: Option<String>,
    pub error: Option<String>,
}

/// How often the classifier may fail on one item before it stays where it came in.
pub const TRIES: u32 = 3;

/// Whether a live `dispatch` rule takes this question, its keys (which read the item, the
/// file given) agreeing: the name the rule decides in, or `None` (the person decides).
pub type ByRule<'a> = &'a dyn Fn(&crate::autonomy::Ask, &Path) -> Option<String>;

/// Items a filter kept back that are let through now (`cpt filter pass`): one whose going
/// was decided goes on, in that decision's name; one nobody had decided is a proposal again.
pub fn release_held(root: &Path, state: &Path) -> Result<Vec<Classified>, String> {
    release_held_for(root, state, None)
}

/// Limit work at its source. Authorized routes still resolve against all destinations.
pub fn release_held_for(root: &Path, state: &Path, only: Option<&CompartmentId>) -> Result<Vec<Classified>, String> {
    let all = compartments(root)?;
    let mut out = Vec::new();
    for c in &all {
        if only.is_some_and(|id| id != &c.id) {
            continue;
        }
        for name in c.label.intake.keys() {
            let held: Vec<Pending> = load(root, state, &c.id, name)?.items.into_iter().filter(|p| p.held_for.is_some()).collect();
            if held.is_empty() || crate::autonomy::held(state, &[format!("compartment:{}", c.id), format!("source:{}/{name}", c.id)])?.is_some() {
                continue;
            }
            for p in held {
                let to = p.held_for.clone().expect("filtered");
                let Some(x) = candidates(&all, &c.id, name).into_iter().find(|x| x.compartment.as_str() == to) else { continue };
                let row = |outcome: &'static str, error: Option<String>| Classified {
                    compartment: c.id.to_string(),
                    source: name.clone(),
                    id: p.id.clone(),
                    outcome,
                    to: Some(to.clone()),
                    run: p.run.clone(),
                    error,
                };
                // One item that cannot be read does not keep the others back.
                let went = (|| -> Result<Option<&'static str>, String> {
                    if kept_back(root, state, c, name, &p, &x, None)?.is_some() {
                        return Ok(None);
                    }
                    match &p.held_by {
                        Some(by) => Ok(match send(root, state, c, name, &p, &x, by, p.run.as_deref(), "a filter let it through").map_err(|e| e.message)? {
                            Went::Sent => Some("sent"),
                            Went::Held(_) => None,
                        }),
                        None => with_book(root, state, &c.id, name, |b| {
                            if let Some(i) = b.items.iter_mut().find(|i| i.id == p.id) {
                                i.held_for = None;
                            }
                            Ok(Some("proposed"))
                        }),
                    }
                })();
                match went {
                    Ok(Some(outcome)) => out.push(row(outcome, None)),
                    Ok(None) => {}
                    Err(e) => out.push(row("error", Some(e))),
                }
            }
        }
    }
    Ok(out)
}

/// Ask the classifiers about the items waiting, at most each source's `classify_daily`
/// a day, and act on their word. `rule`: what decides a proposal in a rule's name.
pub fn run(root: &Path, state: &Path, agent: &dyn Agent, by: &str, now: i64, rule: ByRule) -> Result<Vec<Classified>, String> {
    run_for(root, state, agent, by, now, rule, None)
}

/// Limit work at its source. Authorized routes still resolve against all destinations.
pub fn run_for(
    root: &Path,
    state: &Path,
    agent: &dyn Agent,
    by: &str,
    now: i64,
    rule: ByRule,
    only: Option<&CompartmentId>,
) -> Result<Vec<Classified>, String> {
    let all = compartments(root)?;
    let today: String = crate::clock::rfc3339(now).chars().take(10).collect();
    let policy = match cpt_client::env::config_dir() {
        Some(d) => crate::autonomy::load(&d)?,
        None => crate::autonomy::Policy::default(),
    };
    let mut out = Vec::new();
    for c in &all {
        if only.is_some_and(|id| id != &c.id) {
            continue;
        }
        for (name, s) in c.label.intake.iter().filter(|(_, s)| s.classify.is_some()) {
            // A hold of the compartment or the source stops its classifier.
            if crate::autonomy::held(state, &[format!("compartment:{}", c.id), format!("source:{}/{name}", c.id)])?.is_some() {
                continue;
            }
            let role = s.classify.clone().expect("filtered");
            // Proposals that wait on the person: a live dispatch rule written since takes them.
            // Only a live rule acts here; the shadow was recorded when the classifier answered.
            let proposed: Vec<Pending> = load(root, state, &c.id, name)?.items.into_iter().filter(|p| p.proposed.is_some() && p.held_for.is_none()).collect();
            for p in proposed {
                let to = p.proposed.clone().expect("filtered");
                let Some(x) = candidates(&all, &c.id, name).into_iter().find(|x| x.compartment.as_str() == to) else { continue };
                let src = format!("{}/{name}", c.id);
                let item = format!("{}/{name}/{}", c.id, intake::sid(&p.id));
                let ask = crate::autonomy::Ask {
                    decision: "dispatch",
                    compartment: c.id.as_str(),
                    recipe: None,
                    source: Some(&src),
                    subject: &item,
                    what: &to,
                    ..Default::default()
                };
                let live = matches!(crate::autonomy::consider(state, &policy, &ask, now)?, crate::autonomy::Considered::Rule(r) if r.mode == crate::autonomy::Mode::Live);
                if !live {
                    continue;
                }
                let row = |outcome: &'static str| Classified {
                    compartment: c.id.to_string(),
                    source: name.clone(),
                    id: p.id.clone(),
                    outcome,
                    to: Some(to.clone()),
                    run: p.run.clone(),
                    error: None,
                };
                // The receiver's filters first: a rule is not asked, nor its keys turned,
                // about what is kept back.
                if kept_back(root, state, c, name, &p, &x, None)?.is_some() {
                    out.push(row("held"));
                    continue;
                }
                if let Some(rule_by) = rule(&ask, &c.dir.join(&p.path)) {
                    out.push(row(match send(root, state, c, name, &p, &x, &rule_by, p.run.as_deref(), "policy")? {
                        Went::Sent => "sent",
                        Went::Held(_) => "held",
                    }));
                }
            }
            let waiting: Vec<Pending> = with_book(root, state, &c.id, name, |b| {
                if b.day != today {
                    (b.day, b.read_today) = (today.clone(), 0);
                }
                let left = s.classify_daily.saturating_sub(b.read_today) as usize;
                Ok(b.items.iter().filter(|p| p.proposed.is_none() && p.held_for.is_none()).take(left).cloned().collect())
            })?;
            for p in waiting {
                let cands = candidates(&all, &c.id, name);
                let row = |outcome: &'static str, to: Option<String>, run: Option<String>, error: Option<String>| Classified {
                    compartment: c.id.to_string(),
                    source: name.clone(),
                    id: p.id.clone(),
                    outcome,
                    to,
                    run,
                    error,
                };
                if cands.is_empty() {
                    keep(root, state, c, name, &p, by, None, "no compartment accepts from this source now")?;
                    out.push(row("kept", None, None, None));
                    continue;
                }
                with_book(root, state, &c.id, name, |b| {
                    b.read_today += 1;
                    Ok(())
                })?;
                let h = agent.ask(&c.dir, &role, None, &task_of(&c.id, name, &p.path, &cands), &format!("classify:{}/{name}/{}", c.id, intake::sid(&p.id)));
                let said = match &h.error {
                    Some(e) => Err(e.clone()),
                    None => parse(&h.answer, &cands),
                };
                match said {
                    Err(e) => {
                        let tries = with_book(root, state, &c.id, name, |b| {
                            let n = b.items.iter_mut().find(|x| x.id == p.id).map(|x| {
                                x.tries += 1;
                                x.tries
                            });
                            Ok(n.unwrap_or(TRIES))
                        })?;
                        if tries >= TRIES {
                            keep(root, state, c, name, &p, by, h.run.as_deref(), &format!("the classifier failed {TRIES} times"))?;
                            out.push(row("kept", None, h.run.clone(), Some(e)));
                        } else {
                            out.push(row("waiting", None, h.run.clone(), Some(e)));
                        }
                    }
                    Ok(None) => {
                        let p = Pending { triage: crate::triage::parse(&h.answer), ..p.clone() };
                        keep(root, state, c, name, &p, by, h.run.as_deref(), "the classifier named none")?;
                        out.push(row("kept", None, h.run.clone(), None));
                    }
                    Ok(Some(to)) => {
                        let x = cands.iter().find(|x| x.compartment == to).expect("parsed from these");
                        let p = Pending { triage: crate::triage::parse(&h.answer), ..p.clone() };
                        let reason: String =
                            h.answer.lines().filter(|l| !crate::triage::is_triage_line(l)).take(5).collect::<Vec<_>>().join(" ").chars().take(1000).collect();
                        // The receiver's filters first (a rule is not asked, nor its keys turned,
                        // about what is kept back); then the receiver's choice; then the
                        // person's policy.
                        let item = format!("{}/{name}/{}", c.id, intake::sid(&p.id));
                        let auto = x.classified == intake::Classified::Auto;
                        let held = kept_back(root, state, c, name, &p, x, auto.then_some(by))?.is_some();
                        let delegated = if auto || held {
                            None
                        } else {
                            let src = format!("{}/{name}", c.id);
                            let ask = crate::autonomy::Ask {
                                decision: "dispatch",
                                compartment: c.id.as_str(),
                                recipe: None,
                                source: Some(&src),
                                subject: &item,
                                what: to.as_str(),
                                ..Default::default()
                            };
                            rule(&ask, &c.dir.join(&p.path))
                        };
                        let went = |w: Went| match w {
                            Went::Sent => "sent",
                            Went::Held(_) => "held",
                        };
                        if auto && !held {
                            let w = send(root, state, c, name, &p, x, by, h.run.as_deref(), "auto")?;
                            out.push(row(went(w), Some(to.to_string()), h.run.clone(), None));
                        } else if let Some(rule_by) = delegated {
                            let w = send(root, state, c, name, &p, x, &rule_by, h.run.as_deref(), "policy")?;
                            out.push(row(went(w), Some(to.to_string()), h.run.clone(), None));
                        } else {
                            with_book(root, state, &c.id, name, |b| {
                                if let Some(i) = b.items.iter_mut().find(|i| i.id == p.id) {
                                    (i.proposed, i.reason, i.run, i.triage) = (Some(to.to_string()), Some(reason.clone()), h.run.clone(), p.triage.clone());
                                }
                                Ok(())
                            })?;
                            audit::append(
                                root,
                                &json!({ "tool": "cpt intake", "access": "intake", "event": "classified", "compartment": c.id, "source": name,
                                         "path": p.path, "sha256": p.hash, "proposed": to, "role": role, "run": h.run, "by": by, "triage": crate::triage::logged(p.triage.as_ref()) }),
                            )
                            .map(|_| ())?;
                            out.push(row(if held { "held" } else { "proposed" }, Some(to.to_string()), h.run.clone(), None));
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

/// The item stays where it came in: its recipes open their works now.
#[allow(clippy::too_many_arguments)]
fn keep(root: &Path, state: &Path, c: &Compartment, source: &str, p: &Pending, by: &str, run: Option<&str>, why: &str) -> Result<(), String> {
    let _held = intake::lock_wait(state)?;
    let ctx = Ctx { root, state, now: crate::clock::now_unix(), force: false };
    let l = intake::land_with(&ctx, c, source, &p.id, &p.hash, None, &p.path, &format!("intake:{}/{source}", c.id), true)?;
    with_book(root, state, &c.id, source, |b| {
        b.items.retain(|i| i.id != p.id);
        Ok(())
    })?;
    if let Some(t) = &p.triage {
        let item = format!("{}/{source}/{}", c.id, intake::sid(&p.id));
        crate::triage::record(ctx.root, state, &c.id, &item, &p.path, &format!("{}/{source}", c.id), t, ctx.now)?;
    }
    audit::append(
        root,
        &json!({ "tool": "cpt intake", "access": "intake", "event": "classified", "compartment": c.id, "source": source,
                 "path": p.path, "sha256": p.hash, "kept": why, "works": l.works, "run": run, "by": by, "triage": crate::triage::logged(p.triage.as_ref()) }),
    )
    .map(|_| ())
    .map_err(String::from)
}

/// What became of an item sent on.
enum Went {
    Sent,
    /// A filter of the receiver keeps it back (why): it stays, noted as held for it.
    Held(String),
}

/// Send the item to `x`: it lands in x's inbox (its recipes open their works) and leaves
/// the compartment it came into. A filter of `x` is asked first, whoever decided (`by`):
/// what it holds or refuses does not land there.
#[allow(clippy::too_many_arguments)]
fn send(
    root: &Path,
    state: &Path,
    c: &Compartment,
    source: &str,
    p: &Pending,
    x: &Candidate,
    by: &str,
    run: Option<&str>,
    how: &str,
) -> Result<Went, crate::CptError> {
    let _held = intake::lock_wait(state)?;
    let all = compartments(root)?;
    let to =
        all.iter().find(|y| y.id == x.compartment).ok_or_else(|| crate::CptError::not_found(format!("'{}' is not an active compartment", x.compartment)))?;
    // Asked with the intake lock held: no other poll or dispatch lands it meanwhile.
    if let Some(why) = kept_back(root, state, c, source, p, x, Some(by))? {
        return Ok(Went::Held(why));
    }
    let from_path = c.dir.join(&p.path);
    let body = body_of(c, p)?;
    let ctx = Ctx { root, state, now: crate::clock::now_unix(), force: false };
    let rel = rel_in(x, p);
    let l = intake::land_with(&ctx, to, &x.source, &p.id, &p.hash, Some(&body), &rel, &format!("intake:{}/{source}", c.id), true)?;
    fs::remove_file(&from_path).map_err(|e| format!("{}: {e}", from_path.display()))?;
    with_book(root, state, &c.id, source, |b| {
        b.items.retain(|i| i.id != p.id);
        Ok(())
    })?;
    if let Some(t) = &p.triage {
        let item = format!("{}/{}/{}", x.compartment, x.source, intake::sid(&p.id));
        crate::triage::record(ctx.root, state, &x.compartment, &item, &rel, &format!("{}/{source}", c.id), t, ctx.now)?;
    }
    audit::append(
        root,
        &json!({ "tool": "cpt intake", "access": "intake", "event": "classified", "compartment": c.id, "source": source,
                 "path": p.path, "sha256": p.hash, "sent": x.compartment, "to_source": x.source, "how": how, "works": l.works, "run": run, "by": by, "triage": crate::triage::logged(p.triage.as_ref()) }),
    )
    .map(|_| Went::Sent)
}

/// The proposals waiting for a person, and the items still waiting for the classifier.
pub fn proposals(root: &Path, state: &Path) -> Result<Vec<Value>, String> {
    let all = compartments(root)?;
    proposals_in(root, state, &all)
}

/// [`proposals`], using compartments the caller already found. This is a read of what
/// waits; sending an item still resolves its destination against the compartments then.
pub fn proposals_in(root: &Path, state: &Path, all: &[crate::intake::Compartment]) -> Result<Vec<Value>, String> {
    let mut rows = Vec::new();
    for c in all {
        // Every source: a route's item a filter kept back waits here too, classifier or not.
        for name in c.label.intake.keys() {
            let cands: Vec<String> = candidates(all, &c.id, name).iter().map(|x| x.compartment.to_string()).collect();
            for p in load(root, state, &c.id, name)?.items {
                rows.push(json!({
                    "item": format!("{}/{name}/{}", c.id, intake::sid(&p.id)), "path": c.dir.join(&p.path),
                    "state": if p.held_for.is_some() { "held by a filter" } else if p.proposed.is_some() { "proposed" } else { "waiting for the classifier" },
                    "held_for": p.held_for, "proposed": p.proposed, "reason": p.reason, "run": p.run, "tries": p.tries,
                    "triage": p.triage.as_ref().map(crate::triage::line),
                    "came_in_at": crate::clock::rfc3339(p.at), "may_go_to": cands,
                }));
            }
        }
    }
    Ok(rows)
}

/// What a person decides of one item.
pub enum Decide {
    To(CompartmentId),
    Keep,
}

/// A person's decision on `item` (`<compartment>/<source>/<sid>`): send it to a compartment
/// that accepts from the source (the one proposed or another), or keep it where it is.
pub fn decide(root: &Path, state: &Path, item: &str, d: Decide, by: &str) -> Result<Value, crate::CptError> {
    let mut parts = item.splitn(3, '/');
    let (Some(cc), Some(source), Some(sid)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(format!("{item:?}: <compartment>/<source>/<sid>, as cpt intake dispatch lists").into());
    };
    let all = compartments(root)?;
    let c = all.iter().find(|x| x.id.as_str() == cc).ok_or_else(|| crate::CptError::not_found(format!("'{cc}' is not an active compartment")))?;
    let p = load(root, state, &c.id, source)?.items.into_iter().find(|p| intake::sid(&p.id) == sid).ok_or_else(|| format!("no item {item} waits"))?;
    match d {
        Decide::Keep => {
            keep(root, state, c, source, &p, by, None, "a person kept it")?;
            crate::autonomy::person_decided(state, &["dispatch"], item, "keep", by)?;
            Ok(json!({ "item": item, "kept": c.id }))
        }
        Decide::To(to) => {
            let cands = candidates(&all, &c.id, source);
            let x = cands.iter().find(|x| x.compartment == to).ok_or_else(|| {
                format!(
                    "'{to}' does not accept from {cc}/{source} (those that do: {})",
                    cands.iter().map(|x| x.compartment.as_str()).collect::<Vec<_>>().join(", ")
                )
            })?;
            let how = if p.proposed.as_deref() == Some(to.as_str()) { "a person confirmed" } else { "a person chose" };
            if let Went::Held(why) = send(root, state, c, source, &p, x, by, p.run.as_deref(), how)? {
                return Err(crate::CptError::refused(format!(
                    "{item} does not go to '{to}' now: {why}. Held content goes on by itself once a person lets it through (cpt filter pass {to} {}); --keep leaves it in '{cc}'",
                    &p.hash[..12]
                )));
            }
            crate::autonomy::person_decided(state, &["dispatch"], item, to.as_str(), by)?;
            Ok(json!({ "item": item, "sent": to }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answers_first_word_names_a_candidate_or_none() {
        let cand =
            |c: &str| Candidate { compartment: CompartmentId::new(c).unwrap(), source: "in".into(), about: None, classified: intake::Classified::Propose };
        let cands = [cand("billing"), cand("ops-2")];
        let named = |a: &str| parse(a, &cands).map(|c| c.map(|c| c.as_str().to_owned()));
        assert_eq!(named("billing: an invoice"), Ok(Some("billing".into())));
        assert_eq!(named("  **Billing**\nit is an invoice"), Ok(Some("billing".into())), "leading marks and case are ignored");
        assert_eq!(named("ops-2 because"), Ok(Some("ops-2".into())));
        assert_eq!(named("NONE of them"), Ok(None));
        assert_eq!(named("none"), Ok(None));
        assert_eq!(named("billings"), Err("the classifier named \"billings\", not one of the compartments".into()));
        assert_eq!(named(""), Err("the classifier named \"\", not one of the compartments".into()));
        assert_eq!(named("ops.2"), Err("the classifier named \"ops\", not one of the compartments".into()));
        assert_eq!(parse("billing", &[]), Err("the classifier named \"billing\", not one of the compartments".into()));
    }
}
