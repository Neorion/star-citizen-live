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
