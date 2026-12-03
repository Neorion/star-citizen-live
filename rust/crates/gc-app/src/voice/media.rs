//! The media a call runs on: the WebRTC (Web Real-Time Communication)
//! mesh from `gc-voice-rtc` and the audio engine from `gc-audio`, made when
//! a call starts and dropped when it ends. The audio is made apart from
//! the mesh, so a device change restarts only the audio.

use gc_audio::{AudioConfig, AudioEngine, Backend};
use gc_voice::session::{AudioStart, AudioUse, LocalVoice, MediaFactory};
use gc_voice::settings::VoiceSettings;
use gc_voice::{AudioIo, Mesh};
use gc_voice_rtc::{MeshConfig, RtcMesh};

/// Audio settings for a call: the saved microphone and speakers (by name;
/// a name that is gone falls back to the system default), unit gain, the
/// default Opus bitrate and speaking threshold (0.03).
pub fn audio_config(s: &VoiceSettings) -> AudioConfig {
    AudioConfig {
        input_device: s.input_device_id.clone(),
        output_device: s.output_device_id.clone(),
        ..AudioConfig::default()
    }
}

/// Start audio on `backend`, with a warning when only one side opened
/// (Electron keeps the call when the microphone fails; so do we,
/// listen-only).
pub fn start_audio(
    backend: &dyn Backend,
    cfg: &AudioConfig,
    use_: AudioUse,
) -> Result<AudioStart, String> {
    match use_ {
        AudioUse::Call => {
            let engine = AudioEngine::start_with(backend, cfg).map_err(|e| e.to_string())?;
            Ok(with_warning(engine))
        }
        // The microphone test opens the microphone alone.
        AudioUse::MicTest => AudioEngine::start_input_only_with(backend, cfg)
            .map(|e| AudioStart::new(Box::new(e)))
            .map_err(|e| e.to_string()),
    }
}

fn with_warning(engine: AudioEngine) -> AudioStart {
    let why = engine
        .last_error()
        .map(|e| format!(" ({e})"))
        .unwrap_or_default();
    let warning = match (engine.input_device(), engine.output_device()) {
        (None, _) => Some(format!(
            "The microphone could not open{why}. You can listen but not talk; \
             pick another microphone in Settings > Voice."
        )),
        (_, None) => Some(format!(
            "The speakers could not open{why}. Others cannot be heard; \
             pick other speakers in Settings > Voice."
        )),
        _ => None,
    };
    let start = AudioStart::new(Box::new(engine) as Box<dyn AudioIo>);
    match warning {
        Some(w) => start.with_warning(w),
        None => start,
    }
}

/// Builds the media from two makers: one for audio (given the call's audio
/// settings) and one for the mesh. Tests pass fakes or loopback meshes.
pub fn factory_with(
    mut make_audio: impl FnMut(&AudioConfig, AudioUse) -> Result<AudioStart, String> + Send + 'static,
    mut make_mesh: impl FnMut() -> Box<dyn Mesh> + Send + 'static,
) -> MediaFactory {
    MediaFactory::new(
        move |_local: &LocalVoice| make_mesh(),
        move |s: &VoiceSettings, use_: AudioUse| make_audio(&audio_config(s), use_),
    )
}

/// The real media: the system's audio devices and a mesh that uses the
/// same STUN (Session Traversal Utilities for NAT) server as the Electron
/// renderer.
pub fn real_factory() -> MediaFactory {
    factory_with(
        |cfg, use_| start_audio(&gc_audio::cpal_backend::CpalBackend::new(), cfg, use_),
        || Box::new(RtcMesh::new(MeshConfig::default())),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_audio::fake::FakeBackend;

    #[test]
    fn audio_config_takes_the_saved_devices() {
        let s = VoiceSettings {
            input_device_id: Some("Headset Mic".into()),
            output_device_id: None,
            ..VoiceSettings::default()
        };
        let c = audio_config(&s);
        assert_eq!(c.input_device.as_deref(), Some("Headset Mic"));
        assert_eq!(c.output_device, None);
        assert_eq!(c.input_gain, 1.0);
        assert!((c.speaking_threshold - 0.03).abs() < 1e-6);
    }

    #[test]
    fn a_microphone_that_cannot_open_starts_listen_only_with_a_warning() {
        let b = FakeBackend::simple().with_broken("Fake Mic");
        let a = start_audio(&b, &AudioConfig::default(), AudioUse::Call).unwrap();
        let w = a.warning.clone().expect("warned");
        assert!(w.contains("microphone could not open"), "{w}");
        assert_eq!(b.open_devices(), (None, Some("Fake Speakers".into())));
        drop(a);
        // Both open: no warning.
        let b = FakeBackend::simple();
        let a = start_audio(&b, &AudioConfig::default(), AudioUse::Call).unwrap();
        assert_eq!(a.warning, None);
        // Neither: an error (the session then stays in the room, silent).
        let b = FakeBackend::simple()
            .with_broken("Fake Mic")
            .with_broken("Fake Speakers");
        assert!(start_audio(&b, &AudioConfig::default(), AudioUse::Call).is_err());
    }

    #[test]
    fn the_microphone_test_opens_the_microphone_alone() {
        let b = FakeBackend::simple();
        let a = start_audio(&b, &AudioConfig::default(), AudioUse::MicTest).unwrap();
        assert_eq!(b.open_devices(), (Some("Fake Mic".into()), None));
        drop(a);
        assert_eq!(b.open_devices(), (None, None));
    }
}
