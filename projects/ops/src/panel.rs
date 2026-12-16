//! `cpt-ops panel`: renders `cpt.panel/1` for `cpt-console` from `cpt.panel-request/1` on stdin.

use crate::model::{OpsState, RepairClass, Settings};
use crate::observe::Observation;
use crate::repair::diagnose;
use serde_json::{json, Value};

/// Build a `cpt.panel/1` JSON document from the current observation and ops ledger.
pub fn build_panel(obs: &Observation, state: &OpsState, settings: &Settings, now: i64) -> Value {
    let (diagnoses, suggestions) = diagnose(obs, state, settings, now);
    let mut items = Vec::new();

    for g in &state.goals {
        let subtitle = format!("status: {:?} | kind: {:?} | {}", g.status, g.kind, g.last_note.as_deref().unwrap_or(""));
        items.push(json!({
            "title": format!("[{}] {}", g.id, g.text),
            "subtitle": subtitle,
            "badge": format!("{:?}", g.status).to_ascii_lowercase(),
        }));
    }

    for d in &diagnoses {
        let badge = match d.class {
            RepairClass::Class1AutoRepair => "auto_repair",
            RepairClass::Class2ImprovementIssue => "improve",
            RepairClass::Class3EscalatePerson => "needs_person",
        };
        items.push(json!({
            "title": format!("診断: {}", d.target),
            "subtitle": d.reason,
            "badge": badge,
        }));
    }

    for s in &suggestions {
        items.push(json!({
            "title": format!("昇格候補: {}", s.rule_id),
            "subtitle": s.summary,
            "badge": "shadow_ready",
        }));
    }

    if items.is_empty() {
        items.push(json!({
            "title": "Outer Loop 待機中",
            "subtitle": "cpt-ops say \"...\" でゴールを登録できます。",
            "badge": "idle",
        }));
    }

    json!({
        "schema": "cpt.panel/1",
        "title": "Outer Loop (cpt-ops)",
        "hint": format!(
            "goals: {} | compartments: {} | loops: {} | holds: {} | open works: {} | queue: {}",
            state.goals.len(),
            obs.compartments.len(),
            obs.loops.len(),
            obs.holds.len(),
            obs.works.len(),
            obs.queue_open,
        ),
        "view": {
            "type": "list",
            "items": items,
        }
    })
}

/// Validate stdin `cpt.panel-request/1` envelope and emit `cpt.panel/1`.
pub fn parse_panel_request(raw: &str) -> Result<Value, String> {
    if raw.trim().is_empty() {
        return Ok(json!({ "schema": "cpt.panel-request/1" }));
    }
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("invalid panel request JSON: {e}"))?;
    if v.get("schema").and_then(Value::as_str) != Some("cpt.panel-request/1") {
        return Err("expected cpt.panel-request/1".into());
    }
    Ok(v)
}
