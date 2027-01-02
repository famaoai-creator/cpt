//! A missing result cannot authorize another execution.
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pending,
    /// The call was made (or was being made): never made again by cpt.
    Executing,
    Done,
    Withdrawn,
    /// A key of the rule that would have made it said no, and the matter's process names
    /// where such a refusal goes: the call was not made, and never is.
    Refused,
    /// Closed by cpt while it waited: the matter it was asked in ended, or left the stay of
    /// the state that asked for it. Nobody decided it; the call was not made, and never is.
    Closed,
}

/// Only old fates lack this field. A new write outside a matter is explicitly
/// identified so that losing its envelope cannot block an unrelated matter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MatterKey {
    #[default]
    Legacy,
    Unrelated,
    Entry {
        matter: String,
        state: String,
        entry: u64,
        tool: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fate {
    pub status: Status,
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default)]
    pub by: Option<String>,
    /// ok, error or unknown; refused when a key said no and the call was not made.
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
    /// Identity at request time, stored outside the session-writable envelope.
    #[serde(default)]
    pub matter_key: MatterKey,
    /// What the key that refused it said ([`Status::Refused`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<KeyNo>,
    /// Seconds its call waits for the answer, where the connection declares them
    /// (`answer_within`); none: [`ANSWER_WAIT`]. Kept when the call starts, so that
    /// [`Fate::left`] judges the call by its own time and not by a setting changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_within: Option<u64>,
}

/// A key's no to a write: which key of which rule, and its words. The words are the key's
/// reading, kept in cpt's state (never in the audit log), for whoever works next on the matter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyNo {
    pub rule: String,
    pub key: String,
    pub text: String,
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

/// How long cpt waits for one answer of a connector (see `call`), unless the connection
/// declares its own time for a tool's answer (`answer_within`).
pub const ANSWER_WAIT: u64 = 600;
/// The longest `answer_within`: a call left behind is told only after it.
pub const ANSWER_WITHIN_MAX: u64 = 2 * 3600;
/// Room beside the two answers a call waits for (see [`Fate::left`]).
const LEFT_ROOM: u64 = 300;

impl Fate {
    /// A call cpt makes itself is over once the two answers it waits for (initialize, the
    /// call) and some room have passed, whatever happened: one still `executing` after that
    /// was left so. An inline execution with a known run must also outlive its launch.
    pub fn left(&self, now: i64, run: Option<&str>, ended: impl FnOnce(&str) -> bool) -> bool {
        let over = ANSWER_WAIT + self.answer_within.unwrap_or(ANSWER_WAIT).min(ANSWER_WITHIN_MAX) + LEFT_ROOM;
        self.status == Status::Executing
            && self.settled.is_none()
            && self.at.is_some_and(|at| now - at > over as i64)
            && run.filter(|_| self.inline).is_none_or(ended)
    }
}

/// The outcome of a call: `ok` when the connector answered without an error, `error` when
/// it answered with one, `unknown` when no answer came.
pub fn outcome_of<E>(answer: &Result<Value, E>) -> &'static str {
    match answer {
        Ok(v) if v.get("error").is_some() || v["result"]["isError"] == true => "error",
        Ok(_) => "ok",
        Err(_) => "unknown",
    }
}
