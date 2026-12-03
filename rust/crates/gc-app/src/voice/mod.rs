//! Group voice in the app: the voice session on its own thread
//! ([`runtime::VoiceRuntime`]), the real media it builds ([`media`]), and
//! the mapping between the session and the voice widgets ([`view`]).
//!
//! Threads: the runtime thread blocks on its command channel while not in
//! voice (no wakeups at all) and ticks the session about every 20 ms only
//! while joined. The push-to-talk watcher runs only while joined in
//! push-to-talk mode. The mesh and audio threads exist only during a call.

pub mod media;
pub mod runtime;
pub mod view;

pub use runtime::{PttStatus, VoiceRuntime, VoiceState};
pub use view::VoiceUi;

/// The app's voice: the session over the sidecar's voice routes on
/// `remote`, the real media, the system's push-to-talk watcher; `wake`
/// wakes the main window. Used by the window and the measurement mode.
pub fn app_voice(remote: gc_screen::Remote, wake: runtime::Repaint) -> VoiceUi {
    VoiceUi::new(VoiceRuntime::start(
        Box::new(gc_voice::client::RemoteVoiceApi::new(remote)),
        media::real_factory(),
        gc_voice::settings::VoiceSettings::default(),
        runtime::os_ptt_starter(),
        wake,
    ))
}
