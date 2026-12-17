//! `cpt-ops panel`: renders `cpt.panel/1` for `cpt-console` from `cpt.panel-request/1` on stdin.

use crate::model::{GoalStatus, OpsState, RepairClass, Settings};
use crate::observe::Observation;
use crate::repair::diagnose;
use serde_json::{json, Map, Value};

/// Extract `"ja"` or `"en"` display locale from a `cpt.panel-request/1` payload.
pub fn request_locale(req: &Value) -> &'static str {
    let raw = req.get("locale").and_then(Value::as_str).unwrap_or("ja").trim().to_ascii_lowercase();
    if raw == "en" || raw.starts_with("en-") || raw.starts_with("en_") {
        "en"
    } else {
        "ja"
    }
}

/// Build a `cpt.panel/1` JSON document from the current observation and ops ledger.
pub fn build_panel(obs: &Observation, state: &OpsState, settings: &Settings, locale: &str, now: i64) -> Value {
    let en = locale.eq_ignore_ascii_case("en");
    let (diagnoses, suggestions) = diagnose(obs, state, settings, now);
    let mut items = Vec::new();

    for g in &state.goals {
        let (status_badge, tone) = match g.status {
            GoalStatus::Active => ("active", "ok"),
            GoalStatus::WaitingPerson => ("waiting_person", "warn"),
            GoalStatus::Degraded => ("degraded", "bad"),
            GoalStatus::Paused => ("paused", "muted"),
            GoalStatus::Done => ("done", "ok"),
        };
        let subtitle = if en {
            format!("status: {status_badge} | kind: {:?} | {}", g.kind, g.last_note.as_deref().unwrap_or(""))
        } else {
            format!("状態: {status_badge} | 種別: {:?} | {}", g.kind, g.last_note.as_deref().unwrap_or(""))
        };
        let mut obj = Map::new();
        obj.insert("title".into(), json!(format!("[{}] {}", g.id, g.text)));
        obj.insert("subtitle".into(), json!(subtitle));
        obj.insert("tone".into(), json!(tone));
        obj.insert("badges".into(), json!([status_badge]));
        if let Some(comp) = g
            .desired
            .works
            .first()
            .map(|w| w.compartment.as_str())
            .or_else(|| g.desired.loops.first().map(|l| l.compartment.as_str()))
            .or_else(|| g.desired.compartments.first().map(String::as_str))
        {
            obj.insert("compartment".into(), json!(comp));
        }
        items.push(Value::Object(obj));
    }

    for d in &diagnoses {
        let (badge, tone) = match d.class {
            RepairClass::Class1AutoRepair => ("auto_repair", "info"),
            RepairClass::Class2ImprovementIssue => ("improve", "warn"),
            RepairClass::Class3EscalatePerson => ("needs_person", "bad"),
        };
        let title = if en { format!("Diagnosis: {}", d.target) } else { format!("診断: {}", d.target) };
        let mut obj = Map::new();
        obj.insert("title".into(), json!(title));
        obj.insert("subtitle".into(), json!(d.reason));
        obj.insert("tone".into(), json!(tone));
        obj.insert("badges".into(), json!([badge]));
        if let Some(comp) = &d.compartment {
            obj.insert("compartment".into(), json!(comp));
        }
        items.push(Value::Object(obj));
    }

    for s in &suggestions {
        let title = if en { format!("Promotion candidate: {}", s.rule_id) } else { format!("昇格候補: {}", s.rule_id) };
        let mut obj = Map::new();
        obj.insert("title".into(), json!(title));
        obj.insert("subtitle".into(), json!(s.summary));
        obj.insert("tone".into(), json!("info"));
        obj.insert("badges".into(), json!(["shadow_ready"]));
        if s.compartment != "*" && !s.compartment.is_empty() {
            obj.insert("compartment".into(), json!(s.compartment));
        }
        items.push(Value::Object(obj));
    }

    if items.is_empty() {
        let (title, subtitle) = if en {
            ("Outer Loop idle", "Register a goal with `cpt-ops say \"...\"`.")
        } else {
            ("Outer Loop 待機中", "cpt-ops say \"...\" でゴールを登録できます。")
        };
        items.push(json!({
            "title": title,
            "subtitle": subtitle,
            "tone": "muted",
            "badges": ["idle"],
        }));
    }

    let hint = if en {
        format!(
            "goals: {} | compartments: {} | loops: {} | holds: {} | open works: {} | queue: {}",
            state.goals.len(),
            obs.compartments.len(),
            obs.loops.len(),
            obs.holds.len(),
            obs.works.len(),
            obs.queue_open,
        )
    } else {
        format!(
            "ゴール: {} | コンパートメント: {} | ループ: {} | hold: {} | 未完了ワーク: {} | キュー: {}",
            state.goals.len(),
            obs.compartments.len(),
            obs.loops.len(),
            obs.holds.len(),
            obs.works.len(),
            obs.queue_open,
        )
    };

    json!({
        "schema": "cpt.panel/1",
        "title": "Outer Loop (cpt-ops)",
        "badge": diagnoses.len(),
        "hint": hint,
        "view": {
            "type": "list",
            "items": items,
        }
    })
}

/// Validate stdin `cpt.panel-request/1` envelope and return the parsed JSON request.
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
