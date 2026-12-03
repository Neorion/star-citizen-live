//! [`AudioEngine`]: the [`AudioIo`] the voice session uses.

use crate::backend::{Backend, InputSink, OutputSource, Shared, StreamGuard};
use crate::capture::Capture;
use crate::codec::DEFAULT_BITRATE;
use crate::device::candidates;
use crate::mixer::{Mixer, DEFAULT_SPEAKING_THRESHOLD};
use crate::AudioError;
use gc_voice::api::{AudioIo, OpusPacket, RemotePacket};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// How to start audio.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioConfig {
    /// Microphone by name; `None` or a name that is gone uses the default.
    pub input_device: Option<String>,
    /// Speakers by name; `None` or a name that is gone uses the default.
    pub output_device: Option<String>,
    /// Linear microphone gain, 0..=4.
    pub input_gain: f32,
    /// Opus bitrate in bit/s.
    pub bitrate: i32,
    /// Decoded level (renderer scale) that marks a peer as speaking.
    pub speaking_threshold: f32,
}

impl Default for AudioConfig {
    fn default() -> Self {
        AudioConfig {
            input_device: None,
            output_device: None,
            input_gain: 1.0,
            bitrate: DEFAULT_BITRATE,
            speaking_threshold: DEFAULT_SPEAKING_THRESHOLD,
        }
    }
}

/// Running audio: open device streams plus the codec and mix state. Built
/// by [`AudioEngine::start`]; [`AudioIo::stop`] closes the streams (ending
/// their audio threads) and frees the codec state. After `stop` every call
/// is a cheap no-op.
pub struct AudioEngine {
    shared: Option<Arc<Shared>>,
    input: Option<StreamGuard>,
    output: Option<StreamGuard>,
    input_device: Option<String>,
    output_device: Option<String>,
}

impl AudioEngine {
    /// Open the configured (or default) devices on the system audio host.
    pub fn start(config: &AudioConfig) -> Result<Self, AudioError> {
        Self::start_with(&crate::cpal_backend::CpalBackend::new(), config)
    }

    /// Open devices from any backend (tests use [`crate::fake::FakeBackend`]).
    /// A missing or failing device falls back to the default, then to the
    /// first listed one. Starts listen-only (or send-only) when only one
    /// side opens; fails only when neither does.
    pub fn start_with(backend: &dyn Backend, config: &AudioConfig) -> Result<Self, AudioError> {
        Self::open(backend, config, true)
    }

    /// Open only the microphone (the settings' microphone test): the level
    /// and encoded frames work, nothing plays. Fails when no microphone
    /// opens.
    pub fn start_input_only(config: &AudioConfig) -> Result<Self, AudioError> {
        Self::start_input_only_with(&crate::cpal_backend::CpalBackend::new(), config)
    }

    /// [`AudioEngine::start_input_only`] on any backend.
    pub fn start_input_only_with(
        backend: &dyn Backend,
        config: &AudioConfig,
    ) -> Result<Self, AudioError> {
        let e = Self::open(backend, config, false)?;
        if e.input.is_none() {
            return Err(AudioError::NoDevice);
        }
        Ok(e)
    }

    fn open(
        backend: &dyn Backend,
        config: &AudioConfig,
        speakers: bool,
    ) -> Result<Self, AudioError> {
        let list = backend.devices()?;
        let mut capture = Capture::new(config.bitrate)?;
        capture.set_gain(config.input_gain);
        let shared = Arc::new(Shared {
            capture: Mutex::new(capture),
            mixer: Mutex::new(Mixer::new(config.speaking_threshold)),
            level: AtomicU32::new(0.0f32.to_bits()),
            last_error: Mutex::new(None),
        });
        let mut errors = Vec::new();

        let mut input = None;
        for name in candidates(
            config.input_device.as_deref(),
            &list.inputs,
            list.default_input.as_deref(),
        ) {
            match backend.open_input(&name, InputSink::new(shared.clone())) {
                Ok(g) => {
                    input = Some((g, name));
                    break;
                }
                Err(e) => errors.push(e.to_string()),
            }
        }
        let mut output = None;
        let outputs: &[String] = if speakers { &list.outputs } else { &[] };
        for name in candidates(
            config.output_device.as_deref(),
            outputs,
            list.default_output.as_deref().filter(|_| speakers),
        ) {
            match backend.open_output(&name, OutputSource::new(shared.clone())) {
                Ok(g) => {
                    output = Some((g, name));
                    break;
                }
                Err(e) => errors.push(e.to_string()),
            }
        }
        if input.is_none() && output.is_none() {
            return Err(AudioError::NoDevice);
        }
        if let Some(e) = errors.pop() {
            shared.set_error(e);
        }
        let (input, input_device) = input.map_or((None, None), |(g, n)| (Some(g), Some(n)));
        let (output, output_device) = output.map_or((None, None), |(g, n)| (Some(g), Some(n)));
        Ok(AudioEngine {
            shared: Some(shared),
            input,
            output,
            input_device,
            output_device,
        })
    }

    pub fn is_running(&self) -> bool {
        self.shared.is_some()
    }

    /// The microphone actually opened, if any.
    pub fn input_device(&self) -> Option<&str> {
        self.input_device.as_deref()
    }

    /// The speakers actually opened, if any.
    pub fn output_device(&self) -> Option<&str> {
        self.output_device.as_deref()
    }

    /// Change the microphone gain while running.
    pub fn set_input_gain(&self, gain: f32) {
        if let Some(s) = &self.shared {
            if let Ok(mut c) = s.capture.lock() {
                c.set_gain(gain);
            }
        }
    }

    /// The latest stream error a device reported (for example unplugged).
    pub fn last_error(&self) -> Option<String> {
        self.shared
            .as_ref()
            .and_then(|s| s.last_error.lock().ok().and_then(|g| g.clone()))
    }

    #[cfg(test)]
    fn shared_refs(&self) -> usize {
        self.shared.as_ref().map_or(0, Arc::strong_count)
    }
}

impl AudioIo for AudioEngine {
    fn take_encoded(&mut self) -> Vec<OpusPacket> {
        match (&self.shared, &self.input) {
            (Some(s), Some(_)) => s.capture.lock().map(|mut c| c.take()).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn input_level(&self) -> f32 {
        match (&self.shared, &self.input) {
            (Some(s), Some(_)) => f32::from_bits(s.level.load(Ordering::Relaxed)),
            _ => 0.0,
        }
    }

    fn play(&mut self, packet: RemotePacket) {
        if let (Some(s), Some(_)) = (&self.shared, &self.output) {
            if let Ok(mut m) = s.mixer.lock() {
                m.push(packet);
            }
        }
    }

    fn set_peer_volume(&mut self, webrtc_peer_id: &str, volume: f32) {
        if let Some(s) = &self.shared {
            if let Ok(mut m) = s.mixer.lock() {
                m.set_volume(webrtc_peer_id, volume);
            }
        }
    }

    fn set_deafened(&mut self, on: bool) {
        if let Some(s) = &self.shared {
            if let Ok(mut m) = s.mixer.lock() {
                m.set_deafened(on);
            }
        }
    }

    fn remove_peer(&mut self, webrtc_peer_id: &str) {
        if let Some(s) = &self.shared {
            if let Ok(mut m) = s.mixer.lock() {
                m.remove_peer(webrtc_peer_id);
            }
        }
    }

    fn speaking_peers(&self) -> Vec<String> {
        self.shared
            .as_ref()
            .and_then(|s| s.mixer.lock().ok().map(|m| m.speaking_peers()))
            .unwrap_or_default()
    }

    fn stop(&mut self) {
        // Streams first: their callbacks hold the shared state.
        self.input = None;
        self.output = None;
        self.shared = None;
        self.input_device = None;
        self.output_device = None;
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::DeviceFormat;
    use crate::device::DeviceList;
    use crate::fake::FakeBackend;
    use crate::mixer::tests::{rms, sine};
    use gc_voice::api::FRAME_SAMPLES;

    fn list(inputs: &[&str], outputs: &[&str], di: Option<&str>, dout: Option<&str>) -> DeviceList {
        DeviceList {
            inputs: inputs.iter().map(|s| s.to_string()).collect(),
            outputs: outputs.iter().map(|s| s.to_string()).collect(),
            default_input: di.map(str::to_string),
            default_output: dout.map(str::to_string),
        }
    }

    fn interleave(mono: &[f32], channels: usize) -> Vec<f32> {
        mono.iter()
            .flat_map(|&s| std::iter::repeat_n(s, channels))
            .collect()
    }

    #[test]
    fn sine_through_two_engines_at_device_rates() {
        // Sender: a 44.1 kHz stereo mic. Receiver: 48 kHz stereo speakers.
        let mic = FakeBackend::simple().with_formats(
            DeviceFormat {
                sample_rate: 44_100,
                channels: 2,
            },
            DeviceFormat::VOICE,
        );
        let spk = FakeBackend::simple().with_formats(
            DeviceFormat::VOICE,
            DeviceFormat {
                sample_rate: 48_000,
                channels: 2,
            },
        );
        let mut tx = AudioEngine::start_with(&mic, &AudioConfig::default()).unwrap();
        let mut rx = AudioEngine::start_with(&spk, &AudioConfig::default()).unwrap();
        let tone_441: Vec<f32> = (0..44_100)
            .map(|i| 0.3 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 44_100.0).sin())
            .collect();
        let mut out = Vec::new();
        let mut seq = 0u16;
        // 10 ms device callbacks: 441 frames in, 480 frames out.
        for chunk in tone_441.chunks(441) {
            assert!(mic.capture(&interleave(chunk, 2)));
            for p in tx.take_encoded() {
                rx.play(RemotePacket {
                    from_peer_id: "gv-a".into(),
                    seq,
                    packet: p,
                });
                seq = seq.wrapping_add(1);
            }
            out.extend(spk.render(480).unwrap());
        }
        assert!(seq >= 48, "{seq} packets");
        assert!((tx.input_level() - 0.3 / std::f32::consts::SQRT_2).abs() < 0.02);
        // Left channel, after start-up.
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        let got = rms(&left[48_000 / 4..48_000 * 9 / 10]);
        assert!(
            (got / (0.3 / std::f32::consts::SQRT_2) - 1.0).abs() < 0.2,
            "{got}"
        );
        assert_eq!(rx.speaking_peers(), vec!["gv-a".to_string()]);
    }

    #[test]
    fn input_gain_scales_the_level() {
        let fake = FakeBackend::simple();
        let cfg = AudioConfig {
            input_gain: 2.0,
            ..AudioConfig::default()
        };
        let e = AudioEngine::start_with(&fake, &cfg).unwrap();
        fake.capture(&sine(440.0, 0.1, FRAME_SAMPLES));
        assert!((e.input_level() - 0.2 / std::f32::consts::SQRT_2).abs() < 0.01);
        e.set_input_gain(1.0);
        fake.capture(&sine(440.0, 0.1, FRAME_SAMPLES));
        assert!((e.input_level() - 0.1 / std::f32::consts::SQRT_2).abs() < 0.01);
    }

    #[test]
    fn deafen_and_volume_reach_the_output() {
        let tx_fake = FakeBackend::simple();
        let rx_fake = FakeBackend::simple();
        let mut tx = AudioEngine::start_with(&tx_fake, &AudioConfig::default()).unwrap();
        let mut rx = AudioEngine::start_with(&rx_fake, &AudioConfig::default()).unwrap();
        let tone = sine(440.0, 0.3, FRAME_SAMPLES * 60);
        let mut seq = 0u16;
        let mut tick = |rx: &mut AudioEngine, i: usize| {
            tx_fake.capture(&tone[i * FRAME_SAMPLES..(i + 1) * FRAME_SAMPLES]);
            for p in tx.take_encoded() {
                rx.play(RemotePacket {
                    from_peer_id: "gv-a".into(),
                    seq,
                    packet: p,
                });
                seq += 1;
            }
            rx_fake.render(FRAME_SAMPLES).unwrap()
        };
        let mut loud = Vec::new();
        for i in 0..20 {
            loud.extend(tick(&mut rx, i));
        }
        rx.set_peer_volume("gv-a", 0.5);
        let mut half = Vec::new();
        for i in 20..40 {
            half.extend(tick(&mut rx, i));
        }
        rx.set_deafened(true);
        let mut deaf = Vec::new();
        for i in 40..60 {
            deaf.extend(tick(&mut rx, i));
        }
        let l = rms(&loud[FRAME_SAMPLES * 8..]);
        let h = rms(&half[FRAME_SAMPLES * 4..]);
        assert!((h / l - 0.5).abs() < 0.06, "{h} {l}");
        assert!(deaf[FRAME_SAMPLES * 2..].iter().all(|&s| s == 0.0));
        assert_eq!(rx.speaking_peers(), vec!["gv-a".to_string()]);
        rx.remove_peer("gv-a");
        assert!(rx.speaking_peers().is_empty());
    }

    #[test]
    fn stop_closes_streams_and_frees_state() {
        let fake = FakeBackend::simple();
        let mut e = AudioEngine::start_with(&fake, &AudioConfig::default()).unwrap();
        assert!(e.is_running());
        assert_eq!(
            fake.open_devices(),
            (Some("Fake Mic".into()), Some("Fake Speakers".into()))
        );
        // Engine plus one reference held by each stream callback.
        assert_eq!(e.shared_refs(), 3);
        fake.capture(&sine(440.0, 0.3, FRAME_SAMPLES * 2));
        e.stop();
        assert!(!e.is_running());
        assert_eq!(fake.open_devices(), (None, None));
        assert!(!fake.capture(&sine(440.0, 0.3, FRAME_SAMPLES)));
        assert!(fake.render(10).is_none());
        assert!(e.take_encoded().is_empty());
        assert_eq!(e.input_level(), 0.0);
        e.play(RemotePacket {
            from_peer_id: "gv-a".into(),
            seq: 0,
            packet: OpusPacket {
                data: vec![1, 2, 3],
            },
        });
        assert!(e.speaking_peers().is_empty());
        e.stop(); // twice is fine
                  // Dropping a running engine closes its streams too.
        let e2 = AudioEngine::start_with(&fake, &AudioConfig::default()).unwrap();
        assert!(fake.open_devices().0.is_some());
        drop(e2);
        assert_eq!(fake.open_devices(), (None, None));
    }

    #[test]
    fn wanted_devices_open_and_fall_back() {
        let l = list(
            &["Desk Mic", "Headset Mic"],
            &["Speakers", "Headset"],
            Some("Desk Mic"),
            Some("Speakers"),
        );
        let fake = FakeBackend::new(l.clone());
        let cfg = AudioConfig {
            input_device: Some("Headset Mic".into()),
            output_device: Some("Headset".into()),
            ..AudioConfig::default()
        };
        let e = AudioEngine::start_with(&fake, &cfg).unwrap();
        assert_eq!(e.input_device(), Some("Headset Mic"));
        assert_eq!(e.output_device(), Some("Headset"));
        drop(e);

        // Unplugged: the default is used.
        let cfg = AudioConfig {
            input_device: Some("USB Mic".into()),
            output_device: Some("USB Speakers".into()),
            ..AudioConfig::default()
        };
        let e = AudioEngine::start_with(&fake, &cfg).unwrap();
        assert_eq!(e.input_device(), Some("Desk Mic"));
        assert_eq!(e.output_device(), Some("Speakers"));
        drop(e);

        // Listed but fails to open: the default is used.
        let broken = FakeBackend::new(l).with_broken("Headset Mic");
        let cfg = AudioConfig {
            input_device: Some("Headset Mic".into()),
            ..AudioConfig::default()
        };
        let e = AudioEngine::start_with(&broken, &cfg).unwrap();
        assert_eq!(e.input_device(), Some("Desk Mic"));
    }

    #[test]
    fn one_side_missing_still_starts_both_missing_fails() {
        let listen_only = FakeBackend::new(list(&[], &["Speakers"], None, Some("Speakers")));
        let mut e = AudioEngine::start_with(&listen_only, &AudioConfig::default()).unwrap();
        assert_eq!(e.input_device(), None);
        assert_eq!(e.output_device(), Some("Speakers"));
        assert!(e.take_encoded().is_empty());
        assert_eq!(e.input_level(), 0.0);

        let send_only = FakeBackend::new(list(&["Mic"], &[], None, None));
        let e = AudioEngine::start_with(&send_only, &AudioConfig::default()).unwrap();
        assert_eq!(e.input_device(), Some("Mic"));
        assert_eq!(e.output_device(), None);

        let none = FakeBackend::new(list(&[], &[], None, None));
        assert_eq!(
            AudioEngine::start_with(&none, &AudioConfig::default()).err(),
            Some(AudioError::NoDevice)
        );
    }

    #[test]
    fn the_microphone_test_opens_only_the_microphone() {
        let fake = FakeBackend::simple();
        let mut e = AudioEngine::start_input_only_with(&fake, &AudioConfig::default()).unwrap();
        assert_eq!(fake.open_devices(), (Some("Fake Mic".into()), None));
        assert_eq!(e.output_device(), None);
        assert!(fake.capture(&sine(440.0, 0.2, FRAME_SAMPLES * 2)));
        assert!(e.input_level() > 0.1);
        assert_eq!(e.take_encoded().len(), 2);
        e.stop();
        assert_eq!(fake.open_devices(), (None, None));

        // No microphone: nothing to test.
        let no_mic = FakeBackend::simple().with_broken("Fake Mic");
        assert_eq!(
            AudioEngine::start_input_only_with(&no_mic, &AudioConfig::default()).err(),
            Some(AudioError::NoDevice)
        );
        assert_eq!(no_mic.open_devices(), (None, None));
    }
}
