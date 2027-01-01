//! The CPT host. Pure policy rules live in `cpt-core`. This crate resolves identities,
//! enforces permissions, preserves provenance and records decisions. Shared services
//! and the bundled extensions use these guarantees (see docs/core-model.md).
//!
//! A folder holding `.label.toml` is one compartment (one compartment, `self`, or `common`).
//! A folder holding `.cpt-root.toml` is a managed tree: everything below it must be in a
//! compartment. A session acts for one compartment and may read its own compartment and
//! `common`, and write only its own compartment. `.cpt-agreements.toml` at the root may let
//! one compartment read part of another's (an NDA between group compartments). The hook records
//! every decision in a hash-chained log under `<root>/.cpt/`.
#![forbid(unsafe_code)]

/// What cpt says to whoever operates it, the same for cpt and the programs built on it.
pub use cpt_client::diag;
/// The rules for names, the same for cpt and the programs built on it.
pub use cpt_client::name;

pub mod access;
pub mod act;
pub mod adapter;
pub mod agenda;
pub mod agenda_in;
pub mod agent;
pub mod agreement;
pub mod analyze;
pub mod ask;
pub mod audit;
pub mod autonomy;
pub mod backup;
pub mod boxed;
pub mod budget;
pub mod bundle;
pub mod capture;
pub mod capture_io;
pub mod carried;
pub mod cedar;
pub mod channel;
pub mod classify;
pub mod clock;
pub mod connect;
pub mod console;
pub mod context;
pub mod defs;
pub mod detect;
pub mod device;
pub mod dialog;
pub mod diff;
pub mod dispose;
pub mod document;
pub mod doubtful;
pub mod egress;
pub mod error;
pub mod expiry;
pub mod ext;
pub mod external;
pub mod external_setup;
pub mod external_setup_plan;
pub mod filter;
pub mod frame;
pub mod gate;
mod generation_api;
pub mod generation_jobs;
pub mod generation_registry;
pub mod handoff;
pub mod handover;
pub mod hook;
pub mod hosted;
pub mod index;
pub mod intake;
pub mod interrupt;
pub mod judgment;
pub mod keep;
pub mod kit;
pub mod knowledge;
pub mod label;
pub mod ledger;
pub mod life;
pub mod locate;
pub mod loops;
pub mod mail;
pub mod matter;
pub mod mcp;
pub mod mcp_bridge;
pub mod mcp_clients;
pub mod mcp_find;
pub mod memory;
pub mod merge;
pub mod on_record;
pub mod orchestrate;
pub mod origin;
pub mod perceive;
pub mod platform;
pub mod policy;
pub mod prices;
pub mod process;
pub mod process_evidence;
pub mod proposal;
pub mod put;
pub mod queue;
pub mod remember;
pub mod restore;
pub mod run;
pub mod runtime;
pub mod scout;
pub mod seam;
pub mod secret_help;
pub mod secret_window;
pub mod secrets;
pub mod skills;
pub mod spend;
pub mod start;
pub mod status;
pub mod stdio_rpc;
pub mod store;
pub mod talk;
pub mod templates;
pub mod terminal;
pub mod triage;
pub mod update;
pub mod usage;
pub mod webread;
pub mod work;
pub mod worker;

pub use access::{decide, judge, Access, Context, Decision};
pub use agreement::{Agreement, AGREEMENTS_FILE};
pub use error::{CptError, Kind as ErrorKind, WithKind};
pub use label::{CompartmentId, Label, COMMON, LABEL_FILE, ROOT_FILE};
pub use locate::{find_root, locate, Location, Resolved};
pub use origin::{Origin, Source};
pub use policy::{merge, merge_traced, Merged};
