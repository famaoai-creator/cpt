//! No notes, goal text or identifiers enter the model task. A reply is
//! untrusted advice; it carries no command or approval.
use super::{json, name, Cpt, Value};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Suggestion {
    signal: String,
    hypothesis: String,
    experiment: String,
    measure: String,
}

fn task(evidence: &Value) -> String {
    format!(
        r#"Analyze recorded person interventions. Use only the aggregate JSON below. Do not use tools, inspect files or take action. Counts are distinct works per signal and can overlap. after_handoff_error means a person acted after a failed handoff, not proof of causation. evidence_or_check includes answering a review question. A person decision may be mandatory.
Return only a JSON array of zero to three proposals in descending priority. Return [] if evidence is weak or there is no safe experiment. Each object must have exactly four single-line strings of at most 300 characters: "signal" (one observed interventions key, no repeats), "hypothesis" (a plausible cause to check, never claim certainty), "experiment" (a specific reversible change to preparation or validation, keeping human decisions, permissions and all controls intact), "measure" (how to compare results and when to roll back). No executable commands, secrets, names or identifiers. Use the role's language, default Japanese.
{evidence}"#
    )
}

fn checked(v: &Value, reference: &str, task: &str, evidence: &Value) -> Result<Vec<Value>, String> {
    let clean = ["written", "denied", "read_from_others", "derived_from"].iter().all(|k| v["facts"][*k].as_array().is_some_and(Vec::is_empty));
    if !clean || v["ref"] != reference || !v["run"].as_str().is_some_and(name::id_ok) {
        return Err("missing or unsafe AI run evidence; inspect cpt audit".into());
    }
    let [turn] = v["turns"].as_array().map(Vec::as_slice).unwrap_or_default() else { return Err("expected one AI turn".into()) };
    if turn["task"] != task || turn.get("error").is_some() {
        return Err("AI task mismatch or failed turn".into());
    }
    let answer = turn["answer"].as_str().filter(|s| s.len() <= 16384).ok_or("missing or oversized AI answer")?;
    let suggestions: Vec<Suggestion> = serde_json::from_str(answer).map_err(|_| "expected a JSON array of intervention proposals")?;
    if suggestions.len() > 3 {
        return Err("expected at most three proposals".into());
    }
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for s in &suggestions {
        let count = evidence["interventions"][&s.signal].as_u64().filter(|n| *n > 0).ok_or("proposal refers to an unobserved intervention")?;
        if !seen.insert(&s.signal) {
            return Err("multiple proposals for the same intervention".into());
        }
        if [&s.hypothesis, &s.experiment, &s.measure].iter().any(|v| !name::line_ok(v, 300)) {
            return Err("expected nonempty single-line proposal fields of at most 300 characters".into());
        }
        let mut row = json!(s);
        row["affected_work"] = json!(count);
        result.push(row);
    }
    Ok(result)
}

pub(super) fn propose(cpt: &Cpt, company: &str, role: &str, summary: &Value) -> Result<Value, String> {
    let evidence = json!({"total":summary["total"],"with_recorded_person":summary["with_recorded_person"],"interventions":summary["interventions"]});
    let mut report =
        json!({"schema":"cpt.intervention-advice/1","compartment":company,"evidence":evidence,"proposals":[],"run":null,"status":"no_interventions"});
    if summary["with_recorded_person"] == 0 {
        return Ok(report);
    }
    let prompt = task(&evidence);
    let selector = format!("read-only:{company}:{role}");
    let reference = format!("advice:{}", cpt_client::sha256_hex(format!("{selector}\n{prompt}")));
    let answer = cpt.call_bounded(&["ask", "--role", &selector, "--ref", &reference, &prompt], "cpt.ask/1", 1 << 20).map_err(|e| match e.kind.as_str() {
        "spawn" => "could not start cpt ask; check the CPT installation".to_owned(),
        "protocol" => "invalid or oversized cpt ask response; check the CPT version and use --summary for counts".to_owned(),
        _ => format!("cpt ask failed; check the LLM connection and role with cpt run --print --role {selector}"),
    })?;
    if !answer.held {
        return Err("AI turn failed; inspect cpt audit".into());
    }
    let proposals = checked(&answer.value, &reference, &prompt, &evidence)?;
    report["status"] = json!(if proposals.is_empty() { "no_safe_proposal" } else { "proposed" });
    report["proposals"] = Value::Array(proposals);
    report["run"] = answer.value["run"].clone();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_only_observed_signals_with_clean_evidence() {
        let suggestion = json!({"signal":"review_rework","hypothesis":"The acceptance criteria may be unclear.","experiment":"Try a checklist.","measure":"Compare rework rates."});
        let evidence = json!({"interventions":{"review_rework":2}});
        let v = json!({"ref":"ref","run":"run-1","turns":[{"task":"t","answer":json!([suggestion]).to_string()}],
            "facts":{"written":[],"denied":[],"read_from_others":[],"derived_from":[]}});
        let valid = |v: &Value| checked(v, "ref", "t", &evidence).is_ok();
        assert_eq!(checked(&v, "ref", "t", &evidence).unwrap()[0]["affected_work"], 2);
        let mut empty = v.clone();
        empty["turns"][0]["answer"] = json!("[]");
        assert!(checked(&empty, "ref", "t", &evidence).unwrap().is_empty());
        empty["facts"]["denied"] = json!([{}]);
        assert!(!valid(&empty));
        let mut forged = suggestion.clone();
        forged["affected_work"] = json!(99);
        let mut oversized = suggestion.clone();
        oversized["measure"] = json!("a".repeat(301));
        for key in ["written", "denied", "read_from_others", "derived_from"] {
            let mut bad = v.clone();
            bad["facts"][key] = json!([{}]);
            assert!(!valid(&bad));
            bad["facts"][key] = Value::Null;
            assert!(!valid(&bad));
        }
        let mut unsupported = suggestion.clone();
        unsupported["signal"] = json!("manual_open");
        let mut multiline = suggestion.clone();
        multiline["measure"] = json!("first\nsecond");
        for answer in [json!([forged]), json!([oversized]), json!([suggestion, suggestion]), json!([unsupported]), json!([multiline])] {
            let mut bad = v.clone();
            bad["turns"][0]["answer"] = json!(answer.to_string());
            assert!(!valid(&bad));
        }
        assert!(checked(&v, "other", "t", &evidence).is_err());
        assert!(checked(&v, "ref", "other", &evidence).is_err());
    }

    #[test]
    fn no_interventions_needs_no_agent() {
        let v = propose(&Cpt::new("/missing/cpt"), "a", "reader", &json!({"total":1,"with_recorded_person":0,"interventions":{}})).unwrap();
        assert_eq!(v["status"], "no_interventions");
        assert!(v["run"].is_null());
        assert_eq!(v["proposals"], json!([]));
    }
}
