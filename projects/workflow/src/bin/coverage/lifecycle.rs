//! Project recorded activity onto current Work status. No goal, note, actor
//! name, source path or content digest belongs in the report.
use super::{digest, json, name, scan, Activity, Actor, BTreeMap, Openings, Value};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Serialize)]
struct Trace {
    interventions: BTreeSet<&'static str>,
    #[serde(skip)]
    failed_handoff: bool,
    origin: &'static str,
    person_took_proposal: bool,
    person_put: bool,
    person_opened: bool,
    handoff_attempted: bool,
    person_after_open: bool,
    status: &'static str,
}

struct Put {
    hash: String,
    person: bool,
    scout: bool,
}

// A put stores an absolute path. A Work stores a compartment-relative
// path. Retain only the source and direct child name, never the root.
#[derive(Default)]
struct Inbox {
    files: BTreeMap<(String, String), Put>,
    pending: BTreeMap<(String, String), Option<String>>,
}

impl Inbox {
    fn record(&mut self, e: &Value) -> Result<(), String> {
        let (source, hash, put) = match (e["event"].as_str(), e["access"].as_str()) {
            (Some("put"), Some("write")) => (&e["source"], &e["content_sha256"], true),
            (Some("scout-taken"), Some("intake")) => (&e["into"], &e["sha256"], false),
            _ => return Ok(()),
        };
        let source = source.as_str().filter(|s| name::ok(s)).ok_or("invalid intake source")?;
        let hash = digest(hash).ok_or("invalid intake digest")?;
        let person = Actor::parse(e["by"].as_str().filter(|s| !s.is_empty()).ok_or("missing intake actor")?).speaks_for_operator();
        let key = (source.to_owned(), hash.to_owned());
        if put {
            let path = e["path"].as_str().ok_or("missing intake path")?;
            let file = path.rsplit(['/', '\\']).next().filter(|s| !s.is_empty() && s.len() <= 100).ok_or("invalid intake filename")?;
            let location = (source.to_owned(), file.to_owned());
            if let Some(old) = self.files.insert(location, Put { hash: hash.to_owned(), person, scout: false }) {
                self.pending.remove(&(source.to_owned(), old.hash));
            }
            // A take has no path. Never guess between two identical inputs.
            self.pending.entry(key).and_modify(|name| *name = None).or_insert_with(|| Some(file.to_owned()));
            if self.files.len() > 100_000 {
                return Err("more than 100000 intake paths in the retained history".into());
            }
        } else if let Some(Some(file)) = self.pending.remove(&key) {
            if let Some(input) = self.files.get_mut(&(source.to_owned(), file)) {
                input.scout = input.hash == hash && person == input.person;
            }
        }
        Ok(())
    }

    fn lookup(&self, source: &str, row: &Value) -> Option<&Put> {
        let relative = row["item"].as_str()?;
        let file = relative.strip_prefix("inbox/")?.strip_prefix(source)?.strip_prefix('/')?;
        if file.len() > 100 || file.contains('/') {
            return None;
        }
        let input = self.files.get(&(source.to_owned(), file.to_owned()))?;
        (row["item_sha256"] == input.hash).then_some(input)
    }
}

pub(super) fn report(
    company: &str,
    items: &[Value],
    inventory: Openings<'_>,
    lines: impl Iterator<Item = Result<Value, String>>,
    summary: bool,
) -> Result<Value, String> {
    let mut traces = BTreeMap::<String, Trace>::new();
    let mut inbox = Inbox::default();
    scan(company, inventory, lines, |activity| {
        match activity {
            Activity::Intake { row, .. } => inbox.record(row)?,
            Activity::Work { id, event: "open", person, row, .. } => {
                let by = row["by"].as_str().ok_or("missing Work actor")?;
                let mut origin = "other";
                let mut person_put = false;
                if let Some((owner, source)) = by.strip_prefix("intake:").and_then(|s| s.split_once('/')) {
                    origin = "intake";
                    // Routed items cannot borrow a local proposal with identical bytes.
                    if owner == company {
                        if let Some(input) = inbox.lookup(source, row) {
                            person_put = input.person;
                            if input.scout {
                                origin = "scout";
                            }
                        }
                    }
                }
                let mut interventions = BTreeSet::new();
                if person_put {
                    interventions.insert(if origin == "scout" { "proposal_taken" } else { "item_put" });
                }
                if person {
                    interventions.insert("manual_open");
                }
                traces.insert(
                    id.to_owned(),
                    Trace {
                        origin,
                        interventions,
                        failed_handoff: false,
                        person_took_proposal: origin == "scout" && person_put,
                        person_put,
                        person_opened: person,
                        person_after_open: false,
                        handoff_attempted: false,
                        status: "open",
                    },
                );
            }
            Activity::Work { id, event, person, row, .. } => {
                let trace = traces.get_mut(id).ok_or("missing opening")?;
                let (status, signal) = match event {
                    "deliver" => ("delivered", "manual_delivery"),
                    "retract" => ("delivered", "acceptance_withdrawn"),
                    "verdict" => match row["verdict"].as_str() {
                        Some("accept") => ("accepted", "review_accept"),
                        Some("reject") => ("rejected", "review_reject"),
                        Some("rework") => ("open", "review_rework"),
                        _ => return Err("invalid Work verdict".into()),
                    },
                    "rounds" => (trace.status, "extra_rounds"),
                    "evidence" => (trace.status, "evidence_or_check"),
                    "handoff" => (trace.status, "manual_handoff"),
                    _ => (trace.status, "other_person_action"),
                };
                if person {
                    trace.interventions.insert(signal);
                    if trace.failed_handoff {
                        trace.interventions.insert("after_handoff_error");
                    }
                }
                if event == "handoff" {
                    trace.failed_handoff = row["error"].is_string();
                }
                trace.person_after_open |= person;
                trace.handoff_attempted |= event == "handoff";
                trace.status = status;
            }
        }
        Ok(())
    })?;
    drop(inbox);
    let mut statuses = BTreeMap::from([("open", 0), ("delivered", 0), ("accepted", 0), ("rejected", 0)]);
    let mut origins = BTreeMap::from([("scout", 0), ("intake", 0), ("other", 0)]);
    let mut without_person = 0;
    let mut signals = BTreeMap::new();
    let mut with_person = 0usize;
    let mut intervened = 0;
    let mut handed = 0;
    for item in items {
        let trace = traces.get(item["work"].as_str().ok_or("missing Work ID")?).ok_or("missing Work history")?;
        if item["status"] != trace.status {
            return Err("Work status differs from inventory, check history and retry".into());
        }
        *statuses.entry(trace.status).or_default() += 1usize;
        *origins.entry(trace.origin).or_default() += 1usize;
        intervened += usize::from(trace.person_after_open);
        handed += usize::from(trace.handoff_attempted);
        for signal in &trace.interventions {
            *signals.entry(*signal).or_insert(0usize) += 1;
        }
        if !trace.interventions.is_empty() {
            with_person += 1;
        } else if trace.status == "accepted" {
            without_person += 1usize;
        }
    }
    let accepted = statuses["accepted"];
    let mut out = json!({"schema":"cpt.work-lifecycle/1","compartment":company,"total":traces.len(),
        "origins":origins,"statuses":statuses,"with_recorded_person":with_person,"handoff_attempted":handed,"person_after_open":intervened,
        "accepted":accepted,"accepted_without_recorded_person":without_person,
        "share_of_accepted":(accepted>0).then_some(without_person as f64/accepted as f64),
        "summary":summary,"interventions":signals});
    if !summary {
        out["works"] = json!(traces);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openings;

    fn sample(status: &str, events: Vec<Value>) -> Result<Value, String> {
        let items = [json!({"work":"w1","opened_sha256":"a".repeat(64),"status":status})];
        let lines = events.into_iter().enumerate().map(|(i, mut event)| {
            event["compartment"] = json!("a");
            event["allowed"] = json!(true);
            Ok(json!({"line":i+1,"event":event}))
        });
        report("a", &items, openings(&items)?, lines, false)
    }

    fn work(event: &str, actor: &str) -> Value {
        json!({"tool":"cpt work","access":"work","event":event,"work":"w1","hash":"a".repeat(64),
               "item":"inbox/issues/test.md","item_sha256":"b".repeat(64),"by":actor,"verdict":"accept"})
    }

    fn put(by: &str) -> Value {
        json!({"tool":"cpt intake","access":"write","event":"put","source":"issues","content_sha256":"b".repeat(64),"by":by,"path":"/private/inbox/issues/test.md"})
    }

    fn take(by: &str) -> Value {
        json!({"tool":"cpt intake","access":"intake","event":"scout-taken","into":"issues","sha256":"b".repeat(64),"by":by})
    }

    #[test]
    fn only_a_prior_local_decision_with_matching_content_and_destination_counts() {
        for (by, origin) in [("intake:a/issues", "scout"), ("intake:b/issues", "intake"), ("intake:a/other", "intake"), ("agent", "other")] {
            let v = sample("open", vec![put("person:private"), take("person:private"), work("open", by)]).unwrap();
            assert_eq!(v["origins"][origin], 1);
            assert_eq!(v["works"]["w1"]["person_took_proposal"], origin == "scout");
            assert!(v["share_of_accepted"].is_null());
            assert!(!v.to_string().contains("private"));
        }
        let mut changed = work("open", "intake:a/issues");
        changed["item_sha256"] = json!("c".repeat(64));
        for rows in [vec![put("rule"), take("rule"), changed], vec![put("rule"), work("open", "intake:a/issues"), take("rule")]] {
            assert_eq!(sample("open", rows).unwrap()["origins"]["intake"], 1);
        }
    }

    #[test]
    fn person_at_any_observed_stage_excludes_the_work_from_the_numerator() {
        for stage in 0..=3 {
            let actor = |n| if stage == n { "person:x" } else { "rule" };
            let v = sample(
                "accepted",
                vec![
                    put(actor(1)),
                    take(actor(1)),
                    work("open", if stage == 2 { "person:x" } else { "intake:a/issues" }),
                    work("handoff", "agent"),
                    work("verdict", actor(3)),
                ],
            )
            .unwrap();
            assert_eq!(v["accepted"], 1);
            assert_eq!(v["accepted_without_recorded_person"], usize::from(stage == 0));
            assert_eq!(v["works"]["w1"]["handoff_attempted"], true);
        }
    }

    #[test]
    fn only_the_recorded_file_inherits_a_person_put_or_scout_decision() {
        let open = work("open", "intake:a/issues");
        let v = sample("accepted", vec![put("person:x"), open.clone(), work("verdict", "rule")]).unwrap();
        assert_eq!(v["works"]["w1"]["person_put"], true);
        assert_eq!(v["accepted_without_recorded_person"], 0);
        let mut copy = open.clone();
        copy["item"] = json!("inbox/issues/copy.md");
        let v = sample("open", vec![put("person:x"), take("person:x"), copy]).unwrap();
        assert_eq!(v["origins"]["intake"], 1);
        assert_eq!(v["with_recorded_person"], 0);
        let mut second = put("rule");
        second["path"] = json!("/private/inbox/issues/second.md");
        let v = sample("open", vec![put("rule"), second, take("rule"), open]).unwrap();
        assert_eq!(v["origins"]["scout"], 0);
    }

    #[test]
    fn distinguish_review_from_recovery_and_count_each_work_once() {
        let mut failed = work("handoff", "agent");
        failed["error"] = json!("private failure details");
        let mut rework = work("verdict", "person:x");
        rework["verdict"] = json!("rework");
        let v = sample("open", vec![work("open", "agent"), failed, work("rounds", "person:x"), work("rounds", "person:x"), rework]).unwrap();
        assert_eq!(v["interventions"], json!({"extra_rounds":1,"after_handoff_error":1,"review_rework":1}));
        assert_eq!(v["with_recorded_person"], 1);
        assert!(!v.to_string().contains("private"));
    }

    #[test]
    fn all_statuses_must_match_the_inventory() {
        let mut verdict = work("verdict", "rule");
        for (word, status) in [("rework", "open"), ("reject", "rejected")] {
            verdict["verdict"] = json!(word);
            let rows = vec![work("open", "agent"), work("deliver", "agent"), verdict.clone()];
            assert!(sample("delivered", rows.clone()).is_err());
            assert_eq!(sample(status, rows).unwrap()["statuses"][status], 1);
        }
        verdict["verdict"] = Value::Null;
        assert!(sample("open", vec![work("open", "agent"), verdict]).is_err());
    }

    #[test]
    fn large_summary_omits_ids_and_counts_each_work_once() {
        let n = 10_000;
        let items: Vec<_> = (0..n).map(|i| json!({"work":format!("w{i}"),"status":"open","opened_sha256":"a".repeat(64)})).collect();
        let lines = items.iter().enumerate().map(|(i, item)| {
            let mut row = work("open", if i % 2 == 0 { "agent" } else { "person:x" });
            row["compartment"] = json!("a");
            row["allowed"] = json!(true);
            row["work"] = item["work"].clone();
            Ok(json!({"line":i+1,"event":row}))
        });
        let v = report("a", &items, openings(&items).unwrap(), lines, true).unwrap();
        assert_eq!(v["total"], n);
        assert_eq!(v["statuses"]["open"], n);
        assert_eq!(v["with_recorded_person"], n / 2);
        assert!(v.get("works").is_none());
        assert!(v.to_string().len() < 1024);
    }

    #[test]
    fn retraction_removes_acceptance_and_disagreement_aborts_the_report() {
        let mut events = vec![work("open", "agent"), work("verdict", "rule")];
        assert!(sample("open", events.clone()).is_err());
        events.push(work("retract", "person:x"));
        assert!(sample("accepted", events.clone()).is_err());
        assert_eq!(sample("delivered", events).unwrap()["accepted"], 0);
    }
}
