//! A minimal compartment model.
//!
//! A folder holding `.label.toml` is one compartment (one company, `self`, or `common`).
//! A folder holding `.cpt-root.toml` is a managed tree: everything below it must be in a
//! compartment. A session acts for one compartment and may read its own compartment and
//! `common`, and write only its own compartment. `.cpt-agreements.toml` at the root may let
//! one company read part of another's (an NDA between group companies). The hook records
//! every decision in a hash-chained log under `<root>/.cpt/`.
#![forbid(unsafe_code)]

pub mod access;
pub mod adapter;
pub mod agent;
pub mod agreement;
pub mod ask;
pub mod audit;
pub mod analyze;
pub mod queue;
pub mod store;
pub mod dialog;
pub mod autonomy;
pub mod cedar;
pub mod channel;
pub mod classify;
pub mod clock;
pub mod connect;
pub mod detect;
pub mod budget;
pub mod diff;
pub mod dispose;
pub mod ext;
pub mod keep;
pub mod knowledge;
pub mod gate;
pub mod index;
pub mod device;
pub mod handoff;
pub mod seam;
pub mod intake;
pub mod hook;
pub mod label;
pub mod life;
pub mod locate;
pub mod mail;
pub mod mcp;
pub mod orchestrate;
pub mod origin;
pub mod perceive;
pub mod process_evidence;
pub mod platform;
pub mod policy;
pub mod prices;
pub mod run;
pub mod runtime;
pub mod secrets;
pub mod mcp_find;
pub mod mcp_bridge;
pub mod claude_ai;
pub mod chatgpt;
pub mod talk;
pub mod usage;
pub mod work;

pub use access::{decide, judge, Access, Context, Decision};
pub use agreement::{Agreement, AGREEMENTS_FILE};
pub use label::{CompartmentId, Label, COMMON, LABEL_FILE, ROOT_FILE};
pub use locate::{find_root, locate, Location, Resolved};
pub use origin::{Origin, Source};
pub use policy::{merge, merge_traced, Merged};
