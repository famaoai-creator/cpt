//! Proposals of a compartment's next work, made from its own records: a read-only role reads
//! what cpt recorded (each recipe's works and review notes, the compartment's holds, the files
//! of the folders the label names) and proposes what to do next. A proposal is not work: the
//! person (or a `dispatch` rule of theirs) takes it, and only then it is an item of a drop
//! source, which the intake treats like any other.
//!
//! ```toml
//! [scout]
//! role = "scout"                 # write = [], shell = false, connections = []
//! into = "issues"                # the drop source a taken proposal is put into
//! every = "1d"                   # at most this often (1h to 30d; 1d)
//! daily = 3                      # proposals a day, at most (1 to 20; 3)
//! records = ["work/reviews"]     # folders of this compartment whose files it may cite
//! person_only = ["checks"]       # words that make a proposal the person's (besides cpt's own)
//! ```
//!
//! Rules kept here:
//! * It runs on the intake's tick (`cpt intake poll`, `watch`, the schedule), never on its own:
//!   only when `every` passed and the records changed since its last run, and not while
//!   `all`, `compartment:<c>` or `source:<c>/scout` is held.
//! * The scout is told only the compartment's own records ([`records`]); it reads, it writes
//!   nothing. What it answers is material: cpt keeps a proposal only when each record it cites
//!   is there, and at most `daily` a day.
//! * No repeats: a proposal is the same as another when their titles are the same (case,
//!   punctuation and spacing aside). One like a proposal that waits, or like an open item of the
//!   `into` source (its first line is the title; it is open until every work that names it
//!   ended: a taken proposal's and the person's own issues alike), is not made; one like a taken
//!   or dropped proposal is made again only when the records it cites changed.
//! * A proposal that would widen rights or change rules, the judge or the checks (its scope is
//!   not `work`, or a person-only word starts one of the words of its title or change) is the
//!   person's alone: no rule takes it.
//! * Taking puts its text in `inbox/<into>/` with `cpt intake put`'s checks; the source's
//!   recipes and filters then do what they do with any item.
//! * The log has who proposed, took or dropped what (the id, the sha256 of the text): never the
//!   text, which stays in the state folder, the person's to read.
use crate::audit;
use crate::handoff::Agent;
use crate::intake::{compartments, Compartment};
use crate::label::{CompartmentId, Label};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// `[scout]` of a label.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scout {
    /// The label's role whose agent reads the records and proposes. It only reads.
    pub role: String,
    /// The drop source a taken proposal is put into.
    pub into: String,
    #[serde(default)]
    pub every: Option<String>,
    #[serde(default = "three")]
    pub daily: u32,
    /// Folders of the compartment whose files are records it may cite (`file:<path>`).
    #[serde(default)]
    pub records: Vec<String>,
    /// Words that make a proposal the person's, besides [`PERSON_WORDS`].
    #[serde(default)]
    pub person_only: Vec<String>,
}

fn three() -> u32 {
    3
}

/// How often it runs when `every` is not given.
pub const DEFAULT_EVERY: i64 = 86400;
/// Words of a proposal about rights or rules: whoever takes it, it is the person.
pub const PERSON_WORDS: [&str; 10] = ["label", "allow", "autonomy", "policy", "rule", "gate", "cedar", "permission", "rights", "judge"];
/// The most record files it is told of.
pub const MAX_FILES: usize = 200;
pub use cpt_work::scout::{parse, Draft, MAX_TASK_RECORDS};

impl Scout {
    /// Both labels have been validated. A rule may see fewer records, run less
    /// often or reserve more decisions for the person, but cannot redirect work.
    pub(crate) fn narrows(&self, old: &Self) -> bool {
        self.role == old.role
            && self.into == old.into
            && self.every_secs() >= old.every_secs()
            && self.daily <= old.daily
            && self.records.iter().all(|r| old.records.contains(r))
            && old.person_only.iter().all(|w| self.person_only.contains(w))
    }

    /// Display the interval of a validated label. Execution always checks the schedule.
    pub fn every_secs(&self) -> i64 {
        self.every.as_deref().and_then(|e| crate::intake::duration(e).ok()).unwrap_or(DEFAULT_EVERY)
    }

    pub(crate) fn schedule(&self) -> Result<i64, String> {
        let secs = self.every.as_deref().map(cpt_client::duration).transpose().map_err(|e| format!("[scout] every: {e}"))?.unwrap_or(DEFAULT_EVERY);
        if !(3600..=30 * 86400).contains(&secs) {
            return Err("[scout]: every is from 1h to 30d".into());
        }
        if !(1..=20).contains(&self.daily) {
            return Err("[scout]: daily is from 1 to 20".into());
        }
        Ok(secs)
    }
}

/// Validate both access and timing when admitting a scout configuration.
pub fn check(l: &Label) -> Result<(), String> {
    check_access(l)?;
    if let Some(s) = &l.scout {
        s.schedule()?;
    }
    Ok(())
}

pub(crate) fn check_access(l: &Label) -> Result<(), String> {
    let Some(s) = &l.scout else { return Ok(()) };
    let bad = |why: &str| Err(format!("[scout]: {why}"));
    match l.role.get(&s.role) {
        None => return bad(&format!("role names a role of this label ([role.{}] is missing)", s.role)),
        Some(r) if !crate::intake::reads_only(r) => {
            return bad(&format!("the scout [role.{}] only reads: write = [], shell = false, connections = []", s.role))
        }
        Some(_) => {}
    }
    if !l.intake.get(&s.into).is_some_and(|x| x.kind == crate::intake::Kind::Drop) {
        return bad(&format!("into names a drop source of this label ([intake.{}] kind = \"drop\")", s.into));
    }
    for f in &s.records {
        let p = Path::new(f);
        let first = p.components().next().and_then(|c| c.as_os_str().to_str()).unwrap_or_default();
        if f.is_empty() || p.is_absolute() || !p.components().all(|c| matches!(c, std::path::Component::Normal(_))) || first == crate::life::INBOX {
            return bad(&format!("records {f:?}: a folder inside the compartment's folder, without '..', not inbox/"));
        }
    }
    if s.person_only.iter().any(|w| w.trim().is_empty() || w.chars().any(char::is_control) || w.chars().count() > 60) {
        return bad("person_only is a list of words, each one line of at most 60 characters");
    }
    Ok(())
}

// ---- the records -------------------------------------------------------------------------

/// What the scout reads: the compartment's own records, by key (`recipe:<name>`,
/// `hold:<scope>`, `tokens:<c>/<work>`, `file:<path>`). The same records give the same summary.
pub fn records(root: &Path, state: &Path, c: &Compartment) -> Result<BTreeMap<String, Value>, String> {
    let mut out = BTreeMap::new();
    for mut row in crate::handoff::stats(root, Some(&c.id), None)? {
        let recipe = row["recipe"].as_str().unwrap_or_default().to_owned();
        if let Some(o) = row.as_object_mut() {
            o.remove("compartment");
            o.remove("recipe");
        }
        out.insert(format!("recipe:{recipe}"), row);
    }
    // The holds of this compartment only: another's are not its information.
    let id = c.id.as_str();
    for h in crate::autonomy::holds(state)? {
        let (kind, rest) = h.scope.split_once(':').unwrap_or_default();
        let ours = match kind {
            "compartment" => rest == id,
            "recipe" | "source" | "process" | "matter" => rest.split_once('/').is_some_and(|(x, _)| x == id),
            "ext" => rest.split('/').nth(1) == Some(id),
            _ => false,
        };
        if ours {
            out.insert(format!("hold:{}", h.scope), json!({ "reason": h.reason, "by": h.by, "at": h.at }));
        }
    }
    // The tokens each of its works used: the settled launches, as `cpt cost --by work` sums them.
    for r in crate::usage::report(root, None, &["compartment", "work"], None, None)? {
        if r.key.get("compartment").map(String::as_str) != Some(id) {
            continue;
        }
        if let Some(w) = r.key.get("work").filter(|w| w.as_str() != "other") {
            out.insert(format!("tokens:{w}"), json!({ "launches": r.launches, "tokens": r.tokens }));
        }
    }
    if let Some(s) = &c.label.scout {
        let mut files = Vec::new();
        for f in &s.records {
            walk(&c.dir, &c.dir.join(f), 3, &mut files);
        }
        files.sort();
        for (rel, sha, bytes) in files.into_iter().take(MAX_FILES) {
            out.insert(format!("file:{rel}"), json!({ "sha256": sha, "bytes": bytes }));
        }
    }
    Ok(out)
}

/// The plain files under `dir` (no links), `depth` folders down: (path in the compartment,
/// sha256, bytes).
fn walk(base: &Path, dir: &Path, depth: u32, out: &mut Vec<(String, String, u64)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(m) = fs::symlink_metadata(e.path()) else { continue };
        let name = e.file_name();
        if name.to_string_lossy().starts_with('.') || out.len() >= MAX_FILES * 4 {
            continue;
        }
        if m.is_dir() && depth > 0 {
            walk(base, &e.path(), depth - 1, out);
        } else if m.is_file() && m.len() <= crate::intake::DROP_BYTES {
            let Ok(b) = fs::read(e.path()) else { continue };
            let rel = e.path().strip_prefix(base).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            out.push((rel, audit::sha256_hex(&b), m.len()));
        }
    }
}

fn digest(v: &impl Serialize) -> String {
    audit::sha256_hex(&serde_json::to_vec(v).unwrap_or_default())
}

// ---- proposals ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Proposed,
    Taken,
    Dropped,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Proposed => "waiting",
            State::Taken => "taken",
            State::Dropped => "dropped",
        }
    }
}

/// One proposal of next work.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Proposal {
    pub id: String,
    pub title: String,
    pub seen: String,
    pub why: String,
    pub change: String,
    /// The keys of the records it comes from.
    pub records: Vec<String>,
    /// The sha256 of those records when it was made: a proposal like a taken or dropped one
    /// is made again only when this differs.
    pub cited: String,
    /// Why only the person takes it (its scope is rules, or it names a person-only word).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    pub state: State,
    pub at: i64,
    /// The scout's launch.
    #[serde(default)]
    pub run: Option<String>,
    #[serde(default)]
    pub decided_by: Option<String>,
    /// Where it was put when taken.
    #[serde(default)]
    pub item: Option<String>,
}

impl Proposal {
    /// The text a taken proposal becomes, and a person reads.
    pub fn text(&self, c: &CompartmentId) -> String {
        let records: String = self.records.iter().map(|r| format!("- {r}\n")).collect();
        format!(
            "# {}\n\nProposed from compartment {c}'s own records (proposal {c}/{}).\n\n## What was seen\n{}\n\n## The records it comes from\n{records}\n## Why it matters\n{}\n\n## What would change\n{}\n",
            self.title, self.id, self.seen, self.why, self.change
        )
    }

    /// The name its item has in the `into` folder: its title's hash and its id (a proposal made
    /// again once the work of the first ended is put beside it, never over it).
    pub fn item_name(&self) -> String {
        format!("scout-{}-{}.md", &audit::sha256_hex(same_key(&self.title).as_bytes())[..16], self.id)
    }
}

/// What makes two proposals the same: their titles, without case, punctuation or spacing.
pub fn same_key(title: &str) -> String {
    title.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect::<Vec<_>>().join(" ")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Book {
    #[serde(default)]
    next: u64,
    #[serde(default)]
    items: Vec<Proposal>,
    #[serde(default)]
    last_run: Option<i64>,
    /// The records' sha256 at the last run the scout answered.
    #[serde(default)]
    last_records: Option<String>,
    #[serde(default)]
    day: String,
    #[serde(default)]
    made_today: u32,
}

fn book_dir(root: &Path, state: &Path) -> Result<PathBuf, String> {
    Ok(state.join("trees").join(crate::store::tree_identity(root)?).join("scout"))
}

/// The book of `c`, locked while it is changed (the tick, the person and a rule may all).
fn with_book<T>(root: &Path, state: &Path, c: &CompartmentId, f: impl FnOnce(&mut Book) -> Result<T, String>) -> Result<T, String> {
    let dir = book_dir(root, state)?;
    crate::platform::create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _lock = crate::platform::lock_file(&dir.join(format!(".{c}.lock")))?;
    let p = dir.join(format!("{c}.json"));
    let mut b: Book = match fs::read_to_string(&p) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Book::default(),
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    let out = f(&mut b)?;
    crate::channel::write_json(&p, &serde_json::to_value(&b).map_err(|e| e.to_string())?)?;
    Ok(out)
}

fn load(root: &Path, state: &Path, c: &Compartment) -> Result<Book, String> {
    let p = book_dir(root, state)?.join(format!("{}.json", c.id));
    let mut book: Book = match fs::read_to_string(&p) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Book::default()),
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    if let Some(s) = &c.label.scout {
        for p in &mut book.items {
            apply_reservation(p, s);
        }
    }
    Ok(book)
}

/// Preserve the original restriction and also honor new words on pending proposals.
fn apply_reservation(p: &mut Proposal, s: &Scout) {
    if p.state == State::Proposed && p.person.is_none() {
        p.person = reserved_word(&p.title, &p.change, s);
    }
}

/// Why the person alone takes `d`, if only they do.
fn person_only(d: &Draft, s: &Scout) -> Option<String> {
    if d.scope != "work" {
        return Some(format!("its scope is {:?}, not work", d.scope));
    }
    reserved_word(&d.title, &d.change, s)
}

fn reserved_word(title: &str, change: &str, s: &Scout) -> Option<String> {
    // A word matches at the start of a word ("rule" in "rules", not "gate" in "investigate").
    let text = format!(" {} ", same_key(&format!("{title} {change}")));
    let word = PERSON_WORDS.iter().map(|w| w.to_string()).chain(s.person_only.iter().cloned()).find(|w| {
        let w = same_key(w);
        !w.is_empty() && text.contains(&format!(" {w}"))
    })?;
    Some(format!("it names {word:?}: rights, rules, the judge and the checks are the person's"))
}

/// The most items of the `into` folder compared with a proposal.
pub const MAX_ITEMS: usize = 2000;

/// The items of the `into` source that are still open, by title (the key [`same_key`] gives
/// their first line, without `#`), with their file names. An item is open until it has a work
/// and every work whose goal names it ended (accepted, rejected, or its matter ended): the
/// person's own issues and taken proposals alike.
pub fn open_items(root: &Path, c: &Compartment, s: &Scout) -> Result<Vec<(String, String)>, String> {
    use std::io::Read;
    let Ok(rd) = fs::read_dir(c.dir.join(crate::life::INBOX).join(&s.into)) else { return Ok(Vec::new()) };
    let works: Vec<crate::work::Work> = crate::work::load(root, &c.id)?.into_values().collect();
    let mut out = Vec::new();
    for e in rd.flatten().take(MAX_ITEMS) {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let named: Vec<&crate::work::Work> = works.iter().filter(|w| w.goal.contains(&name)).collect();
        let ended = |w: &&crate::work::Work| matches!(w.status, crate::work::Status::Accepted | crate::work::Status::Rejected) || w.matter_ended.is_some();
        if !named.is_empty() && named.iter().all(ended) {
            continue;
        }
        let mut head = Vec::new();
        let Ok(f) = fs::File::open(e.path()) else { continue };
        if f.take(4096).read_to_end(&mut head).is_err() {
            continue;
        }
        let first = String::from_utf8_lossy(&head).lines().map(|l| l.trim().trim_start_matches('#').trim().to_owned()).find(|l| !l.is_empty());
        let key = same_key(&first.unwrap_or_default());
        if !key.is_empty() {
            out.push((key, name));
        }
    }
    Ok(out)
}

/// Why `d` is not kept, if it is not: it lacks a part, cites a record that is not there, has
/// the title of an open item of `into` (`open`, from [`open_items`]), or is the same as one
/// that waits or that was taken or dropped on the same records.
fn refused(s: &Scout, b: &Book, d: &Draft, cited: &str, have: &BTreeMap<String, Value>, open: &[(String, String)]) -> Option<String> {
    if [&d.title, &d.seen, &d.why, &d.change].iter().any(|x| x.trim().is_empty()) || d.records.is_empty() {
        return Some("a proposal has PROPOSAL, SEEN, RECORDS, WHY and CHANGE".into());
    }
    if let Some(r) = d.records.iter().find(|r| !have.contains_key(*r)) {
        return Some(format!("it cites {r:?}, which is not among the records"));
    }
    let key = same_key(&d.title);
    if key.is_empty() {
        return Some("its title has no words".into());
    }
    if let Some(p) = b.items.iter().find(|p| same_key(&p.title) == key && (p.state == State::Proposed || p.cited == cited)) {
        return Some(format!("the same as {} ({}), and its records did not change", p.id, p.state.word()));
    }
    if let Some((_, name)) = open.iter().find(|(k, _)| *k == key) {
        return Some(format!("an open item has the same title ({}/{name})", s.into));
    }
    None
}

/// What the scout is asked: the records, how to answer, and what was proposed before.
pub fn task_of(c: &CompartmentId, left: u32, before: &[Proposal], have: &BTreeMap<String, Value>) -> String {
    let recent = before.iter().rev().take(30).map(|p| (p.title.as_str(), p.state.word()));
    cpt_work::scout::task(c.as_str(), left, recent, have)
}

/// Whether a live `dispatch` rule takes a proposal: the name it decides in, or `None`.
pub type ByRule<'a> = &'a dyn Fn(&crate::autonomy::Ask) -> Option<String>;

/// What one run of a compartment's scout did.
#[derive(Debug, Clone, Serialize)]
pub struct Scouted {
    pub compartment: String,
    /// ran, or error.
    pub outcome: &'static str,
    pub proposed: Vec<String>,
    /// Proposals not kept, with why.
    pub refused: Vec<String>,
    /// Proposals a rule took.
    pub taken: Vec<String>,
    pub run: Option<String>,
    pub error: Option<String>,
}

/// The subject of the decision on proposal `id` of `c`, and its source in a rule.
fn subject(c: &CompartmentId, id: &str) -> (String, String) {
    (format!("{c}/scout/{id}"), format!("{c}/scout"))
}

/// Run the scouts that are due (their `every` passed and their records changed), keep what
/// they propose, and let live `dispatch` rules take what is not the person's.
pub fn run(root: &Path, state: &Path, agent: &dyn Agent, by: &str, now: i64, rule: ByRule) -> Result<Vec<Scouted>, String> {
    run_for(root, state, agent, by, now, rule, None)
}

/// Limit work at its source. Authorized routes still resolve against all destinations.
pub fn run_for(root: &Path, state: &Path, agent: &dyn Agent, by: &str, now: i64, rule: ByRule, only: Option<&CompartmentId>) -> Result<Vec<Scouted>, String> {
    let today: String = crate::clock::rfc3339(now).chars().take(10).collect();
    let policy = match cpt_client::env::config_dir() {
        Some(d) => crate::autonomy::load(&d)?,
        None => crate::autonomy::Policy::default(),
    };
    let mut out = Vec::new();
    for c in compartments(root)? {
        if only.is_some_and(|id| id != &c.id) {
            continue;
        }
        let Some(s) = c.label.scout.clone() else { continue };
        if crate::autonomy::held(state, &[format!("compartment:{}", c.id), format!("source:{}/scout", c.id)])?.is_some() {
            continue;
        }
        let mut row = Scouted { compartment: c.id.to_string(), outcome: "ran", proposed: vec![], refused: vec![], taken: vec![], run: None, error: None };
        let every = match s.schedule() {
            Ok(secs) => secs,
            Err(e) => {
                row.outcome = "error";
                row.error = Some(e);
                out.push(row);
                continue;
            }
        };
        let b = load(root, state, &c)?;
        let left = if b.day == today { s.daily.saturating_sub(b.made_today) } else { s.daily };
        let eligible = left > 0 && b.last_run.is_none_or(|t| now.saturating_sub(t) >= every);
        // Avoid hashing record folders on every watch tick. Pending decisions still run.
        let changed = if eligible {
            let have = records(root, state, &c)?;
            let hash = digest(&have);
            (b.last_records.as_ref() != Some(&hash)).then_some((have, hash))
        } else {
            None
        };
        let due = changed.is_some();
        if let Some((have, now_records)) = changed {
            let open = open_items(root, &c, &s)?;
            let h = agent.ask(&c.dir, &s.role, None, &task_of(&c.id, left, &b.items, &have), &format!("scout:{}", c.id));
            row.run = h.run.clone();
            let error = h.error.clone();
            let made = with_book(root, state, &c.id, |b| {
                b.last_run = Some(now);
                if b.day != today {
                    (b.day, b.made_today) = (today.clone(), 0);
                }
                if error.is_some() {
                    return Ok(Vec::new());
                }
                b.last_records = Some(now_records.clone());
                let mut made = Vec::new();
                for d in parse(&h.answer) {
                    if b.made_today >= s.daily {
                        row.refused.push(format!("{}: the day's {} are made", d.title, s.daily));
                        continue;
                    }
                    let cited_map: BTreeMap<&String, &Value> = d.records.iter().filter_map(|r| have.get_key_value(r)).collect();
                    let cited = digest(&cited_map);
                    if let Some(why) = refused(&s, b, &d, &cited, &have, &open) {
                        row.refused.push(format!("{}: {why}", d.title));
                        continue;
                    }
                    b.next = b.next.max(1);
                    let p = Proposal {
                        id: format!("s{}", b.next),
                        person: person_only(&d, &s),
                        title: d.title,
                        seen: d.seen,
                        why: d.why,
                        change: d.change,
                        records: d.records,
                        cited,
                        state: State::Proposed,
                        at: now,
                        run: h.run.clone(),
                        decided_by: None,
                        item: None,
                    };
                    b.next += 1;
                    b.made_today += 1;
                    b.items.push(p.clone());
                    made.push(p);
                }
                Ok(made)
            })?;
            for p in &made {
                audit::append(
                    root,
                    &json!({ "tool": "cpt intake", "access": "intake", "event": "scout-proposed", "allowed": true, "compartment": c.id,
                             "proposal": p.id, "sha256": audit::sha256_hex(p.text(&c.id).as_bytes()), "records": p.records,
                             "person_only": p.person.is_some(), "role": s.role, "run": h.run, "by": by }),
                )?;
                row.proposed.push(p.id.clone());
            }
            if let Some(e) = error {
                (row.outcome, row.error) = ("error", Some(e));
            }
        }
        // What waits, a live rule takes (one written since, too); never what is the person's.
        // A new proposal is put to the rules once (a shadow rule records what it would do);
        // one that waits from before, only when a live rule would decide it.
        let current = if due { load(root, state, &c)? } else { b };
        for p in current.items.into_iter().filter(|p| p.state == State::Proposed && p.person.is_none()) {
            let (item, src) = subject(&c.id, &p.id);
            let ask = crate::autonomy::Ask {
                decision: "dispatch",
                compartment: c.id.as_str(),
                source: Some(&src),
                subject: &item,
                what: "take",
                ..Default::default()
            };
            let fresh = row.proposed.contains(&p.id);
            if !fresh
                && !matches!(crate::autonomy::consider(state, &policy, &ask, now)?, crate::autonomy::Considered::Rule(r) if r.mode == crate::autonomy::Mode::Live)
            {
                continue;
            }
            if let Some(rule_by) = rule(&ask) {
                match decide(root, state, &c.id, &p.id, Decide::Take, &rule_by) {
                    Ok(_) => row.taken.push(p.id.clone()),
                    Err(e) => row.refused.push(format!("{}: {e}", p.id)),
                }
            }
        }
        if due || !row.taken.is_empty() || !row.refused.is_empty() {
            out.push(row);
        }
    }
    Ok(out)
}

/// What is decided of a proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decide {
    Take,
    Drop,
}

/// Take proposal `id` of `c` (it becomes an item of the `[scout] into` source) or drop it, as
/// `by`: the person, or a rule (`policy:…`), which never takes one that is the person's.
pub fn decide(root: &Path, state: &Path, c: &CompartmentId, id: &str, d: Decide, by: &str) -> Result<Value, String> {
    let comp = compartments(root)?.into_iter().find(|x| &x.id == c).ok_or_else(|| format!("'{c}' is not an active compartment"))?;
    let s = comp.label.scout.clone().ok_or_else(|| format!("{c}'s label has no [scout]"))?;
    s.schedule()?;
    // Checked, put and marked under the book's lock: a person and a rule deciding at once
    // put it once (docs/formal/work/scout_take_once.py).
    let (p, put) = with_book(root, state, c, |b| {
        let p = b.items.iter_mut().find(|p| p.id == id).ok_or_else(|| format!("no proposal {id} of {c} (cpt intake scout lists them)"))?;
        if p.state != State::Proposed {
            return Err(format!("{id} is {} already", p.state.word()));
        }
        let put = match d {
            Decide::Drop => None,
            Decide::Take => {
                apply_reservation(p, &s);
                if let (Some(why), false) = (&p.person, by.starts_with("person:")) {
                    return Err(format!("{c}/{id} is the person's to take ({why}), not {by}'s"));
                }
                Some(crate::intake::put(root, state, c, &s.into, &p.item_name(), &p.text(c), by)?)
            }
        };
        p.state = if put.is_some() { State::Taken } else { State::Dropped };
        p.decided_by = Some(by.into());
        p.item = put.as_ref().and_then(|v| v["path"].as_str()).map(str::to_owned);
        Ok((p.clone(), put))
    })?;
    let word = if d == Decide::Take { "take" } else { "drop" };
    audit::append(
        root,
        &json!({ "tool": "cpt intake", "access": "intake", "event": format!("scout-{}", if d == Decide::Take { "taken" } else { "dropped" }),
                 "allowed": true, "compartment": c, "proposal": id, "sha256": audit::sha256_hex(p.text(c).as_bytes()), "into": s.into, "by": by }),
    )?;
    if by.starts_with("person:") {
        crate::autonomy::person_decided(state, &["dispatch"], &subject(c, id).0, word, by)?;
    }
    Ok(json!({ "compartment": c, "proposal": id, "state": p.state, "item": put.map(|v| v["path"].clone()) }))
}

/// Every compartment's proposals, the waiting ones first.
pub fn list(root: &Path, state: &Path) -> Result<Vec<Value>, String> {
    let mut rows = Vec::new();
    for c in compartments(root)?.into_iter().filter(|c| c.label.scout.is_some()) {
        let b = load(root, state, &c)?;
        for p in b.items.iter().rev() {
            rows.push((
                p.state != State::Proposed,
                json!({ "compartment": c.id, "id": p.id, "state": p.state, "title": p.title, "seen": p.seen, "records": p.records,
                        "why": p.why, "change": p.change, "person_only": p.person, "at": crate::clock::rfc3339(p.at),
                        "run": p.run, "decided_by": p.decided_by, "item": p.item }),
            ));
        }
    }
    rows.sort_by_key(|(decided, _)| *decided);
    Ok(rows.into_iter().map(|(_, v)| v).collect())
}

/// The proposals that wait on the person (or a rule), with their compartment.
pub fn waiting(root: &Path, state: &Path) -> Result<Vec<(CompartmentId, Proposal)>, String> {
    let mut out = Vec::new();
    for c in compartments(root)?.into_iter().filter(|c| c.label.scout.is_some()) {
        out.extend(load(root, state, &c)?.items.into_iter().filter(|p| p.state == State::Proposed).map(|p| (c.id.clone(), p)));
    }
    Ok(out)
}

/// What the person reads in the queue.
pub fn title(c: &CompartmentId, p: &Proposal) -> String {
    let person = p.person.as_deref().map(|w| format!(" — yours alone: {w}")).unwrap_or_default();
    format!(
        "next work for {c} ({}, from its records {}): {} — seen: {} — why: {} — change: {}{person}. take puts it in its intake; drop drops it",
        p.id,
        p.records.join(" "),
        p.title,
        p.seen,
        p.why,
        p.change
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_gives_its_proposals_and_a_title_is_the_same_without_case_or_punctuation() {
        let d = parse(
            "Here:\nPROPOSAL: Fix the flaky test on Linux\nSEEN: three holds\n- **RECORDS**: hold:recipe:x/fix, file:work/failures/m3.md\nWHY: rounds run out\nCHANGE: one test\nSCOPE: work\n\nPROPOSAL: Widen the label\nSEEN: s\nRECORDS: recipe:fix\nWHY: w\nCHANGE: c\n",
        );
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].records, vec!["hold:recipe:x/fix", "file:work/failures/m3.md"]);
        assert_eq!((d[0].scope.as_str(), d[1].scope.as_str()), ("work", ""));
        assert!(parse("NONE").is_empty());
        assert_eq!(same_key("Fix the flaky test, on Linux!"), same_key("fix  the flaky TEST on linux"));
        let s = Scout { role: "r".into(), into: "i".into(), every: None, daily: 3, records: vec![], person_only: vec!["checks".into()] };
        assert!(person_only(&d[0], &s).is_none());
        assert!(person_only(&d[1], &s).is_some(), "no scope: the person's");
        let checks = Draft { scope: "work".into(), change: "Relax the checks".into(), ..d[0].clone() };
        assert!(person_only(&checks, &s).unwrap().contains("checks"));
        let rules = Draft { change: "Two new rules for merging".into(), ..checks.clone() };
        assert!(person_only(&rules, &s).unwrap().contains("rule"), "at the start of a word");
        let investigate = Draft { title: "Investigate the slow build".into(), change: "Cache the downloads".into(), ..checks };
        assert!(person_only(&investigate, &s).is_none(), "gate is not in investigate");
    }
    #[test]
    fn a_draft_is_refused_without_its_parts_its_records_or_when_it_repeats_a_proposal_or_an_open_item() {
        let s = Scout { role: "r".into(), into: "issues".into(), every: None, daily: 3, records: vec![], person_only: vec![] };
        let have: BTreeMap<String, Value> = [("recipe:fix".to_owned(), Value::Null)].into();
        let d = Draft {
            title: "Fix the test".into(),
            seen: "s".into(),
            records: vec!["recipe:fix".into()],
            why: "w".into(),
            change: "c".into(),
            scope: "work".into(),
        };
        let mut b = Book::default();
        assert_eq!(refused(&s, &b, &d, "h1", &have, &[]), None);
        for missing in [Draft { why: " ".into(), ..d.clone() }, Draft { records: vec![], ..d.clone() }] {
            assert_eq!(refused(&s, &b, &missing, "h1", &have, &[]).unwrap(), "a proposal has PROPOSAL, SEEN, RECORDS, WHY and CHANGE");
        }
        let ghost = Draft { records: vec!["recipe:fix".into(), "file:x".into()], ..d.clone() };
        assert_eq!(refused(&s, &b, &ghost, "h1", &have, &[]).unwrap(), "it cites \"file:x\", which is not among the records");
        assert_eq!(refused(&s, &b, &Draft { title: "!!".into(), ..d.clone() }, "h1", &have, &[]).unwrap(), "its title has no words");
        let open = [("fix the test".to_owned(), "a.md".to_owned())];
        assert_eq!(refused(&s, &b, &d, "h1", &have, &open).unwrap(), "an open item has the same title (issues/a.md)");
        let p = |id: &str, state: State, cited: &str| Proposal {
            id: id.into(),
            title: "FIX the test!".into(),
            seen: String::new(),
            why: String::new(),
            change: String::new(),
            records: vec![],
            cited: cited.into(),
            person: None,
            state,
            at: 0,
            run: None,
            decided_by: None,
            item: None,
        };
        b.items = vec![p("p1", State::Taken, "h0"), p("p2", State::Dropped, "h1")];
        assert_eq!(refused(&s, &b, &d, "h2", &have, &[]), None, "taken or dropped on other records");
        assert_eq!(refused(&s, &b, &d, "h1", &have, &open).unwrap(), "the same as p2 (dropped), and its records did not change");
        b.items.push(p("p3", State::Proposed, "h0"));
        assert_eq!(refused(&s, &b, &d, "h2", &have, &[]).unwrap(), "the same as p3 (waiting), and its records did not change");
    }
}
