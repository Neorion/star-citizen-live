//! Short alert sounds for the Cockpit alerts: a few synthesized beeps,
//! played once on the default output device and then closed.
//!
//! [`render`] builds the samples (pure, tested). [`play`] opens the default
//! output in a short-lived thread, plays them and lets the device go, so
//! nothing stays open between alerts. A sound that is already playing makes
//! a new one wait its turn rather than pile up (at most one more queued).
//!
//! Sounds are made here from sine tones, not copied from anywhere.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// How urgent the sound is. The app maps its alert severities onto these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// One soft beep.
    Notice,
    /// Two beeps.
    Warning,
    /// Three quick falling beeps, louder.
    Danger,
}

/// (frequency in hertz, length in milliseconds, gap after in milliseconds)
fn pattern(tone: Tone) -> &'static [(f32, u32, u32)] {
    match tone {
        Tone::Notice => &[(660.0, 160, 0)],
        Tone::Warning => &[(880.0, 120, 70), (880.0, 120, 0)],
        Tone::Danger => &[(1175.0, 90, 40), (988.0, 90, 40), (784.0, 140, 0)],
    }
}

fn loudness(tone: Tone) -> f32 {
    match tone {
        Tone::Notice => 0.18,
        Tone::Warning => 0.24,
        Tone::Danger => 0.32,
    }
}

/// The mono samples for `tone` at `sample_rate`, scaled by `volume` (0 to 1).
/// Each beep fades in and out over 6 ms so it does not click.
pub fn render(tone: Tone, sample_rate: u32, volume: f32) -> Vec<f32> {
    let rate = sample_rate.max(8000) as f32;
    let amp = loudness(tone) * volume.clamp(0.0, 1.0);
    let fade = (rate * 0.006) as usize;
    let mut out = Vec::new();
    for &(freq, len_ms, gap_ms) in pattern(tone) {
        let n = (rate * len_ms as f32 / 1000.0) as usize;
        for i in 0..n {
            let edge = i.min(n - 1 - i);
            let env = if edge < fade {
                edge as f32 / fade as f32
            } else {
                1.0
            };
            let t = i as f32 / rate;
            out.push(amp * env * (std::f32::consts::TAU * freq * t).sin());
        }
        out.extend(std::iter::repeat_n(
            0.0,
            (rate * gap_ms as f32 / 1000.0) as usize,
        ));
    }
    out
}

static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// Play `tone` once on the default output device without blocking the
/// caller. Does nothing if two sounds are already playing or waiting, or if
/// there is no output device. Errors are dropped: an alert sound is a
/// courtesy, and the on-screen alert shows either way.
pub fn play(tone: Tone, volume: f32) {
    if IN_FLIGHT.fetch_add(1, Ordering::SeqCst) >= 2 {
        IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("gc-chime".into())
        .spawn(move || {
            static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
            let _ = play_now(tone, volume);
            IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
        });
    if spawned.is_err() {
        IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

fn play_now(tone: Tone, volume: f32) -> Result<(), String> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or("no output device")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let config = supported.config();
    let samples = Arc::new(render(tone, config.sample_rate, volume));
    let secs = samples.len() as f32 / config.sample_rate.max(1) as f32;
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, &config, samples),
        SampleFormat::I16 => build::<i16>(&device, &config, samples),
        SampleFormat::U16 => build::<u16>(&device, &config, samples),
        SampleFormat::I32 => build::<i32>(&device, &config, samples),
        SampleFormat::F64 => build::<f64>(&device, &config, samples),
        other => return Err(format!("sample format {other:?} not supported")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    std::thread::sleep(Duration::from_secs_f32(secs) + Duration::from_millis(120));
    Ok(())
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: Arc<Vec<f32>>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels.max(1) as usize;
    let mut pos = 0usize;
    device
        .build_output_stream::<T, _, _>(
            *config,
            move |data: &mut [T], _| {
                for frame in data.chunks_mut(channels) {
                    let s = samples.get(pos).copied().unwrap_or(0.0);
                    pos += 1;
                    for o in frame {
                        *o = T::from_sample_(s);
                    }
                }
            },
            |_| {},
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_get_longer_and_louder_with_urgency() {
        let n = render(Tone::Notice, 48_000, 1.0);
        let w = render(Tone::Warning, 48_000, 1.0);
        let d = render(Tone::Danger, 48_000, 1.0);
        let peak = |v: &[f32]| v.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(!n.is_empty() && w.len() > n.len() && d.len() > n.len());
        assert!(peak(&n) < peak(&w) && peak(&w) < peak(&d));
        assert!(peak(&d) <= 0.33, "never loud enough to clip");
        // About 160 ms at 48 kHz.
        assert!((7000..8500).contains(&n.len()));
    }

    #[test]
    fn beeps_fade_in_and_out_and_volume_scales() {
        let s = render(Tone::Warning, 48_000, 1.0);
        assert!(s[0].abs() < 1e-3 && s[s.len() - 1].abs() < 1e-3);
        assert!(render(Tone::Danger, 48_000, 0.0).iter().all(|v| *v == 0.0));
        let half = render(Tone::Notice, 48_000, 0.5);
        let full = render(Tone::Notice, 48_000, 1.0);
        assert!((half[2000] * 2.0 - full[2000]).abs() < 1e-5);
    }
}
