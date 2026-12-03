//! Group voice audio for GoonCitizen-rs: microphone capture, Opus
//! encode/decode, per-peer jitter buffers, mixing and playback. Implements
//! [`gc_voice::AudioIo`].
//!
//! Nothing here runs until an engine is started: no threads, no device
//! handles, no timers. Device listing is on demand.

pub mod level;
pub mod resample;
