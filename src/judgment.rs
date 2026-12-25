//! Judgments: what a key (a read-only role's agent, or a judge program) said before a rule
//! decided, and the advice on a work, kept as typed records and compared with what the
//! person decided later.
//!
//! * **Typed.** A judgment is `bool`, `score` (0..1, passing at the judge's `pass_at`) or
//!   `choice` (one of the judge's `options`, passing when in its `pass`). Keys that are roles
//!   answer OK or not (bool); judge programs (`<config>/judges.toml`, `cpt.judgment/1`) may
//!   answer any of the three, with a confidence and a reason.
//! * **Recorded.** Every judgment is an audit line (`"access": "judgment"`): who judged,
//!   what (decision, subject), the hash of what it read, the value, whether it passed.
//! * **Compared.** When the person later decides the same subject (delivers or withdraws a
//!   write, sends or withdraws a message, accepts or sends back a work), the judgment is
//!   settled: it agreed, or it was a false OK (said yes, the person said no) or a false no.
//!   `cpt judgment stats` shows each judge's record; it is kept in `<state>/judgment/stats.json`
//!   (refreshed by `cpt autonomy tick`).
//! * **Used only to narrow.** A rule may require its keys' record
//!   (`key_record = { settled = 5, agreement = 0.9, false_ok = 0 }`): until each key has it,
//!   the rule stays in the shadow, and its keys are still asked so the record grows. Cedar
//!   packs see the weakest key's record (`context.keys_weakest`). A judgment never decides
//!   anything by itself and never widens what a rule may do.
//!
//! ```toml
//! # <config>/judges.toml
//! [judge.risk]
//! command = ["/opt/cpt/risk-judge"]   # absolute; cpt's box, no network
//! sha256  = "…"
//! kind    = "score"                   # bool | score | choice
//! pass_at = 0.8                       # score: passes at or above
//!
//! [judge.route]
//! command = ["/opt/cpt/route-judge"]
//! sha256  = "…"
//! kind    = "choice"
//! options = ["proceed", "later", "never"]
//! pass    = ["proceed"]
//! ```

use crate::audit;
use crate::label::CompartmentId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const FILE: &str = "judges.toml";
pub use cpt_services::judgment::ACCESS;
pub const SCHEMA: &str = "cpt.judgment/1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Bool,
    Score,
    Choice,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Judge {
    pub command: Vec<String>,
    pub sha256: String,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub pass_at: Option<f64>,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub pass: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct JudgesFile {
    #[serde(default)]
    judge: BTreeMap<String, Judge>,
}

pub fn load(config: &Path) -> Result<BTreeMap<String, Judge>, String> {
    let p = config.join(FILE);
    let text = match fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    let mut f: JudgesFile = toml::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))?;
    for (id, j) in &mut f.judge {
        let bad = |why: &str| Err(format!("{}: judge '{id}': {why}", p.display()));
        if !crate::process::name_ok(id) {
            return bad("its name: names of lowercase letters, digits, '-' and '_' joined by '.', at most 63");
        }
        if j.command.first().is_none_or(|c| !Path::new(c).is_absolute()) {
            return bad("command starts with an absolute path");
        }
        match cpt_client::sha256_pin(&j.sha256) {
            Some(pin) => j.sha256 = pin,
            None => return bad("sha256 pins its program (64 hex digits)"),
        }
        match j.kind {
            Kind::Bool if j.pass_at.is_some() || !j.options.is_empty() || !j.pass.is_empty() => {
                return bad("a bool judge passes on true: no pass_at, options or pass")
            }
            Kind::Score if j.pass_at.is_none_or(|x| !(0.0..=1.0).contains(&x)) => return bad("a score judge needs pass_at between 0 and 1"),
            Kind::Choice if j.options.is_empty() || j.pass.is_empty() || j.pass.iter().any(|x| !j.options.contains(x)) => {
                return bad("a choice judge needs options, and pass among them")
            }
            _ => {}
        }
    }
    Ok(f.judge)
}

/// One judgment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Judged {
    /// `role:<name>` or `judge:<id>`.
    pub judge: String,
    pub kind: Kind,
    /// true/false, a number, or one of the options; null: no answer.
    pub value: Value,
    /// Whether it lets the rule go on; `None`: no answer (the person decides).
    pub passed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The sha256 of what it was given to read.
    pub input_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What judged: a role's LLM connection, model and effort (`<llm>/<model>@<effort>`, from
    /// its launch's record), a judge program's pinned SHA-256 (`sha256:<hex>`). A record earned by one
    /// does not count for another (see [`tally`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
}

/// What ran the launch `run`: its LLM connection, model and effort, as its record has them
/// (`<llm>/<model>@<effort>`). A launch with no model or effort named ran its agent's
/// default for it: only what was named is known.
pub fn engine_of_run(root: &Path, run: Option<&str>) -> Option<String> {
    let l = crate::life::launch(root, run?).ok()??;
    let named = |k: &str| l.start[k].as_str().filter(|x| !x.is_empty());
    let mut engine = named("llm")?.to_owned();
    if let Some(m) = named("model") {
        engine = format!("{engine}/{m}");
    }
    if let Some(e) = named("effort") {
        engine = format!("{engine}@{e}");
    }
    Some(engine)
}

/// Record a judgment about `decision` on `subject`, made for rule `rule` (or for the review).
pub fn record(root: &Path, compartment: &CompartmentId, decision: &str, subject: &str, rule: Option<&str>, j: &Judged) -> Result<(), String> {
    let mut row = json!({ "tool": "cpt judgment", "access": ACCESS, "allowed": true, "event": "judged", "compartment": compartment,
                          "decision": decision, "subject": subject, "rule": rule });
    if let (Value::Object(r), Ok(Value::Object(x))) = (&mut row, serde_json::to_value(j)) {
        r.extend(x);
    }
    audit::append(root, &row).map(|_| ()).map_err(String::from)
}

/// What a role's word means as a judgment.
pub fn of_word(role: &str, word: &str, input: &str, run: Option<String>, error: Option<String>) -> Judged {
    let passed = match word {
        "ok" => Some(true),
        "none" | "" => None,
        _ => Some(false),
    };
    Judged {
        judge: format!("role:{role}"),
        kind: Kind::Bool,
        value: passed.map(Value::Bool).unwrap_or(Value::Null),
        passed,
        confidence: None,
        reason: (passed == Some(false)).then(|| word.to_owned()),
        input_sha256: audit::sha256_hex(input.as_bytes()),
        run,
        error,
        engine: None,
    }
}

/// Ask judge `id` about `task`, in cpt's box: its typed answer, checked.
#[allow(clippy::too_many_arguments)]
pub fn ask(root: &Path, config: &Path, state: &Path, c: &CompartmentId, id: &str, decision: &str, subject: &str, task: &str) -> Judged {
    let judges = load(config);
    let input_sha256 = audit::sha256_hex(task.as_bytes());
    let fail = |kind: Kind, e: String| Judged {
        judge: format!("judge:{id}"),
        kind,
        value: Value::Null,
        passed: None,
        confidence: None,
        reason: None,
        input_sha256: input_sha256.clone(),
        run: None,
        error: Some(e),
        engine: None,
    };
    let j = match judges.map(|mut m| m.remove(id)) {
        Ok(Some(j)) => j,
        Ok(None) => return fail(Kind::Bool, format!("no judge '{id}' in {}", config.join(FILE).display())),
        Err(e) => return fail(Kind::Bool, e),
    };
    // The program that judges is the pinned one: another program is another judge's record.
    let engine = Some(format!("sha256:{}", j.sha256.to_lowercase()));
    let fail = |kind: Kind, e: String| Judged { engine: engine.clone(), ..fail(kind, e) };
    match run(root, config, state, c, id, &j, decision, subject, task) {
        Ok(a) => {
            let passed = match (j.kind, &a.0) {
                (Kind::Bool, Value::Bool(b)) => Some(*b),
                (Kind::Score, Value::Number(n)) => n.as_f64().filter(|x| (0.0..=1.0).contains(x)).map(|x| x >= j.pass_at.unwrap_or(1.0)),
                (Kind::Choice, Value::String(s)) if j.options.contains(s) => Some(j.pass.contains(s)),
                _ => None,
            };
            if passed.is_none() {
                return fail(j.kind, format!("judge '{id}' answered {} for a {:?} judgment", a.0, j.kind).to_lowercase());
            }
            Judged {
                judge: format!("judge:{id}"),
                kind: j.kind,
                value: a.0,
                passed,
                confidence: a.1,
                reason: a.2,
                input_sha256,
                run: None,
                error: None,
                engine,
            }
        }
        Err(e) => fail(j.kind, crate::intake::error_class(&e).to_string()),
    }
}

type Answer = (Value, Option<f64>, Option<String>);

#[allow(clippy::too_many_arguments)]
fn run(root: &Path, config: &Path, state: &Path, c: &CompartmentId, id: &str, j: &Judge, decision: &str, subject: &str, task: &str) -> Result<Answer, String> {
    let program = PathBuf::from(&j.command[0]);
    let actual = crate::runtime::sha256_file(&program).map_err(|e| format!("judge '{id}': {e}"))?;
    if !actual.eq_ignore_ascii_case(&j.sha256) {
        return Err(format!("judge '{id}': {} is not the pinned program", program.display()));
    }
    let scratch = state.join("judgment").join("scratch").join(format!("{id}-{}-{}", std::process::id(), crate::clock::now_unix()));
    fs::create_dir_all(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _clean = Cleanup(scratch.clone());
    let question = scratch.join("question.txt");
    fs::write(&question, task).map_err(|e| format!("{}: {e}", question.display()))?;
    let req = json!({ "schema": SCHEMA, "decision": decision, "subject": subject, "compartment": c, "kind": j.kind,
                      "options": j.options, "question": question });
    let req_path = scratch.join("request.json");
    fs::write(&req_path, req.to_string()).map_err(|e| format!("{}: {e}", req_path.display()))?;
    let folder: Vec<&Path> = program.parent().into_iter().collect();
    let confine = crate::platform::confine_for_request(&[root, config], &folder, &scratch);
    let mut inner = j.command.clone();
    inner.push(req_path.display().to_string());
    let probe = std::env::current_exe().ok().filter(|e| e.file_stem().is_some_and(|s| s == "cpt")).map(|e| vec![e.display().to_string(), "__netprobe".into()]);
    let mut cmd = crate::platform::confine_native(&confine, &inner, probe.as_deref())?;
    cmd.env_clear().envs(cpt_client::platform::restricted_env(&scratch)).current_dir(&scratch);
    let o = crate::runtime::output_within(cmd, std::time::Duration::from_secs(120))?;
    if !o.status.success() {
        return Err(format!("judge '{id}' failed ({})", o.status));
    }
    if o.stdout.len() > 16 << 10 {
        return Err(format!("judge '{id}': its answer is larger than 16 KiB"));
    }
    let a: Value = serde_json::from_slice(&o.stdout).map_err(|e| format!("judge '{id}': not a {SCHEMA} answer: {e}"))?;
    let confidence = match &a["confidence"] {
        Value::Null => None,
        v => Some(v.as_f64().filter(|x| (0.0..=1.0).contains(x)).ok_or_else(|| format!("judge '{id}': confidence is between 0 and 1"))?),
    };
    // Kept in the record: a reason shaped like a secret is not.
    let reason = a["reason"].as_str().map(|r| r.chars().filter(|c| !c.is_control()).take(500).collect::<String>()).map(|r| {
        if crate::filter::secret_shaped(&r) {
            "(withheld: it looked like a secret)".to_owned()
        } else {
            r
        }
    });
    Ok((a["value"].clone(), confidence, reason))
}

// ---- the record -------------------------------------------------------------------------

pub use cpt_services::judgment::{judge_of_key, scoped, Engines, Stat};
use cpt_services::judgment::{Settled, Tally};

/// Every judge's record, from the audit log alone (what `refresh` keeps adds what a pruned
/// log no longer has).
pub fn stats(root: &Path) -> Result<BTreeMap<String, Stat>, String> {
    let (mut settled, mut engines) = (BTreeMap::new(), BTreeMap::new());
    let mut t = Tally::default();
    audit::each(root, &mut |l| {
        t.feed(&l, &mut settled, &mut engines);
        Ok(true)
    })?;
    Ok(t.finish(&settled, &mut engines))
}

fn stats_path(state: &Path) -> PathBuf {
    state.join("judgment").join("stats.json")
}

fn settled_path(state: &Path) -> PathBuf {
    state.join("judgment").join("settled.json")
}

fn engines_path(state: &Path) -> PathBuf {
    state.join("judgment").join("engines.json")
}

/// One of the files kept here ([`crate::channel::read_json`]): none yet is empty; one that
/// cannot be read is an error, never read as empty. Read empty, a corrupt engines.json would
/// let a key go live on another engine's record, and a corrupt settled.json would be written
/// over without what it kept from a pruned log.
fn read_kept<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
    crate::channel::read_json(path).map_err(|e| format!("{e}; repair it, or remove it and run `cpt judgment stats` to keep it again from the log"))
}

/// What judges under each scoped name, as last kept ([`refresh`]). An error when the file
/// is there but cannot be read: what judged cannot then be told.
pub fn engines_kept(state: &Path) -> Result<BTreeMap<String, Engines>, String> {
    read_kept(&engines_path(state))
}

/// Why key `key`, judging now as `engine`, is not the one whose record a rule read here: the
/// record kept is another engine's. `None`: it is the same, or no engine was kept yet (the
/// record from before cpt kept engines goes on with the first one seen). An error when what
/// was kept cannot be read: it is not read as "none kept yet", which would let the key go
/// live on a record another engine earned.
pub fn other_engine(state: &Path, key: &str, compartment: &str, decision: &str, engine: Option<&str>) -> Result<Option<String>, String> {
    let Some(kept) = engines_kept(state)?.remove(&scoped(&judge_of_key(key), compartment, decision)).and_then(|e| e.current) else {
        return Ok(None);
    };
    Ok((engine != Some(kept.as_str()))
        .then(|| format!("it is now run by {}, and its record here was earned by {kept}", engine.unwrap_or("something cpt cannot name"))))
}

/// How far into the log the last [`refresh`] read, and the tally there, so the next one
/// reads only the lines after. It is taken up again only on the history it was made from:
/// the line before `next` still has the hash `head`, the log still starts at `base` (a
/// prune takes judgments with it, and the tally is made again from what is left), and the
/// files kept beside it are the ones it was written with. Anything else, or a file that
/// does not read, is a reading from the start, as before this was kept.
#[derive(Serialize, Deserialize)]
struct Read {
    next: u64,
    head: String,
    base: u64,
    settled_sha256: String,
    engines_sha256: String,
    tally: Tally,
}

fn read_path(state: &Path) -> PathBuf {
    state.join("judgment").join("read.json")
}

fn sha_of(p: &Path) -> String {
    cpt_client::sha256_file(p).unwrap_or_default()
}

/// Compute the records and keep them where decisions read them. One refresh at a time:
/// two that overlap a prune would each write what it read, and the later could put back a
/// settled.json without what the earlier kept from the pruned lines.
pub fn refresh(root: &Path, state: &Path) -> Result<BTreeMap<String, Stat>, String> {
    let dir = state.join("judgment");
    crate::platform::create_private_dir(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let _lock = crate::platform::lock_file(&dir.join("refresh.lock"))?;
    // A file kept here that cannot be read stops the refresh before anything is written: it
    // may hold what a pruned log no longer has.
    let mut settled: BTreeMap<String, Settled> = read_kept(&settled_path(state))?;
    let mut engines = engines_kept(state)?;
    let base = audit::first_kept(root)?;
    let before: Option<Read> =
        cpt_client::files::read_file_at_most(&read_path(state), crate::channel::MAX_JSON).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(
            |r: &Read| r.next > 0 && r.base == base && r.settled_sha256 == sha_of(&settled_path(state)) && r.engines_sha256 == sha_of(&engines_path(state)),
        );
    // On from where the last refresh stopped, on copies: a log that does not continue what
    // was read then leaves nothing half-fed behind.
    let resumed = before.and_then(|r| {
        let (mut t, mut s, mut e, mut next, mut head) = (r.tally, settled.clone(), engines.clone(), r.next, r.head.clone());
        audit::scan_events_after(root, r.next, &r.head, &mut |seq, l| {
            t.feed(&l, &mut s, &mut e);
            next = seq + 1;
            head = l["hash"].as_str().unwrap_or_default().to_owned();
            Ok(true)
        })
        .ok()?;
        Some((t, s, e, next, head))
    });
    let (t, next, head) = match resumed {
        Some((t, s, e, next, head)) => {
            (settled, engines) = (s, e);
            (t, next, head)
        }
        None => {
            let (mut t, mut next, mut head) = (Tally::default(), 0, String::new());
            audit::scan_events(root, 0, &mut |seq, l| {
                t.feed(&l, &mut settled, &mut engines);
                next = seq + 1;
                head = l["hash"].as_str().unwrap_or_default().to_owned();
                Ok(true)
            })?;
            (t, next, head)
        }
    };
    let s = t.finish(&settled, &mut engines);
    let p = stats_path(state);
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    crate::channel::write_json(&settled_path(state), &json!(settled))?;
    crate::channel::write_json(&engines_path(state), &json!(engines))?;
    crate::channel::write_json(&p, &json!(s))?;
    // Last, naming the files as written: a refresh cut short before this reads from the start.
    let read = Read { next, head, base, settled_sha256: sha_of(&settled_path(state)), engines_sha256: sha_of(&engines_path(state)), tally: t };
    crate::channel::write_json(&read_path(state), &json!(read))?;
    Ok(s)
}

/// Remove the sealed segments of the log older than `before` ([`audit::prune`]), keeping
/// first what is taken from their lines: the judges' settled records, and the index.
pub fn prune_log(root: &Path, state: &Path, before: &str, by: &str) -> Result<Vec<audit::Seal>, String> {
    refresh(root, state).map_err(|e| format!("the judges' records could not be kept first, so nothing is removed: {e}"))?;
    audit::prune(root, before, by, &mut |s| crate::index::ensure_checkpoint(root, s))
}

/// The records as last kept: none before the first [`refresh`], an error when the file is
/// there but cannot be read.
pub fn kept(state: &Path) -> Result<BTreeMap<String, Stat>, String> {
    read_kept(&stats_path(state))
}

/// The record of each of `keys` in this compartment for this decision: a record earned
/// elsewhere does not count here.
pub fn records(state: &Path, keys: &[String], compartment: &str, decision: &str) -> Result<Vec<(String, Stat)>, String> {
    Ok(records_in(&kept(state)?, keys, compartment, decision))
}

/// [`records`], from the records `all` as [`kept`] read them.
pub fn records_in(all: &BTreeMap<String, Stat>, keys: &[String], compartment: &str, decision: &str) -> Vec<(String, Stat)> {
    keys.iter().map(|k| (k.clone(), all.get(&scoped(&judge_of_key(k), compartment, decision)).copied().unwrap_or_default())).collect()
}

/// The weakest record among `keys` here (the fewest settled, then the lowest agreement,
/// then the most false OKs); a key with no record counts as none settled.
pub fn weakest(state: &Path, keys: &[String], compartment: &str, decision: &str) -> Result<Option<Stat>, String> {
    Ok(weakest_in(&kept(state)?, keys, compartment, decision))
}

/// [`weakest`], from the records `all` as [`kept`] read them.
pub fn weakest_in(all: &BTreeMap<String, Stat>, keys: &[String], compartment: &str, decision: &str) -> Option<Stat> {
    cpt_services::judgment::weakest(records_in(all, keys, compartment, decision).into_iter().map(|(_, s)| s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_judgment_is_settled_by_the_persons_later_decision_on_the_same_subject() {
        let j = |judge: &str, subject: &str, passed: Option<bool>| json!({ "access": ACCESS, "event": "judged", "judge": judge, "subject": subject, "passed": passed });
        let lines = vec![
            // Asked twice about the same write (two ticks): counts once.
            j("role:checker", "b:a-1", Some(true)),
            j("role:checker", "b:a-1", Some(true)),
            j("judge:risk", "b:a-1", Some(false)),
            json!({ "access": "act", "event": "executing", "compartment": "b", "act": "a-1", "by": "person:p" }),
            j("role:checker", "b:a-2", Some(true)),
            json!({ "access": "act", "event": "withdrawn", "compartment": "b", "act": "a-2", "by": "person:p" }),
            j("role:checker", "b:s-1", None),
            j("role:reviewer", "b:w3", Some(false)),
            json!({ "access": "work", "event": "verdict", "compartment": "b", "work": "w3", "verdict": "rework", "by": "person:p" }),
            // A rule's decision settles nothing.
            j("role:checker", "b:a-3", Some(true)),
            json!({ "access": "act", "event": "executing", "compartment": "b", "act": "a-3", "by": "policy:r-1" }),
        ];
        let d = std::env::temp_dir().join(format!("cpt-judgment-{}", std::process::id()));
        let root = d.join("tree");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(crate::ROOT_FILE), "").unwrap();
        for l in &lines {
            audit::append(&root, l).unwrap();
        }
        let s = stats(&root).unwrap();
        let checker = s["role:checker"];
        assert_eq!((checker.judged, checker.settled, checker.agreed, checker.false_ok, checker.unanswered), (5, 2, 1, 1, 1));
        assert_eq!((s["judge:risk"].settled, s["judge:risk"].false_no), (1, 1));
        assert_eq!((s["role:reviewer"].agreed, s["role:reviewer"].settled), (1, 1));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_keys_engine_is_the_connection_model_and_effort_of_its_launch() {
        let d = std::env::temp_dir().join(format!("cpt-judgment-launch-{}", std::process::id()));
        let root = d.join("tree");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(crate::ROOT_FILE), "").unwrap();
        let b = CompartmentId::new("b").unwrap();
        let start = |run: &str, more: Value| crate::life::start_with(&root, &b, run, "b-claude", 1, more.as_object().cloned().unwrap()).unwrap();
        start("r1", json!({ "model": "opus", "effort": "high" }));
        start("r2", json!({ "model": "opus", "effort": "low" }));
        start("r3", json!({ "model": "opus" }));
        start("r4", json!({ "effort": "high" }));
        start("r5", json!({}));
        let of = |run: &str| engine_of_run(&root, Some(run));
        assert_eq!(of("r1").as_deref(), Some("b-claude/opus@high"));
        assert_eq!(of("r2").as_deref(), Some("b-claude/opus@low"), "another effort is another engine");
        assert_eq!(of("r3").as_deref(), Some("b-claude/opus"));
        assert_eq!(of("r4").as_deref(), Some("b-claude@high"));
        assert_eq!(of("r5").as_deref(), Some("b-claude"));
        assert_eq!((of("r-none"), engine_of_run(&root, None)), (None, None));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_key_run_by_another_model_is_not_the_one_whose_record_was_kept() {
        let d = std::env::temp_dir().join(format!("cpt-judgment-engine-{}", std::process::id()));
        let (root, state) = (d.join("tree"), d.join("state"));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(crate::ROOT_FILE), "").unwrap();
        let b = CompartmentId::new("b").unwrap();
        let judged = |subject: &str, engine: &str| {
            let mut j = of_word("checker", "ok", "task", None, None);
            j.engine = Some(engine.to_owned());
            record(&root, &b, "act", subject, Some("r-1"), &j).unwrap();
        };
        let person = |act: &str| {
            audit::append(&root, &json!({ "access": "act", "event": "executing", "compartment": "b", "act": act, "by": "person:p" })).map(|_| ()).unwrap()
        };
        let keys = ["checker".to_owned()];
        // Nothing kept yet: whatever judges first is the one the record will be of.
        assert_eq!(other_engine(&state, "checker", "b", "act", Some("claude/opus")).unwrap(), None);
        judged("b:a-1", "claude/opus");
        person("a-1");
        refresh(&root, &state).unwrap();
        assert_eq!(records(&state, &keys, "b", "act").unwrap()[0].1.settled, 1);
        assert_eq!(other_engine(&state, "checker", "b", "act", Some("claude/opus")).unwrap(), None);
        // The role's model is changed: the record a rule read is not this one's.
        let why = other_engine(&state, "checker", "b", "act", Some("claude/haiku")).unwrap().expect("another model");
        assert!(why.contains("now run by claude/haiku") && why.contains("earned by claude/opus"), "{why}");
        assert!(other_engine(&state, "checker", "b", "act", None).unwrap().is_some(), "a key cpt cannot name has earned nothing");
        // In another compartment, or for another decision, the key has no record to compare.
        assert_eq!(other_engine(&state, "checker", "c", "act", Some("claude/haiku")).unwrap(), None);
        assert_eq!(other_engine(&state, "checker", "b", "send", Some("claude/haiku")).unwrap(), None);
        // Its first judgment starts its own record here: none settled, so a rule that asks
        // for a record is back in the shadow.
        judged("b:a-2", "claude/haiku");
        refresh(&root, &state).unwrap();
        assert_eq!(records(&state, &keys, "b", "act").unwrap()[0].1.settled, 0);
        assert_eq!(weakest(&state, &keys, "b", "act").unwrap().unwrap().settled, 0);
        assert_eq!(other_engine(&state, "checker", "b", "act", Some("claude/haiku")).unwrap(), None);
        assert_eq!(kept(&state).unwrap()["role:checker"].settled, 1, "the record by judge alone keeps every judgment");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_kept_file_that_cannot_be_read_is_an_error_and_is_not_written_over() {
        let d = std::env::temp_dir().join(format!("cpt-judgment-corrupt-{}", std::process::id()));
        let (root, state) = (d.join("tree"), d.join("state"));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(crate::ROOT_FILE), "").unwrap();
        let b = CompartmentId::new("b").unwrap();
        let mut j = of_word("checker", "ok", "task", None, None);
        j.engine = Some("claude/opus".to_owned());
        record(&root, &b, "act", "b:a-1", Some("r-1"), &j).unwrap();
        audit::append(&root, &json!({ "access": "act", "event": "executing", "compartment": "b", "act": "a-1", "by": "person:p" })).unwrap();
        // None kept yet is not an error.
        assert_eq!(engines_kept(&state).unwrap().len(), 0);
        assert_eq!(kept(&state).unwrap().len(), 0);
        refresh(&root, &state).unwrap();
        let keys = ["checker".to_owned()];
        // engines.json corrupt: not "none kept yet", which would let claude/haiku go live
        // on the record claude/opus earned.
        fs::write(engines_path(&state), "{ not json").unwrap();
        let e = other_engine(&state, "checker", "b", "act", Some("claude/haiku")).unwrap_err();
        assert!(e.contains("engines.json") && e.contains("cpt judgment stats"), "{e}");
        assert!(refresh(&root, &state).is_err());
        fs::remove_file(engines_path(&state)).unwrap();
        // settled.json corrupt: the refresh stops before it writes anything over it.
        fs::write(settled_path(&state), "[1,").unwrap();
        assert!(refresh(&root, &state).unwrap_err().contains("settled.json"));
        assert_eq!(fs::read(settled_path(&state)).unwrap(), b"[1,");
        assert!(!engines_path(&state).exists(), "nothing was written");
        fs::remove_file(settled_path(&state)).unwrap();
        // stats.json corrupt: the records read are an error, not "none settled".
        refresh(&root, &state).unwrap();
        fs::write(stats_path(&state), "\u{0}").unwrap();
        assert!(kept(&state).is_err() && records(&state, &keys, "b", "act").is_err() && weakest(&state, &keys, "b", "act").is_err());
        // Larger than cpt reads: an error, not read in part.
        let big = fs::File::create(settled_path(&state)).unwrap();
        big.set_len(crate::channel::MAX_JSON + 1).unwrap();
        assert!(refresh(&root, &state).unwrap_err().contains("longer than the limit of 16777216 bytes"));
        let _ = fs::remove_dir_all(&d);
    }
}
