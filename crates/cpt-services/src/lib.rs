//! Shared services compute results from values supplied by the host.
//! The host authenticates callers, verifies provenance and owns all I/O.
#![forbid(unsafe_code)]
pub mod act;
pub mod agenda;
pub mod calendar;
pub mod capture;
pub mod clock;
pub mod dialog;
pub mod intake;
pub mod judgment;
pub mod loops;
pub mod proposal;
pub mod queue;
pub mod templates;
pub mod triage;
