//! Sample-rate and channel conversion between a device and the 48 kHz mono
//! voice path.
//!
//! [`Resampler`] is a streaming windowed-sinc (Blackman window) resampler.
//! When it lowers the rate it also lowers its cutoff to 95 % of the new
//! Nyquist frequency, so tones the output cannot hold are filtered rather
//! than folded back. Kernel values come from a precomputed table, so the
//! audio thread does no trigonometry.

/// Zero crossings of the sinc kernel on each side, at the passband scale.
const HALF_TAPS: usize = 16;
/// Table points per input sample of kernel offset.
const TABLE_RES: usize = 256;

/// Streaming resampler for one mono channel.
#[derive(Debug, Clone)]
pub struct Resampler {
    from: u64,
    to: u64,
    /// Kernel half-width in input samples, rounded up.
    pad: usize,
    /// Kernel values for offsets 0..=half-width, `TABLE_RES` per sample.
    table: Vec<f32>,
    /// Pending input, starting `pad` samples before the next output.
    buf: Vec<f32>,
    /// Position of the next output sample in `buf`, in units of 1/`to`
    /// input samples (exact, so chunking never changes the result).
    pos: u64,
}

impl Resampler {
    pub fn new(from_rate: u32, to_rate: u32) -> Self {
        let from = u64::from(from_rate.max(1));
        let to = u64::from(to_rate.max(1));
        if from == to {
            return Resampler {
                from,
                to,
                pad: 0,
                table: Vec::new(),
                buf: Vec::new(),
                pos: 0,
            };
        }
        // Cutoff as a fraction of the input Nyquist frequency.
        let cutoff = 0.95 * (to as f64 / from as f64).min(1.0);
        let width = HALF_TAPS as f64 / cutoff;
        let pad = width.ceil() as usize;
        let len = (width * TABLE_RES as f64).ceil() as usize + 2;
        let table = (0..len)
            .map(|i| {
                let d = i as f64 / TABLE_RES as f64;
                if d >= width {
                    return 0.0;
                }
                let x = cutoff * d;
                let sinc = if x == 0.0 {
                    1.0
                } else {
                    (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
                };
                let t = d / width;
                let blackman = 0.42
                    + 0.5 * (std::f64::consts::PI * t).cos()
                    + 0.08 * (2.0 * std::f64::consts::PI * t).cos();
                (cutoff * sinc * blackman) as f32
            })
            .collect();
        Resampler {
            from,
            to,
            pad,
            table,
            buf: vec![0.0; pad],
            pos: pad as u64 * to,
        }
    }

    fn kernel(&self, d: f64) -> f32 {
        let x = d.abs() * TABLE_RES as f64;
        let i = x as usize;
        if i + 1 >= self.table.len() {
            return 0.0;
        }
        let f = (x - i as f64) as f32;
        self.table[i] + (self.table[i + 1] - self.table[i]) * f
    }

    /// Append the resampled form of `input` (the next samples of the
    /// stream) to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.from == self.to {
            out.extend_from_slice(input);
            return;
        }
        self.buf.extend_from_slice(input);
        let pad = self.pad;
        loop {
            let center = (self.pos / self.to) as usize;
            if center + pad >= self.buf.len() {
                break;
            }
            let frac = (self.pos % self.to) as f64 / self.to as f64;
            let mut acc = 0.0f32;
            let mut wsum = 0.0f32;
            for i in (center + 1 - pad)..=(center + pad) {
                let d = (i as f64 - center as f64) - frac;
                let w = self.kernel(d);
                acc += self.buf[i] * w;
                wsum += w;
            }
            out.push(if wsum.abs() > 1e-6 { acc / wsum } else { 0.0 });
            self.pos += self.from;
        }
        let drop = ((self.pos / self.to) as usize).saturating_sub(pad);
        if drop > 0 {
            self.buf.drain(..drop);
            self.pos -= drop as u64 * self.to;
        }
    }
}

/// Average interleaved frames of `channels` channels into mono, appended to
/// `out`.
pub fn downmix_to_mono(interleaved: &[f32], channels: usize, out: &mut Vec<f32>) {
    let channels = channels.max(1);
    if channels == 1 {
        out.extend_from_slice(interleaved);
        return;
    }
    let scale = 1.0 / channels as f32;
    out.extend(
        interleaved
            .chunks_exact(channels)
            .map(|f| f.iter().sum::<f32>() * scale),
    );
}

/// Write each mono sample to every channel of `out` (interleaved). Writes
/// `min(mono.len(), out.len() / channels)` frames and returns that count.
pub fn upmix_from_mono(mono: &[f32], channels: usize, out: &mut [f32]) -> usize {
    let channels = channels.max(1);
    let mut n = 0;
    for (frame, &s) in out.chunks_exact_mut(channels).zip(mono) {
        frame.fill(s);
        n += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn sine(rate: u32, freq: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (2.0 * PI * freq * i as f32 / rate as f32).sin())
            .collect()
    }

    fn rms(s: &[f32]) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
    }

    #[test]
    fn same_rate_is_a_copy() {
        let input = sine(48_000, 440.0, 0.5, 1000);
        let mut r = Resampler::new(48_000, 48_000);
        let mut out = Vec::new();
        r.process(&input, &mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn upsampling_44k1_keeps_a_tone_in_place() {
        let input = sine(44_100, 1000.0, 0.8, 44_100);
        let mut r = Resampler::new(44_100, 48_000);
        let mut out = Vec::new();
        r.process(&input, &mut out);
        // One second in, about one second out (less the kernel's lookahead).
        assert!(
            out.len() > 48_000 - 40 && out.len() <= 48_000,
            "{}",
            out.len()
        );
        let ideal = sine(48_000, 1000.0, 0.8, out.len());
        let err: Vec<f32> = out[100..out.len() - 100]
            .iter()
            .zip(&ideal[100..out.len() - 100])
            .map(|(a, b)| a - b)
            .collect();
        assert!(rms(&err) < 0.005, "error rms {}", rms(&err));
    }

    #[test]
    fn downsampling_filters_what_the_new_rate_cannot_hold() {
        let mut r = Resampler::new(96_000, 48_000);
        let mut out = Vec::new();
        r.process(&sine(96_000, 30_000.0, 1.0, 96_000), &mut out);
        assert!(out.len() > 47_900 && out.len() <= 48_000, "{}", out.len());
        assert!(rms(&out[200..]) < 0.01, "alias rms {}", rms(&out[200..]));

        let mut r = Resampler::new(96_000, 48_000);
        let mut out = Vec::new();
        r.process(&sine(96_000, 1000.0, 1.0, 96_000), &mut out);
        let ideal = sine(48_000, 1000.0, 1.0, out.len());
        let err: Vec<f32> = out[100..out.len() - 100]
            .iter()
            .zip(&ideal[100..out.len() - 100])
            .map(|(a, b)| a - b)
            .collect();
        assert!(rms(&err) < 0.005, "error rms {}", rms(&err));
    }

    #[test]
    fn chunked_input_gives_the_same_stream() {
        for (from, to) in [(44_100, 48_000), (48_000, 44_100), (16_000, 48_000)] {
            let input = sine(from, 700.0, 0.6, 9_000);
            let mut whole = Vec::new();
            Resampler::new(from, to).process(&input, &mut whole);
            let mut chunked = Vec::new();
            let mut r = Resampler::new(from, to);
            for c in input.chunks(37) {
                r.process(c, &mut chunked);
            }
            assert_eq!(whole.len(), chunked.len(), "{from}->{to}");
            for (a, b) in whole.iter().zip(&chunked) {
                assert!((a - b).abs() < 1e-5, "{from}->{to}");
            }
        }
    }

    #[test]
    fn channel_conversion() {
        let mut mono = Vec::new();
        downmix_to_mono(&[1.0, 0.0, 0.5, 0.5, -1.0, 1.0], 2, &mut mono);
        assert_eq!(mono, vec![0.5, 0.5, 0.0]);
        let mut mono = Vec::new();
        downmix_to_mono(&[0.25, -0.25], 1, &mut mono);
        assert_eq!(mono, vec![0.25, -0.25]);

        let mut out = [9.0f32; 7];
        assert_eq!(upmix_from_mono(&[0.1, 0.2, 0.3], 2, &mut out), 3);
        assert_eq!(out[..6], [0.1, 0.1, 0.2, 0.2, 0.3, 0.3]);
        let mut out = [0.0f32; 4];
        assert_eq!(upmix_from_mono(&[0.1, 0.2, 0.3], 2, &mut out), 2);
    }
}
