//! Metadata-only tree observation (Control Plane isolation: never reads compartment payloads).

use cpt_client::Cpt;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompartmentView {
    pub compartment: String,
    pub folder: String,
    pub allow: Vec<String>,
    pub roles: Vec<String>,
    pub intake_sources: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntakeView {
    pub compartment: String,
    pub armed: bool,
    pub missing: Vec<String>,
    pub label_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntakeScheduleView {
    pub name: String,
    pub every_seconds: u64,
    pub installed: bool,
    pub registration: String,
    pub query_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopRecordView {
    pub installed_at: Option<i64>,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub ok_at: Option<i64>,
    pub exit: Option<i64>,
    pub failures: u64,
    pub runs: u64,
    pub error: Option<String>,
    pub skipped: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopView {
    pub name: String,
    pub compartment: String,
    pub every_seconds: i64,
    pub stall_after_seconds: i64,
    pub stalled: Option<String>,
    pub record: LoopRecordView,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchView {
    pub every_seconds: i64,
    pub installed_at: Option<i64>,
    pub last_at: Option<i64>,
    pub late: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldView {
    pub scope: String,
    pub reason: String,
    pub by: String,
    pub at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkView {
    pub id: String,
    pub compartment: String,
    pub work: String,
    pub status: String,
    pub stands: String,
    pub goal: String,
    pub recipe: Option<String>,
    pub round: u64,
    pub rounds: Option<u64>,
    pub last_error: Option<String>,
    pub why: Option<String>,
    pub wants: Option<String>,
    #[serde(default)]
    pub waits: Option<Value>,
    pub next: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActView {
    #[serde(default)]
    pub requires_settlement: Option<bool>,
    pub act: String,
    pub compartment: String,
    pub status: String,
    pub outcome: Option<String>,
    pub tool: Option<String>,
    pub effect: Option<String>,
    pub waits: Option<String>,
    pub next: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestRuleView {
    pub id: String,
    pub decision: String,
    pub compartment: String,
    pub mode: String,
    pub agreed: u32,
    pub disagreed: u32,
    #[serde(default)]
    pub agreed_in_a_row: u32,
    #[serde(default)]
    pub shadowed_by: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigFileView {
    pub file: String,
    pub exists: bool,
    pub sha256: Option<String>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observation {
    pub compartments: Vec<CompartmentView>,
    pub intakes: Vec<IntakeView>,
    pub intake_schedule: Option<IntakeScheduleView>,
    pub loops: Vec<LoopView>,
    pub watch: Option<WatchView>,
    pub holds: Vec<HoldView>,
    pub works: Vec<WorkView>,
    pub acts: Vec<ActView>,
    #[serde(default)]
    pub act_list_error: Option<String>,
    pub queue_open: usize,
    pub digest_rules: Vec<DigestRuleView>,
    pub loops_config: Option<ConfigFileView>,
    pub warnings: Vec<String>,
}

/// Collect structured operational metadata across the managed tree without reading compartment payloads.
pub fn observe_tree(cpt: &Cpt) -> Observation {
    let mut obs = Observation::default();

    match cpt.call(&["label", "show"], "cpt.labels/1") {
        Ok(ans) => {
            if let Some(items) = ans.value["items"].as_array() {
                for item in items {
                    obs.compartments.push(parse_compartment(item));
                }
            }
        }
        Err(e) => obs.warnings.push(format!("label show failed: {e}")),
    }

    match cpt.call(&["intake", "status"], "cpt.intake-status/1") {
        Ok(ans) => {
            if let Some(items) = ans.value["items"].as_array() {
                for item in items {
                    obs.intakes.push(IntakeView {
                        compartment: item["compartment"].as_str().unwrap_or_default().to_owned(),
                        armed: item["armed"].as_bool().unwrap_or(false),
                        missing: string_array(&item["missing"]),
                        label_error: item["label_error"].as_str().map(str::to_owned),
                    });
                }
            }
        }
        Err(e) => obs.warnings.push(format!("intake status failed: {e}")),
    }

    match cpt.call(&["intake", "schedule", "show"], "cpt.intake-schedule/1") {
        Ok(ans) => {
            obs.intake_schedule = Some(IntakeScheduleView {
                name: ans.value["name"].as_str().unwrap_or_default().to_owned(),
                every_seconds: ans.value["every_seconds"].as_u64().unwrap_or(0),
                installed: ans.value["installed"].as_bool().unwrap_or(false),
                registration: ans.value["registration"].as_str().unwrap_or("unknown").to_owned(),
                query_error: ans.value["query_error"].as_str().map(str::to_owned),
            });
        }
        Err(e) => obs.warnings.push(format!("intake schedule show failed: {e}")),
    }

    match cpt.call(&["loop", "list"], "cpt.loops/1") {
        Ok(ans) => {
            if let Some(items) = ans.value["items"].as_array() {
                for item in items {
                    obs.loops.push(parse_loop(item));
                }
            }
            if let Some(w) = ans.value.get("watch").filter(|v| v.is_object()) {
                obs.watch = Some(WatchView {
                    every_seconds: w["every_seconds"].as_i64().unwrap_or(0),
                    installed_at: w["installed_at"].as_i64(),
                    last_at: w["last_at"].as_i64(),
                    late: w["late"].as_str().map(str::to_owned),
                });
            }
        }
        Err(e) => obs.warnings.push(format!("loop list failed: {e}")),
    }

    match cpt.call(&["hold", "list"], "cpt.holds/1") {
        Ok(ans) => {
            if let Some(items) = ans.value["items"].as_array() {
                for item in items {
                    obs.holds.push(HoldView {
                        scope: item["scope"].as_str().unwrap_or_default().to_owned(),
                        reason: item["reason"].as_str().unwrap_or_default().to_owned(),
                        by: item["by"].as_str().unwrap_or_default().to_owned(),
                        at: item["at"].as_str().unwrap_or_default().to_owned(),
                    });
                }
            }
        }
        Err(e) => obs.warnings.push(format!("hold list failed: {e}")),
    }

    match cpt.call(&["work", "list"], "cpt.work-list/2") {
        Ok(ans) => {
            if let Some(items) = ans.value["items"].as_array() {
                for item in items {
                    obs.works.push(parse_work(item));
                }
            }
        }
        Err(e) => obs.warnings.push(format!("work list failed: {e}")),
    }

    match cpt.call(&["act", "list"], "cpt.act-list/1").map_err(|e| e.to_string()).and_then(|ans| parse_acts(&ans.value)) {
        Ok(acts) => obs.acts = acts,
        Err(e) => {
            obs.warnings.push(format!("act list failed: {e}"));
            obs.act_list_error = Some(e);
        }
    }

    match cpt.call(&["queue"], "cpt.queue/1") {
        Ok(ans) => {
            obs.queue_open = ans.value["items"].as_array().map_or(0, Vec::len);
        }
        Err(e) => obs.warnings.push(format!("queue failed: {e}")),
    }

    match cpt.call(&["autonomy", "digest", "--since", "24h"], "cpt.autonomy-digest/1") {
        Ok(ans) => {
            obs.digest_rules = parse_digest_rules(&ans.value);
        }
        Err(e) => obs.warnings.push(format!("autonomy digest failed: {e}")),
    }

    match cpt.config_get("loops.toml") {
        Ok(v) => {
            obs.loops_config = Some(ConfigFileView {
                file: v["file"].as_str().unwrap_or("loops.toml").to_owned(),
                exists: v["exists"].as_bool().unwrap_or(false),
                sha256: v["sha256"].as_str().map(str::to_owned),
                text: v["text"].as_str().map(str::to_owned),
            });
        }
        Err(e) => obs.warnings.push(format!("config get loops.toml failed: {e}")),
    }

    obs
}

fn parse_compartment(item: &Value) -> CompartmentView {
    let label = &item["label"];
    let roles = label["role"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    let intake_sources = label["intake"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    CompartmentView {
        compartment: item["compartment"].as_str().unwrap_or_default().to_owned(),
        folder: item["folder"].as_str().unwrap_or_default().to_owned(),
        allow: string_array(&label["allow"]),
        roles,
        intake_sources,
        error: item["error"].as_str().map(str::to_owned),
    }
}

fn parse_loop(item: &Value) -> LoopView {
    let rec = &item["record"];
    LoopView {
        name: item["name"].as_str().unwrap_or_default().to_owned(),
        compartment: item["compartment"].as_str().unwrap_or_default().to_owned(),
        every_seconds: item["every_seconds"].as_i64().unwrap_or(0),
        stall_after_seconds: item["stall_after_seconds"].as_i64().unwrap_or(0),
        stalled: item["stalled"].as_str().map(str::to_owned),
        record: LoopRecordView {
            installed_at: rec["installed_at"].as_i64(),
            started_at: rec["started_at"].as_i64(),
            finished_at: rec["finished_at"].as_i64(),
            ok_at: rec["ok_at"].as_i64(),
            exit: rec["exit"].as_i64(),
            failures: rec["failures"].as_u64().unwrap_or(0),
            runs: rec["runs"].as_u64().unwrap_or(0),
            error: rec["error"].as_str().map(str::to_owned),
            skipped: rec["skipped"].as_str().map(str::to_owned),
        },
    }
}

fn parse_work(item: &Value) -> WorkView {
    WorkView {
        id: item["id"].as_str().unwrap_or_default().to_owned(),
        compartment: item["compartment"].as_str().unwrap_or_default().to_owned(),
        work: item["work"].as_str().unwrap_or_default().to_owned(),
        status: item["status"].as_str().unwrap_or_default().to_owned(),
        stands: item["stands"].as_str().unwrap_or_default().to_owned(),
        goal: item["goal"].as_str().unwrap_or_default().to_owned(),
        recipe: item["recipe"].as_str().map(str::to_owned),
        round: item["round"].as_u64().unwrap_or(0),
        rounds: item["rounds"].as_u64(),
        last_error: item["last_error"].as_str().map(str::to_owned),
        why: item["why"].as_str().map(str::to_owned),
        wants: item["wants"].as_str().map(str::to_owned),
        waits: item.get("waits").filter(|v| !v.is_null()).cloned(),
        next: item["next"].as_str().unwrap_or_default().to_owned(),
    }
}

fn parse_digest_rules(v: &Value) -> Vec<DigestRuleView> {
    let mut out = Vec::new();
    match &v["rules"] {
        Value::Array(arr) => {
            for r in arr {
                out.push(rule_from_value(None, r));
            }
        }
        Value::Object(map) => {
            for (id, r) in map {
                out.push(rule_from_value(Some(id), r));
            }
        }
        _ => {}
    }
    out
}

fn rule_from_value(key_id: Option<&str>, r: &Value) -> DigestRuleView {
    let agreed = r["agreed"].as_u64().or_else(|| r["shadow_agreed"].as_u64()).unwrap_or(0) as u32;
    let disagreed = r["disagreed"].as_u64().or_else(|| r["shadow_disagreed"].as_u64()).unwrap_or(0) as u32;
    let agreed_in_a_row = r["agreed_in_a_row"].as_u64().unwrap_or(0) as u32;
    let shadowed_by = r["shadowed_by"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    DigestRuleView {
        id: r["id"].as_str().or(key_id).unwrap_or_default().to_owned(),
        decision: r["decision"].as_str().unwrap_or_default().to_owned(),
        compartment: r["compartment"].as_str().unwrap_or("*").to_owned(),
        mode: r["mode"].as_str().unwrap_or("shadow").to_owned(),
        agreed,
        disagreed,
        agreed_in_a_row,
        shadowed_by,
    }
}

fn string_array(v: &Value) -> Vec<String> {
    v.as_array().map(|xs| xs.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default()
}

fn parse_acts(value: &Value) -> Result<Vec<ActView>, String> {
    let items = value["items"].as_array().ok_or("missing act items")?;
    items
        .iter()
        .map(|item| {
            let mut row = item.clone();
            let (owner, id) = item["act"].as_str().and_then(|s| s.split_once('/')).ok_or("invalid act reference")?;
            if !cpt_client::name::ok(owner)
                || id.is_empty()
                || id.contains('/')
                || !matches!(item["status"].as_str(), Some("pending" | "done" | "executing" | "withdrawn" | "closed" | "refused"))
                || (item["status"] == "done" && !item["outcome"].is_string())
                || !item["outcome"].is_string() && !item.get("outcome").is_some_and(Value::is_null)
                || item.get("requires_settlement").is_some_and(|v| !v.is_boolean())
            {
                return Err("invalid act metadata".to_owned());
            }
            row["compartment"] = Value::from(owner);
            serde_json::from_value(row).map_err(|e| e.to_string())
        })
        .collect()
}
