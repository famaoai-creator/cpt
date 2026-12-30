#![forbid(unsafe_code)]
//! Persistent async wait-and-resume continuation extension for `cpt`.
//!
//! Stores only wait definitions, IDs, hashes, relative paths, statuses, and
//! bounded operator metadata in `cpt store` (extension `resume`, scoped per
//! compartment). Never stores raw Queue answers, drop file contents, or model
//! outputs.

pub mod briefing;
pub mod engine;
pub mod model;
pub mod panel;
pub mod store;

pub const EXT: &str = "resume";
pub const WAIT_SCHEMA: &str = "cpt.resume-wait/1";
pub const LIST_SCHEMA: &str = "cpt.resume-list/1";
pub const TICK_SCHEMA: &str = "cpt.resume-tick/1";
pub const SETTINGS_SCHEMA: &str = "cpt.resume-settings/1";

pub const MAX_GOAL: usize = 2000;
pub const MAX_NOTE: usize = 2000;
pub const MAX_BRIEF_ANSWER: usize = 8000;
pub const MAX_DROP_BYTES: u64 = 8 << 20;
pub const MAX_RESPONSE_BYTES: usize = 16 << 20;
pub const MAX_ARTIFACTS: usize = 16;
pub const MAX_ASKS: usize = 16;
pub const MAX_ACTIVE_WAITS_PER_COMPARTMENT: usize = 256;

pub const DEFAULT_MAX_PER_TICK: usize = 16;
pub const MAX_PER_TICK_LIMIT: usize = 64;
pub const DEFAULT_LEASE_SECONDS: u64 = 3600;
pub const MIN_LEASE_SECONDS: u64 = 60;
pub const MAX_LEASE_SECONDS: u64 = 86_400;
