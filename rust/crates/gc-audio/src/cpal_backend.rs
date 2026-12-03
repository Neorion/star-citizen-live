//! Real devices through `cpal`. Placeholder until the engine is in place.

use crate::backend::{Backend, InputSink, OutputSource, StreamGuard};
use crate::device::DeviceList;
use crate::AudioError;

pub struct CpalBackend;

impl CpalBackend {
    pub fn new() -> Self {
        CpalBackend
    }
}

impl Default for CpalBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend for CpalBackend {
    fn devices(&self) -> Result<DeviceList, AudioError> {
        Err(AudioError::NoDevice)
    }
    fn open_input(&self, _name: &str, _sink: InputSink) -> Result<StreamGuard, AudioError> {
        Err(AudioError::NoDevice)
    }
    fn open_output(&self, _name: &str, _source: OutputSource) -> Result<StreamGuard, AudioError> {
        Err(AudioError::NoDevice)
    }
}
