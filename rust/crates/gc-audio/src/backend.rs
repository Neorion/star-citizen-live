//! The seam between the engine and real devices. [`crate::cpal_backend`]
//! drives real hardware; [`crate::fake`] lets tests push synthetic PCM and
//! collect the mixed output with no audio hardware.

use crate::capture::Capture;
use crate::device::DeviceList;
use crate::mixer::Mixer;
use crate::resample::{downmix_to_mono, upmix_from_mono, Resampler};
use crate::AudioError;
use gc_voice::api::{FRAME_SAMPLES, SAMPLE_RATE};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// Sample rate and channel count of an opened device stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

impl DeviceFormat {
    pub const VOICE: DeviceFormat = DeviceFormat {
        sample_rate: SAMPLE_RATE,
        channels: 1,
    };
}

/// Keeps a device stream alive; dropping it stops the stream and ends its
/// audio thread.
pub type StreamGuard = Box<dyn Send>;

/// A source of audio devices.
pub trait Backend {
    fn devices(&self) -> Result<DeviceList, AudioError>;
    /// Open the named input device and feed it to `sink` (after calling
    /// [`InputSink::set_format`] with the device's format).
    fn open_input(&self, name: &str, sink: InputSink) -> Result<StreamGuard, AudioError>;
    /// Open the named output device and fill it from `source` (after
    /// calling [`OutputSource::set_format`]).
    fn open_output(&self, name: &str, source: OutputSource) -> Result<StreamGuard, AudioError>;
}

/// State shared between the engine and its stream callbacks.
pub(crate) struct Shared {
    pub capture: Mutex<Capture>,
    pub mixer: Mutex<Mixer>,
    /// `f32` bits of the latest input level.
    pub level: AtomicU32,
    pub last_error: Mutex<Option<String>>,
}

impl Shared {
    pub fn set_error(&self, e: String) {
        if let Ok(mut g) = self.last_error.lock() {
            *g = Some(e);
        }
    }
}

/// A clonable handle a backend's error callback uses to report a stream
/// error (shown by [`crate::AudioEngine::last_error`]).
#[derive(Clone)]
pub struct ErrorSlot(Arc<Shared>);

impl ErrorSlot {
    pub fn set(&self, e: impl Into<String>) {
        self.0.set_error(e.into());
    }
}

/// Device-rate interleaved input goes in; 48 kHz mono reaches the encoder.
pub struct InputSink {
    shared: Arc<Shared>,
    format: DeviceFormat,
    resampler: Resampler,
    mono: Vec<f32>,
    voice: Vec<f32>,
}

impl InputSink {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        InputSink {
            shared,
            format: DeviceFormat::VOICE,
            resampler: Resampler::new(SAMPLE_RATE, SAMPLE_RATE),
            mono: Vec::new(),
            voice: Vec::new(),
        }
    }

    pub fn set_format(&mut self, format: DeviceFormat) {
        self.format = format;
        self.resampler = Resampler::new(format.sample_rate, SAMPLE_RATE);
    }

    pub fn format(&self) -> DeviceFormat {
        self.format
    }

    pub fn error_slot(&self) -> ErrorSlot {
        ErrorSlot(self.shared.clone())
    }

    /// Feed interleaved samples in the device format.
    pub fn push(&mut self, interleaved: &[f32]) {
        self.mono.clear();
        downmix_to_mono(
            interleaved,
            usize::from(self.format.channels),
            &mut self.mono,
        );
        self.voice.clear();
        self.resampler.process(&self.mono, &mut self.voice);
        if self.voice.is_empty() {
            return;
        }
        if let Ok(mut c) = self.shared.capture.lock() {
            c.push(&self.voice);
            self.shared
                .level
                .store(c.level().to_bits(), Ordering::Relaxed);
        }
    }
}

/// Fills device-rate interleaved output from the 48 kHz mono mix.
pub struct OutputSource {
    shared: Arc<Shared>,
    format: DeviceFormat,
    resampler: Resampler,
    frame: Vec<f32>,
    fifo: Vec<f32>,
}

impl OutputSource {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        OutputSource {
            shared,
            format: DeviceFormat::VOICE,
            resampler: Resampler::new(SAMPLE_RATE, SAMPLE_RATE),
            frame: vec![0.0; FRAME_SAMPLES],
            fifo: Vec::new(),
        }
    }

    pub fn set_format(&mut self, format: DeviceFormat) {
        self.format = format;
        self.resampler = Resampler::new(SAMPLE_RATE, format.sample_rate);
        self.fifo.clear();
    }

    pub fn format(&self) -> DeviceFormat {
        self.format
    }

    pub fn error_slot(&self) -> ErrorSlot {
        ErrorSlot(self.shared.clone())
    }

    /// Fill interleaved samples in the device format.
    pub fn fill(&mut self, out: &mut [f32]) {
        let channels = usize::from(self.format.channels.max(1));
        let frames = out.len() / channels;
        while self.fifo.len() < frames {
            match self.shared.mixer.lock() {
                Ok(mut m) => m.mix_frame(&mut self.frame),
                Err(_) => self.frame.fill(0.0),
            }
            self.resampler.process(&self.frame, &mut self.fifo);
        }
        let n = upmix_from_mono(&self.fifo[..frames], channels, out);
        out[n * channels..].fill(0.0);
        self.fifo.drain(..frames);
    }
}
