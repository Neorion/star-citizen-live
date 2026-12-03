//! Group voice widgets for GoonCitizen-rs, in the app's design language
//! (`gc-ui-kit`): the join or leave button for a group, the active voice
//! panel (port of Electron `components/ActiveVoicePanel.js`) and the voice
//! settings panel (port of `components/VoiceSettingsPanel.js`, plus device
//! pickers and a live level meter).
//!
//! The widgets draw a [`model::VoiceView`] the app fills from the voice
//! session and return at most one [`model::VoiceAction`] per frame; they
//! never touch audio or the network. They ask egui for frames only while
//! something on screen is live ([`model::VoiceView::repaint_after`]); the
//! app wakes the UI itself when the session changes.

mod icons;
pub mod model;
mod panel;
mod settings;

pub use panel::{active_panel, join_button};
pub use settings::settings_panel;

/// The PTT key label for a bind, for callers that show it elsewhere.
pub fn bind_label(bind: &gc_ptt::PttBind) -> String {
    bind.label()
}
