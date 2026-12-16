//! Domain model and typed action / repair structures for the outer loop.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MAX_REPAIRS_DEFAULT: u32 = 3;
pub const REPAIR_COOLDOWN_DEFAULT: i64 = 300;
pub const SHADOW_PROMOTE_DEFAULT: u32 = 10;
pub const LEASE_TTL_SECONDS: i64 = 300;
pub const MAX_PLAN_ACTIONS: usize = 12;
pub const MAX_REPAIR_HISTORY: usize = 50;

const FORBIDDEN_UNHOLD_PREFIXES: &[&str] = &["all", "decision:unhold", "rule:"];

/// Operator settings for `cpt-ops` (from `<config>/ext/ops.toml` or CLI flags).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    pub root: PathBuf,
    pub planner_compartment: Option<String>,
    pub planner_role: Option<String>,
    pub improve_compartment: Option<String>,
    pub improve_source: Option<String>,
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
        if !root.is_absolute() {
            return Err("ops settings: root must be an absolute path".into());
        }
        Ok(Self {
            root,
            planner_compartment: None,
            planner_role: None,
            improve_compartment: None,
            improve_source: None,
            browser_compartment: None,
            max_repairs_per_target: MAX_REPAIRS_DEFAULT,
            repair_cooldown_seconds: REPAIR_COOLDOWN_DEFAULT,
            shadow_promote_min_agreed: SHADOW_PROMOTE_DEFAULT,
            auto_unhold_scopes: vec!["loop:".to_owned()],
            enable_dialog: true,
        })
    }

    /// Parse settings returned by `cpt.extension_settings("ops")`.
    pub fn from_extension(v: &Value) -> Result<Self, String> {
        let root_str = v["root"].as_str().ok_or("ops settings require an absolute path in root")?;
        let root = PathBuf::from(root_str);
        if !Path::new(root_str).is_absolute() {
            return Err("ops settings: root must be an absolute path".into());
        }
        let max_repairs_per_target = match v.get("max_repairs_per_target") {
            None => MAX_REPAIRS_DEFAULT,
            Some(n) => {
                let n = n.as_u64().ok_or("ops settings: max_repairs_per_target must be an integer")?;
                if !(1..=20).contains(&n) {
                    return Err("ops settings: max_repairs_per_target must be 1 to 20".into());
                }
                n as u32
            }
        };
        let repair_cooldown_seconds = match v.get("repair_cooldown_seconds") {
            None => REPAIR_COOLDOWN_DEFAULT,
            Some(n) => {
                let n = n.as_i64().ok_or("ops settings: repair_cooldown_seconds must be an integer")?;
                if !(0..=86_400).contains(&n) {
                    return Err("ops settings: repair_cooldown_seconds must be 0 to 86400".into());
                }
                n
            }
        };
        let shadow_promote_min_agreed = match v.get("shadow_promote_min_agreed") {
            None => SHADOW_PROMOTE_DEFAULT,
            Some(n) => {
                let n = n.as_u64().ok_or("ops settings: shadow_promote_min_agreed must be an integer")?;
                if !(1..=1000).contains(&n) {
                    return Err("ops settings: shadow_promote_min_agreed must be 1 to 1000".into());
                }
                n as u32
            }
        };
        let auto_unhold_scopes = match v.get("auto_unhold_scopes") {
            None => vec!["loop:".to_owned()],
            Some(arr) => {
                let items = arr.as_array().ok_or("ops settings: auto_unhold_scopes must be an array")?;
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    let s = item.as_str().ok_or("ops settings: auto_unhold_scopes entries must be strings")?.trim();
                    if s.is_empty() {
                        return Err("ops settings: auto_unhold_scopes cannot contain empty entries".into());
                    }
                    if FORBIDDEN_UNHOLD_PREFIXES.iter().any(|f| s == *f || s.starts_with(*f)) {
                        return Err(format!("ops settings: auto_unhold_scopes cannot include {s:?}"));
                    }
                    out.push(s.to_owned());
                }
                out
            }
        };
        let str_opt = |k: &str| v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let enable_dialog = v.get("enable_dialog").and_then(Value::as_bool).unwrap_or(true);
        Ok(Self {
            root,
            planner_compartment: str_opt("planner_compartment"),
            planner_role: str_opt("planner_role"),
            improve_compartment: str_opt("improve_compartment"),
            improve_source: str_opt("improve_source"),
            browser_compartment: str_opt("browser_compartment"),
            max_repairs_per_target,
            repair_cooldown_seconds,
            shadow_promote_min_agreed,
            auto_unhold_scopes,
            enable_dialog,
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
}
