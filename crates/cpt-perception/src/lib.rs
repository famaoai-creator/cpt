//! The bundled perception extension's engine declarations and built-in registry.
//!
//! cpt's core admits, sandboxes, audits and runs engines. It does not own the table of
//! engines that ship with cpt: those declarations live here, with the first-party
//! perception bundle. `internal:<name>` commands name entry points of that bundled
//! implementation. They are not part of the operator-facing command contract. `Verb` is
//! the engine seam's shared action vocabulary, so it also names image, video and music
//! generation even though this bundle ships no generation engine.
#![forbid(unsafe_code)]

pub mod builtin_driver;

#[cfg(feature = "host")]
mod catalog;
#[cfg(feature = "host")]
pub use catalog::*;
#[cfg(feature = "host")]
pub mod engines;
#[cfg(feature = "host")]
pub mod generation;
#[cfg(feature = "host")]
pub mod media;
#[cfg(feature = "host")]
pub mod registry;
