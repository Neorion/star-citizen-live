//! Group voice audio for GoonCitizen-rs: microphone capture, Opus
//! encode/decode, per-peer jitter buffers, mixing and playback. Implements
//! [`gc_voice::AudioIo`].
//!
//! ```no_run
//! use gc_audio::{list_devices, AudioConfig, AudioEngine};
//! use gc_voice::api::AudioIo;
//!
//! // For a settings screen (enumerates now, keeps nothing open).
//! let devices = list_devices()?;
//! let mut audio = AudioEngine::start(&AudioConfig {
//!     input_device: devices.default_input.clone(),
//!     ..AudioConfig::default()
//! })?;
//! let packets = audio.take_encoded(); // send these when transmitting
//! audio.stop(); // closes the device streams and their threads
//! # let _ = packets;
//! # Ok::<(), gc_audio::AudioError>(())
//! ```
//!
//! Nothing runs until an engine is started: no threads, no device handles,
//! no timers. The device callbacks do the work (capture, encode, decode,
//! mix), so the app polls nothing extra.
//!
//! Crates: `cpal` for devices, `opus` (libopus 1.6.1 built from source by
//! `opusic-sys` with cmake and linked statically).

pub mod backend;
pub mod capture;
pub mod chime;
pub mod codec;
pub mod cpal_backend;
pub mod device;
mod engine;
pub mod fake;
pub mod jitter;
pub mod level;
pub mod mixer;
pub mod resample;

pub use backend::{Backend, DeviceFormat};
pub use cpal_backend::list_devices;
pub use device::DeviceList;
pub use engine::{AudioConfig, AudioEngine};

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
