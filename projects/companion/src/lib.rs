#![forbid(unsafe_code)]

//! Swappable multimedia companion layer for `cpt`:
//! - [`pack`]: verified character packs (`cpt.companion-pack/1`) with SHA-256 pinning and AI disclosure.
//! - [`state`]: compartment-isolated state reduction (`cpt.companion-state/1`).
//! - [`bridge`]: WAV lip-sync and `cpt.voice-presentation/1` fusion (`cpt.companion-event/1`).
//! - [`source`]: read-only `cpt` CLI integration via `cpt_client`.
//! - [`panel`]: `cpt.panel/1` program panel output for `cpt-console`.

pub mod bridge;
pub mod pack;
pub mod panel;
pub mod server;
pub mod settings;
pub mod source;
pub mod state;
