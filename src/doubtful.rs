//! Doubtful decisions, told to the person at once, once per decision and pattern, in the
//! queue of the compartment concerned (posted on its channels that take questions, as any
//! `inform`, and on the channels the operator routes the pattern to):
//!
//! * [`WENT_AHEAD`]: a decision went ahead after a key of a rule refused it or gave no
//!   verdict, by whatever path (the keys asked again, another rule, a person delivering it);
//! * [`KEYS_DISAGREE`]: keys of one rule disagreed about one decision;
//! * [`WRITE_NOT_ASKED`]: an irreversible write was made while its matter was held, ended or
//!   in another step than the one that asked for it;
//! * [`NOTES_CHANGED`]: an irreversible write was made on notes other than those its keys read;
//! * [`OVER_DAILY`], [`OUT_OF_SCOPE`]: a rule decided more than its `daily`, or what it does
//!   not cover. `record` refuses both under its lock: seeing one means a bug, told all the same.
//!
//! Each notice is also a line of the audit log (`event = "doubtful"`); `cpt autonomy doubtful`
//! lists them, and finds the first two patterns in older logs from the keys' own lines
//! ([`in_log`]). The operator's `<config>/doubtful.toml` ([`Settings`]) turns patterns off,
//! routes them, and adds patterns of their own over the log's lines ([`tick`]); turning off
//! [`WENT_AHEAD`] takes effect only once the person accepted the file (`cpt ext accept`).
//!
//! A notice carries what the log carries: the decision, the subject, each key's word (never
//! its text), who and when. It goes to the compartment the keys read in, or the write or
//! decision is of, and to no other.

use cpt_core::actor::Actor;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// A decision that went ahead after a key did not say OK about it.
pub const WENT_AHEAD: &str = "went-ahead";
/// Keys of one rule disagreed about one decision.
pub const KEYS_DISAGREE: &str = "keys-disagree";
/// An irreversible write made while its matter no longer asked for it.
pub const WRITE_NOT_ASKED: &str = "write-not-asked";
/// An irreversible write made on notes other than those its keys read.
pub const NOTES_CHANGED: &str = "notes-changed";
/// A rule decided more than its `daily`.
pub const OVER_DAILY: &str = "over-daily";
/// A rule decided what it does not cover.
pub const OUT_OF_SCOPE: &str = "out-of-scope";
/// cpt's own patterns, all on by default.
pub const BUILT_IN: &[&str] = &[WENT_AHEAD, KEYS_DISAGREE, WRITE_NOT_ASKED, NOTES_CHANGED, OVER_DAILY, OUT_OF_SCOPE];

/// The operator's settings (relative to the config folder).
pub const CONFIG_FILE: &str = "doubtful.toml";

/// The keys that did not say OK, by decision. An entry stays after its decision went ahead
/// (the notice is put once by its queue subject, so a second path that goes ahead tells no
/// more); the oldest is dropped past [`MAX_DECISIONS`].
const FILE: &str = "autonomy/keys-not-ok.json";
/// The sha256 of what a rule's keys read when they all said OK, by decision.
const READ_FILE: &str = "autonomy/keys-read.json";
/// The last audit line [`tick`] read for the operator's patterns.
const SEEN_FILE: &str = "autonomy/doubtful-seen.json";
/// Decisions remembered at most (the oldest is dropped first): a bound on the files cpt reads
/// at every live decision, and on what the log's reader keeps.
const MAX_DECISIONS: usize = 4096;
/// Answers kept for one decision (the newest).
const MAX_ANSWERS: usize = 8;
/// What a notice carries of a key's word.
const FIRST_WORDS: usize = 80;
/// Bounds on the operator's file.
const MAX_SETTINGS_BYTES: u64 = 64 << 10;
const MAX_STATE_BYTES: u64 = 32 << 20;
const MAX_PATTERNS: usize = 64;
const MAX_FIELDS: usize = 16;
const MAX_ROUTES: usize = 16;
/// Lines [`tick`] reads at most in one round (it goes on from there at the next).
const MAX_TICK_LINES: u64 = 100_000;

/// A key's answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub rule: String,
    pub key: String,
    pub at: String,
    /// Its first words: the verdict word or a judge's reason, never the key's text.
    pub said: String,
    /// The audit line, when it was read from the log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
}

impl Answer {
    /// A key's answer given now (`said`: its word).
    pub fn now(rule: &str, key: &str, said: &str, now: i64) -> Self {
        Answer { rule: rule.into(), key: key.into(), at: crate::clock::rfc3339(now), said: cpt_client::clip(said, FIRST_WORDS), seq: None }
    }
}

/// The not-OK answers about one decision, and the compartment its keys read in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Refused {
    compartment: String,
    answers: Vec<Answer>,
}

/// A doubtful decision.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Doubt {
    /// One of [`BUILT_IN`], or the name of an operator's pattern.
    pub pattern: String,
    pub decision: String,
    pub subject: String,
    pub compartment: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<Answer>,
    /// Who let it go ahead; empty when it did not.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub went_ahead_by: String,
    /// What made it doubtful, in cpt's words (patterns other than the keys').
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
}

impl Doubt {
    fn new(pattern: &str, decision: &str, subject: &str, compartment: &str, now: i64) -> Self {
        Doubt {
            pattern: pattern.into(),
            decision: decision.into(),
            subject: subject.into(),
            compartment: compartment.into(),
            answers: Vec::new(),
            went_ahead_by: String::new(),
            why: String::new(),
            at: crate::clock::rfc3339(now),
            seq: None,
        }
    }

    /// What the person is told: the decision, each answer, and where the full record is.
    pub fn title(&self) -> String {
        let answers: Vec<String> = self.answers.iter().map(|a| format!("key '{}' of rule {} at {}: {}", a.key, a.rule, a.at, a.said)).collect();
        let what = match self.pattern.as_str() {
            WENT_AHEAD => format!("went ahead ({}, {}) after its keys did not say OK", self.went_ahead_by, self.at),
            KEYS_DISAGREE => "its keys disagreed".to_owned(),
            p if BUILT_IN.contains(&p) => format!("({p}, {}): {}", self.at, self.why),
            p => format!("matched the pattern {p} of doubtful.toml ({}): {}", self.at, self.why),
        };
        let answers = if answers.is_empty() { String::new() } else { format!(" ({})", answers.join("; ")) };
        format!("doubtful decision: {} of {} {what}{answers}; the full record: cpt autonomy doubtful, cpt audit show", self.decision, self.subject)
    }

    /// The queue subject that makes its notice once per decision and pattern.
    fn subject_of(&self) -> String {
        format!("doubtful:{}:{}:{}", self.pattern, self.decision, self.subject)
    }
}

// ---- the operator's settings ----

/// `<config>/doubtful.toml`:
///
/// ```toml
/// off = ["keys-disagree"]             # patterns not told (went-ahead: only once accepted)
/// [route]
/// went-ahead = ["ops"]                # also posted at once on these channels of the compartment
/// [[pattern]]                         # one of the operator's own, over the audit log's lines
/// name = "irreversible-write"
/// compartment = "b"                   # where it is told when the line names none
/// when = { event = "executing", effect = "irreversible" }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(default)]
    pub off: Vec<String>,
    #[serde(default)]
    pub route: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub pattern: Vec<Pattern>,
    /// [`WENT_AHEAD`] was written in `off`, but the person has not accepted the file as it
    /// is: it is told all the same.
    #[serde(skip)]
    pub went_ahead_kept: bool,
}

/// An operator's pattern: a line of the audit log whose fields have these values.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pattern {
    pub name: String,
    #[serde(default)]
    pub compartment: Option<String>,
    pub when: BTreeMap<String, toml::Value>,
}

impl Pattern {
    fn matches(&self, v: &Value) -> bool {
        self.when.iter().all(|(k, want)| serde_json::to_value(want).is_ok_and(|w| v.get(k) == Some(&w)))
    }
}

impl Settings {
    /// Parse and check the file's text; `accepted`: the person accepted it as it is.
    pub fn parse(text: &str, accepted: bool) -> Result<Settings, String> {
        let mut s: Settings = toml::from_str(text).map_err(|e| format!("{CONFIG_FILE}: {e}"))?;
        if s.pattern.len() > MAX_PATTERNS {
            return Err(format!("{CONFIG_FILE}: at most {MAX_PATTERNS} patterns"));
        }
        let mut names: BTreeSet<&str> = BUILT_IN.iter().copied().collect();
        for p in &s.pattern {
            crate::name::check("pattern", &p.name).map_err(|e| format!("{CONFIG_FILE}: {e}"))?;
            if !names.insert(p.name.as_str()) {
                return Err(format!("{CONFIG_FILE}: pattern '{}' is cpt's own or written twice", p.name));
            }
            if p.when.is_empty() || p.when.len() > MAX_FIELDS {
                return Err(format!("{CONFIG_FILE}: pattern '{}': when names 1 to {MAX_FIELDS} fields of a log line", p.name));
            }
            if let Some(c) = &p.compartment {
                crate::CompartmentId::new(c).map_err(|e| format!("{CONFIG_FILE}: pattern '{}': {e}", p.name))?;
            }
        }
        for n in s.off.iter().chain(s.route.keys()) {
            if !names.contains(n.as_str()) {
                return Err(format!("{CONFIG_FILE}: '{n}' is no pattern (cpt's own: {}; or a [[pattern]] name)", BUILT_IN.join(", ")));
            }
        }
        for (n, channels) in &s.route {
            if channels.len() > MAX_ROUTES {
                return Err(format!("{CONFIG_FILE}: route '{n}': at most {MAX_ROUTES} channels"));
            }
            for ch in channels {
                crate::name::check("channel", ch).map_err(|e| format!("{CONFIG_FILE}: route '{n}': {e}"))?;
            }
        }
        // A safety notice: only the person turns it off, as with the files that declare limits.
        if !accepted && s.off.iter().any(|n| n == WENT_AHEAD) {
            s.off.retain(|n| n != WENT_AHEAD);
            s.went_ahead_kept = true;
        }
        Ok(s)
    }

    /// The operator's settings; none when there is no file.
    pub fn load(config: &Path, state: &Path) -> Result<Settings, String> {
        let p = config.join(CONFIG_FILE);
        let text = match cpt_client::files::read_text_at_most(&p, MAX_SETTINGS_BYTES) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(e) => return Err(format!("cannot read doubtful settings: {e}")),
        };
        let accepted = crate::ext::require_accepted_file(state, CONFIG_FILE, &crate::audit::sha256_hex(text.as_bytes())).is_ok();
        Settings::parse(&text, accepted)
    }

    fn on(&self, pattern: &str) -> bool {
        !self.off.iter().any(|n| n == pattern)
    }
}

/// The settings as they apply; a file that cannot be read silences nothing (the defaults,
/// and why, for the notice).
fn settings(config: Option<&Path>, state: &Path) -> (Settings, Option<String>) {
    match config.map(|c| Settings::load(c, state)) {
        None => (Settings::default(), None),
        Some(Ok(s)) => (s, None),
        Some(Err(e)) => (Settings::default(), Some(e)),
    }
}

// ---- telling ----

/// Tell the person of `d` once: a line in the audit log and an `inform` in the queue of its
/// compartment, posted at once on the channels its pattern is routed to. The inform's id when
/// one was put now.
pub fn tell(root: &Path, state: &Path, config: Option<&Path>, d: &Doubt) -> Result<Option<String>, String> {
    let (s, unread) = settings(config, state);
    if !s.on(&d.pattern) {
        return Ok(None);
    }
    let mut title = d.title();
    if let Some(e) = &unread {
        title.push_str(&format!(" ({e}: cpt's defaults apply)"));
    }
    let c = crate::CompartmentId::new(&d.compartment).ok();
    let told = match &c {
        Some(c) => crate::queue::inform_once(root, state, c, &d.subject_of(), &title, crate::clock::now_unix())?,
        // No compartment to tell (a rule over all of them): the log keeps it, the command lists it.
        None => Some(String::new()),
    };
    let Some(id) = told else { return Ok(None) };
    crate::audit::append(
        root,
        &json!({ "tool": "cpt doubtful", "access": "autonomy", "event": "doubtful", "pattern": d.pattern, "decision": d.decision,
                 "subject": d.subject, "compartment": d.compartment, "answers": d.answers, "went_ahead_by": d.went_ahead_by,
                 "why": d.why, "inform": id, "by": "cpt" }),
    )?;
    if let (Some(c), Some(config), Some(channels)) = (&c, config, s.route.get(&d.pattern)) {
        let label = crate::intake::compartments(root)?.into_iter().find(|x| &x.id == c).map(|x| x.label);
        for name in channels {
            // A channel of the compartment that takes questions; another is not posted on.
            let Some(place) = label.as_ref().and_then(|l| l.channel.get(name)).and_then(|ch| ch.questions.clone()) else { continue };
            let _ = crate::channel::say(root, config, c, name, &place, None, &title, &id);
        }
    }
    Ok(Some(id).filter(|i| !i.is_empty()))
}

fn key(decision: &str, subject: &str) -> String {
    format!("{decision}\n{subject}")
}

/// Remember `answer` about a decision, within the bounds.
fn remember(map: &mut BTreeMap<String, Refused>, k: String, compartment: &str, answer: Answer) {
    let r = map.entry(k).or_default();
    r.compartment = compartment.to_owned();
    r.answers.push(answer);
    let over = r.answers.len().saturating_sub(MAX_ANSWERS);
    r.answers.drain(..over);
    while map.len() > MAX_DECISIONS {
        let Some(oldest) = map.iter().min_by(|a, b| a.1.answers.last().map(|x| &x.at).cmp(&b.1.answers.last().map(|x| &x.at))).map(|(k, _)| k.clone()) else {
            break;
        };
        map.remove(&oldest);
    }
}

fn read_json<T: Default + serde::de::DeserializeOwned>(state: &Path, file: &str) -> Result<T, String> {
    let p = state.join(file);
    match cpt_client::files::read_file_at_most(&p, MAX_STATE_BYTES) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(format!("cannot read doubtful state: {e}")),
    }
}

fn write<T: Serialize>(state: &Path, file: &str, v: &T) -> Result<(), String> {
    crate::channel::write_json(&state.join(file), &serde_json::to_value(v).map_err(|e| e.to_string())?)
}

fn lock(state: &Path) -> Result<crate::platform::Locked, String> {
    let d = state.join("autonomy");
    std::fs::create_dir_all(&d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
    crate::platform::lock_file(&d.join("doubtful.lock"))
}

// ---- went-ahead, keys-disagree ----

/// A live key did not say OK about `decision` on `subject`.
pub fn key_not_ok(state: &Path, compartment: &crate::CompartmentId, decision: &str, subject: &str, answer: Answer) -> Result<(), String> {
    let _l = lock(state)?;
    let mut map: BTreeMap<String, Refused> = read_json(state, FILE)?;
    remember(&mut map, key(decision, subject), compartment.as_str(), answer);
    write(state, FILE, &map)
}

/// The doubt of `decision` on `subject` going ahead now, if a key did not say OK about it.
pub fn doubt_of(state: &Path, decision: &str, subject: &str, by: &str, now: i64) -> Result<Option<Doubt>, String> {
    let _l = lock(state)?;
    let map: BTreeMap<String, Refused> = read_json(state, FILE)?;
    Ok(map.get(&key(decision, subject)).map(|r| {
        let mut d = Doubt::new(WENT_AHEAD, decision, subject, &r.compartment, now);
        d.answers = r.answers.clone();
        d.went_ahead_by = by.into();
        d
    }))
}

/// `decision` on `subject` goes ahead (by `by`): tell the person once, when a key did not say
/// OK about it.
pub fn went_ahead(root: &Path, state: &Path, config: Option<&Path>, decision: &str, subject: &str, by: &str, now: i64) -> Result<Option<String>, String> {
    match doubt_of(state, decision, subject, by, now)? {
        Some(d) => tell(root, state, config, &d),
        None => Ok(None),
    }
}

/// The doubt of keys of one rule that said OK (`oks`) when another did not (`not_ok`).
pub fn disagreement(compartment: &crate::CompartmentId, decision: &str, subject: &str, oks: &[Answer], not_ok: Answer, now: i64) -> Option<Doubt> {
    if oks.iter().all(|a| a.key == not_ok.key) {
        return None;
    }
    let mut d = Doubt::new(KEYS_DISAGREE, decision, subject, compartment.as_str(), now);
    d.answers = oks.iter().filter(|a| a.key != not_ok.key).cloned().collect();
    d.answers.push(not_ok);
    Some(d)
}

// ---- write-not-asked, notes-changed ----

/// All the live keys of a rule said OK about `decision` on `subject`, having read `task`.
pub fn keys_read(state: &Path, decision: &str, subject: &str, task: &str) -> Result<(), String> {
    let _l = lock(state)?;
    let mut map: BTreeMap<String, String> = read_json(state, READ_FILE)?;
    map.insert(key(decision, subject), crate::audit::sha256_hex(task.as_bytes()));
    while map.len() > MAX_DECISIONS {
        map.pop_first();
    }
    write(state, READ_FILE, &map)
}

/// The sha256 of what the keys read about `decision` on `subject` when they said OK, if any.
pub fn read_by_keys(state: &Path, decision: &str, subject: &str) -> Result<Option<String>, String> {
    let _l = lock(state)?;
    let map: BTreeMap<String, String> = read_json(state, READ_FILE)?;
    Ok(map.get(&key(decision, subject)).cloned())
}

/// An irreversible write of `compartment` (`subject`: `<c>:<id>`) was made by `by`: the
/// doubts of how it stood when it was made. `not_asked`: why its matter no longer asks for
/// it; `task`: what its keys would read now (`None`: no matter, or it could not be built).
pub fn of_irreversible(state: &Path, compartment: &str, subject: &str, by: &str, not_asked: Option<String>, task: Option<&str>, now: i64) -> Vec<Doubt> {
    let mut out = Vec::new();
    if let Some(why) = not_asked {
        let mut d = Doubt::new(WRITE_NOT_ASKED, "act", subject, compartment, now);
        d.went_ahead_by = by.into();
        d.why = format!("an irreversible write was made while its matter no longer asked for it: {why}");
        out.push(d);
    }
    if let (Some(task), Ok(Some(read))) = (task, read_by_keys(state, "act", subject)) {
        if crate::audit::sha256_hex(task.as_bytes()) != read {
            let mut d = Doubt::new(NOTES_CHANGED, "act", subject, compartment, now);
            d.went_ahead_by = by.into();
            d.why = "an irreversible write was made on notes (what is on record about its matter) other than those its keys read".into();
            out.push(d);
        }
    }
    out
}

// ---- over-daily, out-of-scope ----

/// A rule's live decision as recorded: the doubts of a decision `record` should have refused.
/// `live_today`: the rule's live decisions today, this one included; `covered`: the rule
/// (as the policy has it) covers the ask.
#[allow(clippy::too_many_arguments)]
pub fn of_rule_decision(
    rule: &str,
    daily: Option<u32>,
    live_today: u32,
    covered: bool,
    decision: &str,
    compartment: &str,
    subject: &str,
    now: i64,
) -> Vec<Doubt> {
    let mut out = Vec::new();
    if let Some(cap) = daily.filter(|c| live_today > *c) {
        let mut d = Doubt::new(OVER_DAILY, decision, subject, compartment, now);
        d.went_ahead_by = Actor::Rule(&rule).to_string();
        d.why = format!("rule {rule} decided {live_today} today, more than its daily {cap}");
        out.push(d);
    }
    if !covered {
        let mut d = Doubt::new(OUT_OF_SCOPE, decision, subject, compartment, now);
        d.went_ahead_by = Actor::Rule(&rule).to_string();
        d.why = format!("rule {rule} decided what it does not cover (as the policy has it now)");
        out.push(d);
    }
    out
}

// ---- the log ----

/// Reads the audit log's lines in order and finds the doubtful decisions in them.
#[derive(Default)]
pub struct Finder {
    refused: BTreeMap<String, Refused>,
    /// The keys of a rule that said OK in its current run, by decision, subject and rule: a
    /// run ends when a key answers again or the decision is taken.
    run: BTreeMap<String, Vec<Answer>>,
    told: BTreeSet<String>,
    /// The operator's patterns.
    pub patterns: Vec<Pattern>,
    pub found: Vec<Doubt>,
}

impl Finder {
    fn found_once(&mut self, d: Doubt) {
        if self.told.insert(format!("{}\n{}", d.pattern, key(&d.decision, &d.subject))) {
            self.found.push(d);
        }
    }

    pub fn feed(&mut self, seq: u64, v: &Value) {
        let s = |k: &str| v[k].as_str().unwrap_or_default();
        let at = s("time").to_owned();
        // A notice cpt gave: the patterns the keys' lines do not show.
        if s("tool") == "cpt doubtful" {
            // The keys' own lines show these two, with the line that went ahead.
            if s("pattern") != WENT_AHEAD && s("pattern") != KEYS_DISAGREE {
                let mut d = Doubt::new(s("pattern"), s("decision"), s("subject"), s("compartment"), 0);
                d.answers = serde_json::from_value(v["answers"].clone()).unwrap_or_default();
                d.went_ahead_by = s("went_ahead_by").into();
                d.why = s("why").into();
                d.at = at;
                d.seq = Some(seq);
                self.found_once(d);
            }
            return;
        }
        let mut matched = Vec::new();
        for p in self.patterns.iter().filter(|p| p.matches(v)) {
            let c = Some(s("compartment")).filter(|c| !c.is_empty()).map(str::to_owned).or_else(|| p.compartment.clone()).unwrap_or_default();
            let mut d = Doubt::new(&p.name, s("event"), &format!("line {seq}"), &c, 0);
            d.why = format!("line {seq} of the audit log (event {}, tool {})", s("event"), s("tool"));
            d.at = at.clone();
            d.seq = Some(seq);
            matched.push(d);
        }
        for d in matched {
            self.found_once(d);
        }
        // A key of an `answer` rule replies or escalates: the next key trying is how it works,
        // not a refusal the decision stepped over, nor a disagreement.
        if s("event") == "key" && s("decision") != "answer" {
            let answer =
                Answer { rule: s("rule").into(), key: s("role").into(), at: at.clone(), said: cpt_client::clip(s("word"), FIRST_WORDS), seq: Some(seq) };
            let k = key(s("decision"), s("subject"));
            let run_key = format!("{k}\n{}", s("rule"));
            let mut run = self.run.remove(&run_key).unwrap_or_default();
            if run.iter().any(|a| a.key == answer.key) {
                run.clear();
            }
            if s("word") == "ok" {
                run.push(answer);
                self.run.insert(run_key, run);
                while self.run.len() > MAX_DECISIONS {
                    self.run.pop_first();
                }
                return;
            }
            if run.iter().any(|a| a.key != answer.key) {
                let mut d = Doubt::new(KEYS_DISAGREE, s("decision"), s("subject"), "", 0);
                d.answers = run;
                d.answers.push(answer.clone());
                d.at = at;
                d.seq = Some(seq);
                self.found_once(d);
            }
            // The key lines do not name the compartment; the line that goes ahead does.
            remember(&mut self.refused, k, "", answer);
            return;
        }
        let (decision, subject) = match (s("event"), s("tool")) {
            ("decided", _) if s("mode") == "live" => (s("decision").to_owned(), s("subject").to_owned()),
            ("executing", "cpt act") => ("act".to_owned(), format!("{}:{}", s("compartment"), s("act"))),
            _ => return,
        };
        let k = key(&decision, &subject);
        let prefix = format!("{k}\n");
        self.run.retain(|r, _| !r.starts_with(&prefix));
        let Some(r) = self.refused.get(&k) else { return };
        let mut d = Doubt::new(WENT_AHEAD, &decision, &subject, s("compartment"), 0);
        d.answers = r.answers.clone();
        d.went_ahead_by = s("by").into();
        d.at = at;
        d.seq = Some(seq);
        self.found_once(d);
    }
}

/// The doubtful decisions in the tree's audit log, oldest first, with the operator's patterns.
pub fn in_log(root: &Path, patterns: &[Pattern]) -> Result<Vec<Doubt>, String> {
    let mut f = Finder { patterns: patterns.to_vec(), ..Default::default() };
    crate::audit::scan(root, 0, &mut |seq, line| {
        // Not every line is an event of these (and a torn one is kept aside by the log).
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            f.feed(seq, &v);
        }
        Ok(true)
    })?;
    Ok(f.found)
}

/// What `cpt autonomy doubtful` prints: the doubtful decisions of the log, and the settings.
pub fn listing(root: &Path, config: &Path, state: &Path) -> Result<Value, String> {
    let (s, unread) = settings(Some(config), state);
    let found = in_log(root, &s.pattern)?;
    Ok(json!({ "doubtful": found, "off": s.off, "went_ahead_kept": s.went_ahead_kept, "settings_error": unread,
               "patterns": s.pattern.iter().map(|p| &p.name).collect::<Vec<_>>() }))
}

/// Tell of the lines appended since the last round that match the operator's patterns (cpt's
/// own are told where they happen). The first round only notes where the log is.
pub fn tick(root: &Path, config: &Path, state: &Path) -> Result<Vec<String>, String> {
    let (s, _) = settings(Some(config), state);
    if s.pattern.is_empty() {
        return Ok(Vec::new());
    }
    let end = crate::index::load(root)?.lines();
    let seen: Option<u64> = read_json::<Value>(state, SEEN_FILE)?["seq"].as_u64();
    let Some(from) = seen.map(|n| n + 1) else {
        write(state, SEEN_FILE, &json!({ "seq": end.saturating_sub(1) }))?;
        return Ok(Vec::new());
    };
    let mut f = Finder { patterns: s.pattern.clone(), ..Default::default() };
    let mut last = from.saturating_sub(1);
    crate::audit::scan_events(root, from, &mut |seq, v| {
        if seq >= end || seq >= from + MAX_TICK_LINES {
            return Ok(false);
        }
        last = seq;
        f.feed(seq, &v);
        Ok(true)
    })?;
    let mut told = Vec::new();
    for d in f.found.iter().filter(|d| !BUILT_IN.contains(&d.pattern.as_str())) {
        if let Some(id) = tell(root, state, Some(config), d)? {
            told.push(id);
        }
    }
    // Advance only after queueing succeeds. A retry skips notices already
    // queued because tell uses inform_once with the same audit subject.
    write(state, SEEN_FILE, &json!({ "seq": last }))?;
    Ok(told)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn oversized_settings_and_state_are_refused_before_parsing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::File::create(path.join(super::CONFIG_FILE)).unwrap().set_len(super::MAX_SETTINGS_BYTES + 1).unwrap();
        assert!(super::Settings::load(path, path).unwrap_err().contains("cannot read doubtful settings"));
        std::fs::File::create(path.join("state")).unwrap().set_len(super::MAX_STATE_BYTES + 1).unwrap();
        assert!(super::read_json::<serde_json::Value>(path, "state").unwrap_err().contains("cannot read doubtful state"));
    }

    fn finds(lines: &[serde_json::Value]) -> Vec<super::Doubt> {
        let mut f = super::Finder::default();
        for (i, l) in lines.iter().enumerate() {
            f.feed(i as u64, l);
        }
        f.found
    }

    fn key_by(role: &str, decision: &str, subject: &str, word: &str) -> serde_json::Value {
        json!({ "event": "key", "decision": decision, "subject": subject, "rule": "r", "role": role, "word": word, "time": "2026-12-13T00:00:00Z" })
    }

    fn key(decision: &str, subject: &str, word: &str) -> serde_json::Value {
        key_by("k", decision, subject, word)
    }

    fn live(decision: &str, subject: &str) -> serde_json::Value {
        json!({ "event": "decided", "mode": "live", "decision": decision, "subject": subject, "compartment": "b", "by": "policy:r (owner p)" })
    }

    #[test]
    fn a_decision_that_went_ahead_after_a_key_refused_it_is_found_once_and_one_only_keys_passed_is_not() {
        let merge = "b:a1";
        let found = finds(&[
            key("act", merge, "concerns"),
            key("act", merge, "ok"),
            live("act", merge),
            json!({ "tool": "cpt act", "event": "executing", "compartment": "b", "act": "a1", "by": "policy:r (owner p)" }),
            key("act", "b:a2", "ok"),
            live("act", "b:a2"),
            live("share", "b:s1"),
        ]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            (found[0].pattern.as_str(), found[0].decision.as_str(), found[0].subject.as_str(), found[0].seq),
            (super::WENT_AHEAD, "act", merge, Some(2))
        );
        assert_eq!(found[0].answers.len(), 1);
        assert_eq!((found[0].answers[0].said.as_str(), found[0].answers[0].seq), ("concerns", Some(0)));
        assert!(found[0].title().contains("key 'k' of rule r at 2026-12-13T00:00:00Z: concerns"), "{}", found[0].title());
    }

    #[test]
    fn a_person_delivering_a_write_a_key_gave_no_verdict_on_is_found_and_an_answer_key_escalating_is_not() {
        let found = finds(&[
            key("act", "b:a1", "none"),
            json!({ "tool": "cpt act", "event": "executing", "compartment": "b", "act": "a1", "by": "person:p" }),
            key("answer", "q1", "escalate"),
            live("answer", "q1"),
            key("share", "b:s1", "concerns"),
            json!({ "event": "decided", "mode": "shadow", "decision": "share", "subject": "b:s1" }),
        ]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].subject.as_str(), found[0].went_ahead_by.as_str()), ("b:a1", "person:p"));
    }

    #[test]
    fn keys_of_one_rule_that_disagree_are_found_and_one_key_changing_its_word_in_a_new_run_is_not_a_disagreement() {
        let found = finds(&[
            key_by("a", "share", "b:s1", "ok"),
            key_by("b", "share", "b:s1", "concerns"),
            // One key alone: a new run of the same key is not a disagreement of keys.
            key_by("a", "share", "b:s2", "ok"),
            live("share", "b:s2"),
            key_by("a", "share", "b:s2", "concerns"),
            // Two keys that both said OK agree.
            key_by("a", "share", "b:s3", "ok"),
            key_by("b", "share", "b:s3", "ok"),
        ]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].pattern.as_str(), found[0].subject.as_str()), (super::KEYS_DISAGREE, "b:s1"));
        let keys: Vec<(&str, &str)> = found[0].answers.iter().map(|a| (a.key.as_str(), a.said.as_str())).collect();
        assert_eq!(keys, [("a", "ok"), ("b", "concerns")]);
        assert!(found[0].title().contains("its keys disagreed"), "{}", found[0].title());
    }

    #[test]
    fn keys_disagree_at_once_only_when_another_key_said_ok() {
        let c = crate::CompartmentId::new("b").unwrap();
        let ok = super::Answer::now("r", "a", "ok", 0);
        let no = super::Answer::now("r", "b", "concerns", 0);
        assert_eq!(super::disagreement(&c, "share", "b:s1", &[], no.clone(), 0), None, "the first key: no other said OK");
        assert_eq!(super::disagreement(&c, "share", "b:s1", &[super::Answer::now("r", "b", "ok", 0)], no.clone(), 0), None, "the same key");
        let d = super::disagreement(&c, "share", "b:s1", &[ok], no, 0).expect("disagree");
        assert_eq!((d.pattern.as_str(), d.compartment.as_str(), d.answers.len()), (super::KEYS_DISAGREE, "b", 2));
    }

    #[test]
    fn a_key_not_ok_is_kept_for_its_decision_and_only_that_decision_is_doubtful() {
        let t = tempfile::tempdir().unwrap();
        let c = crate::CompartmentId::new("b").unwrap();
        super::key_not_ok(t.path(), &c, "act", "b:a1", super::Answer::now("r", "k", "concerns", 0)).unwrap();
        assert_eq!(super::doubt_of(t.path(), "act", "b:a2", "person:p", 10).unwrap(), None);
        assert_eq!(super::doubt_of(t.path(), "share", "b:a1", "person:p", 10).unwrap(), None);
        let d = super::doubt_of(t.path(), "act", "b:a1", "person:p", 10).unwrap().expect("doubtful");
        assert_eq!((d.compartment.as_str(), d.answers[0].said.as_str(), d.went_ahead_by.as_str()), ("b", "concerns", "person:p"));
        // Kept after it went ahead: a second path finds it too (its notice is put once).
        assert!(super::doubt_of(t.path(), "act", "b:a1", "policy:r", 20).unwrap().is_some());
    }

    #[test]
    fn an_irreversible_write_its_matter_no_longer_asked_for_or_on_other_notes_than_its_keys_read_is_doubtful_and_one_as_asked_is_not() {
        let t = tempfile::tempdir().unwrap();
        super::keys_read(t.path(), "act", "b:a1", "notes as read").unwrap();
        let as_asked = super::of_irreversible(t.path(), "b", "b:a1", "policy:r", None, Some("notes as read"), 0);
        assert!(as_asked.is_empty(), "{as_asked:?}");
        let held = super::of_irreversible(t.path(), "b", "b:a1", "policy:r", Some("matter m1 is held".into()), Some("notes as read"), 0);
        assert_eq!(held.iter().map(|d| d.pattern.as_str()).collect::<Vec<_>>(), [super::WRITE_NOT_ASKED]);
        assert!(held[0].title().contains("matter m1 is held"), "{}", held[0].title());
        let changed = super::of_irreversible(t.path(), "b", "b:a1", "policy:r", None, Some("a note added since"), 0);
        assert_eq!(changed.iter().map(|d| d.pattern.as_str()).collect::<Vec<_>>(), [super::NOTES_CHANGED]);
        // No keys read it (a person's delivery): no notes to compare.
        assert!(super::of_irreversible(t.path(), "b", "b:a2", "person:p", None, Some("anything"), 0).is_empty());
    }

    #[test]
    fn a_rule_over_its_daily_or_outside_what_it_covers_is_doubtful_and_one_within_both_is_not() {
        assert!(super::of_rule_decision("r", Some(2), 2, true, "act", "b", "b:a1", 0).is_empty());
        assert!(super::of_rule_decision("r", None, 99, true, "act", "b", "b:a1", 0).is_empty());
        let over = super::of_rule_decision("r", Some(2), 3, true, "act", "b", "b:a1", 0);
        assert_eq!(over.iter().map(|d| d.pattern.as_str()).collect::<Vec<_>>(), [super::OVER_DAILY]);
        assert!(over[0].title().contains("more than its daily 2"), "{}", over[0].title());
        let out = super::of_rule_decision("r", Some(2), 1, false, "act", "b", "b:a1", 0);
        assert_eq!(out.iter().map(|d| d.pattern.as_str()).collect::<Vec<_>>(), [super::OUT_OF_SCOPE]);
    }

    #[test]
    fn the_operator_turns_patterns_off_and_routes_them_but_went_ahead_stays_on_until_the_person_accepted_the_file() {
        let text = "off = [\"keys-disagree\", \"went-ahead\"]\n[route]\nover-daily = [\"ops\"]\n";
        let unaccepted = super::Settings::parse(text, false).unwrap();
        assert!(unaccepted.on(super::WENT_AHEAD) && unaccepted.went_ahead_kept);
        assert!(!unaccepted.on(super::KEYS_DISAGREE));
        assert_eq!(unaccepted.route["over-daily"], ["ops"]);
        let accepted = super::Settings::parse(text, true).unwrap();
        assert!(!accepted.on(super::WENT_AHEAD) && !accepted.went_ahead_kept);
        for (bad, why) in [
            ("off = [\"nothing\"]", "is no pattern"),
            ("[[pattern]]\nname = \"went-ahead\"\nwhen = { event = \"x\" }", "cpt's own"),
            ("[[pattern]]\nname = \"p\"\nwhen = {}", "1 to"),
            ("[route]\nwent-ahead = [\"Bad Name\"]", "channel"),
            ("loud = true", "unknown field"),
        ] {
            let e = super::Settings::parse(bad, true).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
    }

    #[test]
    fn an_operators_pattern_finds_the_lines_it_names_once_and_not_cpts_own_notices() {
        let p = super::Settings::parse(
            "[[pattern]]\nname = \"irreversible\"\ncompartment = \"z\"\nwhen = { event = \"executing\", effect = \"irreversible\" }\n",
            true,
        )
        .unwrap()
        .pattern;
        let mut f = super::Finder { patterns: p, ..Default::default() };
        let lines = [
            json!({ "tool": "cpt act", "event": "executing", "effect": "reversible", "compartment": "b", "act": "a1" }),
            json!({ "tool": "cpt act", "event": "executing", "effect": "irreversible", "compartment": "b", "act": "a2" }),
            json!({ "tool": "cpt act", "event": "executing", "effect": "irreversible", "act": "a3" }),
            json!({ "tool": "cpt doubtful", "event": "doubtful", "pattern": "over-daily", "decision": "act", "subject": "b:a4", "compartment": "b", "why": "w" }),
        ];
        for (i, l) in lines.iter().enumerate() {
            f.feed(i as u64, l);
        }
        let got: Vec<(&str, &str, Option<u64>)> = f.found.iter().map(|d| (d.pattern.as_str(), d.compartment.as_str(), d.seq)).collect();
        assert_eq!(got, [("irreversible", "b", Some(1)), ("irreversible", "z", Some(2)), (super::OVER_DAILY, "b", Some(3))]);
    }
}
