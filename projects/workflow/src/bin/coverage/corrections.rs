//! The person's corrections of this compartment's Work: a rework or reject verdict, or an
//! acceptance taken back, each recorded by `person:`. Rules (`policy:`), cpt's own checks and
//! reviewing agents are left out: what they said is the procedure's business (desk improve),
//! not the content's. The report points at the audit line, the Work and the review rounds
//! the person saved; it never carries a note, a quote or an edit (only the note's sha256).
use super::{digest, json, name, scan, Activity, BTreeMap, Openings, Value};

/// At most this many corrections in one report (the report says `truncated`).
pub(super) const MAX_CORRECTIONS: usize = 200;
/// At most this many review rounds named for one correction (the latest are kept).
const MAX_ROUNDS: usize = 20;
/// At most this many review rounds remembered over the whole history.
const MAX_REMEMBERED: usize = 100_000;
/// The drop source the console saves review rounds in (projects/console/src/review.rs).
const REVIEWS: &str = "reviews";

struct Correction {
    work: String,
    event: &'static str,
    line: u64,
    by: String,
    note_sha256: Option<String>,
}

#[derive(Default, Clone)]
struct Opened {
    recipe: Option<String>,
    recipe_sha256: Option<String>,
}

/// Whether `file` is a review round of `work`: `<stem>--<work>--review-NNN.json`, the form the
/// console writes. The older `<stem>--review-NNN.json` names no Work and is not attributed.
fn round_of<'a>(file: &'a str, works: &BTreeMap<String, Opened>) -> Option<&'a str> {
    let rest = file.strip_suffix(".json")?;
    let (head, n) = rest.rsplit_once("--review-")?;
    if n.len() != 3 || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (_, work) = head.rsplit_once("--")?;
    works.contains_key(work).then_some(work)
}

fn file_name(path: &str) -> Option<&str> {
    path.rsplit(['/', '\\']).next().filter(|f| !f.is_empty() && f.len() <= 100 && !f.starts_with('.'))
}

/// The rounds this compartment took in: its own polls and puts of `reviews`, never a route
/// from another compartment (whose rounds are that compartment's).
fn rounds_in(e: &Value) -> Vec<&str> {
    if e["source"] != REVIEWS {
        return Vec::new();
    }
    match (e["event"].as_str(), e["access"].as_str()) {
        (Some("poll"), Some("intake")) => e["landed"].as_array().into_iter().flatten().filter_map(|l| l["path"].as_str()).filter_map(file_name).collect(),
        (Some("put"), Some("write")) => e["path"].as_str().and_then(file_name).into_iter().collect(),
        _ => Vec::new(),
    }
}

pub(super) fn report(company: &str, inventory: Openings<'_>, lines: impl Iterator<Item = Result<Value, String>>, after: u64) -> Result<Value, String> {
    let mut opened = BTreeMap::<String, Opened>::new();
    let mut found = Vec::<Correction>::new();
    // (line, work, file) of each review round, in audit order.
    let mut rounds = Vec::<(u64, String, String)>::new();
    scan(company, inventory, lines, |activity| {
        match activity {
            Activity::Intake { line, row } => {
                for file in rounds_in(row) {
                    if let Some(work) = round_of(file, &opened) {
                        rounds.push((line, work.to_owned(), file.to_owned()));
                    }
                }
                if rounds.len() > MAX_REMEMBERED {
                    return Err(format!("more than {MAX_REMEMBERED} review rounds in the retained history"));
                }
            }
            Activity::Work { id, event: "open", row, .. } => {
                let recipe = row["recipe"].as_str().filter(|r| name::ok(r)).map(str::to_owned);
                opened.insert(id.to_owned(), Opened { recipe, recipe_sha256: digest(&row["recipe_sha256"]).map(str::to_owned) });
            }
            Activity::Work { id, event, person: true, row, line } => {
                let kind = match (event, row["verdict"].as_str()) {
                    ("verdict", Some("rework")) => "rework",
                    ("verdict", Some("reject")) => "reject",
                    ("retract", _) => "acceptance_withdrawn",
                    _ => return Ok(()),
                };
                let by = row["by"].as_str().filter(|b| name::line_ok(b, 200)).ok_or("invalid Work actor")?;
                let note = row["note"].as_str().map(str::trim).filter(|n| !n.is_empty());
                found.push(Correction {
                    work: id.to_owned(),
                    event: kind,
                    line,
                    by: by.to_owned(),
                    note_sha256: note.map(|n| cpt_client::sha256_hex(n.as_bytes())),
                });
            }
            Activity::Work { .. } => {}
        }
        Ok(())
    })?;
    // A round belongs to the first correction of its Work recorded after it was taken in; one
    // taken in after the Work's last correction (a poll that came late) to that last one.
    let mut by_work = BTreeMap::<&str, Vec<usize>>::new();
    for (i, c) in found.iter().enumerate() {
        by_work.entry(&c.work).or_default().push(i);
    }
    let mut named = vec![Vec::<&str>::new(); found.len()];
    for (line, work, file) in &rounds {
        let Some(list) = by_work.get(work.as_str()) else { continue };
        let at = list.iter().copied().find(|&i| found[i].line > *line).unwrap_or(*list.last().expect("a Work in by_work has a correction"));
        named[at].push(file);
    }
    let mut out = Vec::new();
    let mut truncated = false;
    for (c, files) in found.iter().zip(named.iter_mut()) {
        // Nothing the person said to learn from (a matter called off): no note and no round.
        if c.line <= after || (c.note_sha256.is_none() && files.is_empty()) {
            continue;
        }
        if out.len() == MAX_CORRECTIONS {
            truncated = true;
            break;
        }
        if files.len() > MAX_ROUNDS {
            files.drain(..files.len() - MAX_ROUNDS);
        }
        let o = opened.get(&c.work).cloned().unwrap_or_default();
        out.push(json!({"work":c.work,"event":c.event,"audit_line":c.line,"by":c.by,"recipe":o.recipe,"recipe_sha256":o.recipe_sha256,
            "review_rounds":files,"note_sha256":c.note_sha256}));
    }
    Ok(json!({"schema":"cpt.work-corrections/1","compartment":company,"after":after,"corrections":out,"truncated":truncated}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openings;

    fn sample(company: &str, events: Vec<Value>, after: u64) -> Result<Value, String> {
        let items = [json!({"work":"w1","opened_sha256":"a".repeat(64),"status":"open"})];
        let lines = events.into_iter().enumerate().map(|(i, mut event)| {
            if event.get("compartment").is_none() {
                event["compartment"] = json!("a");
            }
            event["allowed"] = json!(true);
            Ok(json!({"line":i+1,"event":event}))
        });
        report(company, openings(&items)?, lines, after)
    }

    fn work(event: &str, by: &str, verdict: &str, note: &str) -> Value {
        json!({"tool":"cpt work","access":"work","event":event,"work":"w1","hash":"a".repeat(64),"by":by,"verdict":verdict,"note":note,
               "recipe":"report","recipe_sha256":"c".repeat(64)})
    }

    fn poll(files: &[&str]) -> Value {
        let landed: Vec<_> = files.iter().map(|f| json!({"path":format!("inbox/reviews/{f}"),"sha256":"d".repeat(64),"works":[]})).collect();
        json!({"tool":"cpt intake","access":"intake","event":"poll","source":"reviews","kind":"drop","landed":landed})
    }

    #[test]
    fn only_the_person_s_rework_reject_and_withdrawal_are_corrections() {
        let rows = vec![
            work("open", "intake:a/briefs", "", ""),
            work("verdict", "policy:accept-reports (owner x)", "rework", "rule's note"),
            work("verdict", "cpt", "rework", "before_review failed"),
            work("advice", "agent:r1", "concerns", "reviewer's concern"),
            work("verdict", "person:p", "accept", "fine"),
            work("retract", "person:p", "", "the totals were wrong"),
            work("verdict", "person:p", "rework", "use the fiscal year"),
            work("verdict", "person:p", "reject", "secret quote"),
        ];
        let v = sample("a", rows, 0).unwrap();
        let events: Vec<_> = v["corrections"].as_array().unwrap().iter().map(|c| (c["event"].as_str().unwrap(), c["audit_line"].as_u64().unwrap())).collect();
        assert_eq!(events, [("acceptance_withdrawn", 6), ("rework", 7), ("reject", 8)]);
        let first = &v["corrections"][0];
        assert_eq!(first["by"], "person:p");
        assert_eq!(first["recipe"], "report");
        assert_eq!(first["note_sha256"], cpt_client::sha256_hex(b"the totals were wrong"));
        // Pointers only: no note, quote or reviewer's words.
        for said in ["totals", "fiscal", "secret", "concern", "rule's"] {
            assert!(!v.to_string().contains(said), "{said} in {v}");
        }
        assert_eq!(v["truncated"], false);
    }

    #[test]
    fn rounds_go_to_the_next_correction_of_their_work_and_silent_rejects_are_left_out() {
        let rows = vec![
            work("open", "person:p", "", ""),
            poll(&["minutes--w1--review-001.json", "minutes--w9--review-001.json", "minutes--review-002.json"]),
            work("verdict", "person:p", "rework", ""),
            poll(&["minutes--w1--review-002.json"]),
            work("verdict", "person:p", "reject", ""),
            poll(&["minutes--w1--review-003.json"]),
        ];
        let v = sample("a", rows.clone(), 0).unwrap();
        assert_eq!(v["corrections"][0]["review_rounds"], json!(["minutes--w1--review-001.json"]));
        assert_eq!(v["corrections"][1]["review_rounds"], json!(["minutes--w1--review-002.json", "minutes--w1--review-003.json"]));
        assert!(v["corrections"][0]["note_sha256"].is_null());
        // A reject with neither a note nor a round (a matter called off) teaches nothing.
        let v = sample("a", vec![work("open", "person:p", "", ""), work("verdict", "person:p", "reject", "  ")], 0).unwrap();
        assert_eq!(v["corrections"], json!([]));
        // A round routed in from another compartment is that compartment's, not ours.
        let mut routed = poll(&["minutes--w1--review-001.json"]);
        routed["event"] = json!("routed");
        let v = sample("a", vec![work("open", "person:p", "", ""), routed, work("verdict", "person:p", "rework", "")], 0).unwrap();
        assert_eq!(v["corrections"], json!([]));
    }

    #[test]
    fn after_skips_what_was_reported_and_the_limit_truncates() {
        let mut rows = vec![work("open", "person:p", "", "")];
        for i in 0..MAX_CORRECTIONS + 5 {
            rows.push(work("verdict", "person:p", "rework", &format!("note {i}")));
        }
        let v = sample("a", rows.clone(), 0).unwrap();
        assert_eq!(v["corrections"].as_array().unwrap().len(), MAX_CORRECTIONS);
        assert_eq!(v["truncated"], true);
        let last = v["corrections"][MAX_CORRECTIONS - 1]["audit_line"].as_u64().unwrap();
        let v = sample("a", rows, last).unwrap();
        assert_eq!(v["corrections"].as_array().unwrap().len(), 5);
        assert_eq!(v["truncated"], false);
        assert_eq!(v["corrections"][0]["audit_line"], last + 1);
    }

    #[test]
    fn another_compartment_s_rows_abort_the_report() {
        let mut foreign = work("verdict", "person:p", "rework", "b's note");
        foreign["compartment"] = json!("b");
        assert!(sample("a", vec![work("open", "person:p", "", ""), foreign], 0).is_err());
    }
}
