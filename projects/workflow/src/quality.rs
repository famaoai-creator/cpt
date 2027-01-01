//! Evidence for similar manual work only. Never infer a verdict from a launch failure.
use super::*;

pub(super) type Candidate = (usize, String, String);

#[derive(Default)]
struct Record {
    accepted: u32,
    reworked: u32,
    rejected: u32,
    // Samples are only taken from accepted runs.
    samples: Vec<(Option<u64>, Option<u64>)>,
}

#[derive(Default)]
pub(super) struct History(BTreeMap<String, Record>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Exclusion {
    PlanUnavailable,
    ContextUnavailable,
    MissingProfile,
    ChangedProfile,
}

pub(super) fn matched_peak(report: &Value, run: &str, compartment: &str, profile: &str) -> std::result::Result<Option<u64>, Exclusion> {
    use Exclusion::*;
    let [item] = report["items"].as_array().ok_or(ContextUnavailable)?.as_slice() else { return Err(ContextUnavailable) };
    if item["run"] != run || item["compartment"] != compartment || item["ended"] != true {
        return Err(ContextUnavailable);
    }
    let previous = item["connection_profile_sha256"].as_str().filter(|s| cpt_client::is_sha256(s)).ok_or(MissingProfile)?;
    if !cpt_client::is_sha256(profile) {
        return Err(MissingProfile);
    }
    if previous != profile {
        return Err(ChangedProfile);
    }
    Ok(peak(item))
}

fn peak(item: &Value) -> Option<u64> {
    if !item["error"].is_null() {
        return None;
    }
    item["conversations"].as_array()?.iter().try_fold(0, |max, c| Some(max.max(c["peak"].as_u64().filter(|n| *n > 0)?))).filter(|n| *n > 0)
}

fn average(record: &Record, field: impl Fn(&(Option<u64>, Option<u64>)) -> Option<u64>) -> Option<u64> {
    let total = record.samples.iter().try_fold(0u128, |sum, sample| Some(sum + u128::from(field(sample)?)))?;
    total.checked_div(record.samples.len() as u128)?.try_into().ok()
}

impl Record {
    fn percent(&self) -> u32 {
        100 * self.accepted / (self.accepted + self.reworked + self.rejected).max(1)
    }
    // Laplace smoothing: one virtual acceptance and one virtual non-acceptance.
    fn adjusted_bps(&self) -> u32 {
        10_000 * (self.accepted + 1) / (self.accepted + self.reworked + self.rejected + 2)
    }
    fn ms(&self) -> Option<u64> {
        average(self, |s| s.0)
    }
    fn tokens(&self) -> Option<u64> {
        average(self, |s| s.1)
    }
}

impl History {
    pub(super) fn observe(
        &mut self,
        db: &dyn Db,
        scope: &str,
        work: &Work,
        verified: Option<&str>,
        mut context: impl FnMut(&str, &str) -> Option<Option<u64>>,
    ) -> Result<bool> {
        let rows = db.query(
            sql("SELECT a.revision, p.role, a.ask_ms, a.run FROM attempts a
            JOIN plans p ON p.reference=a.reference JOIN plan_work w ON w.reference=a.reference
            WHERE a.compartment_path=?1 AND a.work=?2 AND p.compartment=?3 AND w.opened_sha256=?4
            AND a.phase='submitted' AND a.run IS NOT NULL AND a.revision<=?5
            AND NOT EXISTS (SELECT 1 FROM plan_project j WHERE j.reference=a.reference)
            ORDER BY a.revision DESC LIMIT 16"),
            &[json!(scope), json!(work.id), json!(work.compartment), json!(work.opened_sha256), json!(work.reworks)],
        )?;
        let mut eligible = false;
        for row in rows {
            let role = row["role"].as_str().filter(|r| cpt_client::name::ok(r)).ok_or("invalid role in history")?;
            let earlier = row["revision"].as_u64().ok_or("invalid revision")? < u64::from(work.reworks);
            if !earlier && work.status != "rejected" && verified != Some(role) {
                continue;
            }
            let run = row["run"].as_str().filter(|r| !r.is_empty() && !r.starts_with('-') && !r.chars().any(char::is_control)).ok_or("invalid run")?;
            let Some(tokens) = context(role, run) else { continue };
            let record = self.0.entry(role.to_owned()).or_default();
            if earlier {
                record.reworked += 1;
            } else if work.status == "rejected" {
                record.rejected += 1;
            } else if verified == Some(role) {
                eligible = true;
                record.accepted += 1;
                record.samples.push((row["ask_ms"].as_u64(), tokens));
            }
        }
        Ok(eligible)
    }

    pub(super) fn rank(&self, candidates: &mut Vec<Candidate>) -> Value {
        let best = candidates.iter().map(|c| c.0).max().unwrap_or_default();
        candidates.retain(|c| c.0 + 5 >= best && self.0.get(&c.1).is_some_and(|r| r.accepted > 0));
        let all_ms = candidates.iter().all(|c| self.0[&c.1].ms().is_some());
        let all_tokens = candidates.iter().all(|c| self.0[&c.1].tokens().is_some());
        let key = |c: &Candidate| {
            let r = &self.0[&c.1];
            (std::cmp::Reverse(r.adjusted_bps()), r.reworked, std::cmp::Reverse(c.0), all_tokens.then(|| r.tokens()), all_ms.then(|| r.ms()))
        };
        candidates.sort_by_key(key);
        let mut comparison = Vec::new();
        for (similarity, role, source) in candidates.iter() {
            let r = &self.0[role];
            comparison.push(json!({"source":source,"role":role,"similarity_percent":similarity,
                "accepted":r.accepted,"reworked":r.reworked,"rejected":r.rejected,"acceptance_percent":r.percent(),"adjusted_acceptance_bps":r.adjusted_bps(),
                "mean_ask_ms":r.ms(),"mean_peak_input_tokens":r.tokens()}));
        }
        if let Some(top) = candidates.iter().map(key).min() {
            candidates.retain(|c| key(c) == top);
        }
        Value::Array(comparison)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_must_belong_to_the_completed_run() {
        let digest = "a".repeat(64);
        let mut v = json!({"items":[{"run":"r1","compartment":"demo","ended":true,"conversations":[{"peak":85},{"peak":230}]}]});
        let check = |v: &Value| matched_peak(v, "r1", "demo", &digest);
        assert_eq!(check(&v), Err(Exclusion::MissingProfile));
        v["items"][0]["connection_profile_sha256"] = json!(digest);
        assert_eq!(check(&v), Ok(Some(230)));
        assert_eq!(matched_peak(&v, "r2", "demo", &digest), Err(Exclusion::ContextUnavailable));
        assert_eq!(matched_peak(&v, "r1", "other", &digest), Err(Exclusion::ContextUnavailable));
        assert_eq!(matched_peak(&v, "r1", "demo", &"b".repeat(64)), Err(Exclusion::ChangedProfile));
        v["items"][0]["conversations"][0]["peak"] = Value::Null;
        assert_eq!(check(&v), Ok(None));
        v["items"][0]["ended"] = json!(false);
        assert_eq!(check(&v), Err(Exclusion::ContextUnavailable));
    }

    #[test]
    fn repeated_success_outweighs_a_single_perfect_review() {
        let mut history = History::default();
        let one = Record { accepted: 1, ..Default::default() };
        let several = Record { accepted: 4, rejected: 1, ..Default::default() };
        assert_eq!((one.percent(), one.adjusted_bps()), (100, 6666));
        assert_eq!((several.percent(), several.adjusted_bps()), (80, 7142));
        history.0.insert("first".into(), one);
        history.0.insert("second".into(), several);
        let mut choices = vec![(60, "first".into(), "w1".into()), (59, "second".into(), "w2".into())];
        history.rank(&mut choices);
        assert_eq!(choices, [(59, "second".to_owned(), "w2".to_owned())]);
    }

    #[test]
    fn compare_only_near_matches_and_complete_metrics() {
        let mut history = History::default();
        let sample = |ms, tokens| Record { accepted: 1, samples: vec![(Some(ms), tokens)], ..Default::default() };
        history.0.insert("writer".into(), sample(50, Some(400)));
        history.0.insert("editor".into(), sample(100, Some(200)));
        let rank = |h: &History, score| {
            let mut choices = vec![(60, "writer".to_string(), "w1".into()), (score, "editor".into(), "w2".into())];
            h.rank(&mut choices);
            choices[0].1.clone()
        };
        assert_eq!(rank(&history, 60), "editor");
        history.0.get_mut("editor").unwrap().samples[0].1 = None;
        assert_eq!(rank(&history, 60), "writer");
        history.0.get_mut("writer").unwrap().reworked = 1;
        assert_eq!(rank(&history, 55), "editor");
        assert_eq!(rank(&history, 54), "writer");
        history.0.get_mut("editor").unwrap().rejected = 1;
        assert_eq!(rank(&history, 55), "editor");
        assert_eq!(history.0["editor"].percent(), 50);
    }
}
