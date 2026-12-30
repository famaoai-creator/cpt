//! Data types and strict entry validation for `cpt-resume`.

use crate::{
    DEFAULT_LEASE_SECONDS, DEFAULT_MAX_PER_TICK, MAX_ARTIFACTS, MAX_ASKS, MAX_GOAL, MAX_LEASE_SECONDS, MAX_NOTE, MAX_PER_TICK_LIMIT, MIN_LEASE_SECONDS,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Operator settings loaded from `<config>/ext/resume.toml`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(default = "default_max_per_tick")]
    pub max_per_tick: usize,
    #[serde(default = "default_lease_seconds")]
    pub lease_seconds: u64,
    #[serde(default)]
    pub cpt: Option<CptSection>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct CptSection {
    #[serde(default)]
    pub scopes: Vec<String>,
}

fn default_max_per_tick() -> usize {
    DEFAULT_MAX_PER_TICK
}

fn default_lease_seconds() -> u64 {
    DEFAULT_LEASE_SECONDS
}

impl Default for Settings {
    fn default() -> Self {
        Self { max_per_tick: DEFAULT_MAX_PER_TICK, lease_seconds: DEFAULT_LEASE_SECONDS, cpt: None }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_PER_TICK_LIMIT).contains(&self.max_per_tick) {
            return Err(format!("max_per_tick must be between 1 and {MAX_PER_TICK_LIMIT}"));
        }
        if !(MIN_LEASE_SECONDS..=MAX_LEASE_SECONDS).contains(&self.lease_seconds) {
            return Err(format!("lease_seconds must be between {MIN_LEASE_SECONDS} and {MAX_LEASE_SECONDS}"));
        }
        for scope in self.scopes() {
            cpt_client::name::check("scope", scope)?;
        }
        Ok(())
    }

    pub fn scopes(&self) -> &[String] {
        self.cpt.as_ref().map(|c| c.scopes.as_slice()).unwrap_or(&[])
    }
}

/// Filter on recorded `answer_source` route metadata for Queue triggers.
/// Remember: `answer_source` is route metadata, never proof of identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnswerSourceFilter {
    #[default]
    Any,
    Operator,
    Agent,
}

impl AnswerSourceFilter {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "any" => Ok(Self::Any),
            "operator" => Ok(Self::Operator),
            "agent" => Ok(Self::Agent),
            other => Err(format!("invalid answer source filter {other:?}: use any, operator, or agent")),
        }
    }

    pub fn matches(self, source: Option<&str>) -> bool {
        match self {
            Self::Any => true,
            Self::Operator => source == Some("operator"),
            Self::Agent => source == Some("agent"),
        }
    }
}

/// Condition that releases a waiting continuation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WaitTrigger {
    Queue {
        question_id: String,
        #[serde(default)]
        require_source: AnswerSourceFilter,
    },
    Drop {
        source: String,
        name: String,
    },
    WorkAccepted {
        work_id: String,
        opened_sha256: String,
    },
}

impl WaitTrigger {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Queue { question_id, .. } => cpt_client::name::id_check("question_id", question_id),
            Self::Drop { source, name } => {
                cpt_client::name::check("source", source)?;
                validate_drop_name(name)
            }
            Self::WorkAccepted { work_id, opened_sha256 } => {
                cpt_client::name::id_check("work_id", work_id)?;
                if !cpt_client::is_sha256(opened_sha256) {
                    return Err("opened_sha256 must be a 64-character lowercase hex SHA-256".to_owned());
                }
                Ok(())
            }
        }
    }

    pub fn dedup_key(&self) -> String {
        match self {
            Self::Queue { question_id, .. } => format!("queue:{question_id}"),
            Self::Drop { source, name } => format!("drop:{source}/{name}"),
            Self::WorkAccepted { work_id, opened_sha256 } => format!("work_accepted:{work_id}:{opened_sha256}"),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Queue { question_id, .. } => format!("queue:{question_id}"),
            Self::Drop { source, name } => format!("drop:{source}/{name}"),
            Self::WorkAccepted { work_id, .. } => format!("work:{work_id}"),
        }
    }
}

/// Continuation action executed once a trigger fires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContinueAction {
    WorkRun {
        work_id: String,
        opened_sha256: String,
    },
    Ask {
        role: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        work_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        work_opened_sha256: Option<String>,
    },
    OpenWork {
        goal: String,
        #[serde(default)]
        artifacts: Vec<String>,
        #[serde(default)]
        asks: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
}

impl ContinueAction {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::WorkRun { work_id, opened_sha256 } => {
                cpt_client::name::id_check("work_id", work_id)?;
                if !cpt_client::is_sha256(opened_sha256) {
                    return Err("opened_sha256 must be a 64-character lowercase hex SHA-256".to_owned());
                }
                Ok(())
            }
            Self::Ask { role, work_id, work_opened_sha256 } => {
                cpt_client::name::check("role", role)?;
                match (work_id, work_opened_sha256) {
                    (Some(id), Some(hash)) => {
                        cpt_client::name::id_check("work_id", id)?;
                        if !cpt_client::is_sha256(hash) {
                            return Err("work_opened_sha256 must be a 64-character lowercase hex SHA-256".to_owned());
                        }
                    }
                    (None, None) => {}
                    _ => return Err("work_id and work_opened_sha256 must be provided together".to_owned()),
                }
                Ok(())
            }
            Self::OpenWork { goal, artifacts, asks, role } => {
                validate_text("goal", goal, MAX_GOAL, true)?;
                if artifacts.is_empty() && asks.is_empty() {
                    return Err("open_work requires at least one --artifact or --ask criterion".to_owned());
                }
                if artifacts.len() > MAX_ARTIFACTS {
                    return Err(format!("at most {MAX_ARTIFACTS} artifacts are allowed"));
                }
                for path in artifacts {
                    validate_relative_path("artifact", path)?;
                }
                if asks.len() > MAX_ASKS {
                    return Err(format!("at most {MAX_ASKS} ask criteria are allowed"));
                }
                for ask in asks {
                    validate_text("ask", ask, MAX_NOTE, false)?;
                }
                if let Some(role) = role {
                    cpt_client::name::check("role", role)?;
                }
                Ok(())
            }
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::WorkRun { work_id, .. } => format!("work_run:{work_id}"),
            Self::Ask { role, work_id: Some(id), .. } => format!("ask:{role} ({id})"),
            Self::Ask { role, work_id: None, .. } => format!("ask:{role}"),
            Self::OpenWork { role: Some(role), .. } => format!("open_work+{role}"),
            Self::OpenWork { role: None, .. } => "open_work".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitStatus {
    Waiting,
    Dispatching,
    Done,
    Failed,
    Cancelled,
    Blocked,
}

impl WaitStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Dispatching => "dispatching",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Blocked => "blocked",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "waiting" => Ok(Self::Waiting),
            "dispatching" => Ok(Self::Dispatching),
            "done" => Ok(Self::Done),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            "blocked" => Ok(Self::Blocked),
            other => Err(format!("invalid status {other:?}")),
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Waiting | Self::Dispatching | Self::Blocked)
    }
}

/// Non-content metadata captured when a trigger fires.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predecessor_work: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub predecessor_artifacts: Vec<ArtifactRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRef {
    pub work: String,
    pub criterion: usize,
    pub path: String,
    pub sha256: String,
}

/// Outcome metadata from dispatching a continuation (never stores model output).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_work: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Stored wait record. Never holds answer body or drop file contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitRecord {
    pub id: String,
    pub compartment: String,
    pub managed_root: String,
    pub trigger: WaitTrigger,
    pub action: ContinueAction,
    pub status: WaitStatus,
    #[serde(default)]
    pub note: Option<String>,
    pub created_unix: i64,
    pub updated_unix: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_unix: Option<i64>,
    #[serde(default)]
    pub dispatch_ref: Option<String>,
    #[serde(default)]
    pub trigger_summary: Option<TriggerSummary>,
    #[serde(default)]
    pub result: Option<DispatchResult>,
    #[serde(default)]
    pub blocked_reason: Option<String>,
    #[serde(default)]
    pub cancel_reason: Option<String>,
    #[serde(default)]
    pub retired_refs: Vec<String>,
}

impl WaitRecord {
    pub fn to_json(&self) -> Value {
        let mut v = serde_json::to_value(self).unwrap_or_else(|_| json!({}));
        v["schema"] = json!(crate::WAIT_SCHEMA);
        v
    }
}

pub fn validate_drop_name(name: &str) -> Result<(), String> {
    validate_relative_path("drop name", name)?;
    if name.split('/').any(|seg| seg.starts_with('.')) {
        return Err(format!("drop name {name:?}: hidden path segments starting with '.' are not allowed"));
    }
    Ok(())
}

pub fn validate_relative_path(what: &str, path: &str) -> Result<(), String> {
    cpt_client::files::plain_relative(path).map_err(|e| format!("{what}: {e}"))?;
    if path.len() > 512 {
        return Err(format!("{what} is too long (max 512 bytes)"));
    }
    Ok(())
}

pub fn validate_text(what: &str, text: &str, max_chars: usize, allow_newlines: bool) -> Result<(), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(format!("{what} must not be empty"));
    }
    if text.chars().count() > max_chars {
        return Err(format!("{what} is too long (max {max_chars} chars)"));
    }
    for c in text.chars() {
        if allow_newlines && c == '\n' {
            continue;
        }
        if cpt_client::name::control(c) {
            return Err(format!("{what} must not contain control characters"));
        }
    }
    Ok(())
}

/// Whether any active hold suppresses `compartment` or specifically `wait_id`.
pub fn hold_matches(scope: &str, compartment: &str, wait_id: Option<&str>) -> bool {
    if cpt_client::hold::quiets(scope, compartment) {
        return true;
    }
    let ext_prefix = format!("ext:resume/{compartment}");
    if scope == ext_prefix {
        return true;
    }
    if let Some(rest) = scope.strip_prefix(&ext_prefix).and_then(|r| r.strip_prefix('/')) {
        return match wait_id {
            Some(id) => rest == id,
            None => false,
        };
    }
    false
}
