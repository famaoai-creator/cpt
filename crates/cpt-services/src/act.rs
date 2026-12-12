//! A missing result cannot authorize another execution.
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pending,
    /// The call was made (or was being made): never made again by cpt.
    Executing,
    Done,
    Withdrawn,
}

/// What a matter's state-entry write (`do`) was, as it was asked: the matter, its state
/// and the entry of that state, and the tool. Kept here in cpt's state, where sessions do
/// not write, so the duplicate check does not depend on the envelope, which the
/// compartment's sessions may rewrite or delete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatterKey {
    pub matter: String,
    pub state: String,
    pub entry: u64,
    /// The action, `<connection>:<tool>`.
    pub tool: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fate {
    pub status: Status,
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default)]
    pub by: Option<String>,
    /// ok, error or unknown.
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub inline: bool,
    #[serde(default)]
    pub shadowed: bool,
    /// Why it waits (a pending write): what was said when it was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The envelope's fingerprint when it was asked (`pin`), kept here in cpt's state,
    /// where sessions do not write: what is delivered is what was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// What someone who looked said of a write whose outcome is unknown (`settle`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled: Option<Settled>,
    /// A matter's state-entry write, as it was asked (`None` for a write that is no
    /// matter's, or one asked before cpt kept the keys).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matter_key: Option<MatterKey>,
}

/// Whether a write whose outcome is unknown was made, as the person (or a rule the person
/// delegated it to) said after looking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settled {
    pub made: bool,
    pub by: String,
    pub at: i64,
}

/// The words of [`Settled`], as `cpt act settle` and a rule's `what` name them.
pub const MADE: &str = "made";
pub const NOT_MADE: &str = "not-made";

impl Fate {
    /// A finished write of which nobody knows whether it happened, and nobody has said.
    pub fn unsettled(&self) -> bool {
        self.status == Status::Done && self.outcome.as_deref() == Some("unknown") && self.settled.is_none()
    }
}

/// How long cpt waits for one answer of a connector (see `call`).
pub const ANSWER_WAIT: u64 = 600;
/// A call cpt makes itself is over by then, whatever happened: the two answers it waits
/// for (initialize, the call), and room. One still `executing` after that was left so.
const LEFT_AFTER: i64 = 2 * ANSWER_WAIT as i64 + 300;

impl Fate {
    /// An inline execution with a known run must also outlive its launch.
    pub fn left(&self, now: i64, run: Option<&str>, ended: impl FnOnce(&str) -> bool) -> bool {
        self.status == Status::Executing
            && self.settled.is_none()
            && self.at.is_some_and(|at| now - at > LEFT_AFTER)
            && run.filter(|_| self.inline).is_none_or(ended)
    }
}
