//! The native audio device driver: live capture and playback through CPAL.
//!
//! The host decides: whether the person allowed the device, how long, which input, and where
//! the PCM goes. This crate runs the devices for it: [`input::stream`] writes interleaved
//! 16-bit PCM frames to the host's pipe, [`playback::Player`] plays the host's PCM. The host
//! passes a check that is called while either waits, so revocation stops them.
//!
//! On Linux the devices need the feature `alsa`. Without it the same functions answer with
//! an error that says how to build them, and [`AVAILABLE`] is false.
#![forbid(unsafe_code)]

#[cfg(any(not(target_os = "linux"), feature = "alsa"))]
pub mod input;
#[cfg(any(not(target_os = "linux"), feature = "alsa"))]
pub mod playback;

#[cfg(not(any(not(target_os = "linux"), feature = "alsa")))]
mod absent;
#[cfg(not(any(not(target_os = "linux"), feature = "alsa")))]
pub use absent::{input, playback};

/// Whether this build can open devices.
pub const AVAILABLE: bool = cfg!(any(not(target_os = "linux"), feature = "alsa"));
