//! A device backend with no hardware, for tests (here and in crates that
//! drive an [`crate::AudioEngine`]). Push synthetic PCM with
//! [`FakeBackend::capture`]; collect what would be played with
//! [`FakeBackend::render`].

use crate::backend::{Backend, DeviceFormat, InputSink, OutputSource, StreamGuard};
use crate::device::DeviceList;
use crate::AudioError;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Open {
    input: Option<(String, InputSink)>,
    output: Option<(String, OutputSource)>,
}

/// A fake device list plus the streams the engine opened on it.
#[derive(Clone)]
pub struct FakeBackend {
    list: DeviceList,
    input_format: DeviceFormat,
    output_format: DeviceFormat,
    /// Device names whose open fails.
    broken: Vec<String>,
    open: Arc<Mutex<Open>>,
}

struct Guard {
    open: Arc<Mutex<Open>>,
    input: bool,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Ok(mut o) = self.open.lock() {
            if self.input {
                o.input = None;
            } else {
                o.output = None;
            }
        }
    }
}

impl FakeBackend {
    pub fn new(list: DeviceList) -> Self {
        FakeBackend {
            list,
            input_format: DeviceFormat::VOICE,
            output_format: DeviceFormat::VOICE,
            broken: Vec::new(),
            open: Arc::new(Mutex::new(Open::default())),
        }
    }

    /// One input and one output, both the default, 48 kHz mono.
    pub fn simple() -> Self {
        Self::new(DeviceList {
            inputs: vec!["Fake Mic".into()],
            outputs: vec!["Fake Speakers".into()],
            default_input: Some("Fake Mic".into()),
            default_output: Some("Fake Speakers".into()),
        })
    }

    pub fn with_formats(mut self, input: DeviceFormat, output: DeviceFormat) -> Self {
        self.input_format = input;
        self.output_format = output;
        self
    }

    /// Opening this device name fails.
    pub fn with_broken(mut self, name: &str) -> Self {
        self.broken.push(name.to_string());
        self
    }

    /// Feed interleaved samples in the input format, as the device callback
    /// would. Returns false when no input stream is open.
    pub fn capture(&self, interleaved: &[f32]) -> bool {
        let mut o = self.open.lock().unwrap();
        match o.input.as_mut() {
            Some((_, sink)) => {
                sink.push(interleaved);
                true
            }
            None => false,
        }
    }

    /// Pull `frames` device frames (interleaved in the output format), as
    /// the device callback would. `None` when no output stream is open.
    pub fn render(&self, frames: usize) -> Option<Vec<f32>> {
        let mut o = self.open.lock().unwrap();
        let (_, source) = o.output.as_mut()?;
        let mut out = vec![0.0; frames * usize::from(self.output_format.channels)];
        source.fill(&mut out);
        Some(out)
    }

    /// Names of the open input and output devices.
    pub fn open_devices(&self) -> (Option<String>, Option<String>) {
        let o = self.open.lock().unwrap();
        (
            o.input.as_ref().map(|(n, _)| n.clone()),
            o.output.as_ref().map(|(n, _)| n.clone()),
        )
    }
}

impl Backend for FakeBackend {
    fn devices(&self) -> Result<DeviceList, AudioError> {
        Ok(self.list.clone())
    }

    fn open_input(&self, name: &str, mut sink: InputSink) -> Result<StreamGuard, AudioError> {
        if self.broken.iter().any(|b| b == name) || !self.list.inputs.iter().any(|n| n == name) {
            return Err(AudioError::Device(format!("cannot open {name}")));
        }
        sink.set_format(self.input_format);
        self.open.lock().unwrap().input = Some((name.to_string(), sink));
        Ok(Box::new(Guard {
            open: self.open.clone(),
            input: true,
        }))
    }

    fn open_output(&self, name: &str, mut source: OutputSource) -> Result<StreamGuard, AudioError> {
        if self.broken.iter().any(|b| b == name) || !self.list.outputs.iter().any(|n| n == name) {
            return Err(AudioError::Device(format!("cannot open {name}")));
        }
        source.set_format(self.output_format);
        self.open.lock().unwrap().output = Some((name.to_string(), source));
        Ok(Box::new(Guard {
            open: self.open.clone(),
            input: false,
        }))
    }
}
