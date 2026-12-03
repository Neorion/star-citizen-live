//! Microphone side at 48 kHz mono: gain, 20 ms framing, level, Opus encode.

use crate::codec::{self, MAX_PACKET};
use crate::level::level_from_f32;
use crate::AudioError;
use gc_voice::api::{OpusPacket, FRAME_SAMPLES};

/// Encoded packets kept when nobody takes them (one second).
pub const MAX_QUEUED_PACKETS: usize = 50;

pub struct Capture {
    encoder: opus::Encoder,
    gain: f32,
    pending: Vec<f32>,
    packets: Vec<OpusPacket>,
    level: f32,
}

impl Capture {
    pub fn new(bitrate: i32) -> Result<Self, AudioError> {
        Ok(Capture {
            encoder: codec::new_encoder(bitrate)?,
            gain: 1.0,
            pending: Vec::with_capacity(FRAME_SAMPLES * 2),
            packets: Vec::new(),
            level: 0.0,
        })
    }

    /// Linear input gain, clamped to 0..=4 (non-finite means 1).
    pub fn set_gain(&mut self, gain: f32) {
        self.gain = if gain.is_finite() {
            gain.clamp(0.0, 4.0)
        } else {
            1.0
        };
    }

    /// Feed 48 kHz mono samples; every full 20 ms frame is gained, measured
    /// and encoded.
    pub fn push(&mut self, mono: &[f32]) {
        self.pending.extend_from_slice(mono);
        let mut start = 0;
        while self.pending.len() - start >= FRAME_SAMPLES {
            let frame = &mut self.pending[start..start + FRAME_SAMPLES];
            if self.gain != 1.0 {
                for s in frame.iter_mut() {
                    *s = (*s * self.gain).clamp(-1.0, 1.0);
                }
            }
            self.level = level_from_f32(frame);
            let mut buf = [0u8; MAX_PACKET];
            if let Ok(n) = self.encoder.encode_float(frame, &mut buf) {
                if self.packets.len() >= MAX_QUEUED_PACKETS {
                    self.packets.remove(0);
                }
                self.packets.push(OpusPacket {
                    data: buf[..n].to_vec(),
                });
            }
            start += FRAME_SAMPLES;
        }
        self.pending.drain(..start);
    }

    /// Encoded frames since the last call, oldest first.
    pub fn take(&mut self) -> Vec<OpusPacket> {
        std::mem::take(&mut self.packets)
    }

    /// Level of the latest frame on the renderer scale.
    pub fn level(&self) -> f32 {
        self.level
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn sine(amp: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (2.0 * PI * 440.0 * i as f32 / 48_000.0).sin())
            .collect()
    }

    #[test]
    fn frames_every_960_samples_and_keeps_the_rest() {
        let mut c = Capture::new(codec::DEFAULT_BITRATE).unwrap();
        c.push(&sine(0.3, FRAME_SAMPLES * 3 + 100));
        let p = c.take();
        assert_eq!(p.len(), 3);
        assert!(p
            .iter()
            .all(|p| !p.data.is_empty() && p.data.len() <= MAX_PACKET));
        assert!(c.take().is_empty());
        c.push(&sine(0.3, FRAME_SAMPLES - 100));
        assert_eq!(c.take().len(), 1);
    }

    #[test]
    fn level_is_the_latest_frame_after_gain() {
        let mut c = Capture::new(codec::DEFAULT_BITRATE).unwrap();
        let s = sine(0.2, FRAME_SAMPLES);
        c.push(&s);
        assert!((c.level() - level_from_f32(&s)).abs() < 1e-6);
        assert!((c.level() - 0.2 / std::f32::consts::SQRT_2).abs() < 0.01);
        c.set_gain(2.0);
        c.push(&s);
        assert!((c.level() - 0.4 / std::f32::consts::SQRT_2).abs() < 0.01);
        c.set_gain(0.0);
        c.push(&s);
        assert_eq!(c.level(), 0.0);
        c.set_gain(f32::NAN);
        c.push(&s);
        assert!((c.level() - 0.2 / std::f32::consts::SQRT_2).abs() < 0.01);
    }

    #[test]
    fn untaken_packets_are_capped() {
        let mut c = Capture::new(codec::DEFAULT_BITRATE).unwrap();
        c.push(&sine(0.1, FRAME_SAMPLES * (MAX_QUEUED_PACKETS + 20)));
        assert_eq!(c.take().len(), MAX_QUEUED_PACKETS);
    }
}
