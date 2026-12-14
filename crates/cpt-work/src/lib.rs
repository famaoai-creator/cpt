//! Shared work services. The host supplies verified events, checks authority and
//! owns every side effect. Replaying a history does not read files or run a process.
#![forbid(unsafe_code)]
pub mod handoff;
pub mod ledger;
pub mod matter;
pub mod orchestrate;
pub mod process;
pub mod scout;
pub mod work;
