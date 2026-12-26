//! Notification judgment for cpt: decide, per candidate event, whether to
//! notify now, batch it for a fixed time, or stay silent — and record why.
//!
//! This is the first stage (shadow): decisions are recorded in the ledger
//! (`cpt store`, extension `notify`) and shown by the CLI, but nothing is
//! sent. The judgment itself is a deterministic rule list over the person's
//! policy file (`<config>/ext/notify.toml`); it grants no permission and
//! never widens what may leave a compartment. Candidate facts are metadata
//! the operator already sees through `cpt queue`, `cpt agenda`, `cpt hold`
//! and `cpt loop`, never compartment file contents.

#![forbid(unsafe_code)]

pub mod candidate;
pub mod feedback;
pub mod judge;
pub mod ledger;
pub mod policy;
pub mod round;

pub use candidate::{generate, held, Candidate, Decision, Kind, Sources, Verdict};
pub use feedback::{Feedback, Reaction, Source};
pub use judge::{judge, Context, FactState};
pub use policy::Policy;

pub const CANDIDATE_SCHEMA: &str = "cpt.notify-candidate/1";
pub const DECISION_SCHEMA: &str = "cpt.notify-decision/1";
pub const TICK_SCHEMA: &str = "cpt.notify-tick/1";
pub const FEEDBACK_SCHEMA: &str = "cpt.notify-feedback/1";
pub const REPORT_SCHEMA: &str = "cpt.notify-report/1";
pub const EXT: &str = "notify";
