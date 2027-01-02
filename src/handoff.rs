//! Handing works to the compartment's agent, and what came of it.
//!
//! A work a recipe opened with `run = "<role>"` is handed to an agent of that role
//! (`cpt ask --role`): it writes the artifacts, records their evidence and delivers.
//! A person or a delegated rule reviews it. Rework sends it back to the same conversation with the reviewer's
//! note; `rounds` bounds how often.
//!
//! The text the agent is given comes from the work (its goal, which a recipe filled with
//! the item's place only) and the reviewer's note: never from what came in.
use crate::intake::{compartments, Compartment};
use crate::work::{self, Criterion, Handed, Place, Status, Verdict, Work};
use crate::CompartmentId;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// Starts an agent in a compartment folder and gives it one task.
pub trait Agent {
    /// `resume`: the conversation to continue. `ext_ref`: what the launch's record names.
    fn ask(&self, dir: &Path, role: &str, resume: Option<&str>, task: &str, ext_ref: &str) -> Handed;

    /// cpt's own write `tool` (`<connection>:<tool>`) with `args` for matter `matter` of `c`,
    /// as a recipe's `before_review` asks for it: what [`crate::act::request_now`] answers.
    /// Tests stand in for the connector here, as they do for the agent.
    fn act(&self, root: &Path, state: &Path, c: &Compartment, matter: &str, tool: &str, args: &Value) -> Result<Value, String> {
        own_write(root, state, c, matter, tool, args, false)
    }
}

/// A write cpt asks for itself for a matter, as for a state's `do`: the same decision (made at
/// once under a live rule, else it waits), never a session's. `person`: the person at a terminal
/// runs this, who goes on while the operator's files wait for their accept.
pub(crate) fn own_write(root: &Path, state: &Path, c: &Compartment, matter: &str, tool: &str, args: &Value, person: bool) -> Result<Value, String> {
    let config = cpt_client::env::config_dir().ok_or("no config folder, so no connector to ask")?;
    let (conn, t) = tool.split_once(':').ok_or("an action is <connection>:<tool>")?;
    let accepted = crate::ext::require(Some(root), &config, state, person)?;
    let effect = crate::act::declared(&config, conn, t)?;
    let item = crate::matter::load(root, &c.id)?.remove(matter).map(|m| m.item).unwrap_or_default();
    let derived_from = crate::origin::of_path(root, &c.dir.join(item)).unwrap_or_default();
    crate::act::request_now(
        crate::act::Request {
            root,
            config: &config,
            state,
            compartment: &c.id,
            run: None,
            connection: conn,
            tool: t,
            args,
            effect,
            matter: Some(matter),
            derived_from,
            by: &format!("matter:{matter}"),
            ext: None,
            now: crate::clock::now_unix(),
        },
        &accepted,
    )
}

/// Who sends a delivery back when a run of its recipe's `before_review` did not pass: cpt
/// itself, on its own record of the run (no reviewer, no rule; the work's rounds bound it).
const BEFORE_REVIEW_BY: &str = "cpt";
/// How the note of such a send-back starts: what tells it apart from a reviewer's concerns.
const BEFORE_REVIEW_NOTE: &str = "cpt ran ";

/// What cpt's own runs said of a delivery, before its reviewer was asked.
enum Before {
    /// Each passed: what cpt recorded of it, for the reviewer.
    Passed(Vec<Value>),
    /// One did not pass: what it said, for the agent, which gets the work back.
    Failed(String),
    /// One could not be made, or gave no word cpt can read (it waits for a decision, the
    /// connector failed, the tree changed between runs): no review now. It is asked again as
    /// a failed review is, then left to the person.
    Error(String),
}

/// One line of a connector's words, short: what a task or a note quotes of them.
fn said(v: &Value, max: usize) -> String {
    cpt_client::clip(&v.as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" "), max)
}

/// Run the recipe's `before_review` on the delivered work `w`, in order, stopping at the first
/// that does not pass. Each is an action of the state the work's matter is in, with the
/// arguments that state binds: the same write as one asked for in that state.
fn before_review(place: &Place, c: &Compartment, state: &Path, w: &Work, agent: &dyn Agent) -> Before {
    let name = w.from.as_ref().and_then(|f| f.recipe.split('@').next()).unwrap_or_default();
    let tools = c.label.recipe.get(name).map(|r| r.before_review.clone()).unwrap_or_default();
    if tools.is_empty() {
        return Before::Passed(Vec::new());
    }
    before_review_runs(place, c, state, w, agent, &tools).unwrap_or_else(|e| Before::Error(format!("before the review: {e}")))
}

/// [`before_review`] of `tools`; an error is a run that could not be made or read.
fn before_review_runs(place: &Place, c: &Compartment, state: &Path, w: &Work, agent: &dyn Agent, tools: &[String]) -> Result<Before, String> {
    let matter = w.opened_by.strip_prefix("matter:").ok_or("before_review runs for a work a matter opened")?;
    let config = cpt_client::env::config_dir().ok_or("no config folder, so no process to read")?;
    let m = crate::matter::load(&place.root, &c.id)?.remove(matter).ok_or_else(|| format!("no matter {matter}"))?;
    let (p, _) = crate::matter::declaration(&config, c, &m.process)?;
    let s = p.state.get(&m.state).ok_or_else(|| format!("matter {matter} is in state {}, which its process does not declare", m.state))?;
    let mut ran: Vec<Value> = Vec::new();
    for tool in tools {
        let a = s.action(tool).ok_or_else(|| format!("{tool} is not an action of state {} of matter {matter}", m.state))?;
        let args = crate::process::args_filled(&a.args, &m.vars)?;
        let v = agent.act(&place.root, state, c, matter, tool, &args)?;
        if v["done"] != true {
            return Err(format!("{tool} was not made: {}", said(&v["waits"], 300)));
        }
        let values = crate::act::answer_values(&v["answer"]);
        let tree = values["tree"].as_str().map(str::to_owned);
        // The runs must be of one tree: a change between them is no delivery that was tested.
        if let (Some(now), Some(before)) = (&tree, ran.iter().find_map(|r| r["tree"].as_str())) {
            if now != before {
                return Err(format!("the tree changed between the runs ({before}, then {now})"));
            }
        }
        match values["status"].as_str() {
            Some("success") => ran.push(json!({ "tool": tool, "args": args, "act": v["act"], "tree": tree, "summary": said(&values["summary"], 200) })),
            Some("failure") => {
                let report = values["report"].as_str().map(|r| format!(" What failed is written in {r}.")).unwrap_or_default();
                return Ok(Before::Failed(format!(
                    "{BEFORE_REVIEW_NOTE}{tool} on your delivery before the review (act {}), and it failed: {}.{report} Fix it if your change caused it, else say why in your report.",
                    v["act"].as_str().unwrap_or_default(),
                    said(&values["summary"], 400)
                )));
            }
            other => return Err(format!("{tool} answered {} ({})", other.unwrap_or("no status"), said(&values["summary"], 300))),
        }
    }
    // Some named the tree they ran on and some did not: nothing says they were of one tree.
    if let Some(r) = ran.iter().find(|r| r["tree"].is_null()).filter(|_| ran.iter().any(|r| r["tree"].is_string())) {
        return Err(format!("{} named no tree, the other runs did", r["tool"].as_str().unwrap_or_default()));
    }
    Ok(Before::Passed(ran))
}

/// What came of asking for a delivery's review: the reviewer's turn and the work's advice then,
/// or why cpt sent it back before any reviewer read it.
struct Reviewed {
    handed: Handed,
    advice: Option<Value>,
    sent_back: Option<String>,
}

/// The recipe's `before_review` first, then, when each passed, the reviewer, told what they
/// answered. One that did not pass sends the work back with what it said.
#[allow(clippy::too_many_arguments)]
fn checked_review(
    place: &Place,
    c: &Compartment,
    state: &Path,
    policy: &crate::autonomy::Policy,
    id: &str,
    rr: String,
    agent: &dyn Agent,
    by: &str,
) -> Result<Reviewed, String> {
    let ran = match before_review(place, c, state, &work::show(place, id)?, agent) {
        Before::Passed(ran) => ran,
        Before::Failed(why) => {
            work::verdict(place, id, Verdict::Rework, &why, BEFORE_REVIEW_BY)?;
            return Ok(Reviewed { handed: Handed { role: rr, ..Default::default() }, advice: None, sent_back: Some(why) });
        }
        Before::Error(why) => {
            let h = Handed { role: rr, error: Some(why), ..Default::default() };
            work::advise(place, state, id, &h, by)?;
            return Ok(Reviewed { advice: work::show(place, id)?.advice, handed: h, sent_back: None });
        }
    };
    let (handed, advice) = review(place, c, state, policy, id, rr, agent, by, &ran)?;
    Ok(Reviewed { handed, advice, sent_back: None })
}

/// Which works to hand on.
pub enum Pick<'a> {
    /// Those that wait for their agent, at most this many.
    Due(usize),
    /// These, in the compartment named (a person's choice), as this role when given.
    These(&'a [String], Option<&'a str>),
}

/// What one handoff did.
#[derive(Debug, Serialize)]
pub struct Ran {
    pub compartment: String,
    pub work: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recipe: Option<String>,
    pub round: u32,
    #[serde(flatten)]
    pub handed: Handed,
    /// delivered (waits for review), no_evidence (an artifact is missing), unchanged, error,
    /// or reviewed (no handoff: the reviewer was asked again about a delivery).
    pub outcome: &'static str,
    /// Where the work is now: delivered (waits for review) or still open.
    pub status: Status,
    /// The reviewing agent's advice, when the recipe has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advice: Option<Value>,
    /// What the person's policy decided after the delivery (see [`crate::autonomy`]), or
    /// the breaker it tripped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided: Option<Value>,
}

pub use cpt_work::handoff::{review_task_of, task_of, verdict_ask_of, verdict_task_of};

fn lock(state: &Path, c: &CompartmentId) -> Result<Option<crate::platform::Locked>, String> {
    let dir = state.join("work-run");
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    crate::platform::try_lock_file(&dir.join(format!("{c}.lock")))
}

/// Hand works on, one at a time per compartment. A compartment whose works another
/// `cpt work run` is handing on is passed over. `Due(n)`: at most n per compartment.
/// What goes wrong with one work is that work's outcome; the others still go.
pub fn run(root: &Path, state: &Path, only: Option<&CompartmentId>, pick: Pick, agent: &dyn Agent, by: &str) -> Result<Vec<Ran>, crate::CptError> {
    // A policy that cannot be read stops the handoffs: what it should decide is unknown.
    let policy = the_policy()?;
    run_with(root, state, only, pick, agent, by, &policy)
}

fn the_policy() -> Result<crate::autonomy::Policy, String> {
    match cpt_client::env::config_dir() {
        Some(d) => crate::autonomy::load(&d),
        None => Ok(crate::autonomy::Policy::default()),
    }
}

/// A due work that a recipe's `daily` keeps back until the next day.
#[derive(Debug, Clone, Serialize)]
pub struct Waiting {
    pub compartment: String,
    pub work: String,
    pub recipe: String,
    /// The recipe's `daily`.
    pub daily: u32,
    /// The recipe's handoffs today (rework and retries too).
    pub used: u32,
    /// When the count starts again: the start of the next day of the policy's `tz`.
    pub again: String,
}

/// Per recipe (`name@version`), its handoffs on the day of `now`. The day is the policy's
/// (`tz`), as for the rules' `daily`: one day for every daily count.
fn handed_today(works: &BTreeMap<String, Work>, policy: &crate::autonomy::Policy, now: i64) -> BTreeMap<String, u32> {
    let day = |at: i64| crate::clock::date(policy.local(at));
    let today = day(now);
    let mut by: BTreeMap<String, u32> = BTreeMap::new();
    for w in works.values() {
        if let Some(f) = &w.from {
            *by.entry(f.recipe.clone()).or_default() += w.handed_at.iter().filter(|t| crate::clock::parse(t).is_some_and(|at| day(at) == today)).count() as u32;
        }
    }
    by
}

/// When the policy's next day starts after `now` (unix seconds). The offset is read again
/// at the time found: a named zone may change it before that midnight.
fn next_day(policy: &crate::autonomy::Policy, now: i64) -> i64 {
    let midnight = (policy.local(now).div_euclid(86_400) + 1) * 86_400;
    let at = midnight - (policy.local(now) - now);
    midnight - (policy.local(at) - at)
}

/// The scopes a hold may stop a work's automatic handoff by: its compartment and its
/// recipe, and, for a work a matter opened, that matter and its process.
fn hold_scopes(root: &Path, c: &CompartmentId, w: &Work, recipe: &str) -> Result<Vec<String>, String> {
    let process = match w.opened_by.strip_prefix("matter:") {
        Some(m) => crate::matter::context(root, c, m)?.map(|(process, ..)| process),
        None => None,
    };
    Ok(work_scopes(c, w, Some(recipe), process.as_deref()))
}

/// Batch views can resolve all matter processes from a single snapshot.
pub fn work_scopes(c: &CompartmentId, w: &Work, recipe: Option<&str>, process: Option<&str>) -> Vec<String> {
    let mut s = vec![format!("compartment:{c}")];
    if let Some(recipe) = recipe {
        s.push(format!("recipe:{c}/{recipe}"));
    }
    if let Some(m) = w.opened_by.strip_prefix("matter:") {
        if let Some(process) = process {
            s.push(format!("process:{c}/{process}"));
        }
        s.push(format!("matter:{c}/{m}"));
    }
    s
}

/// The due works a recipe's `daily` keeps back now, with the count and when it starts
/// again: what `cpt work list` and a poll show, so that a standstill has its reason.
/// A work a hold stops is not listed: the hold is why it waits, and it has its own telling.
pub fn waiting(root: &Path, state: &Path, only: Option<&CompartmentId>) -> Result<Vec<Waiting>, crate::CptError> {
    Ok(waiting_with(root, state, only, &the_policy()?, crate::clock::now_unix())?)
}

/// [`waiting`] under the policy given, at `now`.
pub fn waiting_with(root: &Path, state: &Path, only: Option<&CompartmentId>, policy: &crate::autonomy::Policy, now: i64) -> Result<Vec<Waiting>, String> {
    let again = crate::clock::rfc3339(next_day(policy, now));
    let mut out = Vec::new();
    for c in compartments(root)?.iter().filter(|c| only.is_none_or(|o| o == &c.id)) {
        let works = work::load(root, &c.id)?;
        let today_by = handed_today(&works, policy, now);
        for w in works.values().filter(|w| w.due && w.status == Status::Open) {
            let Some(f) = &w.from else { continue };
            let name = f.recipe.split('@').next().unwrap_or_default();
            let Some(daily) = c.label.recipe.get(name).and_then(|r| r.daily) else { continue };
            let used = today_by.get(&f.recipe).copied().unwrap_or(0);
            if used >= daily && crate::autonomy::held(state, &hold_scopes(root, &c.id, w, name)?)?.is_none() {
                out.push(Waiting { compartment: c.id.to_string(), work: w.id.clone(), recipe: f.recipe.clone(), daily, used, again: again.clone() });
            }
        }
    }
    Ok(out)
}

/// Shared work list projection. The CLI qualifies the local id across compartments.
pub fn work_summary(w: &Work, waiting: &[Waiting], limited: Option<&str>) -> Value {
    let c = &w.compartment;
    let standing = w.standing();
    // What keeps a turn that would start by itself from starting now.
    let review_failed = standing == work::Standing::Delivered && w.advice.as_ref().is_some_and(|a| a["error"].is_string());
    let mut waits =
        waiting.iter().find(|x| x.compartment == c.as_str() && x.work == w.id).map(|x| json!({ "daily": x.daily, "used": x.used, "again": x.again }));
    if let Some(until) = limited.as_ref().filter(|_| standing == work::Standing::Due || review_failed) {
        waits.get_or_insert_with(|| json!({}))["limited_until"] = json!(until);
    }
    json!({
        "id": w.id, "compartment": c, "work": w.id, "status": w.status, "stands": standing.word(), "goal": w.goal,
        "recipe": w.from.as_ref().map(|f| f.recipe.clone()), "round": w.handoffs, "rounds": w.from.as_ref().map(|f| f.rounds),
        "advice": w.advice.as_ref().map(|a| a["verdict"].clone()), "last_error": w.last_error,
        "why": w.matter_ended,
        // What the reviewer still wants of a work whose rounds ran out, so the person can
        // give it rounds or finish it.
        "wants": w.rework_note.as_deref().filter(|_| w.rounds_spent()).map(|n| cpt_client::clip(n, 600)),
        "waits": waits,
        "next": w.next_action(),
    })
}

/// What a run does for one work.
enum Job {
    /// Hand it to the agent of this role.
    Hand(String, String),
    /// Ask its recipe's reviewer again about the delivery whose review failed.
    Review(String),
}

/// How long a usage limit keeps the works from their agents when the refusal names no
/// time, or one that cannot be the limit's end (more than [`LIMIT_MOST`] ahead).
const LIMIT_WHILE: i64 = 3600;
/// The longest a named time is waited for: the time of day is read in the policy's `tz`,
/// which may not be the agent's, and a wait must end by itself.
const LIMIT_MOST: i64 = 6 * 3600;

/// When the handoffs go on after a usage limit refused a turn at `now` (unix seconds): the
/// next time the clock of the policy's `tz` shows the time the refusal names, or a while.
fn limit_ends(policy: &crate::autonomy::Policy, limit: &cpt_adapter::UsageLimit, now: i64) -> i64 {
    let ahead = limit.resets.map(|(h, m)| (i64::from(h) * 3600 + i64::from(m) * 60 - policy.local(now)).rem_euclid(86_400));
    now + ahead.filter(|a| *a <= LIMIT_MOST).map_or(LIMIT_WHILE, |a| a.max(60))
}

/// Until when (the log's time) a usage limit keeps this compartment's works from their
/// agents, if one does at `now`: the latest end a refused turn of any of them named. A
/// person who names a work hands it on all the same.
pub fn limited_until(works: &BTreeMap<String, Work>, now: i64) -> Option<String> {
    let ends = works.values().filter_map(|w| w.limited_until.as_deref()).filter(|t| crate::clock::parse(t).is_some_and(|at| at > now));
    ends.max_by_key(|t| crate::clock::parse(t)).map(str::to_owned)
}

/// What takes a work whose rounds ran out further.
fn more_rounds_hint(id: &str) -> String {
    format!("cpt work rounds {id} --more <n> --reason <text> gives it more (a person, or a rework rule with what = [\"rounds\"]); or finish it by hand")
}

/// Sent back with no round left: nothing takes the work further by itself, so the person is
/// told, once for these rounds. `cpt work list` says it too: a queue that cannot be written
/// stops nothing.
fn tell_rounds_spent(w: &Work, place: &Place, state: &Path) {
    let Some(f) = w.from.as_ref().filter(|_| w.rounds_spent()) else { return };
    let (c, id) = (&place.compartment, &w.id);
    let why = match w.rework_note.as_deref().is_some_and(|n| n.starts_with(BEFORE_REVIEW_NOTE)) {
        true => "a run cpt made before its review still fails (cpt work list shows what it said)",
        false => "its reviewer still has concerns (cpt work list shows them)",
    };
    let title = format!("work {id} used its {} rounds and {why}: {}", f.rounds, more_rounds_hint(id));
    let _ = crate::queue::inform_once(&place.root, state, c, &crate::queue::rounds_subject(c, id, w.handoffs), &title, crate::clock::now_unix());
}

/// A turn the agent's plan refused for its usage limit: say in the handoff's record until
/// when no agent of the compartment is started by itself, and tell the person once.
fn note_limit(h: &mut Handed, place: &Place, state: &Path, policy: &crate::autonomy::Policy) {
    let (Some(limit), Some(error)) = (h.limit.take(), h.error.clone()) else { return };
    let now = crate::clock::now_unix();
    let until = crate::clock::rfc3339(limit_ends(policy, &limit, now));
    let c = &place.compartment;
    let title = format!("{c}: its agent's usage limit is reached ({}): no work is handed on by itself until {until}", cpt_client::clip(&error, 200));
    // The record and `cpt work list` say it too: a queue that cannot be written stops nothing.
    let _ = crate::queue::inform_once(&place.root, state, c, &format!("limit:{c}:{until}"), &title, now);
    h.limited_until = Some(until);
}

/// [`run`] under the policy given.
pub fn run_with(
    root: &Path,
    state: &Path,
    only: Option<&CompartmentId>,
    pick: Pick,
    agent: &dyn Agent,
    by: &str,
    policy: &crate::autonomy::Policy,
) -> Result<Vec<Ran>, crate::CptError> {
    let all = compartments(root)?;
    let targets: Vec<&Compartment> = all.iter().filter(|c| only.is_none_or(|o| o == &c.id)).collect();
    if let (Some(o), true) = (only, targets.is_empty()) {
        return Err(crate::CptError::not_found(format!("'{o}' is not an active compartment of this tree")));
    }
    let mut out = Vec::new();
    for c in targets {
        let place = Place { compartment: c.id.clone(), dir: c.dir.clone(), root: root.to_path_buf() };
        // The lock first, then what is due: another runner's handoffs are seen.
        let Some(_held) = lock(state, &c.id)? else {
            if matches!(pick, Pick::These(..)) {
                return Err(format!("another cpt work run is handing on {}'s works: try again when it ends", c.id).into());
            }
            continue;
        };
        let works = work::load(root, &c.id)?;
        let num = |id: &str| id.trim_start_matches('w').parse::<u64>().unwrap_or(u64::MAX);
        let chosen: Vec<Job> = match &pick {
            // The agent's plan refused a turn for its usage limit: no agent of the compartment
            // is started by itself until then ([`limited_until`] is what `cpt work list` shows).
            Pick::Due(_) if limited_until(&works, crate::clock::now_unix()).is_some() => Vec::new(),
            Pick::Due(n) => {
                // Per recipe, how many were handed on today: `daily` bounds it when written.
                let mut today_by = handed_today(&works, policy, crate::clock::now_unix());
                let mut due: Vec<&Work> = works.values().filter(|w| w.due && w.status == Status::Open).collect();
                due.sort_by_key(|w| num(&w.id));
                // First the deliveries whose review failed (no answer, a usage limit): the
                // reviewer is asked again, a bounded number of times. Without it such a work
                // waits for a person though nothing is wrong with it.
                let mut v: Vec<Job> = Vec::new();
                for w in works.values().filter(|w| cpt_work::handoff::review_failed(w)) {
                    let name = w.from.as_ref().and_then(|f| f.recipe.split('@').next()).unwrap_or_default();
                    if v.len() < *n && crate::autonomy::held(state, &hold_scopes(root, &c.id, w, name)?)?.is_none() {
                        v.push(Job::Review(w.id.clone()));
                    }
                }
                for w in due {
                    let Some(f) = &w.from else { continue };
                    let Some(role) = f.run.clone().or_else(|| f.orchestrate.clone()) else { continue };
                    let name = f.recipe.split('@').next().unwrap_or_default();
                    // A hold stops the automatic handoffs in its scope (read again in
                    // `hand_one`: the works before this one may run for long).
                    if crate::autonomy::held(state, &hold_scopes(root, &c.id, w, name)?)?.is_some() {
                        continue;
                    }
                    // No `daily`: no daily limit ([`waiting`] tells the works one keeps back).
                    let daily = c.label.recipe.get(name).and_then(|r| r.daily);
                    let used = today_by.entry(f.recipe.clone()).or_default();
                    if daily.is_some_and(|d| *used >= d) || v.len() >= *n {
                        continue;
                    }
                    *used += 1;
                    v.push(Job::Hand(w.id.clone(), role));
                }
                v
            }
            Pick::These(ids, role) => {
                let mut v: Vec<Job> = Vec::new();
                for id in ids.iter() {
                    // `company-b:w3`, as intake prints it, or `w3`.
                    let id = match id.split_once(':') {
                        Some((cc, i)) if cc == c.id.as_str() => i,
                        Some((cc, _)) => return Err(format!("{id} is a work of '{cc}', not of '{}'", c.id).into()),
                        None => id.as_str(),
                    };
                    if v.iter().any(|j| matches!(j, Job::Hand(x, _) if x == id)) {
                        continue;
                    }
                    let w = works.get(id).ok_or_else(|| crate::CptError::not_found(format!("no work {id} in compartment '{}'", c.id)))?;
                    // Asked by name: what cannot go is said now, before any agent starts.
                    if w.status != Status::Open {
                        return Err(format!("{id} is {}; only open work is handed on", format!("{:?}", w.status).to_lowercase()).into());
                    }
                    if let Some(f) = w.from.as_ref().filter(|f| w.handoffs >= f.rounds) {
                        return Err(format!("{id} used its {} rounds (rounds = {}): {}", w.handoffs, f.rounds, more_rounds_hint(id)).into());
                    }
                    let r = role
                        .map(str::to_owned)
                        .or_else(|| w.from.as_ref().and_then(|f| f.run.clone().or_else(|| f.orchestrate.clone())))
                        .ok_or_else(|| format!("{id} names no role to run as: give --role <role>"))?;
                    c.label.role(&r)?;
                    v.push(Job::Hand(id.to_owned(), r));
                }
                v
            }
        };
        let auto = matches!(pick, Pick::Due(_));
        for job in chosen {
            let (id, role, ran) = match job {
                Job::Hand(id, role) => {
                    let ran = hand_one(&place, c, state, policy, &id, &role, agent, by, auto);
                    (id, role, ran)
                }
                Job::Review(id) => {
                    let ran = review_again(&place, c, state, policy, &id, agent, by);
                    (id, String::new(), ran)
                }
            };
            match ran {
                Ok(Some(r)) => out.push(r),
                // Held since it was chosen: not started, nothing recorded, still due.
                Ok(None) => {}
                Err(e) => out.push(Ran {
                    compartment: c.id.to_string(),
                    work: id,
                    recipe: None,
                    round: 0,
                    handed: Handed { role, error: Some(e), ..Default::default() },
                    outcome: "error",
                    status: Status::Open,
                    advice: None,
                    decided: None,
                }),
            }
        }
    }
    Ok(out)
}

impl Ran {
    /// A handoff that could not start at all (no compartments to read, a lock that failed).
    pub fn failed(e: String) -> Self {
        Ran {
            compartment: String::new(),
            work: String::new(),
            recipe: None,
            round: 0,
            handed: Handed { error: Some(e), ..Default::default() },
            outcome: "error",
            status: Status::Open,
            advice: None,
            decided: None,
        }
    }
}

/// How the note of a rule's rework starts; the reviewer's words follow it.
const SENT_BACK: &str = "sent back by rule ";
/// How much of the reviewer's words goes into the log with such a note.
const NOTE_IN_LOG: usize = 1500;

/// The note a rule's rework records: the start of the reviewer's words, and that there is
/// more when there is. The log keeps no more of an advice, which quotes the work.
fn sent_back_note(rule: &str, advice: &str) -> String {
    let start: String = advice.chars().take(NOTE_IN_LOG).collect();
    let more = if start.len() < advice.len() { "\n[cut here in the log]" } else { "" };
    format!("{SENT_BACK}{rule}: the reviewer's concerns follow.\n{start}{more}")
}

/// The work as its agent is told of it: after a rule sent it back, with all the reviewer
/// said, from where cpt keeps it, not the start that is in the log. An agent cannot answer
/// a concern it was not shown, and not answering costs the work a round. When the kept text
/// is gone or changed, the start is what is left (and says that it was cut).
fn with_whole_note(mut w: Work, state: &Path, c: &CompartmentId) -> Work {
    let told = w.rework_note.as_deref().filter(|n| n.starts_with(SENT_BACK)).and_then(|n| n.split_once('\n'));
    if let (Some((head, start)), Some(Ok(whole))) = (told, w.advice.as_ref().map(|a| work::advice_text(state, c, a))) {
        // Only the advice this note was made of.
        if whole.starts_with(start.trim_end_matches("\n[cut here in the log]")) {
            w.rework_note = Some(format!("{head}\n{whole}"));
        }
    }
    w
}

/// The hashes of a work's artifacts now (None: not there).
fn artifact_hashes(w: &Work) -> Vec<Option<String>> {
    w.criteria
        .iter()
        .filter_map(|c| match c {
            Criterion::Artifact(p) => Some(work::read_artifact(p).ok().map(|b| crate::audit::sha256_hex(&b))),
            _ => None,
        })
        .collect()
}

/// Hand one work on: read again under the lock, so what another runner did is seen.
/// `auto`: chosen by a poll, not named by a person. The holds are then read again too,
/// just before the agent starts: `None` when one applies (nothing is recorded: the work
/// stays open and due, and no round and no daily run is used).
#[allow(clippy::too_many_arguments)]
fn hand_one(
    place: &Place,
    c: &Compartment,
    state: &Path,
    policy: &crate::autonomy::Policy,
    id: &str,
    role: &str,
    agent: &dyn Agent,
    by: &str,
    auto: bool,
) -> Result<Option<Ran>, String> {
    let w = with_whole_note(work::show(place, id)?, state, &c.id);
    // A hold placed since the works were chosen (the agents of the works before this one
    // may have run for long) stops an automatic handoff here, before anything else is
    // looked at or recorded: a held work is passed over, whatever else is true of it.
    // A work a person names goes on as before. The hold is not read again after this: an
    // agent that has started is not stopped, and its delivery is reviewed as any.
    if let (true, Some(f)) = (auto, &w.from) {
        let name = f.recipe.split('@').next().unwrap_or_default();
        if crate::autonomy::held(state, &hold_scopes(&place.root, &c.id, &w, name)?)?.is_some() {
            return Ok(None);
        }
    }
    // So does a usage limit that refused the turn of a work before this one, in this run.
    if auto && limited_until(&work::load(&place.root, &c.id)?, crate::clock::now_unix()).is_some() {
        return Ok(None);
    }
    if w.status != Status::Open {
        return Err(format!("{id} is {}; only open work is handed on", format!("{:?}", w.status).to_lowercase()));
    }
    if let Some(f) = &w.from {
        if w.handoffs >= f.rounds {
            return Err(format!("{id} used its {} rounds: {}", w.handoffs, more_rounds_hint(id)));
        }
        // What the agent would read first: an item a filter holds goes to no agent.
        if let (Some(item), Some(config)) = (f.item.as_ref().filter(|i| c.dir.join(i).is_file()), cpt_client::env::config_dir()) {
            let o = crate::filter::item(&place.root, &config, state, &c.id, &c.dir, item)?;
            if let Some(why) = crate::filter::person_only(Some(&o)) {
                return Err(format!("{id} is not handed on: its item {item}: {why}"));
            }
        }
    }
    // The label may have lost the role since the work was opened.
    if let Err(e) = c.label.role(role) {
        let h = Handed { role: role.to_owned(), error: Some(e), ..Default::default() };
        work::handoff(place, id, &h, by)?;
        return Ok(Some(Ran {
            compartment: c.id.to_string(),
            work: id.to_owned(),
            recipe: w.from.as_ref().map(|f| f.recipe.clone()),
            // No agent started: no round is used.
            round: w.handoffs,
            handed: h,
            outcome: "error",
            status: w.status,
            advice: None,
            decided: None,
        }));
    }
    // Rework continues the conversation, with the same role only.
    let continuing = w.conversation.is_some() && w.reworks > 0 && w.last_role.as_deref() == Some(role);
    let ext = format!("work:{}/{}", c.id, id);
    let before = artifact_hashes(&w);
    // The recipe's orchestrator (unless a person named another role for this work):
    // it plans, cpt runs the steps of the team.
    let orchestrated = w.from.as_ref().and_then(|f| f.orchestrate.as_deref()).filter(|o| *o == role).and_then(|o| {
        let name = w.from.as_ref()?.recipe.split('@').next()?.to_owned();
        let r = c.label.recipe.get(&name)?;
        Some((o.to_owned(), r.team.clone(), r.steps))
    });
    let mut stopped = false;
    let input_state = work::input::observe(place, &w);
    let mut h = match orchestrated {
        Some((o, team, steps)) => match crate::orchestrate::run(place, c, state, &w, &o, &team, steps, agent, by) {
            Ok(x) => {
                stopped = x.mode == "ended";
                x.handed
            }
            Err(e) => Handed { role: o, error: Some(e), ..Default::default() },
        },
        None => {
            // What the person said and answered about it comes with the task, apart from it; and
            // when a key refused the write that brought the matter back here, its words go with
            // the task, as the reader's.
            let task = format!(
                "{}{}{}",
                task_of(&w, continuing),
                crate::on_record::for_next_task(&place.root, state, &w)?,
                crate::matter::reader_note(&place.root, state, &c.id, &w).unwrap_or_default()
            );
            agent.ask(&c.dir, role, w.conversation.as_deref().filter(|_| continuing), &task, &ext)
        }
    };
    h.role = role.to_owned();
    h.input_state = input_state;
    note_limit(&mut h, place, state, policy);
    work::handoff(place, id, &h, by)?;
    // What counts is what is there, even after an error (a timeout after the files were
    // written): settle, and keep the error.
    let outcome = match settle(place, id, &before, by)? {
        "delivered" => "delivered",
        other if h.error.is_some() => {
            let _ = other;
            "error"
        }
        other => other,
    };
    // Its matter ended (while the agent ran, or before a person named the work): the turn
    // is not cut off and what it wrote stays, delivered as any. But nobody waits for it,
    // so no reviewing agent is started and no rule gives a verdict: the review is a person's.
    let ended = work::show(place, id)?.matter_ended;
    // Delivered: the recipe's reviewer reads it, in a conversation of its own.
    let mut advice = None;
    let mut sent_back = None;
    if let (true, None, Some(rr)) = (outcome == "delivered", &ended, w.from.as_ref().and_then(|f| f.review.clone())) {
        let r = checked_review(place, c, state, policy, id, rr, agent, by)?;
        (advice, sent_back) = (r.advice, r.sent_back);
    }
    let mut decided = None;
    if let Some(name) = w.from.as_ref().and_then(|f| f.recipe.split('@').next()) {
        // A turn the usage limit refused says nothing of the recipe: it is no failure for
        // the breaker, and the wait for the limit is what stops the handoffs. Nor does a
        // round whose steps cpt stopped because its matter ended.
        let tripped = match outcome != "delivered" && (h.limited_until.is_some() || stopped) {
            true => None,
            false => crate::autonomy::handoff_outcome(&place.root, state, policy, c.id.as_str(), name, outcome == "delivered")?,
        };
        if let Some(scope) = tripped {
            decided = Some(json!({ "breaker": scope }));
        }
        if outcome == "delivered" {
            decided = Some(match (&ended, &sent_back) {
                (Some(why), _) => json!({ "as": "person", "why": why }),
                (None, Some(why)) => json!({ "as": BEFORE_REVIEW_BY, "verdict": "rework", "why": why }),
                (None, None) => delegated_verdict(place, state, policy, id, false, false)?,
            });
        }
    }
    let now = work::show(place, id)?;
    tell_rounds_spent(&now, place, state);
    Ok(Some(Ran {
        compartment: c.id.to_string(),
        work: id.to_owned(),
        recipe: w.from.as_ref().map(|f| f.recipe.clone()),
        round: now.handoffs,
        handed: h,
        outcome,
        status: now.status,
        advice,
        decided,
    }))
}

/// The recipe's reviewer (role `rr`) reads the delivered work `id`, in a conversation of its
/// own, and its advice is recorded: what it handed back, and the work's advice then.
#[allow(clippy::too_many_arguments)]
fn review(
    place: &Place,
    c: &Compartment,
    state: &Path,
    policy: &crate::autonomy::Policy,
    id: &str,
    rr: String,
    agent: &dyn Agent,
    by: &str,
    ran: &[Value],
) -> Result<(Handed, Option<Value>), String> {
    let token = work::verdict_token()?;
    let ext = format!("work:{}/{id}:review", c.id);
    let w = work::show(place, id)?;
    let name = w.from.as_ref().and_then(|f| f.recipe.split('@').next()).unwrap_or_default();
    let after = c.label.recipe.get(name).and_then(|r| r.after_review.clone());
    let mut a = match c.label.role(&rr) {
        Ok(_) => {
            // The reviewer is told what is on record, or that nothing is.
            let record = crate::on_record::of_work(&place.root, state, &w)?;
            let record = record.text(&format!("work {id}"));
            agent.ask(&c.dir, &rr, None, &review_task_of(&w, &token, ran, after.as_deref(), &record), &ext)
        }
        Err(e) => Handed { error: Some(e), ..Default::default() },
    };
    note_limit(&mut a, place, state, policy);
    // It answered, with no verdict cpt can read: the same reviewer is asked once, in the
    // same conversation, for the verdict alone. What it says then is not guessed at.
    let again = match (&a.error, a.conversation.as_deref()) {
        (None, Some(conversation)) if work::verdict_of(&a.answer, &token, false).is_none() => {
            let mut again = agent.ask(&c.dir, &rr, Some(conversation), &verdict_task_of(&token), &ext);
            note_limit(&mut again, place, state, policy);
            // The advice's row is the first ask's: a failure or a limit met by the second is
            // kept in it, or the review would not be asked again later.
            a.error = again.error.clone();
            a.limited_until = again.limited_until.clone();
            Some(again)
        }
        _ => None,
    };
    a.role = rr;
    work::advise_asked(place, state, id, &a, &token, again.as_ref(), by)?;
    Ok((a, work::show(place, id)?.advice))
}

/// Ask the reviewer again about a delivery whose review failed, then let the policy decide
/// as after a handoff. Read again under the lock: `None` when it no longer waits for that
/// (a person reviewed it, its matter ended, a hold applies).
fn review_again(
    place: &Place,
    c: &Compartment,
    state: &Path,
    policy: &crate::autonomy::Policy,
    id: &str,
    agent: &dyn Agent,
    by: &str,
) -> Result<Option<Ran>, String> {
    let w = work::show(place, id)?;
    let Some(f) = w.from.as_ref().filter(|_| cpt_work::handoff::review_failed(&w)) else { return Ok(None) };
    let (Some(rr), name) = (f.review.clone(), f.recipe.split('@').next().unwrap_or_default()) else { return Ok(None) };
    let limited = limited_until(&work::load(&place.root, &c.id)?, crate::clock::now_unix()).is_some();
    if limited || crate::autonomy::held(state, &hold_scopes(&place.root, &c.id, &w, name)?)?.is_some() {
        return Ok(None);
    }
    let Reviewed { handed, advice, sent_back } = checked_review(place, c, state, policy, id, rr, agent, by)?;
    let decided = match sent_back {
        Some(why) => json!({ "as": BEFORE_REVIEW_BY, "verdict": "rework", "why": why }),
        None => delegated_verdict(place, state, policy, id, false, false)?,
    };
    let now = work::show(place, id)?;
    tell_rounds_spent(&now, place, state);
    Ok(Some(Ran {
        compartment: c.id.to_string(),
        work: id.to_owned(),
        recipe: Some(f.recipe.clone()),
        round: now.handoffs,
        outcome: if handed.error.is_some() { "error" } else { "reviewed" },
        handed,
        status: now.status,
        advice,
        decided: Some(decided),
    }))
}

/// Reconsider a reviewed delivery without running another agent or accepting caller-supplied advice.
pub fn review_delivered(place: &Place, state: &Path, policy: &crate::autonomy::Policy, id: &str) -> Result<Value, String> {
    let _run = lock(state, &place.compartment)?.ok_or("a handoff is in progress")?;
    let c = compartments(&place.root)?.into_iter().find(|c| c.id == place.compartment && c.dir == place.dir).ok_or("review requires an active compartment")?;
    crate::expiry::allows_now(&place.root, &c.label, crate::expiry::Use::Any)?;
    delegated_verdict(place, state, policy, id, true, false)
}

/// From the tick: [`review_delivered`] for every delivery left waiting (a hold since lifted,
/// a rule written after it came) that a live rule with `review_waiting = true` takes now.
/// Nothing is recorded for the others, so a poll where nothing changed writes nothing: no
/// shadow decision, no day's count used. Without such a rule, the person reviews as before.
pub fn review_delivered_by_rules(root: &Path, state: &Path, policy: &crate::autonomy::Policy) -> Result<Vec<Value>, String> {
    if !policy.rules.iter().any(|e| e.rule.review_waiting && e.rule.mode == crate::autonomy::Mode::Live) {
        return Ok(Vec::new());
    }
    let compartments = compartments(root)?;
    review_delivered_by_rules_in(root, state, policy, &compartments)
}

/// [`review_delivered_by_rules`], using compartments the caller already found. Each label
/// is read again before its deliveries are reconsidered.
pub fn review_delivered_by_rules_in(
    root: &Path,
    state: &Path,
    policy: &crate::autonomy::Policy,
    compartments: &[crate::intake::Compartment],
) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    if !policy.rules.iter().any(|e| e.rule.review_waiting && e.rule.mode == crate::autonomy::Mode::Live) {
        return Ok(out);
    }
    for c in crate::intake::active_now(root, compartments) {
        if crate::expiry::allows_now(root, &c.label, crate::expiry::Use::Any).is_err() {
            continue;
        }
        let place = Place { compartment: c.id.clone(), dir: c.dir.clone(), root: root.to_path_buf() };
        for w in work::load(root, &c.id)?.values().filter(|w| reconsiderable(w)) {
            let Some(_run) = lock(state, &c.id)? else { break };
            match delegated_verdict(&place, state, policy, &w.id, true, true) {
                Ok(d) if d["as"] == "live" => out.push(json!({ "decision": "review", "compartment": c.id.as_str(), "work": w.id, "result": d })),
                Ok(_) => {}
                Err(e) => out.push(json!({ "decision": "review", "compartment": c.id.as_str(), "work": w.id, "error": e })),
            }
        }
    }
    Ok(out)
}

/// A delivery a `review_delivered` rule could decide: its recipe's reviewer answered ok or
/// concerns without error, and its artifacts are as delivered.
fn reconsiderable(w: &Work) -> bool {
    cpt_work::handoff::reviewer_answered(w) && work::artifact_gaps(w).is_empty()
}

/// The verdict on a delivered work, when the person's policy delegates it: accept when the
/// reviewer said ok (or as the rule says), send back when it had concerns. Otherwise, and
/// in the shadow, the person reviews as before. `live_only`: decide only when a live rule
/// takes it now, recording nothing otherwise (`null`).
fn delegated_verdict(
    place: &Place,
    state: &Path,
    policy: &crate::autonomy::Policy,
    id: &str,
    review_delivered: bool,
    live_only: bool,
) -> Result<Value, String> {
    use crate::autonomy::{consider, decide, Ask, Considered, Mode, Outcome};
    let acceptance = work::lock_acceptance(place, id)?;
    let w = work::show(place, id)?;
    if w.status != Status::Delivered || w.matter_ended.is_some() {
        return Err("only delivered work in an active matter or outside a matter can be reviewed".into());
    }
    let recipe = w.from.as_ref().and_then(|f| f.recipe.split('@').next()).ok_or("only recipe work can be delegated")?;
    let reviewed = w.from.as_ref().is_some_and(|f| f.review.is_some());
    let word = w.advice.as_ref().map(|a| a["verdict"].as_str().unwrap_or("none").to_owned());
    let advice = if reviewed { Some(word.clone().unwrap_or_else(|| "none".into())) } else { None };
    if review_delivered && (!matches!(advice.as_deref(), Some("ok" | "concerns")) || w.advice.as_ref().is_none_or(|a| !a["error"].is_null())) {
        return Err("a current, successful recipe review is required".into());
    }
    if review_delivered {
        let gaps = work::artifact_gaps(&w);
        if !gaps.is_empty() {
            return Err(format!("cannot reuse review for {id}: {}", gaps.join("; ")));
        }
    }
    let subject = format!("{}:{id}", place.compartment);
    let rework = advice.as_deref() == Some("concerns");
    // A check to run or a question to answer is the person's, so no rule accepts it.
    if !rework && w.pending_review().next().is_some() {
        return Ok(json!({ "as": "person", "why": "a check or a question waits for the person" }));
    }
    let what = if rework { "rework" } else { "accept" };
    let ask = Ask {
        decision: what,
        compartment: place.compartment.as_str(),
        recipe: Some(recipe),
        review_delivered,
        source: None,
        subject: &subject,
        what,
        advice: advice.as_deref(),
        ..Default::default()
    };
    let now = crate::clock::now_unix();
    // The rule that would decide must have opted in (`review_waiting`): an earlier rule that
    // did not keeps the delivery the person's, as before.
    let opted_in = |id: &str| policy.rules.iter().any(|e| e.id == id && e.rule.review_waiting);
    if live_only && !matches!(consider(state, policy, &ask, now)?, Considered::Rule(r) if r.mode == Mode::Live && opted_in(&r.rule)) {
        return Ok(Value::Null);
    }
    let o = decide(&place.root, state, policy, &ask, now)?;
    if let Outcome::Live { by, rule, .. } = &o {
        if rework {
            let text = w.advice.as_ref().map(|a| work::advice_text(state, &place.compartment, a).unwrap_or_default()).unwrap_or_default();
            work::verdict_locked(place, id, Verdict::Rework, &sent_back_note(rule, &text), by, &acceptance)?;
        } else {
            work::verdict_locked(place, id, Verdict::Accept, &format!("accepted by rule {rule}"), by, &acceptance)?;
        }
    }
    serde_json::to_value(&o).map_err(|e| e.to_string())
}

/// After the agent's turn: what is there is what counts, not what the agent said. cpt
/// hashes the artifacts and delivers the work when every one is there and the agent wrote
/// something: one at least differs from before its turn (a file left from an earlier
/// work or the delivery sent back is not a new delivery).
fn settle(place: &Place, id: &str, before: &[Option<String>], by: &str) -> Result<&'static str, String> {
    let w = work::show(place, id)?;
    if w.status != Status::Open {
        return Ok("delivered");
    }
    let now = artifact_hashes(&w);
    if now.iter().any(Option::is_none) {
        return Ok("no_evidence");
    }
    if now.as_slice() == before {
        return Ok("unchanged");
    }
    for (i, c) in w.criteria.iter().enumerate() {
        if let Criterion::Artifact(p) = c {
            let fresh = w.evidence.get(&i).and_then(|e| e.sha256.clone()) == work::read_artifact(p).ok().map(|b| crate::audit::sha256_hex(&b));
            if !fresh {
                work::evidence(place, id, i, "recorded by cpt after the agent's turn", by)?;
            }
        }
    }
    let w = work::show(place, id)?;
    if !work::artifact_gaps(&w).is_empty() {
        return Ok("no_evidence");
    }
    // Someone changed the files since the rework, and the agent put them back as they were.
    if w.as_sent_back() {
        return Ok("unchanged");
    }
    work::deliver(place, id, "delivered by cpt after the agent's turn: its artifacts are written", by)?;
    Ok("delivered")
}

/// How the works of each recipe version went: what to look at when changing a recipe or
/// its role's instructions. `since`: only works opened at or after that audit log line (as
/// `cpt audit show` and `follow` number them), to compare before and after a change.
pub fn stats(root: &Path, only: Option<&CompartmentId>, since: Option<u64>) -> Result<Vec<Value>, String> {
    let usage = crate::usage::report(root, None, &["compartment", "work"], None, None)?;
    stats_with_usage(root, only, since, &usage)
}

pub(crate) fn stats_with_usage(root: &Path, only: Option<&CompartmentId>, since: Option<u64>, usage: &[crate::usage::Row]) -> Result<Vec<Value>, String> {
    let tokens: BTreeMap<_, _> = usage
        .iter()
        .filter_map(|r| {
            let total = r.tokens.all_input().saturating_add(r.tokens.output);
            Some(((r.key.get("compartment")?.as_str(), r.key.get("work")?.as_str()), total))
        })
        .collect();
    #[derive(Default)]
    struct S {
        seconds: u64,
        timed: u32,
        tokens: u64,
        metered: u32,
        human_reviews: u64,
        human_accepts: u64,
        opened: u32,
        open: u32,
        due: u32,
        delivered: u32,
        accepted: u32,
        first_time: u32,
        rejected: u32,
        reworks: u32,
        handoffs: u32,
        failed_handoffs: u32,
        stuck: Vec<String>,
        notes: Vec<String>,
        advised: u32,
        concerns: u32,
    }
    let mut rows = Vec::new();
    for c in compartments(root)?.iter().filter(|c| only.is_none_or(|o| o == &c.id)) {
        let mut by: BTreeMap<String, S> = BTreeMap::new();
        for w in work::load(root, &c.id)?.into_values().filter(|w| since.is_none_or(|l| w.opened_seq() + 1 >= l)) {
            let key = w.from.as_ref().map(|f| f.recipe.clone()).unwrap_or_else(|| "(by hand)".into());
            let s = by.entry(key).or_default();
            s.opened += 1;
            s.human_reviews += u64::from(w.human_reviews);
            s.human_accepts += u64::from(w.human_accepts);
            if matches!(w.status, Status::Accepted | Status::Rejected) {
                if let Some((start, end)) = w.opened_at.zip(w.decided_at).filter(|(a, b)| b >= a) {
                    s.seconds = s.seconds.saturating_add((end - start) as u64);
                    s.timed += 1;
                }
                let key = format!("{}/{}", c.id, w.id);
                if let Some(&n) = tokens.get(&(c.id.as_str(), key.as_str())).filter(|n| **n > 0) {
                    s.tokens = s.tokens.saturating_add(n);
                    s.metered += 1;
                }
            }
            s.reworks += w.reworks;
            s.handoffs += w.handoffs;
            s.failed_handoffs += u32::from(w.last_error.is_some());
            if let Some(a) = &w.advice {
                s.advised += 1;
                s.concerns += u32::from(a["verdict"] == "concerns");
            }
            match w.status {
                Status::Open => {
                    s.open += 1;
                    let standing = w.standing();
                    s.due += u32::from(standing == work::Standing::Due);
                    if standing == work::Standing::Stuck {
                        s.stuck.push(w.id.clone());
                    }
                }
                Status::Delivered => s.delivered += 1,
                Status::Accepted => {
                    s.accepted += 1;
                    s.first_time += u32::from(w.reworks == 0);
                }
                Status::Rejected => s.rejected += 1,
            }
            for n in w.notes.iter().filter(|n| n.starts_with("verdict ")) {
                s.notes.push(format!("{}: {n}", w.id));
            }
        }
        for (recipe, s) in by {
            let current_recipe =
                recipe.split_once('@').is_some_and(|(name, version)| c.label.recipe.get(name).is_some_and(|r| version == r.version.to_string()));
            let decided = s.accepted + s.rejected;
            let rate = |n: u32| if decided == 0 { Value::Null } else { json!((n as f64 / decided as f64 * 100.0).round() / 100.0) };
            let skip = s.notes.len().saturating_sub(10);
            rows.push(json!({
                "compartment": c.id, "recipe": recipe, "current_recipe": current_recipe, "opened": s.opened, "open": s.open, "due": s.due,
                "delivered": s.delivered, "waiting_review": s.delivered, "accepted": s.accepted, "rejected": s.rejected,
                "accepted_first_time": rate(s.first_time), "accepted_share": rate(s.accepted),
                "reworks": s.reworks, "handoffs": s.handoffs, "handoffs_failed_last": s.failed_handoffs,
                "stuck": s.stuck, "review_notes": s.notes[skip..],
                "timed":s.timed,"metered":s.metered,
                "mean_seconds":(s.timed>0).then(||s.seconds as f64/f64::from(s.timed)),
                "mean_tokens":(s.metered>0).then(||s.tokens as f64/f64::from(s.metered)),
                "human_reviews_after_ok":s.human_reviews,"human_accepts_after_ok":s.human_accepts,
                "advised": s.advised, "advice_concerns": s.concerns,
            }));
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    /// A delivery of a recipe with a reviewer, as the log folds it, with no advice yet.
    fn delivered(criteria: serde_json::Value) -> super::Work {
        let row = |kind: &str, mut v: serde_json::Value| {
            v["access"] = "work".into();
            v["compartment"] = "b".into();
            v["work"] = "w1".into();
            v["event"] = kind.into();
            v
        };
        let open = row("open", serde_json::json!({"seq":1,"hash":"h","criteria":criteria,"recipe":"r@1","run_as":"writer","review_by":"reviewer","rounds":2}));
        let c = crate::CompartmentId::new("b").unwrap();
        cpt_work::work::fold(&c, [open, row("deliver", serde_json::json!({}))]).unwrap().remove("w1").unwrap()
    }

    #[test]
    fn a_delivery_is_reconsiderable_when_its_reviewer_answered_and_its_artifacts_are_as_delivered() {
        let mut w = delivered(serde_json::json!([{"kind":"ask","spec":"done?"}]));
        assert!(!super::reconsiderable(&w), "no advice yet");
        for (verdict, ok) in [("ok", true), ("concerns", true), ("none", false)] {
            w.advice = Some(serde_json::json!({"error":null,"verdict":verdict}));
            assert_eq!(super::reconsiderable(&w), ok, "{verdict}");
        }
        let mut v = w.clone();
        v.advice = Some(serde_json::json!({"verdict":"ok"}));
        assert!(super::reconsiderable(&v), "no error written is none");
        v.advice = Some(serde_json::json!({"error":"no answer","verdict":"ok"}));
        assert!(!super::reconsiderable(&v), "the review failed");
        let mut v = w.clone();
        v.matter_ended = Some("abandoned".into());
        assert!(!super::reconsiderable(&v));
        let mut v = w.clone();
        v.from.as_mut().unwrap().review = None;
        assert!(!super::reconsiderable(&v));
        let mut v = w.clone();
        v.status = super::Status::Accepted;
        assert!(!super::reconsiderable(&v));
        // An artifact without evidence is not as delivered.
        let t = tempfile::tempdir().unwrap();
        let mut a = delivered(serde_json::json!([{"kind":"artifact","spec":t.path().join("a.txt")}]));
        a.advice = w.advice.clone();
        assert!(!super::reconsiderable(&a));
    }

    #[test]
    fn a_usage_limit_ends_at_the_time_it_names_in_the_policys_zone_or_after_a_while() {
        let at = |s: &str| crate::clock::parse(s).unwrap();
        let ends = |p: &crate::autonomy::Policy, resets, now| super::limit_ends(p, &cpt_adapter::UsageLimit { resets }, now);
        let (utc, now) = (crate::autonomy::Policy::default(), at("2026-12-12T15:10:00Z"));
        assert_eq!(ends(&utc, Some((16, 0)), now), at("2026-12-12T16:00:00Z"));
        assert_eq!(ends(&utc, Some((1, 30)), at("2026-12-12T23:00:00Z")), at("2026-12-13T01:30:00Z"), "past midnight");
        assert_eq!(ends(&utc, None, now), now + 3600, "no time named: a while");
        // More than six hours ahead is not this limit's end (a clock of another zone): a while.
        assert_eq!(ends(&utc, Some((14, 0)), now), now + 3600);
        assert_eq!(ends(&utc, Some((15, 10)), now), now + 60, "the minute it names is now: not at once");
        // The time of day is the policy's `tz`.
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("autonomy.toml"), "tz = \"+09:00\"\n").unwrap();
        let tokyo = crate::autonomy::load(t.path()).unwrap();
        assert_eq!(ends(&tokyo, Some((16, 0)), at("2026-12-12T06:10:00Z")), at("2026-12-12T07:00:00Z"));
    }

    #[test]
    fn the_next_day_starts_at_the_zones_midnight_across_a_change_of_offset() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("autonomy.toml"), "tz = \"America/New_York\"\n").unwrap();
        let p = crate::autonomy::load(t.path()).unwrap();
        let at = |s: &str| crate::clock::parse(s).unwrap();
        // 01:00 on the day summer time ends (06:00 UTC): that day has 25 hours.
        assert_eq!(super::next_day(&p, at("2026-11-01T05:00:00Z")), at("2026-11-02T05:00:00Z"));
        assert_eq!(super::next_day(&p, at("2026-07-01T12:00:00Z")), at("2026-07-02T04:00:00Z"));
        assert_eq!(super::next_day(&crate::autonomy::Policy::default(), at("2026-07-01T12:00:00Z")), at("2026-07-02T00:00:00Z"));
    }
}
