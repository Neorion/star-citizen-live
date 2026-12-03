//! Group voice audio for GoonCitizen-rs: microphone capture, Opus
//! encode/decode, per-peer jitter buffers, mixing and playback. Implements
//! [`gc_voice::AudioIo`].
//!
//! Nothing here runs until an engine is started: no threads, no device
//! handles, no timers. Device listing is on demand.

pub mod capture;
pub mod codec;
pub mod level;
pub mod resample;

use std::fmt;

/// Why audio could not start or a codec could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioError {
    /// libopus refused (should not happen with our fixed settings).
    Codec(String),
    /// A device could not be listed or opened.
    Device(String),
    /// Neither a microphone nor speakers could be opened.
    NoDevice,
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AudioError::Codec(e) => write!(f, "opus: {e}"),
            AudioError::Device(e) => write!(f, "audio device: {e}"),
            AudioError::NoDevice => f.write_str("no audio device could be opened"),
        }
    }
}

impl std::error::Error for AudioError {}
pub mod backend;
pub mod cpal_backend;
pub mod device;
mod engine;
pub mod fake;

pub use backend::{Backend, DeviceFormat};
pub use device::DeviceList;
pub use engine::{AudioConfig, AudioEngine};
pub mod jitter;
pub mod mixer;
