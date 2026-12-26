//! Notification judgment for cpt: decide, per candidate event, whether to
//! notify now, batch it for a fixed time, or stay silent — and record why.
//!
//! The judgment itself is a deterministic rule list over the person's
//! policy file (`<config>/ext/notify.toml`); it grants no permission and
//! never widens what may leave a compartment. Candidate facts are metadata
//! the operator already sees through `cpt queue`, `cpt agenda`, `cpt hold`
//! and `cpt loop`, never compartment file contents.
//!
//! Decisions are recorded in the ledger (`cpt store`, extension `notify`).
//! The outlet is shadow by default: nothing is sent. When the person writes
//! `[outlet] mode = "live"` with a route per compartment, notify decisions
//! and batch digests are handed to that compartment's own channel through
//! `cpt send` envelopes, where cpt's egress checks and the send decision
//! (the person or a live rule) still govern whether anything goes out.

#![forbid(unsafe_code)]

pub mod candidate;
pub mod feedback;
pub mod judge;
pub mod ledger;
pub mod outlet;
pub mod policy;
pub mod push;
pub mod round;

pub use candidate::{generate, held, Candidate, Decision, Kind, Sources, Verdict};
pub use feedback::{Feedback, Reaction, Source};
pub use judge::{judge, Context, FactState};
pub use policy::{Outlet, Policy, Route};
pub use push::PUSH_SCHEMA;

pub const CANDIDATE_SCHEMA: &str = "cpt.notify-candidate/1";
pub const DECISION_SCHEMA: &str = "cpt.notify-decision/1";
pub const DELIVERY_SCHEMA: &str = "cpt.notify-delivery/1";
pub const TICK_SCHEMA: &str = "cpt.notify-tick/1";
pub const FEEDBACK_SCHEMA: &str = "cpt.notify-feedback/1";
pub const REPORT_SCHEMA: &str = "cpt.notify-report/1";
pub const EXT: &str = "notify";
