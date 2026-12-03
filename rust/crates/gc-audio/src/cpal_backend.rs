//! Real devices through `cpal` (WASAPI on Windows, CoreAudio on macOS, ALSA
//! on Linux). Streams use each device's default format; the engine converts
//! to and from 48 kHz mono. Nothing is touched until a call is made: listing
//! enumerates on demand and streams live only inside an [`crate::AudioEngine`].
//!
//! Not exercised by tests (no audio hardware on CI); the conversions it uses
//! are.

use crate::backend::{Backend, DeviceFormat, ErrorSlot, InputSink, OutputSource, StreamGuard};
use crate::device::DeviceList;
use crate::AudioError;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

/// Device samples to `f32`, replacing `out`.
pub fn samples_to_f32<T>(data: &[T], out: &mut Vec<f32>)
where
    T: SizedSample,
    f32: FromSample<T>,
{
    out.clear();
    out.extend(data.iter().map(|&s| f32::from_sample_(s)));
}

/// `f32` to device samples (clamped to -1..=1 first).
pub fn f32_to_samples<T>(src: &[f32], out: &mut [T])
where
    T: SizedSample + FromSample<f32>,
{
    for (o, &s) in out.iter_mut().zip(src) {
        *o = T::from_sample_(s.clamp(-1.0, 1.0));
    }
}

pub struct CpalBackend {
    host: cpal::Host,
}

impl CpalBackend {
    pub fn new() -> Self {
        CpalBackend {
            host: cpal::default_host(),
        }
    }
}

impl Default for CpalBackend {
    fn default() -> Self {
        Self::new()
    }
}

fn dev_err(e: impl std::fmt::Display) -> AudioError {
    AudioError::Device(e.to_string())
}

/// Names of the system's devices, for a settings screen. Enumerates on
/// each call; nothing stays open.
pub fn list_devices() -> Result<DeviceList, AudioError> {
    CpalBackend::new().devices()
}

fn names<I: Iterator<Item = cpal::Device>>(devices: I) -> Vec<String> {
    let mut v: Vec<String> = devices.map(|d| d.to_string()).collect();
    v.dedup();
    v
}

impl CpalBackend {
    fn find(&self, name: &str, input: bool) -> Result<cpal::Device, AudioError> {
        let listed = if input {
            self.host
                .input_devices()
                .map_err(dev_err)?
                .find(|d| d.to_string() == name)
        } else {
            self.host
                .output_devices()
                .map_err(dev_err)?
                .find(|d| d.to_string() == name)
        };
        let default = || {
            if input {
                self.host.default_input_device()
            } else {
                self.host.default_output_device()
            }
        };
        listed
            .or_else(|| default().filter(|d| d.to_string() == name))
            .ok_or_else(|| AudioError::Device(format!("{name} is not available")))
    }
}

fn format_of(config: &cpal::StreamConfig) -> DeviceFormat {
    DeviceFormat {
        sample_rate: config.sample_rate,
        channels: config.channels,
    }
}

fn build_input<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut sink: InputSink,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let errors = sink.error_slot();
    let mut buf = Vec::new();
    device.build_input_stream::<T, _, _>(
        config,
        move |data: &[T], _| {
            samples_to_f32(data, &mut buf);
            sink.push(&buf);
        },
        move |e| errors.set(e.to_string()),
        None,
    )
}

fn build_output<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut source: OutputSource,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32>,
{
    let errors: ErrorSlot = source.error_slot();
    let mut buf = Vec::new();
    device.build_output_stream::<T, _, _>(
        config,
        move |data: &mut [T], _| {
            buf.resize(data.len(), 0.0);
            source.fill(&mut buf);
            f32_to_samples(&buf, data);
        },
        move |e| errors.set(e.to_string()),
        None,
    )
}

fn unsupported(f: SampleFormat) -> AudioError {
    AudioError::Device(format!("unsupported sample format {f}"))
}

impl Backend for CpalBackend {
    fn devices(&self) -> Result<DeviceList, AudioError> {
        Ok(DeviceList {
            inputs: names(self.host.input_devices().map_err(dev_err)?),
            outputs: names(self.host.output_devices().map_err(dev_err)?),
            default_input: self.host.default_input_device().map(|d| d.to_string()),
            default_output: self.host.default_output_device().map(|d| d.to_string()),
        })
    }

    fn open_input(&self, name: &str, mut sink: InputSink) -> Result<StreamGuard, AudioError> {
        let device = self.find(name, true)?;
        let supported = device.default_input_config().map_err(dev_err)?;
        let config = supported.config();
        sink.set_format(format_of(&config));
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build_input::<f32>(&device, config, sink),
            SampleFormat::F64 => build_input::<f64>(&device, config, sink),
            SampleFormat::I16 => build_input::<i16>(&device, config, sink),
            SampleFormat::I32 => build_input::<i32>(&device, config, sink),
            SampleFormat::I8 => build_input::<i8>(&device, config, sink),
            SampleFormat::U16 => build_input::<u16>(&device, config, sink),
            SampleFormat::U32 => build_input::<u32>(&device, config, sink),
            SampleFormat::U8 => build_input::<u8>(&device, config, sink),
            other => return Err(unsupported(other)),
        }
        .map_err(dev_err)?;
        stream.play().map_err(dev_err)?;
        Ok(Box::new(stream))
    }

    fn open_output(&self, name: &str, mut source: OutputSource) -> Result<StreamGuard, AudioError> {
        let device = self.find(name, false)?;
        let supported = device.default_output_config().map_err(dev_err)?;
        let config = supported.config();
        source.set_format(format_of(&config));
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build_output::<f32>(&device, config, source),
            SampleFormat::F64 => build_output::<f64>(&device, config, source),
            SampleFormat::I16 => build_output::<i16>(&device, config, source),
            SampleFormat::I32 => build_output::<i32>(&device, config, source),
            SampleFormat::I8 => build_output::<i8>(&device, config, source),
            SampleFormat::U16 => build_output::<u16>(&device, config, source),
            SampleFormat::U32 => build_output::<u32>(&device, config, source),
            SampleFormat::U8 => build_output::<u8>(&device, config, source),
            other => return Err(unsupported(other)),
        }
        .map_err(dev_err)?;
        stream.play().map_err(dev_err)?;
        Ok(Box::new(stream))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_device_samples_convert_to_float_and_back() {
        let mut f = Vec::new();
        samples_to_f32(&[0i16, i16::MAX, i16::MIN, 16384], &mut f);
        assert_eq!(f.len(), 4);
        assert!(f[0].abs() < 1e-6 && (f[1] - 1.0).abs() < 1e-3 && (f[2] + 1.0).abs() < 1e-6);
        assert!((f[3] - 0.5).abs() < 1e-3);

        samples_to_f32(&[32768u16, 0, 65535], &mut f);
        assert_eq!(f.len(), 3);
        assert!(f[0].abs() < 1e-6 && (f[1] + 1.0).abs() < 1e-6 && (f[2] - 1.0).abs() < 1e-3);

        let mut i = [0i16; 4];
        f32_to_samples(&[0.0, 0.5, -1.0, 3.0], &mut i);
        assert_eq!(i[0], 0);
        assert!((i[1] - 16384).abs() <= 1);
        assert_eq!(i[2], i16::MIN);
        assert_eq!(i[3], i16::MAX, "out-of-range input is clamped");

        let mut u = [0u8; 2];
        f32_to_samples(&[0.0, -1.0], &mut u);
        assert_eq!(u, [128, 0]);

        let mut x = [9.0f32; 2];
        f32_to_samples(&[0.25, -0.25], &mut x);
        assert_eq!(x, [0.25, -0.25]);
    }
}
