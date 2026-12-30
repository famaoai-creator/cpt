//! Operator-supplied answer keys and provisional reviews. No decisions or model
//! calls on the display path. A grade never makes a Queue answer authoritative.
use super::*;
use cpt_client::name;
use std::path::Path;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Test {
    Exact(Vec<String>),
    Defer,
    Review(String),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Check {
    question_key: String,
    case: String,
    rubric: String,
    evidence: String,
    since: i64,
    until: i64,
    test: Test,
    #[serde(default)]
    critical: bool,
    sample_percent: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Advice {
    sample: String,
    check: String,
    role: String,
    pub(super) run: String,
    grade: Grade,
}

#[derive(Default)]
pub(super) struct Book {
    pub(super) manual: Reviews,
    pub(super) checks: BTreeMap<String, Check>,
    pub(super) advice: BTreeMap<String, Advice>,
}

fn read(dir: &Path, file: &str) -> Result<Vec<u8>, String> {
    let path = dir.join(file);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(b"[]".to_vec()),
        Ok(m) if m.is_file() => (),
        _ => return Err(format!("{file} must be a readable regular file")),
    }
    cpt_client::files::read_file_at_most(&path, 1 << 20).map_err(|_| format!("cannot read {file} within 1 MiB"))
}

fn question_key(q: &Value) -> String {
    super::digest(&json!([q["tree"], q["compartment"], q["title"], q["options"]]))
}

fn pin(check: &Check) -> String {
    super::digest(&json!(check))
}

fn sampled(q: &Value, percent: u8) -> bool {
    let hash = super::digest(&json!([q["tree"], q["compartment"], q["id"], q["created"]]));
    u32::from_str_radix(&hash[..8], 16).expect("sha256 hex") % 100 < u32::from(percent)
}

impl Book {
    pub(super) fn load(src: &Source) -> Result<Self, String> {
        let dir = crate::source::config_folder(&src.exe)?;
        Self::from_dir(&dir)
    }

    fn from_dir(dir: &Path) -> Result<Self, String> {
        let mut book = Self { manual: reviews(&read(dir, "queue-grades.json")?)?, ..Self::default() };
        for c in serde_json::from_slice::<Vec<Check>>(&read(dir, "queue-checks.json")?).map_err(|_| "invalid queue-checks.json")? {
            let valid = match &c.test {
                Test::Exact(values) => (1..=32).contains(&values.len()) && values.iter().all(|s| name::line_ok(s, 512)),
                Test::Defer => true,
                Test::Review(criteria) => name::line_ok(criteria, 1000),
            };
            if !valid
                || !cpt_client::is_sha256(&c.question_key)
                || c.since >= c.until
                || c.sample_percent > 100
                || ![&c.case, &c.rubric, &c.evidence].iter().all(|s| name::id_ok(s))
                || book.checks.insert(c.question_key.clone(), c).is_some()
            {
                return Err("invalid or duplicate question in queue-checks.json".into());
            }
        }
        for a in serde_json::from_slice::<Vec<Advice>>(&read(dir, "queue-advice.json")?).map_err(|_| "invalid queue-advice.json")? {
            if !cpt_client::is_sha256(&a.sample)
                || !cpt_client::is_sha256(&a.check)
                || !name::ok(&a.role)
                || !name::id_ok(&a.run)
                || !matches!(a.grade, Grade::Correct | Grade::Incorrect | Grade::Uncertain)
                || book.advice.insert(a.sample.clone(), a).is_some()
            {
                return Err("invalid or duplicate assessment in queue-advice.json".into());
            }
        }
        Ok(book)
    }

    fn check(&self, q: &Value, key: &str) -> Option<&Check> {
        let c = self.checks.get(key)?;
        let created = q["created"].as_i64()?;
        let at = if q["answer_source"] == "agent" { q["answer"]["at"].as_i64()? } else { created };
        (q["tree"].is_string()
            && q["carries"] == false
            && q["person_only"] == false
            && q["decides"].is_null()
            && c.since <= created
            && created <= at
            && at < c.until)
            .then_some(c)
    }

    fn revision(&self, digest: &str, check: Option<&Check>) -> String {
        super::digest(&json!([digest, check, self.manual.get(digest), self.advice.get(digest)]))
    }

    pub(super) fn assess(&self, q: &Value, outcome: &str, digest: &str, attempts: &[&Value], stats: &mut Stats) -> (Option<Review>, Value) {
        let key = question_key(q);
        let check = self.check(q, &key);
        let recorded = self.manual.get(digest);
        let manual = recorded.filter(|m| check.is_none_or(|c| m.case == c.case && m.rubric == c.rubric && m.evidence == c.evidence));
        let stale = recorded.is_some() && manual.is_none();
        let mut proposed = None;
        let mut route = "manual";
        let mut reason = None;
        let mut advice = None;
        if let Some(c) = check {
            let note = q["answer"]["note"].as_str().filter(|s| !s.trim().is_empty());
            match (&c.test, outcome) {
                (Test::Exact(values), "answer") if note.is_some() => {
                    proposed = Some(if values.iter().any(|s| Some(s.as_str()) == note) { Grade::Correct } else { Grade::Incorrect });
                }
                (Test::Defer, "answer") => proposed = Some(Grade::Incorrect),
                (Test::Defer, "escalate") => proposed = Some(Grade::Appropriate),
                (Test::Review(_), "answer") => {
                    advice = self.advice.get(digest).filter(|a| a.check == pin(c) && independent(q, attempts, &a.role, Some(&a.run)));
                    proposed = advice.map(|a| a.grade);
                }
                _ => (),
            }
            if proposed.is_some() {
                route = if advice.is_some() { "agent" } else { "program" };
                if let Some(m) = manual.filter(|m| m.grade != Grade::Uncertain && proposed != Some(Grade::Uncertain)) {
                    let counts = stats.agreement.entry(route).or_default();
                    counts.compared += 1;
                    counts.agreed += usize::from(Some(m.grade) == proposed);
                    counts.false_pass += usize::from(matches!(proposed, Some(Grade::Correct | Grade::Appropriate)) && Some(m.grade) != proposed);
                }
            }
            reason = if c.critical {
                Some("critical")
            } else if matches!(proposed, Some(Grade::Incorrect | Grade::Uncertain)) {
                Some("verify")
            } else if sampled(q, c.sample_percent) {
                Some("sample")
            } else {
                None
            };
        }
        let mut final_grade = manual.cloned();
        if recorded.is_none() && route == "program" {
            if let (Some(c), Some(grade)) = (check, proposed) {
                final_grade = Some(Review {
                    sample: digest.into(),
                    case: c.case.clone(),
                    rubric: c.rubric.clone(),
                    evidence: c.evidence.clone(),
                    reviewer: "program".into(),
                    grade,
                });
                stats.automatic += 1;
            }
        }
        if stale {
            reason = Some("stale");
        } else if manual.is_some() {
            reason = manual.filter(|m| m.grade == Grade::Uncertain).map(|_| "verify");
        } else if final_grade.is_none() && reason.is_none() && outcome != "failed" {
            reason = Some(if outcome == "escalate" {
                "handoff"
            } else if advice.is_some() {
                "provisional"
            } else {
                "ungraded"
            });
        }
        let priority = outcome != "failed" && matches!(reason, Some("stale" | "critical" | "verify" | "sample" | "handoff"));
        stats.priority += usize::from(priority);
        let info = json!({"revision":self.revision(digest,check),"question_key":key,"source":if manual.is_some(){Some("manual")}else{final_grade.as_ref().map(|_|"program")},
            "proposed":proposed,"proposed_by":proposed.map(|_|route),"review":reason,"priority":priority,
            "review_run":advice.map(|a|&a.run),"review_role":advice.map(|a|&a.role),
            "check_case":check.map(|c|&c.case),"check_rubric":check.map(|c|&c.rubric)});
        (final_grade, info)
    }
}

// A different role and run do not establish independent model identity.
fn independent(q: &Value, attempts: &[&Value], role: &str, run: Option<&str>) -> bool {
    let Some(answerer) = q["answer"]["via"].as_str().and_then(|s| s.strip_prefix("rule:")) else { return false };
    name::ok(answerer)
        && answerer != role
        && attempts.last().is_some_and(|e| e["word"] == "answer" && e["role"] == answerer && e["run"].as_str().is_some_and(name::id_ok))
        && attempts.iter().enumerate().all(|(i, e)| {
            complete_attempt(e, i)
                && e["role"].as_str().is_some_and(name::ok)
                && e["role"] != role
                && run.is_none_or(|id| e["run"] != id && e["verdict_run"] != id)
        })
        && run.is_none_or(|id| q["from"] != format!("run:{id}"))
}

/// Explicit one-shot evaluation. Never called by a panel or refresh.
pub fn review_one(src: &Source, c: &str, id: &str, digest: &str, role: &str) -> Result<Value, String> {
    if !name::ok(c) || !name::ok(role) || !name::id_ok(id) || !cpt_client::is_sha256(digest) {
        return Err("invalid review target".into());
    }
    let dir = src.folder(c).ok_or("unknown compartment")?;
    let book = Book::load(src)?;
    let queue = src.json(None, &["queue", "list", "--all"], "cpt.queue/1")?;
    let q = queue["items"].as_array().and_then(|items| items.iter().find(|q| q["id"] == id && q["compartment"] == c)).ok_or("unknown question")?;
    if q["kind"] != "answer"
        || !q["from"].as_str().is_some_and(|v| v.starts_with("run:"))
        || q["answer_source"] != "agent"
        || sample(q, "answer") != digest
        || book.manual.contains_key(digest)
    {
        return Err("expected an ungraded agent answer with matching sample".into());
    }
    let check = book.check(q, &question_key(q)).ok_or("missing eligible check")?;
    let Test::Review(criteria) = &check.test else { return Err("expected review criteria".into()) };
    let pin = pin(check);
    if book.advice.get(digest).is_some_and(|a| a.check == pin) {
        return Err("advice already recorded".into());
    }
    let events = src.lines(&["audit", "show", "-n", "2000", "--compartment", c], "cpt.audit-show/1")?;
    let attempts: Vec<_> = events
        .iter()
        .map(|l| &l["event"])
        .filter(|e| e["event"] == "key" && e["decision"] == "answer" && e["compartment"] == c && e["subject"] == id && e["question_created"] == q["created"])
        .collect();
    if !independent(q, &attempts, role, None) {
        return Err("need answer audit evidence and a separate review role".into());
    }
    let note = q["answer"]["note"].as_str().filter(|s| !s.trim().is_empty()).ok_or("missing answer")?;
    let data = json!({"question":q["title"],"options":q["options"],"answer":note});
    let task = format!(include_str!("review.txt"), criteria = criteria, data = data);
    if task.len() > 8192 {
        return Err("review exceeds 8192 bytes".into());
    }
    let selector = format!("read-only:{c}:{role}");
    let reference = format!("review:{}", cpt_client::sha256_hex(format!("{selector}/{digest}/{pin}")));
    let reply = src
        .client(Some(dir))
        .call_within(&["ask", "--role", &selector, "--ref", &reference, &task], "cpt.ask/1", 1 << 20, std::time::Duration::from_secs(120))
        .map_err(|_| "review failed; inspect cpt audit")?;
    let v = &reply.value;
    let run = v["run"].as_str().filter(|s| name::id_ok(s)).ok_or("missing review run")?;
    let [turn] = v["turns"].as_array().map(Vec::as_slice).unwrap_or_default() else { return Err("expected one review turn".into()) };
    if !reply.held
        || v["ref"] != reference
        || turn["task"] != task
        || turn.get("error").is_some()
        || !independent(q, &attempts, role, Some(run))
        || !["written", "denied", "read_from_others", "derived_from"].iter().all(|k| v["facts"][*k].as_array().is_some_and(Vec::is_empty))
    {
        return Err("invalid review evidence".into());
    }
    let grade = match turn["answer"].as_str().map(str::trim) {
        Some("correct") => Grade::Correct,
        Some("incorrect") => Grade::Incorrect,
        Some("uncertain") => Grade::Uncertain,
        _ => return Err("invalid review result".into()),
    };
    Ok(json!(Advice { sample: digest.into(), check: pin, role: role.into(), run: run.into(), grade }))
}

fn check_grant(src: &Source, token: &str) -> Result<(), String> {
    let grant = src
        .client(None)
        .env(cpt_client::env::CONSOLE_GRANT, token)
        .call_within(&["console", "list"], "cpt.console-grants/1", 1 << 20, std::time::Duration::from_secs(5))
        .map_err(|_| "cannot verify Console grant")?;
    if !grant.held || grant.value["this"] != true {
        return Err("Console grant expired or revoked".into());
    }
    Ok(())
}

/// The Queue as it is now, for a console whose grant still holds.
fn current_queue(src: &Source, token: &str) -> Result<Value, String> {
    check_grant(src, token)?;
    let snapshot = src
        .client(None)
        .call_within(&["queue", "list", "--all"], "cpt.queue/1", 8 << 20, std::time::Duration::from_secs(10))
        .map_err(|_| "cannot refresh Queue; retry")?;
    if !snapshot.held {
        return Err("cannot refresh Queue; retry".into());
    }
    Ok(snapshot.value)
}

/// The question a sample digest names, and whether the agent answered or handed it over.
fn graded<'a>(queue: &'a Value, wanted: &str) -> Result<(&'a Value, &'static str), String> {
    let scope = Ask::default();
    queue["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|q| in_scope(q, &scope))
        .find_map(|q| {
            let outcome = if q["answer_source"] == "agent" {
                "answer"
            } else if q["answer_attempt"] == "escalate" {
                "escalate"
            } else {
                return None;
            };
            (sample(q, outcome) == wanted).then_some((q, outcome))
        })
        .ok_or_else(|| "answer changed; reload the panel".into())
}

/// One question's text for the person who grades it, with the IDs its record would have.
/// Only for a console that acts for the person: panels never carry the text.
pub(crate) fn question(src: &Source, body: &Value) -> Result<Value, String> {
    let token = src.person.as_deref().ok_or("start Console from a terminal to grade answers")?;
    let wanted = body["sample"].as_str().filter(|s| cpt_client::is_sha256(s)).ok_or("missing sample")?;
    let queue = current_queue(src, token)?;
    let (q, outcome) = graded(&queue, wanted)?;
    let book = Book::load(src)?;
    let key = question_key(q);
    let check = book.check(q, &key);
    let recorded = book.manual.get(wanted);
    let reviewer = recorded.map_or("operator", |r| &r.reviewer);
    // Made IDs name this question and this reply alone: queue_compare never takes two such
    // records for the same case under the same evidence.
    let ids = match (check, recorded) {
        (Some(c), _) => json!({ "case": c.case, "rubric": c.rubric, "evidence": c.evidence, "reviewer": reviewer }),
        (None, Some(r)) => json!({ "case": r.case, "rubric": r.rubric, "evidence": r.evidence, "reviewer": reviewer }),
        (None, None) => json!({ "case": format!("auto-{}", &key[..16]), "rubric": "operator-check-v1",
            "evidence": format!("auto-{}", &wanted[..16]), "reviewer": reviewer }),
    };
    let answer = (outcome == "answer").then(|| q["answer"]["note"].as_str().filter(|n| !n.trim().is_empty()).or(q["answer"]["word"].as_str()));
    Ok(json!({ "title": q["title"], "options": q["options"].as_array().cloned().unwrap_or_default(), "outcome": outcome,
        "answer": answer.flatten(), "rule": check.map(|c| &c.test), "ids": ids, "revision": book.revision(wanted, check) }))
}

/// Store only an explicit operator review. Refreshes and model advice cannot write.
pub(crate) fn save_grade(src: &Source, body: &Value) -> Result<(), String> {
    let token = src.person.as_deref().ok_or("start Console from a terminal to grade answers")?;
    let revision = body["revision"].as_str().filter(|s| cpt_client::is_sha256(s)).ok_or("missing grade revision")?;
    let mut input = reviews(json!([body["review"]]).to_string().as_bytes())?;
    let (digest, review) = input.pop_first().ok_or("missing review")?;
    // Check before running Queue sync or creating a directory or lock file.
    let queue = current_queue(src, token)?;
    let (q, outcome) = graded(&queue, &digest)?;
    if !matches!(
        (outcome, review.grade),
        ("answer", Grade::Correct | Grade::Incorrect) | ("escalate", Grade::Appropriate | Grade::Unnecessary) | (_, Grade::Uncertain)
    ) {
        return Err("grade does not match the Queue outcome".into());
    }
    let dir = crate::source::config_folder(&src.exe)?;
    std::fs::create_dir_all(&dir).map_err(|_| "cannot open Console config folder")?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("queue-grades.lock"))
        .map_err(|_| "cannot open grade lock")?;
    let _guard = cpt_client::files::Locked::wait_for(lock, std::time::Duration::from_secs(2)).map_err(|_| "grade file busy; retry")?;
    let mut book = Book::from_dir(&dir)?;
    let check = book.check(q, &question_key(q));
    if book.revision(&digest, check) != revision {
        return Err("grade or criteria changed; reload the panel".into());
    }
    if check.is_some_and(|c| c.case != review.case || c.rubric != review.rubric || c.evidence != review.evidence) {
        return Err("case, rubric or evidence differs from queue-checks.json".into());
    }
    book.manual.insert(digest, review);
    let bytes = serde_json::to_vec(&book.manual.into_values().collect::<Vec<_>>()).map_err(|_| "cannot encode grades")?;
    if bytes.len() > 1 << 20 {
        return Err("queue-grades.json exceeds 1 MiB".into());
    }
    // A grant can be revoked while waiting for another writer.
    check_grant(src, token)?;
    cpt_client::files::replace_private(&dir.join("queue-grades.json"), &bytes).map_err(|_| "cannot save queue-grades.json".into())
}

#[cfg(test)]
mod independence_tests {
    use super::*;

    #[test]
    fn reviewer_is_distinct_from_requester_and_every_turn_in_complete_history() {
        let q = json!({"from":"run:requester","answer":{"via":"rule:writer"}});
        let first = json!({"attempt_index":0,"role":"reader","run":"read","turns":2,"verdict_run":"retry","word":"escalate"});
        let second = json!({"attempt_index":1,"role":"writer","run":"answer","turns":1,"word":"answer"});
        for role in ["reader", "writer", "judge"] {
            for run in ["requester", "read", "retry", "answer", "review"] {
                for attempts in [vec![&first, &second], vec![&second], vec![&first], vec![&second, &first], vec![]] {
                    let expected = role == "judge" && run == "review" && attempts == [&first, &second];
                    assert_eq!(independent(&q, &attempts, role, Some(run)), expected, "{role} {run} {attempts:?}");
                }
            }
        }
    }
}
