//! Input level on the Electron renderer's scale.
//!
//! The renderer (`functions/groupVoiceRtc.js`) reads an `AnalyserNode` with
//! `getByteTimeDomainData` and computes `rmsFromTimeDomain`:
//! `sqrt(mean(((b - 128) / 128)^2))` over the bytes. Web Audio fills those
//! bytes from the float signal `x` (nominally -1..1) as
//! `b = clamp(floor(128 * (x + 1)), 0, 255)`, so `(b - 128) / 128` is `x`
//! quantised to 1/128 steps and clipped to -1..0.9921875. The level is
//! therefore the RMS of the float signal, measured after that same
//! quantisation. [`level_from_f32`] applies exactly this mapping to our
//! 48 kHz float frames, so a VAD (voice activity detection) sensitivity
//! such as the renderer default 0.12 means the same loudness here.
//!
//! Differences (inferred, not measured on hardware): the renderer analyses
//! the last 512 samples (about 10.7 ms at 48 kHz) of a signal that went
//! through the browser's echo cancellation and noise suppression; we
//! measure one 20 ms frame of the raw device signal (after the optional
//! input gain). For steady sounds the numbers agree.

/// Port of the renderer's `rmsFromTimeDomain` over analyser bytes.
pub fn rms_from_time_domain(buf: &[u8]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum: f64 = buf
        .iter()
        .map(|&b| {
            let v = (f64::from(b) - 128.0) / 128.0;
            v * v
        })
        .sum();
    (sum / buf.len() as f64).sqrt() as f32
}

/// Web Audio's float-to-byte step for `getByteTimeDomainData`.
pub fn analyser_byte(x: f32) -> u8 {
    let b = (128.0 * (f64::from(x) + 1.0)).floor();
    if b.is_nan() {
        128
    } else {
        b.clamp(0.0, 255.0) as u8
    }
}

/// Level of float samples on the renderer's scale (see the module docs).
pub fn level_from_f32(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples
        .iter()
        .map(|&x| {
            let v = (f64::from(analyser_byte(x)) - 128.0) / 128.0;
            v * v
        })
        .sum();
    (sum / samples.len() as f64).sqrt() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The renderer formula, written out from `groupVoiceRtc.js`.
    fn js_rms(buf: &[u8]) -> f64 {
        if buf.is_empty() {
            return 0.0;
        }
        let mut sum = 0.0f64;
        for &b in buf {
            let v = (b as f64 - 128.0) / 128.0;
            sum += v * v;
        }
        (sum / buf.len() as f64).sqrt()
    }

    #[test]
    fn rms_port_matches_the_renderer_formula() {
        let bufs: [&[u8]; 4] = [&[], &[128; 512], &[0, 255, 128, 64], &[200; 7]];
        for b in bufs {
            assert!(
                (rms_from_time_domain(b) as f64 - js_rms(b)).abs() < 1e-6,
                "{b:?}"
            );
        }
    }

    #[test]
    fn analyser_byte_follows_web_audio() {
        assert_eq!(analyser_byte(0.0), 128);
        assert_eq!(analyser_byte(-1.0), 0);
        assert_eq!(analyser_byte(-2.0), 0);
        assert_eq!(analyser_byte(1.0), 255);
        assert_eq!(analyser_byte(0.5), 192);
        assert_eq!(analyser_byte(-0.5), 64);
    }

    #[test]
    fn float_level_is_the_renderer_level_of_the_same_signal() {
        // A full-scale sine has RMS 1/sqrt(2); a 0.25 sine 0.177; the renderer
        // reads both through bytes, so compare against the byte path.
        for amp in [0.05f32, 0.12, 0.25, std::f32::consts::FRAC_1_SQRT_2, 1.0] {
            let s: Vec<f32> = (0..960)
                .map(|i| amp * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin())
                .collect();
            let bytes: Vec<u8> = s.iter().map(|&x| analyser_byte(x)).collect();
            let ours = level_from_f32(&s);
            assert!((ours as f64 - js_rms(&bytes)).abs() < 1e-6, "amp {amp}");
            let ideal = amp / std::f32::consts::SQRT_2;
            assert!((ours - ideal).abs() < 0.01, "amp {amp}: {ours} vs {ideal}");
        }
        assert_eq!(level_from_f32(&[]), 0.0);
    }
}
