//! Queue evaluation. Panel reads never write grades. A reply, an escalation and a correct result
//! are separate observations. Grades have no effect on authorization.
use super::*;
mod checks;
pub use checks::review_one;
use checks::Book;
pub(crate) use checks::{question, save_grade};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Grade {
    Correct,
    Incorrect,
    Appropriate,
    Unnecessary,
    Uncertain,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Review {
    sample: String,
    case: String,
    rubric: String,
    reviewer: String,
    evidence: String,
    grade: Grade,
}

type Reviews = BTreeMap<String, Review>;

fn reviews(bytes: &[u8]) -> Result<Reviews, String> {
    let mut result = Reviews::new();
    for r in serde_json::from_slice::<Vec<Review>>(bytes).map_err(|_| "invalid queue-grades.json")? {
        if !cpt_client::is_sha256(&r.sample) || ![&r.case, &r.rubric, &r.reviewer, &r.evidence].iter().all(|id| cpt_client::name::id_ok(id)) {
            return Err("queue-grades.json needs a sample digest and single, bounded IDs".into());
        }
        if result.insert(r.sample.clone(), r).is_some() {
            return Err("duplicate sample in queue-grades.json".into());
        }
    }
    Ok(result)
}

fn in_scope(q: &Value, a: &Ask) -> bool {
    q["kind"] == "answer" && q["from"].as_str().is_some_and(|v| v.starts_with("run:")) && a.compartment().is_none_or(|c| q["compartment"] == c)
}

// A partial retry trail cannot establish either total cost or reviewer separation.
fn complete_attempt(e: &Value, index: usize) -> bool {
    let valid = |field: &str| e[field].as_str().is_some_and(cpt_client::name::id_ok);
    e["attempt_index"] == index
        && valid("run")
        && match e["turns"].as_u64() {
            Some(1) => e["verdict_run"].is_null(),
            Some(2) => valid("verdict_run") && e["run"] != e["verdict_run"],
            _ => false,
        }
}

pub(super) fn build(src: &Source, a: &Ask) -> Result<Panel, String> {
    let q = src.json(None, &["queue", "list", "--all"], "cpt.queue/1")?;
    // A human-only or empty queue needs no audit scan, price settlement or grade file.
    let targets: BTreeSet<_> = q["items"]
        .as_array()
        .ok_or("missing Queue items")?
        .iter()
        .filter(|item| in_scope(item, a) && (item["answer_source"] == "agent" || item["answer_attempt"].is_string()))
        .map(|item| (item["compartment"].as_str(), item["id"].as_str(), item["created"].as_i64()))
        .collect();
    if targets.is_empty() {
        return report(a, &q, &[], &Value::Null, &Book::default());
    }
    let grades = Book::load(src)?;
    let mut args = vec!["audit", "show", "-n", "2000"];
    if let Some(c) = a.compartment() {
        args.extend(["--compartment", c]);
    }
    let events = src.lines(&args, "cpt.audit-show/1");
    let costs = if events.as_ref().is_ok_and(|rows| {
        rows.iter().any(|line| {
            let e = &line["event"];
            e["event"] == "key"
                && e["decision"] == "answer"
                && e["question_created"].is_i64()
                && targets.contains(&(e["compartment"].as_str(), e["subject"].as_str(), e["question_created"].as_i64()))
        })
    }) {
        src.json(None, &["cost", "--by", "compartment,run,model"], "cpt.cost/1")
    } else {
        Ok(Value::Null)
    };
    let mut p = report(a, &q, events.as_deref().unwrap_or_default(), costs.as_ref().unwrap_or(&Value::Null), &grades)?;
    if costs.is_err() || events.is_err() {
        p.hint = Some(
            a.t(
                "監査または利用記録を取得できず、費用は不明です。正答率は採点済みのみ。",
                "Audit or usage unavailable. Costs unknown. Accuracy covers graded replies only.",
            )
            .into(),
        );
    }
    Ok(p)
}

#[derive(Default)]
struct Usage {
    models: BTreeSet<String>,
    attributed: bool,
    amount: f64,
    incomplete: bool,
}

#[derive(Default, Serialize)]
struct Agreement {
    compared: usize,
    agreed: usize,
    false_pass: usize,
}

#[derive(Default)]
struct Stats {
    total: usize,
    automatic: usize,
    priority: usize,
    agreement: BTreeMap<&'static str, Agreement>,
    answered: usize,
    escalated: usize,
    failed: usize,
    correct: usize,
    incorrect: usize,
    appropriate: usize,
    unnecessary: usize,
    times: Vec<i64>,
    priced: usize,
    sum: f64,
    reviewed: usize,
    review_priced: usize,
    review_sum: f64,
    combined_sum: f64,
    combined_priced: usize,
    samples: Vec<Value>,
}

// A digest kept in a file (or named by one): the same whichever way Console was built.
fn digest(v: &Value) -> String {
    cpt_client::sha256_hex(cpt_client::canonical_json(v))
}

// A later operator reply must not invalidate the review of the original escalation.
fn sample(q: &Value, outcome: &str) -> String {
    let target = json!([
        q["tree"],
        q["compartment"],
        q["id"],
        q["created"],
        q["from"],
        q["title"],
        q["options"],
        outcome,
        (outcome == "answer").then_some(&q["answer"])
    ]);
    digest(&target)
}

fn ratio(n: usize, d: usize) -> Value {
    if d == 0 {
        Value::Null
    } else {
        json!(format!("{:.1}% ({n}/{d})", 100.0 * n as f64 / d as f64))
    }
}

impl Stats {
    fn row(mut self, c: String, currency: &Value) -> Row {
        self.times.sort_unstable();
        let n = self.times.len();
        let median = (n > 0).then(|| (self.times[(n - 1) / 2] as f64 + self.times[n / 2] as f64) / 2.0);
        let attempted = self.answered + self.escalated + self.failed;
        let graded = self.correct + self.incorrect;
        let judged = self.appropriate + self.unnecessary;
        let combined_mean = (self.combined_priced > 0).then_some(self.combined_sum / self.combined_priced as f64);
        let mean = (self.priced > 0).then_some(self.sum / self.priced as f64);
        Row {
            key: c.clone(),
            cells: cells(&[
                ("compartment", json!(c)),
                ("total", json!(self.total)),
                ("priority", json!(self.priority)),
                ("automatic", json!(self.automatic)),
                ("attempted", json!(attempted)),
                ("accuracy", ratio(self.correct, graded)),
                ("pending_grade", json!(self.answered + self.escalated - graded - judged)),
                ("failed", json!(self.failed)),
                ("coverage", ratio(graded, self.answered)),
                ("handoff", ratio(self.escalated, attempted)),
                ("resolved", ratio(self.answered, attempted)),
                ("appropriate", ratio(self.appropriate, judged)),
                ("median", json!(median)),
                ("cost", json!(mean.map(|m| format!("{m:.6} {}", s(currency))))),
                ("priced", ratio(self.priced, attempted)),
                ("combined", json!(combined_mean.map(|m| format!("{m:.6} {}", s(currency))))),
                ("combined_priced", ratio(self.combined_priced, attempted)),
            ]),
            tone: if self.incorrect + self.failed > 0 {
                Some("bad".into())
            } else if self.priority > 0 || self.unnecessary > 0 || graded + judged < attempted {
                Some("warn".into())
            } else {
                None
            },
            compartment: Some(c),
            actions: vec![],
            detail: json!({"questions":self.total,"priority":self.priority,"automatic":self.automatic,"review_agreement":self.agreement,"agent_answers":self.answered,"escalations":self.escalated,"failed":self.failed,
                "correct":self.correct,"incorrect":self.incorrect,"ungraded_answers":self.answered-graded,
                "appropriate":self.appropriate,"unnecessary":self.unnecessary,"ungraded_escalations":self.escalated-judged,
                "timed_replies":n,"priced_questions":self.priced,"unknown_cost":attempted-self.priced,
                "reviewed":self.reviewed,"review_priced":self.review_priced,"known_review_cost":(self.review_priced>0).then_some(self.review_sum),
                "combined_priced":self.combined_priced,"mean_combined_cost":combined_mean,"mean_known_cost":mean,"currency":currency,"samples":self.samples}),
        }
    }
}

fn report(a: &Ask, queue: &Value, events: &[Value], costs: &Value, grades: &Book) -> Result<Panel, String> {
    // Only index launches named by matching answer events. Ambiguous run IDs
    // cannot be charged to either question.
    let mut usage = BTreeMap::<(&str, &str), Usage>::new();
    let mut keys = BTreeMap::<(&str, &str, i64), Vec<&Value>>::new();
    for line in events {
        let e = &line["event"];
        if e["event"] != "key" || e["decision"] != "answer" {
            continue;
        }
        if let (Some(c), Some(id), Some(t)) = (e["compartment"].as_str(), e["subject"].as_str(), e["question_created"].as_i64()) {
            if a.compartment().is_some_and(|wanted| wanted != c) {
                continue;
            }
            keys.entry((c, id, t)).or_default().push(e);
            for run in [e["run"].as_str(), e["verdict_run"].as_str()].into_iter().flatten() {
                usage.entry((c, run)).and_modify(|u| u.incomplete = true).or_default();
            }
        }
    }
    // Reserve each linked evaluation run once. A collision must not alter the
    // answering cost or charge the same reviewer twice.
    let mut review_usage = BTreeMap::<(&str, &str), Usage>::new();
    if !grades.advice.is_empty() {
        for q in queue["items"].as_array().into_iter().flatten().filter(|q| in_scope(q, a) && q["answer_source"] == "agent") {
            if let (Some(c), Some(advice)) = (q["compartment"].as_str(), grades.advice.get(&sample(q, "answer"))) {
                let k = (c, advice.run.as_str());
                if !usage.contains_key(&k) {
                    review_usage.entry(k).and_modify(|u| u.incomplete = true).or_default();
                }
            }
        }
    }
    for r in costs["rows"].as_array().into_iter().flatten() {
        let k = &r["key"];
        let (Some(c), Some(run)) = (k["compartment"].as_str(), k["run"].as_str()) else { continue };
        let Some(u) = usage.get_mut(&(c, run)).or_else(|| review_usage.get_mut(&(c, run))) else { continue };
        u.attributed = true;
        if let Some(m) = k["model"].as_str().filter(|m| cpt_client::name::word_ok(m, 128)) {
            if !u.models.insert(m.into()) {
                u.incomplete = true;
            }
        }
        if let Some(cost) = r["cost"].as_f64().filter(|v| *v >= 0.0) {
            u.amount += cost;
        } else {
            u.incomplete = true;
        }
    }
    let mut groups = BTreeMap::<String, Stats>::new();
    for q in queue["items"].as_array().ok_or("missing Queue items")? {
        if !in_scope(q, a) {
            continue;
        }
        let c = q["compartment"].as_str().ok_or("missing compartment")?;
        let stats = groups.entry(c.into()).or_default();
        stats.total += 1;
        let created = q["created"].as_i64().ok_or("missing creation time")?;
        let elapsed = q["answer"]["at"].as_i64().and_then(|t| t.checked_sub(created)).filter(|t| *t >= 0);
        if let Some(t) = elapsed {
            stats.times.push(t);
        }
        let id = q["id"].as_str().ok_or("missing question ID")?;
        let attempts = keys.get(&(c, id, created)).map(Vec::as_slice).unwrap_or_default();
        let outcome = match (q["answer_source"].as_str(), q["answer_attempt"].as_str()) {
            (Some("agent"), _) => {
                stats.answered += 1;
                "answer"
            }
            (_, Some("escalate")) => {
                stats.escalated += 1;
                "escalate"
            }
            (_, Some("empty_answer" | "no_verdict" | "not_an_option" | "foreign" | "agent_failed")) => {
                stats.failed += 1;
                "failed"
            }
            (_, Some("authority_changed" | "policy_changed" | "policy_error")) if !attempts.is_empty() => {
                stats.failed += 1;
                "failed"
            }
            _ => continue,
        };
        let digest = sample(q, outcome);
        let (review, assessment) = grades.assess(q, outcome, &digest, attempts, stats);
        let grade = review.as_ref();
        match (outcome, grade.map(|g| g.grade)) {
            ("answer", Some(Grade::Correct)) => stats.correct += 1,
            ("answer", Some(Grade::Incorrect)) => stats.incorrect += 1,
            ("escalate", Some(Grade::Appropriate)) => stats.appropriate += 1,
            ("escalate", Some(Grade::Unnecessary)) => stats.unnecessary += 1,
            (_, None | Some(Grade::Uncertain)) => (),
            _ => return Err("grade does not match the Queue outcome".into()),
        }
        let mut models = BTreeSet::new();
        let mut roles = Vec::new();
        let mut runs = BTreeSet::new();
        let mut complete = attempts.last().is_some_and(|e| outcome == "failed" || e["word"] == outcome) && costs["currency"].is_string();
        let mut amount = 0.0;
        for (i, e) in attempts.iter().enumerate() {
            complete &= complete_attempt(e, i);
            roles.push(e["role"].as_str().filter(|r| cpt_client::name::ok(r)));
            for field in ["run", "verdict_run"].into_iter().take(if e["turns"] == 2 { 2 } else { 1 }) {
                let Some(run) = e[field].as_str() else {
                    complete = false;
                    continue;
                };
                if !runs.insert(run) {
                    complete = false;
                    continue;
                }
                if let Some(u) = usage.get(&(c, run)) {
                    complete &= u.attributed && !u.incomplete;
                    amount += u.amount;
                    models.extend(u.models.iter().cloned());
                } else {
                    complete = false;
                }
            }
        }
        let cost = (complete && amount.is_finite()).then_some(amount);
        if let Some(value) = cost {
            stats.priced += 1;
            stats.sum += value;
        }
        let linked = grades.advice.contains_key(&digest);
        let review_cost = assessment["review_run"]
            .as_str()
            .and_then(|run| review_usage.get(&(c, run)))
            .filter(|u| u.attributed && !u.incomplete && u.amount.is_finite() && costs["currency"].is_string())
            .map(|u| u.amount);
        if linked {
            stats.reviewed += 1;
        }
        if let Some(value) = review_cost {
            stats.review_priced += 1;
            stats.review_sum += value;
        }
        let combined_cost = if linked { cost.zip(review_cost).map(|(x, y)| x + y) } else { cost };
        if let Some(value) = combined_cost {
            stats.combined_sum += value;
            stats.combined_priced += 1;
        }
        if !stats.sum.is_finite() || !stats.review_sum.is_finite() || !stats.combined_sum.is_finite() {
            return Err("answer cost overflow".into());
        }
        stats.samples.push(json!({"id":id,"sample":digest,"assessment":assessment,"outcome":outcome,"grade":grade.map(|r|r.grade),
            "basis":grade.map(|r|self::digest(&json!([c,&r.case,&r.rubric,&r.evidence]))),
            "case":grade.map(|r|&r.case),"created":created,"rubric":grade.map(|r|&r.rubric),"roles":roles,"models":models,
            "review_linked":linked,"review_cost":review_cost,"combined_cost":combined_cost,"observed_runs":runs.len(),"cost":cost,"reply_seconds":elapsed}));
    }
    let rows = groups.into_iter().map(|(c, g)| g.row(c, &costs["currency"])).collect();
    let columns = [
        ("compartment", "区画", "Compartment"),
        ("priority", "優先確認", "Priority"),
        ("automatic", "自動採点", "Auto-graded"),
        ("pending_grade", "採点待ち・保留", "Ungraded"),
        ("failed", "実行失敗", "Failed"),
        ("accuracy", "正答率", "Accuracy"),
        ("coverage", "採点率", "Graded"),
        ("handoff", "引き継ぎ率", "Escalated"),
        ("resolved", "AI 回答率", "Agent replied"),
        ("appropriate", "引き継ぎ妥当率", "Appropriate"),
        ("total", "質問数", "Questions"),
        ("attempted", "AI 試行質問数", "AI attempted"),
        ("median", "回答秒数の中央値", "Median reply (s)"),
        ("cost", "質問単価", "Cost per question"),
        ("priced", "費用判明率", "Priced"),
        ("combined", "評価込み単価", "With review"),
        ("combined_priced", "評価込み判明率", "Priced incl. review"),
    ]
    .map(|(k, j, e)| {
        col(k, a.t(j, e), if matches!(k, "priority" | "automatic" | "total" | "attempted" | "median" | "pending_grade" | "failed") { "number" } else { "text" })
    })
    .to_vec();
    Ok(panel(table(columns, rows, a.t("セッションからの質問はありません", "No session questions")), None))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(id: &str, outcome: &str) -> Value {
        let mut q = json!({"tree":"t","compartment":"a","kind":"answer","id":id,"title":"private material","from":"run:r1","created":100});
        if outcome == "answer" {
            q["answer_source"] = json!("agent");
            q["answer"] = json!({"note":"private answer","at":105});
        } else {
            q["answer_attempt"] = json!(outcome);
        }
        q
    }

    fn review(q: &Value, outcome: &str, grade: &str) -> Value {
        json!({"sample":sample(q,outcome),"case":"renewal","reviewer":"reviewer1","evidence":"ref-1","rubric":"v1","grade":grade})
    }

    fn row(qs: &[Value], events: &[Value], costs: &Value, feedback: &Value) -> Row {
        let a = Ask { compartment: Some("a".into()), ..Default::default() };
        let grades = Book { manual: reviews(feedback.to_string().as_bytes()).unwrap(), ..Book::default() };
        let p = report(&a, &json!({"items":qs}), events, costs, &grades).unwrap();
        let View::Table { mut rows, .. } = p.view else { panic!() };
        assert_eq!(rows.len(), 1);
        assert!(!serde_json::to_string(&rows).unwrap().contains("private"));
        rows.remove(0)
    }

    #[test]
    fn kept_digests_do_not_follow_the_order_keys_came_in() {
        let read = |text: &str| -> Value { serde_json::from_str(text).unwrap() };
        let mut q = question("q1", "answer");
        q["answer"] = read(r#"{"note":"n","at":105,"by":{"via":"rule:a","run":"r2"}}"#);
        let mut other = q.clone();
        other["answer"] = read(r#"{"by":{"run":"r2","via":"rule:a"},"at":105,"note":"n"}"#);
        assert_eq!(sample(&q, "answer"), sample(&other, "answer"));
        // Pinned: grades already saved name this digest.
        let sorted = r#"["t","a","q1",100,"run:r1","private material",null,"answer",{"at":105,"by":{"run":"r2","via":"rule:a"},"note":"n"}]"#;
        assert_eq!(sample(&q, "answer"), cpt_client::sha256_hex(sorted));
    }

    #[test]
    fn quality_requires_a_grade_and_a_matching_snapshot() {
        let mut qs = vec![
            question("q1", "answer"),
            question("q2", "answer"),
            question("q3", "answer"),
            question("q4", "escalate"),
            question("q5", "empty_answer"),
            question("q6", "shadow"),
            question("q7", "answer"),
        ];
        qs[6]["compartment"] = json!("b");
        let grades = json!([
            review(&qs[0], "answer", "correct"),
            review(&qs[1], "answer", "incorrect"),
            review(&qs[2], "answer", "uncertain"),
            review(&qs[3], "escalate", "appropriate")
        ]);
        qs[3]["answer_source"] = json!("operator");
        qs[3]["answer"] = json!({"note":"private followup","at":118});
        let result = row(&qs, &[], &Value::Null, &grades);
        assert_eq!(result.cells["accuracy"], "50.0% (1/2)");
        assert_eq!(result.cells["coverage"], "66.7% (2/3)");
        assert_eq!(result.cells["handoff"], "20.0% (1/5)");
        assert_eq!(result.cells["appropriate"], "100.0% (1/1)");
        assert_eq!(result.cells["total"], 6);
        assert_eq!(result.cells["pending_grade"], 1);
        assert_eq!(result.cells["failed"], 1);
        assert_eq!(result.tone.as_deref(), Some("bad"));
        assert_eq!(result.cells["median"], 5.0);
        assert_eq!(result.detail["unknown_cost"], 5);
        assert!(result.cells["cost"].is_null());
        qs[0]["answer"]["note"] = json!("changed");
        let stale = row(&qs[..1], &[], &Value::Null, &grades);
        assert!(stale.cells["accuracy"].is_null());
        assert_eq!(stale.detail["ungraded_answers"], 1);
    }

    #[test]
    fn all_roles_and_retries_count_once_or_the_whole_cost_is_unknown() {
        let qs = [question("q1", "answer")];
        let events = [
            json!({"event":{"event":"key","decision":"answer","compartment":"a","subject":"q1","question_created":100,"attempt_index":0,"turns":2,"run":"r1","verdict_run":"r2","word":"escalate"}}),
            json!({"event":{"event":"key","decision":"answer","compartment":"a","subject":"q1","question_created":100,"attempt_index":1,"turns":1,"run":"r3","word":"answer"}}),
        ];
        let price = |c: &str, r: &str, n: f64| json!({"key":{"compartment":c,"run":r,"model":"model"},"cost":n});
        let mut costs = json!({"currency":"USD","rows":[price("a","r1",0.01),price("a","r2",0.02),price("a","r3",0.03),price("b","r3",22.0)]});
        let result = row(&qs, &events, &costs, &json!([]));
        assert_eq!(result.cells["cost"], "0.060000 USD");
        assert_eq!(result.cells["handoff"], "0.0% (0/1)");
        assert_eq!(result.detail["samples"][0]["observed_runs"], 3);
        assert!(row(&qs, &events[1..], &costs, &json!([])).cells["cost"].is_null());
        assert!(row(&qs, &events[..1], &costs, &json!([])).cells["cost"].is_null());
        let mut reused = events[1].clone();
        reused["event"]["subject"] = json!("q2");
        let mixed = [events[0].clone(), events[1].clone(), reused];
        assert!(row(&qs, &mixed, &costs, &json!([])).cells["cost"].is_null());
        costs["rows"][1]["cost"] = Value::Null;
        assert!(row(&qs, &events, &costs, &json!([])).cells["cost"].is_null());
    }

    #[test]
    fn duplicate_or_ungrounded_grades_fail_closed() {
        let mut g = review(&question("q1", "answer"), "answer", "correct");
        assert!(reviews(json!([g, g]).to_string().as_bytes()).is_err());
        g["evidence"] = json!("");
        assert!(reviews(json!([g]).to_string().as_bytes()).is_err());
    }
}
