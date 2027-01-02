#![forbid(unsafe_code)]
//! Compare an independent list of obligations with one compartment's Work events.
use cpt_client::{actor::Actor, name, Cpt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, IsTerminal, Read};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    compartment: String,
    expected: Vec<String>,
}

struct Plan {
    compartment: String,
    expected: BTreeSet<String>,
}

fn plan(input: impl Read) -> Result<Plan, String> {
    let mut bytes = Vec::new();
    const MAX: usize = 1 << 20;
    input.take(MAX as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > MAX {
        return Err("plan exceeds 1 MiB".into());
    }
    let p: Input = serde_json::from_slice(&bytes).map_err(|_| "expected JSON with compartment and expected references")?;
    name::check("compartment", &p.compartment)?;
    let mut expected = BTreeSet::new();
    if p.expected.len() > 10000 {
        return Err("split the plan into at most 10000 references per run".into());
    }
    for (i, r) in p.expected.into_iter().enumerate() {
        if !name::reference_ok(&r) {
            return Err(format!("expected[{i}] must be a Work reference (1-128 ASCII letters, digits or ._:/-)"));
        }
        if !expected.insert(r) {
            return Err(format!("remove duplicate reference at expected[{i}]"));
        }
    }
    Ok(Plan { compartment: p.compartment, expected })
}

// Borrow the inventory so the audit stream needs no copy of its hashes.
// None marks an opening already observed (old logs can repeat an ID).
type Openings<'a> = BTreeMap<&'a str, Option<&'a str>>;

fn digest(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| cpt_client::is_sha256(s))
}

fn openings(items: &[Value]) -> Result<Openings<'_>, String> {
    let mut out = BTreeMap::new();
    for item in items {
        let id = item["work"].as_str().filter(|s| name::id_ok(s)).ok_or("invalid inventory ID")?;
        let hash = digest(&item["opened_sha256"]).ok_or("invalid opening hash")?;
        if out.insert(id, Some(hash)).is_some() {
            return Err("duplicate inventory ID".into());
        }
    }
    Ok(out)
}

#[path = "coverage/advice.rs"]
mod advice;
#[path = "coverage/corrections.rs"]
mod corrections;
#[path = "coverage/lifecycle.rs"]
mod lifecycle;

// `line`: the audit line, for reports that name where an event was recorded.
enum Activity<'a> {
    Intake { line: u64, row: &'a Value },
    Work { id: &'a str, event: &'a str, person: bool, row: &'a Value, line: u64 },
}

// Both reports consume the same scoped stream and canonical opening per ID.
fn scan(
    compartment: &str,
    mut inventory: Openings<'_>,
    lines: impl Iterator<Item = Result<Value, String>>,
    mut visit: impl FnMut(Activity<'_>) -> Result<(), String>,
) -> Result<(), String> {
    let mut last = 0;
    for line in lines {
        let line = line?;
        last = line["line"].as_u64().filter(|n| *n > last).ok_or("invalid audit order")?;
        let e = &line["event"];
        if e["compartment"] != compartment {
            return Err("unexpected audit compartment".into());
        }
        if e["tool"] == "cpt intake" && e["allowed"] == true {
            visit(Activity::Intake { line: last, row: e })?;
            continue;
        }
        if e["tool"] != "cpt work" || e["allowed"] == false {
            continue;
        }
        if e["access"] != "work" || e["allowed"] != true {
            return Err("malformed Work activity".into());
        }
        let id = e["work"].as_str().filter(|s| name::id_ok(s)).ok_or("invalid Work ID")?;
        let event = e["event"].as_str().ok_or("missing Work event")?;
        let person = Actor::parse(e["by"].as_str().filter(|s| !s.is_empty()).ok_or("missing Work actor")?).speaks_for_operator();
        let opening = inventory.get_mut(id).ok_or("Work inventory changed or incomplete, retry the report")?;
        if event == "open" {
            let Some(hash) = opening.take() else { continue };
            if e["hash"] != hash {
                return Err("Work opening differs from inventory, check the audit log".into());
            }
        } else if opening.is_some() {
            return Err("Work activity precedes its opening, check audit retention".into());
        }
        visit(Activity::Work { id, event, person, row: e, line: last })?;
    }
    if inventory.values().any(Option::is_some) {
        return Err("missing Work openings, check audit retention and retry".into());
    }
    Ok(())
}

fn report(p: &Plan, inventory: Openings<'_>, lines: impl Iterator<Item = Result<Value, String>>) -> Result<Value, String> {
    let mut missing: BTreeSet<_> = p.expected.iter().map(String::as_str).collect();
    let mut matched = BTreeMap::new();
    let mut touched = BTreeSet::new();
    let mut person_opened = 0;
    let mut unreferenced = 0;
    scan(&p.compartment, inventory, lines, |activity| {
        let Activity::Work { id, event, person, row: e, .. } = activity else { return Ok(()) };
        if event == "open" {
            let Some(source) = e.get("source") else {
                unreferenced += 1;
                return Ok(());
            };
            let reference = source["reference"].as_str().filter(|r| name::reference_ok(r)).ok_or("invalid Work source")?;
            if let Some(key) = missing.take(reference) {
                matched.insert(id.to_owned(), key);
                person_opened += usize::from(person);
            } else if p.expected.contains(reference) {
                return Err("ambiguous Work reference".into());
            }
        } else if person {
            if let Some(reference) = matched.get(id) {
                touched.insert(*reference);
            }
        }
        Ok(())
    })?;
    let ratio = |n: usize, d: usize| (d > 0).then_some(n as f64 / d as f64);
    Ok(json!({"schema":"cpt.work-coverage/1", "compartment":p.compartment,
        "expected":p.expected.len(), "registered":matched.len(), "missing":missing,
        "coverage":ratio(matched.len(),p.expected.len()), "person_opened":person_opened,
        "unreferenced_work":unreferenced, "intervened_refs":touched, "intervened":touched.len(), "intervention_share":ratio(touched.len(),matched.len())}))
}

enum Mode {
    Coverage { check: bool },
    Lifecycle { compartment: String, summary: bool },
    Propose { compartment: String, role: String },
    Corrections { compartment: String, after: u64 },
}

/// What this program does for another extension's (`[cpt.provides]` of the extension the person
/// registers it as): the corrections, as `--corrections` prints them.
const CORRECTIONS: &str = "cpt.work-corrections-read/1";
const MAX_REQUEST: u64 = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct After {
    after: u64,
}

fn provide(cpt: &str, contract: &str, input: impl Read) -> Result<Value, cpt_client::Error> {
    let failed = |kind: &str, message: String| cpt_client::Error { kind: kind.into(), message };
    if contract != CORRECTIONS {
        return Err(failed("usage", format!("cpt-work-coverage does not provide {contract}: {CORRECTIONS}")));
    }
    if !std::path::Path::new(cpt).is_absolute() {
        return Err(failed("usage", "provide needs cpt's absolute path: cpt runs a copy of this program, with no cpt beside it".into()));
    }
    cpt_client::uses::provide(contract, input, MAX_REQUEST, |c, asked: After| {
        run(&Cpt::new(cpt), &Mode::Corrections { compartment: c.to_owned(), after: asked.after })
    })
}

fn run(cpt: &Cpt, mode: &Mode) -> Result<Value, String> {
    let input = match mode {
        Mode::Coverage { .. } => plan(io::stdin().lock())?,
        Mode::Lifecycle { compartment, .. } | Mode::Propose { compartment, .. } | Mode::Corrections { compartment, .. } => {
            name::check("compartment", compartment)?;
            Plan { compartment: compartment.clone(), expected: BTreeSet::new() }
        }
    };
    if let Mode::Propose { role, .. } = mode {
        name::check("role", role)?;
    }
    let compartment = &input.compartment;
    let scope = cpt.call_bounded(&["work", "scope"], "cpt.work-scope/1", 65536).map_err(|e| e.to_string())?;
    if !scope.held || scope.value["compartment"] != compartment.as_str() {
        return Err("run inside the requested compartment".into());
    }

    let root = scope.value["managed_root"].as_str().filter(|s| !s.is_empty()).ok_or("missing managed root")?;
    let snapshot = || -> Result<Value, String> {
        let answer = cpt.call_bounded(&["work", "inventory"], "cpt.work-inventory/1", 16 << 20).map_err(|e| e.to_string())?;
        if !answer.held || answer.value["compartment"] != compartment.as_str() || answer.value["managed_root"] != root {
            return Err("Work inventory is outside the requested scope".into());
        }
        Ok(answer.value)
    };
    let answer = snapshot()?;
    let items = answer["items"].as_array().ok_or("missing inventory items")?;
    let inventory = openings(items)?;
    let lines = if inventory.is_empty() {
        None
    } else {
        Some(
            cpt.lines(&["audit", "follow", "--from", "1", "--until-now", "--compartment", compartment], "cpt.audit-follow/1", 4 << 20)
                .map_err(|e| e.to_string())?,
        )
    };
    let lines = lines.into_iter().flatten().map(|l| l.map_err(|e| e.to_string()));
    let summary = match mode {
        Mode::Coverage { .. } => return report(&input, inventory, lines),
        Mode::Corrections { after, .. } => {
            let result = corrections::report(compartment, inventory, lines, *after)?;
            if !items.is_empty() && snapshot()?["items"] != answer["items"] {
                return Err("Work status changed during the scan, retry the report".into());
            }
            return Ok(result);
        }
        Mode::Lifecycle { summary, .. } => *summary,
        Mode::Propose { .. } => true,
    };
    let result = lifecycle::report(compartment, items, inventory, lines, summary)?;
    if !items.is_empty() && snapshot()?["items"] != answer["items"] {
        return Err("Work status changed during the scan, retry the report".into());
    }
    if let Mode::Propose { role, .. } = mode {
        let advice = advice::propose(cpt, compartment, role, &result)?;
        if !advice["run"].is_null() && snapshot()?["items"] != answer["items"] {
            return Err("Work inventory changed during AI analysis; use --summary to review current counts before retrying".into());
        }
        return Ok(advice);
    }
    Ok(result)
}

fn main() {
    const HELP: &str = r#"Usage: cpt-work-coverage [--check] < plan.json
       cpt-work-coverage --lifecycle <compartment>
       cpt-work-coverage --summary <compartment>
       cpt-work-coverage --propose <compartment> <read-only-role>
       cpt-work-coverage --corrections <compartment> [--after <audit-line>]
       cpt-work-coverage provide <absolute-cpt> cpt.work-corrections-read/1 < request.json
--propose asks the configured AI for advice using only aggregate counts.
--corrections lists the person's rework, reject and acceptance withdrawals after the
  audit line (oldest first, at most 200): pointers to the Work and its review rounds, no text.
provide answers another extension's program, which cpt starts ([cpt.provides]).
--summary returns lifecycle counts without individual Work IDs.
--lifecycle reports all Work in this compartment without reading a plan.
--check exits 3 for missing references or an empty plan. Errors exit 1, usage errors 2.
Run in the target compartment. Example input:
{"compartment":"company-a","expected":["board/2026-12"]}"#;
    if let [_, first, cpt, contract] = &std::env::args().collect::<Vec<_>>()[..] {
        if first == "provide" {
            cpt_client::uses::end(provide(cpt, contract, io::stdin().lock()));
        }
    }
    let mut args = std::env::args_os().skip(1);
    let mode = match (args.next(), args.next()) {
        (Some(arg), Some(c)) if (arg == "--lifecycle" || arg == "--summary") && args.next().is_none() => {
            Mode::Lifecycle { compartment: c.to_string_lossy().into_owned(), summary: arg == "--summary" }
        }
        (Some(arg), Some(c)) if arg == "--corrections" => {
            let after = match (args.next(), args.next(), args.next()) {
                (None, None, None) => Some(0),
                (Some(flag), Some(n), None) if flag == "--after" => n.to_str().and_then(|n| n.parse::<u64>().ok()),
                _ => None,
            };
            let Some(after) = after else {
                eprintln!("{HELP}");
                std::process::exit(2);
            };
            Mode::Corrections { compartment: c.to_string_lossy().into_owned(), after }
        }
        (Some(arg), Some(c)) if arg == "--propose" => {
            let (Some(role), None) = (args.next(), args.next()) else {
                eprintln!("{HELP}");
                std::process::exit(2);
            };
            Mode::Propose { compartment: c.to_string_lossy().into_owned(), role: role.to_string_lossy().into_owned() }
        }
        (None, None) => Mode::Coverage { check: false },
        (Some(arg), None) if arg == "--check" => Mode::Coverage { check: true },
        (Some(arg), None) if arg == "--help" || arg == "-h" => {
            println!("{HELP}");
            return;
        }
        _ => {
            eprintln!("{HELP}");
            std::process::exit(2);
        }
    };
    if matches!(mode, Mode::Coverage { .. }) && io::stdin().is_terminal() {
        eprintln!("{HELP}");
        std::process::exit(2);
    }
    match Cpt::installed().map_err(|e| e.to_string()).and_then(|cpt| run(&cpt, &mode)) {
        Ok(v) => {
            println!("{v}");
            if matches!(mode, Mode::Coverage { check: true }) && (v["expected"] == 0 || v["expected"] != v["registered"]) {
                std::process::exit(3);
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, event: &str, by: &str) -> Value {
        json!({"event":{"hash":"a".repeat(64),"tool":"cpt work","access":"work","allowed":true,"compartment":"a",
            "event":event,"work":id,"by":by,"source":{"reference":id}}})
    }

    fn sample(p: &Plan, ids: &[&str], events: impl IntoIterator<Item = Result<Value, String>>) -> Result<Value, String> {
        let items: Vec<_> = ids.iter().map(|id| json!({"work":id,"opened_sha256":"a".repeat(64)})).collect();
        report(
            p,
            openings(&items)?,
            events.into_iter().enumerate().map(|(i, row)| {
                row.map(|mut r| {
                    r["line"] = json!(i + 1);
                    r
                })
            }),
        )
    }

    #[test]
    fn count_each_expected_work_once_and_separate_opening() {
        let p = plan(br#"{"compartment":"a","expected":["w1","w2","missing"]}"#.as_slice()).unwrap();
        let events = [
            row("w1", "open", "person:x"),
            row("w2", "open", "agent"),
            row("w2", "deliver", "person:x"),
            row("w2", "verdict", "person:x"),
            row("w3", "open", "person:x"),
            row("w3", "deliver", "person:x"),
        ];
        let v = sample(&p, &["w1", "w2", "w3"], events.into_iter().map(Ok)).unwrap();
        assert_eq!(v["missing"], json!(["missing"]));
        assert_eq!(v["coverage"], 2.0 / 3.0);
        assert_eq!(v["person_opened"], 1);
        assert_eq!(v["intervened"], 1);
        assert_eq!(v["intervened_refs"], json!(["w2"]));
        assert_eq!(v["intervention_share"], 0.5);
    }

    #[test]
    fn refuse_ambiguous_plans_or_partial_results() {
        assert!(plan(br#"{"compartment":"a","expected":["x","x"]}"#.as_slice()).is_err());
        assert!(plan(br#"{"compartment":"a","expected":["bad ref"]}"#.as_slice()).is_err());
        assert!(plan(io::repeat(b' ')).is_err());
        let p = Plan { compartment: "a".into(), expected: BTreeSet::from(["w1".into()]) };
        let open = row("w1", "open", "agent");
        let mut foreign = open.clone();
        foreign["event"]["compartment"] = json!("b");
        for bad in [Ok(foreign), Ok(row("w2", "open", "agent")), Err("read failed".into())] {
            assert!(sample(&p, &["w1"], [Ok(open.clone()), bad]).is_err());
        }
    }

    #[test]
    fn inventory_selects_first_open_and_requires_complete_history() {
        let p = Plan { compartment: "a".into(), expected: BTreeSet::from(["w1".into()]) };
        let open = row("w1", "open", "agent");
        let mut first = open.clone();
        first["event"].as_object_mut().unwrap().remove("source");
        let v = sample(&p, &["w1"], [Ok(first), Ok(open.clone())]).unwrap();
        assert_eq!(v["unreferenced_work"], 1);
        assert_eq!(v["missing"], json!(["w1"]));
        assert!(sample(&p, &["w1"], []).is_err());
        let mut wrong = open.clone();
        wrong["event"]["hash"] = json!("b".repeat(64));
        assert!(sample(&p, &["w1"], [Ok(wrong)]).is_err());
        let mut duplicate = open.clone();
        duplicate["event"]["work"] = json!("w2");
        assert!(sample(&p, &["w1", "w2"], [Ok(open), Ok(duplicate)]).is_err());
    }

    #[test]
    fn plan_limit_is_inclusive() {
        for n in [10000, 10001] {
            let input = json!({"compartment":"a","expected":(0..n).map(|i|format!("ref-{i}")).collect::<Vec<_>>()});
            assert_eq!(plan(input.to_string().as_bytes()).is_ok(), n == 10000);
        }
    }

    #[test]
    fn empty_denominators_are_unknown() {
        let p = Plan { compartment: "a".into(), expected: BTreeSet::new() };
        let v = sample(&p, &[], std::iter::empty()).unwrap();
        assert!(v["coverage"].is_null() && v["intervention_share"].is_null());
    }
}
