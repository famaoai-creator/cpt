//! Domain model and typed action / repair structures for the outer loop.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MAX_REPAIRS_DEFAULT: u32 = 3;
pub const REPAIR_COOLDOWN_DEFAULT: i64 = 300;
pub const SHADOW_PROMOTE_DEFAULT: u32 = 10;
pub const LEASE_TTL_SECONDS: i64 = 300;
pub const MAX_PLAN_ACTIONS: usize = 12;
pub const MAX_REPAIR_HISTORY: usize = 50;
pub const MAX_GOAL_BYTES: usize = 4096;
pub const MAX_PANEL_STDIN_BYTES: u64 = 64 * 1024;
pub const MAX_SETTINGS_CHECK_STDIN_BYTES: u64 = 128 * 1024;
pub const MAX_FILED_ISSUES: usize = 200;
pub const FILED_ISSUE_TTL_SECONDS: i64 = 7 * 86_400;
pub const MAX_DELIVERED_DROPS: usize = 200;

pub const SETTINGS_CHECK_REQUEST_SCHEMA: &str = "cpt.settings-check-request/1";
pub const SETTINGS_CHECK_SCHEMA: &str = "cpt.settings-check/1";
pub const SETTINGS_FILE: &str = "ext/ops.toml";

const FORBIDDEN_UNHOLD_PREFIXES: &[&str] = &["all", "decision:unhold", "rule:"];
const ALLOWED_SETTINGS_KEYS: &[&str] = &[
    "root",
    "planner_compartment",
    "planner_role",
    "improve_compartment",
    "improve_source",
    "browser_compartment",
    "work_routes",
    "max_repairs_per_target",
    "repair_cooldown_seconds",
    "shadow_promote_min_agreed",
    "auto_unhold_scopes",
    "enable_dialog",
    "cpt",
];

/// Validate and normalize a user-supplied goal string at the boundary.
pub fn validate_goal_text(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("goal text cannot be empty".into());
    }
    if trimmed.len() > MAX_GOAL_BYTES {
        return Err(format!("goal text exceeds maximum length of {MAX_GOAL_BYTES} bytes"));
    }
    if trimmed.contains('\r') || trimmed.contains('\0') {
        return Err("goal text cannot contain control characters".into());
    }
    for line in trimmed.split('\n') {
        if !cpt_client::name::line_ok(line, MAX_GOAL_BYTES) {
            return Err("goal text cannot contain control characters or line separators".into());
        }
    }
    Ok(trimmed.to_owned())
}

/// A named, explicit work request; no commands or extra grants.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkRoute {
    pub compartment: String,
    pub artifact: String,
    pub requires: Option<String>,
}

/// Operator settings for `cpt-ops` (from `<config>/ext/ops.toml` or CLI flags).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    pub root: PathBuf,
    pub planner_compartment: Option<String>,
    pub planner_role: Option<String>,
    pub improve_compartment: Option<String>,
    pub improve_source: Option<String>,
    #[serde(default)]
    pub work_routes: BTreeMap<String, WorkRoute>,
    pub browser_compartment: Option<String>,
    pub max_repairs_per_target: u32,
    pub repair_cooldown_seconds: i64,
    pub shadow_promote_min_agreed: u32,
    pub auto_unhold_scopes: Vec<String>,
    pub enable_dialog: bool,
}

impl Settings {
    /// Default settings for a managed tree root.
    pub fn for_root(root: PathBuf) -> Result<Self, String> {
        let Some(root_s) = root.to_str() else {
            return Err("ops settings: root must be valid UTF-8".into());
        };
        if !root.is_absolute() || !cpt_client::name::line_ok(root_s, 1024) {
            return Err("ops settings: root must be an absolute path".into());
        }
        Ok(Self {
            root,
            planner_compartment: None,
            planner_role: None,
            improve_compartment: None,
            improve_source: None,
            browser_compartment: None,
            work_routes: BTreeMap::new(),
            max_repairs_per_target: MAX_REPAIRS_DEFAULT,
            repair_cooldown_seconds: REPAIR_COOLDOWN_DEFAULT,
            shadow_promote_min_agreed: SHADOW_PROMOTE_DEFAULT,
            auto_unhold_scopes: vec!["loop:".to_owned()],
            enable_dialog: true,
        })
    }

    /// Validate settings JSON (such as `ext/ops.toml`), returning per-key problems on failure.
    pub fn validate_extension(v: &Value) -> Result<Self, Vec<(String, String)>> {
        let mut problems: Vec<(String, String)> = Vec::new();
        let Some(obj) = v.as_object() else {
            return Err(vec![(String::new(), "ops settings must be a table/object".into())]);
        };

        for k in obj.keys() {
            if !ALLOWED_SETTINGS_KEYS.contains(&k.as_str()) {
                problems.push((k.clone(), format!("unknown ops setting {k:?}")));
            }
        }

        let root = match obj.get("root").and_then(Value::as_str) {
            Some(s) if Path::new(s).is_absolute() && cpt_client::name::line_ok(s, 1024) => Some(PathBuf::from(s)),
            Some(_) => {
                problems.push(("root".into(), "root must be an absolute path without control characters".into()));
                None
            }
            None => {
                problems.push(("root".into(), "root is required and must be an absolute path".into()));
                None
            }
        };

        let max_repairs_per_target = match obj.get("max_repairs_per_target") {
            None | Some(Value::Null) => MAX_REPAIRS_DEFAULT,
            Some(n) => match n.as_u64() {
                Some(v) if (1..=20).contains(&v) => v as u32,
                Some(_) => {
                    problems.push(("max_repairs_per_target".into(), "must be 1 to 20".into()));
                    MAX_REPAIRS_DEFAULT
                }
                None => {
                    problems.push(("max_repairs_per_target".into(), "must be an integer".into()));
                    MAX_REPAIRS_DEFAULT
                }
            },
        };

        let repair_cooldown_seconds = match obj.get("repair_cooldown_seconds") {
            None | Some(Value::Null) => REPAIR_COOLDOWN_DEFAULT,
            Some(n) => match n.as_i64() {
                Some(v) if (0..=86_400).contains(&v) => v,
                Some(_) => {
                    problems.push(("repair_cooldown_seconds".into(), "must be 0 to 86400".into()));
                    REPAIR_COOLDOWN_DEFAULT
                }
                None => {
                    problems.push(("repair_cooldown_seconds".into(), "must be an integer".into()));
                    REPAIR_COOLDOWN_DEFAULT
                }
            },
        };

        let shadow_promote_min_agreed = match obj.get("shadow_promote_min_agreed") {
            None | Some(Value::Null) => SHADOW_PROMOTE_DEFAULT,
            Some(n) => match n.as_u64() {
                Some(v) if (1..=1000).contains(&v) => v as u32,
                Some(_) => {
                    problems.push(("shadow_promote_min_agreed".into(), "must be 1 to 1000".into()));
                    SHADOW_PROMOTE_DEFAULT
                }
                None => {
                    problems.push(("shadow_promote_min_agreed".into(), "must be an integer".into()));
                    SHADOW_PROMOTE_DEFAULT
                }
            },
        };

        let auto_unhold_scopes = match obj.get("auto_unhold_scopes") {
            None | Some(Value::Null) => vec!["loop:".to_owned()],
            Some(arr) => match arr.as_array() {
                None => {
                    problems.push(("auto_unhold_scopes".into(), "must be an array of strings".into()));
                    Vec::new()
                }
                Some(items) => {
                    let mut out = Vec::with_capacity(items.len());
                    for item in items {
                        let Some(raw) = item.as_str() else {
                            problems.push(("auto_unhold_scopes".into(), "entries must be strings".into()));
                            continue;
                        };
                        let s = raw.trim();
                        if s.is_empty() {
                            problems.push(("auto_unhold_scopes".into(), "cannot contain empty entries".into()));
                            continue;
                        }
                        if !cpt_client::name::line_ok(s, 128) {
                            problems.push(("auto_unhold_scopes".into(), format!("invalid scope entry {s:?}")));
                            continue;
                        }
                        if FORBIDDEN_UNHOLD_PREFIXES.iter().any(|f| s == *f || s.starts_with(*f)) {
                            problems.push(("auto_unhold_scopes".into(), format!("cannot include {s:?}")));
                            continue;
                        }
                        out.push(s.to_owned());
                    }
                    out
                }
            },
        };

        let mut opt_name = |k: &str| -> Option<String> {
            let val = obj.get(k)?;
            if val.is_null() {
                return None;
            }
            let Some(raw) = val.as_str() else {
                problems.push((k.to_owned(), "must be a string".into()));
                return None;
            };
            let s = raw.trim();
            if s.is_empty() {
                return None;
            }
            if !cpt_client::name::ok(s) {
                problems.push((k.to_owned(), format!("invalid name {s:?}: use lowercase letters, digits, '-' or '_' (at most 63 chars)")));
                return None;
            }
            Some(s.to_owned())
        };

        let planner_compartment = opt_name("planner_compartment");
        let planner_role = opt_name("planner_role");
        let improve_compartment = opt_name("improve_compartment");
        let improve_source = opt_name("improve_source");
        let browser_compartment = opt_name("browser_compartment");

        let work_routes = match obj.get("work_routes") {
            None => BTreeMap::new(),
            Some(v) => match serde_json::from_value::<BTreeMap<String, WorkRoute>>(v.clone()) {
                Ok(routes)
                    if routes.len() <= 64
                        && routes.iter().all(|(key, r)| {
                            cpt_client::name::ok(key)
                                && cpt_client::name::ok(&r.compartment)
                                && r.requires.as_ref().is_none_or(|s| cpt_client::name::ok(s))
                                && r.artifact.starts_with("work/")
                                && !r.artifact.ends_with('/')
                                && !r.artifact.ends_with("/.")
                                && crate::planner::is_safe_relative_path(&r.artifact)
                        }) =>
                {
                    routes
                }
                _ => {
                    problems.push(("work_routes".into(), "expected up to 64 named routes with compartment, work/ artifact and optional requires".into()));
                    BTreeMap::new()
                }
            },
        };
        let enable_dialog = match obj.get("enable_dialog") {
            None | Some(Value::Null) => true,
            Some(b) => match b.as_bool() {
                Some(v) => v,
                None => {
                    problems.push(("enable_dialog".into(), "must be a boolean".into()));
                    true
                }
            },
        };

        if problems.is_empty() {
            Ok(Self {
                root: root.expect("root checked"),
                planner_compartment,
                planner_role,
                improve_compartment,
                improve_source,
                browser_compartment,
                work_routes,
                max_repairs_per_target,
                repair_cooldown_seconds,
                shadow_promote_min_agreed,
                auto_unhold_scopes,
                enable_dialog,
            })
        } else {
            Err(problems)
        }
    }

    /// Parse settings returned by `cpt.extension_settings("ops")`.
    pub fn from_extension(v: &Value) -> Result<Self, String> {
        Self::validate_extension(v).map_err(|probs| {
            let msgs: Vec<String> = probs.into_iter().map(|(k, m)| if k.is_empty() { m } else { format!("{k}: {m}") }).collect();
            format!("ops settings: {}", msgs.join("; "))
        })
    }

    /// Check whether a hold scope may be automatically lifted by `cpt-ops` when placed by `breaker`.
    pub fn allows_auto_unhold(&self, scope: &str) -> bool {
        if FORBIDDEN_UNHOLD_PREFIXES.iter().any(|f| scope == *f || scope.starts_with(*f)) {
            return false;
        }
        self.auto_unhold_scopes.iter().any(|allowed| scope == allowed || scope.starts_with(allowed))
    }
}

/// Handle `cpt-ops check-settings` reading one `cpt.settings-check-request/1` and returning `cpt.settings-check/1`.
pub fn handle_check_settings(req_raw: &str) -> Result<Value, String> {
    let req: Value = serde_json::from_str(req_raw).map_err(|e| format!("invalid settings check JSON: {e}"))?;
    if req["schema"].as_str() != Some(SETTINGS_CHECK_REQUEST_SCHEMA) {
        return Err(format!("expected {SETTINGS_CHECK_REQUEST_SCHEMA}"));
    }
    if let Some(file) = req.get("file").and_then(Value::as_str) {
        if file != SETTINGS_FILE {
            return Ok(json!({
                "schema": SETTINGS_CHECK_SCHEMA,
                "ok": false,
                "problems": [{ "key": "", "message": format!("expected file {SETTINGS_FILE:?}, got {file:?}") }]
            }));
        }
    }
    match Settings::validate_extension(&req["settings"]) {
        Ok(_) => Ok(json!({
            "schema": SETTINGS_CHECK_SCHEMA,
            "ok": true,
            "problems": []
        })),
        Err(problems) => {
            let list: Vec<Value> = problems.into_iter().take(50).map(|(key, message)| json!({ "key": key, "message": message })).collect();
            Ok(json!({
                "schema": SETTINGS_CHECK_SCHEMA,
                "ok": false,
                "problems": list
            }))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    Active,
    WaitingPerson,
    Degraded,
    Paused,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalKind {
    MailDispatch,
    BrowserApproval,
    LoopSchedule,
    CompartmentWork,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesiredIntakeSchedule {
    pub every_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesiredLoop {
    pub name: String,
    pub compartment: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub every: String,
    #[serde(default)]
    pub stall_after: Option<String>,
    #[serde(default)]
    pub timeout: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default = "default_true")]
    pub schedule: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesiredWork {
    pub compartment: String,
    pub goal: String,
    pub artifact: String,
    pub reference: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesiredIntakeDrop {
    pub compartment: String,
    pub source: String,
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesiredState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_route: Option<String>,
    #[serde(default)]
    pub loop_schedules: Vec<String>,
    #[serde(default)]
    pub intake_schedule: Option<DesiredIntakeSchedule>,
    #[serde(default)]
    pub loops: Vec<DesiredLoop>,
    #[serde(default)]
    pub compartments: Vec<String>,
    #[serde(default)]
    pub works: Vec<DesiredWork>,
    #[serde(default)]
    pub intake_drops: Vec<DesiredIntakeDrop>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonNeed {
    pub key: String,
    pub title: String,
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlanAction {
    EnsureCompartment {
        name: String,
    },
    EnsureIntakeSchedule {
        every_seconds: u64,
    },
    EnsureLoop {
        #[serde(rename = "loop")]
        desired: DesiredLoop,
    },
    EnsureLoopSchedule {
        name: String,
    },
    DispatchIntakeDrop {
        compartment: String,
        source: String,
        name: String,
        text: String,
    },
    OpenWork {
        compartment: String,
        goal: String,
        artifact: String,
        reference: String,
    },
    RepairAndRetry {
        target: String,
        strategy: RepairStrategy,
        reason: String,
    },
    FileImprovementIssue {
        compartment: String,
        source: String,
        name: String,
        title: String,
        body: String,
        fingerprint: String,
    },
    AskPerson {
        key: String,
        title: String,
        hint: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub schema: String,
    pub goal_id: String,
    pub summary: String,
    pub planner: String,
    pub actions: Vec<PlanAction>,
    pub person_needs: Vec<PersonNeed>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    pub id: String,
    pub text: String,
    pub kind: GoalKind,
    pub status: GoalStatus,
    pub desired: DesiredState,
    #[serde(default)]
    pub person_needs: Vec<PersonNeed>,
    #[serde(default)]
    pub linked_works: BTreeMap<String, String>,
    #[serde(default)]
    pub last_note: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairClass {
    Class1AutoRepair,
    Class2ImprovementIssue,
    Class3EscalatePerson,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum RepairStrategy {
    ReinstallLoopSchedule { name: String },
    ReinstallWatchSchedule,
    UnholdScope { scope: String },
    RetryWork { id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnosis {
    pub target: String,
    pub compartment: Option<String>,
    pub class: RepairClass,
    pub reason: String,
    #[serde(default)]
    pub strategy: Option<RepairStrategy>,
    #[serde(default)]
    pub fingerprint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeStatus {
    Applied,
    AlreadyConverged,
    Planned,
    NeedsPerson,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionOutcome {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    pub action: String,
    pub target: String,
    pub status: OutcomeStatus,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairCounter {
    pub attempts: u32,
    pub last_attempt_at: i64,
    pub last_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairEvent {
    pub at: i64,
    pub target: String,
    pub class: RepairClass,
    pub status: OutcomeStatus,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImprovementSuggestion {
    pub kind: String,
    pub rule_id: String,
    pub decision: String,
    pub compartment: String,
    pub agreed: u32,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TickReport {
    pub schema: String,
    pub at: i64,
    pub live: bool,
    pub goals_checked: usize,
    pub reconcile_outcomes: Vec<ActionOutcome>,
    pub diagnoses: Vec<Diagnosis>,
    pub repair_outcomes: Vec<ActionOutcome>,
    pub suggestions: Vec<ImprovementSuggestion>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpsState {
    #[serde(default = "default_state_version")]
    pub version: u32,
    #[serde(default)]
    pub next_goal_seq: u64,
    #[serde(default)]
    pub goals: Vec<Goal>,
    #[serde(default)]
    pub repair_counts: BTreeMap<String, RepairCounter>,
    #[serde(default)]
    pub filed_issues: BTreeMap<String, i64>,
    #[serde(default)]
    pub delivered_drops: BTreeMap<String, i64>,
    #[serde(default)]
    pub repair_history: Vec<RepairEvent>,
    #[serde(default)]
    pub last_tick: Option<Value>,
}

fn default_state_version() -> u32 {
    1
}

impl OpsState {
    pub fn allocate_goal_id(&mut self) -> String {
        self.next_goal_seq = self.next_goal_seq.saturating_add(1);
        format!("g{}", self.next_goal_seq)
    }

    pub fn push_repair_event(&mut self, event: RepairEvent) {
        self.repair_history.push(event);
        if self.repair_history.len() > MAX_REPAIR_HISTORY {
            let drain = self.repair_history.len() - MAX_REPAIR_HISTORY;
            self.repair_history.drain(..drain);
        }
    }

    /// Prune expired/excess dedup entries so state remains bounded over long-running operation.
    pub fn prune_maps(&mut self, now: i64) {
        self.filed_issues.retain(|_, ts| now.saturating_sub(*ts) <= FILED_ISSUE_TTL_SECONDS);
        prune_oldest(&mut self.filed_issues, MAX_FILED_ISSUES);
        prune_oldest(&mut self.delivered_drops, MAX_DELIVERED_DROPS);
    }
}

fn prune_oldest(map: &mut BTreeMap<String, i64>, max_len: usize) {
    while map.len() > max_len {
        let Some(oldest_key) = map.iter().min_by_key(|(_, ts)| **ts).map(|(k, _)| k.clone()) else {
            break;
        };
        map.remove(&oldest_key);
    }
}
