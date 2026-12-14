//! The native audio device driver: live capture and playback through CPAL.
//!
//! The host decides: whether the person allowed the device, how long, which input, and where
//! the PCM goes. This crate runs the devices for it: [`input::stream`] writes interleaved
//! 16-bit PCM frames to the host's pipe, [`playback::Player`] plays the host's PCM. The host
//! passes a check that is called while either waits, so revocation stops them.
#![forbid(unsafe_code)]

pub mod input;
pub mod playback;
