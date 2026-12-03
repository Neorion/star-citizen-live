//! The media a call runs on: the WebRTC (Web Real-Time Communication)
//! mesh from `gc-voice-rtc` and the audio engine from `gc-audio`, made when
//! a call starts and dropped when it ends.

use gc_audio::{AudioConfig, AudioEngine};
use gc_voice::session::{LocalVoice, Media, MediaFactory};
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

/// Builds the media from two makers: one for audio (given the call's audio
/// settings) and one for the mesh. Tests pass fakes or loopback meshes.
pub fn factory_with(
    mut make_audio: impl FnMut(&AudioConfig) -> Result<Box<dyn AudioIo>, String> + Send + 'static,
    mut make_mesh: impl FnMut() -> Box<dyn Mesh> + Send + 'static,
) -> MediaFactory {
    Box::new(move |local: &LocalVoice| {
        let audio = make_audio(&audio_config(&local.settings))?;
        Ok(Media {
            mesh: make_mesh(),
            audio,
        })
    })
}

/// The real media: the system's audio devices and a mesh that uses the
/// same STUN (Session Traversal Utilities for NAT) server as the Electron
/// renderer.
pub fn real_factory() -> MediaFactory {
    factory_with(
        |cfg| {
            AudioEngine::start(cfg)
                .map(|e| Box::new(e) as Box<dyn AudioIo>)
                .map_err(|e| e.to_string())
        },
        || Box::new(RtcMesh::new(MeshConfig::default())),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_voice::settings::VoiceSettings;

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
}
